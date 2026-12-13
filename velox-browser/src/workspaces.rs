//! Workspace switcher and "New workspace" modal. One transparent overlay web view covers
//! the window while either is open; the page draws the dropdown or the centred modal.
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_foundation::CGRect;
use objc2_foundation::{
    NSData, NSDictionary, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSString, NSURL,
    NSURLRequest,
};
use objc2_web_kit::{
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKScriptMessage,
    WKScriptMessageHandler, WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use serde::{Deserialize, Serialize};

const SCHEME: &str = "velox-workspaces";
const PANEL_URL: &str = "velox-workspaces://overlay/index.html";
const HTML: &str = include_str!("../assets/workspaces.html");
const MAX_MESSAGE: usize = 8_192;

#[derive(Deserialize, Debug)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Message {
    Ready,
    Close,
    Switch { id: String },
    OpenCreate,
    LoadRepos,
    PickFolder,
    Create {
        name: String,
        color: String,
        #[serde(default)]
        github: String,
        #[serde(default)]
        path: String,
    },
    Settings,
    Delete { id: String },
    OpenAgent { id: String },
    BindAgent { id: String, workspace: String },
    ToggleCrop { key:String },
    SendDraft { key: String, id: String, sections: Vec<String>, copy: bool },
    RefreshAgents,
    OpenT3,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Switcher,
    Create,
    Agents,
    Handoff,
}

#[derive(Serialize, Clone)]
pub struct Agent {
    pub id: String,
    pub title: String,
    pub status: crate::t3_live::AgentStatus,
    pub project: Option<String>,
    pub workspace: Option<String>,
    pub suggestion: Option<String>,
    pub branch: Option<String>,
    pub checkout: Option<String>,
    pub unread: bool,
    pub waiting: bool,
}

#[derive(Serialize)]
pub struct Evidence {
    pub id: &'static str,
    pub label: &'static str,
    pub text: String,
}

#[derive(Serialize)]
pub struct Handoff<'a> {
    pub active_pin: Option<String>,
    pub key: String,
    pub sections: &'a [Evidence],
    pub crop: Option<&'a str>,
    pub loading: bool,
    pub source_workspace: &'a str,
}

#[derive(Serialize, Clone)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub color: String,
    pub github: String,
    pub path: String,
    pub branch: String,
    pub tabs: usize,
    pub current: bool,
    pub removable: bool,
    pub agent_status: Option<crate::t3_live::AgentStatus>,
    /// Inner markup of the chosen Lucide icon (bundled, trusted), or empty for the initial.
    pub icon: String,
}

#[derive(Serialize, Clone)]
pub struct Repo {
    #[serde(flatten)]
    pub repo: velox_core::git::GithubRepo,
    /// Local checkout found at the default clone location
    pub local: Option<String>,
    /// Already linked to this workspace
    pub workspace: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct Picked {
    pub path: String,
    pub github: String,
    pub name: String,
    pub is_repo: bool,
}

#[derive(Serialize)]
pub struct State<'a> {
    pub mode: Mode,
    pub theme: &'a str,
    /// Top-left of the switcher in CSS pixels
    pub anchor: (f64, f64),
    pub centered: bool,
    /// Width of the centred command-menu card (matches the ⌘L command center).
    pub palette_width: f64,
    pub workspaces: &'a [Workspace],
    pub repos: Option<&'a [Repo]>,
    pub repos_error: Option<&'a str>,
    pub repos_loading: bool,
    pub picked: Option<&'a Picked>,
    pub dev_dir: &'a str,
    pub agents: &'a [Agent],
    pub handoff: Option<Handoff<'a>>,
    pub agents_stale: bool,
    pub agents_synced_at: Option<i64>,
    pub agents_loading: bool,
    pub agents_message: Option<&'a str>,
    pub colors: &'a [(&'a str, &'a str)],
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxWorkspacesDelegate"]
    pub struct WorkspacesDelegate;

    unsafe impl NSObjectProtocol for WorkspacesDelegate {}

