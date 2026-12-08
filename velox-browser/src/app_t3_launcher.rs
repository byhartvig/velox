use crate::t3_live::{self, Snapshot};
use crate::t3_menu::{self, Status as T3Status};

struct T3Launcher {
    menu: Option<t3_menu::Menu>,
    ready: bool,
    probe: Option<t3_live::Probe>,
    generation: u64,
    origin: String,
    store_id: Option<String>,
    environment_id: String,
    environment: String,
    has_projects: bool,
    status: T3Status,
    message: Option<&'static str>,
    threads: Vec<t3_live::Thread>,
    composer: Option<T3Composer>,
    composer_generation: u64,
}

struct T3Composer {
    navigation: Retained<objc2_web_kit::WKNavigation>,
    generation: u64,
    empty_workspace: bool,
    deadline: Instant,
}

impl Default for T3Launcher {
    fn default() -> Self {
        Self {
            menu: None,
            ready: false,
            probe: None,
            generation: 0,
            origin: String::new(),
            store_id: None,
            environment_id: String::new(),
            environment: String::new(),
            has_projects: false,
            status: T3Status::Loading,
            message: None,
            threads: Vec::new(),
            composer: None,
            composer_generation: 0,
        }
    }
}

impl BrowserController {
    fn toggle_t3_menu(&mut self) {
        if self.config.current_space == "private" {
            self.show_toast("T3 Code is unavailable in private browsing");
            return;
        }
        if self.t3_menu_is_shown() {
            self.close_t3_menu();
            return;
        }
        let Some(button) = self.dock.launcher_button.clone() else {
            return;
        };
        let created = self.t3_launcher.menu.is_none();
        let menu = self
            .t3_launcher
            .menu
            .get_or_insert_with(|| t3_menu::Menu::new(self.mtm));
        menu.popover.showRelativeToRect_ofView_preferredEdge(
            button.bounds(),
            &button,
            objc2_foundation::NSRectEdge::MinX,
        );
        if created {
            menu.load();
        }
        self.refresh_t3_menu();
    }

    fn t3_menu_is_shown(&self) -> bool {
        self.t3_launcher
            .menu
            .as_ref()
            .is_some_and(|menu| menu.popover.isShown())
    }

    fn close_t3_menu(&mut self) {
        self.t3_launcher.generation = self.t3_launcher.generation.wrapping_add(1);
        if let Some(probe) = self.t3_launcher.probe.take() {
            unsafe { probe.view.stopLoading() };
        }
        self.t3_launcher.threads.clear();
        self.t3_launcher.store_id = None;
        self.t3_launcher.environment.clear();
        self.t3_launcher.environment_id.clear();
        self.set_t3_menu_status(T3Status::Loading, None);
        if let Some(menu) = &self.t3_launcher.menu {
            menu.popover.close();
        }
    }

    fn set_t3_menu_status(&mut self, status: T3Status, message: Option<&'static str>) {
        self.t3_launcher.status = status;
        self.t3_launcher.message = message;
        self.render_t3_menu();
    }

    fn t3_menu_review_available(&self) -> bool {
        self.config.current_space != "private"
            && (self.current_review_source().is_some() || self.review.session.is_some())
    }

    fn render_t3_menu(&self) {
        let state = &self.t3_launcher;
        if let Some(menu) = state.menu.as_ref().filter(|_| state.ready) {
            menu.render(&t3_menu::State {
                state: state.status,
                threads: &state.threads,
                environment: Some(if state.environment.is_empty() {
                    if state.origin == velox_core::t3::HOSTED_ORIGIN {
                        "T3 Code"
                    } else {
                        "Local T3"
                    }
                } else {
                    &state.environment
                }),
                message: state.message,
                review_available: self.t3_menu_review_available(),
            });
        }
    }

