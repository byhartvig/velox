use super::{BrowserController, TabEntry, with_controller};
use crate::agent_overlay::AgentOverlay;
use crate::ipc_server::AgentReply;
use block2::{DynBlock, RcBlock};
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags, NSEventType, NSImage,
};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{
    NSArray, NSDataBase64EncodingOptions, NSDictionary, NSError, NSProgress, NSString, NSTimer,
    NSURL, NSURLRequest,
};
use objc2_web_kit::{
    WKContentWorld, WKDownload, WKUserScript, WKUserScriptInjectionTime, WKWebView,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};
use velox_core::ipc::{
    AgentAction, AgentCommand, AgentEvalMode, AgentModifier, AgentRequest, AgentTarget, AgentWait,
    IpcResponse, MAX_AGENT_TEXT_BYTES,
};

const IDLE_RELEASE: Duration = Duration::from_secs(60);
const INSPECTOR_HELPER: &str = include_str!("../assets/inspector_page.js");
const UNAVAILABLE: &str = "The tab is unavailable to browser agents.";
const STOPPED: &str = "Browser agents are paused. Resume them in Velox.";
const CHANGED: &str = "The tab's document changed during the action. Refresh its snapshot.";

#[derive(Default)]
pub(super) struct AgentControl {
    paused: bool,
    grants: HashMap<String, (String, bool)>,
    isolated: HashMap<String, Retained<objc2_web_kit::WKWebsiteDataStore>>,
    activity: VecDeque<String>,
    escape: Option<Instant>,
    epoch: u64,
    recorders: HashMap<String, Weak<WKWebView>>,
    leases: HashMap<String, Lease>,
    jobs: HashMap<String, Job>,
    opened: HashMap<String, AgentIdentity>,
    overlays: [Option<AgentOverlay>; 2],
}

#[derive(Clone)]
struct AgentIdentity {
    session: uuid::Uuid,
    name: String,
    thread: Option<String>,
}

impl AgentIdentity {
    fn label(&self) -> String {
        match &self.thread {
            Some(thread) => format!(
                "{} · {}",
                self.name,
                thread.chars().take(24).collect::<String>()
            ),
            None => self.name.clone(),
        }
    }

    fn data(&self) -> Value {
        json!({"agent": self.name, "thread": self.thread, "session": self.session.to_string()})
    }
}

struct Lease {
    owner: AgentIdentity,
    expires: Instant,
}

#[derive(Clone)]
struct Job {
    id: uuid::Uuid,
    tab: String,
    reply: AgentReply,
    view: Weak<WKWebView>,
}

struct PendingUpload {
    job: Job,
    view: Weak<WKWebView>,
    document: u64,
    url: Option<Retained<NSURL>>,
}

struct ObservedDownload {
    tab: String,
    url: String,
    name: String,
    progress: Option<Retained<NSProgress>>,
}

thread_local! {
    static AGENT_WORLD: OnceCell<Retained<WKContentWorld>> = const { OnceCell::new() };
    static UPLOAD: RefCell<Option<PendingUpload>> = const { RefCell::new(None) };
    static DOWNLOADS: RefCell<VecDeque<ObservedDownload>> = const { RefCell::new(VecDeque::new()) };
}

