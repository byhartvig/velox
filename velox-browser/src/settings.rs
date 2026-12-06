//! Minimal settings side panel: a handful of essential choices, no boxes or borders.
//! Plain rows on the glass, real segmented controls and color swatches, and everything
//! else tucked under "Advanced". Changes apply instantly.
//!
//! Picks (search engine, theme, density, accent, assistant) go through `onSettingsPick:`
//! with tag = kind * 100 + index; see [`PickKind`].

use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::{define_class, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSButton, NSControlStateValueOff, NSControlStateValueOn, NSFocusRingType, NSScrollView, NSSwitch, NSTextField, NSView,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use std::cell::Cell;
use velox_core::ai_cli::DiscoveredAiCli;
use velox_core::config::{PrivateSearchEngine, ThemeMode, TopBarDensity, VeloxConfig};
use velox_core::storage::HistoryEntry;

pub const SETTINGS_WIDTH: CGFloat = 380.0;
const PAD: CGFloat = 20.0;
const ROW_H: CGFloat = 38.0;

/// Accent choices (one accent per app; graphite for a fully neutral look).
pub const ACCENTS: &[(&str, &str)] = &[
    ("Blue", "#0066FF"),
    ("Violet", "#7C3AED"),
    ("Pink", "#DB2777"),
    ("Orange", "#EA580C"),
    ("Green", "#16A34A"),
    ("Graphite", "#3F3F46"),
];

pub enum PickKind {
    Engine = 1,
    Theme = 2,
    Density = 3,
    Accent = 4,
    Assistant = 5,
}

thread_local! {
    static ADVANCED_OPEN: Cell<bool> = const { Cell::new(false) };
}

pub fn toggle_advanced() {
    ADVANCED_OPEN.with(|a| a.set(!a.get()));
}

define_class!(
    /// Top-down layout container.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxFlippedView"]
    pub struct FlippedView;

    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

pub fn flipped_view(mtm: MainThreadMarker, frame: CGRect) -> Retained<NSView> {
    flipped(mtm, frame)
}

fn flipped(mtm: MainThreadMarker, frame: CGRect) -> Retained<NSView> {
    let v: Retained<FlippedView> = unsafe { objc2::msg_send![FlippedView::alloc(mtm), initWithFrame: frame] };
    v.into_super()
}

pub struct SettingsPanel {
    pub root: Retained<NSView>,
    title: Retained<NSTextField>,
    close_btn: Retained<NSButton>,
    pub scroll: Retained<NSScrollView>,
    switches: Vec<(SwitchKey, Retained<NSSwitch>)>,
    fields: Vec<(FieldKey, Retained<NSTextField>)>,
    clear_btn: Retained<NSButton>,
}

#[derive(Clone, Copy)]
enum SwitchKey {
    Trackers,
    Https,
    Glass,
    Animations,
    Focus,
    YouTube,
    X,
    NavButtons,
    Memory,
    RestoreAsleep,
    YtShorts,
    YtHome,
    YtReco,
    YtComments,
    XTrends,
    XWtf,
    XGrok,
    XCenter,
    ShareContext,
    BlockAutoplay,
    MemoryPressure,
    PauseBackground,
    CookieBanners,
    AutoPip,
    Dock,
    SideTabs,
}

#[derive(Clone, Copy)]
enum FieldKey {
    Zoom,
    SleepSecs,
    MaxAwake,
    Template,
    GlobalCss,
    CustomHost,
    CustomCss,
    ArchiveDays,
    BlockedSites,
}

struct Builder<'a> {
    mtm: MainThreadMarker,
    doc: &'a NSView,
    palette: &'a ThemePalette,
    target: &'a objc2::runtime::AnyObject,
    y: CGFloat,
    w: CGFloat,
    switches: Vec<(SwitchKey, Retained<NSSwitch>)>,
    fields: Vec<(FieldKey, Retained<NSTextField>)>,
}

impl<'a> Builder<'a> {
    fn section(&mut self, title: &str) {
        self.y += if self.y > 0.0 { 26.0 } else { 4.0 };
        let l = NSTextField::labelWithString(&NSString::from_str(title), self.mtm);
        l.setFont(Some(&theme::font_medium(12.0)));
        l.setTextColor(Some(&self.palette.text_tertiary));
        l.setFrame(CGRect::new(CGPoint::new(PAD, self.y), CGSize::new(self.w - 2.0 * PAD, 16.0)));
        self.doc.addSubview(&l);
        self.y += 22.0;
    }

    fn label(&self, text: &str, indent: bool) {
        let l = NSTextField::labelWithString(&NSString::from_str(text), self.mtm);
        l.setFont(Some(&theme::font_regular(13.0)));
        l.setTextColor(Some(if indent { &self.palette.text_secondary } else { &self.palette.text_primary }));
        let x = PAD + if indent { 14.0 } else { 0.0 };
        l.setFrame(CGRect::new(CGPoint::new(x, self.y + (ROW_H - 17.0) / 2.0), CGSize::new(self.w - x - PAD - 120.0, 17.0)));
        self.doc.addSubview(&l);
    }

    fn switch(&mut self, key: SwitchKey, text: &str, on: bool, indent: bool) {
        self.label(text, indent);
        let sw = NSSwitch::initWithFrame(
            NSSwitch::alloc(self.mtm),
            CGRect::new(CGPoint::new(self.w - PAD - 34.0, self.y + (ROW_H - 20.0) / 2.0), CGSize::new(34.0, 20.0)),
        );
        sw.setControlSize(objc2_app_kit::NSControlSize::Mini);
        sw.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
        unsafe {
            sw.setTarget(Some(self.target));
            sw.setAction(Some(sel!(onSettingsSave:)));
        }
        self.doc.addSubview(&sw);
        self.switches.push((key, sw));
        self.y += ROW_H;
    }

    /// Value shown as quiet text + chevron; click opens a native menu.
    fn menu(&mut self, text: &str, kind: PickKind, options: &[String], selected: usize) {
        self.label(text, false);
        let current = options.get(selected).cloned().unwrap_or_default();
        let b = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            CGRect::new(CGPoint::new(self.w - PAD - 180.0, self.y + (ROW_H - 24.0) / 2.0), CGSize::new(180.0, 24.0)),
        );
        b.setBordered(false);
        b.setImage(icons::icon("chevron-down", 12.0).as_deref());
        b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageTrailing);
        b.setImageHugsTitle(true);
        b.setAlignment(objc2_app_kit::NSTextAlignment::Right);
        b.setContentTintColor(Some(&self.palette.text_tertiary));
        b.setAttributedTitle(&crate::app::colored_title(&format!("{current} "), &self.palette.text_secondary, &theme::font_regular(13.0)));
        // The menu is built here and shown on click
        let menu = objc2_app_kit::NSMenu::new(self.mtm);
        let base = kind as isize * 100;
        for (i, o) in options.iter().enumerate() {
            let item = unsafe {
                objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
                    objc2_app_kit::NSMenuItem::alloc(self.mtm),
                    &NSString::from_str(o),
                    Some(sel!(onSettingsPick:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(base + i as isize);
            unsafe { item.setTarget(Some(self.target)) };
            if i == selected {
                item.setState(NSControlStateValueOn);
            }
            menu.addItem(&item);
        }
        unsafe { b.setMenu(Some(&menu)) };
        unsafe {
            b.setTarget(Some(self.target));
            b.setAction(Some(sel!(onSettingsOpenMenu:)));
        }
        self.doc.addSubview(&b);
        self.y += ROW_H;
    }

    /// Small segmented control: soft track, selected segment lifted.
    fn segmented(&mut self, text: &str, kind: PickKind, options: &[&str], selected: usize) {
        self.label(text, false);
        let seg_w: CGFloat = 64.0;
        let total = seg_w * options.len() as CGFloat + 4.0;
        let track = NSView::initWithFrame(
            NSView::alloc(self.mtm),
            CGRect::new(CGPoint::new(self.w - PAD - total, self.y + (ROW_H - 26.0) / 2.0), CGSize::new(total, 26.0)),
        );
        theme::style_view_layer(&track, Some(&self.palette.muted_bg), None, 8.0);
        let base = kind as isize * 100;
        for (i, o) in options.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                CGRect::new(CGPoint::new(2.0 + i as CGFloat * seg_w, 2.0), CGSize::new(seg_w, 22.0)),
            );
            b.setBordered(false);
            b.setTag(base + i as isize);
            let on = i == selected;
            let color = if on { &self.palette.text_primary } else { &self.palette.text_secondary };
            let font = if on { theme::font_medium(12.0) } else { theme::font_regular(12.0) };
            b.setAttributedTitle(&crate::app::colored_title(o, color, &font));
            if on {
                theme::style_view_layer(&b, Some(&self.palette.elevated_bg), None, 6.0);
                if let Some(layer) = b.layer() {
                    layer.setMasksToBounds(false);
                    layer.setShadowOpacity(0.08);
                    layer.setShadowRadius(2.0);
                    layer.setShadowOffset(CGSize::new(0.0, -1.0));
                }
            }
            unsafe {
                b.setTarget(Some(self.target));
                b.setAction(Some(sel!(onSettingsPick:)));
            }
            track.addSubview(&b);
        }
        self.doc.addSubview(&track);
        self.y += ROW_H;
    }

    fn swatches(&mut self, text: &str, current_hex: &str) {
        self.label(text, false);
        let d: CGFloat = 18.0;
        let gap: CGFloat = 8.0;
        let total = ACCENTS.len() as CGFloat * (d + gap) - gap;
        let mut x = self.w - PAD - total;
        for (i, (name, hex)) in ACCENTS.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                CGRect::new(CGPoint::new(x, self.y + (ROW_H - d) / 2.0), CGSize::new(d, d)),
            );
            b.setBordered(false);
            b.setTitle(&NSString::from_str(""));
            b.setTag(PickKind::Accent as isize * 100 + i as isize);
            b.setToolTip(Some(&NSString::from_str(name)));
            let selected = hex.eq_ignore_ascii_case(current_hex);
            let color = crate::group_editor::hex_color(hex, 1.0);
            theme::style_view_layer(&b, Some(&color), None, d / 2.0);
            if selected {
                b.setImage(icons::icon("check", 11.0).as_deref());
                b.setContentTintColor(Some(&objc2_app_kit::NSColor::whiteColor()));
            }
            unsafe {
                b.setTarget(Some(self.target));
                b.setAction(Some(sel!(onSettingsPick:)));
            }
            self.doc.addSubview(&b);
            x += d + gap;
        }
        self.y += ROW_H;
    }

    fn input(&self, value: &str, placeholder: &str, frame: CGRect) -> Retained<NSTextField> {
        let tf = NSTextField::initWithFrame(NSTextField::alloc(self.mtm), frame);
        tf.setStringValue(&NSString::from_str(value));
        tf.setPlaceholderString(Some(&NSString::from_str(placeholder)));
        tf.setBezeled(false);
        tf.setDrawsBackground(false);
        tf.setFocusRingType(NSFocusRingType::None);
        tf.setFont(Some(&theme::font_regular(13.0)));
        tf.setTextColor(Some(&self.palette.text_secondary));
        if let Some(cell) = tf.cell() {
            cell.setSendsActionOnEndEditing(true);
            cell.setScrollable(true);
        }
        unsafe {
            tf.setTarget(Some(self.target));
            tf.setAction(Some(sel!(onSettingsSave:)));
        }
        tf
    }

    fn value(&mut self, key: FieldKey, text: &str, value: &str) {
        self.label(text, false);
        let tf = self.input(
            value,
            "",
            CGRect::new(CGPoint::new(self.w - PAD - 90.0, self.y + (ROW_H - 18.0) / 2.0), CGSize::new(90.0, 18.0)),
        );
        tf.setAlignment(objc2_app_kit::NSTextAlignment::Right);
        self.doc.addSubview(&tf);
        self.fields.push((key, tf));
        self.y += ROW_H;
    }

    /// Full-width text on a soft rounded fill.
    fn text(&mut self, key: FieldKey, value: &str, placeholder: &str) {
        let bg = NSView::initWithFrame(
            NSView::alloc(self.mtm),
            CGRect::new(CGPoint::new(PAD, self.y + 4.0), CGSize::new(self.w - 2.0 * PAD, ROW_H - 8.0)),
        );
        theme::style_view_layer(&bg, Some(&self.palette.muted_bg), None, 8.0);
        self.doc.addSubview(&bg);
        let tf = self.input(
            value,
            placeholder,
            CGRect::new(CGPoint::new(PAD + 10.0, self.y + (ROW_H - 18.0) / 2.0), CGSize::new(self.w - 2.0 * PAD - 20.0, 18.0)),
        );
        self.doc.addSubview(&tf);
        self.fields.push((key, tf));
        self.y += ROW_H;
    }

    fn link(&mut self, text: &str, icon: &str, action: objc2::runtime::Sel, color: &objc2_app_kit::NSColor) -> Retained<NSButton> {
        let b = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            CGRect::new(CGPoint::new(PAD - 2.0, self.y + 6.0), CGSize::new(self.w - 2.0 * PAD, ROW_H - 12.0)),
        );
        b.setBordered(false);
        b.setImage(icons::icon(icon, 13.0).as_deref());
        b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
        b.setImageHugsTitle(true);
        b.setAlignment(objc2_app_kit::NSTextAlignment::Left);
        b.setContentTintColor(Some(color));
        b.setAttributedTitle(&crate::app::colored_title(&format!(" {text}"), color, &theme::font_regular(13.0)));
        unsafe {
            b.setTarget(Some(self.target));
            b.setAction(Some(action));
        }
        self.doc.addSubview(&b);
        self.y += ROW_H;
        b
    }
}

