//! Command center: the floating search / address / command palette. Opens from the active tab
//! (edit its address), from `+` / ⌘T (new tab) and ⌘L. One large borderless input on Liquid
//! Glass, results grouped into quiet sections, the selected row softly highlighted with its
//! action on the right, and a footer with key hints. ↑↓ choose, Return goes, Tab picks a site,
//! Esc or a click outside dismisses.

use crate::anim;
use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2::Message;
use objc2_app_kit::{NSButton, NSColor, NSFocusRingType, NSImage, NSImageView, NSTextField, NSView};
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

impl Suggestion {
    /// Section the row is listed under. `None` = the top hit (go / search), shown without a header.
    fn section(&self) -> Option<&'static str> {
        let t = self.target.as_str();
        if self.lucide == "file-search" {
            return Some("Found in pages");
        }
        if t.starts_with("scope:") || (self.lucide == "search" || self.lucide == "arrow-up-right") && !t.starts_with("cmd:") {
            return None;
        }
        if t.starts_with("tab:") {
            return Some(if self.lucide == "sparkles" { "AI matches" } else { "Tabs" });
        }
        if t.starts_with("pickscope:") {
            return Some("Search a site");
        }
        if t.starts_with("aifind:") {
            return Some("Ask AI");
        }
        let hint = t == "cmd:noop" && matches!(self.lucide, "layers" | "folder-git-2");
        if t.starts_with("cmd:space:") || t.starts_with("cmd:space-id:") || t.starts_with("cmd:project:") || hint {
            return Some("Workspaces");
        }
        if t.starts_with("cmd:t3-open") {
            return Some("Agent threads");
        }
        if t.starts_with("cmd:") {
            return Some("Commands");
        }
        match self.lucide {
            "star" => Some("Favorites"),
            "history" => Some("History"),
            "sparkles" => Some("AI matches"),
            "search-x" => Some("Ask AI"),
            _ => Some("Results"),
        }
    }

    /// Right-hand action label for the selected row; `None` when the detail is a subtitle.
    fn action(&self) -> Option<String> {
        let t = self.target.as_str();
        if t.is_empty() || t == "cmd:noop" {
            return None;
        }
        if self.section().is_none() {
            return Some(String::new()); // the top hit already says what it does
        }
        let action_like = self.section().is_none() || t.starts_with("cmd:") || (t.starts_with("tab:") && self.lucide != "file-search");
        if !action_like {
            return Some(if t.starts_with("pickscope:") { "Select".into() } else if t.starts_with("tab:") { "Switch to tab".into() } else { "Open".into() });
        }
        if !self.detail.is_empty() {
            return Some(self.detail.clone());
        }
        Some(if t.starts_with("tab:") { "Switch to tab".into() } else if t.starts_with("cmd:") { "Run".into() } else { "Open".into() })
    }

    /// Inline subtitle after the title (hosts, snippets); empty when the detail is an action.
    fn subtitle(&self) -> &str {
        let t = self.target.as_str();
        let action_like = t.starts_with("cmd:") || (t.starts_with("tab:") && self.lucide != "file-search");
        if action_like { "" } else { &self.detail }
    }
}

/// One drawn row: highlight background, icon, labels, and a transparent hit button on top.
struct Row {
    bg: Retained<NSView>,
    icon: Retained<NSImageView>,
    title: Retained<NSTextField>,
    action: Option<Retained<NSTextField>>,
}

pub struct CommandBar {
    scrim: Retained<NSButton>,
    pub panel: Retained<NSView>,
    content: Retained<NSView>,
    pub field: Retained<NSTextField>,
    glyph: Retained<NSImageView>,
    rows: Vec<Row>,
    /// Everything drawn below the field (headers, rows, chips, footer), rebuilt on relayout
    views: Vec<Retained<NSView>>,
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
    is_dark: bool,
}