    fn refresh_t3_menu(&mut self) {
        let state = &mut self.t3_launcher;
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        if let Some(probe) = state.probe.take() {
            unsafe { probe.view.stopLoading() };
        }
        state.threads.clear();
        state.store_id = None;
        state.environment_id.clear();
        state.environment.clear();
        let Ok(origin) = self.storage.t3_launcher_origin() else {
            self.set_t3_menu_status(
                T3Status::Error,
                Some("Could not read the T3 launcher settings."),
            );
            return;
        };
        self.t3_launcher.origin = origin.clone();
        if origin == velox_core::t3::HOSTED_ORIGIN {
            self.set_t3_menu_status(
                T3Status::Disconnected,
                Some("Connect a local T3 server to list chats, or open the hosted T3 app."),
            );
            return;
        }
        self.set_t3_menu_status(T3Status::Loading, None);
        let probe = self
            .t3_launcher_store(&origin)
            .ok()
            .and_then(|(store_id, store)| {
                let probe = t3_live::Probe::new(self.mtm, &origin, generation, &store, None)?;
                Some((store_id, probe))
            });
        let Some((store_id, probe)) = probe else {
            self.set_t3_menu_status(T3Status::Error, Some("Could not open the T3 session."));
            return;
        };
        self.t3_launcher.store_id = Some(store_id);
        self.t3_launcher.probe = Some(probe);
        if let Some(probe) = &self.t3_launcher.probe {
            probe.load();
        }
        schedule_t3(std::time::Duration::from_secs(24), move || {
            on_t3_probe_result(generation, Snapshot::Offline);
        });
    }

    fn t3_launcher_store(
        &self,
        origin: &str,
    ) -> Result<(String, Retained<objc2_web_kit::WKWebsiteDataStore>), String> {
        let identifier = self
            .storage
            .t3_launcher_store_identifier(origin, &uuid::Uuid::new_v4().to_string())?;
        let store =
            t3_live::local_store(self.mtm, &identifier).ok_or("Could not open the T3 session.")?;
        Ok((identifier, store))
    }

    fn t3_menu_thread(&self, id: &str) -> Option<url::Url> {
        let state = &self.t3_launcher;
        if state.status != T3Status::Ready || !state.threads.iter().any(|thread| thread.id == id) {
            return None;
        }
        t3_live::direct_thread_url(&state.origin, &state.environment_id, id)
    }

    fn snapshot_t3_review_chats(&self) -> Option<ReviewLauncherChats> {
        let state = &self.t3_launcher;
        let store_id = state.store_id.as_deref()?;
        if state.status != T3Status::Ready
            || state.threads.is_empty()
            || !self.review_launcher_store_matches(&state.origin, store_id)
        {
            return None;
        }
        ReviewLauncherChats::from_threads(
            &self.config.current_space,
            &state.origin,
            store_id,
            &state.environment_id,
            &state.threads,
        )
    }

