//! Authenticated direct-browser API and composer control for pingdotgg/t3code v0.1.13
//! (bc0f04da94f64b5e487c598761a43b4cf06b2ac9) and v0.1.14.
//! The probe never loads the T3 app or exposes a script-message handler.
//! Authentication stays in the origin's WebKit store.
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSDictionary, NSError, NSObject, NSObjectProtocol, NSString, NSURL};
use objc2_web_kit::{
    WKContentWorld, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore,
};
use serde::{Deserialize, Serialize};
use url::Url;

const DESCRIPTOR: &str = "/.well-known/t3/environment";
const MAX_RESULT_BYTES: usize = 600_000;

// Contracts: packages/contracts/src/{environmentHttp,environment,orchestrationV2}.ts.
// This sends two fixed GETs, with no redirects. Only menu metadata leaves the probe world.
const READ_THREADS: &str = r#"
const result = (kind) => JSON.stringify({kind});
if (location.origin !== expectedOrigin || location.pathname !== '/.well-known/t3/environment') {
    return result('unavailable');
}
const controller = new AbortController();
const deadline = setTimeout(() => controller.abort(), 20000);
const read = (path, headers) => fetch(path, {
    method: 'GET', mode: 'same-origin', credentials: 'same-origin', redirect: 'error',
    cache: 'no-store', signal: controller.signal, headers,
});
async function readJson(response, maxBytes) {
    if (!/^application\/json\b/i.test(response.headers.get('content-type') || '')) throw new Error();
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    const fragments = [];
    let size = 0;
    for (;;) {
        const {done, value} = await reader.read();
        if (done) break;
        size += value.byteLength;
        if (size > maxBytes) {
            controller.abort();
            throw new Error();
        }
        fragments.push(decoder.decode(value, {stream: true}));
    }
    fragments.push(decoder.decode());
    return JSON.parse(fragments.join(''));
}
const label = (value, limit) => typeof value === 'string'
    ? value.replace(/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/g, ' ').trim().slice(0, limit)
    : '';
const id = (value) => typeof value === 'string' && value.length > 0 && value.length <= 256;
try {
    const metadata = await read('/.well-known/t3/environment');
    if (metadata.status !== 200) return result('unsupported');
    const descriptor = await readJson(metadata, 65536);
    if (!id(descriptor.environmentId) || !['0.1.13', '0.1.14'].includes(descriptor.serverVersion)
        || descriptor.orchestrationProtocolVersion !== 2) return result('unsupported');
    const response = await read('/api/orchestration/shell?omitIdleSubagents=1&omitOlderSettled=1', {
        'x-t3-orchestration-protocol': '2',
    });
    if (response.status === 401) return result('pairing');
    if (response.status === 403) return result('forbidden');
    if (response.status !== 200) return result('unavailable');
    const shell = await readJson(response, 16 * 1024 * 1024);
    if (shell.schemaVersion !== 2 || !Array.isArray(shell.projects) || !Array.isArray(shell.threads)) {
        return result('unsupported');
    }
    const projects = new Map(shell.projects.map((project) => [project.id, label(project.title, 150)]));
    const W = typeof watch === 'string' && watch ? JSON.parse(watch) : null;
    if (W) {
        // Velox follows the threads its comments became (velox_core::comments::ThreadState)
        const at = (value) => typeof value === 'string' ? value : undefined;
        const running = ['preparing', 'queued', 'starting', 'running', 'waiting'];
        const ids = new Set(Array.isArray(W.ids) ? W.ids : []);
        const since = Number(W.since) || 0;
        const project = typeof W.project === 'string' ? W.project : '';
        const live = shell.threads.filter((thread) => id(thread.id) && thread.archivedAt == null && thread.deletedAt == null
            && thread.lineage && thread.lineage.relationshipToParent !== 'subagent' && !thread.lineage.sideChat
            && !thread.lineage.workflowStep && thread.delegatedFrom == null);
        const inProject = (thread) => project !== '' && (projects.get(thread.projectId) || '').toLowerCase() === project;
        const recent = live.filter(inProject).sort((a, b) => String(b.updatedAt).localeCompare(String(a.updatedAt))).slice(0, 12);
        const picked = new Map();
        for (const thread of live) {
            if (ids.has(thread.id) || (since > 0 && Date.parse(thread.createdAt) >= since)) picked.set(thread.id, thread);
        }
        for (const thread of recent) picked.set(thread.id, thread);
        const message = (thread) => thread.latestVisibleMessage && thread.latestVisibleMessage.role === 'assistant'
            ? label(thread.latestVisibleMessage.text, 1200) || undefined : undefined;
        const states = Array.from(picked.values()).slice(0, 200).map((thread) => ({
            id: thread.id,
            title: label(thread.title, 240) || 'Untitled thread',
            project: projects.get(thread.projectId) || undefined,
            status: label(thread.status, 32) || undefined,
            active: thread.activityRunStatus != null || running.includes(thread.status),
            needsYou: thread.pendingRuntimeRequest != null || thread.hasActionableProposedPlan === true,
            created: at(thread.createdAt),
            completed: at(thread.latestRunCompletedAt),
            userAt: at(thread.latestUserMessageAt),
            updated: at(thread.updatedAt),
            message: message(thread),
            error: label(thread.lastError, 600) || undefined,
        }));
        return JSON.stringify({kind: 'watch', environmentId: descriptor.environmentId, states,
            recent: recent.map((thread) => thread.id)});
    }
    const rank = (status) => ['queued', 'preparing', 'starting', 'running', 'waiting'].includes(status) ? 1 : 0;
    const rows = shell.threads.filter((thread) => id(thread.id) && thread.archivedAt == null
        && thread.deletedAt == null && thread.lineage && thread.lineage.relationshipToParent !== 'subagent'
        && !thread.lineage.sideChat && !thread.lineage.workflowStep && thread.delegatedFrom == null)
        .map((thread) => ({
            id: thread.id,
            title: label(thread.title, 240) || 'Untitled thread',
            status: label(thread.activityRunStatus || thread.status, 32) || undefined,
            project: projects.get(thread.projectId) || undefined,
            updated: typeof thread.updatedAt === 'string' ? thread.updatedAt : '',
        }));
    rows.sort((a, b) => rank(b.status) - rank(a.status) || b.updated.localeCompare(a.updated));
    return JSON.stringify({kind: 'ready', environmentId: descriptor.environmentId,
        environment: label(descriptor.label, 150),
        hasProjects: shell.projects.some((project) => project.archivedAt == null),
        threads: rows.slice(0, 100).map(({updated, ...row}) => row),
    });
} catch {
    return result('unavailable');
} finally {
    clearTimeout(deadline);
}
"#;

