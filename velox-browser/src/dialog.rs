//! One minimal dialog for all of Velox: a frosted card centred over the window, with a
//! title, an optional body, an optional single-line input, a ghost Cancel and a white primary
//! (red when destructive). Return confirms, Escape or a click outside cancels, and the input
//! (when there is one) has focus with its text selected.
//!
//! It lives in its own borderless child panel so it owns the keyboard while it's open, and the
//! browser's own Escape handling never sees its keys.
//!
//! ```ignore
//! crate::dialog::Dialog::new("New branch")
//!     .body("Branches off main and switches to it.")
//!     .input("", "feat/my-change")
//!     .require_input()
//!     .primary("Create")
//!     .show(&self.window, &self.palette, |r| {
//!         if let crate::dialog::Response::Primary(name) = r { /* … */ }
//!     });
//! ```
//!
//! The callback runs exactly once, on the run-loop turn after the dialog closed (a dialog
//! replaced by a newer one answers `Cancel`), so it may use `with_controller` or open another
//! dialog.

use crate::anim;
use crate::overlays;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAppearanceCustomization, NSBackingStoreType, NSButton, NSColor, NSControlTextEditingDelegate, NSEvent, NSFocusRingType, NSPanel,
    NSResponder, NSTextField, NSTextFieldDelegate, NSTextView, NSView, NSWindow, NSWindowOrderingMode,
    NSWindowStyleMask,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSNotification, NSObject, NSString};
use std::cell::RefCell;

/// How the dialog was answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    /// The primary button (or Return). Carries the input's text ("" without an input).
    Primary(String),
    /// The optional secondary action (e.g. "Use hosted T3").
    Secondary,
    /// Cancel, Escape, a click outside, or replaced by another dialog.
    Cancel,
}

#[derive(Default)]
pub struct Dialog {
    title: String,
    body: Option<String>,
    input: Option<(String, String)>,
    require_input: bool,
    primary: String,
    cancel: Option<String>,
    secondary: Option<String>,
    destructive: bool,
}

impl Dialog {
    pub fn new(title: &str) -> Self {
        Self { title: title.into(), primary: "OK".into(), cancel: Some("Cancel".into()), ..Default::default() }
    }
    pub fn body(mut self, text: &str) -> Self {
        if !text.trim().is_empty() {
            self.body = Some(text.into());
        }
        self
    }
    /// A single-line input with its initial value and placeholder.
    pub fn input(mut self, value: &str, placeholder: &str) -> Self {
        self.input = Some((value.into(), placeholder.into()));
        self
    }
    /// The primary stays disabled while the input is empty.
    pub fn require_input(mut self) -> Self {
        self.require_input = true;
        self
    }
    pub fn primary(mut self, label: &str) -> Self {
        self.primary = label.into();
        self
    }
    /// `None` = no Cancel button (an alert); Escape still answers `Cancel`.
    pub fn cancel(mut self, label: Option<&str>) -> Self {
        self.cancel = label.map(Into::into);
        self
    }
    /// A third, quieter action shown on the left.
    pub fn secondary(mut self, label: &str) -> Self {
        self.secondary = Some(label.into());
        self
    }
    #[allow(dead_code)] // for delete confirmations
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub fn show(self, parent: &NSWindow, palette: &ThemePalette, on_done: impl FnOnce(Response) + 'static) {
        present(self, parent, palette, Box::new(on_done));
    }
}

// ---- Native plumbing --------------------------------------------------------------------------

struct Open {
    parent: Retained<NSWindow>,
    window: Retained<DialogWindow>,
    card: Retained<NSView>,
    field: Option<Retained<NSTextField>>,
    primary: Retained<NSButton>,
    require_input: bool,
    callback: Option<Box<dyn FnOnce(Response)>>,
    _target: Retained<DialogTarget>,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
    static PENDING: RefCell<Vec<(Box<dyn FnOnce(Response)>, Response)>> = const { RefCell::new(Vec::new()) };
}

pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

/// Closes the open dialog (if any) and answers its callback.
pub fn finish(response: Response) {
    let Some(mut open) = OPEN.with(|o| o.borrow_mut().take()) else { return };
    let response = match response {
        Response::Primary(_) => {
            let text = open.field.as_ref().map(|f| f.stringValue().to_string()).unwrap_or_default();
            if open.require_input && text.trim().is_empty() {
                // Not ready yet: put it back and keep the dialog up
                OPEN.with(|o| *o.borrow_mut() = Some(open));
                return;
            }
            Response::Primary(text)
        }
        other => other,
    };
    let window = open.window.clone();
    let parent = open.parent.clone();
    let card = open.card.clone();
    anim::fade_out(&card, 0.12, || {});
    let w2 = window.clone();
    anim::animate(
        0.14,
        move || w2.animator().setAlphaValue(0.0),
        Some(Box::new(move || {
            parent.removeChildWindow(&window);
            window.orderOut(None);
        })),
    );
    open.parent.makeKeyWindow();
    if let Some(cb) = open.callback.take() {
        // Answer on the next run-loop turn: the caller may be inside the controller right now
        PENDING.with(|p| p.borrow_mut().push((cb, response)));
        dispatch2::DispatchQueue::main().exec_async(|| {
            let ready: Vec<_> = PENDING.with(|p| p.borrow_mut().drain(..).collect());
            for (cb, response) in ready {
                cb(response);
            }
        });
    }
}

