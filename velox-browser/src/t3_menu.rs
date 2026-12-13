//! The launcher document has its own origin, nonpersistent store, and native bridge.
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSPopover, NSPopoverBehavior, NSViewController};
use objc2_core_foundation::{CGRect, CGSize};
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

const SCHEME: &str = "velox-t3-menu";
const PANEL_URL: &str = "velox-t3-menu://launcher/index.html";
const HTML: &str = include_str!("../assets/t3_menu.html");
const SIZE: CGSize = CGSize::new(384.0, 482.0);
const _: () = assert!(!HTML.is_empty(), "T3 launcher must contain HTML");

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Message {
    Ready,
    Refresh,
    OpenThread { id: String },
    NewChat,
    Close,
    OpenPin { id: i64 },
    Unpin { id: i64 },
    Connect { url: Option<String> },
    PinThread { id: String },
    OpenT3,
    OpenReview,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Loading,
    Ready,
    Disconnected,
    Error,
}

#[derive(Serialize)]
pub struct State<'a> {
    pub state: Status,
    pub workspace: &'a str,
    pub pins: Vec<serde_json::Value>,
    pub current: Option<String>,
    pub dark: bool,
    #[serde(serialize_with = "serialize_threads")]
    pub threads: &'a [crate::t3_live::Thread],
    pub environment: Option<&'a str>,
    pub message: Option<&'a str>,
    #[serde(rename = "reviewAvailable")]
    pub review_available: bool,
}

fn serialize_threads<S: serde::Serializer>(
    threads: &&[crate::t3_live::Thread],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use crate::t3_live::AgentStatus;
    #[derive(Serialize)]
    struct Row<'a> {
        id: &'a str,
        title: &'a str,
        status: Option<&'static str>,
        project: Option<&'a str>,
        branch: Option<&'a str>,
    }
    threads
        .iter()
        .map(|thread| Row {
            id: &thread.id,
            title: &thread.title,
            status: match thread.state {
                AgentStatus::NeedsYou => Some("Needs you"),
                AgentStatus::Running => Some("Running"),
                AgentStatus::ReadyForReview => Some("Ready for review"),
                AgentStatus::UnknownStale if thread.status.as_deref() == Some("waiting") => {
                    Some("Waiting")
                }
                AgentStatus::UnknownStale => None,
            },
            project: thread.project.as_deref(),
            branch: thread.branch.as_deref(),
        })
        .collect::<Vec<_>>()
        .serialize(serializer)
}

pub struct Menu {
    pub popover: Retained<NSPopover>,
    pub view: Retained<WKWebView>,
    _delegate: Retained<MenuDelegate>,
}

fn is_menu_url(url: &NSURL) -> bool {
    url.absoluteString()
        .is_some_and(|url| url.to_string() == PANEL_URL)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxT3MenuDelegate"]
    struct MenuDelegate;

    unsafe impl NSObjectProtocol for MenuDelegate {}

    unsafe impl WKScriptMessageHandler for MenuDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            unsafe {
                let frame = message.frameInfo();
                let origin = frame.securityOrigin();
                let Some(view) = message.webView() else {
                    return;
                };
                if !frame.isMainFrame()
                    || !frame.request().URL().is_some_and(|url| is_menu_url(&url))
                    || origin.protocol().to_string() != SCHEME
                    || origin.host().to_string() != "launcher"
                {
                    return;
                }
                let body = message.body();
                let Some(raw) = body
                    .downcast_ref::<NSString>()
                    .filter(|raw| raw.length() <= 4096)
                else {
                    return;
                };
                if let Ok(message) = serde_json::from_str::<Message>(&raw.to_string()) {
                    crate::app::on_t3_menu_message(&view, message);
                }
            }
        }
    }

    unsafe impl WKNavigationDelegate for MenuDelegate {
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
                    && !action.shouldPerformDownload()
                    && action.request().URL().is_some_and(|url| is_menu_url(&url))
            };
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
    }

    unsafe impl WKURLSchemeHandler for MenuDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            unsafe {
                let Some(url) = task.request().URL() else {
                    return;
                };
                let allowed = is_menu_url(&url);
                let headers = NSDictionary::from_retained_objects(
                    &[
                        &*NSString::from_str("Content-Type"),
                        &*NSString::from_str("Content-Security-Policy"),
                    ],
                    &[
                        NSString::from_str("text/html; charset=utf-8"),
                        NSString::from_str(
                            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'",
                        ),
                    ],
                );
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

impl Menu {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let (view, delegate) = unsafe {
            let delegate: Retained<MenuDelegate> = msg_send![MenuDelegate::alloc(mtm), init];
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config.userContentController().addScriptMessageHandler_name(
                ProtocolObject::from_ref(&*delegate),
                &NSString::from_str("veloxT3Menu"),
            );
            config.setURLSchemeHandler_forURLScheme(
                Some(ProtocolObject::from_ref(&*delegate)),
                &NSString::from_str(SCHEME),
            );
            let view = WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                CGRect::new(Default::default(), SIZE),
                &config,
            );
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            let no = objc2_foundation::NSNumber::new_bool(false);
            let _: () =
                msg_send![&*view, setValue: &*no, forKey: &*NSString::from_str("drawsBackground")];
            (view, delegate)
        };
        let controller = NSViewController::new(mtm);
        controller.setView(&view);
        let popover = NSPopover::new(mtm);
        popover.setContentViewController(Some(&controller));
        popover.setContentSize(SIZE);
        popover.setBehavior(NSPopoverBehavior::Transient);
        // A closing popover otherwise consumes the next quick switch shortcut.
        popover.setAnimates(false);
        Self {
            popover,
            view,
            _delegate: delegate,
        }
    }

    pub fn load(&self) {
        let url = NSURL::URLWithString(&NSString::from_str(PANEL_URL)).expect("T3 launcher URL");
        unsafe { self.view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
    }

    pub fn render(&self, state: &State<'_>) {
        if let Ok(json) = serde_json::to_string(state) {
            crate::webview::run_js_void(&self.view, &format!("window.veloxT3MenuState?.({json})"));
        }
    }
}
