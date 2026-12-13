//! Shared hover behaviour for icon buttons: the icon turns white while the pointer is over
//! it and the cursor becomes a pointing hand.
use objc2::rc::{Retained, Weak};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSButton, NSColor, NSCursor, NSEvent, NSTrackingArea, NSTrackingAreaOptions};
use objc2_foundation::NSObject;
use std::cell::RefCell;

pub struct HoverIvars {
    button: Weak<NSButton>,
    tint: bool,
    resting: RefCell<Option<Retained<NSColor>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxHoverTracker"]
    #[ivars = HoverIvars]
    pub struct HoverTracker;

    impl HoverTracker {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _e: &NSEvent) {
            if let Some(b) = self.ivars().button.load().filter(|_| self.ivars().tint) {
                if b.isEnabled() {
                    *self.ivars().resting.borrow_mut() = b.contentTintColor();
                    b.setContentTintColor(Some(&NSColor::whiteColor()));
                }
            }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            if let Some(b) = self.ivars().button.load().filter(|_| self.ivars().tint) {
                if let Some(color) = self.ivars().resting.borrow_mut().take() {
                    b.setContentTintColor(Some(&color));
                } else {
                    b.setContentTintColor(None);
                }
            }
        }

        #[unsafe(method(cursorUpdate:))]
        fn cursor_update(&self, _e: &NSEvent) {
            NSCursor::pointingHandCursor().set();
        }
    }
);

thread_local! {
    /// Tracking areas don't retain their owner; keep one tracker per button alive here.
    static TRACKERS: RefCell<Vec<Retained<HoverTracker>>> = const { RefCell::new(Vec::new()) };
}

/// Makes an icon button turn white on hover and show a pointing-hand cursor.
pub fn attach(button: &NSButton) {
    attach_with(button, true);
}

/// Pointing-hand cursor only (buttons with their own colours, like pinned chats).
pub fn attach_cursor(button: &NSButton) {
    attach_with(button, false);
}

fn attach_with(button: &NSButton, tint: bool) {
    let mtm = MainThreadMarker::from(button);
    TRACKERS.with(|t| t.borrow_mut().retain(|tr| tr.ivars().button.load().is_some()));
    let tracker: Retained<HoverTracker> = {
        let this = mtm.alloc::<HoverTracker>().set_ivars(HoverIvars {
            button: Weak::new(button),
            tint,
            resting: RefCell::new(None),
        });
        unsafe { msg_send![super(this), init] }
    };
    let options = NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::CursorUpdate
        | NSTrackingAreaOptions::ActiveInKeyWindow
        | NSTrackingAreaOptions::InVisibleRect;
    let area = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            <NSTrackingArea as objc2::AnyThread>::alloc(),
            button.bounds(),
            options,
            Some(&tracker),
            None,
        )
    };
    button.addTrackingArea(&area);
    TRACKERS.with(|t| t.borrow_mut().push(tracker));
}
