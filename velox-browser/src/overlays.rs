//! Small floating Liquid Glass overlays: find bar (⌘F), permission / password prompt, Peek
//! card and toasts, plus the shared surface and button helpers used by `dialog.rs`.

use crate::anim;
use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSButton, NSColor, NSFocusRingType, NSFont, NSTextField, NSTextFieldDelegate, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_web_kit::WKWebView;

fn icon_btn(mtm: MainThreadMarker, icon: &str, _size: CGFloat, target: &objc2::runtime::AnyObject, action: objc2::runtime::Sel, frame: CGRect) -> Retained<NSButton> {
    let b = NSButton::initWithFrame(NSButton::alloc(mtm), frame);
    b.setBordered(false);
    b.setTitle(&NSString::from_str(""));
    b.setImage(icons::icon(icon, icons::UI_ICON).as_deref());
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(action));
    }
    crate::hover::attach(&b);
    b
}

/// Label that measures itself (cell padding included).
pub fn label(mtm: MainThreadMarker, text: &str, font: &NSFont, color: &NSColor) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(font));
    l.setTextColor(Some(color));
    l.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
    l.sizeToFit();
    let f = l.frame();
    l.setFrameSize(CGSize::new((f.size.width + 4.0).ceil(), f.size.height.ceil()));
    l
}

/// The one button pair Velox uses in prompts and dialogs: a white (dark theme) or near-black
/// (light theme) primary, and a quiet ghost. Height 28, radius 7, width from the title.
pub fn primary_button(mtm: MainThreadMarker, title: &str, palette: &ThemePalette, target: &objc2::runtime::AnyObject, action: objc2::runtime::Sel) -> Retained<NSButton> {
    let (bg, fg) = if palette.is_dark { (theme::rgb(0xF4, 0xF4, 0xF6, 1.0), theme::rgb(0x11, 0x11, 0x13, 1.0)) } else { (theme::rgb(0x11, 0x11, 0x13, 1.0), theme::rgb(0xFF, 0xFF, 0xFF, 1.0)) };
    let b = text_button(mtm, title, &fg, &theme::font_medium(13.0), target, action);
    theme::style_view_layer(&b, Some(&bg), None, 7.0);
    b
}

pub fn ghost_button(mtm: MainThreadMarker, title: &str, palette: &ThemePalette, target: &objc2::runtime::AnyObject, action: objc2::runtime::Sel) -> Retained<NSButton> {
    let b = text_button(mtm, title, &palette.text_secondary, &theme::font_regular(13.0), target, action);
    let bg = palette.text_primary.colorWithAlphaComponent(if palette.is_dark { 0.07 } else { 0.05 });
    theme::style_view_layer(&b, Some(&bg), None, 7.0);
    b
}

fn text_button(mtm: MainThreadMarker, title: &str, color: &NSColor, font: &NSFont, target: &objc2::runtime::AnyObject, action: objc2::runtime::Sel) -> Retained<NSButton> {
    let b = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
    b.setBordered(false);
    b.setAttributedTitle(&crate::app::colored_title(title, color, font));
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(action));
    }
    let w = (b.intrinsicContentSize().width + 24.0).ceil().max(64.0);
    b.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(w, 28.0)));
    crate::hover::attach_cursor(&b);
    b
}

/// Shared floating-surface treatment: glass + a soft fill so page content never shows
/// through text, a hairline edge and one soft, large shadow.
pub fn surface(mtm: MainThreadMarker, frame: CGRect, radius: CGFloat, palette: &ThemePalette) -> (Retained<NSView>, Retained<NSView>) {
    let panel = theme::glass_panel(mtm, frame, radius);
    let content = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::ZERO, frame.size));
    theme::glass_set_content(&panel, &content);
    let fill = palette.elevated_bg.colorWithAlphaComponent(if palette.is_dark { 0.78 } else { 0.84 });
    let edge = palette.text_primary.colorWithAlphaComponent(if palette.is_dark { 0.08 } else { 0.06 });
    theme::style_view_layer(&content, Some(&fill), Some((&edge, 0.5)), radius);
    if let Some(layer) = panel.layer() {
        layer.setShadowOpacity(if palette.is_dark { 0.3 } else { 0.12 });
        layer.setShadowRadius(28.0);
        layer.setShadowOffset(CGSize::new(0.0, -10.0));
    }
    (panel, content)
}

