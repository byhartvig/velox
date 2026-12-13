//! A tab in the top bar. Shows its close button on hover (always on the active tab)
//! and closes on middle-click, so any tab can be closed without activating it first.

use objc2::rc::Retained;
use objc2::MainThreadOnly;
use objc2_app_kit::{NSButton, NSEvent, NSResponder, NSUserInterfaceItemIdentification, NSView};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSObject, NSString};

const CLOSE_ID: &str = "velox.tab.close";

objc2::define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxTabChip"]
    pub struct TabChip;

    impl TabChip {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _e: &NSEvent) {
            if let Some(b) = self.close_button() {
                b.setHidden(false);
            }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            if !self.is_active() {
                if let Some(b) = self.close_button() {
                    b.setHidden(true);
                }
            }
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, e: &NSEvent) {
            // Middle button closes the tab
            if e.buttonNumber() == 2 {
                if let Some(b) = self.close_button() {
                    crate::app::close_tab_at(b.tag());
                }
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            let _: () = unsafe { objc2::msg_send![super(self), updateTrackingAreas] };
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
    }
);

impl TabChip {
    pub fn new(mtm: objc2::MainThreadMarker, frame: CGRect, active: bool) -> Retained<Self> {
        let chip: Retained<Self> = unsafe { objc2::msg_send![Self::alloc(mtm), initWithFrame: frame] };
        if active {
            chip.setIdentifier(Some(&NSString::from_str("active")));
        }
        chip
    }

    /// Marks a button as this chip's close button (found again on hover).
    pub fn set_close_button(&self, b: &NSButton) {
        b.setIdentifier(Some(&NSString::from_str(CLOSE_ID)));
        b.setHidden(!self.is_active());
    }

    pub fn tab_tag(&self) -> Option<isize> {
        self.close_button().map(|button| button.tag())
    }

    fn is_active(&self) -> bool {
        self.identifier().map(|s| s.to_string() == "active").unwrap_or(false)
    }

    fn close_button(&self) -> Option<Retained<NSButton>> {
        self.subviews().to_vec().into_iter().find_map(|v| {
            if v.identifier().map(|s| s.to_string() == CLOSE_ID).unwrap_or(false) {
                v.downcast::<NSButton>().ok()
            } else {
                None
            }
        })
    }
}
