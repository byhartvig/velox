use crate::dev_preview::{Checkout, Endpoint, PreviewError};
use objc2_web_kit::WKWebsiteDataStore;
use velox_core::config::DevTaskConfig;

#[derive(Default)]
struct DevPreviewSession {
    endpoints: HashMap<Checkout, (u16, Endpoint)>,
    managed: HashMap<(Checkout, u16), u64>,
    tabs: HashMap<String, PreviewTab>,
    stores: HashMap<Checkout, Retained<WKWebsiteDataStore>>,
    scheduled: bool,
    probing: bool,
    requested: bool,
    pill: Option<Retained<NSButton>>,
}

struct PreviewTab {
    checkout: Checkout,
    origin: url::Url,
    capture_errors: bool,
    document: Option<String>,
    previous_document: Option<String>,
    generation: u64,
    errors: std::collections::VecDeque<PreviewError>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewIntent {
    Status,
    Start,
    Open,
}

impl BrowserController {
    fn remove_workspace_dev_state(&mut self, workspace: &str) {
        self.config
            .dev_tasks
            .retain(|task| task.workspace != workspace);
        self.terminal
            .processes
            .retain(|process| process.checkout.workspace != workspace);
        self.terminal
            .selected
            .retain(|checkout, _| checkout.workspace != workspace);
        self.dev_preview
            .endpoints
            .retain(|checkout, _| checkout.workspace != workspace);
        self.dev_preview
            .stores
            .retain(|checkout, _| checkout.workspace != workspace);
        self.dev_preview
            .managed
            .retain(|(checkout, _), _| checkout.workspace != workspace);
        self.render_preview_status();
    }

    fn preview_checkout(&self) -> Option<Checkout> {
        self.current_repo()?;
        self.terminal_checkout()
    }

    fn preview_task(&self, checkout: &Checkout) -> Option<&DevTaskConfig> {
        self.config
            .dev_tasks
            .iter()
            .find(|task| checkout.matches(task) && task.port != 0)
    }

    fn managed_task(&self, checkout: &Checkout, port: u16) -> Option<i32> {
        let id = self.dev_preview.managed.get(&(checkout.clone(), port))?;
        Some(
            self.terminal_process(*id)
                .filter(|process| process.pty.output.lock().unwrap().exited.is_none())
                .map_or(0, |process| process.pty.pid()),
        )
    }

    fn preview_conflict(&self, checkout: &Checkout, port: u16) -> Option<Endpoint> {
        let other = self
            .config
            .dev_tasks
            .iter()
            .find(|task| task.port == port && !checkout.matches(task) && !task.checkout.is_empty())
            .map(|task| task.workspace.as_str())
            .or_else(|| {
                self.terminal
                    .processes
                    .iter()
                    .find(|process| {
                        process.dev_port == Some(port)
                            && process.checkout != *checkout
                            && process.pty.output.lock().unwrap().exited.is_none()
                    })
                    .map(|process| process.checkout.workspace.as_str())
            })?;
        let label = self
            .config
            .spaces
            .iter()
            .find(|space| space.id == other)
            .map_or("another checkout", |space| space.name.as_str());
        Some(Endpoint::Conflict(format!("reserved by {label}")))
    }

    fn preview_endpoint(&self, checkout: &Checkout) -> Option<Endpoint> {
        let task = self.preview_task(checkout)?;
        self.preview_conflict(checkout, task.port).or_else(|| {
            Some(
                self.dev_preview
                    .endpoints
                    .get(checkout)
                    .filter(|(port, _)| *port == task.port)
                    .map_or(Endpoint::Checking, |(_, endpoint)| endpoint.clone()),
            )
        })
    }

    fn preview_summary(&self) -> Option<String> {
        let checkout = self.preview_checkout()?;
        let task = self.preview_task(&checkout)?;
        let status = self.preview_endpoint(&checkout)?;
        Some(format!(
            "{} · {} · {}",
            task.label,
            task.port,
            status.label()
        ))
    }

