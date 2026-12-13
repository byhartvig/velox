//! Right-side dock: a slim Liquid Glass capsule (no background column) with app icons.
//! First app is the native "AI usage" view; the rest are user-added web apps shown in the
//! side panel slot.

use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::{sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAccessibility, NSButton, NSImage, NSScrollView, NSScrollerStyle, NSTextField, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use velox_core::ai_usage::ProviderUsage;

pub const DOCK_WIDTH: CGFloat = 40.0;
pub const APP_WIDTH: CGFloat = 420.0;
pub const T3_LAUNCHER_TAG: isize = 3;
const ITEM: CGFloat = 30.0;
const GAP: CGFloat = 6.0;

static CLAUDE_SVG: &str = include_str!("../assets/brands/claude.svg");
static GEMINI_SVG: &str = include_str!("../assets/brands/gemini.svg");
static OPENAI_SVG: &str = include_str!("../assets/brands/openai.svg");

/// Brand logo markup for HTML pages (Claude, Gemini, ChatGPT by usage index), sized by CSS.
/// OpenAI's monochrome mark follows the text colour.
pub fn brand_svg(index: usize) -> String {
    let svg = match index { 0 => CLAUDE_SVG, 1 => GEMINI_SVG, _ => OPENAI_SVG };
    svg.replace(r#" width="48" height="48""#, "").replace(r##"fill="#000""##, r#"fill="currentColor""#)
}

/// Full-color brand logo (not a template image).
pub fn brand_logo(name: &str, size: CGFloat) -> Option<Retained<NSImage>> {
    let svg = match name {
        "claude" => CLAUDE_SVG,
        "gemini" => GEMINI_SVG,
        "openai" => OPENAI_SVG,
        _ => return None,
    };
    let data = objc2_foundation::NSData::with_bytes(svg.as_bytes());
    let img = NSImage::initWithData(<NSImage as objc2::AnyThread>::alloc(), &data)?;
    img.setSize(CGSize::new(size, size));
    // OpenAI's mark is monochrome: tint it like text so it works in light and dark
    img.setTemplate(name == "openai");
    Some(img)
}

objc2::define_class!(
    /// Dock button that reports hover (for the usage tooltip).
    #[unsafe(super(NSButton, objc2_app_kit::NSControl, NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxDockButton"]
    pub struct DockButton;

    impl DockButton {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _e: &objc2_app_kit::NSEvent) {
            if self.tag() >= 10_000 {
                if let Some(layer) = self.layer() { crate::avatars::tilt(&layer); }
            }
            crate::app::on_dock_hover(self.tag(), true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &objc2_app_kit::NSEvent) {
            crate::app::on_dock_hover(self.tag(), false);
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
                    O::MouseEnteredAndExited | O::ActiveAlways | O::InVisibleRect,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }
    }
);

pub struct Dock {
    pub panel: Retained<NSView>,
    scroll: Retained<NSScrollView>,
    content: Retained<NSView>,
    views: Vec<Retained<NSView>>,
    anchors: Vec<(isize, CGRect)>,
    pub moods: std::collections::HashMap<isize, crate::avatars::Mood>,
    pub launcher_button: Option<Retained<DockButton>>,
}

/// One dock entry. Tags: 0 Claude, 1 Gemini, 100+i web app i, -1 add.
pub struct DockItem {
    pub tag: isize,
    pub title: String,
    pub icon: &'static str,
    pub image: Option<Retained<NSImage>>,
    pub active: bool,
    /// Share of the AI limit used (0…1), drawn as a ring in the brand colors
    pub ring: Option<f64>,
    pub avatar: Option<(&'static crate::avatars::Avatar, crate::avatars::Mood)>,
}

pub struct RingIvars {
    left: std::cell::Cell<f64>,
    /// Gradient stops (sRGB 0…1); one stop = solid color
    stops: std::cell::RefCell<Vec<(f64, f64, f64)>>,
}

objc2::define_class!(
    /// Thin usage ring around a dock logo: faint full track + "used" arc clockwise from 12 o'clock.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxUsageRing"]
    #[ivars = RingIvars]
    pub struct UsageRing;

    impl UsageRing {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _p: CGPoint) -> *mut NSView {
            std::ptr::null_mut() // clicks and hover go to the button underneath
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: CGRect) {
            use objc2_app_kit::{NSBezierPath, NSColor, NSLineCapStyle};
            let b = self.bounds();
            let c = CGPoint::new(b.size.width / 2.0, b.size.height / 2.0);
            let lw: CGFloat = 2.0;
            let r = b.size.width.min(b.size.height) / 2.0 - lw / 2.0 - 0.5;
            let stops = self.ivars().stops.borrow().clone();
            let color_at = |t: f64| -> Retained<NSColor> {
                if stops.len() < 2 {
                    let (r, g, b) = stops.first().copied().unwrap_or((0.5, 0.5, 0.5));
                    return NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0);
                }
                let seg = (t.clamp(0.0, 1.0) * (stops.len() - 1) as f64).min((stops.len() - 1) as f64 - 1e-9);
                let i = seg.floor() as usize;
                let f = seg - i as f64;
                let (a, z) = (stops[i], stops[i + 1]);
                NSColor::colorWithSRGBRed_green_blue_alpha(a.0 + (z.0 - a.0) * f, a.1 + (z.1 - a.1) * f, a.2 + (z.2 - a.2) * f, 1.0)
            };
            // Track
            let track = NSBezierPath::bezierPath();
            track.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle(c, r, 0.0, 360.0);
            track.setLineWidth(lw);
            color_at(0.5).colorWithAlphaComponent(0.18).setStroke();
            track.stroke();
            // Used arc, clockwise from the top, colored along the brand gradient
            let left = self.ivars().left.get().clamp(0.0, 1.0);
            if left <= 0.0 {
                return;
            }
            let sweep: f64 = 360.0 * left;
            let n = if stops.len() < 2 { 1 } else { ((sweep / 6.0).ceil() as usize).max(1) };
            for k in 0..n {
                let a0 = 90.0 - sweep * k as f64 / n as f64;
                // Overlap inner segments a touch so the gradient reads as one continuous stroke
                let a1 = 90.0 - sweep * (k + 1) as f64 / n as f64 - if k + 1 < n { 1.5 } else { 0.0 };
                let p = NSBezierPath::bezierPath();
                p.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(c, r, a0, a1, true);
                p.setLineWidth(lw);
                p.setLineCapStyle(if n == 1 || k == 0 || k == n - 1 { NSLineCapStyle::Round } else { NSLineCapStyle::Butt });
                color_at((k as f64 + 0.5) / n as f64).setStroke();
                p.stroke();
            }
        }
    }
);

impl UsageRing {
    pub fn new(mtm: MainThreadMarker, frame: CGRect, left: f64, stops: Vec<(f64, f64, f64)>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RingIvars { left: std::cell::Cell::new(left), stops: std::cell::RefCell::new(stops) });
        unsafe { objc2::msg_send![super(this), initWithFrame: frame] }
    }
}