    fn load_t3_launcher_panel(
        &mut self,
        url: &url::Url,
    ) -> Result<Retained<objc2_web_kit::WKNavigation>, String> {
        if self
            .ipc_screenshot
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err("A window capture is in progress. Try again when it finishes.".into());
        }
        let origin = url.origin().ascii_serialization();
        let configured = self.storage.t3_launcher_origin()?;
        if self.config.current_space == "private"
            || origin != configured
            || velox_core::t3::loopback_origin(&origin).is_none()
        {
            return Err("This T3 server is unavailable in this Space.".into());
        }
        let request = crate::t3_panel::request(url).ok_or("Could not open the T3 link.")?;
        let (store_id, store) = self.t3_launcher_store(&origin)?;
        self.t3_launcher.composer = None;
        self.close_t3_menu();
        if self
            .t3_panel
            .as_ref()
            .is_none_or(|panel| panel.store_id != store_id)
        {
            let (view, navigation) = crate::t3_panel::build(self.mtm, origin, &store);
            let panel = crate::dock::AppPanel::t3(
                self.mtm,
                "T3 Code",
                view,
                120.0,
                &self.palette,
                &*self.action_target,
            );
            self.t3_panel = Some(T3Panel {
                panel,
                _navigation: navigation,
                store_id,
            });
        }
        let t3 = self.t3_panel.as_ref().expect("launcher panel was created");
        t3.panel.set_title("T3 Code");
        let view = t3.panel.web_view.clone();
        self.refresh_t3_branch();
        self.refresh_project();
        if self.side_open && self.side_kind == SideKind::T3Launcher {
            self.mount_side_content(SideKind::T3Launcher, false);
        } else {
            self.set_side_panel(Some(SideKind::T3Launcher));
        }
        unsafe { view.loadRequest(&request) }.ok_or_else(|| "Could not open T3 Code.".into())
    }

    fn open_official_t3(&mut self, pair: bool) {
        if self.config.current_space == "private" {
            self.show_toast("T3 Code is unavailable in private browsing");
            return;
        }
        let Ok(origin) = self.storage.t3_launcher_origin() else {
            self.show_toast("Could not read the T3 launcher settings");
            return;
        };
        self.close_t3_menu();
        if origin == velox_core::t3::HOSTED_ORIGIN {
            let url = NSURL::URLWithString(&NSString::from_str(velox_core::t3::HOSTED_ORIGIN))
                .expect("official T3 Code URL");
            if !objc2_app_kit::NSWorkspace::sharedWorkspace().openURL(&url) {
                self.show_toast("Could not open the hosted T3 app");
            }
        } else if let Ok(url) =
            url::Url::parse(&origin).and_then(|url| url.join(if pair { "/pair" } else { "/" }))
        {
            if let Err(message) = self.load_t3_launcher_panel(&url) {
                self.show_toast(&message);
            }
        }
    }

    fn configure_t3_launcher(&mut self) {
        if self.config.current_space == "private" || self.window.attachedSheet().is_some() {
            return;
        }
        let current = self.storage.t3_launcher_origin().unwrap_or_default();
        self.close_t3_menu();
        let alert = objc2_app_kit::NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str("Connect a T3 server"));
        alert.setInformativeText(&NSString::from_str(
            "Enter the local server address shown by T3 Code. Use the T3 pairing screen to sign in.",
        ));
        alert.addButtonWithTitle(&NSString::from_str("Connect"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        alert.addButtonWithTitle(&NSString::from_str("Use Hosted T3"));
        let input = NSTextField::initWithFrame(
            NSTextField::alloc(self.mtm),
            CGRect::new(CGPoint::ZERO, CGSize::new(290.0, 24.0)),
        );
        input.setPlaceholderString(Some(&NSString::from_str("http://localhost:3773")));
        if velox_core::t3::loopback_origin(&current).is_some() {
            input.setStringValue(&NSString::from_str(&current));
        }
        alert.setAccessoryView(Some(&input));
        let field = input.clone();
        let completion = block2::RcBlock::new(move |response: objc2_app_kit::NSModalResponse| {
            with_controller(|c| {
                if response == objc2_app_kit::NSAlertFirstButtonReturn {
                    c.connect_t3_launcher(&field.stringValue().to_string());
                } else if response == objc2_app_kit::NSAlertThirdButtonReturn {
                    c.connect_t3_launcher(velox_core::t3::HOSTED_ORIGIN);
                }
            });
        });
        alert.beginSheetModalForWindow_completionHandler(&self.window, Some(&completion));
        let _ = alert.window().makeFirstResponder(Some(&input));
    }

    fn connect_t3_launcher(&mut self, raw: &str) {
        if self.config.current_space == "private" {
            return;
        }
        match self.storage.set_t3_launcher_origin(raw.trim()) {
            Ok(()) => {
                self.review.launcher_chats = None;
                self.open_official_t3(true);
                self.render_review();
            }
            Err(_) => {
                let message = "Enter a loopback server address without a path, credentials, query, or fragment.";
                if self.t3_menu_is_shown() {
                    self.set_t3_menu_status(T3Status::Error, Some(message));
                } else {
                    self.show_toast(message);
                }
            }
        }
    }

    fn new_t3_chat(&mut self) {
        if self.t3_launcher.status != T3Status::Ready {
            self.show_toast("Open T3 to start a chat, or refresh the launcher");
            return;
        }
        let Ok(origin) = url::Url::parse(&self.t3_launcher.origin) else {
            return;
        };
        let empty_workspace = !self.t3_launcher.has_projects;
        // The root creates a draft in the last project. Open the full T3 shell on a
        // neutral route instead so its sidebar command can provide the project picker.
        let Ok(url) = origin.join(if empty_workspace { "/" } else { "/issues" }) else {
            return;
        };
        match self.load_t3_launcher_panel(&url) {
            Ok(navigation) => {
                self.t3_launcher.composer_generation =
                    self.t3_launcher.composer_generation.wrapping_add(1);
                self.t3_launcher.composer = Some(T3Composer {
                    navigation,
                    generation: self.t3_launcher.composer_generation,
                    empty_workspace,
                    deadline: Instant::now() + std::time::Duration::from_secs(22),
                });
                let generation = self.t3_launcher.composer_generation;
                schedule_t3(std::time::Duration::from_secs(22), move || {
                    on_t3_composer_result(generation, t3_live::ComposerResult::Unavailable);
                });
            }
            Err(message) => self.show_toast(&message),
        }
    }

    fn try_t3_composer(&self, generation: u64) {
        let Some(composer) = self
            .t3_launcher
            .composer
            .as_ref()
            .filter(|c| c.generation == generation)
        else {
            return;
        };
        let Some(t3) = &self.t3_panel else { return };
        let Ok(origin) = self.storage.t3_launcher_origin() else {
            return;
        };
        if !self.side_open || self.side_kind != SideKind::T3Launcher {
            return;
        }
        t3_live::open_composer(
            &t3.panel.web_view,
            self.mtm,
            &origin,
            composer.empty_workspace,
            move |result| {
                on_t3_composer_result(generation, result);
            },
        );
    }

    fn update_t3_dock_context_menu(&self) {
        let Some(button) = &self.dock.launcher_button else {
            return;
        };
        if self.config.current_space == "private" {
            unsafe { button.setMenu(None) };
            return;
        }
        let menu = NSMenu::new(self.mtm);
        let item = |name: &str, action, tag| {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm),
                    &NSString::from_str(name),
                    action,
                    &NSString::from_str(""),
                )
            };
            if action.is_some() {
                unsafe { item.setTarget(Some(&self.action_target)) };
            }
            item.setTag(tag);
            item
        };
        menu.addItem(&item("New Thread from This Page…", Some(sel!(onHandToAgent:)), 0));
        menu.addItem(&item("Workspace Home", Some(sel!(onWorkspaceHome:)), 0));
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        menu.addItem(&item("Open T3", Some(sel!(onT3OpenOfficial:)), 0));
        menu.addItem(&item("Configure T3 Server…", Some(sel!(onT3Configure:)), 0));
        let pins = self.t3_pins();
        if !pins.is_empty() {
            let pin_menu = NSMenu::new(self.mtm);
            let pins_item = item("Pinned in This Space", None, 0);
            for pin in pins {
                let shortcut = item(&pin.name(), None, 0);
                let actions = NSMenu::new(self.mtm);
                actions.addItem(&item(
                    "Open Thread",
                    Some(sel!(onT3OpenPin:)),
                    pin.id as isize,
                ));
                actions.addItem(&item(
                    "Unpin Thread",
                    Some(sel!(onT3Unpin:)),
                    pin.id as isize,
                ));
                shortcut.setSubmenu(Some(&actions));
                pin_menu.addItem(&shortcut);
            }
            pins_item.setSubmenu(Some(&pin_menu));
            menu.addItem(&NSMenuItem::separatorItem(self.mtm));
            menu.addItem(&pins_item);
        }
        unsafe { button.setMenu(Some(&menu)) };
    }
}