    unsafe impl WKScriptMessageHandler for WorkspacesDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let parsed = unsafe {
                let frame = message.frameInfo();
                let source = frame.request().URL().and_then(|u| u.absoluteString());
                if !frame.isMainFrame() || !source.is_some_and(|url| url.to_string() == PANEL_URL) {
                    return;
                }
                let body = message.body();
                let Some(raw) = body.downcast_ref::<NSString>() else { return };
                if raw.length() > MAX_MESSAGE {
                    return;
                }
                serde_json::from_str::<Message>(&raw.to_string()).ok()
            };
            if let Some(message) = parsed {
                crate::app::on_workspaces_message(message);
            }
        }
    }

    unsafe impl WKNavigationDelegate for WorkspacesDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allowed = unsafe {
                action.targetFrame().is_some_and(|frame| frame.isMainFrame())
                    && action.request().URL().and_then(|u| u.absoluteString()).is_some_and(|url| url.to_string() == PANEL_URL)
            };
            decision.call((if allowed { WKNavigationActionPolicy::Allow } else { WKNavigationActionPolicy::Cancel },));
        }
    }

    unsafe impl WKURLSchemeHandler for WorkspacesDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            unsafe {
                let Some(url) = task.request().URL() else { return };
                let allowed = url.absoluteString().is_some_and(|url| url.to_string() == PANEL_URL);
                let keys = [NSString::from_str("Content-Type"), NSString::from_str("Content-Security-Policy")];
                let values = [
                    NSString::from_str("text/html; charset=utf-8"),
                    NSString::from_str("default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'"),
                ];
                let headers = NSDictionary::from_retained_objects(&[&*keys[0], &*keys[1]], &values);
                let Some(response) = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                    NSHTTPURLResponse::alloc(), &url, if allowed { 200 } else { 404 }, None, Some(&headers),
                ) else {
                    return;
                };
                task.didReceiveResponse(&response);
                if allowed {
                    task.didReceiveData(&NSData::with_bytes(HTML.as_bytes()));
                }
                task.didFinish();
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _view: &WKWebView, _task: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }
);

pub fn overlay(mtm: MainThreadMarker) -> (Retained<WKWebView>, Retained<WorkspacesDelegate>) {
    unsafe {
        let delegate: Retained<WorkspacesDelegate> = msg_send![WorkspacesDelegate::alloc(mtm), init];
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        config.userContentController().addScriptMessageHandler_name(ProtocolObject::from_ref(&*delegate), &NSString::from_str("veloxWorkspaces"));
        config.setURLSchemeHandler_forURLScheme(Some(ProtocolObject::from_ref(&*delegate)), &NSString::from_str(SCHEME));
        let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::ZERO, &config);
        crate::t3_panel::make_transparent(&view);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let url = NSURL::URLWithString(&NSString::from_str(PANEL_URL)).expect("workspaces URL");
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
        (view, delegate)
    }
}

pub fn render(view: &WKWebView, state: &State<'_>, focus: bool) {
    let Ok(json) = serde_json::to_string(state) else { return };
    let focus_script = if focus {
        r#"
        const panel = document.querySelector('#switcher:not([hidden]), #agents:not([hidden]), #create:not([hidden]), #handoff:not([hidden])');
        const control = panel?.querySelector('#q, #src-github:not([hidden]) #repo-q, #src-folder:not([hidden]) #pick, #name, #destination');
        if (panel) {
            if (!panel.hasAttribute('tabindex')) panel.tabIndex = -1;
            (control || panel).focus({preventScroll: true});
        }
        "#
    } else {
        ""
    };
    crate::webview::run_js_void(view, &format!("(() => {{ window.veloxWorkspacesState?.({json}); {focus_script} }})()"));
}

/// Name for a workspace created from a repo slug: "my-app" → "My app".
pub fn name_from_slug(slug: &str) -> String {
    let base = slug.rsplit('/').next().unwrap_or(slug).replace(['-', '_', '.'], " ");
    let mut chars = base.trim().chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_messages_and_names() {
        let m: Message = serde_json::from_str(r##"{"kind":"create","name":"Velox","color":"#3B87FF","github":"byhartvig/velox"}"##).unwrap();
        assert!(matches!(m, Message::Create { ref path, .. } if path.is_empty()));
        assert!(serde_json::from_str::<Message>(r#"{"kind":"exec"}"#).is_err());
        assert_eq!(name_from_slug("byhartvig/retro-ai"), "Retro ai");
    }
}