fn grant_origin(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

fn readable(action: &AgentAction) -> bool {
    matches!(
        action,
        AgentAction::Read
            | AgentAction::Snapshot
            | AgentAction::Html { .. }
            | AgentAction::Find { .. }
            | AgentAction::Wait { .. }
            | AgentAction::Screenshot
    )
}

impl AgentControl {
    pub(super) fn status_label(&self) -> String {
        if self.paused {
            "Paused · resume from the command bar".into()
        } else {
            format!(
                "{} granted tabs · {} isolated tabs",
                self.grants.len(),
                self.isolated.len()
            )
        }
    }
    pub(super) fn inherit_store(&mut self, source: &str, child: &str) {
        if let Some(store) = self.isolated.get(source).cloned() {
            self.isolated.insert(child.to_owned(), store);
            if let Some(owner) = self.opened.get(source).cloned() {
                self.opened.insert(child.to_owned(), owner);
            }
        }
    }
    pub(super) fn isolated_store(
        &self,
        id: &str,
    ) -> Option<Retained<objc2_web_kit::WKWebsiteDataStore>> {
        self.isolated.get(id).cloned()
    }
    pub(super) fn isolated(&self, id: &str) -> bool {
        self.isolated.contains_key(id)
    }
    pub(super) fn allowed(&self, id: &str, url: &str) -> Option<bool> {
        self.grants
            .get(id)
            .filter(|(origin, _)| grant_origin(url).as_ref() == Some(origin))
            .map(|(_, write)| *write)
    }
    pub(super) fn origin_changed(&mut self, id: &str, url: &str) {
        if self.grants.contains_key(id) && self.allowed(id, url).is_none() {
            self.revoke(id);
        }
    }
    pub(super) fn revoke_for_window(&mut self, id: &str) {
        self.revoke(id);
    }
    fn revoke(&mut self, id: &str) {
        self.grants.remove(id);
        self.opened.remove(id);
        self.leases.remove(id);
        if let Some(job) = self.jobs.get(id) {
            job.reply.send(IpcResponse::err(UNAVAILABLE));
        }
        UPLOAD.with(|slot| {
            if let Some(p) = slot.borrow_mut().as_mut().filter(|p| p.job.tab == id) {
                p.url = None;
            }
        });
    }
    pub(super) fn controls(&self, tab: &str) -> bool {
        !self.paused
            && self
                .leases
                .get(tab)
                .is_some_and(|lease| lease.expires > Instant::now())
    }

    pub(super) fn remove_tab(&mut self, tab: &str) {
        self.isolated.remove(tab);
        self.grants.remove(tab);
        self.leases.remove(tab);
        self.recorders.remove(tab);
        self.opened.remove(tab);
        if let Some(job) = self.jobs.remove(tab) {
            job.reply.send(IpcResponse::err(UNAVAILABLE));
        }
        DOWNLOADS.with(|downloads| {
            downloads
                .borrow_mut()
                .retain(|download| download.tab != tab)
        });
    }
}

impl BrowserController {
    pub(super) fn tab_grant(&mut self, id: &str, level: isize) {
        let Some(tab) = self.agent_tab(id) else {
            return;
        };
        let origin = grant_origin(&tab.url);
        self.agent.revoke(id);
        if let Some(origin) = origin.filter(|_| level > 0) {
            self.agent
                .grants
                .insert(id.to_owned(), (origin, level == 2));
            self.show_toast(if level == 2 {
                "Browser agents can interact on this origin"
            } else {
                "Browser agents can read this origin"
            });
        } else {
            self.show_toast("Browser agents blocked on this tab");
        }
        self.sync_agent_overlays();
        self.rebuild_tab_strip();
    }
    pub(super) fn show_agent_activity(&self) {
        let alert = objc2_app_kit::NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str("Recent browser actions"));
        let lines = self
            .agent
            .activity
            .iter()
            .rev()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        alert.setInformativeText(&NSString::from_str(if lines.is_empty() {
            "No actions this session"
        } else {
            &lines
        }));
        alert.beginSheetModalForWindow_completionHandler(&self.window, None);
    }
    pub(super) fn sync_agent_overlays(&mut self) {
        let private = self.config.current_space == "private";
        for index in 0..2 {
            let (tab, viewport) = if index == 0 {
                (&self.active_tab_id, &self.web_viewport)
            } else {
                (&self.split_tab_id, &self.split_viewport)
            };
            let lease = tab
                .as_deref()
                .filter(|id| self.agent.controls(id))
                .and_then(|id| {
                    self.agent
                        .leases
                        .get(id)
                        .map(|lease| (id, lease.owner.label()))
                });
            let paused = index == 0 && self.agent.paused;
            if private || (lease.is_none() && !paused) {
                self.agent.overlays[index] = None;
                continue;
            }
            let (id, label) = lease.unwrap_or(("", String::new()));
            let radius = if self.config.appearance.liquid_glass && !self.zen {
                10.0
            } else {
                0.0
            };
            if self.agent.overlays[index]
                .as_ref()
                .is_none_or(|overlay| !overlay.matches(id, &label))
            {
                self.agent.overlays[index] = AgentOverlay::attach(
                    self.mtm,
                    viewport,
                    id,
                    &label,
                    &self.action_target,
                    radius,
                    paused,
                );
            }
            if let Some(overlay) = &self.agent.overlays[index] {
                overlay.layout(viewport, radius);
            }
        }
    }

    pub(super) fn toggle_agent_pause(&mut self) {
        self.agent.paused = !self.agent.paused;
        if self.agent.paused {
            cancel_pending_upload();
            self.agent.epoch = self.agent.epoch.wrapping_add(1);
            self.agent.leases.clear();
            // Keep each physical WebKit operation reserved until its completion callback.
            for job in self.agent.jobs.values() {
                job.reply.send(IpcResponse::err(STOPPED));
            }
        }
        self.agent.escape = None;
        self.rebuild_tab_strip();
        self.sync_agent_overlays();
    }

    pub(super) fn agent_escape(&mut self) -> bool {
        if self.agent.paused
            || !self
                .agent
                .leases
                .values()
                .any(|lease| lease.expires > Instant::now())
        {
            return false;
        }
        let now = Instant::now();
        if self
            .agent
            .escape
            .replace(now)
            .is_some_and(|last| now - last < Duration::from_millis(650))
        {
            self.toggle_agent_pause();
            return true;
        }
        false
    }

    pub(super) fn on_agent_private_workspace(&mut self) {
        self.agent.leases.clear();
        for job in self.agent.jobs.values() {
            job.reply.send(IpcResponse::err(UNAVAILABLE));
        }
        self.agent.epoch = self.agent.epoch.wrapping_add(1);
        cancel_pending_upload();
    }

    fn agent_tab(&self, tab: &str) -> Option<&TabEntry> {
        self.tabs
            .iter()
            .find(|item| item.id == tab && item.space_id != "private")
    }

    fn agent_tab_data(&self, tab: &TabEntry) -> Value {
        json!({
            "tab_id": tab.id,
            "workspace_id": tab.space_id,
            "url": tab.url,
            "title": tab.title,
            "active": self.active_tab_id.as_deref() == Some(&tab.id),
            "sleeping": tab.web_view.is_none(),
            "controlled_by": self.agent.leases.get(&tab.id).filter(|_| self.agent.controls(&tab.id)).map(|lease| lease.owner.data()),
            "opened_by": self.agent.opened.get(&tab.id).map(AgentIdentity::data),
        })
    }

    fn claim_agent_tab(&mut self, tab: &str, owner: AgentIdentity) -> Result<(), &'static str> {
        if self.agent.jobs.contains_key(tab) {
            return Err("The tab already has a browser action in flight.");
        }
        let expires = Instant::now() + IDLE_RELEASE;
        if let Some(lease) = self.agent.leases.get_mut(tab)
            && lease.expires > Instant::now()
        {
            if lease.owner.session != owner.session {
                return Err("Another agent is using this tab.");
            }
            lease.expires = expires;
            return Ok(());
        }
        self.agent
            .leases
            .insert(tab.to_owned(), Lease { owner, expires });
        watch_lease(tab.to_owned(), IDLE_RELEASE);
        self.rebuild_tab_strip();
        self.sync_agent_overlays();
        Ok(())
    }

    pub(super) fn install_agent_recorder(&mut self, tab: &str, view: &WKWebView) {
        if !self.agent.controls(tab)
            || self
                .agent
                .recorders
                .get(tab)
                .and_then(Weak::load)
                .is_some_and(|old| std::ptr::eq(&*old, view))
        {
            return;
        }
        self.agent
            .recorders
            .insert(tab.to_owned(), Weak::from(view));
        let source = NSString::from_str(&format!(
            "if (/^https?:$/.test(location.protocol)) {{ (() => {{\n{INSPECTOR_HELPER}\n}})().run('console-install', {{}}); }}"
        ));
        unsafe {
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                self.mtm.alloc(),
                &source,
                WKUserScriptInjectionTime::AtDocumentStart,
                true,
            );
            view.configuration()
                .userContentController()
                .addUserScript(&script);
            view.evaluateJavaScript_completionHandler(&source, None);
        }
    }

    fn handle_agent_request(&mut self, request: AgentRequest, reply: AgentReply) {
        if self.agent.paused {
            return reply.send(IpcResponse::err(STOPPED));
        }
        if self.config.current_space == "private" {
            return reply.send(IpcResponse::err(UNAVAILABLE));
        }
        let Ok(session) = uuid::Uuid::parse_str(&request.session) else {
            return reply.send(IpcResponse::err("Invalid browser agent session."));
        };
        let owner = AgentIdentity {
            session,
            name: clean_label(&request.agent).unwrap_or_else(|| "Browser agent".into()),
            thread: request.thread.as_deref().and_then(clean_label),
        };
        match request.command {
            AgentCommand::ListTabs => {
                let tabs: Vec<_> = self
                    .tabs
                    .iter()
                    .filter(|tab| {
                        tab.space_id != "private"
                            && (self.agent.allowed(&tab.id, &tab.url).is_some()
                                || self
                                    .agent
                                    .opened
                                    .get(&tab.id)
                                    .is_some_and(|o| o.session == owner.session))
                    })
                    .map(|tab| self.agent_tab_data(tab))
                    .collect();
                reply.send(IpcResponse::success(tabs));
            }
            AgentCommand::Context => {
                let workspaces: Vec<_> = self
                    .config
                    .spaces
                    .iter()
                    .filter(|space| space.id != "private")
                    .map(|space| json!({"workspace_id": space.id, "name": space.name}))
                    .collect();
                let space = self
                    .config
                    .spaces
                    .iter()
                    .find(|space| space.id == self.config.current_space)
                    .cloned();
                let epoch = self.agent.epoch;
                std::thread::spawn(move || {
                    let current = space.map(|space| {
                        let branch = (!space.repo.path.is_empty()).then(|| velox_core::git::current_branch(Path::new(&space.repo.path))).flatten();
                        json!({"workspace_id": space.id, "name": space.name, "repo": space.repo, "branch": branch})
                    });
                    dispatch2::DispatchQueue::main().exec_async(move || {
                        if with_controller(|controller| controller.agent.epoch == epoch).unwrap_or(false) {
                            reply.send(IpcResponse::success(json!({"current": current, "workspaces": workspaces, "agent": owner.data()})));
                        } else {
                            reply.send(IpcResponse::err(UNAVAILABLE));
                        }
                    });
                });
            }
            AgentCommand::OpenTab {
                url,
                workspace_id,
                activate,
                thread,
            } => {
                let owner = AgentIdentity {
                    thread: thread.as_deref().and_then(clean_label).or(owner.thread),
                    ..owner
                };
                let space = workspace_id.unwrap_or_else(|| self.config.current_space.clone());
                if !agent_url(&url)
                    || space == "private"
                    || !self.config.spaces.iter().any(|s| s.id == space)
                {
                    return reply.send(IpcResponse::err(
                        "Expected an HTTP(S) URL or about:blank and an ordinary workspace.",
                    ));
                }
                let id = self.allocate_tab(url, None, space.clone());
                self.agent.isolated.insert(id.clone(), unsafe {
                    objc2_web_kit::WKWebsiteDataStore::nonPersistentDataStore(self.mtm)
                });
                self.rebuild_tab_strip();
                self.agent.opened.insert(id.clone(), owner.clone());
                if let Err(error) = self.claim_agent_tab(&id, owner) {
                    return reply.send(IpcResponse::err(error));
                }
                if activate.unwrap_or(false) {
                    self.activate_agent_tab(&id, &space);
                }
                if self.ensure_tab_awake(&id).is_none() {
                    return reply.send(IpcResponse::err(UNAVAILABLE));
                }
                reply.send(IpcResponse::success(
                    self.agent_tab_data(self.agent_tab(&id).unwrap()),
                ));
            }
            AgentCommand::Tab { tab_id, action } => {
                self.handle_agent_tab(tab_id, action, owner, reply)
            }
        }
    }

    fn activate_agent_tab(&mut self, tab: &str, space: &str) {
        if self.config.current_space != space {
            self.switch_space(space);
        }
        if self.active_tab_id.as_deref() != Some(tab) {
            self.activate_tab(tab);
        }
    }

    fn handle_agent_tab(
        &mut self,
        id: String,
        action: AgentAction,
        owner: AgentIdentity,
        reply: AgentReply,
    ) {
        let Some(tab) = self.agent_tab(&id) else {
            return reply.send(IpcResponse::err(UNAVAILABLE));
        };
        let space = tab.space_id.clone();
        let address = tab.url.clone();
        if matches!(action, AgentAction::ReleaseTab) {
            if self
                .agent
                .leases
                .get(&id)
                .is_some_and(|lease| lease.owner.session != owner.session)
            {
                return reply.send(IpcResponse::err("Another agent is using this tab."));
            }
            if self.agent.jobs.contains_key(&id) {
                return reply.send(IpcResponse::err("The tab has an action in flight."));
            }
            self.agent.leases.remove(&id);
            self.rebuild_tab_strip();
            self.sync_agent_overlays();
            return reply.send(IpcResponse::success(json!({"released": id})));
        }
        let isolated_owner = self
            .agent
            .opened
            .get(&id)
            .is_some_and(|o| o.session == owner.session);
        let current = tab
            .web_view
            .as_ref()
            .and_then(|v| current_url(v))
            .unwrap_or_else(|| address.clone());
        let access = self.agent.allowed(&id, &current);
        if !isolated_owner && !access.is_some_and(|write| write || readable(&action)) {
            return reply.send(IpcResponse::err(
                "Right-click the tab in Velox and grant browser agent access for this site.",
            ));
        }
        let label = if readable(&action) {
            "Read"
        } else {
            "Interact"
        };
        let site = url::Url::parse(&current)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| "New tab".into());
        self.agent.activity.push_back(format!("{label} · {site}"));
        if self.agent.activity.len() > 12 {
            self.agent.activity.pop_front();
        }
        if !matches!(
            action,
            AgentAction::CloseTab
                | AgentAction::ActivateTab
                | AgentAction::Navigate { .. }
                | AgentAction::Downloads
        ) && !agent_url(&address)
        {
            return reply.send(IpcResponse::err(
                "Open an HTTP(S) page or about:blank before using this tool.",
            ));
        }
        if let Err(error) = self.claim_agent_tab(&id, owner) {
            return reply.send(IpcResponse::err(error));
        }
        match action {
            AgentAction::CloseTab => {
                self.close_tab(&id);
                return reply.send(IpcResponse::success(json!({"closed": id})));
            }
            AgentAction::ActivateTab => {
                self.activate_agent_tab(&id, &space);
                return reply.send(IpcResponse::success(
                    self.agent_tab_data(self.agent_tab(&id).unwrap()),
                ));
            }
            AgentAction::Downloads => {
                return reply.send(IpcResponse::success(observed_downloads(&id)));
            }
            _ => {}
        }
        let Some(view) = self.ensure_tab_awake(&id) else {
            return reply.send(IpcResponse::err(UNAVAILABLE));
        };
        self.install_agent_recorder(&id, &view);
        if matches!(
            action,
            AgentAction::Back
                | AgentAction::Forward
                | AgentAction::Reload
                | AgentAction::Navigate { .. }
        ) {
            return reply.send(navigate(&view, action));
        }
        let job = Job {
            id: uuid::Uuid::new_v4(),
            tab: id,
            reply,
            view: Weak::from(&view),
        };
        self.agent.jobs.insert(job.tab.clone(), job.clone());
        let document = self.agent_document(&job.tab).unwrap_or_default();
        match action {
            AgentAction::Wait {
                until,
                selector,
                timeout_ms,
            } => {
                let remaining = timeout_ms.unwrap_or(8500).clamp(1, 10_000);
                let wait = Wait {
                    until,
                    selector,
                    deadline: Instant::now() + Duration::from_millis(remaining),
                };
                // By the next run-loop turn a newly requested navigation can update isLoading.
                after(Duration::from_millis(15), move || wait.poll(job, view));
            }
            AgentAction::Screenshot => snapshot(view, job, document, self.mtm),
            AgentAction::Cookies => cookies(view, job, document),
            AgentAction::Evaluate { script, mode } => {
                evaluate(&view, job, document, &script, mode, self.mtm);
            }
            AgentAction::Console | AgentAction::Network => diagnostics(
                &view,
                job,
                document,
                matches!(action, AgentAction::Network),
                self.mtm,
            ),
            AgentAction::Click { .. }
            | AgentAction::DoubleClick { .. }
            | AgentAction::Hover { .. }
            | AgentAction::Type { .. }
            | AgentAction::Drag { .. }
            | AgentAction::Upload { .. }
            | AgentAction::Select { .. }
            | AgentAction::Scroll { .. } => {
                prepare_gesture(view, job, document, action, self.mtm);
            }
            AgentAction::Press { key, modifiers } => {
                after(Duration::ZERO, move || {
                    press(
                        &view,
                        &job,
                        document,
                        &key,
                        modifiers.as_deref().unwrap_or(&[]),
                    )
                });
            }
            _ => {
                let script = dom_script(&action);
                run_js(&view, &script, false, self.mtm, move |result| {
                    job.finish(Some(document), result)
                });
            }
        }
    }

    fn agent_document(&self, id: &str) -> Option<u64> {
        Some(self.agent_tab(id)?.delegate.as_ref()?.document_generation())
    }

    fn show_agent_pointer(&self, tab: &str, view: &WKWebView, point: Point, click: bool) -> bool {
        self.agent
            .overlays
            .iter()
            .flatten()
            .find(|overlay| overlay.tab == tab)
            .is_some_and(|overlay| overlay.move_cursor(view, point.x, point.y, click))
    }
}

