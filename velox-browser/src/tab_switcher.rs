//! Ctrl+Tab switcher: a floating Liquid Glass panel of tab "window" cards, ordered exactly like
//! the tab bar (groups and their tabs in place). A highlight glides between cards.

use crate::anim;
use crate::group_editor::hex_color;
use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::{msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAnimatablePropertyContainer, NSButton, NSImage, NSTextField, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSCopying, NSString};

/// Everything the switcher needs to draw one card.
pub struct CardInfo {
    pub tab_id: String,
    pub title: String,
    pub favicon: Option<Retained<NSImage>>,
    pub thumb: Option<Retained<NSImage>>,
    pub sleeping: bool,
    /// (name, hex color, lucide icon) when the tab is in a group
    pub group: Option<(String, String, String)>,
}

struct Card {
    frame: CGRect,
    thumb_view: Retained<NSView>,
}

pub struct TabSwitcher {
    scrim: Retained<NSView>,
    pub panel: Retained<NSView>,
    content: Retained<NSView>,
    highlight: Retained<NSView>,
    cards: Vec<Card>,
    pub tab_ids: Vec<String>,
    pub selected: usize,
}

const PAD: CGFloat = 22.0;
const GAP: CGFloat = 18.0;
const TITLE_H: CGFloat = 30.0;