    /// Place the checkout's preview status in the existing Changes and workspace
    /// panel headers without coupling either panel's state to the PTY worker.
    fn show_preview_badges(&self) {
        let summary = self.preview_summary();
        let badge = |view: &WKWebView, anchor: &str| {
            let text = serde_json::to_string(&summary).expect("serializable preview status");
            webview::run_js_void(
                view,
                &format!(
                    r#"
                (function () {{
                    const anchor = document.querySelector('{anchor}');
                    if (!anchor) return;
                    let badge = document.getElementById('velox-dev-preview-status');
                    if (!badge) {{
                        badge = document.createElement('div');
                        badge.id = 'velox-dev-preview-status';
                        badge.style.cssText = 'font-size:12px;opacity:.72;padding:4px 8px;overflow-wrap:anywhere';
                        anchor.insertAdjacentElement('afterend', badge);
                    }}
                    const text = {text};
                    badge.hidden = text === null;
                    badge.textContent = text || '';
                }})();
            "#
                ),
            );
        };
        if self.changes_is_open()
            && let Some(changes) = &self.projects.changes
        {
            badge(&changes.panel.web_view, "header");
        }
        if self.workspace_ui.open == Some(crate::workspaces::Mode::Switcher)
            && let Some(overlay) = &self.workspace_ui.overlay
        {
            badge(&overlay.view, "#switcher label.search");
        }
    }

    fn render_preview_status(&self) {
        if self.terminal_is_open() {
            self.render_terminal();
        }
        self.show_preview_badges();
    }

    fn schedule_preview_probe(&mut self) {
        if self.dev_preview.scheduled
            || self
                .preview_checkout()
                .is_none_or(|key| self.preview_task(&key).is_none())
        {
            return;
        }
        self.dev_preview.scheduled = true;
        let _ = DispatchQueue::main().after(
            dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(2))
                .unwrap_or(dispatch2::DispatchTime::NOW),
            || {
                with_controller(|c| {
                    c.dev_preview.scheduled = false;
                    if c.terminal_is_open()
                        || c.changes_is_open()
                        || c.workspace_ui.open == Some(crate::workspaces::Mode::Switcher)
                        || c.active_tab_id
                            .as_ref()
                            .is_some_and(|id| c.dev_preview.tabs.contains_key(id))
                    {
                        c.show_preview_badges();
                        c.probe_preview(PreviewIntent::Status, None);
                    }
                });
            },
        );
    }