fn hex3(h: &str) -> (f64, f64, f64) {
    let v = u32::from_str_radix(h.trim_start_matches('#'), 16).unwrap_or(0x888888);
    (((v >> 16) & 255) as f64 / 255.0, ((v >> 8) & 255) as f64 / 255.0, (v & 255) as f64 / 255.0)
}

/// Brand colors for the ring: Claude coral, Gemini's blue → violet → rose gradient,
/// OpenAI's black (white in dark mode).
pub fn ring_stops(tag: isize, dark: bool) -> Vec<(f64, f64, f64)> {
    match tag {
        0 => vec![hex3("#D97757")],
        2 => vec![if dark { hex3("#ECECEC") } else { hex3("#0D0D0D") }],
        _ => vec![hex3("#1C7DFF"), hex3("#9168C0"), hex3("#D96570")],
    }
}

/// Dock tags of the AI usage items: 0 Claude, 1 Gemini, 2 ChatGPT / Codex.
pub const AI_TAGS: [isize; 3] = [0, 1, 2];

/// Share used of the tighter limit (5 hours or week), if known — the ring fills as you use.
pub fn usage_used(u: Option<&ProviderUsage>) -> Option<f64> {
    let u = u?;
    u.windows
        .iter()
        .filter(|w| w.label == "5 hours" || w.label == "Week")
        .map(|w| w.used_pct.clamp(0.0, 100.0) / 100.0)
        .reduce(f64::max)
}