impl SettingsPanel {
    pub fn new(
        mtm: MainThreadMarker,
        cfg: &VeloxConfig,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
        clis: Vec<DiscoveredAiCli>,
        _history: &[HistoryEntry],
        height: CGFloat,
    ) -> Self {
        let w = SETTINGS_WIDTH;
        let root = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, height)));

        let title = NSTextField::labelWithString(&NSString::from_str("Settings"), mtm);
        title.setFont(Some(&theme::font_semibold(14.0)));
        title.setTextColor(Some(&palette.text_primary));
        root.addSubview(&title);

        let close_btn = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
        close_btn.setBordered(false);
        close_btn.setTitle(&NSString::from_str(""));
        close_btn.setImage(icons::icon("x", 15.0).as_deref());
        close_btn.setContentTintColor(Some(&palette.text_tertiary));
        close_btn.setToolTip(Some(&NSString::from_str("Close (⌘,)")));
        unsafe {
            close_btn.setTarget(Some(target));
            close_btn.setAction(Some(sel!(onOpenSettings:)));
        }
        root.addSubview(&close_btn);

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), CGRect::ZERO);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        root.addSubview(&scroll);

        let doc = flipped(mtm, CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, 3000.0)));
        let mut b = Builder { mtm, doc: &doc, palette, target, y: 0.0, w, switches: Vec::new(), fields: Vec::new() };

        // General
        b.section("General");
        let engines: Vec<String> = PrivateSearchEngine::all().iter().map(|e| e.display_name().to_string()).collect();
        let eng_idx = PrivateSearchEngine::all().iter().position(|e| *e == cfg.privacy.search_engine).unwrap_or(0);
        b.menu("Search engine", PickKind::Engine, &engines, eng_idx);
        b.switch(SwitchKey::Trackers, "Block trackers", cfg.privacy.block_trackers, false);
        b.switch(SwitchKey::Https, "HTTPS only", cfg.privacy.https_only_mode, false);
        b.switch(SwitchKey::CookieBanners, "Hide cookie banners", cfg.privacy.hide_cookie_banners, false);

        // Appearance
        b.section("Appearance");
        let theme_idx = match cfg.appearance.theme {
            ThemeMode::Light => 0,
            ThemeMode::Dark => 1,
            ThemeMode::System => 2,
        };
        b.segmented("Theme", PickKind::Theme, &["Light", "Dark", "Auto"], theme_idx);
        b.swatches("Accent", &cfg.appearance.accent_hex);
        b.switch(SwitchKey::Glass, "Liquid Glass", cfg.appearance.liquid_glass, false);
        b.switch(SwitchKey::Animations, "Animations", cfg.appearance.animations, false);
        b.switch(SwitchKey::Dock, "Dock", cfg.appearance.show_dock, false);
        b.switch(SwitchKey::SideTabs, "Tabs on the side", cfg.appearance.side_tabs, false);

        // Focus
        b.section("Focus");
        let fm = &cfg.focus_mods;
        b.switch(SwitchKey::Focus, "Focus mode", fm.master_enabled, false);
        b.switch(SwitchKey::YouTube, "YouTube", fm.youtube.enabled, true);
        b.switch(SwitchKey::X, "X", fm.x.enabled, true);

        // Advanced (collapsed)
        b.y += 18.0;
        let open = ADVANCED_OPEN.with(|a| a.get());
        let adv = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            CGRect::new(CGPoint::new(PAD - 2.0, b.y), CGSize::new(w - 2.0 * PAD, 26.0)),
        );
        adv.setBordered(false);
        adv.setImage(icons::icon(if open { "chevron-down" } else { "chevron-right" }, 13.0).as_deref());
        adv.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
        adv.setImageHugsTitle(true);
        adv.setAlignment(objc2_app_kit::NSTextAlignment::Left);
        adv.setContentTintColor(Some(&palette.text_tertiary));
        adv.setAttributedTitle(&crate::app::colored_title(" Advanced", &palette.text_secondary, &theme::font_medium(13.0)));
        unsafe {
            adv.setTarget(Some(target));
            adv.setAction(Some(sel!(onSettingsAdvanced:)));
        }
        doc.addSubview(&adv);
        b.y += 30.0;

        if open {
            b.section("Layout");
            let density_idx = match cfg.appearance.top_bar_density {
                TopBarDensity::Compact => 0,
                TopBarDensity::Comfortable => 1,
                TopBarDensity::Minimal => 2,
            };
            b.segmented("Top bar", PickKind::Density, &["Compact", "Regular", "Minimal"], density_idx);
            b.value(FieldKey::Zoom, "Page zoom", &format!("{:.2}", cfg.appearance.default_zoom));
            b.switch(SwitchKey::NavButtons, "Back and forward buttons", cfg.appearance.show_nav_buttons, false);
            b.switch(SwitchKey::Memory, "Memory readout", cfg.appearance.show_ram_badge, false);

            b.section("Tabs and memory");
            b.value(FieldKey::SleepSecs, "Sleep idle tabs after (s)", &cfg.memory.auto_hibernate_secs.to_string());
            b.value(FieldKey::MaxAwake, "Max awake tabs", &cfg.memory.max_active_webviews.to_string());
            b.switch(SwitchKey::RestoreAsleep, "Restore tabs asleep", cfg.memory.restore_tabs_hibernated, false);
            b.switch(SwitchKey::MemoryPressure, "Sleep tabs when memory is low", cfg.memory.sleep_on_memory_pressure, false);
            b.value(FieldKey::ArchiveDays, "Close tabs unused for (days)", &cfg.memory.auto_archive_days.to_string());
            b.switch(SwitchKey::BlockAutoplay, "Block autoplay with sound", cfg.appearance.block_autoplay, false);
            b.switch(SwitchKey::PauseBackground, "Pause media in background tabs", cfg.memory.pause_background_media, false);
            b.switch(SwitchKey::AutoPip, "Mini player when leaving a video", cfg.memory.auto_pip, false);

            b.section("Blocked while focusing");
            b.text(FieldKey::BlockedSites, &cfg.focus_mods.blocked_sites.join(", "), "e.g. reddit.com, instagram.com");

            b.section("YouTube");
            b.switch(SwitchKey::YtShorts, "Hide Shorts", fm.youtube.hide_shorts, false);
            b.switch(SwitchKey::YtHome, "Hide home feed", fm.youtube.hide_home_feed, false);
            b.switch(SwitchKey::YtReco, "Hide recommendations", fm.youtube.hide_recommendations, false);
            b.switch(SwitchKey::YtComments, "Hide comments", fm.youtube.hide_comments, false);

            b.section("X");
            b.switch(SwitchKey::XTrends, "Hide trending", fm.x.hide_trends, false);
            b.switch(SwitchKey::XWtf, "Hide who to follow", fm.x.hide_who_to_follow, false);
            b.switch(SwitchKey::XGrok, "Hide Grok and upsells", fm.x.hide_grok_and_upsells, false);
            b.switch(SwitchKey::XCenter, "Center the timeline", fm.x.center_timeline, false);

            b.section("Custom focus mode");
            b.text(FieldKey::CustomHost, "", "Site, e.g. reddit.com");
            b.text(FieldKey::CustomCss, "", "CSS, e.g. aside { display: none }");
            let accent = palette.accent.clone();
            b.link("Add", "plus", sel!(onSettingsAddFocusMod:), &accent);

            b.section("Assistant");
            let names: Vec<String> = if clis.is_empty() {
                vec!["None found".into()]
            } else {
                clis.iter().map(|c| c.name.clone()).collect()
            };
            let ai_idx = clis.iter().position(|c| c.id == cfg.ai.preferred_cli).unwrap_or(0);
            b.menu("Default", PickKind::Assistant, &names, ai_idx);
            b.switch(SwitchKey::ShareContext, "Share page text", cfg.ai.include_page_text, false);

            b.section("Search template");
            b.text(FieldKey::Template, &cfg.privacy.custom_search_template, "https://example.com/?q={query}");

            b.section("CSS for every site");
            b.text(FieldKey::GlobalCss, &cfg.appearance.global_user_css, "body { … }");
        }

        b.y += 20.0;
        let red = objc2_app_kit::NSColor::systemRedColor();
        let clear_btn = b.link("Clear browsing history", "trash-2", sel!(onSettingsClearHistory:), &red);
        let doc_h = b.y + 24.0;
        let switches = std::mem::take(&mut b.switches);
        let fields = std::mem::take(&mut b.fields);

        doc.setFrameSize(CGSize::new(w, doc_h));
        scroll.setDocumentView(Some(&doc));

        let me = Self { root, title, close_btn, scroll, switches, fields, clear_btn };
        me.layout(height);
        me
    }

    pub fn layout(&self, height: CGFloat) {
        let w = SETTINGS_WIDTH;
        self.root.setFrameSize(CGSize::new(w, height));
        self.title.setFrame(CGRect::new(CGPoint::new(PAD, height - 38.0), CGSize::new(200.0, 20.0)));
        self.close_btn.setFrame(CGRect::new(CGPoint::new(w - PAD - 22.0, height - 42.0), CGSize::new(28.0, 28.0)));
        self.scroll.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, (height - 56.0).max(100.0))));
    }

    pub fn scroll_offset(&self) -> CGPoint {
        self.scroll.contentView().bounds().origin
    }

    pub fn set_scroll_offset(&self, p: CGPoint) {
        let clip = self.scroll.contentView();
        clip.scrollToPoint(p);
        self.scroll.reflectScrolledClipView(&clip);
    }

    pub fn refresh_history(&self, _entries: &[HistoryEntry]) {
        self.clear_btn.setAttributedTitle(&crate::app::colored_title(
            " History cleared",
            &objc2_app_kit::NSColor::secondaryLabelColor(),
            &theme::font_regular(13.0),
        ));
        self.clear_btn.setEnabled(false);
    }

    fn field(&self, key: FieldKey) -> Option<String> {
        self.fields
            .iter()
            .find(|(k, _)| std::mem::discriminant(k) == std::mem::discriminant(&key))
            .map(|(_, f)| f.stringValue().to_string())
    }

    fn clear_field(&self, key: FieldKey) {
        if let Some((_, f)) = self.fields.iter().find(|(k, _)| std::mem::discriminant(k) == std::mem::discriminant(&key)) {
            f.setStringValue(&NSString::from_str(""));
        }
    }

    /// Takes a pending custom focus mode (site + CSS) and clears the inputs.
    pub fn take_custom_mod(&self) -> Option<velox_core::config::CustomFocusMod> {
        let host = self.field(FieldKey::CustomHost)?;
        let css = self.field(FieldKey::CustomCss)?;
        if host.trim().is_empty() || css.trim().is_empty() {
            return None;
        }
        self.clear_field(FieldKey::CustomHost);
        self.clear_field(FieldKey::CustomCss);
        Some(velox_core::config::CustomFocusMod {
            id: format!("custom_{}", uuid::Uuid::new_v4().simple()),
            name: format!("Focus: {}", host.trim()),
            host_pattern: host.trim().to_string(),
            enabled: true,
            css: css.trim().to_string(),
            js: String::new(),
        })
    }

    /// Reads switches and text fields (picks are applied directly via `apply_pick`).
    pub fn collect_into(&self, cfg: &mut VeloxConfig) {
        for (key, sw) in &self.switches {
            let on = sw.state() == NSControlStateValueOn;
            match key {
                SwitchKey::Trackers => cfg.privacy.block_trackers = on,
                SwitchKey::Https => cfg.privacy.https_only_mode = on,
                SwitchKey::Glass => cfg.appearance.liquid_glass = on,
                SwitchKey::Animations => cfg.appearance.animations = on,
                SwitchKey::Focus => cfg.focus_mods.master_enabled = on,
                SwitchKey::YouTube => cfg.focus_mods.youtube.enabled = on,
                SwitchKey::X => cfg.focus_mods.x.enabled = on,
                SwitchKey::NavButtons => cfg.appearance.show_nav_buttons = on,
                SwitchKey::Memory => cfg.appearance.show_ram_badge = on,
                SwitchKey::RestoreAsleep => cfg.memory.restore_tabs_hibernated = on,
                SwitchKey::YtShorts => cfg.focus_mods.youtube.hide_shorts = on,
                SwitchKey::YtHome => cfg.focus_mods.youtube.hide_home_feed = on,
                SwitchKey::YtReco => cfg.focus_mods.youtube.hide_recommendations = on,
                SwitchKey::YtComments => cfg.focus_mods.youtube.hide_comments = on,
                SwitchKey::XTrends => cfg.focus_mods.x.hide_trends = on,
                SwitchKey::XWtf => cfg.focus_mods.x.hide_who_to_follow = on,
                SwitchKey::XGrok => cfg.focus_mods.x.hide_grok_and_upsells = on,
                SwitchKey::XCenter => cfg.focus_mods.x.center_timeline = on,
                SwitchKey::ShareContext => cfg.ai.include_page_text = on,
                SwitchKey::BlockAutoplay => cfg.appearance.block_autoplay = on,
                SwitchKey::MemoryPressure => cfg.memory.sleep_on_memory_pressure = on,
                SwitchKey::PauseBackground => cfg.memory.pause_background_media = on,
                SwitchKey::CookieBanners => cfg.privacy.hide_cookie_banners = on,
                SwitchKey::AutoPip => cfg.memory.auto_pip = on,
                SwitchKey::Dock => cfg.appearance.show_dock = on,
                SwitchKey::SideTabs => cfg.appearance.side_tabs = on,
            }
        }
        for (key, f) in &self.fields {
            let v = f.stringValue().to_string();
            match key {
                FieldKey::Zoom => {
                    if let Ok(z) = v.trim().parse::<f64>() {
                        cfg.appearance.default_zoom = z.clamp(0.5, 2.5);
                    }
                }
                FieldKey::SleepSecs => {
                    if let Ok(s) = v.trim().parse::<u64>() {
                        cfg.memory.auto_hibernate_secs = s;
                    }
                }
                FieldKey::MaxAwake => {
                    if let Ok(m) = v.trim().parse::<usize>() {
                        cfg.memory.max_active_webviews = m.clamp(1, 16);
                    }
                }
                FieldKey::Template => cfg.privacy.custom_search_template = v,
                FieldKey::GlobalCss => cfg.appearance.global_user_css = v,
                FieldKey::ArchiveDays => {
                    if let Ok(d) = v.trim().parse::<u32>() {
                        cfg.memory.auto_archive_days = d.min(365);
                    }
                }
                FieldKey::BlockedSites => {
                    cfg.focus_mods.blocked_sites = v
                        .split([',', ' ', '\n'])
                        .map(|x| x.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_lowercase())
                        .filter(|x| !x.is_empty())
                        .collect();
                }
                FieldKey::CustomHost | FieldKey::CustomCss => {}
            }
        }
    }
}

/// Applies a menu / segment / swatch pick (tag = kind * 100 + index) to the config.
pub fn apply_pick(tag: isize, cfg: &mut VeloxConfig, clis: &[DiscoveredAiCli]) {
    let (kind, idx) = (tag / 100, (tag % 100) as usize);
    match kind {
        1 => {
            if let Some(&e) = PrivateSearchEngine::all().get(idx) {
                cfg.privacy.search_engine = e;
            }
        }
        2 => {
            cfg.appearance.theme = match idx {
                1 => ThemeMode::Dark,
                2 => ThemeMode::System,
                _ => ThemeMode::Light,
            }
        }
        3 => {
            cfg.appearance.top_bar_density = match idx {
                0 => TopBarDensity::Compact,
                2 => TopBarDensity::Minimal,
                _ => TopBarDensity::Comfortable,
            }
        }
        4 => {
            if let Some((_, hex)) = ACCENTS.get(idx) {
                cfg.appearance.accent_hex = hex.to_string();
            }
        }
        5 => {
            if let Some(c) = clis.get(idx) {
                cfg.ai.preferred_cli = c.id.clone();
            }
        }
        _ => {}
    }
}