// This invokes the release's sidebar action (SidebarThreadHeader.tsx / Sidebar.tsx),
// keeping its project picker and draft behavior. The empty workspace action lives in
// NoProjectsHero.tsx. There is no prompt, input filling, or provider call here.
const OPEN_COMPOSER: &str = r#"
if (location.origin !== expectedOrigin || location.pathname === '/pair') return 'unavailable';
if (location.pathname.startsWith('/draft/') && emptyWorkspace) return 'opened';
const usable = (node) => !node.disabled && node.getClientRects().length > 0;
const selector = emptyWorkspace
    ? 'main button:has(svg.lucide-message-square-dashed)'
    : 'button[data-sidebar="menu-button"]:has(svg.lucide-square-pen)';
const buttons = Array.from(document.querySelectorAll(selector)).filter(usable);
if (buttons.length === 1) {
    buttons[0].click();
    return 'opened';
}
if (!emptyWorkspace && !globalThis.veloxT3SidebarToggled) {
    const toggle = document.querySelector('[data-sidebar-control] button[data-sidebar="trigger"][aria-pressed="false"]');
    if (toggle && usable(toggle)) {
        toggle.click();
        globalThis.veloxT3SidebarToggled = true;
    }
}
return 'waiting';
"#;

pub enum ComposerResult {
    Opened,
    Waiting,
    Unavailable,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Thread {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Snapshot {
    Ready {
        #[serde(rename = "environmentId")]
        environment_id: String,
        environment: String,
        #[serde(rename = "hasProjects")]
        has_projects: bool,
        threads: Vec<Thread>,
    },
    /// Watch mode: the states of followed and recent project threads
    Watch {
        #[serde(rename = "environmentId")]
        environment_id: String,
        states: Vec<velox_core::comments::ThreadState>,
        /// Ids of the workspace project's latest threads, newest first
        #[serde(default)]
        recent: Vec<String>,
    },
    Pairing,
    Forbidden,
    Offline,
    Unavailable,
    Unsupported,
}

pub fn direct_thread_url(origin: &str, environment: &str, id: &str) -> Option<Url> {
    let mut url = Url::parse(origin).ok()?;
    let encode = |segment: &str| {
        url::form_urlencoded::byte_serialize(segment.as_bytes()).collect::<String>()
    };
    url.set_path(&format!("/{}/{}", encode(environment), encode(id)));
    let parsed = velox_core::t3::ThreadLink::parse(url.as_str(), &[origin.to_owned()])?;
    (parsed.environment_id == environment && parsed.thread_id == id).then_some(url)
}

pub fn local_store(
    mtm: MainThreadMarker,
    identifier: &str,
) -> Option<Retained<WKWebsiteDataStore>> {
    let uuid = objc2_foundation::NSUUID::initWithUUIDString(
        objc2_foundation::NSUUID::alloc(),
        &NSString::from_str(identifier),
    )?;
    Some(unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&uuid, mtm) })
}

pub struct Probe {
    pub view: Retained<WKWebView>,
    _delegate: Retained<ProbeDelegate>,
    url: Url,
}

struct ProbeState {
    url: String,
    origin: String,
    generation: u64,
    /// JSON arguments for watch mode; empty for the T3 menu
    watch: String,
}

