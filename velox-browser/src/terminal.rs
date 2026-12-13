//! The internal terminal surface, with a main-frame-only native bridge.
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

const SCHEME: &str = "velox-terminal";
const PANEL_URL: &str = "velox-terminal://panel/index.html";
const HTML: &str = include_str!("../assets/terminal.html");
const MAX_MESSAGE: usize = 96 * 1024;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Message {
    Ready,
    Close,
    New,
    Select {
        id: u64,
    },
    Dismiss {
        id: u64,
    },
    Poll {
        id: u64,
        offset: u64,
        exit: Option<i32>,
    },
    Input {
        id: u64,
        text: String,
    },
    Copy {
        id: u64,
        text: String,
    },
    Resize {
        id: u64,
        cols: u16,
        rows: u16,
    },
    Stop {
        id: u64,
    },
    Kill {
        id: u64,
    },
    Link {
        id: u64,
        url: String,
    },
    StartDev,
    OpenPreview,
    SaveTask {
        label: String,
        command: String,
        cwd: String,
        port: u16,
        env_names: String,
        capture_errors: bool,
    },
}

pub fn send(view: &WKWebView, callback: &str, payload: impl Serialize) {
    if let Ok(json) = serde_json::to_string(&payload) {
        crate::webview::run_js_void(view, &format!("window.{callback}?.({json})"));
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxTerminalDelegate"]
    pub struct TerminalDelegate;

    unsafe impl NSObjectProtocol for TerminalDelegate {}

    unsafe impl WKScriptMessageHandler for TerminalDelegate {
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
                crate::app::on_terminal_message(message);
            }
        }
    }

    unsafe impl WKNavigationDelegate for TerminalDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allowed = unsafe {
                action
                    .targetFrame()
                    .is_some_and(|frame| frame.isMainFrame())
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

    unsafe impl WKURLSchemeHandler for TerminalDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            unsafe {
                let Some(url) = task.request().URL() else {
                    return;
                };
                let allowed = url
                    .absoluteString()
                    .is_some_and(|url| url.to_string() == PANEL_URL);
                let keys = [
                    NSString::from_str("Content-Type"),
                    NSString::from_str("Content-Security-Policy"),
                ];
                let values = [
                    NSString::from_str("text/html; charset=utf-8"),
                    NSString::from_str(
                        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
                    ),
                ];
                let headers = NSDictionary::from_retained_objects(&[&*keys[0], &*keys[1]], &values);
                let Some(response) =
                    NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                        NSHTTPURLResponse::alloc(),
                        &url,
                        if allowed { 200 } else { 404 },
                        None,
                        Some(&headers),
                    )
                else {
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

pub fn panel(mtm: MainThreadMarker) -> (Retained<WKWebView>, Retained<TerminalDelegate>) {
    unsafe {
        let delegate: Retained<TerminalDelegate> = msg_send![TerminalDelegate::alloc(mtm), init];
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        config.userContentController().addScriptMessageHandler_name(
            ProtocolObject::from_ref(&*delegate),
            &NSString::from_str("veloxTerminal"),
        );
        config.setURLSchemeHandler_forURLScheme(
            Some(ProtocolObject::from_ref(&*delegate)),
            &NSString::from_str(SCHEME),
        );
        let view =
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::ZERO, &config);
        crate::t3_panel::make_transparent(&view);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let url = NSURL::URLWithString(&NSString::from_str(PANEL_URL)).expect("Terminal panel URL");
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
        (view, delegate)
    }
}