// Geometry (4/8 pt grid). Icons, headers and footer share one left edge (PAD + ROW_INSET);
// the field text and row titles share the next one (TEXT_X).
const W_MAX: CGFloat = 680.0;
const FIELD_H: CGFloat = 56.0;
const ROW_H: CGFloat = 36.0;
const HEADER_H: CGFloat = 28.0;
const STYLE_H: CGFloat = 44.0;
const FOOTER_H: CGFloat = 36.0;
const PAD: CGFloat = 8.0;
const ROW_INSET: CGFloat = 12.0;
const ICON_X: CGFloat = PAD + ROW_INSET;
const ICON: CGFloat = 17.0;
const TEXT_X: CGFloat = ICON_X + ICON + 12.0;

fn label(mtm: MainThreadMarker, text: &str, font: Retained<objc2_app_kit::NSFont>, color: &NSColor) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&font));
    l.setTextColor(Some(color));
    l.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
    if let Some(cell) = l.cell() {
        cell.setUsesSingleLineMode(true);
    }
    l
}

/// Width a label needs to draw its whole string (the cell adds a little padding of its own).
fn text_width(l: &NSTextField) -> CGFloat {
    l.sizeToFit();
    l.frame().size.width.ceil() + 2.0
}

fn hairline(mtm: MainThreadMarker, frame: CGRect, palette: &ThemePalette) -> Retained<NSView> {
    let v = NSView::initWithFrame(NSView::alloc(mtm), frame);
    let c = palette.text_primary.colorWithAlphaComponent(if palette.is_dark { 0.07 } else { 0.06 });
    theme::style_view_layer(&v, Some(&c), None, 0.0);
    v
}

fn as_view<T: objc2::Message>(v: &T) -> Retained<NSView>
where
    T: AsRef<NSView>,
{
    let r: &NSView = v.as_ref();
    r.retain()
}

impl CommandBar {
    #[allow(clippy::too_many_arguments)]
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
        // Click-outside catcher with a whisper of dim so the palette reads as the one thing in focus
        let scrim = NSButton::initWithFrame(NSButton::alloc(mtm), host.bounds());
        scrim.setBordered(false);
        scrim.setTitle(&NSString::from_str(""));
        let dim = NSColor::blackColor().colorWithAlphaComponent(if palette.is_dark { 0.18 } else { 0.05 });
        theme::style_view_layer(&scrim, Some(&dim), None, 0.0);
        unsafe {
            scrim.setTarget(Some(target));
            scrim.setAction(Some(sel!(onCommandBarDismiss:)));
        }
        host.addSubview(&scrim);