impl Dock {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let panel = theme::glass_panel(mtm, CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(DOCK_WIDTH, 120.0)), DOCK_WIDTH / 2.0);
        if let Some(l) = panel.layer() {
            l.setShadowOpacity(0.0);
        }
        let content = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(DOCK_WIDTH, 120.0)));
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), content.frame());
        scroll.setDrawsBackground(false);
        scroll.contentView().setDrawsBackground(false);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&content));
        theme::glass_set_content(&panel, &scroll);
        Self { panel, scroll, content, views: Vec::new(), anchors: Vec::new(), moods: Default::default(), launcher_button: None }
    }

    /// Height for the AI pair + separator + apps + "+".
    pub fn height_for(n_apps: usize) -> CGFloat {
        let items = AI_TAGS.len() + n_apps + 1;
        items as CGFloat * (ITEM + GAP) - GAP + 12.0 + 14.0
    }

    pub fn rebuild(&mut self, mtm: MainThreadMarker, items: &[DockItem], palette: &ThemePalette, target: &objc2::runtime::AnyObject, frame: CGRect) {
        let visible = self.scroll.documentVisibleRect();
        let old_distance_from_top = (self.content.bounds().size.height
            - visible.origin.y - visible.size.height).max(0.0);
        let full_height = Self::height_for(items.len().saturating_sub(AI_TAGS.len() + 1));
        self.panel.setFrame(frame);
        self.scroll.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), frame.size));
        let content_height = full_height.max(frame.size.height);
        self.content.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(frame.size.width, content_height)));
        self.scroll.setHasVerticalScroller(full_height > frame.size.height);
        for v in self.views.drain(..) {
            v.removeFromSuperview();
        }
        self.anchors.clear();
        let previous = std::mem::take(&mut self.moods);
        if let Some(launcher) = &self.launcher_button {
            launcher.setHidden(!items.iter().any(|i| i.tag == T3_LAUNCHER_TAG));
        }
        let mut y = content_height - 6.0 - ITEM;
        for (n, it) in items.iter().enumerate() {
            // Quiet divider between the AI pair and the apps
            if n == AI_TAGS.len() {
                let d = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new((DOCK_WIDTH - 14.0) / 2.0, y + ITEM - 4.0), CGSize::new(14.0, 1.0)));
                theme::style_view_layer(&d, Some(&palette.divider), None, 0.5);
                self.content.addSubview(&d);
                self.views.push(d);
                y -= 14.0;
            }
            let frame = CGRect::new(CGPoint::new((DOCK_WIDTH - ITEM) / 2.0, y), CGSize::new(ITEM, ITEM));
            let is_launcher = it.tag == T3_LAUNCHER_TAG;
            let b: Retained<DockButton> = if let Some(button) = self.launcher_button.as_ref().filter(|_| is_launcher) {
                button.setFrame(frame);
                button.clone()
            } else {
                unsafe { objc2::msg_send![DockButton::alloc(mtm), initWithFrame: frame] }
            };
            b.setBordered(false);
            b.setTitle(&NSString::from_str(""));
            b.setTag(it.tag);
            match &it.image {
                Some(img) => {
                    b.setImage(Some(img));
                    if img.isTemplate() {
                        b.setContentTintColor(Some(&palette.text_primary));
                    }
                }
                None => {
                    b.setImage(icons::icon(it.icon, it.tag.eq(&-1).then_some(14.0).unwrap_or(16.0)).as_deref());
                    b.setContentTintColor(Some(if it.active { &palette.text_primary } else { &palette.text_tertiary }));
                }
            }
            if it.active {
                theme::style_view_layer(&b, Some(&palette.muted_bg), None, ITEM / 2.0);
            }
            if it.tag < 0 || it.tag >= 100 || is_launcher {
                b.setToolTip(Some(&NSString::from_str(&it.title)));
            }
            unsafe {
                b.setTarget(Some(target));
                b.setAction(Some(sel!(onDockItem:)));
                if it.tag >= 100 {
                    let menu = objc2_app_kit::NSMenu::new(mtm);
                    // Pinned T3 chats use tags from 10 000; web apps from 100.
                    let pinned = it.tag >= 10_000;
                    let item = objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
                        objc2_app_kit::NSMenuItem::alloc(mtm),
                        &NSString::from_str(if pinned { "Unpin chat" } else { "Remove from dock" }),
                        Some(if pinned { sel!(onDockUnpin:) } else { sel!(onDockRemove:) }),
                        &NSString::from_str(""),
                    );
                    item.setTag(if pinned { it.tag } else { it.tag - 100 });
                    item.setTarget(Some(target));
                    if let Some((current, _)) = it.avatar {
                        let choices = objc2_app_kit::NSMenu::new(mtm);
                        for (i, avatar) in crate::avatars::ALL.iter().enumerate() {
                            let entry = objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
                                objc2_app_kit::NSMenuItem::alloc(mtm), &NSString::from_str(avatar.name),
                                Some(sel!(onDockPinStyle:)), &NSString::from_str(""),
                            );
                            entry.setTag(it.tag * 100 + i as isize);
                            entry.setTarget(Some(target));
                            entry.setImage(avatar.image(20).as_deref());
                            if avatar.key == current.key {
                                entry.setState(objc2_app_kit::NSControlStateValueOn);
                            }
                            choices.addItem(&entry);
                        }
                        let parent = objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
                            objc2_app_kit::NSMenuItem::alloc(mtm), &NSString::from_str("Change avatar"),
                            None, &NSString::from_str(""),
                        );
                        parent.setSubmenu(Some(&choices));
                        menu.addItem(&parent);
                        menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
                    }
                    menu.addItem(&item);
                    b.setMenu(Some(&menu));
                }
            }
            // White on hover for plain icons; pins and brand logos keep their colours.
            if it.image.is_some() {
                crate::hover::attach_cursor(&b);
            } else {
                crate::hover::attach(&b);
            }
            let f = b.frame();
            if let Some(left) = it.ring {
                let ring = UsageRing::new(mtm, f, left, ring_stops(it.tag, palette.is_dark));
                b.setImage(it.image.as_ref().map(|i| { i.setSize(CGSize::new(16.0, 16.0)); i }).map(|i| &**i));
                let rv: Retained<NSView> = ring.into_super();
                self.content.addSubview(&rv);
                self.views.push(rv);
            }
            self.anchors.push((it.tag, f));
            if is_launcher {
                if self.launcher_button.is_none() {
                    b.setAccessibilityLabel(Some(&NSString::from_str("T3 Code")));
                    self.content.addSubview(&b);
                    self.launcher_button = Some(b);
                }
            } else {
                let v: Retained<NSView> = b.into_super().into_super().into_super();
                self.content.addSubview(&v);
                if let Some((avatar, mood)) = it.avatar {
                    self.moods.insert(it.tag, mood);
                    v.setWantsLayer(true);
                    let changed = previous.get(&it.tag).is_some_and(|old| *old != mood);
                    avatar.attach(&v, mood, it.tag, changed);
                }
                self.views.push(v);
            }
            y -= ITEM + GAP;
        }
        let clip = self.scroll.contentView();
        let y = (content_height - clip.bounds().size.height - old_distance_from_top).max(0.0);
        clip.scrollToPoint(CGPoint::new(0.0, y));
        self.scroll.reflectScrolledClipView(&clip);
    }

    pub fn anchor(&self, tag: isize, root: &NSView) -> Option<CGRect> {
        let (_, frame) = self.anchors.iter().find(|(item_tag, _)| *item_tag == tag)?;
        Some(self.content.convertRect_toView(*frame, Some(root)))
    }
}