pub(super) fn handle_agent_on_main(request: AgentRequest, reply: AgentReply) {
    let fallback = reply.clone();
    if with_controller(|controller| controller.handle_agent_request(request, reply)).is_none() {
        fallback.send(IpcResponse::err("Velox is busy. Retry this request."));
    }
}

fn clean_label(text: &str) -> Option<String> {
    let label: String = text
        .chars()
        .filter(|ch| !ch.is_control())
        .take(72)
        .collect();
    let label = label.trim();
    (!label.is_empty()).then(|| label.to_owned())
}

fn agent_url(value: &str) -> bool {
    value == "about:blank"
        || (value.len() <= 8192
            && url::Url::parse(value)
                .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some()))
}

fn current_url(view: &WKWebView) -> Option<String> {
    unsafe { Some(view.URL()?.absoluteString()?.to_string()) }
}

fn navigate(view: &WKWebView, action: AgentAction) -> IpcResponse {
    unsafe {
        let navigation = match action {
            AgentAction::Navigate { url } => {
                if !agent_url(&url) {
                    return IpcResponse::err("Expected an HTTP(S) URL or about:blank.");
                }
                let Some(url) = NSURL::URLWithString(&NSString::from_str(&url)) else {
                    return IpcResponse::err("Invalid URL.");
                };
                view.loadRequest(&NSURLRequest::requestWithURL(&url))
            }
            AgentAction::Back => view.goBack(),
            AgentAction::Forward => view.goForward(),
            AgentAction::Reload => view.reload(),
            _ => return IpcResponse::err("Invalid navigation."),
        };
        match navigation {
            Some(_) => IpcResponse::success(json!({"started": true})),
            None => IpcResponse::err("No navigation was available."),
        }
    }
}

