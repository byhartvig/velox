//! Floating search / address bar (replaces the permanent address field). Opens from the active
//! tab (edit its address), from `+` / ⌘T (new tab) and ⌘L. Liquid Glass panel with history
//! suggestions; ↑↓ to choose, Return to go, Esc or a click outside to dismiss.

use crate::anim;
use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSButton, NSFocusRingType, NSImage, NSTextField, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;

/// A site you can search directly from the bar by typing `@name ` (e.g. `@youtube cats`).
pub struct Scope {
    pub id: &'static str,
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    /// Badge background (brand color)
    pub color: &'static str,
    /// White logo on the badge
    pub logo_svg: &'static str,
    pub home: &'static str,
    /// `{q}` is replaced by the encoded query
    pub search: &'static str,
}

pub static SCOPES: &[Scope] = &[
    Scope {
        id: "youtube",
        name: "YouTube",
        aliases: &["youtube", "yt"],
        color: "#FF0033",
        logo_svg: r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M8 5.6v12.8a.8.8 0 0 0 1.2.7l10.1-6.4a.8.8 0 0 0 0-1.4L9.2 4.9A.8.8 0 0 0 8 5.6z"/></svg>"##,
        home: "https://www.youtube.com/",
        search: "https://www.youtube.com/results?search_query={q}",
    },
    Scope {
        id: "x",
        name: "X",
        aliases: &["x", "twitter"],
        color: "#000000",
        logo_svg: r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M18.901 1.153h3.68l-8.04 9.19L24 22.846h-7.406l-5.8-7.584-6.638 7.584H.474l8.6-9.83L0 1.154h7.594l5.243 6.932ZM17.61 20.644h2.039L6.486 3.24H4.298Z"/></svg>"##,
        home: "https://x.com/home",
        search: "https://x.com/search?q={q}&src=typed_query",
    },
];

impl Scope {
    pub fn by_alias(a: &str) -> Option<&'static Scope> {
        let a = a.to_ascii_lowercase();
        SCOPES.iter().find(|s| s.aliases.contains(&a.as_str()))
    }
    pub fn by_id(id: &str) -> Option<&'static Scope> {
        SCOPES.iter().find(|s| s.id == id)
    }
    pub fn url_for(&self, query: &str) -> String {
        let q = query.trim();
        if q.is_empty() {
            return self.home.to_string();
        }
        let enc: String = q
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                b' ' => "+".to_string(),
                b => format!("%{b:02X}"),
            })
            .collect();
        self.search.replace("{q}", &enc)
    }
    fn logo(&self, size: CGFloat) -> Option<Retained<NSImage>> {
        let data = objc2_foundation::NSData::with_bytes(self.logo_svg.as_bytes());
        let img = NSImage::initWithData(<NSImage as objc2::AnyThread>::alloc(), &data)?;
        img.setSize(CGSize::new(size, size));
        img.setTemplate(true);
        Some(img)
    }
}

/// `@youtube rest` → (scope, rest). Only once a space follows the name.
pub fn parse_scope_prefix(text: &str) -> Option<(&'static Scope, String)> {
    let t = text.strip_prefix('@')?;
    let (name, rest) = t.split_once(' ')?;
    Scope::by_alias(name).map(|s| (s, rest.to_string()))
}

pub struct Suggestion {
    pub title: String,
    pub detail: String,
    /// What to navigate to when picked
    pub target: String,
    pub icon: Option<Retained<NSImage>>,
    pub lucide: &'static str,
}

pub struct CommandBar {
    scrim: Retained<NSButton>,
    pub panel: Retained<NSView>,
    content: Retained<NSView>,
    pub field: Retained<NSTextField>,
    rows: Vec<Retained<NSButton>>,
    pub suggestions: Vec<Suggestion>,
    pub selected: usize,
    /// Some(tab id) = navigate that tab, None = open a new tab
    pub target_tab: Option<String>,
    anchor: CGRect,
    /// Active `@site` scope and its badge
    pub scope: Option<&'static Scope>,
    badge: Option<Retained<NSView>>,
    /// Site styles for the tab being edited: (tag, label, selected)
    pub styles: Vec<(isize, String, bool)>,
    style_views: Vec<Retained<NSView>>,
}

const STYLE_H: CGFloat = 40.0;