fn refresh_primary() {
    OPEN.with(|o| {
        let o = o.borrow();
        let Some(open) = o.as_ref() else { return };
        if !open.require_input {
            return;
        }
        let ready = open.field.as_ref().is_some_and(|f| !f.stringValue().to_string().trim().is_empty());
        // Stay enabled (a disabled NSButton greys its title out to nothing on the white
        // fill); finish() already refuses an empty input, so just dim it.
        open.primary.setEnabled(true);
        open.primary.setAlphaValue(if ready { 1.0 } else { 0.5 });
    });
}

define_class!(
    /// Borderless, transparent panel that can become key (for the input) and handles
    /// Return / Escape itself when no text field has focus.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxDialogWindow"]
    struct DialogWindow;

    impl DialogWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            match event.keyCode() {
                36 | 76 => finish(Response::Primary(String::new())),
                53 => finish(Response::Cancel),
                _ => unsafe { msg_send![super(self), keyDown: event] },
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            finish(Response::Cancel);
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxDialogTarget"]
    struct DialogTarget;

    unsafe impl NSObjectProtocol for DialogTarget {}

    unsafe impl NSControlTextEditingDelegate for DialogTarget {
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _control: &objc2_app_kit::NSControl, _tv: &NSTextView, command: Sel) -> bool {
            if command == sel!(insertNewline:) {
                finish(Response::Primary(String::new()));
                true
            } else if command == sel!(cancelOperation:) {
                finish(Response::Cancel);
                true
            } else {
                false
            }
        }
    }

    unsafe impl NSTextFieldDelegate for DialogTarget {}

    impl DialogTarget {
        #[unsafe(method(onPrimary:))]
        fn on_primary(&self, _s: Option<&AnyObject>) {
            finish(Response::Primary(String::new()));
        }

        #[unsafe(method(onCancel:))]
        fn on_cancel(&self, _s: Option<&AnyObject>) {
            finish(Response::Cancel);
        }

        #[unsafe(method(onSecondary:))]
        fn on_secondary(&self, _s: Option<&AnyObject>) {
            finish(Response::Secondary);
        }

        #[unsafe(method(controlTextDidChange:))]
        fn text_did_change(&self, _n: &NSNotification) {
            refresh_primary();
        }
    }
);

const CARD_W: CGFloat = 400.0;
const PAD: CGFloat = 20.0;

