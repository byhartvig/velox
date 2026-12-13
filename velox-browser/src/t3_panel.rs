use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKContentWorld, WKNavigationResponse, WKNavigationResponsePolicy, WKScriptMessage,
    WKScriptMessageHandler, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use url::Url;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxT3NavigationDelegate"]
    #[ivars = String]
    pub struct T3NavigationDelegate;

    unsafe impl NSObjectProtocol for T3NavigationDelegate {}

    impl T3NavigationDelegate {
        #[unsafe(method(_webView:navigation:didSameDocumentNavigation:))]
        fn same_document_navigation(
            &self, view: &WKWebView, _navigation: Option<&WKNavigation>, _kind: isize,
        ) {
            crate::app::on_t3_thread_url_changed(view);
        }
    }

    unsafe impl WKNavigationDelegate for T3NavigationDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(
            &self,
            view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            unsafe {
                let frame = action.targetFrame();
                if frame.as_ref().is_some_and(|frame| !frame.isMainFrame()) {
                    decision.call((WKNavigationActionPolicy::Allow,));
                    return;
                }
                let request = action.request();
                let allowed = !action.shouldPerformDownload()
                    && request.URL().is_some_and(|url| self.allows(&url));
                if allowed && frame.is_some() {
                    decision.call((WKNavigationActionPolicy::Allow,));
                } else {
                    decision.call((WKNavigationActionPolicy::Cancel,));
                    // Same-origin new-window links can stay in the dedicated panel.
                    if allowed {
                        view.loadRequest(&request);
                    }
                }
            }
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            decision: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let allowed = unsafe {
                !response.isForMainFrame()
                    || (response.canShowMIMEType()
                        && response
                            .response()
                            .URL()
                            .is_some_and(|url| self.allows(&url)))
            };
            decision.call((if allowed {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Cancel
            },));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, view: &WKWebView, navigation: Option<&WKNavigation>) {
            if let Some(navigation) = navigation {
                crate::app::on_t3_client_loaded(view, navigation);
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            report_failure(view, error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            report_failure(view, error);
        }
    }
);

fn report_failure(view: &WKWebView, error: &NSError) {
    if error.code() != -999 {
        crate::app::on_t3_load_failed(view);
    }
}

impl T3NavigationDelegate {
    fn allows(&self, ns: &NSURL) -> bool {
        let Some(raw) = ns.absoluteString().map(|value| value.to_string()) else {
            return false;
        };
        let Some((_, rest)) = raw.split_once("://") else {
            return false;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        !authority.contains('@')
            && Url::parse(&raw).is_ok_and(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.origin().ascii_serialization() == *self.ivars()
            })
    }
}

pub fn build(
    mtm: MainThreadMarker,
    origin: String,
    store: &WKWebsiteDataStore,
) -> (Retained<WKWebView>, Retained<T3NavigationDelegate>) {
    unsafe {
        let delegate: Retained<T3NavigationDelegate> = msg_send![
            super(T3NavigationDelegate::alloc(mtm).set_ivars(origin)),
            init
        ];
        // Its own configuration and no browser bridges or generic UI delegate. The only user
        // script marks the document so the Velox Glass T3 theme drops its own chrome and
        // background; it reads nothing and sends nothing.
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(store);
        let marker = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &NSString::from_str(EMBED_MARKER),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        );
        config.userContentController().addUserScript(&marker);
        // "#" tab picker: an isolated world, so T3's own scripts can't reach the bridge.
        let world = tabs_world(mtm);
        let picker = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &NSString::from_str(TAB_PICKER),
            WKUserScriptInjectionTime::AtDocumentEnd,
            true,
            &world,
        );
        config.userContentController().addUserScript(&picker);
        let tabs: Retained<T3TabsHandler> = msg_send![T3TabsHandler::alloc(mtm), init];
        config.userContentController().addScriptMessageHandler_contentWorld_name(
            ProtocolObject::from_ref(&*tabs),
            &world,
            &NSString::from_str("veloxTabs"),
        );
        let view =
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::ZERO, &config);
        make_transparent(&view);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        (view, delegate)
    }
}

const TAB_PICKER: &str = include_str!("../assets/t3_tab_picker.js");

fn tabs_world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    unsafe { WKContentWorld::worldWithName(&NSString::from_str("Velox T3 Tabs"), mtm) }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxT3TabsHandler"]
    pub struct T3TabsHandler;

    unsafe impl NSObjectProtocol for T3TabsHandler {}

    unsafe impl WKScriptMessageHandler for T3TabsHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let view = unsafe {
                if !message.frameInfo().isMainFrame() {
                    return;
                }
                let Some(body) = message.body().downcast_ref::<NSString>().map(|b| b.to_string()) else { return };
                if body.len() > 256 || !body.contains("\"tabs\"") {
                    return;
                }
                message.webView()
            };
            if let Some(view) = view {
                crate::app::on_t3_tabs_request(&view);
            }
        }
    }
);

/// Sends the tab list (JSON) to the picker in the T3 panel.
pub fn choose_browser(view:&WKWebView) {
    let script=NSString::from_str("window.veloxChooseBrowser?.()");
    unsafe {view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(&script,None,&tabs_world(view.mtm()),None);}
}

pub fn reply_tabs(view: &WKWebView, json: &str) {
    let Ok(arg) = serde_json::to_string(json) else { return };
    let script = NSString::from_str(&format!("window.veloxTabsReply && window.veloxTabsReply({arg})"));
    unsafe {
        view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(&script, None, &tabs_world(view.mtm()), None);
    }
}

const EMBED_MARKER: &str = "(() => { const root = document.documentElement; const mark = () => { if (!root.hasAttribute('data-velox-embed')) root.setAttribute('data-velox-embed', ''); }; mark(); new MutationObserver(mark).observe(root, { attributes: true, attributeFilter: ['data-velox-embed'] }); })();";

/// Lets the glass behind a web view show through where the page has no background.
pub fn make_transparent(view: &WKWebView) {
    unsafe {
        let no = objc2_foundation::NSNumber::new_bool(false);
        let _: () = msg_send![view, setValue: &*no, forKey: &*NSString::from_str("drawsBackground")];
        view.setUnderPageBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
    }
}

pub fn request(url: &Url) -> Option<Retained<NSURLRequest>> {
    let url = NSURL::URLWithString(&NSString::from_str(url.as_str()))?;
    Some(NSURLRequest::requestWithURL(&url))
}