fn schedule_t3(delay: std::time::Duration, action: impl FnOnce() + Send + 'static) {
    if let Ok(time) = dispatch2::DispatchTime::try_from(delay) {
        let _ = DispatchQueue::main().after(time, action);
    }
}

pub fn on_t3_menu_message(view: &WKWebView, message: t3_menu::Message) {
    use t3_menu::Message;
    with_controller(|c| {
        if !c
            .t3_launcher
            .menu
            .as_ref()
            .is_some_and(|menu| std::ptr::eq(view, &*menu.view))
        {
            return;
        }
        if matches!(message, Message::Ready) {
            c.t3_launcher.ready = true;
            c.render_t3_menu();
            return;
        }
        if !c.t3_launcher.ready || !c.t3_menu_is_shown() || c.config.current_space == "private" {
            return;
        }
        match message {
            Message::Ready => {}
            Message::Refresh => c.refresh_t3_menu(),
            Message::NewChat => c.new_t3_chat(),
            Message::Connect { url: Some(url) } => c.connect_t3_launcher(&url),
            Message::Connect { url: None } => {
                if c.t3_launcher.origin == velox_core::t3::HOSTED_ORIGIN {
                    c.configure_t3_launcher();
                } else {
                    c.open_official_t3(true);
                }
            }
            Message::OpenT3 => c.open_official_t3(false),
            Message::OpenReview => {
                if !c.t3_menu_review_available() {
                    c.render_t3_menu();
                    return;
                }
                // Closing the popover clears the authorized thread metadata.
                let recipient = c.selected_review_chat();
                let chats = c.snapshot_t3_review_chats();
                c.close_t3_menu();
                c.open_review_preview();
                if c.review_is_open() {
                    if let Some(recipient) = recipient {
                        c.review.selected_t3 = Some(recipient);
                    }
                    c.review.launcher_chats = chats;
                    c.render_review();
                }
            }
            Message::OpenThread { id } => {
                if let Some(url) = c.t3_menu_thread(&id) {
                    if let Err(message) = c.load_t3_launcher_panel(&url) {
                        c.show_toast(&message);
                    }
                }
            }
            Message::PinThread { id } => {
                let Some(url) = c.t3_menu_thread(&id) else {
                    return;
                };
                let result =
                    c.t3_launcher_store(&c.t3_launcher.origin)
                        .and_then(|(identifier, _)| {
                            c.storage.pin_t3_launcher_thread(
                                &c.config.current_space,
                                url.as_str(),
                                &identifier,
                            )
                        });
                if result.is_ok() {
                    c.update_t3_dock_context_menu();
                    c.render_inspector();
                    c.push_workspace_pages();
                    c.show_toast("T3 thread pinned to this workspace");
                } else {
                    c.show_toast("Could not pin the T3 thread");
                }
            }
        }
    });
}