fn after(delay: Duration, run: impl FnOnce() + 'static) {
    let run = RefCell::new(Some(run));
    let block = RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
        if let Some(run) = run.borrow_mut().take() {
            run();
        }
    });
    let _timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_repeats_block(
            delay.as_secs_f64().max(0.001),
            false,
            &block,
        )
    };
}

fn watch_lease(tab: String, delay: Duration) {
    after(delay, move || {
        let _ = with_controller(|controller| {
            let Some(lease) = controller.agent.leases.get(&tab) else {
                return;
            };
            let remaining = lease.expires.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                watch_lease(tab, remaining);
                return;
            }
            controller.agent.leases.remove(&tab);
            controller.rebuild_tab_strip();
            controller.sync_agent_overlays();
        });
    });
}

impl Job {
    fn check(
        &self,
        controller: &BrowserController,
        document: Option<u64>,
    ) -> Result<(), &'static str> {
        if controller.agent.paused {
            return Err(STOPPED);
        }
        if controller.config.current_space == "private"
            || !controller.agent.controls(&self.tab)
            || controller
                .agent
                .jobs
                .get(&self.tab)
                .is_none_or(|job| job.id != self.id)
        {
            return Err(UNAVAILABLE);
        }
        if Instant::now() >= self.reply.deadline {
            return Err("Browser action did not finish in time.");
        }
        let tab = controller.agent_tab(&self.tab).ok_or(UNAVAILABLE)?;
        let view = tab.web_view.as_ref().ok_or(UNAVAILABLE)?;
        if self
            .view
            .load()
            .is_none_or(|old| !std::ptr::eq(&*old, &**view))
        {
            return Err(CHANGED);
        }
        if let Some(document) = document {
            if controller.agent_document(&self.tab) != Some(document)
                || !current_url(view).as_deref().is_some_and(agent_url)
            {
                return Err(CHANGED);
            }
        }
        Ok(())
    }

    fn finish(&self, document: Option<u64>, result: Result<Value, String>) {
        if with_controller(|controller| {
            let result = self
                .check(controller, document)
                .map_err(str::to_owned)
                .and(result);
            if controller
                .agent
                .jobs
                .get(&self.tab)
                .is_some_and(|job| self.id == job.id)
            {
                controller.agent.jobs.remove(&self.tab);
            }
            let response = match result {
                Ok(data) => IpcResponse::success(data),
                Err(error) => IpcResponse::err(error.chars().take(512).collect::<String>()),
            };
            self.reply.send(response);
        })
        .is_none()
        {
            let job = self.clone();
            after(Duration::ZERO, move || {
                job.finish(document, result_unavailable())
            });
        }
    }
}

fn result_unavailable() -> Result<Value, String> {
    Err("Velox is busy. Retry this request.".into())
}

fn run_js(
    view: &WKWebView,
    body: &str,
    page_world: bool,
    mtm: MainThreadMarker,
    complete: impl FnOnce(Result<Value, String>) + 'static,
) {
    let source = format!(
        r#"
        try {{
            if (!/^https?:$/.test(location.protocol) && location.href !== 'about:blank')
                throw new Error('Unsupported page origin.');
            const output = await (async () => {{ {body} }})();
            const result = JSON.stringify({{data: output ?? null}});
            if (result.length > {}) throw new Error('Page result exceeds the size limit.');
            return result;
        }} catch (error) {{
            return JSON.stringify({{error: String(error?.message ?? error).slice(0, 512)}});
        }}
    "#,
        MAX_AGENT_TEXT_BYTES / 3
    );
    let complete = RefCell::new(Some(complete));
    let block = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
        let Some(complete) = complete.borrow_mut().take() else {
            return;
        };
        let result = if let Some(error) = unsafe { error.as_ref() } {
            Err(error.localizedDescription().to_string())
        } else {
            unsafe { value.as_ref() }
                .and_then(|value| value.downcast_ref::<NSString>())
                .map(ToString::to_string)
                .filter(|text| text.len() <= MAX_AGENT_TEXT_BYTES)
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .ok_or_else(|| "WebKit returned no bounded page result.".to_owned())
                .and_then(|mut result| {
                    if let Some(error) = result.get("error").and_then(Value::as_str) {
                        Err(error.to_owned())
                    } else {
                        Ok(result["data"].take())
                    }
                })
        };
        complete(result);
    });
    unsafe {
        let world = if page_world {
            WKContentWorld::pageWorld(mtm)
        } else {
            AGENT_WORLD.with(|world| {
                world
                    .get_or_init(|| {
                        WKContentWorld::worldWithName(
                            &NSString::from_str("Velox Browser Agent"),
                            mtm,
                        )
                    })
                    .clone()
            })
        };
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&source),
            None,
            None,
            &world,
            Some(&block),
        );
    }
}

fn evaluate(
    view: &WKWebView,
    job: Job,
    document: u64,
    script: &str,
    mode: Option<AgentEvalMode>,
    mtm: MainThreadMarker,
) {
    // Pass the source through WebKit's evaluator, like the Inspector. Constructing
    // an AsyncFunction in the page is blocked when CSP disallows unsafe-eval.
    let body = match mode.unwrap_or(AgentEvalMode::Expression) {
        AgentEvalMode::Expression => format!("return (\n{script}\n);"),
        AgentEvalMode::Body => script.to_owned(),
    };
    run_js(view, &body, true, mtm, move |result| {
        job.finish(Some(document), result)
    });
}

fn inspector_source() -> String {
    format!(
        "const capture = (() => {{\n{INSPECTOR_HELPER}\n}})().run('console-drain', {{ after: 0 }});"
    )
}

fn diagnostics(view: &WKWebView, job: Job, document: u64, network: bool, mtm: MainThreadMarker) {
    let tail = if network {
        "return { timing: performance.getEntriesByType('resource').slice(-80).map(entry => ({
            url: entry.name.slice(0, 600), initiator: entry.initiatorType, start: entry.startTime,
            duration: entry.duration, status: entry.responseStatus, bytes: entry.transferSize
        })), requests: capture.requests.slice(-80) };"
    } else {
        "return capture.logs.slice(-50).map(entry => ({ ...entry, text: entry.text.slice(0, 900) }));"
    };
    run_js(
        view,
        &format!("{}{tail}", inspector_source()),
        true,
        mtm,
        move |result| job.finish(Some(document), result),
    );
}

struct Wait {
    until: AgentWait,
    selector: Option<String>,
    deadline: Instant,
}

impl Wait {
    fn retry(self, job: Job, view: Retained<WKWebView>) {
        after(Duration::from_millis(125), move || self.poll(job, view));
    }

    fn poll(self, job: Job, view: Retained<WKWebView>) {
        if let Err(error) =
            with_controller(|controller| job.check(controller, None)).unwrap_or(Err(UNAVAILABLE))
        {
            return job.finish(None, Err(error.into()));
        }
        if Instant::now() >= self.deadline {
            return job.finish(None, Err("Wait condition timed out.".into()));
        }
        if unsafe { view.isLoading() } || current_url(&view).is_none() {
            return self.retry(job, view);
        }
        if !current_url(&view).as_deref().is_some_and(agent_url) {
            return job.finish(None, Err(UNAVAILABLE.into()));
        }
        let (script, page_world) = match self.until {
            AgentWait::Load => (
                "return document.readyState === 'complete';".to_owned(),
                false,
            ),
            AgentWait::Selector => {
                let Some(selector) = self
                    .selector
                    .as_ref()
                    .filter(|selector| !selector.is_empty())
                else {
                    return job.finish(None, Err("A nonempty selector is required.".into()));
                };
                (
                    format!("{DOM}\nreturn query({}).some(visible);", json!(selector)),
                    false,
                )
            }
            AgentWait::NetworkIdle => (
                format!(
                    r#"{}
                const nav = performance.getEntriesByType('navigation')[0];
                const lastEnd = performance.getEntriesByType('resource')
                    .reduce((latest, entry) => Math.max(latest, entry.responseEnd), nav?.loadEventEnd || 0);
                return document.readyState === 'complete'
                    && capture.requests.every(request => request.end > 0)
                    && performance.now() - Math.max(lastEnd, ...capture.requests.map(request => request.end)) > 500;
            "#,
                    inspector_source()
                ),
                true,
            ),
        };
        let mtm = MainThreadMarker::new().expect("main");
        let retained = view.clone();
        let document = with_controller(|c| c.agent_document(&job.tab)).flatten();
        run_js(
            &view,
            &script,
            page_world,
            mtm,
            move |result| match result {
                Ok(Value::Bool(true)) => {
                    let still_current =
                        with_controller(|c| c.agent_document(&job.tab)).flatten() == document;
                    if still_current {
                        job.finish(
                            document,
                            Ok(json!({"ready": true, "condition": self.until})),
                        );
                    } else {
                        self.retry(job, retained);
                    }
                }
                Ok(_) => self.retry(job, retained),
                Err(error) => {
                    if unsafe { retained.isLoading() } {
                        self.retry(job, retained);
                    } else {
                        job.finish(None, Err(error));
                    }
                }
            },
        );
    }
}