// ---- Toast ---------------------------------------------------------------------------------

/// A quiet status pill at the bottom centre of the page. The caller removes it.
pub fn toast(mtm: MainThreadMarker, host: &NSView, page: CGRect, text: &str, palette: &ThemePalette) -> Retained<NSView> {
    let l = label(mtm, text, &theme::font_medium(13.0), &palette.text_primary);
    let tw = l.frame().size.width.ceil().min(420.0);
    let (w, h) = ((tw + 32.0).max(96.0), 36.0);
    let frame = CGRect::new(CGPoint::new((page.origin.x + (page.size.width - w) / 2.0).round(), page.origin.y + 24.0), CGSize::new(w, h));
    let (panel, content) = surface(mtm, frame, 10.0, palette);
    l.setAlignment(objc2_app_kit::NSTextAlignment::Center);
    l.setFrame(CGRect::new(CGPoint::new(16.0, ((h - l.frame().size.height) / 2.0).round()), CGSize::new(w - 32.0, l.frame().size.height)));
    content.addSubview(&l);
    host.addSubview(&panel);
    anim::pop_in(&panel, 0.96, 0.18);
    panel
}

// ---- Find bar ------------------------------------------------------------------------------

pub struct FindBar {
    pub panel: Retained<NSView>,
    content: Retained<NSView>,
    pub field: Retained<NSTextField>,
    status: Retained<NSTextField>,
}

impl FindBar {
    pub fn open(
        mtm: MainThreadMarker,
        host: &NSView,
        page: CGRect,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
        delegate: &ProtocolObject<dyn NSTextFieldDelegate>,
    ) -> Self {
        // Same language as the command center: glyph, borderless field, quiet count, icon buttons
        let (w, h): (CGFloat, CGFloat) = (340.0, 44.0);
        let frame = CGRect::new(
            CGPoint::new(page.origin.x + page.size.width - w - 16.0, page.origin.y + page.size.height - h - 16.0),
            CGSize::new(w, h),
        );
        let (panel, content) = surface(mtm, frame, 12.0, palette);
        let glyph = objc2_app_kit::NSImageView::initWithFrame(objc2_app_kit::NSImageView::alloc(mtm), CGRect::new(CGPoint::new(14.0, 13.5), CGSize::new(17.0, 17.0)));
        glyph.setImage(icons::icon("search", icons::UI_ICON).as_deref());
        glyph.setContentTintColor(Some(&palette.text_tertiary));
        content.addSubview(&glyph);

        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), CGRect::new(CGPoint::new(40.0, 13.0), CGSize::new(w - 40.0 - 172.0, 18.0)));
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&theme::font_regular(13.5)));
        field.setTextColor(Some(&palette.text_primary));
        field.setPlaceholderAttributedString(Some(&crate::app::colored_title("Find on page", &palette.text_tertiary, &theme::font_regular(13.5))));
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(onFindNext:)));
            field.setDelegate(Some(delegate));
        }
        content.addSubview(&field);

        let status = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        status.setFont(Some(&theme::font_mono_digits(12.0)));
        status.setTextColor(Some(&palette.text_tertiary));
        status.setAlignment(objc2_app_kit::NSTextAlignment::Right);
        status.setFrame(CGRect::new(CGPoint::new(w - 172.0, 14.0), CGSize::new(72.0, 16.0)));
        content.addSubview(&status);

        for (i, (icon, action, tip)) in [
            ("chevron-up", sel!(onFindPrevious:), "Previous (⇧⌘G)"),
            ("chevron-down", sel!(onFindNext:), "Next (⌘G)"),
            ("x", sel!(onFindClose:), "Close (Esc)"),
        ]
        .into_iter()
        .enumerate()
        {
            let b = icon_btn(mtm, icon, 17.0, target, action, CGRect::new(CGPoint::new(w - 92.0 + i as CGFloat * 28.0, 8.0), CGSize::new(28.0, 28.0)));
            b.setContentTintColor(Some(&palette.text_secondary));
            b.setToolTip(Some(&NSString::from_str(tip)));
            content.addSubview(&b);
        }

        host.addSubview(&panel);
        anim::pop_in(&panel, 0.98, 0.16);
        if let Some(win) = field.window() {
            let _ = win.makeFirstResponder(Some(&field));
        }
        Self { panel, content, field, status }
    }

    pub fn query(&self) -> String {
        self.field.stringValue().to_string()
    }

    pub fn set_found(&self, found: Option<bool>) {
        self.status.setStringValue(&NSString::from_str(match found {
            Some(false) => "No results",
            _ => "",
        }));
    }

    pub fn dismiss(self) {
        let p = self.panel.clone();
        let _keep = self.content;
        anim::fade_out(&self.panel, 0.12, move || p.removeFromSuperview());
    }
}

