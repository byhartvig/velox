use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationResponse, WKNavigationResponsePolicy, WKUserScript, WKUserScriptInjectionTime,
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
        let view =
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::ZERO, &config);
        make_transparent(&view);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        (view, delegate)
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