fn dom_script(action: &AgentAction) -> String {
    let operation = match action {
        AgentAction::Read => r#"return {title: document.title, url: location.href, text: (document.body?.innerText || '').slice(0, 25000)};"#.into(),
        AgentAction::Snapshot => "return {title: document.title, url: location.href, elements: scan(null, null, 220)};".into(),
        AgentAction::Find { selector, text } => format!("if (!{} && !{}) throw new Error('Supply selector or text.'); return scan({}, {}, 50);", json!(selector), json!(text), json!(selector), json!(text)),
        AgentAction::Html { target } => format!("return {{html: element({}).outerHTML.slice(0, 25000)}};", json!(target)),
        AgentAction::Storage => r#"
            function storage(store) {
                const entries = [];
                let remaining = 12000;
                for (let i = 0; i < Math.min(store.length, 100) && remaining > 0; i++) {
                    const key = store.key(i);
                    const value = store.getItem(key).slice(0, Math.min(remaining, 4000));
                    remaining -= key.length + value.length;
                    entries.push({key: key.slice(0, 500), value});
                }
                return {entries, count: store.length};
            }
            return {origin: location.origin, local: storage(localStorage), session: storage(sessionStorage)};
        "#.into(),
        _ => "throw new Error('Unsupported page action.');".into(),
    };
    format!("{DOM}\n{operation}")
}

const DOM: &str = r#"
    const namespace = '__veloxAgentDom';
    const state = globalThis[namespace] ??= {
        ids: new WeakMap(), refs: new Map(), seq: 0,
        prefix: Math.random().toString(36).slice(2, 10)
    };

    function remember(el) {
        let id = state.ids.get(el);
        if (!id || !state.refs.has(id)) {
            id = state.prefix + '-' + (++state.seq);
            state.ids.set(el, id);
            state.refs.set(id, el);
            if (state.refs.size > 4096) state.refs.delete(state.refs.keys().next().value);
        }
        return id;
    }

    function query(selector) {
        const matches = [];
        const roots = [document];
        for (let index = 0; index < roots.length && index < 60; index++) {
            const root = roots[index];
            for (const el of root.querySelectorAll(selector)) {
                if (matches.length >= 4000) return matches;
                matches.push(el);
            }
            const walk = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
            for (let i = 0, el; i < 4000 && (el = walk.nextNode()); i++)
                if (el.shadowRoot) roots.push(el.shadowRoot);
        }
        return matches;
    }

    function visible(el) {
        const rect = el.getBoundingClientRect();
        const style = getComputedStyle(el);
        return (rect.width > 0 && rect.height > 0 && style.visibility === 'visible'
            && style.display !== 'none' && style.opacity !== '0'
            && !el.closest('[hidden], [inert], [aria-hidden="true"]'));
    }

    function hit(x, y) {
        let el = document.elementFromPoint(x, y);
        while (el?.shadowRoot) {
            const child = el.shadowRoot.elementFromPoint(x, y);
            if (!child || child === el) break;
            el = child;
        }
        return el;
    }

    function element(target) {
        const el = 'ref' in target ? state.refs.get(target.ref) : hit(target.x, target.y);
        if (!el?.isConnected) throw new Error('Element ref expired or point misses the viewport. Refresh the snapshot.');
        return el;
    }

    function name(el) {
        const labels = el.getAttribute('aria-labelledby')?.split(/\s+/).slice(0, 5)
            .map(id => el.getRootNode().getElementById(id)?.textContent || '').join(' ');
        return (el.getAttribute('aria-label') || labels || Array.from(el.labels || []).map(l => l.innerText).join(' ')
            || el.alt || el.getAttribute('placeholder') || el.getAttribute('title')
            || el.innerText || el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 180);
    }

    function role(el) {
        const tag = el.localName;
        return el.getAttribute('role') || ({
            a: el.hasAttribute('href') ? 'link' : 'generic',
            h1: 'heading', h2: 'heading', h3: 'heading', h4: 'heading', h5: 'heading', h6: 'heading',
            textarea: 'textbox', select: el.multiple ? 'listbox' : 'combobox',
            img: 'img', summary: 'button', iframe: 'frame',
            input: ({checkbox:'checkbox', radio:'radio', submit:'button', button:'button', file:'button',
                reset:'button', range:'slider', number:'spinbutton', search:'searchbox'})[el.type] || 'textbox'
        })[tag] || (el.isContentEditable ? 'textbox' : tag);
    }

    function describe(el) {
        const r = el.getBoundingClientRect();
        return {
            ref: remember(el), tag: el.localName, role: role(el).slice(0, 70), name: name(el),
            disabled: el.matches(':disabled, [aria-disabled="true"]') || undefined,
            checked: typeof el.checked === 'boolean' ? el.checked : undefined,
            expanded: el.getAttribute('aria-expanded') ?? undefined,
            rect: [r.x, r.y, r.width, r.height].map(n => Math.round(n * 10) / 10)
        };
    }

    function scan(selector, words, limit) {
        const candidates = query(selector || (words ? 'body *' :
            'a[href],button,input:not([type=hidden]),textarea,select,summary,[role],[tabindex],[contenteditable],h1,h2,h3,h4,h5,h6,main,nav,form,iframe,img[alt],p'));
        const needle = words?.trim().toLowerCase();
        const matching = candidates.filter(el => visible(el) && (!needle || name(el).toLowerCase().includes(needle)));
        const chosen = needle && !selector ? matching.filter(el => !Array.from(el.children).some(child =>
            visible(child) && name(child).toLowerCase().includes(needle))) : matching;
        return chosen.slice(0, limit).map(describe);
    }

    function point(target, reveal = true) {
        const el = element(target);
        if (!visible(el)) throw new Error('Target is hidden.');
        let x = target.x, y = target.y;
        if ('ref' in target) {
            if (reveal) el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' });
            const rect = el.getBoundingClientRect();
            const left = Math.max(0, rect.left), right = Math.min(innerWidth, rect.right);
            const top = Math.max(0, rect.top), bottom = Math.min(innerHeight, rect.bottom);
            if (right <= left || bottom <= top) throw new Error('Target is outside the viewport.');
            x = (left + right) / 2;
            y = (top + bottom) / 2;
            let targetHit = hit(x, y);
            while (targetHit && targetHit !== el)
                targetHit = targetHit.parentElement || targetHit.getRootNode().host;
            if (targetHit !== el) throw new Error('Another element covers the target.');
        }
        return { x, y };
    }

    function mouse(el, x, y, kind, count = 1, buttons = 0) {
        const init = { bubbles: true, cancelable: true, composed: true,
            view: window, clientX: x, clientY: y, detail: count, buttons };
        const pointerKind = {mousedown: 'pointerdown', mouseup: 'pointerup', mousemove: 'pointermove',
            mouseover: 'pointerover'}[kind];
        if (pointerKind) el.dispatchEvent(new PointerEvent(pointerKind, {
            ...init, pointerType: 'mouse', pointerId: 1, isPrimary: true
        }));
        el.dispatchEvent(new MouseEvent(kind, init));
    }
