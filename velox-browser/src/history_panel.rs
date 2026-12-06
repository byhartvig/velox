//! History side panel: search, grouped by day, click to open, right-click to delete.

use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSButton, NSFocusRingType, NSImage, NSScrollView, NSTextField, NSTextFieldDelegate, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use velox_core::storage::HistoryEntry;

pub const HISTORY_WIDTH: CGFloat = 380.0;
const PAD: CGFloat = 18.0;
const ROW: CGFloat = 34.0;

pub struct HistoryPanel {
    pub root: Retained<NSView>,
    title: Retained<NSTextField>,
    close: Retained<NSButton>,
    search_box: Retained<NSView>,
    pub field: Retained<NSTextField>,
    scroll: Retained<NSScrollView>,
    footer: Vec<Retained<NSButton>>,
    pub entries: Vec<HistoryEntry>,
}

fn day_label(ts: i64) -> String {
    use chrono::TimeZone;
    let Some(t) = chrono::Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let today = chrono::Local::now().date_naive();
    let d = t.date_naive();
    if d == today {
        "Today".into()
    } else if Some(d) == today.pred_opt() {
        "Yesterday".into()
    } else {
        t.format("%A %-d %B").to_string()
    }
}

impl HistoryPanel {
    pub fn new(
        mtm: MainThreadMarker,
        height: CGFloat,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
        delegate: &ProtocolObject<dyn NSTextFieldDelegate>,
    ) -> Self {
        let w = HISTORY_WIDTH;
        let root = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, height)));
        let title = NSTextField::labelWithString(&NSString::from_str("History"), mtm);
        title.setFont(Some(&theme::font_semibold(14.0)));
        title.setTextColor(Some(&palette.text_primary));
        root.addSubview(&title);
        let close = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
        close.setBordered(false);
        close.setTitle(&NSString::from_str(""));
        close.setImage(icons::icon("x", 15.0).as_deref());
        close.setContentTintColor(Some(&palette.text_tertiary));
        unsafe {
            close.setTarget(Some(target));
            close.setAction(Some(sel!(onDockClose:)));
        }
        root.addSubview(&close);

        let search_box = NSView::initWithFrame(NSView::alloc(mtm), CGRect::ZERO);
        theme::style_view_layer(&search_box, Some(&palette.muted_bg), None, 9.0);
        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), CGRect::ZERO);
        field.setBezeled(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&theme::font_regular(13.0)));
        field.setTextColor(Some(&palette.text_primary));
        field.setPlaceholderString(Some(&NSString::from_str("Search history")));
        unsafe { field.setDelegate(Some(delegate)) };
        search_box.addSubview(&field);
        root.addSubview(&search_box);

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), CGRect::ZERO);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        root.addSubview(&scroll);

        let mut footer = Vec::new();
        for (text, action, red) in [("Clear last hour", sel!(onHistoryClearHour:), false), ("Clear all", sel!(onSettingsClearHistory:), true)] {
            let b = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
            b.setBordered(false);
            let color = if red { objc2_app_kit::NSColor::systemRedColor() } else { palette.text_secondary.clone() };
            b.setAttributedTitle(&crate::app::colored_title(text, &color, &theme::font_regular(12.5)));
            unsafe {
                b.setTarget(Some(target));
                b.setAction(Some(action));
            }
            root.addSubview(&b);
            footer.push(b);
        }
        let me = Self { root, title, close, search_box, field, scroll, footer, entries: Vec::new() };
        me.layout(height);
        me
    }

    pub fn layout(&self, height: CGFloat) {
        let w = HISTORY_WIDTH;
        self.root.setFrameSize(CGSize::new(w, height));
        self.title.setFrame(CGRect::new(CGPoint::new(PAD, height - 38.0), CGSize::new(200.0, 20.0)));
        self.close.setFrame(CGRect::new(CGPoint::new(w - PAD - 22.0, height - 42.0), CGSize::new(28.0, 28.0)));
        self.search_box.setFrame(CGRect::new(CGPoint::new(PAD, height - 84.0), CGSize::new(w - 2.0 * PAD, 30.0)));
        self.field.setFrame(CGRect::new(CGPoint::new(10.0, 6.0), CGSize::new(w - 2.0 * PAD - 20.0, 18.0)));
        self.scroll.setFrame(CGRect::new(CGPoint::new(0.0, 44.0), CGSize::new(w, (height - 96.0 - 44.0).max(60.0))));
        self.footer[0].setFrame(CGRect::new(CGPoint::new(PAD - 4.0, 12.0), CGSize::new(110.0, 22.0)));
        self.footer[1].setFrame(CGRect::new(CGPoint::new(w - PAD - 70.0, 12.0), CGSize::new(74.0, 22.0)));
    }

    pub fn query(&self) -> String {
        self.field.stringValue().to_string()
    }

    /// Rows: day headers + entries (tag = index into `entries`).
    pub fn render(
        &mut self,
        mtm: MainThreadMarker,
        entries: Vec<HistoryEntry>,
        favicon: impl Fn(&str) -> Option<Retained<NSImage>>,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
    ) {
        self.entries = entries;
        let w = HISTORY_WIDTH;
        let mut rows: Vec<Retained<NSView>> = Vec::new();
        let mut y: CGFloat = 4.0;
        let mut last_day = String::new();
        for (i, e) in self.entries.iter().enumerate() {
            let day = day_label(e.last_visited_at);
            if day != last_day {
                y += if last_day.is_empty() { 4.0 } else { 14.0 };
                let h = NSTextField::labelWithString(&NSString::from_str(&day), mtm);
                h.setFont(Some(&theme::font_medium(12.0)));
                h.setTextColor(Some(&palette.text_tertiary));
                h.setFrame(CGRect::new(CGPoint::new(PAD, y), CGSize::new(w - 2.0 * PAD, 16.0)));
                rows.push(h.into_super().into_super());
                y += 22.0;
                last_day = day;
            }
            let host = url::Url::parse(&e.url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string())).unwrap_or_default();
            let b = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(PAD - 8.0, y), CGSize::new(w - 2.0 * PAD + 16.0, ROW)));
            b.setBordered(false);
            b.setTag(i as isize);
            b.setAlignment(objc2_app_kit::NSTextAlignment::Left);
            b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
            b.setImageHugsTitle(true);
            match favicon(&host) {
                Some(img) => b.setImage(Some(&img)),
                None => {
                    b.setImage(icons::icon("globe", 14.0).as_deref());
                    b.setContentTintColor(Some(&palette.text_tertiary));
                }
            }
            let title = if e.title.trim().is_empty() { e.url.clone() } else { e.title.clone() };
            let short: String = if title.chars().count() > 42 { title.chars().take(41).collect::<String>() + "…" } else { title };
            b.setAttributedTitle(&crate::app::colored_title(&format!("  {short}"), &palette.text_primary, &theme::font_regular(13.0)));
            b.setToolTip(Some(&NSString::from_str(&e.url)));
            unsafe {
                b.setTarget(Some(target));
                b.setAction(Some(sel!(onHistoryOpen:)));
                let menu = objc2_app_kit::NSMenu::new(mtm);
                let item = objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
                    objc2_app_kit::NSMenuItem::alloc(mtm),
                    &NSString::from_str("Delete from history"),
                    Some(sel!(onHistoryDelete:)),
                    &NSString::from_str(""),
                );
                item.setTag(i as isize);
                item.setTarget(Some(target));
                menu.addItem(&item);
                b.setMenu(Some(&menu));
            }
            rows.push(b.into_super().into_super());
            y += ROW;
        }
        if self.entries.is_empty() {
            let l = NSTextField::labelWithString(&NSString::from_str("Nothing here yet"), mtm);
            l.setFont(Some(&theme::font_regular(13.0)));
            l.setTextColor(Some(&palette.text_tertiary));
            l.setFrame(CGRect::new(CGPoint::new(PAD, 12.0), CGSize::new(w - 2.0 * PAD, 18.0)));
            rows.push(l.into_super().into_super());
            y = 40.0;
        }
        let doc = crate::settings::flipped_view(mtm, CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, y + 12.0)));
        for r in rows {
            doc.addSubview(&r);
        }
        self.scroll.setDocumentView(Some(&doc));
    }
}
