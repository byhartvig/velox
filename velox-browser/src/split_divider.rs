//! The draggable gap between the two panes of a split view. Shows a small pill on hover,
//! resizes the panes while dragged and resets to 50/50 on double-click.

use objc2::rc::Retained;
use objc2::{MainThreadOnly, msg_send};
use objc2_app_kit::{NSCursor, NSEvent, NSResponder, NSView};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSObject;
use objc2_quartz_core::CALayer;

objc2::define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxSplitDivider"]
    pub struct SplitDivider;

    impl SplitDivider {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(resetCursorRects))]
        #[allow(deprecated)]
        fn reset_cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &NSCursor::resizeLeftRightCursor());
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _e: &NSEvent) {
            self.set_pill(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            self.set_pill(false);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            if e.clickCount() >= 2 {
                crate::app::on_split_divider(None);
            } else {
                self.set_pill(true);
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            crate::app::on_split_divider(Some(e.locationInWindow().x));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            crate::app::on_split_divider_end();
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            for a in self.trackingAreas().to_vec() {
                self.removeTrackingArea(&a);
            }
            use objc2_app_kit::NSTrackingAreaOptions as O;
            let area = unsafe {
                objc2_app_kit::NSTrackingArea::initWithRect_options_owner_userInfo(
                    <objc2_app_kit::NSTrackingArea as objc2::AnyThread>::alloc(),
                    self.bounds(),
                    O::MouseEnteredAndExited | O::ActiveInKeyWindow | O::InVisibleRect,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            let _: () = unsafe { msg_send![super(self), layout] };
            self.place_pill();
        }
    }
);

const PILL_W: f64 = 4.0;
const PILL_H: f64 = 40.0;

impl SplitDivider {
    pub fn new(mtm: objc2::MainThreadMarker) -> Retained<Self> {
        let v: Retained<Self> = unsafe { msg_send![Self::alloc(mtm), initWithFrame: CGRect::ZERO] };
        v.setWantsLayer(true);
        if let Some(layer) = v.layer() {
            let pill = CALayer::new();
            pill.setCornerRadius(PILL_W / 2.0);
            pill.setOpacity(0.0);
            pill.setName(Some(&objc2_foundation::NSString::from_str("pill")));
            layer.addSublayer(&pill);
        }
        v.setHidden(true);
        v
    }

    /// Pill colour follows the theme (light text colour on dark, dark on light).
    pub fn set_colors(&self, color: &objc2_app_kit::NSColor) {
        if let Some(p) = self.pill() {
            let cg = color.colorWithAlphaComponent(0.55).CGColor();
            p.setBackgroundColor(Some(&cg));
        }
    }

    pub fn set_frame_and_pill(&self, frame: CGRect) {
        self.setFrame(frame);
        self.place_pill();
    }

    fn place_pill(&self) {
        let b = self.bounds();
        if let Some(p) = self.pill() {
            objc2_quartz_core::CATransaction::begin();
            objc2_quartz_core::CATransaction::setDisableActions(true);
            p.setFrame(CGRect::new(
                CGPoint::new((b.size.width - PILL_W) / 2.0, (b.size.height - PILL_H) / 2.0),
                CGSize::new(PILL_W, PILL_H),
            ));
            objc2_quartz_core::CATransaction::commit();
        }
    }

    fn set_pill(&self, on: bool) {
        if let Some(p) = self.pill() {
            p.setOpacity(if on { 1.0 } else { 0.0 });
        }
    }

    fn pill(&self) -> Option<Retained<CALayer>> {
        let layer = self.layer()?;
        let subs = unsafe { layer.sublayers() }?;
        subs.to_vec().into_iter().find(|l| l.name().is_some_and(|n| n.to_string() == "pill"))
    }
}