// ---- Usage tooltip --------------------------------------------------------------------------

/// Small floating card next to the dock: brand, then "5 hours" and "Week" with % left and resets.
pub struct UsageTip {
    pub view: Retained<NSView>,
    pub tag: isize,
}

impl UsageTip {
    pub fn show(mtm: MainThreadMarker, host: &NSView, anchor: CGRect, tag: isize, usage: Option<&ProviderUsage>, palette: &ThemePalette) -> Self {
        let w: CGFloat = 228.0;
        let (name, color) = match tag {
            0 => ("Claude", crate::group_editor::hex_color("#D97757", 1.0)),
            2 => ("ChatGPT", palette.text_primary.clone()),
            _ => ("Gemini", crate::group_editor::hex_color("#5B7FE8", 1.0)),
        };
        let rows: Vec<(String, f64, Option<String>)> = usage
            .map(|u| u.windows.iter().filter(|w| w.label == "5 hours" || w.label == "Week").map(|w| (w.label.clone(), w.used_pct, w.resets_at.clone())).collect())
            .unwrap_or_default();
        let msg = match usage {
            None => Some("Checking…".to_string()),
            Some(u) if u.windows.is_empty() => Some(u.error.clone().unwrap_or_else(|| "No usage data".into())),
            _ => None,
        };
        let h: CGFloat = 46.0 + if msg.is_some() { 26.0 } else { rows.len() as CGFloat * 50.0 } + 6.0;
        let frame = CGRect::new(
            CGPoint::new(anchor.origin.x - w - 10.0, (anchor.origin.y + anchor.size.height / 2.0 - h / 2.0).max(8.0)),
            CGSize::new(w, h),
        );
        let card = NSView::initWithFrame(NSView::alloc(mtm), frame);
        theme::style_view_layer(&card, Some(&palette.elevated_bg.colorWithAlphaComponent(0.96)), None, 14.0);
        if let Some(l) = card.layer() {
            l.setMasksToBounds(false);
            l.setShadowOpacity(if palette.is_dark { 0.4 } else { 0.12 });
            l.setShadowRadius(18.0);
            l.setShadowOffset(CGSize::new(0.0, -4.0));
        }
        let pad = 14.0;
        let mut y = h - 32.0;
        let logo = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(pad - 2.0, y - 1.0), CGSize::new(20.0, 20.0)));
        logo.setBordered(false);
        logo.setTitle(&NSString::from_str(""));
        logo.setImage(brand_logo(match tag { 0 => "claude", 2 => "openai", _ => "gemini" }, 16.0).as_deref());
        logo.setContentTintColor(Some(&palette.text_primary));
        card.addSubview(&logo);
        let title = label(mtm, name, theme::font_semibold(13.5), &palette.text_primary);
        title.setFrame(CGRect::new(CGPoint::new(pad + 22.0, y), CGSize::new(120.0, 18.0)));
        card.addSubview(&title);
        if let Some(m) = msg {
            y -= 26.0;
            let l = label(mtm, &m, theme::font_regular(12.0), &palette.text_secondary);
            l.setFrame(CGRect::new(CGPoint::new(pad, y), CGSize::new(w - 2.0 * pad, 16.0)));
            card.addSubview(&l);
        }
        for (label_text, used, reset) in rows {
            y -= 24.0;
            let l = label(mtm, &label_text, theme::font_regular(12.5), &palette.text_secondary);
            l.setFrame(CGRect::new(CGPoint::new(pad, y), CGSize::new(100.0, 16.0)));
            card.addSubview(&l);
            let pct = label(mtm, &format!("{used:.0}% used"), theme::font_mono_digits(12.5), &palette.text_primary);
            pct.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            pct.setFrame(CGRect::new(CGPoint::new(w - pad - 100.0, y), CGSize::new(100.0, 16.0)));
            card.addSubview(&pct);
            y -= 9.0;
            let track = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(pad, y), CGSize::new(w - 2.0 * pad, 3.0)));
            theme::style_view_layer(&track, Some(&palette.muted_bg), None, 1.5);
            card.addSubview(&track);
            let fill = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(pad, y), CGSize::new(((w - 2.0 * pad) * used / 100.0).max(2.0), 3.0)));
            let fc = if used > 85.0 { objc2_app_kit::NSColor::systemOrangeColor() } else { color.clone() };
            theme::style_view_layer(&fill, Some(&fc), None, 1.5);
            card.addSubview(&fill);
            y -= 17.0;
            if let Some(r) = reset.as_deref().and_then(reset_text) {
                let rl = label(mtm, &r, theme::font_regular(11.0), &palette.text_tertiary);
                rl.setFrame(CGRect::new(CGPoint::new(pad, y), CGSize::new(w - 2.0 * pad, 14.0)));
                card.addSubview(&rl);
            }
        }
        host.addSubview(&card);
        crate::anim::pop_in(&card, 0.96, 0.16);
        Self { view: card, tag }
    }

    pub fn hide(self) {
        let v = self.view.clone();
        crate::anim::fade_out(&self.view, 0.12, move || v.removeFromSuperview());
    }
}