// ---- Permission prompt ---------------------------------------------------------------------

pub struct PermissionPrompt {
    pub panel: Retained<NSView>,
    pub primary: Retained<NSButton>,
    pub cancel: Retained<NSButton>,
    content: Retained<NSView>,
}

impl PermissionPrompt {
    pub fn open(mtm: MainThreadMarker, host: &NSView, page: CGRect, message: &str, icon: &str, palette: &ThemePalette, target: &objc2::runtime::AnyObject) -> Self {
        Self::open_with(mtm, host, page, message, icon, ("Don't allow", sel!(onPermissionDeny:)), ("Allow", sel!(onPermissionAllow:)), palette, target)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_with(
        mtm: MainThreadMarker,
        host: &NSView,
        page: CGRect,
        message: &str,
        icon: &str,
        deny: (&str, objc2::runtime::Sel),
        allow: (&str, objc2::runtime::Sel),
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
    ) -> Self {
        // icon · message · ghost · primary, sized to the message
        let deny_b = ghost_button(mtm, deny.0, palette, target, deny.1);
        let allow_b = primary_button(mtm, allow.0, palette, target, allow.1);
        let msg = label(mtm, message, &theme::font_regular(13.0), &palette.text_primary);
        msg.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingMiddle);
        let (dw, aw) = (deny_b.frame().size.width, allow_b.frame().size.width);
        let h: CGFloat = 48.0;
        let max_w = (page.size.width - 48.0).min(560.0);
        let w = (14.0 + 17.0 + 10.0 + msg.frame().size.width.ceil() + 20.0 + dw + 8.0 + aw + 10.0).min(max_w).max(320.0);
        let frame = CGRect::new(
            CGPoint::new((page.origin.x + (page.size.width - w) / 2.0).round(), page.origin.y + page.size.height - h - 16.0),
            CGSize::new(w, h),
        );
        let (panel, content) = surface(mtm, frame, 12.0, palette);
        let ic = objc2_app_kit::NSImageView::initWithFrame(objc2_app_kit::NSImageView::alloc(mtm), CGRect::new(CGPoint::new(14.0, 15.5), CGSize::new(17.0, 17.0)));
        ic.setImage(icons::icon(icon, icons::UI_ICON).as_deref());
        ic.setContentTintColor(Some(&palette.text_secondary));
        content.addSubview(&ic);
        let mx = 14.0 + 17.0 + 10.0;
        let mh = msg.frame().size.height;
        msg.setFrame(CGRect::new(CGPoint::new(mx, ((h - mh) / 2.0).round()), CGSize::new(w - mx - 20.0 - dw - 8.0 - aw - 10.0, mh)));
        content.addSubview(&msg);
        allow_b.setFrameOrigin(CGPoint::new(w - 10.0 - aw, 10.0));
        deny_b.setFrameOrigin(CGPoint::new(w - 10.0 - aw - 8.0 - dw, 10.0));
        content.addSubview(&deny_b);
        content.addSubview(&allow_b);
        host.addSubview(&panel);
        anim::pop_in(&panel, 0.97, 0.18);
        let allow = allow_b;
        Self { panel, content, primary: allow, cancel: deny_b }
    }