"#;

fn snapshot(view: Retained<WKWebView>, job: Job, document: u64, mtm: MainThreadMarker) {
    crate::review_preview::snapshot(&view, mtm, move |image| {
        let result = image
            .and_then(encode_image)
            .ok_or_else(|| "WebKit could not produce a bounded tab snapshot.".into());
        job.finish(Some(document), result);
    });
}

fn encode_image(image: &NSImage) -> Option<Value> {
    let tiff = image
        .TIFFRepresentation()
        .filter(|data| data.len() < 24 * 1024 * 1024)?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let png = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())?
    };
    if png.len() > 2_900_000 {
        return None;
    }
    Some(json!({
        "width": rep.pixelsWide(), "height": rep.pixelsHigh(),
        "image_png_base64": png.base64EncodedStringWithOptions(NSDataBase64EncodingOptions::empty()).to_string()
    }))
}

fn cookies(view: Retained<WKWebView>, job: Job, document: u64) {
    let Some(url) = current_url(&view).and_then(|url| url::Url::parse(&url).ok()) else {
        return after(Duration::ZERO, move || {
            job.finish(Some(document), Err(UNAVAILABLE.into()))
        });
    };
    let Some(host) = url.host_str().map(str::to_owned) else {
        return after(Duration::ZERO, move || {
            job.finish(
                Some(document),
                Err("Cookies require an HTTP(S) page.".into()),
            )
        });
    };
    let store = unsafe { view.configuration().websiteDataStore().httpCookieStore() };
    let handler = RcBlock::new(
        move |cookies: std::ptr::NonNull<NSArray<objc2_foundation::NSHTTPCookie>>| {
            let cookies = unsafe { cookies.as_ref() };
            let matching: Vec<_> = cookies.iter().filter_map(|cookie| {
            let domain = cookie.domain().to_string().to_ascii_lowercase();
            let cookie_path = cookie.path().to_string();
            let domain_matches = if let Some(suffix) = domain.strip_prefix('.') {
                host == suffix || host.strip_suffix(suffix).is_some_and(|prefix| prefix.ends_with('.'))
            } else {
                host == domain
            };
            let path_matches = url.path() == cookie_path || url.path().strip_prefix(&cookie_path)
                .is_some_and(|tail| cookie_path.ends_with('/') || tail.starts_with('/'));
            if !domain_matches || !path_matches || (cookie.isSecure() && url.scheme() != "https") {
                return None;
            }
            Some(json!({"name": cookie.name().to_string(), "value": cookie.value().to_string(),
                "domain": domain, "path": cookie_path, "secure": cookie.isSecure(), "http_only": cookie.isHTTPOnly()}))
        }).take(100).collect();
            job.finish(
                Some(document),
                Ok(json!({"origin": url.origin().ascii_serialization(), "cookies": matching})),
            );
        },
    );
    unsafe { store.getAllCookies(&handler) };
}

#[derive(Clone, Copy, Deserialize)]
struct Point {
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
struct GesturePoints {
    first: Point,
    last: Option<Point>,
}

fn prepare_gesture(
    view: Retained<WKWebView>,
    job: Job,
    document: u64,
    action: AgentAction,
    mtm: MainThreadMarker,
) {
    let point = match &action {
        AgentAction::Drag { from, to } => format!(
            "const last = point({}, false); return {{ first: point({}, false), last }};",
            json!(to),
            json!(from)
        ),
        AgentAction::Click { target }
        | AgentAction::DoubleClick { target }
        | AgentAction::Hover { target }
        | AgentAction::Type { target, .. }
        | AgentAction::Select { target, .. } => {
            format!("return {{ first: point({}) }};", json!(target))
        }
        AgentAction::Upload { target, .. } => format!(
            r#"
            const target = {};
            if (!element(target).matches('input[type=file]:not(:disabled)'))
                throw new Error('Upload target must be an enabled file input.');
            return {{first: point(target)}};
        "#,
            json!(target)
        ),
        AgentAction::Scroll {
            target: Some(target),
            ..
        } => format!("return {{ first: point({}, false) }};", json!(target)),
        AgentAction::Scroll { target: None, .. } => {
            "return {first: {x: innerWidth / 2, y: innerHeight / 2}};".into()
        }
        _ => unreachable!("only gesture actions are passed here"),
    };
    let retained = view.clone();
    run_js(
        &view,
        &format!("{DOM}\n{point}"),
        false,
        mtm,
        move |result| {
            let points = match result.and_then(|data| {
                serde_json::from_value::<GesturePoints>(data).map_err(|error| error.to_string())
            }) {
                Ok(points) => points,
                Err(error) => return job.finish(Some(document), Err(error)),
            };
            let visible = with_controller(|controller| {
                job.check(controller, Some(document))?;
                Ok::<_, &'static str>(controller.show_agent_pointer(
                    &job.tab,
                    &retained,
                    points.first,
                    false,
                ))
            })
            .unwrap_or(Err(UNAVAILABLE));
            let delay = match visible {
                Ok(true) => Duration::from_millis(185),
                Ok(false) => Duration::ZERO,
                Err(error) => return job.finish(Some(document), Err(error.into())),
            };
            after(delay, move || {
                revalidate_gesture(retained, job, document, action, points, mtm);
            });
        },
    );
}

fn revalidate_gesture(
    view: Retained<WKWebView>,
    job: Job,
    document: u64,
    action: AgentAction,
    points: GesturePoints,
    mtm: MainThreadMarker,
) {
    let checked = with_controller(|controller| job.check(controller, Some(document)))
        .unwrap_or(Err(UNAVAILABLE));
    if let Err(error) = checked {
        return job.finish(Some(document), Err(error.into()));
    }
    let test = |target: &AgentTarget, original: Point| {
        if matches!(target, AgentTarget::Ref { .. }) {
            format!("same({}, {}, {})", json!(target), original.x, original.y)
        } else {
            "true".into()
        }
    };
    let condition = match &action {
        AgentAction::Click { target }
        | AgentAction::DoubleClick { target }
        | AgentAction::Hover { target } => test(target, points.first),
        AgentAction::Drag { from, to } => {
            format!(
                "{} && {}",
                test(from, points.first),
                test(to, points.last.unwrap_or(points.first))
            )
        }
        _ => "true".into(),
    };
    if condition == "true" {
        return perform_gesture(view, job, document, action, points, mtm);
    }
    let script = format!(
        r#"{DOM}
        function same(target, x, y) {{
            const now = point(target, false);
            return Math.abs(now.x - x) <= 1 && Math.abs(now.y - y) <= 1;
        }}
        return {condition};
    "#
    );
    let retained = view.clone();
    run_js(&view, &script, false, mtm, move |result| match result {
        Ok(Value::Bool(true)) => perform_gesture(retained, job, document, action, points, mtm),
        Ok(_) => job.finish(
            Some(document),
            Err("The target moved before input. Refresh the snapshot.".into()),
        ),
        Err(error) => job.finish(Some(document), Err(error)),
    });
}

