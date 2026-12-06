//! Redacts editable controls and opaque components in a disposable review view.
//! Screenshot preparation requires public closed-shadow access in WebKit.
//!
//! Synthetic WebKit QA fixture for an authorized loopback route. Expect six
//! masks, with the heading, labels, and submit button still visible.
//!
//! ```html
//! <!doctype html>
//! <meta charset="utf-8">
//! <style>body{font:16px system-ui}label,textarea{display:block}</style>
//! <main id="root">
//!   <h1>Preview account</h1>
//!   <label>Search <input type="search" value="synthetic query"></label>
//!   <form>
//!     <label>Email <input type="email" value="demo@example.invalid"></label>
//!     <label>Password <input type="password" value="fixture-only"></label>
//!     <button type="submit">Sign in</button>
//!   </form>
//!   <textarea aria-label="Notes">Synthetic note</textarea>
//!   <div id="programmatic"></div>
//!   <div><template shadowrootmode="closed">
//!     <span>Synthetic declarative widget</span>
//!   </template></div>
//! </main>
//! <script>
//!   document.querySelector('#programmatic').attachShadow({mode:'closed'}).innerHTML =
//!     '<span>Synthetic widget</span>';
//! </script>
//! ```

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{ClassType, MainThreadMarker, Message, msg_send, sel};
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSString};
use objc2_web_kit::{WKContentWorld, WKWebView};
use std::cell::OnceCell;
use url::Url;

const MAX_MASKS: u32 = 256;

thread_local! {
    // Preserve the isolated JavaScript world between prepare and validate,
    // including captures where the page has no masked elements.
    static REDACTION_WORLD: OnceCell<Option<Retained<WKContentWorld>>> = const { OnceCell::new() };
}

fn closed_shadow_world(_mtm: MainThreadMarker) -> Option<Retained<WKContentWorld>> {
    // Look up the public macOS 27 API at runtime for older deployments.
    let configuration_class = AnyClass::get(c"WKContentWorldConfiguration")?;
    let world_class = WKContentWorld::class();
    configuration_class.instance_method(sel!(setAllowAccessingClosedShadowRoots:))?;
    world_class.class_method(sel!(worldWithConfiguration:))?;
    unsafe {
        let configuration: Option<Retained<AnyObject>> = msg_send![configuration_class, new];
        let configuration = configuration?;
        let _: () = msg_send![&*configuration, setAllowAccessingClosedShadowRoots: Bool::YES];
        msg_send![world_class, worldWithConfiguration: &*configuration]
    }
}

const PREPARE: &str = r#"
if (location.href !== expectedUrl || document.readyState !== 'complete' ||
    !['text/html', 'application/xhtml+xml'].includes(document.contentType) || !document.body ||
    document.designMode !== 'off' || globalThis.veloxRedactionCheck) return null;

const createDiv = () => document.createElementNS('http://www.w3.org/1999/xhtml', 'div');
const overlay = createDiv();
const overlayRoot = overlay.attachShadow({mode: 'closed'});
if (overlay.shadowRoot !== overlayRoot || overlayRoot.mode !== 'closed') return null;

const root = document.documentElement;
const maxElements = 20000, maxMasks = 256, maxCoordinate = 20000000;
const width = innerWidth, height = innerHeight;
const scrollLeft = scrollX, scrollTop = scrollY;
if (!(width > 0 && width <= maxCoordinate && height > 0 && height <= maxCoordinate)) return null;

const roots = [document];
const coveredRoots = new Set();
const authorShadow = element => {
    const shadow = element.shadowRoot;
    return shadow?.mode === 'open' || shadow?.mode === 'closed' ? shadow : null;
};
const targets = new Map();
const boxDisplays = new Set(['none', 'block', 'inline-block', 'flow-root',
    'flex', 'inline-flex', 'grid', 'inline-grid', 'list-item']);
const finiteCoordinate = number => Number.isFinite(number) && Math.abs(number) <= maxCoordinate;
const boxKeys = ['left', 'top', 'width', 'height'];
const sameBox = (actual, expected) => boxKeys.every(key =>
    finiteCoordinate(actual[key]) && Math.abs(actual[key] - expected[key]) <= 1);
const topLayer = [':modal', ':popover-open', ':fullscreen', ':active-view-transition']
    .filter(selector => CSS.supports('selector(' + selector + ')')).join(', ');
const inTopLayer = element => topLayer && element.matches(topLayer);
const sensitive = 'input, textarea, select, [contenteditable]:not([contenteditable="false" i]), ' +
    'iframe, frame, object, embed, applet, canvas, video, portal, fencedframe';