impl TabSwitcher {
    pub fn open(
        mtm: MainThreadMarker,
        host: &NSView,
        cards_info: Vec<CardInfo>,
        selected: usize,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
    ) -> Self {
        let host_b = host.bounds();
        let n = cards_info.len().max(1);
        let max_w = (host_b.size.width - 120.0).max(320.0);
        let max_h = (host_b.size.height - 140.0).max(240.0);

        // Pick the largest card width that fits all cards in the available area.
        let mut card_w: CGFloat = 224.0;
        let (mut per_row, mut rows);
        loop {
            per_row = (((max_w - 2.0 * PAD + GAP) / (card_w + GAP)).floor() as usize).clamp(1, n);
            rows = n.div_ceil(per_row);
            let h = rows as CGFloat * (card_w * 0.625 + TITLE_H + GAP) - GAP + 2.0 * PAD;
            if h <= max_h || card_w <= 132.0 {
                break;
            }
            card_w -= 12.0;
        }
        let thumb_h = (card_w * 0.625).round();
        let card_h = thumb_h + TITLE_H;
        let panel_w = per_row as CGFloat * (card_w + GAP) - GAP + 2.0 * PAD;
        let panel_h = rows as CGFloat * (card_h + GAP) - GAP + 2.0 * PAD;
        let panel_frame = CGRect::new(
            CGPoint::new(
                ((host_b.size.width - panel_w) / 2.0).round(),
                ((host_b.size.height - panel_h) / 2.0 + 20.0).round(),
            ),
            CGSize::new(panel_w, panel_h),
        );

        let panel = theme::glass_panel(mtm, panel_frame, 26.0);
        let content = NSView::initWithFrame(
            NSView::alloc(mtm),
            CGRect::new(CGPoint::new(0.0, 0.0), panel_frame.size),
        );
        theme::glass_set_content(&panel, &content);
        if let Some(layer) = panel.layer() {
            layer.setShadowOpacity(0.18);
            layer.setShadowRadius(30.0);
        }

        let highlight = NSView::initWithFrame(NSView::alloc(mtm), CGRect::ZERO);
        let accent_soft = palette.accent.colorWithAlphaComponent(if palette.is_dark { 0.28 } else { 0.14 });
        theme::style_view_layer(&highlight, Some(&accent_soft), Some((&palette.accent, 2.0)), 16.0);
        content.addSubview(&highlight);

        let mut cards = Vec::new();
        let mut tab_ids = Vec::new();
        for (i, info) in cards_info.iter().enumerate() {
            let (row, col) = (i / per_row, i % per_row);
            let x = PAD + col as CGFloat * (card_w + GAP);
            let y = panel_h - PAD - (row as CGFloat + 1.0) * card_h - row as CGFloat * GAP;
            let frame = CGRect::new(CGPoint::new(x, y), CGSize::new(card_w, card_h));

            // Thumbnail ("window")
            let thumb_view = NSView::initWithFrame(
                NSView::alloc(mtm),
                CGRect::new(CGPoint::new(x, y + TITLE_H), CGSize::new(card_w, thumb_h)),
            );
            let border = match &info.group {
                Some((_, hex, _)) => hex_color(hex, 0.85),
                None => palette.divider.clone(),
            };
            theme::style_view_layer(
                &thumb_view,
                Some(&palette.elevated_bg),
                Some((&border, if info.group.is_some() { 1.5 } else { 1.0 })),
                10.0,
            );
            if let Some(layer) = thumb_view.layer() {
                if let Some(img) = &info.thumb {
                    unsafe {
                        let _: () = msg_send![&*layer, setContents: &**img];
                        let _: () = msg_send![&*layer, setContentsGravity: &*NSString::from_str("resizeAspectFill")];
                    }
                }
            }
            if info.thumb.is_none() {
                // Sleeping / never rendered: big favicon on a calm surface
                let ph = NSButton::initWithFrame(
                    NSButton::alloc(mtm),
                    CGRect::new(
                        CGPoint::new((card_w - 40.0) / 2.0, (thumb_h - 40.0) / 2.0),
                        CGSize::new(40.0, 40.0),
                    ),
                );
                ph.setBordered(false);
                ph.setTitle(&NSString::from_str(""));
                let img = info.favicon.clone().or_else(|| icons::icon("globe", 28.0));
                if let Some(img) = img {
                    let big = img.copy();
                    big.setSize(CGSize::new(32.0, 32.0));
                    ph.setImage(Some(&big));
                }
                ph.setContentTintColor(Some(&palette.text_tertiary));
                ph.setEnabled(false);
                thumb_view.addSubview(&ph);
                theme::style_view_layer(
                    &thumb_view,
                    Some(&palette.muted_bg),
                    Some((&border, if info.group.is_some() { 1.5 } else { 1.0 })),
                    10.0,
                );
            }
            if info.sleeping {
                thumb_view.setAlphaValue(0.7);
            }
            content.addSubview(&thumb_view);

            // Group pill on the thumbnail
            if let Some((name, hex, icon)) = &info.group {
                let color = hex_color(hex, 1.0);
                let pill_w = (name.chars().count() as CGFloat * 6.6 + 34.0).min(card_w - 16.0);
                let pill = NSButton::initWithFrame(
                    NSButton::alloc(mtm),
                    CGRect::new(CGPoint::new(8.0, thumb_h - 30.0), CGSize::new(pill_w, 22.0)),
                );
                pill.setBordered(false);
                pill.setTitle(&NSString::from_str(name));
                pill.setFont(Some(&theme::font_semibold(11.0)));
                pill.setImage(icons::icon(icon, 12.0).as_deref());
                pill.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
                pill.setImageHugsTitle(true);
                pill.setContentTintColor(Some(&color));
                pill.setAttributedTitle(&crate::app::colored_title(name, &color, &theme::font_semibold(11.0)));
                let bg = palette.elevated_bg.colorWithAlphaComponent(0.92);
                theme::style_view_layer(&pill, Some(&bg), None, 7.0);
                thumb_view.addSubview(&pill);
            }

            // Title row: favicon + title
            let title = NSTextField::labelWithString(&NSString::from_str(&info.title), mtm);
            title.setFont(Some(&theme::font_medium(12.0)));
            title.setTextColor(Some(&palette.text_primary));
            title.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
            title.setFrame(CGRect::new(CGPoint::new(x + 24.0, y + 6.0), CGSize::new(card_w - 26.0, 17.0)));
            content.addSubview(&title);
            let fav = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                CGRect::new(CGPoint::new(x + 2.0, y + 6.0), CGSize::new(16.0, 16.0)),
            );
            fav.setBordered(false);
            fav.setTitle(&NSString::from_str(""));
            match &info.favicon {
                Some(img) => fav.setImage(Some(img)),
                None => {
                    fav.setImage(icons::icon("globe", 14.0).as_deref());
                    fav.setContentTintColor(Some(&palette.text_tertiary));
                }
            }
            fav.setEnabled(false);
            content.addSubview(&fav);

            // Invisible click target over the whole card
            let hit = NSButton::initWithFrame(NSButton::alloc(mtm), frame);
            hit.setBordered(false);
            hit.setTitle(&NSString::from_str(""));
            hit.setTransparent(true);
            hit.setTag(i as isize);
            unsafe {
                hit.setTarget(Some(target));
                hit.setAction(Some(sel!(onSwitcherPick:)));
            }
            content.addSubview(&hit);

            cards.push(Card { frame, thumb_view });
            tab_ids.push(info.tab_id.clone());
        }