    fn save_dev_task(
        &mut self,
        label: String,
        command: String,
        cwd: String,
        port: u16,
        env_names: &str,
        capture_errors: bool,
    ) {
        let Some(checkout) = self.preview_checkout() else {
            self.show_toast("Link a checkout before configuring a dev task");
            return;
        };
        let mut names: Vec<_> = env_names
            .split(|ch: char| ch == ',' || ch.is_whitespace())
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        names.sort_unstable();
        names.dedup();
        let label = label.trim();
        let command = command.trim();
        let cwd = cwd.trim();
        if port == 0
            || label.is_empty()
            || label.chars().count() > 60
            || label.chars().any(char::is_control)
            || command.len() > 4096
            || command.contains(['\n', '\r', '\0'])
            || cwd.len() > 1024
            || checkout.cwd(cwd).is_none()
            || names.len() > 32
            || !names.iter().all(|name| crate::dev_preview::env_name(name))
        {
            self.show_toast(
                "Use port 1–65535, a folder inside the checkout and environment variable names",
            );
            return;
        }
        if command.split_whitespace().any(|word| {
            word.split_once('=')
                .is_some_and(|(name, _)| crate::dev_preview::env_name(name))
        }) {
            self.show_toast("Use environment variable names in the environment field");
            return;
        }
        if self.terminal.processes.iter().any(|process| {
            process.checkout == checkout
                && process.dev_port.is_some_and(|old| old != port)
                && process.pty.output.lock().unwrap().exited.is_none()
        }) {
            self.show_toast("Stop the dev server before changing its port");
            return;
        }
        let task = DevTaskConfig {
            workspace: checkout.workspace.clone(),
            checkout: checkout.root.to_string_lossy().into(),
            label: label.into(),
            command: command.into(),
            cwd: cwd.into(),
            port,
            env_names: names,
            capture_errors,
        };
        let old = self.preview_task(&checkout);
        let port_changed = old.is_some_and(|old| old.port != task.port);
        let capture_changed = old.is_some_and(|old| old.capture_errors != task.capture_errors);
        let mut config = self.config.clone();
        config.dev_tasks.retain(|entry| !checkout.matches(entry));
        config.dev_tasks.push(task);
        if let Err(error) = config.save(&velox_core::config_path()) {
            self.show_toast(&format!("Could not save dev task · {error}"));
            return;
        }
        self.config.dev_tasks = config.dev_tasks;
        self.dev_preview.endpoints.remove(&checkout);
        if port_changed || capture_changed {
            let ids: Vec<_> = self
                .dev_preview
                .tabs
                .iter()
                .filter(|(_, tab)| tab.checkout == checkout)
                .map(|(id, _)| id.clone())
                .collect();
            for id in ids {
                if port_changed {
                    self.close_tab(&id);
                } else {
                    if let Some(preview) = self.dev_preview.tabs.get_mut(&id) {
                        preview.capture_errors = capture_errors;
                        preview.errors.clear();
                    }
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                        if let Some(old) = tab.web_view.take() {
                            unsafe { old.stopLoading() };
                            old.removeFromSuperview();
                        }
                        tab.delegate = None;
                    }
                    if self.active_tab_id.as_deref() == Some(&id) {
                        self.activate_tab(&id);
                    }
                }
            }
            if port_changed {
                self.dev_preview.stores.remove(&checkout);
            }
        }
        self.show_toast("Dev task saved");
        self.probe_preview(PreviewIntent::Status, None);
        self.render_preview_status();
        self.focus_terminal();
    }

    fn start_dev_server(&mut self) {
        self.probe_preview(PreviewIntent::Start, None);
    }

    fn open_local_preview(&mut self) {
        self.probe_preview(PreviewIntent::Open, None);
    }

    fn open_terminal_link(&mut self, url: url::Url) {
        if self
            .preview_checkout()
            .and_then(|checkout| self.preview_task(&checkout))
            .is_some_and(|task| Some(task.port) == url.port_or_known_default())
        {
            if url.scheme() == "https" {
                self.show_toast("The registered preview uses HTTP");
                return;
            }
            self.probe_preview(PreviewIntent::Open, Some(url));
        } else {
            self.open_tab(Some(url.into()), None, true);
        }
    }

    fn probe_preview(&mut self, intent: PreviewIntent, path: Option<url::Url>) {
        let Some(checkout) = self.preview_checkout() else {
            if intent != PreviewIntent::Status {
                self.show_toast("Link a checkout before opening a local preview");
            }
            return;
        };
        let Some(task) = self.preview_task(&checkout).cloned() else {
            if intent != PreviewIntent::Status {
                self.open_terminal(false);
                self.show_toast("Configure a local preview in Terminal");
            }
            return;
        };
        if let Some(conflict) = self.preview_conflict(&checkout, task.port) {
            if intent != PreviewIntent::Status {
                self.show_toast(&conflict.label());
            }
            self.render_preview_status();
            return;
        }
        let managed_pid = self.managed_task(&checkout, task.port);
        if intent == PreviewIntent::Start {
            if managed_pid.is_some_and(|pid| pid != 0) {
                self.show_toast("Dev server already has a running terminal");
                return;
            }
            if task.command.is_empty() || checkout.cwd(&task.cwd).is_none() {
                self.open_terminal(false);
                self.show_toast("Set a command and checkout folder in Terminal");
                return;
            }
        }
        if intent == PreviewIntent::Status {
            if self.dev_preview.probing || self.dev_preview.requested {
                self.schedule_preview_probe();
                return;
            }
            self.dev_preview.probing = true;
        } else {
            if self.dev_preview.requested {
                self.show_toast("Checking local preview");
                return;
            }
            self.dev_preview.requested = true;
        }
        std::thread::spawn(move || {
            // Starting must reject any listener, including unmanaged processes.
            let endpoint = crate::dev_preview::probe(
                task.port,
                if intent == PreviewIntent::Start {
                    None
                } else {
                    managed_pid
                },
            );
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    if intent == PreviewIntent::Status {
                        c.dev_preview.probing = false;
                    } else {
                        c.dev_preview.requested = false;
                    }
                    c.schedule_preview_probe();
                    if c.preview_checkout().as_ref() != Some(&checkout)
                        || c.preview_task(&checkout) != Some(&task)
                        || c.managed_task(&checkout, task.port) != managed_pid
                        || c.preview_conflict(&checkout, task.port).is_some()
                    {
                        return;
                    }
                    let changed = c.dev_preview.endpoints.get(&checkout)
                        != Some(&(task.port, endpoint.clone()));
                    c.dev_preview
                        .endpoints
                        .insert(checkout.clone(), (task.port, endpoint.clone()));
                    if changed {
                        c.render_preview_status();
                    } else {
                        c.show_preview_badges();
                    }
                    match (intent, endpoint) {
                        (PreviewIntent::Status, _) => {}
                        (PreviewIntent::Start, Endpoint::Offline) => {
                            c.launch_dev_task(checkout, &task)
                        }
                        (PreviewIntent::Start, _) => c.show_toast(&format!(
                            "Port conflict · {} is already listening",
                            task.port
                        )),
                        (PreviewIntent::Open, Endpoint::Online(url)) => {
                            c.activate_preview(checkout, &task, url, path)
                        }
                        (PreviewIntent::Open, endpoint) => c.show_toast(&format!(
                            "{} · {} · {}",
                            task.label,
                            task.port,
                            endpoint.label()
                        )),
                    }
                });
            });
        });
    }

    fn launch_dev_task(&mut self, checkout: Checkout, task: &DevTaskConfig) {
        let Some(cwd) = checkout.cwd(&task.cwd) else {
            self.show_toast("Dev task folder is unavailable");
            return;
        };
        match self.spawn_terminal(
            checkout.clone(),
            cwd,
            format!("{} · {}", task.label, task.port),
            Some(task),
        ) {
            Ok(id) => {
                self.dev_preview
                    .managed
                    .insert((checkout.clone(), task.port), id);
                self.dev_preview.endpoints.remove(&checkout);
                self.open_terminal(false);
                self.render_preview_status();
            }
            Err(error) => self.show_toast(&format!("Could not start dev server · {error}")),
        }
    }

    fn activate_preview(
        &mut self,
        checkout: Checkout,
        task: &DevTaskConfig,
        mut url: url::Url,
        path: Option<url::Url>,
    ) {
        let explicit_route = path.is_some();
        if let Some(path) = path {
            // Keep the terminal link's route while using the verified listener's origin.
            let supplied = path[url::Position::BeforePath..].to_string();
            if let Ok(with_path) = url.join(&format!(".{supplied}")) {
                url = with_path;
            }
        }
        let reuse = self
            .dev_preview
            .tabs
            .iter()
            .find(|(_, preview)| preview.checkout == checkout)
            .map(|(id, preview)| (id.clone(), preview.origin.origin() == url.origin()));
        if let Some((id, same_origin)) = reuse {
            if same_origin {
                let navigate = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .is_some_and(|tab| {
                        if explicit_route {
                            tab.url != url.as_str()
                        } else {
                            crate::dev_preview::loopback(&tab.url)
                                .is_none_or(|current| current.origin() != url.origin())
                        }
                    });
                if navigate {
                    self.navigate_tab(&id, url.as_str());
                }
                self.activate_tab(&id);
                return;
            }
            self.close_tab(&id);
        }
        let id = self.allocate_tab(url.to_string(), None, checkout.workspace.clone());
        self.dev_preview.tabs.insert(
            id.clone(),
            PreviewTab {
                checkout,
                origin: url,
                capture_errors: task.capture_errors,
                document: None,
                previous_document: None,
                generation: 0,
                errors: Default::default(),
            },
        );
        self.activate_tab(&id);
        self.persist_session();
    }

    fn preview_data_store(&mut self, tab_id: &str) -> Option<Retained<WKWebsiteDataStore>> {
        let key = self.dev_preview.tabs.get(tab_id)?.checkout.clone();
        let mtm = self.mtm;
        Some(
            self.dev_preview
                .stores
                .entry(key)
                .or_insert_with(|| unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) })
                .clone(),
        )
    }

    fn install_preview_errors(&mut self, tab_id: &str, view: &WKWebView) {
        if let Some(preview) = self.dev_preview.tabs.get_mut(tab_id) {
            preview.document = None;
            preview.previous_document = None;
            preview.errors.clear();
            if preview.capture_errors {
                crate::dev_preview::install(view, self.mtm, &preview.origin);
            }
        }
    }

    fn refresh_preview_pill(&mut self) {
        let count = self
            .active_tab_idx()
            .and_then(|index| {
                let tab = &self.tabs[index];
                let preview = self.dev_preview.tabs.get(&tab.id)?;
                let origin = crate::dev_preview::loopback(&tab.url)?;
                let generation = tab.delegate.as_ref()?.document_generation();
                (origin.origin() == preview.origin.origin() && generation == preview.generation)
                    .then_some(preview.errors.len())
            })
            .unwrap_or(0);
        if count == 0 || self.config.current_space == "private" {
            if let Some(pill) = &self.dev_preview.pill {
                pill.removeFromSuperview();
            }
            return;
        }
        let pill = self.dev_preview.pill.get_or_insert_with(|| {
            let pill = NSButton::initWithFrame(NSButton::alloc(self.mtm), CGRect::ZERO);
            pill.setBordered(false);
            pill.setImage(icons::icon("octagon-alert", 17.0).as_deref());
            pill.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
            pill.setImageHugsTitle(true);
            pill.setAutoresizingMask(
                objc2_app_kit::NSAutoresizingMaskOptions::ViewMinXMargin
                    | objc2_app_kit::NSAutoresizingMaskOptions::ViewMinYMargin,
            );
            unsafe {
                pill.setTarget(Some(&self.action_target));
                pill.setAction(Some(sel!(onPreviewErrorsSend:)));
            }
            crate::hover::attach(&pill);
            pill
        });
        let noun = if count == 1 { "error" } else { "errors" };
        let title = format!(" {count} {noun} · Send to agent");
        pill.setTitle(&NSString::from_str(&title));
        pill.setFont(Some(&theme::font_semibold(12.0)));
        pill.setContentTintColor(Some(&self.palette.text_primary));
        theme::style_view_layer(pill, Some(&self.palette.window_bg), None, 10.0);
        let size = self.web_viewport.bounds().size;
        pill.setFrame(CGRect::new(
            CGPoint::new((size.width - 188.0).max(4.0), (size.height - 38.0).max(4.0)),
            CGSize::new(176.0, 28.0),
        ));
        pill.removeFromSuperview();
        self.web_viewport
            .addSubview_positioned_relativeTo(pill, NSWindowOrderingMode::Above, None);
    }

    /// Scoped, redacted diagnostic data for the current preview document.
    fn preview_errors_for_handoff(&self) -> Option<Vec<PreviewError>> {
        let id = self.active_tab_id.as_ref()?;
        let preview = self.dev_preview.tabs.get(id)?;
        let tab = self.tabs.iter().find(|tab| &tab.id == id)?;
        let current = crate::dev_preview::loopback(&tab.url)?;
        let generation = tab.delegate.as_ref()?.document_generation();
        (preview.checkout.workspace == self.config.current_space
            && preview.origin.origin() == current.origin()
            && generation == preview.generation
            && !preview.errors.is_empty())
        .then(|| preview.errors.iter().cloned().collect())
    }

    /// Native pill entry point. The handoff overlay previews the selected
    /// evidence before it writes a draft. The user sends the draft in T3.
    fn on_preview_errors_send(&mut self) {
        let Some(errors) = self.preview_errors_for_handoff() else {
            return;
        };
        let mut excerpt = String::new();
        for error in errors.iter().rev().take(6) {
            use std::fmt::Write as _;
            let _ = writeln!(excerpt, "{}: {}", error.kind, error.message);
            if let Some(request) = &error.request {
                let status = request
                    .status
                    .map_or_else(|| "failed".into(), |status| status.to_string());
                let _ = writeln!(
                    excerpt,
                    "  {} {} · {status}",
                    request.method, request.endpoint
                );
            }
            for frame in error.frames.iter().take(3) {
                let _ = writeln!(
                    excerpt,
                    "  {}:{}:{}",
                    frame.source, frame.line, frame.column
                );
            }
        }
        self.open_handoff(vec![("console".into(), excerpt)]);
    }
}