let visited = 0;
for (const scope of roots) {
    const walker = document.createTreeWalker(scope, NodeFilter.SHOW_ELEMENT);
    for (let element; (element = walker.nextNode());) {
        if (++visited > maxElements || inTopLayer(element)) return null;
        const shadow = authorShadow(element);
        const closed = shadow?.mode === 'closed';
        const covered = coveredRoots.has(scope);
        if (shadow) {
            roots.push(shadow);
            if (covered || closed) coveredRoots.add(shadow);
        }
        // Check top-layer state and watch mutations even inside masked hosts.
        if (covered) continue;

        const opaqueShadow = closed ||
            (!shadow && (element.localName.includes('-') || element.hasAttribute('is')));
        if (!opaqueShadow && !element.matches(sensitive)) continue;
        if (element === root || element === document.body || !element.style ||
            targets.size === maxMasks) return null;

        const computed = getComputedStyle(element);
        let display = computed.display;
        // An element without its own box cannot suppress its descendants as a group.
        if (display === 'contents') return null;
        let originalBox, intrinsicSize;
        if (opaqueShadow) {
            // Closed shadow descendants can paint in the top layer. Skip the
            // host's contents in WebKit, including those descendants.
            const inline = display === 'inline';
            if (inline) display = 'inline-block';
            if (!boxDisplays.has(display)) return null;
            if (inline && element.getClientRects().length > 1) return null;
            originalBox = element.getBoundingClientRect();
            if (!boxKeys.every(key => finiteCoordinate(originalBox[key]))) return null;
            if (display !== 'none') {
                // Preserve the host's measured content-box size under containment.
                const paddingWidth = parseFloat(computed.paddingLeft) + parseFloat(computed.paddingRight);
                const paddingHeight = parseFloat(computed.paddingTop) + parseFloat(computed.paddingBottom);
                const borderWidth = inline ? parseFloat(computed.borderLeftWidth) + parseFloat(computed.borderRightWidth) : 0;
                const borderHeight = inline ? parseFloat(computed.borderTopWidth) + parseFloat(computed.borderBottomWidth) : 0;
                const contentWidth = Math.max(0, (inline ? element.offsetWidth : element.clientWidth) - paddingWidth - borderWidth);
                const contentHeight = Math.max(0, (inline ? element.offsetHeight : element.clientHeight) - paddingHeight - borderHeight);
                if (![contentWidth, contentHeight].every(finiteCoordinate)) return null;
                intrinsicSize = contentWidth + 'px ' + contentHeight + 'px';
            }
        }
        targets.set(element, {display, opaqueShadow, originalBox, intrinsicSize});
    }
}

let changed = false;
const observer = new MutationObserver(() => { changed = true; });
const watch = scope => observer.observe(scope, {
    subtree: true, childList: true, attributes: true, characterData: true
});
for (const scope of roots) watch(scope);

// Suppress paint at the source, including overflowing descendants and native
// control paint that can extend outside an element's layout box.
for (const [element, {display, opaqueShadow, intrinsicSize}] of targets) {
    const style = element.style;
    style.setProperty('transition-property', 'none', 'important');
    style.setProperty('display', display, 'important');
    style.setProperty('opacity', '0', 'important');
    if (opaqueShadow) {
        if (intrinsicSize) style.setProperty('contain-intrinsic-size', intrinsicSize, 'important');
        style.setProperty('content-visibility', 'hidden', 'important');
    }
}
if (observer.takeRecords().some(record => record.type !== 'attributes' ||
    record.attributeName !== 'style' || !targets.has(record.target))) return null;

const rectangles = [];
for (const element of targets.keys()) {
    if (!element.isConnected || getComputedStyle(element).opacity !== '0') return null;
    const rects = element.getClientRects();
    if (rects.length > maxMasks) return null;
    for (const rect of rects) {
        const edges = [rect.left, rect.top, rect.right, rect.bottom];
        if (!edges.every(finiteCoordinate)) return null;
        if (rect.width <= 0 || rect.height <= 0) continue;
        const left = Math.max(0, Math.floor(rect.left)), top = Math.max(0, Math.floor(rect.top));
        const right = Math.min(width, Math.ceil(rect.right)), bottom = Math.min(height, Math.ceil(rect.bottom));
        if (right <= left || bottom <= top) continue;
        if (rectangles.length === maxMasks) return null;
        rectangles.push({left, top, width: right - left, height: bottom - top});
    }
}

if (rectangles.length) {
    overlay.style.cssText = 'all:initial!important;display:block!important;position:fixed!important;' +
        'inset:0!important;z-index:2147483647!important;pointer-events:none!important;';
    for (const rect of rectangles) {
        const mask = createDiv();
        mask.style.cssText = 'position:absolute;background:rgb(224, 224, 224);' +
            'left:' + rect.left + 'px;top:' + rect.top + 'px;width:' + rect.width +
            'px;height:' + rect.height + 'px;';
        overlayRoot.append(mask);
    }
    root.append(overlay);
    const records = observer.takeRecords();
    if (records.length !== 1 || records[0].target !== root ||
        records[0].addedNodes[0] !== overlay) return null;
}
watch(overlayRoot);

