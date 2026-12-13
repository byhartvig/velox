use crate::review_diagnostics::{self, Security, SelectedHeaders};
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSData, NSDataBase64EncodingOptions, NSDictionary, NSError, NSHTTPURLResponse, NSNumber,
    NSObject, NSObjectProtocol, NSString, NSURL, NSURLAuthenticationChallenge,
    NSURLAuthenticationMethodServerTrust, NSURLCredential, NSURLRequest, NSURLRequestCachePolicy,
    NSURLSessionAuthChallengeDisposition,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKContentWorld, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKScriptMessage, WKScriptMessageHandler, WKSnapshotConfiguration,
    WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore,
};
use objc2_web_kit::{
    WKFrameInfo, WKMediaCaptureType, WKPermissionDecision, WKSecurityOrigin, WKUIDelegate,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::cell::Cell;
use std::path::PathBuf;
use url::Url;
use velox_core::review::{MAX_REVIEW_IMAGE_BASE64_BYTES, ReviewViewport};

const SCHEME: &str = "velox-review";
const PANEL_URL: &str = "velox-review://panel/index.html";
const HTML: &str = include_str!("../assets/review_preview.html");
const MAX_PANEL_MESSAGE_BYTES: usize = 512;
const MAX_LAYOUT_DIMENSION: i32 = 20_000_000;
const MAX_SCAN_ELEMENTS: i32 = 20_000;
const MAX_MEASUREMENT_BYTES: usize = 2048;
const MAX_OVERFLOW_HINTS: usize = 3;
const MAX_HINT_DEPTH: usize = 8;
const MAX_HINT_ELEMENTS: u16 = 2000;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Message {
    Ready,
    Compare,
    Start {
        viewport: Option<ReviewViewport>,
    },
    Capture {
        viewport: Option<ReviewViewport>,
    },
    Share {
        #[serde(rename = "pinId")]
        pin_id: String,
    },
    Revoke,
    Close,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Route {
    pub url: Url,
    pub origin: String,
}

impl Route {
    pub fn from_loaded_url(raw: &str) -> Option<Self> {
        if raw.len() > 2048
            || raw.contains(|ch: char| {
                ch.is_whitespace() || ch.is_control() || matches!(ch, '\\' | '?' | '#')
            })
        {
            return None;
        }
        let (_, rest) = raw.split_once("://")?;
        if rest.split('/').next()?.contains('@') {
            return None;
        }
        let url = Url::parse(raw).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let origin = velox_core::t3::loopback_origin(&url.origin().ascii_serialization())?;
        (url.as_str() == raw).then_some(Self { url, origin })
    }

    pub fn is_current(&self, view: &WKWebView) -> bool {
        view_url(view).as_deref() == Some(self.url.as_str())
    }

    fn network_rules(&self) -> String {
        fn literal(value: &str) -> String {
            value
                .chars()
                .flat_map(|ch| {
                    let escape = ".+*?^$|()[]{}\\".contains(ch);
                    std::iter::once('\\').filter(move |_| escape).chain([ch])
                })
                .collect()
        }
        // A later matching exception can allow same-origin development assets. A
        // document still has to match the one approved route, including redirects.
        json!([
            {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
            {"trigger": {
                "url-filter": format!("^{}/", literal(&self.origin)),
                "url-filter-is-case-sensitive": true
            }, "action": {"type": "ignore-previous-rules"}},
            {"trigger": {"url-filter": ".*", "resource-type": ["document"]},
                "action": {"type": "block"}},
            {"trigger": {
                "url-filter": format!("^{}$", literal(self.url.as_str())),
                "url-filter-is-case-sensitive": true,
                "resource-type": ["document"]
            }, "action": {"type": "ignore-previous-rules"}}
        ])
        .to_string()
    }
}

pub fn view_url(view: &WKWebView) -> Option<String> {
    unsafe { view.URL()?.absoluteString().map(|value| value.to_string()) }
}

pub fn viewport_size(viewport: ReviewViewport) -> CGSize {
    match viewport {
        ReviewViewport::Desktop => CGSize::new(1280.0, 800.0),
        ReviewViewport::Tablet => CGSize::new(768.0, 1024.0),
        ReviewViewport::Phone => CGSize::new(390.0, 844.0),
    }
}

pub fn viewport_index(viewport: ReviewViewport) -> usize {
    match viewport {
        ReviewViewport::Desktop => 0,
        ReviewViewport::Tablet => 1,
        ReviewViewport::Phone => 2,
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Metrics {
    viewport_width: i32,
    viewport_height: i32,
    document_width: i32,
    document_height: i32,
    overflow_px: i32,
    missing_alt: i32,
    missing_labels: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetricsDelta {
    viewport_width: i32,
    viewport_height: i32,
    document_width: i32,
    document_height: i32,
    overflow_px: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing_alt: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing_labels: Option<i32>,
}

impl Metrics {
    fn valid(self, viewport: ReviewViewport) -> bool {
        let expected = viewport_size(viewport);
        self.viewport_width == expected.width as i32
            && self.viewport_height == expected.height as i32
            && (0..=MAX_LAYOUT_DIMENSION).contains(&self.document_width)
            && (0..=MAX_LAYOUT_DIMENSION).contains(&self.document_height)
            && self.overflow_px == (self.document_width - self.viewport_width).max(0)
            && (0..=MAX_SCAN_ELEMENTS).contains(&self.missing_alt)
            && (0..=MAX_SCAN_ELEMENTS).contains(&self.missing_labels)
    }

    pub(crate) fn delta(self, baseline: Self, scan_limited: bool) -> MetricsDelta {
        MetricsDelta {
            viewport_width: self.viewport_width - baseline.viewport_width,
            viewport_height: self.viewport_height - baseline.viewport_height,
            document_width: self.document_width - baseline.document_width,
            document_height: self.document_height - baseline.document_height,
            overflow_px: self.overflow_px - baseline.overflow_px,
            missing_alt: (!scan_limited).then(|| self.missing_alt - baseline.missing_alt),
            missing_labels: (!scan_limited).then(|| self.missing_labels - baseline.missing_labels),
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum OverflowHintKind {
    Candidate,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OverflowPathStep {
    tag: String,
    nth_child: u16,
}

impl OverflowPathStep {
    fn valid(&self) -> bool {
        // Keep this vocabulary in sync with structuralTags in MEASURE.
        matches!(
            self.tag.as_str(),
            "*" | "article"
                | "aside"
                | "blockquote"
                | "canvas"
                | "div"
                | "fieldset"
                | "figure"
                | "footer"
                | "form"
                | "header"
                | "iframe"
                | "img"
                | "li"
                | "main"
                | "nav"
                | "ol"
                | "p"
                | "pre"
                | "section"
                | "table"
                | "ul"
                | "video"
        ) && (1..=MAX_HINT_ELEMENTS).contains(&self.nth_child)
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OverflowHint {
    kind: OverflowHintKind,
    // Steps are relative to document.body. An empty path denotes body itself.
    path: Vec<OverflowPathStep>,
    left_px: i32,
    right_px: i32,
}

impl OverflowHint {
    fn valid(&self, metrics: Metrics) -> bool {
        if self.path.len() > MAX_HINT_DEPTH
            || !self.path.iter().all(OverflowPathStep::valid)
            || !(-MAX_LAYOUT_DIMENSION..=MAX_LAYOUT_DIMENSION).contains(&self.left_px)
            || !(-MAX_LAYOUT_DIMENSION..=MAX_LAYOUT_DIMENSION).contains(&self.right_px)
            || self.left_px >= self.right_px
        {
            return false;
        }
        let edge_range = 1..=metrics.overflow_px + 1;
        edge_range.contains(&-self.left_px)
            || edge_range.contains(&(self.right_px - metrics.viewport_width))
    }
}

pub struct Measurement {
    pub metrics: Metrics,
    pub scan_limited: bool,
    pub(crate) overflow_hints: Vec<OverflowHint>,
}

impl Measurement {
    fn parse(raw: &str, viewport: ReviewViewport) -> Option<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Payload {
            metrics: Metrics,
            scan_limited: bool,
            #[serde(default)]
            overflow_hints: serde_json::Value,
        }

        if raw.len() > MAX_MEASUREMENT_BYTES {
            return None;
        }
        let payload: Payload = serde_json::from_str(raw).ok()?;
        if !payload.metrics.valid(viewport) {
            return None;
        }
        let overflow_hints = serde_json::from_value::<Vec<OverflowHint>>(payload.overflow_hints)
            .ok()
            .filter(|hints| {
                payload.metrics.overflow_px > 0
                    && hints.len() <= MAX_OVERFLOW_HINTS
                    && hints.iter().all(|hint| hint.valid(payload.metrics))
            })
            .unwrap_or_default();
        Some(Self {
            metrics: payload.metrics,
            scan_limited: payload.scan_limited,
            overflow_hints,
        })
    }
}

const MEASURE: &str = r#"
if (location.href !== expectedUrl || document.readyState !== 'complete') return null;
const root = document.documentElement;
if (!root || !document.body || window.innerWidth <= 0 || window.innerHeight <= 0) return null;
const width = Math.max(root.scrollWidth, document.body.scrollWidth);
const height = Math.max(root.scrollHeight, document.body.scrollHeight);
const roots = [document];
const scanLimit = 20000;
let seen = 0, missingAlt = 0, missingLabels = 0, scanLimited = false;
const visible = (element) => {
    const style = getComputedStyle(element);
    return element.getClientRects().length > 0 &&
        style.visibility === 'visible' && !element.closest('[aria-hidden="true"]');
};
for (const scope of roots) {
    const walker = document.createTreeWalker(scope, NodeFilter.SHOW_ELEMENT);
    for (let element; (element = walker.nextNode());) {
        if (++seen > scanLimit) {
            scanLimited = true;
            break;
        }
        if (element.shadowRoot) roots.push(element.shadowRoot);
        if (element.matches('img:not([alt]):not([aria-hidden="true"])') && visible(element)) {
            missingAlt++;
        }
        if (element.matches('input:not([type=hidden]):not([type=button]):not([type=reset]):not([type=submit]):not([type=image]), textarea, select') &&
            visible(element)) {
            const explicit = element.getAttribute('aria-label')?.trim() ||
                element.getAttribute('aria-labelledby')?.trim().split(/\s+/).some(id => scope.getElementById(id)?.textContent?.trim()) ||
                element.getAttribute('title')?.trim();
            if (!explicit && !Array.from(element.labels || []).some(label => label.textContent?.trim())) {
                missingLabels++;
            }
        }
    }
    if (scanLimited) break;
}
const viewportWidth = window.innerWidth;
const overflowPx = Math.max(0, width - viewportWidth);
const measurement = {
    metrics: {
        viewportWidth, viewportHeight: window.innerHeight,
        documentWidth: width, documentHeight: height, overflowPx, missingAlt, missingLabels
    },
    scanLimited
};
const scanOverflow = () => {
    const scroller = document.scrollingElement || root;
    const rootOverflow = Math.min(overflowPx, scroller.scrollWidth - viewportWidth);
    if (rootOverflow <= 0) return [];
    // Limit this separate, light-DOM scan independently of the accessibility counts.
    const maxElements = 2000, maxDepth = 8, maxHints = 3, maxCoordinate = 20000000;
    const structuralTags = new Set([
        'article', 'aside', 'blockquote', 'canvas', 'div', 'fieldset', 'figure', 'footer',
        'form', 'header', 'iframe', 'img', 'li', 'main', 'nav', 'ol', 'p', 'pre',
        'section', 'table', 'ul', 'video'
    ]);
    const body = document.body;
    const rootStyle = getComputedStyle(root);
    const rtl = getComputedStyle(scroller).direction === 'rtl';
    const scrollX = window.scrollX;
    const ranked = [];
    let visited = 0;
    const visit = (element, path, ancestorEdges) => {
        visited++;
        const style = getComputedStyle(element);
        if (style.display === 'none' || style.opacity === '0' || style.position === 'fixed') return;

        if (style.visibility === 'visible') {
            const rect = element.getBoundingClientRect();
            const left = rect.left + scrollX, right = rect.right + scrollX;
            if (Number.isFinite(left) && Number.isFinite(right) && rect.width > 0 && rect.height > 0) {
                const leftPx = Math.round(left), rightPx = Math.round(right);
                const edge = rtl ? -leftPx : rightPx - viewportWidth;
                // Allow one CSS pixel for scrollWidth and bounding-rect rounding.
                if (leftPx >= -maxCoordinate && rightPx <= maxCoordinate &&
                    leftPx < rightPx && edge > 0 && edge <= rootOverflow + 1 &&
                    !ancestorEdges.includes(edge)) {
                    const hint = { kind: 'candidate', path, leftPx, rightPx };
                    const aheadOf = ranked.findIndex(entry => entry.edge < edge);
                    ranked.splice(aheadOf === -1 ? ranked.length : aheadOf, 0, { edge, hint });
                    if (ranked.length > maxHints) ranked.pop();
                    ancestorEdges = [...ancestorEdges, edge];
                }
            }
        }

        // A body's overflow can apply to the root viewport instead of clipping locally.
        const propagates = element === body && rootStyle.overflowX === 'visible' &&
            rootStyle.overflowY === 'visible';
        const clipsLocally = !propagates && element !== scroller && style.overflowX !== 'visible' &&
            style.display !== 'contents' && style.display !== 'inline';
        if (clipsLocally || style.contentVisibility === 'hidden' || path.length === maxDepth) return;

        let nthChild = 1;
        for (let child = element.firstElementChild; child && visited < maxElements;
            child = child.nextElementSibling, nthChild++) {
            // Use a wildcard for custom or foreign tag names so page-controlled tokens stay private.
            const name = child.localName;
            const tag = child.namespaceURI === 'http://www.w3.org/1999/xhtml' &&
                structuralTags.has(name) ? name : '*';
            visit(child, [...path, { tag, nthChild }], ancestorEdges);
        }
    };
    visit(body, [], []);
    return ranked.map(entry => entry.hint);
};
if (overflowPx > 0) {
    try {
        const overflowHints = scanOverflow();
        if (overflowHints.length) {
            const result = JSON.stringify({ ...measurement, overflowHints });
            if (result.length <= 2048) return result;
        }
    } catch {
        // Candidate collection is optional. Preserve the native metrics.
    }
}
return JSON.stringify(measurement);
"#;

pub fn measure(
    view: &WKWebView,
    mtm: MainThreadMarker,
    route: &Route,
    viewport: ReviewViewport,
    callback: impl Fn(Option<Measurement>) + 'static,
) {
    let url = NSString::from_str(route.url.as_str());
    let args = NSDictionary::from_slices(&[&*NSString::from_str("expectedUrl")], &[&***url]);
    let completion = RcBlock::new(move |object: *mut AnyObject, error: *mut NSError| {
        let result = unsafe { object.as_ref() }
            .filter(|_| error.is_null())
            .and_then(|object| object.downcast_ref::<NSString>())
            .filter(|raw| raw.length() <= MAX_MEASUREMENT_BYTES)
            .and_then(|raw| Measurement::parse(&raw.to_string(), viewport));
        callback(result);
    });
    unsafe {
        let world =
            WKContentWorld::worldWithName(&NSString::from_str("Velox Review Evidence"), mtm);
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(MEASURE),
            Some(&args),
            None,
            &world,
            Some(&completion),
        );
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxReviewPanelDelegate"]
    pub struct PanelDelegate;

    unsafe impl NSObjectProtocol for PanelDelegate {}

    unsafe impl WKScriptMessageHandler for PanelDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let parsed = unsafe {
                let frame = message.frameInfo();
                let Some(view) = message.webView() else {
                    return;
                };
                if !frame.isMainFrame()
                    || frame
                        .request()
                        .URL()
                        .and_then(|url| url.absoluteString())
                        .is_none_or(|value| value.to_string() != PANEL_URL)
                    || view_url(&view).as_deref() != Some(PANEL_URL)
                {
                    return;
                }
                let body = message.body();
                let Some(raw) = body.downcast_ref::<NSString>() else {
                    return;
                };
                if raw.length() > MAX_PANEL_MESSAGE_BYTES {
                    return;
                }
                let raw = raw.to_string();
                if raw.len() > MAX_PANEL_MESSAGE_BYTES {
                    return;
                }
                serde_json::from_str::<Message>(&raw)
                    .ok()
                    .map(|value| (view, value))
            };
            if let Some((view, message)) = parsed {
                crate::app::on_review_panel_message(&view, message);
            }
        }
    }

    unsafe impl WKNavigationDelegate for PanelDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allowed = unsafe {
                action
                    .targetFrame()
                    .is_some_and(|frame| frame.isMainFrame())
                    && action
                        .request()
                        .URL()
                        .and_then(|url| url.absoluteString())
                        .is_some_and(|value| value.to_string() == PANEL_URL)
            };
            decision.call((action_policy(allowed),));
        }
    }

    unsafe impl WKURLSchemeHandler for PanelDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            unsafe {
                let Some(url) = task.request().URL() else {
                    return;
                };
                let allowed = url
                    .absoluteString()
                    .is_some_and(|value| value.to_string() == PANEL_URL);
                let keys = [
                    NSString::from_str("Content-Type"),
                    NSString::from_str("Content-Security-Policy"),
                ];
                let values = [
                    NSString::from_str("text/html; charset=utf-8"),
                    NSString::from_str(
                        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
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

fn action_policy(allowed: bool) -> WKNavigationActionPolicy {
    if allowed {
        WKNavigationActionPolicy::Allow
    } else {
        WKNavigationActionPolicy::Cancel
    }
}

pub fn panel(mtm: MainThreadMarker) -> (Retained<WKWebView>, Retained<PanelDelegate>) {
    unsafe {
        let delegate: Retained<PanelDelegate> = msg_send![PanelDelegate::alloc(mtm), init];
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        config.userContentController().addScriptMessageHandler_name(
            ProtocolObject::from_ref(&*delegate),
            &NSString::from_str("veloxReviewPreview"),
        );
        config.setURLSchemeHandler_forURLScheme(
            Some(ProtocolObject::from_ref(&*delegate)),
            &NSString::from_str(SCHEME),
        );
        let view =
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::ZERO, &config);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let url = NSURL::URLWithString(&NSString::from_str(PANEL_URL)).expect("Review panel URL");
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
        (view, delegate)
    }
}

pub fn render(view: &WKWebView, state: &impl Serialize) {
    if let Ok(json) = serde_json::to_string(state) {
        crate::webview::run_js_void(view, &format!("window.veloxReviewPreviewState?.({json})"));
    }
}

pub struct NavigationState {
    route: Route,
    permit_initial_get: Cell<bool>,
    security: Cell<Option<Security>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxReviewNavigationDelegate"]
    #[ivars = NavigationState]
    pub struct ReviewNavigation;

    unsafe impl NSObjectProtocol for ReviewNavigation {}

    unsafe impl WKUIDelegate for ReviewNavigation {
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn deny_media(
            &self,
            _view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            _kind: WKMediaCaptureType,
            decision: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decision.call((WKPermissionDecision::Deny,));
        }

        #[unsafe(method(webView:requestDeviceOrientationAndMotionPermissionForOrigin:initiatedByFrame:decisionHandler:))]
        fn deny_motion(
            &self,
            _view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            decision: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decision.call((WKPermissionDecision::Deny,));
        }
    }

    unsafe impl WKNavigationDelegate for ReviewNavigation {
        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn authenticate(
            &self,
            _view: &WKWebView,
            challenge: &NSURLAuthenticationChallenge,
            decision: &DynBlock<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>,
        ) {
            let method = challenge.protectionSpace().authenticationMethod();
            let disposition = if method.to_string()
                == unsafe { NSURLAuthenticationMethodServerTrust }.to_string()
            {
                NSURLSessionAuthChallengeDisposition::PerformDefaultHandling
            } else {
                NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge
            };
            decision.call((disposition, std::ptr::null_mut()));
        }

        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let state = self.ivars();
            let allowed = unsafe {
                let request = action.request();
                action
                    .targetFrame()
                    .is_some_and(|frame| frame.isMainFrame())
                    && !action.shouldPerformDownload()
                    && request
                        .HTTPMethod()
                        .is_some_and(|method| method.to_string() == "GET")
                    && request
                        .URL()
                        .and_then(|url| url.absoluteString())
                        .is_some_and(|url| url.to_string() == state.route.url.as_str())
                    && state.permit_initial_get.replace(false)
            };
            decision.call((action_policy(allowed),));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            decision: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let state = self.ivars();
            let is_main_frame = unsafe { response.isForMainFrame() };
            let policy = unsafe {
                let info = response.response();
                if is_main_frame
                    && response.canShowMIMEType()
                    && let Some(url) = info
                        .URL()
                        .and_then(|url| url.absoluteString())
                        .map(|url| url.to_string())
                    && url == state.route.url.as_str()
                    && info.MIMEType().is_some_and(|mime| {
                        matches!(
                            mime.to_string().as_str(),
                            "text/html" | "application/xhtml+xml"
                        )
                    })
                    && let Some(http) = info.downcast_ref::<NSHTTPURLResponse>()
                    && (200..300).contains(&http.statusCode())
                {
                    let header = |name| {
                        http.valueForHTTPHeaderField(&NSString::from_str(name))
                            .map(|value| value.to_string())
                    };
                    state.security.set(
                        review_diagnostics::observe(
                            &state.route.url,
                            &url,
                            is_main_frame,
                            SelectedHeaders {
                                content_security_policy: header("Content-Security-Policy")
                                    .as_deref(),
                                content_security_policy_report_only: header(
                                    "Content-Security-Policy-Report-Only",
                                )
                                .as_deref(),
                                x_frame_options: header("X-Frame-Options").as_deref(),
                                x_content_type_options: header("X-Content-Type-Options").as_deref(),
                            },
                        )
                        .map(|diagnostics| diagnostics.security),
                    );
                    WKNavigationResponsePolicy::Allow
                } else {
                    if is_main_frame {
                        state.security.set(None);
                    }
                    WKNavigationResponsePolicy::Cancel
                }
            };
            decision.call((policy,));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, view: &WKWebView, navigation: Option<&WKNavigation>) {
            if let Some(navigation) = navigation {
                crate::app::on_review_document_loaded(view, navigation);
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed_provisional(
            &self,
            view: &WKWebView,
            navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            self.ivars().security.set(None);
            if let Some(navigation) = navigation {
                crate::app::on_review_document_failed(view, navigation);
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed(&self, view: &WKWebView, navigation: Option<&WKNavigation>, _error: &NSError) {
            self.ivars().security.set(None);
            if let Some(navigation) = navigation {
                crate::app::on_review_document_failed(view, navigation);
            }
        }
    }
);

pub struct CaptureView {
    pub view: Retained<WKWebView>,
    pub navigation: Retained<WKNavigation>,
    delegate: Retained<ReviewNavigation>,
}

impl CaptureView {
    pub(crate) fn security(&self) -> Option<Security> {
        self.delegate.ivars().security.get()
    }

    pub fn load(
        mtm: MainThreadMarker,
        route: &Route,
        viewport: ReviewViewport,
        rules: &WKContentRuleList,
    ) -> Option<Self> {
        unsafe {
            let url = NSURL::URLWithString(&NSString::from_str(route.url.as_str()))?;
            let request = NSURLRequest::initWithURL_cachePolicy_timeoutInterval(
                NSURLRequest::alloc(),
                &url,
                NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData,
                5.0,
            );
            let delegate: Retained<ReviewNavigation> = msg_send![
                super(ReviewNavigation::alloc(mtm).set_ivars(NavigationState {
                    route: route.clone(),
                    permit_initial_get: Cell::new(true),
                    security: Cell::new(None),
                })),
                init
            ];
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config.userContentController().addContentRuleList(rules);
            let frame = CGRect::new(CGPoint::ZERO, viewport_size(viewport));
            let view =
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            let navigation = view.loadRequest(&request)?;
            Some(Self {
                view,
                navigation,
                delegate,
            })
        }
    }
}

impl Drop for CaptureView {
    fn drop(&mut self) {
        unsafe {
            self.view.setNavigationDelegate(None);
            self.view.stopLoading();
        }
    }
}

/// Compile in a transient store so the route never enters either browser profile.
pub fn compile_rules(
    mtm: MainThreadMarker,
    route: &Route,
    callback: impl Fn(Option<Retained<WKContentRuleList>>) + 'static,
) -> bool {
    struct TemporaryStore(PathBuf);
    impl Drop for TemporaryStore {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    use std::os::unix::fs::DirBuilderExt;
    let path = std::env::temp_dir().join(format!("velox-preview-{}", uuid::Uuid::new_v4()));
    if std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .is_err()
    {
        return false;
    }
    let directory = TemporaryStore(path);
    let Some(path) = directory.0.to_str() else {
        return false;
    };
    let location = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), true);
    let Some(store) = (unsafe { WKContentRuleListStore::storeWithURL(Some(&location), mtm) })
    else {
        return false;
    };
    let store_until_completion = store.clone();
    let completion = RcBlock::new(move |rules: *mut WKContentRuleList, error: *mut NSError| {
        let _keep_alive = (&directory, &store_until_completion);
        callback(if error.is_null() {
            unsafe { Retained::retain(rules) }
        } else {
            None
        });
    });
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str("exact-route")),
            Some(&NSString::from_str(&route.network_rules())),
            Some(&completion),
        );
    }
    true
}

pub fn snapshot(
    view: &WKWebView,
    mtm: MainThreadMarker,
    callback: impl Fn(Option<&NSImage>) + 'static,
) {
    let cfg = unsafe { WKSnapshotConfiguration::new(mtm) };
    unsafe {
        cfg.setRect(view.bounds());
        cfg.setSnapshotWidth(Some(&NSNumber::new_f64(
            view.bounds().size.width.min(960.0),
        )));
        cfg.setAfterScreenUpdates(true);
    }
    let completion = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        callback(unsafe { image.as_ref() }.filter(|_| error.is_null()));
    });
    unsafe { view.takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &completion) };
}

pub fn encode_snapshot(image: &NSImage, viewport: ReviewViewport) -> Option<String> {
    let size = image.size();
    let viewport = viewport_size(viewport);
    let expected_width = viewport.width.min(960.0);
    let expected_height = viewport.height * expected_width / viewport.width;
    if (size.width - expected_width).abs() > 1.0 || (size.height - expected_height).abs() > 1.0 {
        return None;
    }
    encode_crop(image)
}

pub fn encode_crop(image: &NSImage) -> Option<String> {
    const MAX_TIFF_BYTES: usize = 24 * 1024 * 1024;
    let tiff = image
        .TIFFRepresentation()
        .filter(|data| data.len() <= MAX_TIFF_BYTES)?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let (width, height) = (rep.pixelsWide(), rep.pixelsHigh());
    if !(1..=2560).contains(&width) || !(1..=2048).contains(&height) {
        return None;
    }
    let data = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())?
    };
    if data.len() > MAX_REVIEW_IMAGE_BASE64_BYTES / 4 * 3
        || !valid_png(&data.to_vec(), width, height)
    {
        return None;
    }
    Some(
        data.base64EncodedStringWithOptions(NSDataBase64EncodingOptions::empty())
            .to_string(),
    )
}

fn valid_png(data: &[u8], width: isize, height: isize) -> bool {
    data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && data.get(16..20) == Some((width as u32).to_be_bytes().as_slice())
        && data.get(20..24) == Some((height as u32).to_be_bytes().as_slice())
        && data.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measurement_json(overflow_px: i32) -> serde_json::Value {
        json!({
            "metrics": {
                "viewportWidth": 390, "viewportHeight": 844, "documentWidth": 390 + overflow_px,
                "documentHeight": 844, "overflowPx": overflow_px, "missingAlt": 2, "missingLabels": 1
            },
            "scanLimited": false
        })
    }

    fn overflow_hint_json() -> serde_json::Value {
        json!({
            "kind": "candidate", "path": [{"tag": "main", "nthChild": 1}],
            "leftPx": 0, "rightPx": 788
        })
    }

    #[test]
    fn measurement_round_trips_observational_overflow_without_changing_metrics() {
        let baseline = measurement_json(0);
        let baseline = Measurement::parse(&baseline.to_string(), ReviewViewport::Phone).unwrap();
        assert!(baseline.overflow_hints.is_empty());

        let hint = overflow_hint_json();
        let mut current = measurement_json(398);
        current["overflowHints"] = json!([hint]);
        let current = Measurement::parse(&current.to_string(), ReviewViewport::Phone).unwrap();
        assert_eq!(json!(current.overflow_hints), json!([hint]));
        assert_eq!(
            current.metrics.delta(baseline.metrics, false).overflow_px,
            398
        );
    }

    #[test]
    fn measurement_drops_out_of_scope_overflow_data_and_preserves_metrics() {
        let parse =
            |raw: &serde_json::Value| Measurement::parse(&raw.to_string(), ReviewViewport::Phone);
        let metrics = parse(&measurement_json(398)).unwrap().metrics;
        let hint = overflow_hint_json();
        let cases = [
            json!(null),
            json!([hint, hint, hint, hint]),
            json!([{"kind": "cause", "path": [], "leftPx": 0, "rightPx": 788}]),
            json!([{"kind": "candidate", "path": [], "leftPx": 0, "rightPx": 788, "text": "x"}]),
            json!([{"kind": "candidate", "path": [], "leftPx": 0, "rightPx": 900}]),
            json!([{"kind": "candidate", "path": [], "leftPx": -20000001, "rightPx": 788}]),
            json!([{"kind": "candidate", "path": [], "leftPx": 0, "rightPx": 788.5}]),
            json!([{"kind": "candidate", "path": [], "leftPx": 390, "rightPx": 300}]),
            json!([{"kind": "candidate", "path": [], "leftPx": 0, "rightPx": 390}]),
        ];
        for hints in cases {
            let mut raw = measurement_json(398);
            raw["overflowHints"] = hints;
            let result = parse(&raw).unwrap();
            assert_eq!(result.metrics, metrics);
            assert!(result.overflow_hints.is_empty());
        }

        for path in [
            json!([{"tag": "main#secret", "nthChild": 1}]),
            json!([{"tag": "main", "nthChild": 1, "id": "secret"}]),
            json!([{"tag": "main", "nthChild": 0}]),
            json!([{"tag": "main", "nthChild": 2001}]),
            json!(vec![
                json!({"tag": "main", "nthChild": 1});
                MAX_HINT_DEPTH + 1
            ]),
        ] {
            let mut raw = measurement_json(398);
            raw["overflowHints"] = json!([hint]);
            raw["overflowHints"][0]["path"] = path;
            let result = parse(&raw).unwrap();
            assert_eq!(result.metrics, metrics);
            assert!(result.overflow_hints.is_empty());
        }

        let mut raw = measurement_json(0);
        raw["overflowHints"] = json!([hint]);
        assert!(parse(&raw).unwrap().overflow_hints.is_empty());
        raw["metrics"]["viewportWidth"] = json!(0);
        assert!(parse(&raw).is_none());
        assert!(
            Measurement::parse(
                &" ".repeat(MAX_MEASUREMENT_BYTES + 1),
                ReviewViewport::Phone
            )
            .is_none()
        );
    }

    #[test]
    fn only_accepts_canonical_loopback_http_routes() {
        for raw in [
            "http://localhost:5173/",
            "http://127.0.0.2:3000/dashboard",
            "https://[::1]:8443/folder/page",
            "https://127.0.0.1/path+v1.(test)",
        ] {
            assert_eq!(Route::from_loaded_url(raw).unwrap().url.as_str(), raw);
        }
        for raw in [
            "http://localhost:0/",
            "http://LOCALHOST:5173/",
            "http://localhost:80/",
            "http://localhost",
            "http://localhost:5173/login?token=private",
            "http://localhost:5173/login#token",
            "http://localhost:5173/login?",
            "http://localhost:5173/login#",
            "http://user:pass@localhost/",
            "http://@localhost/",
            "http://localhost@127.0.0.1/",
            "http://localhost.example.com/",
            "http://192.168.1.1/",
            "http://2130706433/",
            "http://127.1/",
            "http://[::ffff:127.0.0.1]/",
            "http://localhost/a/../b",
            "http://localhost/a/%2e%2e/b",
            "http://localhost/a\\b",
            "ftp://localhost/",
            "blob:http://localhost/5ca04b47-d96e-45bd-a776-314156749798",
            "file:///tmp/test",
        ] {
            assert!(Route::from_loaded_url(raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn panel_messages_cannot_supply_a_scope_or_an_action() {
        assert!(matches!(
            serde_json::from_str::<Message>(r#"{"kind":"capture","viewport":"phone"}"#).unwrap(),
            Message::Capture {
                viewport: Some(ReviewViewport::Phone)
            }
        ));
        assert!(matches!(
            serde_json::from_str::<Message>(r#"{"kind":"share","pinId":"42"}"#).unwrap(),
            Message::Share { pin_id } if pin_id == "42"
        ));
        for raw in [
            r#"{"kind":"start","url":"http://localhost:1234/"}"#,
            r#"{"kind":"capture","viewport":"17x22"}"#,
            r#"{"kind":"capture","script":"return 1"}"#,
            r#"{"kind":"share","pinId":"42","message":"send"}"#,
            r#"{"kind":"navigate"}"#,
        ] {
            assert!(serde_json::from_str::<Message>(raw).is_err(), "{raw}");
        }
    }
}
