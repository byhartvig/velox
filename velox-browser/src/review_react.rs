//! A bounded observation of React DOM marker names in a disposable review.

use crate::review_preview::{CaptureView, Route};
use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Weak;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSError, NSString};
use objc2_web_kit::{WKContentWorld, WKWebView};
use serde::Serialize;

const PROBE: &str = r#"
if (location.href !== expectedUrl || document.readyState !== 'complete' ||
    !document.documentElement) return 'unavailable';

const ownNames = Object.getOwnPropertyNames;
const walker = document.createTreeWalker(document, NodeFilter.SHOW_ELEMENT);
const hostPrefix = '__reactFiber$';
const rootPrefix = '__reactContainer$';
for (let visited = 0; visited < 2048; visited++) {
    const element = walker.nextNode();
    if (!element) break;
    const names = ownNames(element);
    for (let i = 0; i < 256 && i < names.length; i++) {
        const name = names[i];
        if (typeof name === 'string' &&
            ((name.length > hostPrefix.length && name.startsWith(hostPrefix)) ||
             (name.length > rootPrefix.length && name.startsWith(rootPrefix)))) {
            return location.href === expectedUrl ? 'detected' : 'unavailable';
        }
    }
}
return location.href === expectedUrl ? 'notDetected' : 'unavailable';
"#;

/// Signals from a bounded sample of the main document's light DOM.
/// Page code can forge markers or change what the probe observes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ReactObservation {
    /// A sampled element had a React-like own property name.
    Detected,
    /// No matching marker was observed in the sample.
    NotDetected,
    Unavailable,
}

impl ReactObservation {
    fn from_webkit(result: &AnyObject) -> Self {
        let Some(value) = result
            .downcast_ref::<NSString>()
            .filter(|value| value.length() <= "notDetected".len())
        else {
            return Self::Unavailable;
        };
        if value.isEqualToString(&NSString::from_str("detected")) {
            Self::Detected
        } else if value.isEqualToString(&NSString::from_str("notDetected")) {
            Self::NotDetected
        } else {
            Self::Unavailable
        }
    }
}

fn ready(view: &WKWebView, route: &Route) -> bool {
    !unsafe { view.isLoading() } && route.is_current(view)
}

/// Call after the capture's main-frame navigation finishes, with the approved session route.
/// A preflight rejection calls back inline. The caller should discard stale capture results.
pub(crate) fn observe(
    capture: &CaptureView,
    mtm: MainThreadMarker,
    route: &Route,
    callback: impl Fn(ReactObservation) + 'static,
) {
    if Route::from_loaded_url(route.url.as_str()).as_ref() != Some(route)
        || !ready(&capture.view, route)
    {
        callback(ReactObservation::Unavailable);
        return;
    }

    let url = NSString::from_str(route.url.as_str());
    let arguments = NSDictionary::from_slices(&[&*NSString::from_str("expectedUrl")], &[&***url]);
    let view = Weak::from_retained(&capture.view);
    let route = route.clone();
    let completion = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
        let observation = if error.is_null() && view.load().is_some_and(|view| ready(&view, &route))
        {
            unsafe { result.as_ref() }
                .map(ReactObservation::from_webkit)
                .unwrap_or(ReactObservation::Unavailable)
        } else {
            ReactObservation::Unavailable
        };
        callback(observation);
    });

    unsafe {
        // React attaches expando properties to page-world DOM wrappers. A separate
        // content world sees the same DOM tree through different wrappers.
        let world = WKContentWorld::pageWorld(mtm);
        capture
            .view
            .callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(PROBE),
                Some(&arguments),
                None,
                &world,
                Some(&completion),
            );
    }
}