const knownRoots = new Set(roots);
globalThis.veloxRedactionCheck = () => {
    // Invalidate even a DOM mutation that was subsequently reverted.
    if (observer.takeRecords().length) changed = true;
    if (changed || location.href !== expectedUrl || document.readyState !== 'complete' ||
        document.designMode !== 'off' || innerWidth !== width || innerHeight !== height ||
        scrollX !== scrollLeft || scrollY !== scrollTop) return null;

    // Attaching a shadow root does not produce a mutation record.
    let count = 0, shadowCount = 1;
    for (const scope of roots) {
        const walker = document.createTreeWalker(scope, NodeFilter.SHOW_ELEMENT);
        for (let element; (element = walker.nextNode());) {
            if (++count > maxElements || inTopLayer(element)) return null;
            if (element === overlay) continue;
            const shadow = authorShadow(element);
            if (shadow) {
                if (!knownRoots.has(shadow)) return null;
                shadowCount++;
            }
        }
    }
    if (shadowCount !== roots.length) return null;

    for (const [element, {display, opaqueShadow, originalBox}] of targets) {
        const style = getComputedStyle(element);
        if (!element.isConnected || style.display !== display || style.opacity !== '0' ||
            style.transitionProperty !== 'none') return null;
        if (opaqueShadow && (style.contentVisibility !== 'hidden' ||
            !sameBox(element.getBoundingClientRect(), originalBox))) return null;
    }
    if (rectangles.length && overlay.parentNode !== root) return null;
    const masks = overlayRoot.children;
    for (let i = 0; i < rectangles.length; i++) {
        if (!sameBox(masks[i].getBoundingClientRect(), rectangles[i])) return null;
    }
    return rectangles.length;
};
return globalThis.veloxRedactionCheck();
"#;

const VALIDATE: &str = r#"
if (location.href !== expectedUrl) return null;
return globalThis.veloxRedactionCheck?.() ?? null;
"#;

/// Call once after the exact approved loopback document finishes loading.
/// On success, snapshot immediately and keep the result private until
/// [validate] returns the same count. Destroy the capture view on every path.
pub fn prepare(
    view: &WKWebView,
    mtm: MainThreadMarker,
    exact_url: &str,
    callback: impl Fn(Option<u32>) + 'static,
) {
    evaluate(view, mtm, exact_url, PREPARE, callback);
}

/// Recheck the mask state immediately after the native snapshot completes.
pub fn validate(
    view: &WKWebView,
    mtm: MainThreadMarker,
    exact_url: &str,
    callback: impl Fn(Option<u32>) + 'static,
) {
    evaluate(view, mtm, exact_url, VALIDATE, callback);
}

fn evaluate(
    view: &WKWebView,
    mtm: MainThreadMarker,
    exact_url: &str,
    script: &str,
    callback: impl Fn(Option<u32>) + 'static,
) {
    if !approved_route(exact_url)
        || unsafe { view.configuration().websiteDataStore().isPersistent() }
        || !is_current(view, exact_url)
    {
        callback(None);
        return;
    }
    let Some(world) =
        REDACTION_WORLD.with(|world| world.get_or_init(|| closed_shadow_world(mtm)).clone())
    else {
        callback(None);
        return;
    };
    let expected = exact_url.to_owned();
    let retained_view = view.retain();
    let url = NSString::from_str(exact_url);
    let args = NSDictionary::from_slices(&[&*NSString::from_str("expectedUrl")], &[&***url]);
    let completion = RcBlock::new(move |object: *mut AnyObject, error: *mut NSError| {
        let count = unsafe { object.as_ref() }
            .filter(|_| error.is_null() && is_current(&retained_view, &expected))
            .and_then(|object| object.downcast_ref::<NSNumber>())
            .map(NSNumber::doubleValue)
            .filter(|count| (0.0..=f64::from(MAX_MASKS)).contains(count) && count.fract() == 0.0)
            .map(|count| count as u32);
        callback(count);
    });
    unsafe {
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(script),
            Some(&args),
            None,
            &world,
            Some(&completion),
        );
    }
}

fn approved_route(raw: &str) -> bool {
    if raw.len() > 2048
        || raw.contains(|ch: char| {
            ch.is_whitespace() || ch.is_control() || matches!(ch, '\\' | '?' | '#')
        })
    {
        return false;
    }
    Url::parse(raw).is_ok_and(|url| {
        url.as_str() == raw
            && raw
                .split_once("://")
                .is_some_and(|(_, rest)| !rest.split('/').next().unwrap_or_default().contains('@'))
            && velox_core::t3::loopback_origin(&url.origin().ascii_serialization()).is_some()
    })
}

fn is_current(view: &WKWebView, exact_url: &str) -> bool {
    unsafe {
        !view.isLoading()
            && view
                .URL()
                .and_then(|url| url.absoluteString())
                .is_some_and(|url| url.to_string() == exact_url)
    }
}
