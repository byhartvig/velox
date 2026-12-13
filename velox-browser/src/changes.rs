//! Changes panel: the git state of the current project space (branch, upstream, changed
//! files with diffs, commits to push), styled like a task detail card. The panel is a
//! local page served from its own scheme; git runs in Rust on a background thread.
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
use velox_core::git::{DiffSide, FileAction, FileDiff, PrDraft};

const SCHEME: &str = "velox-changes";
const PANEL_URL: &str = "velox-changes://panel/index.html";
const HTML: &str = include_str!("../assets/changes.html");
const MAX_MESSAGE: usize = 65_536;
const MAX_HANDOFF: usize = 60_000;

#[derive(Deserialize, Debug)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Message {
    Ready,
    Refresh,
    Close,
    Diff { path: String, side: DiffSide, revision: String },
    OpenCode { path: String, side: Option<DiffSide>, revision: String },
    FileAction { path: String, side: DiffSide, revision: String, action: FileAction, hunk: Option<usize> },
    Commit { revision: String, message: String, amend: bool },
    Push { revision: String },
    Fetch { revision: String },
    Pull { revision: String },
    PreparePr { revision: String },
    CreatePr { revision: String, title: String, body: String },
    PrStatus { revision: String },
    OpenPr,
    OpenFiles,
    Handoff { path: Option<String>, side: Option<DiffSide>, revision: Option<String> },
    Switch { branch: String },
    CreateBranch { name: String },
    LinkRepo,
    OpenGithub,
    Review {
        #[serde(rename = "pinId")]
        pin_id: String,
        text: String,
    },
}

#[derive(Serialize)]
pub struct Pin {
    pub id: String,
    pub name: String,
}

#[derive(Serialize)]
pub struct State<'a> {
    pub theme: &'a str,
    pub opaque: bool,
    pub space: &'a str,
    pub color: &'a str,
    pub github: &'a str,
    pub path: &'a str,
    pub linked: bool,
    pub loading: bool,
    pub busy: Option<&'a str>,
    pub error: Option<&'a str>,
    pub status: Option<&'a velox_core::git::Status>,
    pub branches: &'a [velox_core::git::Branch],
    pub pins: Vec<Pin>,
    pub generation: u64,
    pub pr_draft: Option<&'a PrDraft>,
    pub pr_status: Option<&'a serde_json::Value>,
    pub pr_checked: bool,
}

/// Text the user reviewed in the panel before it goes to a T3 thread.
pub fn review_text(text: &str) -> Option<String> {
    let cleaned: String = text
        .chars()
        .filter(|c| {
            (!c.is_control() || matches!(c, '\n' | '\t'))
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut end = trimmed.len().min(MAX_HANDOFF);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    Some(trimmed[..end].to_string())
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxChangesDelegate"]
    pub struct ChangesDelegate;

    unsafe impl NSObjectProtocol for ChangesDelegate {}

    unsafe impl WKScriptMessageHandler for ChangesDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let parsed = unsafe {
                let frame = message.frameInfo();
                let source = frame.request().URL().and_then(|u| u.absoluteString());
                if !frame.isMainFrame() || !source.is_some_and(|url| url.to_string() == PANEL_URL) {
                    return;
                }
                let body = message.body();
                let Some(raw) = body.downcast_ref::<NSString>() else {
                    return;
                };
                if raw.length() > MAX_MESSAGE {
                    return;
                }
                serde_json::from_str::<Message>(&raw.to_string()).ok()
            };
            if let Some(message) = parsed {
                crate::app::on_changes_message(message);
            }
        }
    }

    unsafe impl WKNavigationDelegate for ChangesDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allowed = unsafe {
                action.targetFrame().is_some_and(|frame| frame.isMainFrame())
                    && action
                        .request()
                        .URL()
                        .and_then(|u| u.absoluteString())
                        .is_some_and(|url| url.to_string() == PANEL_URL)
            };
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
    }

    unsafe impl WKURLSchemeHandler for ChangesDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            unsafe {
                let Some(url) = task.request().URL() else {
                    return;
                };
                let allowed = url.absoluteString().is_some_and(|url| url.to_string() == PANEL_URL);
                let keys = [NSString::from_str("Content-Type"), NSString::from_str("Content-Security-Policy")];
                let values = [
                    NSString::from_str("text/html; charset=utf-8"),
                    NSString::from_str(
                        "default-src 'none'; script-src 'nonce-velox-local'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
                    ),
                ];
                let headers = NSDictionary::from_retained_objects(&[&*keys[0], &*keys[1]], &values);
                let Some(response) = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                    NSHTTPURLResponse::alloc(),
                    &url,
                    if allowed { 200 } else { 404 },
                    None,
                    Some(&headers),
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

pub fn panel(mtm: MainThreadMarker) -> (Retained<WKWebView>, Retained<ChangesDelegate>) {
    unsafe {
        let delegate: Retained<ChangesDelegate> = msg_send![ChangesDelegate::alloc(mtm), init];
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        config.userContentController().addScriptMessageHandler_name(
            ProtocolObject::from_ref(&*delegate),
            &NSString::from_str("veloxChanges"),
        );
        config.setURLSchemeHandler_forURLScheme(Some(ProtocolObject::from_ref(&*delegate)), &NSString::from_str(SCHEME));
        let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::ZERO, &config);
        crate::t3_panel::make_transparent(&view);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let url = NSURL::URLWithString(&NSString::from_str(PANEL_URL)).expect("Changes panel URL");
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
        (view, delegate)
    }
}

pub fn render(view: &WKWebView, state: &State<'_>) {
    if let Ok(json) = serde_json::to_string(state) {
        crate::webview::run_js_void(view, &format!("window.veloxChangesState?.({json})"));
    }
}

pub fn render_diff(view: &WKWebView, generation: u64, path: &str, side: DiffSide, result: &Result<FileDiff, String>) {
    let (diff, error) = match result {
        Ok(diff) => (Some(diff), None),
        Err(error) => (None, Some(error)),
    };
    crate::files::render(view, "veloxChangesDiff", &serde_json::json!({
        "generation": generation, "path": path, "side": side, "diff": diff, "error": error,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_panel_messages() {
        let m: Message = serde_json::from_str(r#"{"kind":"switch","branch":"main"}"#).unwrap();
        assert!(matches!(m, Message::Switch { ref branch } if branch == "main"));
        let m: Message = serde_json::from_str(r#"{"kind":"review","pinId":"3","text":"x"}"#).unwrap();
        assert!(matches!(m, Message::Review { .. }));
        assert!(serde_json::from_str::<Message>(r#"{"kind":"rm-rf"}"#).is_err());
    }

    #[test]
    fn review_text_is_cleaned() {
        assert!(review_text("  ").is_none());
        assert_eq!(review_text("a\u{202e}\u{7}b\n").unwrap(), "ab");
    }
}