const W_MAX: CGFloat = 640.0;
const FIELD_H: CGFloat = 52.0;
const ROW_H: CGFloat = 40.0;

impl CommandBar {
    pub fn open(
        mtm: MainThreadMarker,
        host: &NSView,
        page_frame: CGRect,
        initial: &str,
        target_tab: Option<String>,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
        delegate: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSTextFieldDelegate>,
    ) -> Self {
        // Click-outside catcher (also very lightly dims the page)
        let scrim = NSButton::initWithFrame(NSButton::alloc(mtm), host.bounds());
        scrim.setBordered(false);
        scrim.setTitle(&NSString::from_str(""));
        let dim = objc2_app_kit::NSColor::blackColor().colorWithAlphaComponent(if palette.is_dark { 0.22 } else { 0.06 });
        theme::style_view_layer(&scrim, Some(&dim), None, 0.0);
        unsafe {
            scrim.setTarget(Some(target));
            scrim.setAction(Some(sel!(onCommandBarDismiss:)));
        }
        host.addSubview(&scrim);

        let w = W_MAX.min(page_frame.size.width - 80.0).max(360.0);
        let anchor = CGRect::new(
            CGPoint::new(
                (page_frame.origin.x + (page_frame.size.width - w) / 2.0).round(),
                page_frame.origin.y + page_frame.size.height - 24.0,
            ),
            CGSize::new(w, 0.0),
        );
        let panel = theme::glass_panel(mtm, CGRect::new(anchor.origin, CGSize::new(w, FIELD_H)), 18.0);
        let content = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, FIELD_H)));
        theme::glass_set_content(&panel, &content);
        if let Some(layer) = panel.layer() {
            layer.setShadowOpacity(0.16);
            layer.setShadowRadius(24.0);
        }

        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), CGRect::ZERO);
        field.setBezeled(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&theme::font_regular(17.0)));
        field.setTextColor(Some(&palette.text_primary));
        field.setPlaceholderString(Some(&NSString::from_str("Search or enter address")));
        field.setStringValue(&NSString::from_str(initial));
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
            cell.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        }
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(onCommandBarSubmit:)));
            field.setDelegate(Some(delegate));
        }
        content.addSubview(&field);

        host.addSubview(&panel);
        let mut me = Self {
            scrim,
            panel,
            content,
            field,
            rows: Vec::new(),
            suggestions: Vec::new(),
            selected: 0,
            target_tab,
            anchor,
            scope: None,
            badge: None,
            styles: Vec::new(),
            style_views: Vec::new(),
        };
        me.relayout(palette, target);
        anim::pop_in(&me.panel, 0.97, 0.2);
        if let Some(win) = me.field.window() {
            let _ = win.makeFirstResponder(Some(&me.field));
        }
        if let Some(editor) = me.field.currentEditor() {
            unsafe { editor.selectAll(None) };
        }
        me
    }

    pub fn text(&self) -> String {
        self.field.stringValue().to_string()
    }

    /// Sets (or clears) the `@site` scope: a brand-colored badge pops in before the text.
    pub fn set_scope(&mut self, scope: Option<&'static Scope>, rest: &str, palette: &ThemePalette, target: &objc2::runtime::AnyObject) {
        let mtm = MainThreadMarker::new().expect("main thread");
        if let Some(b) = self.badge.take() {
            let keep = b.clone();
            anim::fade_out(&b, 0.1, move || keep.removeFromSuperview());
        }
        self.scope = scope;
        self.field.setStringValue(&NSString::from_str(rest));
        self.field.setPlaceholderString(Some(&NSString::from_str(&match scope {
            Some(s) => format!("Search {}", s.name),
            None => "Search or enter address".to_string(),
        })));
        if let Some(s) = scope {
            let label = NSTextField::labelWithString(&NSString::from_str(s.name), mtm);
            label.setFont(Some(&theme::font_semibold(13.0)));
            label.setTextColor(Some(&objc2_app_kit::NSColor::whiteColor()));
            // A one-letter name (X) is already the logo — show just the mark
            let logo_only = s.name.chars().count() == 1;
            let lw = if logo_only { 0.0 } else { label.intrinsicContentSize().width.ceil() };
            let bw = if logo_only { 34.0 } else { 10.0 + 14.0 + 6.0 + lw + 10.0 };
            let badge = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::ZERO, CGSize::new(bw, 26.0)));
            let bg = crate::group_editor::hex_color(s.color, 1.0);
            theme::style_view_layer(&badge, Some(&bg), None, 8.0);
            let logo = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(9.0, 5.0), CGSize::new(16.0, 16.0)));
            logo.setBordered(false);
            logo.setTitle(&NSString::from_str(""));
            logo.setImage(s.logo(13.0).as_deref());
            logo.setContentTintColor(Some(&objc2_app_kit::NSColor::whiteColor()));
            badge.addSubview(&logo);
            if !logo_only {
                label.setFrame(CGRect::new(CGPoint::new(30.0, 4.0), CGSize::new(lw + 2.0, 17.0)));
                badge.addSubview(&label);
            }
            self.content.addSubview(&badge);
            self.badge = Some(badge);
        }
        self.relayout(palette, target);
        if let Some(b) = self.badge.as_ref() {
            anim::pop_in(b, 0.6, 0.28);
        }
        // Keep typing where you were
        if let Some(editor) = self.field.currentEditor() {
            let len = self.field.stringValue().length();
            editor.setSelectedRange(objc2_foundation::NSRange::new(len, 0));
        }
    }

    /// Shows the site-style chips under the field (empty = hide the row).
    pub fn set_styles(&mut self, styles: Vec<(isize, String, bool)>, palette: &ThemePalette, target: &objc2::runtime::AnyObject) {
        self.styles = styles;
        self.relayout(palette, target);
    }

    pub fn set_suggestions(&mut self, s: Vec<Suggestion>, palette: &ThemePalette, target: &objc2::runtime::AnyObject) {
        self.suggestions = s;
        self.selected = 0;
        self.relayout(palette, target);
    }

    pub fn move_selection(&mut self, delta: isize, palette: &ThemePalette) {
        if self.suggestions.is_empty() {
            return;
        }
        let n = self.suggestions.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
        self.paint_selection(palette);
    }

    fn paint_selection(&self, palette: &ThemePalette) {
        let hl = palette.accent.colorWithAlphaComponent(0.12);
        for (i, r) in self.rows.iter().enumerate() {
            let sel = i == self.selected;
            theme::style_view_layer(r, if sel { Some(&*hl) } else { None }, None, 10.0);
        }
    }

    /// Grows the panel downward to fit the suggestion rows (top edge stays put).
    fn relayout(&mut self, palette: &ThemePalette, target: &objc2::runtime::AnyObject) {
        let mtm = MainThreadMarker::new().expect("main thread");
        for r in self.rows.drain(..) {
            r.removeFromSuperview();
        }
        let w = self.anchor.size.width;
        let list_h = if self.suggestions.is_empty() { 0.0 } else { self.suggestions.len() as CGFloat * ROW_H + 12.0 };
        let style_h = if self.styles.is_empty() { 0.0 } else { STYLE_H };
        let h = FIELD_H + style_h + list_h;
        let top = self.anchor.origin.y;
        self.panel.setFrame(CGRect::new(CGPoint::new(self.anchor.origin.x, top - h), CGSize::new(w, h)));
        self.content.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, h)));

        // Search glyph + field at the top
        for sv in self.content.subviews().to_vec() {
            if sv.downcast_ref::<NSButton>().is_some_and(|b| b.tag() == -7) {
                sv.removeFromSuperview();
            }
        }
        let glyph = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(16.0, h - FIELD_H + 15.0), CGSize::new(22.0, 22.0)));
        glyph.setBordered(false);
        glyph.setTitle(&NSString::from_str(""));
        glyph.setImage(icons::icon("search", 17.0).as_deref());
        glyph.setContentTintColor(Some(&palette.text_tertiary));
        glyph.setTag(-7);
        glyph.setEnabled(false);
        self.content.addSubview(&glyph);
        let mut fx: CGFloat = 46.0;
        if let Some(b) = self.badge.as_ref() {
            let bw = b.frame().size.width;
            b.setFrame(CGRect::new(CGPoint::new(44.0, h - FIELD_H + 13.0), CGSize::new(bw, 26.0)));
            fx = 44.0 + bw + 10.0;
        }
        self.field.setFrame(CGRect::new(CGPoint::new(fx, h - FIELD_H + 15.0), CGSize::new(w - fx - 16.0, 22.0)));

        // Site style chips: "Style  Original · Focus · Cinema · … · AI style"
        for v in self.style_views.drain(..) {
            v.removeFromSuperview();
        }
        if !self.styles.is_empty() {
            let y = h - FIELD_H - STYLE_H + 6.0;
            let lbl = NSTextField::labelWithString(&NSString::from_str("Style"), mtm);
            lbl.setFont(Some(&theme::font_medium(12.0)));
            lbl.setTextColor(Some(&palette.text_tertiary));
            lbl.setFrame(CGRect::new(CGPoint::new(18.0, y + 7.0), CGSize::new(40.0, 16.0)));
            self.content.addSubview(&lbl);
            self.style_views.push(lbl.into_super().into_super());
            let mut x: CGFloat = 60.0;
            for (tag, label, on) in &self.styles {
                let chip = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
                chip.setBordered(false);
                chip.setTag(*tag);
                let (fg, font) = if *on { (&palette.accent, theme::font_semibold(12.5)) } else { (&palette.text_secondary, theme::font_regular(12.5)) };
                if *tag == -3 {
                    chip.setImage(icons::icon("sparkles", 12.0).as_deref());
                    chip.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
                    chip.setContentTintColor(Some(fg));
                }
                chip.setAttributedTitle(&crate::app::colored_title(&if *tag == -3 { format!(" {label}") } else { label.clone() }, fg, &font));
                let cw = chip.intrinsicContentSize().width.ceil() + 22.0;
                if x + cw > w - 12.0 {
                    break;
                }
                chip.setFrame(CGRect::new(CGPoint::new(x, y + 2.0), CGSize::new(cw, 26.0)));
                let bg = if *on { palette.accent_soft.clone() } else { palette.text_primary.colorWithAlphaComponent(0.05) };
                theme::style_view_layer(&chip, Some(&bg), None, 13.0);
                unsafe {
                    chip.setTarget(Some(target));
                    chip.setAction(Some(sel!(onCommandBarStyle:)));
                }
                self.content.addSubview(&chip);
                x += cw + 6.0;
                self.style_views.push(chip.into_super().into_super());
            }
        }

        for (i, s) in self.suggestions.iter().enumerate() {
            let y = h - FIELD_H - style_h - 6.0 - (i as CGFloat + 1.0) * ROW_H;
            let row = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(8.0, y), CGSize::new(w - 16.0, ROW_H)));
            row.setBordered(false);
            row.setTag(i as isize);
            row.setAlignment(objc2_app_kit::NSTextAlignment::Left);
            row.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
            row.setImageHugsTitle(true);
            match &s.icon {
                Some(img) => row.setImage(Some(img)),
                None => {
                    row.setImage(icons::icon(s.lucide, 15.0).as_deref());
                    row.setContentTintColor(Some(&palette.text_tertiary));
                }
            }
            let title = format!("   {}", s.title);
            let attr = crate::app::colored_title(&title, &palette.text_primary, &theme::font_regular(13.5));
            row.setAttributedTitle(&attr);
            if !s.detail.is_empty() {
                row.setToolTip(Some(&NSString::from_str(&s.detail)));
                let d = NSTextField::labelWithString(&NSString::from_str(&s.detail), mtm);
                d.setFont(Some(&theme::font_regular(12.0)));
                d.setTextColor(Some(&palette.text_tertiary));
                d.setAlignment(objc2_app_kit::NSTextAlignment::Right);
                d.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingMiddle);
                d.setFrame(CGRect::new(CGPoint::new(w * 0.55, (ROW_H - 16.0) / 2.0), CGSize::new(w * 0.45 - 30.0, 16.0)));
                row.addSubview(&d);
            }
            unsafe {
                row.setTarget(Some(target));
                row.setAction(Some(sel!(onCommandBarPick:)));
            }
            self.content.addSubview(&row);
            self.rows.push(row);
        }
        self.paint_selection(palette);
    }

    pub fn dismiss(self) {
        let panel = self.panel.clone();
        let scrim = self.scrim.clone();
        let _keep = self.content;
        anim::fade_out(&self.scrim, 0.12, move || scrim.removeFromSuperview());
        anim::fade_out(&self.panel, 0.12, move || panel.removeFromSuperview());
    }
}
