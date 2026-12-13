//! Native popover for customizing a tab group: name, color and Lucide icon.

use crate::icons;
use crate::theme::{self, ThemePalette};
use objc2::rc::Retained;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSButton, NSColor, NSColorSpace, NSFocusRingType, NSPopover,
    NSPopoverBehavior, NSScrollView, NSSearchField, NSTextField, NSView, NSViewController,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSRectEdge, NSString};
use velox_core::storage::{TabGroupRecord, GROUP_COLORS};

const W: CGFloat = 296.0;
const H: CGFloat = 372.0;
const PAD: CGFloat = 16.0;
const COLS: usize = 8;
const CELL: CGFloat = 33.0;
const MAX_ICONS: usize = 320;

pub struct GroupEditor {
    pub group_id: String,
    pub popover: Retained<NSPopover>,
    preview: Retained<NSButton>,
    name_field: Retained<NSTextField>,
    search_field: Retained<NSSearchField>,
    custom_btn: Retained<NSButton>,
    palette_muted: Retained<NSColor>,
    swatches: Vec<Retained<NSButton>>,
    scroll: Retained<NSScrollView>,
    icon_buttons: Vec<Retained<NSButton>>,
    pub icon_names: Vec<&'static str>,
}

/// `#RRGGBB` → NSColor
pub fn hex_color(hex: &str, alpha: CGFloat) -> Retained<NSColor> {
    let (r, g, b) = velox_core::config::parse_hex_rgb(hex).unwrap_or((0.23, 0.51, 0.96));
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, alpha)
}

/// NSColor → `#RRGGBB`
pub fn color_hex(color: &NSColor) -> Option<String> {
    let c = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let to = |v: CGFloat| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(format!(
        "#{:02X}{:02X}{:02X}",
        to(c.redComponent()),
        to(c.greenComponent()),
        to(c.blueComponent())
    ))
}

fn label(mtm: MainThreadMarker, text: &str, palette: &ThemePalette, frame: CGRect) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&theme::font_medium(12.0)));
    l.setTextColor(Some(&palette.text_secondary));
    l.setFrame(frame);
    l
}

impl GroupEditor {
    pub fn open(
        mtm: MainThreadMarker,
        anchor: &NSView,
        anchor_rect: CGRect,
        group: &TabGroupRecord,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
    ) -> Self {
        let root = NSView::initWithFrame(
            NSView::alloc(mtm),
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(W, H)),
        );