// ---- AI usage panel ----------------------------------------------------------------------------

fn label(mtm: MainThreadMarker, text: &str, font: Retained<objc2_app_kit::NSFont>, color: &objc2_app_kit::NSColor) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&font));
    l.setTextColor(Some(color));
    l.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
    l
}

/// "Resets 23:10" today, else "Resets Fri 03:59"
fn reset_text(iso: &str) -> Option<String> {
    let t = chrono::DateTime::parse_from_rfc3339(iso).ok()?.with_timezone(&chrono::Local);
    let now = chrono::Local::now();
    Some(if t.date_naive() == now.date_naive() {
        format!("Resets {}", t.format("%H:%M"))
    } else {
        format!("Resets {}", t.format("%a %H:%M"))
    })
}

// ---- Web app panel -----------------------------------------------------------------------------

/// Keeps a pill button's Lucide chevron image view at its right edge.
fn place_chevron(button: &NSButton) {
    let size = button.bounds().size;
    for v in button.subviews().iter() {
        if objc2_foundation::NSObjectProtocol::isKindOfClass(&**v, <objc2_app_kit::NSImageView as objc2::ClassType>::class()) {
            v.setFrame(CGRect::new(CGPoint::new(size.width - 21.0, (size.height - 17.0) / 2.0), CGSize::new(17.0, 17.0)));
        }
    }
}