pub fn on_t3_probe_result(generation: u64, snapshot: Snapshot) {
    with_controller(|c| {
        if c.t3_launcher.generation != generation || c.t3_launcher.probe.is_none() {
            return;
        }
        // WebKit can invoke this from its own delegate. Defer releasing that delegate.
        schedule_t3(std::time::Duration::ZERO, move || {
            finish_t3_probe(generation, snapshot)
        });
    });
}

fn finish_t3_probe(generation: u64, snapshot: Snapshot) {
    with_controller(|c| {
        if c.t3_launcher.generation != generation
            || c.t3_launcher.probe.take().is_none()
            || !c.t3_menu_is_shown()
            || c.config.current_space == "private"
        {
            return;
        }
        let (status, message) = match snapshot {
            Snapshot::Ready {
                environment_id,
                environment,
                has_projects,
                mut threads,
            } => {
                let state = &mut c.t3_launcher;
                threads.retain(|thread| {
                    t3_live::direct_thread_url(&state.origin, &environment_id, &thread.id).is_some()
                });
                state.environment_id = environment_id;
                state.environment = environment;
                state.has_projects = has_projects;
                state.threads = threads;
                (T3Status::Ready, None)
            }
            Snapshot::Pairing => (
                T3Status::Disconnected,
                Some("Pair in T3 Code, then refresh this menu."),
            ),
            Snapshot::Forbidden => (
                T3Status::Error,
                Some(
                    "This T3 session does not allow reading threads. Pair with thread-read access.",
                ),
            ),
            Snapshot::Offline => (
                T3Status::Disconnected,
                Some("The configured T3 server is offline. Enter its address or refresh."),
            ),
            Snapshot::Unavailable | Snapshot::Watch { .. } => (
                T3Status::Error,
                Some("Could not reach the configured T3 server. Open T3 or refresh to try again."),
            ),
            Snapshot::Unsupported => (
                T3Status::Error,
                Some(
                    "Direct chat listing requires T3 Code v0.1.13 or v0.1.14. Open T3 to use its official app.",
                ),
            ),
        };
        c.set_t3_menu_status(status, message);
    });
}

fn on_t3_composer_result(generation: u64, result: t3_live::ComposerResult) {
    use t3_live::ComposerResult;
    with_controller(|c| {
        let Some(composer) = c
            .t3_launcher
            .composer
            .as_ref()
            .filter(|composer| composer.generation == generation)
        else {
            return;
        };
        match result {
            ComposerResult::Waiting if Instant::now() < composer.deadline => {
                schedule_t3(std::time::Duration::from_millis(150), move || {
                    with_controller(|c| c.try_t3_composer(generation));
                });
            }
            ComposerResult::Opened => c.t3_launcher.composer = None,
            _ => {
                c.t3_launcher.composer = None;
                c.show_toast("Use New thread in the T3 panel to open the composer");
            }
        }
    });
}

pub fn on_t3_client_loaded(view: &WKWebView, navigation: &objc2_web_kit::WKNavigation) {
    with_controller(|c| {
        let Some(composer) = c.t3_launcher.composer.as_ref() else {
            return;
        };
        if !std::ptr::eq(navigation, &*composer.navigation)
            || !c
                .t3_panel
                .as_ref()
                .is_some_and(|t3| std::ptr::eq(view, &*t3.panel.web_view))
        {
            return;
        }
        c.try_t3_composer(composer.generation);
    });
}
