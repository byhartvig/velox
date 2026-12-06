//! Small floating Liquid Glass overlays: find bar (⌘F), permission prompt, and Peek card.

use crate::anim;
use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSButton, NSFocusRingType, NSTextField, NSTextFieldDelegate, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_web_kit::WKWebView;

fn icon_btn(mtm: MainThreadMarker, icon: &str, size: CGFloat, target: &objc2::runtime::AnyObject, action: objc2::runtime::Sel, frame: CGRect) -> Retained<NSButton> {
    let b = NSButton::initWithFrame(NSButton::alloc(mtm), frame);
    b.setBordered(false);
    b.setTitle(&NSString::from_str(""));
    b.setImage(icons::icon(icon, size).as_deref());
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(action));
    }
    b
}

fn text_btn(mtm: MainThreadMarker, title: &str, color: &objc2_app_kit::NSColor, font: &objc2_app_kit::NSFont, target: &objc2::runtime::AnyObject, action: objc2::runtime::Sel, frame: CGRect) -> Retained<NSButton> {
    let b = NSButton::initWithFrame(NSButton::alloc(mtm), frame);
    b.setBordered(false);
    b.setAttributedTitle(&crate::app::colored_title(title, color, font));
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(action));
    }
    b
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
        let (w, h): (CGFloat, CGFloat) = (320.0, 40.0);
        let frame = CGRect::new(
            CGPoint::new(page.origin.x + page.size.width - w - 14.0, page.origin.y + page.size.height - h - 12.0),
            CGSize::new(w, h),
        );
        let panel = theme::glass_panel(mtm, frame, 12.0);
        let content = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), frame.size));
        theme::glass_set_content(&panel, &content);
        if let Some(layer) = panel.layer() {
            layer.setShadowOpacity(0.14);
            layer.setShadowRadius(16.0);
        }
        // Glass + a soft fill so page text never shows through the input
        theme::style_view_layer(&content, Some(&*palette.elevated_bg.colorWithAlphaComponent(0.82)), None, 12.0);
        let glyph = icon_btn(mtm, "search", 14.0, target, sel!(onFindNext:), CGRect::new(CGPoint::new(8.0, 8.0), CGSize::new(24.0, 24.0)));
        glyph.setContentTintColor(Some(&palette.text_tertiary));
        glyph.setEnabled(false);
        content.addSubview(&glyph);

        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), CGRect::new(CGPoint::new(34.0, 11.0), CGSize::new(w - 34.0 - 120.0, 18.0)));
        field.setBezeled(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&theme::font_regular(13.5)));
        field.setTextColor(Some(&palette.text_primary));
        field.setPlaceholderString(Some(&NSString::from_str("Find on page")));
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(onFindNext:)));
            field.setDelegate(Some(delegate));
        }
        content.addSubview(&field);

        let status = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        status.setFont(Some(&theme::font_regular(12.0)));
        status.setTextColor(Some(&palette.text_tertiary));
        status.setAlignment(objc2_app_kit::NSTextAlignment::Right);
        status.setFrame(CGRect::new(CGPoint::new(w - 150.0, 12.0), CGSize::new(60.0, 16.0)));
        content.addSubview(&status);

        for (i, (icon, action, tip)) in [
            ("chevron-up", sel!(onFindPrevious:), "Previous (⇧⌘G)"),
            ("chevron-down", sel!(onFindNext:), "Next (⌘G)"),
            ("x", sel!(onFindClose:), "Close (Esc)"),
        ]
        .into_iter()
        .enumerate()
        {
            let b = icon_btn(mtm, icon, 14.0, target, action, CGRect::new(CGPoint::new(w - 86.0 + i as CGFloat * 26.0, 8.0), CGSize::new(24.0, 24.0)));
            b.setContentTintColor(Some(&palette.text_secondary));
            b.setToolTip(Some(&NSString::from_str(tip)));
            content.addSubview(&b);
        }

        host.addSubview(&panel);
        anim::pop_in(&panel, 0.96, 0.18);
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
        let (w, h): (CGFloat, CGFloat) = (440.0, 52.0);
        let frame = CGRect::new(
            CGPoint::new(page.origin.x + (page.size.width - w) / 2.0, page.origin.y + page.size.height - h - 12.0),
            CGSize::new(w, h),
        );
        let panel = theme::glass_panel(mtm, frame, 14.0);
        let content = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), frame.size));
        theme::glass_set_content(&panel, &content);
        if let Some(layer) = panel.layer() {
            layer.setShadowOpacity(0.16);
            layer.setShadowRadius(20.0);
        }
        theme::style_view_layer(&content, Some(&*palette.elevated_bg.colorWithAlphaComponent(0.8)), None, 14.0);
        let ic = icon_btn(mtm, icon, 16.0, target, deny.1, CGRect::new(CGPoint::new(12.0, 13.0), CGSize::new(26.0, 26.0)));
        ic.setEnabled(false);
        ic.setContentTintColor(Some(&palette.accent));
        content.addSubview(&ic);
        let label = NSTextField::labelWithString(&NSString::from_str(message), mtm);
        label.setFont(Some(&theme::font_regular(13.0)));
        label.setTextColor(Some(&palette.text_primary));
        label.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingMiddle);
        label.setFrame(CGRect::new(CGPoint::new(44.0, 17.0), CGSize::new(w - 44.0 - 160.0, 18.0)));
        content.addSubview(&label);
        let deny_b = text_btn(mtm, deny.0, &palette.text_secondary, &theme::font_regular(13.0), target, deny.1, CGRect::new(CGPoint::new(w - 160.0, 12.0), CGSize::new(84.0, 28.0)));
        content.addSubview(&deny_b);
        let allow = text_btn(mtm, allow.0, &objc2_app_kit::NSColor::whiteColor(), &theme::font_medium(13.0), target, allow.1, CGRect::new(CGPoint::new(w - 70.0, 12.0), CGSize::new(60.0, 28.0)));
        theme::style_view_layer(&allow, Some(&palette.accent), None, 8.0);
        content.addSubview(&allow);
        host.addSubview(&panel);
        anim::pop_in(&panel, 0.96, 0.2);
        Self { panel, content }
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
        let dim = objc2_app_kit::NSColor::blackColor().colorWithAlphaComponent(if palette.is_dark { 0.35 } else { 0.18 });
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
        let panel = theme::glass_panel(mtm, frame, 16.0);
        let content = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), frame.size));
        theme::glass_set_content(&panel, &content);
        if let Some(layer) = panel.layer() {
            layer.setShadowOpacity(0.22);
            layer.setShadowRadius(30.0);
        }
        let bar_h: CGFloat = 40.0;
        let host_label = url::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string())).unwrap_or_default();
        let label = NSTextField::labelWithString(&NSString::from_str(&host_label), mtm);
        label.setFont(Some(&theme::font_medium(13.0)));
        label.setTextColor(Some(&palette.text_secondary));
        label.setFrame(CGRect::new(CGPoint::new(16.0, h - bar_h + 11.0), CGSize::new(w - 200.0, 18.0)));
        content.addSubview(&label);
        let open = text_btn(mtm, "Open as tab", &palette.accent, &theme::font_medium(13.0), target, sel!(onPeekOpen:), CGRect::new(CGPoint::new(w - 140.0, h - bar_h + 6.0), CGSize::new(100.0, 28.0)));
        content.addSubview(&open);
        let close = icon_btn(mtm, "x", 15.0, target, sel!(onPeekClose:), CGRect::new(CGPoint::new(w - 38.0, h - bar_h + 6.0), CGSize::new(28.0, 28.0)));
        close.setContentTintColor(Some(&palette.text_tertiary));
        content.addSubview(&close);

        web_view.setFrame(CGRect::new(CGPoint::new(6.0, 6.0), CGSize::new(w - 12.0, h - bar_h - 6.0)));
        web_view.setWantsLayer(true);
        if let Some(l) = web_view.layer() {
            l.setCornerRadius(11.0);
            l.setMasksToBounds(true);
        }
        content.addSubview(&web_view);
        host.addSubview(&panel);
        anim::pop_in(&panel, 0.92, 0.26);
        Self { scrim, panel, content, web_view, url: url.to_string() }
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