pub struct AppPanel {
    pub root: Retained<NSView>,
    pub web_view: Retained<objc2_web_kit::WKWebView>,
    title: Option<Retained<NSTextField>>,
    buttons: Vec<Retained<NSButton>>,
    /// T3 panels: the project branch selector pill at the top left.
    branch: Option<Retained<NSButton>>,
}

impl AppPanel {
    pub fn new(mtm: MainThreadMarker, name: &str, web_view: Retained<objc2_web_kit::WKWebView>, height: CGFloat, palette: &ThemePalette, target: &objc2::runtime::AnyObject) -> Self {
        Self::build(mtm, web_view, height, Some((name, palette, target)), true)
    }

    pub fn headerless(mtm: MainThreadMarker, web_view: Retained<objc2_web_kit::WKWebView>, height: CGFloat) -> Self {
        Self::build(mtm, web_view, height, None, false)
    }

    /// T3 chat: branch selector, thread title, Changes and Close. The web view has no
    /// frame of its own so the chat sits directly on the glass.
    pub fn t3(mtm: MainThreadMarker, name: &str, web_view: Retained<objc2_web_kit::WKWebView>, height: CGFloat, palette: &ThemePalette, target: &objc2::runtime::AnyObject) -> Self {
        let mut me = Self::build(mtm, web_view, height, Some((name, palette, target)), false);
        if let Some(title) = &me.title {
            title.setFont(Some(&theme::font_regular(12.5)));
            title.setTextColor(Some(&palette.text_secondary));
        }
        let pin = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
        pin.setBordered(false);
        pin.setTitle(&NSString::from_str(""));
        pin.setImage(icons::icon("pin", 13.0).as_deref());
        pin.setContentTintColor(Some(&palette.text_tertiary));
        pin.setToolTip(Some(&NSString::from_str("Pin this chat to the dock")));
        unsafe {
            pin.setTarget(Some(target));
            pin.setAction(Some(sel!(onT3PinToDock:)));
        }
        me.root.addSubview(&pin);
        crate::hover::attach(&pin);
        me.buttons.insert(0, pin);
        let changes = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
        changes.setBordered(false);
        changes.setTitle(&NSString::from_str(""));
        changes.setImage(icons::icon("git-compare", 13.0).as_deref());
        changes.setContentTintColor(Some(&palette.text_tertiary));
        changes.setToolTip(Some(&NSString::from_str("Changes")));
        unsafe {
            changes.setTarget(Some(target));
            changes.setAction(Some(sel!(onChanges:)));
        }
        me.root.addSubview(&changes);
        crate::hover::attach(&changes);
        me.buttons.insert(0, changes);
        let browser = NSButton::initWithFrame(NSButton::alloc(mtm),CGRect::ZERO);
        browser.setBordered(false);
        browser.setToolTip(Some(&NSString::from_str("Choose browser tab (#)")));
        browser.setImage(icons::icon("globe",17.).as_deref());
        browser.setContentTintColor(Some(&palette.text_secondary));
        unsafe {browser.setTarget(Some(target));browser.setAction(Some(sel!(onChatBrowser:)));}
        me.root.addSubview(&browser);
        crate::hover::attach(&browser);
        me.buttons.insert(0,browser);
        let pill = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
        pill.setBordered(false);
        pill.setImage(icons::icon("git-branch", 17.0).as_deref());
        pill.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeft);
        pill.setImageHugsTitle(true);
        pill.setFont(Some(&theme::font_semibold(12.5)));
        pill.setContentTintColor(Some(&palette.text_primary));
        pill.setToolTip(Some(&NSString::from_str("Switch branch")));
        pill.setWantsLayer(true);