    pub fn dismiss(self) {
        let p = self.panel.clone();
        let _keep = self.content;
        anim::fade_out(&self.panel, 0.12, move || p.removeFromSuperview());
    }
}

// ---- Peek ----------------------------------------------------------------------------------

/// A link previewed in a floating glass card over the page (⇧-click). "Open" promotes it to a tab.
pub struct Peek {
    scrim: Retained<NSButton>,
    pub panel: Retained<NSView>,
    content: Retained<NSView>,
    pub web_view: Retained<WKWebView>,
    pub default_button: Retained<NSButton>,
    pub url: String,
}

impl Peek {
    pub fn open(
        mtm: MainThreadMarker,
        host: &NSView,
        page: CGRect,
        web_view: Retained<WKWebView>,
        url: &str,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
    ) -> Self {
        let scrim = NSButton::initWithFrame(NSButton::alloc(mtm), host.bounds());
        scrim.setBordered(false);
        scrim.setTitle(&NSString::from_str(""));
        let dim = NSColor::blackColor().colorWithAlphaComponent(if palette.is_dark { 0.32 } else { 0.14 });
        theme::style_view_layer(&scrim, Some(&dim), None, 0.0);
        unsafe {
            scrim.setTarget(Some(target));
            scrim.setAction(Some(sel!(onPeekClose:)));
        }
        host.addSubview(&scrim);

        let w = (page.size.width * 0.78).max(420.0);
        let h = (page.size.height * 0.86).max(320.0);
        let frame = CGRect::new(
            CGPoint::new(page.origin.x + (page.size.width - w) / 2.0, page.origin.y + (page.size.height - h) / 2.0),
            CGSize::new(w, h),
        );
        let (panel, content) = surface(mtm, frame, 14.0, palette);
        let bar_h: CGFloat = 44.0;
        let host_label = url::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string())).unwrap_or_default();
        let label = label(mtm, &host_label, &theme::font_medium(13.0), &palette.text_secondary);
        label.setFrame(CGRect::new(CGPoint::new(16.0, h - bar_h + 13.0), CGSize::new(w - 220.0, 18.0)));
        content.addSubview(&label);
        let close = icon_btn(mtm, "x", 17.0, target, sel!(onPeekClose:), CGRect::new(CGPoint::new(w - 8.0 - 28.0, h - bar_h + 8.0), CGSize::new(28.0, 28.0)));
        close.setContentTintColor(Some(&palette.text_tertiary));
        close.setToolTip(Some(&NSString::from_str("Close (Esc)")));
        content.addSubview(&close);
        let open = primary_button(mtm, "Open as tab", palette, target, sel!(onPeekOpen:));
        let ow = open.frame().size.width;
        open.setFrameOrigin(CGPoint::new(w - 8.0 - 28.0 - 8.0 - ow, h - bar_h + 8.0));
        content.addSubview(&open);

        web_view.setFrame(CGRect::new(CGPoint::new(6.0, 6.0), CGSize::new(w - 12.0, h - bar_h - 6.0)));
        web_view.setWantsLayer(true);
        if let Some(l) = web_view.layer() {
            l.setCornerRadius(9.0);
            l.setMasksToBounds(true);
        }
        content.addSubview(&web_view);
        host.addSubview(&panel);
        anim::pop_in(&panel, 0.96, 0.22);
        Self { scrim, panel, content, web_view, default_button: open, url: url.to_string() }
    }

    pub fn dismiss(self) -> Retained<WKWebView> {
        let p = self.panel.clone();
        let s = self.scrim.clone();
        let _keep = self.content;
        anim::fade_out(&self.scrim, 0.14, move || s.removeFromSuperview());
        anim::fade_out(&self.panel, 0.14, move || p.removeFromSuperview());
        self.web_view
    }
}