        // Soft dim behind the glass so cards stay legible over any page
        let scrim = NSView::initWithFrame(NSView::alloc(mtm), host_b);
        let dim = objc2_app_kit::NSColor::blackColor().colorWithAlphaComponent(if palette.is_dark { 0.35 } else { 0.16 });
        theme::style_view_layer(&scrim, Some(&dim), None, 0.0);
        host.addSubview(&scrim);
        scrim.setAlphaValue(0.0);
        {
            let s2 = scrim.clone();
            anim::animate(0.2, move || s2.animator().setAlphaValue(1.0), None);
        }
        host.addSubview(&panel);
        let me = Self {
            scrim,
            panel,
            content,
            highlight,
            cards,
            tab_ids,
            selected: selected.min(n - 1),
        };
        me.highlight.setFrame(me.highlight_frame(me.selected));
        anim::pop_in(&me.panel, 0.94, 0.24);
        me
    }

    fn highlight_frame(&self, idx: usize) -> CGRect {
        let f = self.cards.get(idx).map(|c| c.frame).unwrap_or(CGRect::ZERO);
        CGRect::new(
            CGPoint::new(f.origin.x - 7.0, f.origin.y - 5.0),
            CGSize::new(f.size.width + 14.0, f.size.height + 12.0),
        )
    }

    /// Move the selection by `delta` (wrapping) with a gliding highlight.
    pub fn step(&mut self, delta: isize) {
        if self.cards.is_empty() {
            return;
        }
        let n = self.cards.len() as isize;
        self.selected = ((self.selected as isize + delta).rem_euclid(n)) as usize;
        self.select(self.selected);
    }

    pub fn select(&mut self, idx: usize) {
        self.selected = idx.min(self.cards.len().saturating_sub(1));
        let target = self.highlight_frame(self.selected);
        let h = self.highlight.clone();
        anim::animate(0.16, move || h.animator().setFrame(target), None);
    }

    pub fn selected_tab_id(&self) -> Option<String> {
        self.tab_ids.get(self.selected).cloned()
    }

    /// Swap in a fresh snapshot for a card once WebKit delivers it.
    pub fn update_thumb(&self, tab_id: &str, img: &NSImage) {
        if let Some(i) = self.tab_ids.iter().position(|t| t == tab_id) {
            if let Some(layer) = self.cards[i].thumb_view.layer() {
                for sv in self.cards[i].thumb_view.subviews().to_vec() {
                    if sv.downcast_ref::<NSButton>().is_some_and(|b| !b.isEnabled()) {
                        sv.removeFromSuperview();
                    }
                }
                unsafe {
                    let _: () = msg_send![&*layer, setContents: img];
                    let _: () = msg_send![&*layer, setContentsGravity: &*NSString::from_str("resizeAspectFill")];
                }
            }
        }
    }

    pub fn dismiss(self) {
        let panel = self.panel.clone();
        let scrim = self.scrim.clone();
        let _keep = self.content;
        anim::fade_out(&self.scrim, 0.16, move || scrim.removeFromSuperview());
        anim::fade_out(&self.panel, 0.14, move || panel.removeFromSuperview());
    }
}