        unsafe {
            pill.setTarget(Some(target));
            pill.setAction(Some(sel!(onT3Branch:)));
        }
        me.root.addSubview(&pill);
        crate::hover::attach(&pill);
        me.branch = Some(pill);
        // No fill; 15 pt icons like the T3 composer's attach and mic buttons.
        for b in me.buttons.iter() {
            if let Some(name) = b.toolTip().map(|t| t.to_string()) {
                let icon = match name.as_str() {
                    "Pin this chat to the dock" => "pin",
                    "Changes" => "git-compare",
                    "Close" => "x",
                    _ => "",
                };
                if !icon.is_empty() {
                    // Lucide glyphs fill ~3/4 of their 24-unit box: 17 pt box ≈ 13 pt glyph.
                    b.setImage(icons::icon(icon, 17.0).as_deref());
                }
            }
        }
        me.web_view.layer().inspect(|l| l.setCornerRadius(0.0));
        me.layout(height);
        me
    }

    /// Updates the branch pill (T3 panels only).
    pub fn set_branch(&self, text: &str, palette: &ThemePalette) {
        if let Some(pill) = &self.branch {
            let attrs = objc2_foundation::NSDictionary::from_slices(
                &[unsafe { objc2_app_kit::NSFontAttributeName }, unsafe { objc2_app_kit::NSForegroundColorAttributeName }],
                &[&*theme::font_semibold(12.5) as &objc2::runtime::AnyObject, &*palette.text_primary as &objc2::runtime::AnyObject],
            );
            // Trailing room for the Lucide chevron (an image view at the right edge).
            let title = unsafe { objc2_foundation::NSAttributedString::new_with_attributes(&NSString::from_str(&format!(" {text}      ")), &attrs) };
            pill.setAttributedTitle(&title);
            let has_chevron = pill.subviews().iter().any(|v| objc2_foundation::NSObjectProtocol::isKindOfClass(&**v, <objc2_app_kit::NSImageView as objc2::ClassType>::class()));
            if !has_chevron {
                let chevron = objc2_app_kit::NSImageView::initWithFrame(objc2_app_kit::NSImageView::alloc(pill.mtm()), CGRect::ZERO);
                chevron.setImage(icons::icon("chevron-down", 17.0).as_deref());
                chevron.setContentTintColor(Some(&palette.text_tertiary));
                pill.addSubview(&chevron);
            }
            place_chevron(pill);
        }
    }

    pub fn branch_button(&self) -> Option<&NSButton> {
        self.branch.as_deref()
    }

    fn build(
        mtm: MainThreadMarker,
        web_view: Retained<objc2_web_kit::WKWebView>,
        height: CGFloat,
        header: Option<(&str, &ThemePalette, &objc2::runtime::AnyObject)>,
        open_in_tab: bool,
    ) -> Self {
        let root = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(APP_WIDTH, height)));
        let mut buttons = Vec::new();
        let title = header.map(|(name, palette, target)| {
            let title = label(mtm, name, theme::font_semibold(13.5), &palette.text_primary);
            root.addSubview(&title);
            for (icon, action, tip) in [("external-link", sel!(onDockAppOpenTab:), "Open in a tab"), ("x", sel!(onDockClose:), "Close")] {
                if !open_in_tab && icon == "external-link" {
                    continue;
                }
                let b = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::ZERO);
                b.setBordered(false);
                b.setTitle(&NSString::from_str(""));
                b.setImage(icons::icon(icon, 14.0).as_deref());
                b.setContentTintColor(Some(&palette.text_tertiary));
                b.setToolTip(Some(&NSString::from_str(tip)));
                unsafe {
                    b.setTarget(Some(target));
                    b.setAction(Some(action));
                }
                root.addSubview(&b);
                crate::hover::attach(&b);
                buttons.push(b);
            }
            title
        });
        web_view.setWantsLayer(true);
        if let Some(l) = web_view.layer() {
            l.setCornerRadius(10.0);
            l.setMasksToBounds(true);
        }
        root.addSubview(&web_view);
        let me = Self { root, web_view, title, buttons, branch: None };
        me.layout(height);
        me
    }

    pub fn layout(&self, height: CGFloat) {
        self.layout_size(CGSize::new(APP_WIDTH, height));
    }

    pub fn set_pin_state(&self, pinned:bool, palette:&ThemePalette) {
        if self.branch.is_none() {return}
        if let Some(button)=self.buttons.iter().find(|button|button.action()==Some(sel!(onT3PinToDock:))) {
            let label=NSString::from_str(if pinned {"Unpin this chat from the dock"}else{"Pin this chat to the dock"});
            button.setToolTip(Some(&label));
            button.setContentTintColor(Some(if pinned {&palette.accent}else{&palette.text_tertiary}));
            button.setImage(icons::icon(if pinned {"check"}else{"pin"},14.).as_deref());
        }
    }

    pub fn set_title(&self, name: &str) {
        if let Some(title) = &self.title {
            title.setStringValue(&NSString::from_str(name));
            title.setToolTip(Some(&NSString::from_str(name)));
        }
    }

    pub fn layout_size(&self, size: CGSize) {
        let (width, height) = (size.width, size.height);
        self.root.setFrameSize(size);
        // T3 header: 24 pt controls, the same size as the T3 composer's.
        let t3 = self.branch.is_some();
        // T3 header controls match the composer's 32 pt attach and mic buttons.
        let (size, step) = if t3 { (32.0, 32.0) } else { (28.0, 30.0) };
        let right = 16.0 + self.buttons.len() as CGFloat * step;
        let top_inset = if let Some(pill) = &self.branch {
            let fit = pill.fittingSize().width + 14.0;
            let pill_w = fit.clamp(84.0, (width * 0.55).max(84.0));
            pill.setFrame(CGRect::new(CGPoint::new(10.0, height - 39.0), CGSize::new(pill_w, size)));
            place_chevron(pill);
            if let Some(title) = &self.title {
                let x = 10.0 + pill_w + 8.0;
                title.setFrame(CGRect::new(CGPoint::new(x, height - 31.0), CGSize::new((width - x - right).max(0.0), 16.0)));
            }
            48.0
        } else if let Some(title) = &self.title {
            title.setFrame(CGRect::new(CGPoint::new(18.0, height - 32.0), CGSize::new(width - 100.0, 18.0)));
            44.0
        } else {
            6.0
        };
        for (i, button) in self.buttons.iter().rev().enumerate() {
            let y = if t3 { height - 39.0 } else { height - 36.0 };
            let x = if t3 { width - 8.0 - size - i as CGFloat * step } else { width - 36.0 - i as CGFloat * 30.0 };
            button.setFrame(CGRect::new(CGPoint::new(x, y), CGSize::new(size, size)));
        }
        if self.branch.is_some() {
            self.web_view.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width, height - top_inset)));
        } else {
            self.web_view.setFrame(CGRect::new(CGPoint::new(6.0, 6.0), CGSize::new(width - 12.0, height - 6.0 - top_inset)));
        }
    }
}
