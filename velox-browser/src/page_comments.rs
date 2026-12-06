//! The page side of comments: an overlay script and message handler that live in their own
//! WebKit content world, so the page's scripts can neither read the comments nor forge them.
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{
    WKContentWorld, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView,
};
use std::cell::RefCell;

const WORLD: &str = "Velox Comments";
const HANDLER_NAME: &str = "veloxComments";
const SCRIPT: &str = include_str!("../assets/comments.js");
const MAX_MESSAGE: usize = 8_192;

thread_local! {
    static HANDLER: RefCell<Option<Retained<CommentsHandler>>> = const { RefCell::new(None) };
}

fn world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    unsafe { WKContentWorld::worldWithName(&NSString::from_str(WORLD), mtm) }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxCommentsHandler"]
    struct CommentsHandler;

    unsafe impl NSObjectProtocol for CommentsHandler {}

    unsafe impl WKScriptMessageHandler for CommentsHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _ucc: &WKUserContentController, message: &WKScriptMessage) {
            unsafe {
                if !message.frameInfo().isMainFrame() {
                    return;
                }
                let Some(text) = message.body().downcast_ref::<NSString>().map(|s| s.to_string()) else { return };
                if text.len() > MAX_MESSAGE {
                    return;
                }
                let protocol = message.frameInfo().securityOrigin().protocol().to_string();
                if !matches!(protocol.as_str(), "http" | "https" | "file") {
                    return;
                }
                if let Some(view) = message.webView() {
                    crate::app::on_comment_message(&view, &text);
                }
            }
        }
    }
);

/// Adds the overlay and its handler to a tab's content controller.
pub fn install(mtm: MainThreadMarker, ucc: &WKUserContentController) {
    let handler = HANDLER.with(|h| {
        h.borrow_mut()
            .get_or_insert_with(|| unsafe { msg_send![CommentsHandler::alloc(mtm), init] })
            .clone()
    });
    let world = world(mtm);
    unsafe {
        ucc.addScriptMessageHandler_contentWorld_name(
            ProtocolObject::from_ref(&*handler),
            &world,
            &NSString::from_str(HANDLER_NAME),
        );
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &NSString::from_str(SCRIPT),
            WKUserScriptInjectionTime::AtDocumentEnd,
            true,
            &world,
        );
        ucc.addUserScript(&script);
    }
}

/// Sends the page its comments (JSON state for `veloxComments.render`).
pub fn render(view: &WKWebView, mtm: MainThreadMarker, state: &serde_json::Value) {
    let script = format!("window.veloxComments && window.veloxComments.render({state});");
    let block = RcBlock::new(|_: *mut AnyObject, _: *mut NSError| {});
    unsafe {
        view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&script),
            None,
            &world(mtm),
            Some(&block),
        );
    }
}