fn perform_gesture(
    view: Retained<WKWebView>,
    job: Job,
    document: u64,
    action: AgentAction,
    points: GesturePoints,
    mtm: MainThreadMarker,
) {
    let point = points.first;
    let native = with_controller(|controller| {
        job.check(controller, Some(document))?;
        let displayed = controller.active_tab_id.as_deref() == Some(job.tab.as_str())
            || controller.split_tab_id.as_deref() == Some(job.tab.as_str());
        // A mini-player or an unrelated window is not the page card.
        let displayed = displayed
            && view
                .window()
                .is_some_and(|window| std::ptr::eq(&*window, &*controller.window));
        if displayed
            && !matches!(
                action,
                AgentAction::Hover { .. } | AgentAction::Select { .. } | AgentAction::Scroll { .. }
            )
        {
            controller.show_agent_pointer(&job.tab, &view, point, true);
            if let Some(last) = points.last {
                controller.show_agent_pointer(&job.tab, &view, last, false);
            }
        }
        Ok::<_, &'static str>(displayed)
    })
    .unwrap_or(Err(UNAVAILABLE));
    let native = match native {
        Ok(native) => native,
        Err(error) => return job.finish(Some(document), Err(error.into())),
    };
    let script = match &action {
        AgentAction::Click { .. } | AgentAction::DoubleClick { .. } if native => {
            let count = if matches!(action, AgentAction::DoubleClick { .. }) {
                2
            } else {
                1
            };
            if !click(&view, point, count) {
                return job.finish(
                    None,
                    Err("The point could not be dispatched to WebKit.".into()),
                );
            }
            return job.finish(None, Ok(json!({"input": "native", "click_count": count})));
        }
        AgentAction::Hover { .. } if native => {
            let ok = mouse_event(&view, point, NSEventType::MouseMoved, 0);
            return job.finish(None, input_result(ok, "native"));
        }
        AgentAction::Drag { .. } if native => {
            let Some(last) = points.last else {
                return job.finish(None, Err("Missing drag destination.".into()));
            };
            let ok = mouse_event(&view, point, NSEventType::LeftMouseDown, 1);
            for step in 1..=12 {
                let t = f64::from(step) / 12.0;
                let position = Point {
                    x: point.x + (last.x - point.x) * t,
                    y: point.y + (last.y - point.y) * t,
                };
                mouse_event(&view, position, NSEventType::LeftMouseDragged, 1);
            }
            let released = mouse_event(&view, last, NSEventType::LeftMouseUp, 1);
            return job.finish(None, input_result(ok && released, "native"));
        }
        AgentAction::Upload { target, path } => {
            if !native {
                return job.finish(
                    Some(document),
                    Err("Activate the tab before uploading a file.".into()),
                );
            }
            let path = Path::new(path);
            if !path.is_absolute() {
                return job.finish(Some(document), Err("Upload path must be absolute.".into()));
            }
            let Some(path) = path.canonicalize().ok().filter(|path| path.is_file()) else {
                return job.finish(
                    Some(document),
                    Err("The upload path must identify a readable regular file.".into()),
                );
            };
            let Some(path) = path.to_str() else {
                return job.finish(
                    Some(document),
                    Err("The upload path must be valid UTF-8.".into()),
                );
            };
            let url = NSURL::fileURLWithPath(&NSString::from_str(path));
            let view_for_click = view.clone();
            let script = format!(
                "{DOM}\nconst el = hit({}, {}); return el === element({}) && el.matches('input[type=file]:not(:disabled)');",
                point.x,
                point.y,
                json!(target)
            );
            run_js(&view, &script, false, mtm, move |result| {
                let available = with_controller(|controller| job.check(controller, Some(document)))
                    .is_some_and(|result| result.is_ok());
                if !matches!(result, Ok(Value::Bool(true))) || !available {
                    return job.finish(
                        Some(document),
                        Err("The file input moved or is inaccessible.".into()),
                    );
                }
                let pending = PendingUpload {
                    job: job.clone(),
                    view: Weak::from(&*view_for_click),
                    document,
                    url: Some(url),
                };
                let accepted = UPLOAD.with(|slot| {
                    let mut slot = slot.borrow_mut();
                    if slot.is_some() {
                        return false;
                    }
                    *slot = Some(pending);
                    true
                });
                if !accepted {
                    return job.finish(
                        Some(document),
                        Err("A file picker is already in flight.".into()),
                    );
                }
                click(&view_for_click, point, 1);
                after(Duration::from_millis(900), move || {
                    let expired = UPLOAD.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        if slot
                            .as_ref()
                            .is_some_and(|pending| pending.job.id == job.id)
                        {
                            slot.take().is_some()
                        } else {
                            false
                        }
                    });
                    if expired {
                        job.finish(
                            Some(document),
                            Err("WebKit did not open a file picker for the target.".into()),
                        );
                    }
                });
            });
            return;
        }
        AgentAction::Type { target, text } => format!(
            r#"
            const el = element({});
            if (!el.matches('input:not([type=file]):not(:disabled):not([readonly]), textarea:not(:disabled):not([readonly])')
                && !el.isContentEditable) throw new Error('Target is not editable.');
            el.focus({{preventScroll: true}});
            if (!document.execCommand('insertText', false, {})) throw new Error('WebKit could not insert text.');
            return {{input: 'webkit_editing'}};
        "#,
            json!(target),
            json!(text)
        ),
        AgentAction::Select { target, value } => format!(
            r#"
            const el = element({});
            if (!el.matches('select:not(:disabled)')) throw new Error('Target is not an enabled select.');
            const option = Array.from(el.options).find(option => option.value === {} && !option.matches(':disabled'));
            if (!option) throw new Error('The option is absent or disabled.');
            el.value = option.value;
            el.dispatchEvent(new Event('input', {{bubbles: true, composed: true}}));
            el.dispatchEvent(new Event('change', {{bubbles: true}}));
            return {{value: el.value, input: 'dom'}};
        "#,
            json!(target),
            json!(value)
        ),
        AgentAction::Scroll { target, dx, dy } => {
            let start = if target.is_some() {
                format!("element({})", json!(target))
            } else {
                "null".into()
            };
            format!(
                r#"
                let el = {start};
                const x = {}, y = {};
                while (el) {{
                    const style = getComputedStyle(el);
                    if ((x && /(auto|scroll)/.test(style.overflowX) && el.scrollWidth > el.clientWidth)
                     || (y && /(auto|scroll)/.test(style.overflowY) && el.scrollHeight > el.clientHeight)) break;
                    el = el.parentElement || el.getRootNode()?.host;
                }}
                (el || window).scrollBy({{left: x, top: y, behavior: 'instant'}});
                return {{input: 'dom', x: (el || window).scrollLeft ?? window.scrollX,
                    y: (el || window).scrollTop ?? window.scrollY}};
            "#,
                dx.unwrap_or(0.0).clamp(-100000.0, 100000.0),
                dy.unwrap_or(0.0).clamp(-100000.0, 100000.0)
            )
        }
        // Displayed tabs use AppKit pointer events. Detached tabs use DOM events with the same target.
        AgentAction::Click { target }
        | AgentAction::DoubleClick { target }
        | AgentAction::Hover { target } => {
            let events = match action {
                AgentAction::Hover { .. } => {
                    "mouse(el, x, y, 'mouseover', 0); mouse(el, x, y, 'mousemove', 0);"
                }
                AgentAction::DoubleClick { .. } => {
                    "for (const n of [1,2]) { mouse(el, x, y, 'mousedown', n, 1); mouse(el, x, y, 'mouseup', n); mouse(el, x, y, 'click', n); } mouse(el, x, y, 'dblclick', 2);"
                }
                _ => {
                    "mouse(el, x, y, 'mousedown', 1, 1); el.focus?.({preventScroll: true}); mouse(el, x, y, 'mouseup'); mouse(el, x, y, 'click');"
                }
            };
            format!(
                "const {{x, y}} = point({}, false); const el = hit(x, y); {events} return {{input: 'dom'}};",
                json!(target)
            )
        }
        AgentAction::Drag { from, to } => format!(
            r#"
            const a = point({}, false), b = point({}, false);
            const first = hit(a.x, a.y), last = hit(b.x, b.y), transfer = new DataTransfer();
            const drag = (el, kind, p) => el.dispatchEvent(new DragEvent(kind, {{
                bubbles: true, cancelable: true, composed: true, dataTransfer: transfer,
                clientX: p.x, clientY: p.y
            }}));
            mouse(first, a.x, a.y, 'mousedown', 1, 1);
            drag(first, 'dragstart', a);
            drag(last, 'dragenter', b);
            drag(last, 'dragover', b);
            drag(last, 'drop', b);
            drag(first, 'dragend', b);
            mouse(last, b.x, b.y, 'mouseup');
            return {{input: 'dom'}};
        "#,
            json!(from),
            json!(to)
        ),
        _ => return job.finish(Some(document), Err("Unsupported gesture.".into())),
    };
    let script = format!("{DOM}\n{script}");
    run_js(&view, &script, false, mtm, move |result| {
        job.finish(Some(document), result)
    });
}