        // Header: live icon preview + name
        let mut y = H - PAD - 30.0;
        let preview = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            CGRect::new(CGPoint::new(PAD, y), CGSize::new(30.0, 30.0)),
        );
        preview.setBordered(false);
        preview.setTitle(&NSString::from_str(""));
        root.addSubview(&preview);

        let name_box = NSView::initWithFrame(
            NSView::alloc(mtm),
            CGRect::new(CGPoint::new(PAD + 38.0, y), CGSize::new(W - 2.0 * PAD - 38.0, 30.0)),
        );
        let well = palette.text_primary.colorWithAlphaComponent(if palette.is_dark { 0.06 } else { 0.045 });
        theme::style_view_layer(&name_box, Some(&well), None, 7.0);
        let name_field = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            CGRect::new(CGPoint::new(10.0, 6.0), CGSize::new(W - 2.0 * PAD - 58.0, 18.0)),
        );
        name_field.setBezeled(false);
        name_field.setDrawsBackground(false);
        name_field.setFocusRingType(NSFocusRingType::None);
        name_field.setFont(Some(&theme::font_medium(13.0)));
        name_field.setTextColor(Some(&palette.text_primary));
        name_field.setPlaceholderAttributedString(Some(&crate::app::colored_title("Group name", &palette.text_tertiary, &theme::font_medium(13.0))));
        name_field.setStringValue(&NSString::from_str(&group.name));
        name_field.setContinuous(true);
        unsafe {
            name_field.setTarget(Some(target));
            name_field.setAction(Some(sel!(onGroupEditorName:)));
        }
        name_box.addSubview(&name_field);
        root.addSubview(&name_box);

        // Color
        y -= 30.0;
        root.addSubview(&label(mtm, "Color", palette, CGRect::new(CGPoint::new(PAD, y), CGSize::new(120.0, 16.0))));
        y -= 30.0;
        let mut swatches = Vec::new();
        let sw: CGFloat = 22.0;
        let gap = ((W - 2.0 * PAD) - sw * (GROUP_COLORS.len() as CGFloat + 1.0)) / GROUP_COLORS.len() as CGFloat;
        for (i, (name, hex)) in GROUP_COLORS.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                CGRect::new(CGPoint::new(PAD + i as CGFloat * (sw + gap), y), CGSize::new(sw, sw)),
            );
            b.setBordered(false);
            b.setTitle(&NSString::from_str(""));
            b.setTag(i as isize);
            b.setToolTip(Some(&NSString::from_str(name)));
            theme::style_view_layer(&b, Some(&hex_color(hex, 1.0)), None, sw / 2.0);
            b.setContentTintColor(Some(&NSColor::whiteColor()));
            unsafe {
                b.setTarget(Some(target));
                b.setAction(Some(sel!(onGroupEditorSwatch:)));
            }
            crate::hover::attach_cursor(&b);
            root.addSubview(&b);
            swatches.push(b);
        }
        // Custom color: opens the system color panel; filled with the color when it's not a preset
        let custom_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            CGRect::new(
                CGPoint::new(PAD + GROUP_COLORS.len() as CGFloat * (sw + gap), y),
                CGSize::new(sw, sw),
            ),
        );
        custom_btn.setBordered(false);
        custom_btn.setTitle(&NSString::from_str(""));
        custom_btn.setToolTip(Some(&NSString::from_str("Custom color")));
        unsafe {
            custom_btn.setTarget(Some(target));
            custom_btn.setAction(Some(sel!(onGroupEditorPickColor:)));
        }
        crate::hover::attach(&custom_btn);
        root.addSubview(&custom_btn);

        // Icon
        y -= 30.0;
        root.addSubview(&label(mtm, "Icon", palette, CGRect::new(CGPoint::new(PAD, y), CGSize::new(120.0, 16.0))));
        y -= 32.0;
        let search_field = NSSearchField::initWithFrame(
            NSSearchField::alloc(mtm),
            CGRect::new(CGPoint::new(PAD, y), CGSize::new(W - 2.0 * PAD, 26.0)),
        );
        search_field.setPlaceholderString(Some(&NSString::from_str("Search Lucide icons")));
        search_field.setFocusRingType(NSFocusRingType::None);
        search_field.setSendsSearchStringImmediately(true);
        unsafe {
            search_field.setTarget(Some(target));
            search_field.setAction(Some(sel!(onGroupEditorSearch:)));
        }
        root.addSubview(&search_field);

        let grid_h = y - 8.0 - PAD + 6.0;
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            CGRect::new(CGPoint::new(PAD - 4.0, PAD - 6.0), CGSize::new(W - 2.0 * PAD + 8.0, grid_h)),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        root.addSubview(&scroll);

        let vc = NSViewController::new(mtm);
        vc.setView(&root);
        let popover = NSPopover::new(mtm);
        popover.setContentViewController(Some(&vc));
        popover.setContentSize(CGSize::new(W, H));
        popover.setBehavior(NSPopoverBehavior::Semitransient);
        popover.setAnimates(true);
        // Follow Velox's theme, not macOS's
        let name = unsafe { if palette.is_dark { objc2_app_kit::NSAppearanceNameDarkAqua } else { objc2_app_kit::NSAppearanceNameAqua } };
        if let Some(appearance) = objc2_app_kit::NSAppearance::appearanceNamed(name) {
            popover.setAppearance(Some(&appearance));
        }

        let mut editor = Self {
            group_id: group.id.clone(),
            popover,
            preview,
            name_field,
            search_field,
            custom_btn,
            palette_muted: palette.text_primary.colorWithAlphaComponent(if palette.is_dark { 0.08 } else { 0.06 }),
            swatches,
            scroll,
            icon_buttons: Vec::new(),
            icon_names: Vec::new(),
        };
        editor.rebuild_grid(mtm, "", group, palette, target);
        editor.refresh(group, palette);
        editor
            .popover
            .showRelativeToRect_ofView_preferredEdge(anchor_rect, anchor, NSRectEdge::MinY);
        if let Some(w) = editor.name_field.window() {
            let _ = w.makeFirstResponder(Some(&editor.name_field));
        }
        editor
    }

    pub fn name(&self) -> String {
        self.name_field.stringValue().to_string()
    }

    pub fn query(&self) -> String {
        self.search_field.stringValue().to_string()
    }

    pub fn rebuild_grid(
        &mut self,
        mtm: MainThreadMarker,
        query: &str,
        group: &TabGroupRecord,
        palette: &ThemePalette,
        target: &objc2::runtime::AnyObject,
    ) {
        self.icon_names = icons::search(query, MAX_ICONS);
        let rows = self.icon_names.len().div_ceil(COLS).max(1);
        let visible_h = self.scroll.contentSize().height;
        let doc_h = (rows as CGFloat * CELL).max(visible_h);
        let doc = NSView::initWithFrame(
            NSView::alloc(mtm),
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(COLS as CGFloat * CELL + 4.0, doc_h)),
        );
        self.icon_buttons.clear();
        for (i, name) in self.icon_names.iter().enumerate() {
            let (row, col) = (i / COLS, i % COLS);
            let b = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                CGRect::new(
                    CGPoint::new(4.0 + col as CGFloat * CELL, doc_h - (row as CGFloat + 1.0) * CELL),
                    CGSize::new(CELL - 3.0, CELL - 3.0),
                ),
            );
            b.setBordered(false);
            b.setTitle(&NSString::from_str(""));
            b.setImage(icons::icon(name, 17.0).as_deref());
            b.setTag(i as isize);
            b.setToolTip(Some(&NSString::from_str(name)));
            unsafe {
                b.setTarget(Some(target));
                b.setAction(Some(sel!(onGroupEditorIcon:)));
            }
            crate::hover::attach(&b);
            doc.addSubview(&b);
            self.icon_buttons.push(b);
        }
        self.scroll.setDocumentView(Some(&doc));
        let clip = self.scroll.contentView();
        clip.scrollToPoint(CGPoint::new(0.0, (doc_h - visible_h).max(0.0)));
        self.scroll.reflectScrolledClipView(&clip);
        self.refresh(group, palette);
    }

    /// Re-tints preview, swatch checkmarks and the selected icon to match the group.
    pub fn refresh(&self, group: &TabGroupRecord, palette: &ThemePalette) {
        let color = hex_color(&group.color, 1.0);
        let soft = hex_color(&group.color, if palette.is_dark { 0.22 } else { 0.14 });
        self.preview.setImage(icons::icon(&group.icon, 18.0).as_deref());
        let is_custom = !GROUP_COLORS.iter().any(|(_, h)| h.eq_ignore_ascii_case(&group.color));
        if is_custom {
            theme::style_view_layer(&self.custom_btn, Some(&color), None, 11.0);
            self.custom_btn.setImage(icons::icon("check", 13.0).as_deref());
            self.custom_btn.setContentTintColor(Some(&NSColor::whiteColor()));
        } else {
            theme::style_view_layer(&self.custom_btn, Some(&self.palette_muted), None, 11.0); // neutral well
            self.custom_btn.setImage(icons::icon("pipette", 12.0).as_deref());
            self.custom_btn.setContentTintColor(Some(&palette.text_secondary));
        }
        self.preview.setContentTintColor(Some(&color));
        theme::style_view_layer(&self.preview, Some(&soft), None, 8.0);

        for (i, b) in self.swatches.iter().enumerate() {
            let selected = GROUP_COLORS[i].1.eq_ignore_ascii_case(&group.color);
            b.setImage(if selected { icons::icon("check", 13.0) } else { None }.as_deref());
        }
        for (i, b) in self.icon_buttons.iter().enumerate() {
            let selected = self.icon_names.get(i).is_some_and(|n| *n == group.icon);
            b.setContentTintColor(Some(if selected { &color } else { &palette.text_secondary }));
            theme::style_view_layer(b, if selected { Some(&*soft) } else { None }, None, 7.0);
        }
    }
}
