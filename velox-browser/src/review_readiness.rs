use super::{
    BrowserController, Duration, Instant, REVIEW_NAVIGATION_FAILED, ReviewCaptureStage,
    schedule_t3, with_controller,
};
use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSError, NSString};
use objc2_web_kit::WKContentWorld;

const POLL_INTERVAL: Duration = Duration::from_millis(100);
const MAX_WAIT: Duration = Duration::from_millis(1200);
const EVIDENCE_RESERVE: Duration = Duration::from_millis(600);

const STILL_BUSY: &str = "The approved page still reports aria-busy inside its main content. Retry the capture once it finishes.";
const PROBE_FAILED: &str =
    "The approved page’s busy status could not be checked. Retry the capture.";

const SAMPLE: &str = r#"
if (location.href !== expectedUrl || document.readyState !== 'complete') return 'invalid';
if (!document.body) return 'unavailable';

function composedParent(element) {
    const parent = element.parentNode;
    return parent instanceof ShadowRoot ? parent.host : element.parentElement;
}

// Share one scan budget across the light DOM and open shadow roots, including non-elements.
const pending = [];
if (document.body.firstChild) pending.push(document.body.firstChild);
if (document.body.shadowRoot) pending.push(document.body.shadowRoot);
for (let visited = 0; visited < 4000; visited++) {
    const node = pending.pop();
    if (!node) break;
    if (node.nextSibling) pending.push(node.nextSibling);
    if (node.firstChild) pending.push(node.firstChild);
    if (node.nodeType !== Node.ELEMENT_NODE) continue;
    if (node.shadowRoot) pending.push(node.shadowRoot);
    if (node.getAttribute('aria-busy') !== 'true') continue;

    const rect = node.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0 || getComputedStyle(node).visibility !== 'visible') continue;

    let inMain = false;
    let ancestor = node;
    for (let depth = 0; ancestor && depth < 64; depth++, ancestor = composedParent(ancestor)) {
        const style = getComputedStyle(ancestor);
        if (style.display === 'none' || style.opacity === '0' ||
            style.contentVisibility === 'hidden' || ancestor.getAttribute('aria-hidden') === 'true') {
            break;
        }
        if (ancestor.matches('main, [role="main"]')) inMain = true;
        if (inMain && ancestor === document.documentElement) return 'busy';
    }
}
return 'no-signal';
"#;

#[derive(Clone, Copy)]
enum Sample {
    Busy,
    NoSignal,
    InvalidDocument,
    Unavailable,
}

impl BrowserController {
    pub(super) fn start_review_readiness(&mut self, key: uuid::Uuid, view_id: usize) {
        if self.review_view(key, view_id).is_none() {
            return;
        }

        let capture = self.review.pending.as_ref().expect("checked capture");
        let now = Instant::now();
        let budget = MAX_WAIT.min(
            capture
                .deadline
                .saturating_duration_since(now)
                .saturating_sub(EVIDENCE_RESERVE),
        );
        if budget.is_zero() {
            self.complete_review_capture(key, Err(PROBE_FAILED));
            return;
        }
        let deadline = now + budget;
        schedule_t3(
            deadline.saturating_duration_since(Instant::now()),
            move || {
                with_controller(|controller| controller.review_readiness_timed_out(key, view_id));
            },
        );
        self.sample_review_readiness(key, view_id, deadline);
    }

    fn sample_review_readiness(&mut self, key: uuid::Uuid, view_id: usize, deadline: Instant) {
        if !self.is_checking_readiness(key) {
            return;
        }
        if Instant::now() >= deadline {
            self.review_readiness_timed_out(key, view_id);
            return;
        }
        let Some(view) = self.review_view(key, view_id) else {
            return;
        };
        let route = &self.review.session.as_ref().expect("checked capture").route;
        let url = NSString::from_str(route.url.as_str());
        let args = NSDictionary::from_slices(&[&*NSString::from_str("expectedUrl")], &[&***url]);
        let completion = RcBlock::new(move |object: *mut AnyObject, error: *mut NSError| {
            let result = unsafe { object.as_ref() }
                .filter(|_| error.is_null())
                .and_then(|object| object.downcast_ref::<NSString>())
                .filter(|raw| raw.length() <= 11)
                .map(|raw| raw.to_string());
            let sample = match result.as_deref() {
                Some("busy") => Sample::Busy,
                Some("no-signal") => Sample::NoSignal,
                Some("invalid") => Sample::InvalidDocument,
                _ => Sample::Unavailable,
            };
            // Defer even a synchronous completion until the controller can be borrowed.
            schedule_t3(Duration::ZERO, move || {
                with_controller(|controller| {
                    controller.on_review_readiness_sample(key, view_id, deadline, sample);
                });
            });
        });
        unsafe {
            let world = WKContentWorld::worldWithName(
                &NSString::from_str("Velox Review Readiness"),
                self.mtm,
            );
            view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(SAMPLE),
                Some(&args),
                None,
                &world,
                Some(&completion),
            );
        }
    }

    fn on_review_readiness_sample(
        &mut self,
        key: uuid::Uuid,
        view_id: usize,
        deadline: Instant,
        sample: Sample,
    ) {
        if !self.is_checking_readiness(key) || self.review_view(key, view_id).is_none() {
            return;
        }
        if matches!(sample, Sample::InvalidDocument) {
            self.complete_review_capture(key, Err(REVIEW_NAVIGATION_FAILED));
            return;
        }
        if matches!(sample, Sample::Busy) {
            self.review.pending.as_mut().expect("checked capture").stage =
                ReviewCaptureStage::CheckingReadiness { saw_busy: true };
        }
        let now = Instant::now();
        if now >= deadline {
            self.review_readiness_timed_out(key, view_id);
            return;
        }
        match sample {
            Sample::Busy => {
                if now + POLL_INTERVAL < deadline {
                    schedule_t3(POLL_INTERVAL, move || {
                        with_controller(|controller| {
                            controller.sample_review_readiness(key, view_id, deadline);
                        });
                    });
                }
            }
            Sample::NoSignal => {
                self.review.pending.as_mut().expect("checked capture").stage =
                    ReviewCaptureStage::Measuring;
                self.measure_review_document(key, view_id);
            }
            Sample::Unavailable => self.complete_review_capture(key, Err(PROBE_FAILED)),
            Sample::InvalidDocument => unreachable!("handled route failure"),
        }
    }

    fn is_checking_readiness(&self, key: uuid::Uuid) -> bool {
        self.review.pending.as_ref().is_some_and(|capture| {
            capture.key == key
                && matches!(capture.stage, ReviewCaptureStage::CheckingReadiness { .. })
        })
    }

    fn review_readiness_timed_out(&mut self, key: uuid::Uuid, view_id: usize) {
        if !self.is_checking_readiness(key) || self.review_view(key, view_id).is_none() {
            return;
        }
        let capture = self.review.pending.as_ref().expect("checked capture");
        let error = if matches!(
            capture.stage,
            ReviewCaptureStage::CheckingReadiness { saw_busy: true }
        ) {
            STILL_BUSY
        } else {
            PROBE_FAILED
        };
        self.complete_review_capture(key, Err(error));
    }
}