        // Upper third of the page, like Raycast / Linear: the field never jumps when results change
        let w = W_MAX.min(page_frame.size.width - 64.0).max(360.0).round();
        let drop = (page_frame.size.height * 0.14).clamp(40.0, 136.0).round();
        let anchor = CGRect::new(
            CGPoint::new(
                (page_frame.origin.x + (page_frame.size.width - w) / 2.0).round(),
                page_frame.origin.y + page_frame.size.height - drop,
            ),
            CGSize::new(w, 0.0),
        );
        let panel = theme::glass_panel(mtm, CGRect::new(anchor.origin, CGSize::new(w, FIELD_H)), 14.0);
        let content = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, FIELD_H)));
        theme::style_view_layer(&content,Some(&palette.window_bg.colorWithAlphaComponent(0.78)),None,14.0);
        theme::glass_set_content(&panel, &content);
        if let Some(layer) = panel.layer() {
            layer.setShadowOpacity(if palette.is_dark { 0.32 } else { 0.14 });
            layer.setShadowRadius(36.0);
            layer.setShadowOffset(CGSize::new(0.0, -14.0));
        }

        let glyph = NSImageView::initWithFrame(NSImageView::alloc(mtm), CGRect::ZERO);
        glyph.setImage(icons::icon("search", ICON).as_deref());
        glyph.setContentTintColor(Some(&palette.text_tertiary));
        content.addSubview(&glyph);

        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), CGRect::ZERO);
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&theme::font_regular(18.0)));
        field.setTextColor(Some(&palette.text_primary));
        set_placeholder(&field, "Search, enter address, or type > for commands", palette);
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
            glyph,
            rows: Vec::new(),
            views: Vec::new(),
            suggestions: Vec::new(),
            selected: 0,
            target_tab,
            anchor,
            scope: None,
            badge: None,
            styles: Vec::new(),
            is_dark: palette.is_dark,
        };
        me.relayout(palette, target);
        anim::pop_in(&me.panel, 0.985, 0.18);
        anim::pop_in(&me.scrim, 1.0, 0.16);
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
        let ph = match scope {
            Some(s) => format!("Search {}", s.name),
            None => "Search, enter address, or type > for commands".to_string(),
        };
        set_placeholder(&self.field, &ph, palette);
        if let Some(s) = scope {
            let name = label(mtm, s.name, theme::font_medium(13.0), &NSColor::whiteColor());
            // A one-letter name (X) is already the logo — show just the mark
            let logo_only = s.name.chars().count() == 1;
            let lw = if logo_only { 0.0 } else { text_width(&name) };
            let bw = if logo_only { 28.0 } else { 8.0 + 14.0 + 6.0 + lw + 10.0 };
            let badge = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::ZERO, CGSize::new(bw, 24.0)));
            let bg = crate::group_editor::hex_color(s.color, 1.0);
            theme::style_view_layer(&badge, Some(&bg), None, 7.0);
            let logo = NSImageView::initWithFrame(NSImageView::alloc(mtm), CGRect::new(CGPoint::new(if logo_only { 7.0 } else { 8.0 }, 5.0), CGSize::new(14.0, 14.0)));
            logo.setImage(s.logo(12.0).as_deref());
            logo.setContentTintColor(Some(&NSColor::whiteColor()));
            badge.addSubview(&logo);
            if !logo_only {
                name.setFrame(CGRect::new(CGPoint::new(28.0, 4.0), CGSize::new(lw + 2.0, 16.0)));
                badge.addSubview(&name);
            }
            self.content.addSubview(&badge);
            self.badge = Some(badge);
        }
        self.relayout(palette, target);
        if let Some(b) = self.badge.as_ref() {
            anim::pop_in(b, 0.7, 0.2);
        }
        // Keep typing where you were
        if let Some(editor) = self.field.currentEditor() {
            let len = self.field.stringValue().length();
            editor.setSelectedRange(objc2_foundation::NSRange::new(len, 0));
        }
    }

    /// Shows the site-style choices under the field (empty = hide the row).
    pub fn set_styles(&mut self, styles: Vec<(isize, String, bool)>, palette: &ThemePalette, target: &objc2::runtime::AnyObject) {
        self.styles = styles;
        self.relayout(palette, target);
    }

    /// Replaces the results. Rows are grouped into sections (top hit first, then each section
    /// in order of first appearance) so `suggestions[i]` always matches the drawn row `i`.
    pub fn set_suggestions(&mut self, s: Vec<Suggestion>, palette: &ThemePalette, target: &objc2::runtime::AnyObject) {
        let mut order: Vec<Option<&'static str>> = Vec::new();
        for sug in &s {
            let sec = sug.section();
            if !order.contains(&sec) {
                order.push(sec);
            }
        }
        if let Some(i) = order.iter().position(|o| o.is_none()) {
            let top = order.remove(i);
            order.insert(0, top);
        }
        let mut buckets: Vec<Vec<Suggestion>> = order.iter().map(|_| Vec::new()).collect();
        for sug in s {
            let i = order.iter().position(|o| *o == sug.section()).unwrap_or(0);
            buckets[i].push(sug);
        }
        self.suggestions = buckets.into_iter().flatten().collect();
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

    /// Soft neutral highlight on the selected row; only that row shows its action text.
    fn paint_selection(&self, palette: &ThemePalette) {
        let hl = palette.text_primary.colorWithAlphaComponent(if palette.is_dark { 0.08 } else { 0.055 });
        for (i, r) in self.rows.iter().enumerate() {
            let sel = i == self.selected;
            theme::style_view_layer(&r.bg, if sel { Some(&*hl) } else { None }, None, 8.0);
            if r.icon.image().is_some_and(|img| img.isTemplate()) {
                r.icon.setContentTintColor(Some(if sel { &palette.text_primary } else { &palette.text_secondary }));
            }
            r.title.setTextColor(Some(&palette.text_primary));
            if let Some(a) = r.action.as_ref() {
                a.setHidden(!sel);
            }
        }
    }

    /// Grows the panel downward to fit its content (the top edge and the field never move).
    fn relayout(&mut self, palette: &ThemePalette, target: &objc2::runtime::AnyObject) {
        let mtm = MainThreadMarker::new().expect("main thread");
        for v in self.views.drain(..) {
            v.removeFromSuperview();
        }
        self.rows.clear();
        self.is_dark = palette.is_dark;

        let w = self.anchor.size.width;
        let mut headers = 0usize;
        let mut prev: Option<Option<&'static str>> = None;
        for s in &self.suggestions {
            let sec = s.section();
            if prev != Some(sec) && sec.is_some() {
                headers += 1;
            }
            prev = Some(sec);
        }
        let has_list = !self.suggestions.is_empty();
        let list_h = if has_list { PAD + headers as CGFloat * HEADER_H + self.suggestions.len() as CGFloat * ROW_H + PAD } else { 0.0 };
        let style_h = if self.styles.is_empty() { 0.0 } else { STYLE_H };
        let footer_h = if has_list { FOOTER_H } else { 0.0 };
        let h = FIELD_H + style_h + list_h + footer_h;
        let top = self.anchor.origin.y;
        self.panel.setFrame(CGRect::new(CGPoint::new(self.anchor.origin.x, top - h), CGSize::new(w, h)));
        self.content.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, h)));

        // Field row: glyph (or site badge) + one large borderless input
        let fy = h - FIELD_H;
        self.glyph.setFrame(CGRect::new(CGPoint::new(ICON_X, fy + (FIELD_H - ICON) / 2.0), CGSize::new(ICON, ICON)));
        let mut fx = TEXT_X;
        // A site badge takes the search glyph's place
        self.glyph.setHidden(self.badge.is_some());
        if let Some(b) = self.badge.as_ref() {
            let bw = b.frame().size.width;
            b.setFrame(CGRect::new(CGPoint::new(ICON_X - 2.0, fy + 16.0), CGSize::new(bw, 24.0)));
            fx = ICON_X - 2.0 + bw + 10.0;
        }
        self.field.setFrame(CGRect::new(CGPoint::new(fx, fy + 16.0), CGSize::new(w - fx - 20.0, 24.0)));

        let mut y = fy;
        if style_h > 0.0 || has_list {
            let line = hairline(mtm, CGRect::new(CGPoint::new(0.0, y - 1.0), CGSize::new(w, 1.0)), palette);
            self.content.addSubview(&line);
            self.views.push(line);
        }

        // Site styles: quiet text segments, the current one on a soft fill
        if !self.styles.is_empty() {
            y -= STYLE_H;
            let mut x = ICON_X - 8.0;
            for (tag, name, on) in &self.styles {
                let chip = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
                chip.setBordered(false);
                chip.setTag(*tag);
                let fg = if *on { &palette.text_primary } else { &palette.text_secondary };
                let font = if *on { theme::font_medium(12.5) } else { theme::font_regular(12.5) };
                if *tag == -3 {
                    chip.setImage(icons::icon("sparkles", ICON).as_deref());
                    chip.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
                    chip.setImageHugsTitle(true);
                    chip.setContentTintColor(Some(&palette.text_secondary));
                    crate::hover::attach(&chip);
                } else {
                    crate::hover::attach_cursor(&chip);
                }
                chip.setAttributedTitle(&crate::app::colored_title(&if *tag == -3 { format!(" {name}") } else { name.clone() }, fg, &font));
                let cw = chip.intrinsicContentSize().width.ceil() + 20.0;
                if x + cw > w - 12.0 {
                    break;
                }
                chip.setFrame(CGRect::new(CGPoint::new(x, y + 10.0), CGSize::new(cw, 26.0)));
                let bg = palette.text_primary.colorWithAlphaComponent(if palette.is_dark { 0.09 } else { 0.06 });
                theme::style_view_layer(&chip, if *on { Some(&*bg) } else { None }, None, 7.0);
                unsafe {
                    chip.setTarget(Some(target));
                    chip.setAction(Some(sel!(onCommandBarStyle:)));
                }
                self.content.addSubview(&chip);
                x += cw + 2.0;
                self.views.push(as_view(&*chip));
            }
            if has_list {
                let line = hairline(mtm, CGRect::new(CGPoint::new(0.0, y - 1.0), CGSize::new(w, 1.0)), palette);
                self.content.addSubview(&line);
                self.views.push(line);
            }
        }

        // Results, grouped
        if has_list {
            y -= PAD;
            let mut prev: Option<Option<&'static str>> = None;
            let sugs = std::mem::take(&mut self.suggestions);
            for (i, s) in sugs.iter().enumerate() {
                let sec = s.section();
                if prev != Some(sec) {
                    if let Some(title) = sec {
                        y -= HEADER_H;
                        let hl = label(mtm, title, theme::font_medium(11.5), &palette.text_tertiary);
                        hl.setFrame(CGRect::new(CGPoint::new(ICON_X, y + 5.0), CGSize::new(w - ICON_X * 2.0, 15.0)));
                        self.content.addSubview(&hl);
                        self.views.push(as_view(&*hl));
                    }
                }
                prev = Some(sec);
                y -= ROW_H;
                let row = self.build_row(mtm, i, s, y, w, palette, target);
                self.rows.push(row);
            }
            self.suggestions = sugs;
            // Footer: context on the left, key hints on the right
            let line = hairline(mtm, CGRect::new(CGPoint::new(0.0, FOOTER_H - 1.0), CGSize::new(w, 1.0)), palette);
            self.content.addSubview(&line);
            self.views.push(line);
            let text = self.text();
            let context = match self.scope {
                Some(s) => format!("Searching {}", s.name),
                None if text.trim_start().starts_with('>') => "Commands".to_string(),
                None if self.suggestions.iter().any(|s| s.target.starts_with("pickscope:")) => "Sites".to_string(),
                None => "Velox".to_string(),
            };
            let ctx = label(mtm, &context, theme::font_regular(11.5), &palette.text_tertiary);
            ctx.setFrame(CGRect::new(CGPoint::new(ICON_X, 10.0), CGSize::new(200.0, 15.0)));
            self.content.addSubview(&ctx);
            self.views.push(as_view(&*ctx));
            let verb = if context == "Commands" { "Run" } else { "Open" };
            let mut hints: Vec<(&str, &str)> = vec![("esc", "Close"), ("↩", verb), ("↑↓", "Navigate")];
            if self.suggestions.iter().any(|s| s.target.starts_with("pickscope:")) {
                hints.insert(1, ("⇥", "Choose site"));
            }
            let mut x = w - ICON_X;
            for (key, what) in hints {
                let wl = label(mtm, what, theme::font_regular(11.5), &palette.text_tertiary);
                let ww = text_width(&wl);
                x -= ww;
                wl.setFrame(CGRect::new(CGPoint::new(x, 10.0), CGSize::new(ww + 1.0, 15.0)));
                let kl = label(mtm, key, theme::font_medium(11.5), &palette.text_secondary);
                let kw = text_width(&kl);
                x -= kw + 5.0;
                kl.setFrame(CGRect::new(CGPoint::new(x, 10.0), CGSize::new(kw + 1.0, 15.0)));
                x -= 16.0;
                self.content.addSubview(&wl);
                self.content.addSubview(&kl);
                self.views.push(as_view(&*wl));
                self.views.push(as_view(&*kl));
            }
        }
        self.paint_selection(palette);
    }

    #[allow(clippy::too_many_arguments)]
    fn build_row(
        &mut self,
        mtm: MainThreadMarker,
        i: usize,
        s: &Suggestion,
        y: CGFloat,
        w: CGFloat,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
    ) -> Row {
        let frame = CGRect::new(CGPoint::new(PAD, y), CGSize::new(w - PAD * 2.0, ROW_H));
        let bg = NSView::initWithFrame(NSView::alloc(mtm), frame);
        self.content.addSubview(&bg);
        self.views.push(bg.clone());

        let icon = NSImageView::initWithFrame(NSImageView::alloc(mtm), CGRect::new(CGPoint::new(ICON_X, y + (ROW_H - ICON) / 2.0), CGSize::new(ICON, ICON)));
        icon.setImageScaling(objc2_app_kit::NSImageScaling::ScaleProportionallyUpOrDown);
        match &s.icon {
            Some(img) => icon.setImage(Some(img)),
            None => icon.setImage(icons::icon(s.lucide, ICON).as_deref()),
        }
        if s.icon.is_some() {
            if let Some(layer) = { icon.setWantsLayer(true); icon.layer() } {
                layer.setCornerRadius(3.0);
                layer.setMasksToBounds(true);
            }
        }
        self.content.addSubview(&icon);
        self.views.push(as_view(&*icon));

        // Right side: action text (selected row only)
        let action_text = s.action();
        let mut right = w - PAD - ROW_INSET;
        let action = action_text.map(|a| {
            let al = label(mtm, &if a.is_empty() { "↩".to_string() } else { format!("{a}   ↩") }, theme::font_regular(12.0), &palette.text_tertiary);
            let aw = text_width(&al).min(220.0);
            al.setFrame(CGRect::new(CGPoint::new(right - aw, y + (ROW_H - 16.0) / 2.0), CGSize::new(aw + 1.0, 16.0)));
            al.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            self.content.addSubview(&al);
            self.views.push(as_view(&*al));
            right -= aw + 16.0;
            al
        });

        // Title, then a quiet subtitle in the same line
        let title = label(mtm, &s.title, theme::font_regular(13.5), &palette.text_primary);
        let max_title = (right - TEXT_X).max(80.0);
        let tw = text_width(&title).min(max_title * if s.subtitle().is_empty() { 1.0 } else { 0.68 });
        title.setFrame(CGRect::new(CGPoint::new(TEXT_X, y + (ROW_H - 18.0) / 2.0), CGSize::new(tw + 1.0, 18.0)));
        self.content.addSubview(&title);
        self.views.push(as_view(&*title));
        let sub = s.subtitle();
        if !sub.is_empty() {
            let sx = TEXT_X + tw + 10.0;
            if right - sx > 40.0 {
                let sl = label(mtm, sub, theme::font_regular(12.5), &palette.text_tertiary);
                sl.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingMiddle);
                sl.setFrame(CGRect::new(CGPoint::new(sx, y + (ROW_H - 17.0) / 2.0), CGSize::new(right - sx, 17.0)));
                self.content.addSubview(&sl);
                self.views.push(as_view(&*sl));
            }
        }

        // Transparent hit target on top of everything in the row
        let hit = NSButton::initWithFrame(NSButton::alloc(mtm), frame);
        hit.setBordered(false);
        hit.setTitle(&NSString::from_str(""));
        hit.setTransparent(true);
        hit.setTag(i as isize);
        if !s.detail.is_empty() {
            hit.setToolTip(Some(&NSString::from_str(&s.detail)));
        }
        unsafe {
            hit.setTarget(Some(target));
            hit.setAction(Some(sel!(onCommandBarPick:)));
        }
        crate::hover::attach_cursor(&hit);
        self.content.addSubview(&hit);
        self.views.push(as_view(&*hit));

        Row { bg, icon, title, action }
    }

    pub fn dismiss(self) {
        let panel = self.panel.clone();
        let scrim = self.scrim.clone();
        let _keep = (self.content, self.rows, self.views, self.is_dark);
        anim::fade_out(&self.scrim, 0.12, move || scrim.removeFromSuperview());
        anim::fade_out(&self.panel, 0.12, move || panel.removeFromSuperview());
    }
}

/// Placeholder in the tertiary colour at the field's size.
fn set_placeholder(field: &NSTextField, text: &str, palette: &ThemePalette) {
    let attr = crate::app::colored_title(text, &palette.text_tertiary, &theme::font_regular(18.0));
    field.setPlaceholderAttributedString(Some(&attr));
}