fn present(spec: Dialog, parent: &NSWindow, palette: &ThemePalette, callback: Box<dyn FnOnce(Response)>) {
    let mtm = MainThreadMarker::from(parent);
    finish(Response::Cancel); // one at a time

    let target: Retained<DialogTarget> = unsafe { msg_send![DialogTarget::alloc(mtm), init] };
    // Covers the parent's whole content area, in screen coordinates
    let frame = parent.contentRectForFrameRect(parent.frame());
    let window: Retained<DialogWindow> = unsafe {
        msg_send![
            DialogWindow::alloc(mtm),
            initWithContentRect: frame,
            styleMask: NSWindowStyleMask::Borderless,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    unsafe { window.setReleasedWhenClosed(false) };
    window.setAppearance(parent.appearance().as_deref());

    let root = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::ZERO, frame.size));
    window.setContentView(Some(&root));

    // Dim + click-outside catcher
    let scrim = NSButton::initWithFrame(NSButton::alloc(mtm), root.bounds());
    scrim.setBordered(false);
    scrim.setTitle(&NSString::from_str(""));
    let dim = NSColor::blackColor().colorWithAlphaComponent(if palette.is_dark { 0.28 } else { 0.12 });
    theme::style_view_layer(&scrim, Some(&dim), None, 0.0);
    unsafe {
        scrim.setTarget(Some(&target));
        scrim.setAction(Some(sel!(onCancel:)));
    }
    root.addSubview(&scrim);

    // Content, top to bottom: title · body · input · buttons
    let inner_w = CARD_W - PAD * 2.0;
    let title = overlays::label(mtm, &spec.title, &theme::font_semibold(15.0), &palette.text_primary);
    let body = spec.body.as_deref().map(|b| {
        let l = NSTextField::wrappingLabelWithString(&NSString::from_str(b), mtm);
        l.setFont(Some(&theme::font_regular(13.0)));
        l.setTextColor(Some(&palette.text_secondary));
        l.setPreferredMaxLayoutWidth(inner_w);
        l.setSelectable(false);
        l
    });
    let field = spec.input.as_ref().map(|(value, placeholder)| {
        let f = NSTextField::initWithFrame(NSTextField::alloc(mtm), CGRect::ZERO);
        f.setBezeled(false);
        f.setBordered(false);
        f.setDrawsBackground(false);
        f.setFocusRingType(NSFocusRingType::None);
        f.setFont(Some(&theme::font_regular(13.5)));
        f.setTextColor(Some(&palette.text_primary));
        f.setStringValue(&NSString::from_str(value));
        f.setPlaceholderAttributedString(Some(&crate::app::colored_title(placeholder, &palette.text_tertiary, &theme::font_regular(13.5))));
        if let Some(cell) = f.cell() {
            cell.setScrollable(true);
            cell.setUsesSingleLineMode(true);
        }
        unsafe { f.setDelegate(Some(ProtocolObject::from_ref(&*target))) };
        f
    });
    let primary = overlays::primary_button(mtm, &spec.primary, palette, &target, sel!(onPrimary:));
    if spec.destructive {
        let red = if palette.is_dark { theme::rgb(0xEF, 0x44, 0x44, 1.0) } else { theme::rgb(0xDC, 0x26, 0x26, 1.0) };
        primary.setAttributedTitle(&crate::app::colored_title(&spec.primary, &NSColor::whiteColor(), &theme::font_medium(13.0)));
        theme::style_view_layer(&primary, Some(&red), None, 7.0);
    }
    let cancel = spec.cancel.as_deref().map(|c| overlays::ghost_button(mtm, c, palette, &target, sel!(onCancel:)));
    let secondary = spec.secondary.as_deref().map(|s| {
        let b = overlays::ghost_button(mtm, s, palette, &target, sel!(onSecondary:));
        theme::style_view_layer(&b, None, None, 7.0);
        b
    });

    let title_h = title.frame().size.height.ceil();
    let body_h = body.as_ref().map(|b| b.fittingSize().height.ceil()).unwrap_or(0.0);
    let input_h: CGFloat = if field.is_some() { 32.0 } else { 0.0 };
    let buttons_h: CGFloat = 28.0;
    let mut h = PAD + title_h;
    if body.is_some() {
        h += 6.0 + body_h;
    }
    if field.is_some() {
        h += 16.0 + input_h;
    }
    h += 20.0 + buttons_h + PAD;

    // Upper third, like the command center
    let size = root.bounds().size;
    let card_frame = CGRect::new(
        CGPoint::new(((size.width - CARD_W) / 2.0).round(), (size.height - h - (size.height * 0.24).clamp(64.0, 220.0)).round().max(16.0)),
        CGSize::new(CARD_W, h),
    );
    let (card, content) = overlays::surface(mtm, card_frame, 14.0, palette);
    root.addSubview(&card);

    let mut y = h - PAD - title_h;
    title.setFrame(CGRect::new(CGPoint::new(PAD, y), CGSize::new(inner_w, title_h)));
    content.addSubview(&title);
    if let Some(b) = body.as_ref() {
        y -= 6.0 + body_h;
        b.setFrame(CGRect::new(CGPoint::new(PAD, y), CGSize::new(inner_w, body_h)));
        content.addSubview(b);
    }
    if let Some(f) = field.as_ref() {
        y -= 16.0 + input_h;
        let well = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(PAD, y), CGSize::new(inner_w, input_h)));
        let fill = palette.text_primary.colorWithAlphaComponent(if palette.is_dark { 0.06 } else { 0.045 });
        let edge = palette.accent.colorWithAlphaComponent(0.45);
        theme::style_view_layer(&well, Some(&fill), Some((&edge, 1.0)), 7.0);
        content.addSubview(&well);
        f.setFrame(CGRect::new(CGPoint::new(PAD + 10.0, y + 7.0), CGSize::new(inner_w - 20.0, 18.0)));
        content.addSubview(f);
    }
    // Buttons: secondary on the left; Cancel + primary on the right
    let mut x = CARD_W - PAD;
    let pw = primary.frame().size.width;
    x -= pw;
    primary.setFrameOrigin(CGPoint::new(x, PAD));
    if let Some(c) = cancel.as_ref() {
        let cw = c.frame().size.width;
        x -= 8.0 + cw;
        c.setFrameOrigin(CGPoint::new(x, PAD));
        content.addSubview(c);
    }
    if let Some(s) = secondary.as_ref() {
        s.setFrameOrigin(CGPoint::new(PAD - 12.0, PAD));
        content.addSubview(s);
    }
    content.addSubview(&primary);

    unsafe { parent.addChildWindow_ordered(&window, NSWindowOrderingMode::Above) };
    window.makeKeyAndOrderFront(None);
    window.setAlphaValue(0.0);
    let w2 = window.clone();
    anim::animate(0.14, move || w2.animator().setAlphaValue(1.0), None);
    anim::pop_in(&card, 0.97, 0.2);

    match field.as_ref() {
        Some(f) => {
            let _ = window.makeFirstResponder(Some(f));
            if let Some(editor) = f.currentEditor() {
                unsafe { editor.selectAll(None) };
            }
        }
        None => {
            let _ = window.makeFirstResponder(None);
        }
    }
    let field_clone = field.clone();
    OPEN.with(|o| {
        *o.borrow_mut() = Some(Open {
            parent: parent.retain(),
            window,
            card,
            field: field_clone,
            primary,
            require_input: spec.require_input && spec.input.is_some(),
            callback: Some(callback),
            _target: target,
        })
    });
    refresh_primary();
}