fn deliver(generation: u64, watching: bool, snapshot: Snapshot) {
    if watching {
        crate::app::on_t3_watch_result(generation, snapshot);
    } else {
        crate::app::on_t3_probe_result(generation, snapshot);
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxT3ProbeDelegate"]
    #[ivars = ProbeState]
    struct ProbeDelegate;

    unsafe impl NSObjectProtocol for ProbeDelegate {}

    unsafe impl WKNavigationDelegate for ProbeDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allowed = unsafe {
                action
                    .targetFrame()
                    .is_some_and(|frame| frame.isMainFrame())
                    && !action.shouldPerformDownload()
                    && action.request().URL().is_some_and(|url| self.allows(&url))
            };
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            decision: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let allowed = unsafe {
                let resource = response.response();
                response.isForMainFrame()
                    && response.canShowMIMEType()
                    && resource.URL().is_some_and(|url| self.allows(&url))
                    && resource
                        .MIMEType()
                        .is_some_and(|mime| mime.to_string() == "application/json")
            };
            decision.call((if allowed {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Cancel
            },));
            if !allowed {
                deliver(self.ivars().generation, !self.ivars().watch.is_empty(), Snapshot::Unsupported);
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, view: &WKWebView, _navigation: Option<&WKNavigation>) {
            if !unsafe { view.URL() }.is_some_and(|url| self.allows(&url)) {
                return;
            }
            let generation = self.ivars().generation;
            let watching = !self.ivars().watch.is_empty();
            let origin = NSString::from_str(&self.ivars().origin);
            let watch = NSString::from_str(&self.ivars().watch);
            let args = NSDictionary::from_slices(
                &[&*NSString::from_str("expectedOrigin"), &*NSString::from_str("watch")],
                &[&***origin, &***watch],
            );
            isolated_script(view, self.mtm(), READ_THREADS, &args, move |result| {
                let snapshot = result
                    .filter(|s| s.len() <= MAX_RESULT_BYTES)
                    .and_then(|s| serde_json::from_str::<Snapshot>(&s).ok())
                    .unwrap_or(Snapshot::Unavailable);
                deliver(generation, watching, snapshot);
            });
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn provisional_failure(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.report_failure(error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn navigation_failure(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.report_failure(error);
        }
    }
);

impl ProbeDelegate {
    fn allows(&self, url: &NSURL) -> bool {
        url.absoluteString()
            .is_some_and(|value| value.to_string() == self.ivars().url)
    }

    fn report_failure(&self, error: &NSError) {
        if error.code() != -999 {
            deliver(self.ivars().generation, !self.ivars().watch.is_empty(), Snapshot::Offline);
        }
    }
}

impl Probe {
    pub fn new(
        mtm: MainThreadMarker,
        origin: &str,
        generation: u64,
        store: &WKWebsiteDataStore,
        watch: Option<String>,
    ) -> Option<Self> {
        let url = Url::parse(origin).ok()?.join(DESCRIPTOR).ok()?;
        unsafe {
            let delegate: Retained<ProbeDelegate> = msg_send![
                super(ProbeDelegate::alloc(mtm).set_ivars(ProbeState {
                    url: url.to_string(),
                    origin: origin.to_owned(),
                    generation,
                    watch: watch.unwrap_or_default(),
                })),
                init
            ];
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(store);
            let view = WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                CGRect::ZERO,
                &config,
            );
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            Some(Self {
                view,
                _delegate: delegate,
                url,
            })
        }
    }

    pub fn load(&self) {
        if let Some(request) = crate::t3_panel::request(&self.url) {
            unsafe { self.view.loadRequest(&request) };
        }
    }
}

fn isolated_script(
    view: &WKWebView,
    mtm: MainThreadMarker,
    script: &str,
    arguments: &NSDictionary<NSString>,
    callback: impl Fn(Option<String>) + 'static,
) {
    let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
        let value = unsafe { result.as_ref() }
            .filter(|_| error.is_null())
            .and_then(|result| result.downcast_ref::<NSString>())
            .map(ToString::to_string);
        callback(value);
    });
    unsafe {
        let world =
            WKContentWorld::worldWithName(&NSString::from_str("Velox T3 Direct Client"), mtm);
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(script),
            Some(arguments),
            None,
            &world,
            Some(&block),
        );
    }
}

pub fn open_composer(
    view: &WKWebView,
    mtm: MainThreadMarker,
    origin: &str,
    empty_workspace: bool,
    callback: impl Fn(ComposerResult) + 'static,
) {
    let origin = NSString::from_str(origin);
    let empty = objc2_foundation::NSNumber::new_bool(empty_workspace);
    let arguments = NSDictionary::from_slices(
        &[
            &*NSString::from_str("expectedOrigin"),
            &*NSString::from_str("emptyWorkspace"),
        ],
        &[&***origin, &***empty],
    );
    isolated_script(view, mtm, OPEN_COMPOSER, &arguments, move |result| {
        callback(match result.as_deref() {
            Some("opened") => ComposerResult::Opened,
            Some("waiting") => ComposerResult::Waiting,
            _ => ComposerResult::Unavailable,
        });
    });
}