fn input_result(ok: bool, input: &str) -> Result<Value, String> {
    if ok {
        Ok(json!({"input": input}))
    } else {
        Err("Could not dispatch the WebKit input event.".into())
    }
}

fn click(view: &WKWebView, point: Point, count: isize) -> bool {
    mouse_event(view, point, NSEventType::MouseMoved, 0);
    for press in 1..=count {
        if !mouse_event(view, point, NSEventType::LeftMouseDown, press)
            || !mouse_event(view, point, NSEventType::LeftMouseUp, press)
        {
            return false;
        }
    }
    true
}

fn mouse_event(view: &WKWebView, point: Point, kind: NSEventType, count: isize) -> bool {
    let Some(window) = view.window() else {
        return false;
    };
    let local = crate::agent_overlay::view_point(view, point.x, point.y);
    let at = view.convertPoint_toView(local, None);
    let Some(event) = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind, at, NSEventModifierFlags::empty(), uptime(), window.windowNumber(), None, 0, count, 0.0,
    ) else { return false };
    match kind {
        NSEventType::LeftMouseDown => view.mouseDown(&event),
        NSEventType::LeftMouseUp => view.mouseUp(&event),
        NSEventType::LeftMouseDragged => view.mouseDragged(&event),
        _ => view.mouseMoved(&event),
    }
    true
}

fn uptime() -> f64 {
    objc2_foundation::NSProcessInfo::processInfo().systemUptime()
}

fn press(view: &WKWebView, job: &Job, document: u64, key: &str, modifiers: &[AgentModifier]) {
    let status = with_controller(|controller| {
        job.check(controller, Some(document))?;
        if controller.active_tab_id.as_deref() != Some(&job.tab)
            && controller.split_tab_id.as_deref() != Some(&job.tab)
        {
            return Err("Activate the tab before pressing native keys.");
        }
        Ok(())
    })
    .unwrap_or(Err(UNAVAILABLE));
    if let Err(error) = status {
        return job.finish(Some(document), Err(error.into()));
    }
    let Some(window) = view.window() else {
        return job.finish(Some(document), Err(UNAVAILABLE.into()));
    };
    let (characters, code) = match key {
        "Enter" => ("\r", 36),
        "Tab" => ("\t", 48),
        "Escape" => ("\u{1b}", 53),
        "Space" => (" ", 49),
        "Backspace" => ("\u{7f}", 51),
        "Delete" => ("\u{f728}", 117),
        "ArrowUp" => ("\u{f700}", 126),
        "ArrowDown" => ("\u{f701}", 125),
        "ArrowLeft" => ("\u{f702}", 123),
        "ArrowRight" => ("\u{f703}", 124),
        "Home" => ("\u{f729}", 115),
        "End" => ("\u{f72b}", 119),
        "PageUp" => ("\u{f72c}", 116),
        "PageDown" => ("\u{f72d}", 121),
        key if key.chars().count() == 1 => {
            const CODES: &[u8] = b"asdfhgzxcv\0bqwerty123465=97-80]ou[ip\0lj'k;\\,/nm.`";
            let code = CODES
                .iter()
                .position(|byte| Some(*byte) == key.to_ascii_lowercase().bytes().next())
                .filter(|_| key.is_ascii())
                .unwrap_or(0) as u16;
            (key, code)
        }
        _ => return job.finish(Some(document), Err("Unsupported key name.".into())),
    };
    let keys = NSString::from_str(characters);
    let mut flags = NSEventModifierFlags::empty();
    for modifier in modifiers {
        flags |= match modifier {
            AgentModifier::Shift => NSEventModifierFlags::Shift,
            AgentModifier::Control => NSEventModifierFlags::Control,
            AgentModifier::Option => NSEventModifierFlags::Option,
            AgentModifier::Command => NSEventModifierFlags::Command,
        };
    }
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let Some(event) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind, CGPoint::ZERO, flags, uptime(), window.windowNumber(), None, &keys, &keys, false, code,
        ) else { return job.finish(None, input_result(false, "native")) };
        if kind == NSEventType::KeyDown {
            view.keyDown(&event);
        } else {
            view.keyUp(&event);
        }
    }
    job.finish(None, input_result(true, "native"));
}

fn cancel_pending_upload() {
    UPLOAD.with(|cell| {
        if let Some(pending) = cell.borrow_mut().as_mut() {
            pending.url = None;
        }
    });
}

pub(crate) fn complete_agent_upload(
    tab: &str,
    view: &WKWebView,
    document: u64,
    main_frame: bool,
    completion: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
) -> bool {
    let pending = UPLOAD.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().is_some_and(|pending| {
            pending.job.tab == tab
                && pending
                    .view
                    .load()
                    .is_some_and(|old| std::ptr::eq(&*old, view))
        }) {
            slot.take()
        } else {
            None
        }
    });
    let Some(pending) = pending else { return false };
    let url = pending.url.filter(|_| {
        main_frame && document == pending.document && Instant::now() < pending.job.reply.deadline
    });
    let allowed = url.is_some();
    match url {
        Some(url) => {
            let files = NSArray::from_retained_slice(&[url]);
            completion.call((Retained::as_ptr(&files).cast_mut(),));
        }
        None => completion.call((std::ptr::null_mut(),)),
    }
    after(Duration::ZERO, move || {
        pending
            .job
            .finish(Some(document), input_result(allowed, "native_file_picker"))
    });
    true
}

pub(crate) fn observe_agent_download(tab: &str, download: &WKDownload) {
    let Some(url) = (unsafe {
        download
            .originalRequest()
            .and_then(|request| request.URL())
            .and_then(|url| url.absoluteString())
    }) else {
        return;
    };
    let url = url.to_string();
    let name = url::Url::parse(&url)
        .ok()
        .and_then(|url| Some(url.path_segments()?.next_back()?.to_owned()))
        .unwrap_or_default();
    let progress = unsafe { msg_send![download, progress] };
    DOWNLOADS.with(|downloads| {
        let mut downloads = downloads.borrow_mut();
        if downloads.len() >= 100 {
            downloads.pop_front();
        }
        downloads.push_back(ObservedDownload {
            tab: tab.to_owned(),
            url,
            name,
            progress,
        });
    });
}

fn observed_downloads(tab: &str) -> Vec<Value> {
    DOWNLOADS.with(|downloads| downloads.borrow().iter().rev().filter(|entry| entry.tab == tab).map(|entry| {
        json!({
            "name_hint": entry.name,
            "url": entry.url,
            "fraction_completed": entry.progress.as_ref().map(|progress| progress.fractionCompleted()),
            "cancelled": entry.progress.as_ref().map(|progress| progress.isCancelled()),
        })
    }).collect())
}

#[cfg(test)]
mod grant_tests {
    use super::*;
    #[test]
    fn scoped_grants_expire_on_origin_change() {
        let mut control = AgentControl::default();
        control.grants.insert(
            "tab".into(),
            (grant_origin("https://example.com/a").unwrap(), false),
        );
        assert_eq!(control.allowed("tab", "https://example.com/b"), Some(false));
        assert_eq!(control.allowed("tab", "http://example.com/"), None);
        assert_eq!(control.allowed("tab", "https://example.com:9000/"), None);
        control.origin_changed("tab", "https://example.org");
        assert_eq!(control.allowed("tab", "https://example.com/"), None);
        assert!(readable(&AgentAction::Snapshot));
        assert!(!readable(&AgentAction::CloseTab));
        assert!(!readable(&AgentAction::Reload));
    }
}