pub fn on_preview_navigation(tab_id: &str) {
    with_controller(|c| {
        if let Some(preview) = c.dev_preview.tabs.get_mut(tab_id) {
            if let Some(document) = preview.document.take() {
                preview.previous_document = Some(document);
            }
            preview.errors.clear();
            if c.active_tab_id.as_deref() == Some(tab_id) {
                c.refresh_preview_pill();
            }
        }
    });
}

pub fn on_preview_errors(
    view: &WKWebView,
    source: &url::Url,
    message: crate::dev_preview::CaptureMessage,
) {
    if uuid::Uuid::parse_str(&message.document).is_err() || message.events.len() > 3 {
        return;
    }
    with_controller(|c| {
        let Some(tab) = c.tabs.iter().find(|tab| {
            tab.web_view
                .as_deref()
                .is_some_and(|candidate| std::ptr::eq(candidate, view))
        }) else {
            return;
        };
        let Some(generation) = tab
            .delegate
            .as_ref()
            .map(|delegate| delegate.document_generation())
        else {
            return;
        };
        let id = tab.id.clone();
        let Some(preview) = c.dev_preview.tabs.get_mut(&id) else {
            return;
        };
        if preview.checkout.workspace != tab.space_id
            || !preview.capture_errors
            || preview.origin.origin() != source.origin()
            || preview.previous_document.as_ref() == Some(&message.document)
        {
            return;
        }
        if message.events.is_empty() && preview.document.is_none() {
            preview.document = Some(message.document);
            preview.generation = generation;
            return;
        }
        if preview.document.as_ref() != Some(&message.document) || preview.generation != generation
        {
            return;
        }
        let env = c
            .config
            .dev_tasks
            .iter()
            .find(|task| preview.checkout.matches(task))
            .map_or(&[] as &[String], |task| task.env_names.as_slice());
        for event in message.events {
            if let Some(event) = event.redact(&preview.checkout.root, env, &preview.origin) {
                if preview.errors.back() == Some(&event) {
                    continue;
                }
                if preview.errors.len() == crate::dev_preview::MAX_ERRORS {
                    preview.errors.pop_front();
                }
                preview.errors.push_back(event);
            }
        }
        if c.active_tab_id.as_deref() == Some(&id) {
            c.refresh_preview_pill();
        }
    });
}
