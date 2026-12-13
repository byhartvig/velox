// The preview stays in the browser window and is transparent to AppKit hit testing.
use objc2_app_kit::{NSImageScaling, NSImageView, NSResponder, NSWindowOrderingMode};

const TAB_PREVIEW_WIDTH: CGFloat = 320.0;
const TAB_PREVIEW_HEIGHT: CGFloat = 216.0;

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxTabPreviewView"]
    struct TabPreviewView;

    impl TabPreviewView {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: CGPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }
);

#[derive(Default)]
struct TabHover {
    generation: u64,
    target: Option<String>,
    card: Option<TabPreview>,
}

struct TabPreview {
    root: Retained<TabPreviewView>,
    image: Retained<NSImageView>,
    placeholder: Retained<NSImageView>,
    title: Retained<NSTextField>,
    detail: Retained<NSTextField>,
    tab_id: String,
}

impl TabPreview {
    fn new(mtm: MainThreadMarker, frame: CGRect, palette: &ThemePalette, glass: bool) -> Self {
        let root: Retained<TabPreviewView> =
            unsafe { msg_send![TabPreviewView::alloc(mtm), initWithFrame: frame] };
        let bounds = root.bounds();
        theme::style_view_layer(&root, None, None, 12.0);
        if let Some(layer) = root.layer() {
            layer.setMasksToBounds(false);
            layer.setShadowOpacity(if palette.is_dark { 0.44 } else { 0.19 });
            layer.setShadowRadius(24.0);
            layer.setShadowOffset(CGSize::new(0.0, -6.0));
            let path = objc2_app_kit::NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                bounds, 12.0, 12.0,
            );
            layer.setShadowPath(Some(&path.CGPath()));
        }
        let content = NSView::initWithFrame(NSView::alloc(mtm), bounds);
        let surface = palette
            .elevated_bg
            .colorWithAlphaComponent(if glass { 0.87 } else { 1.0 });
        theme::style_view_layer(&content, Some(&surface), None, 12.0);
        if glass {
            let panel = theme::glass_panel(mtm, bounds, 12.0);
            theme::glass_set_content(&panel, &content);
            root.addSubview(&panel);
        } else {
            root.addSubview(&content);
        }

        let image = NSImageView::initWithFrame(
            NSImageView::alloc(mtm),
            CGRect::new(CGPoint::new(8.0, 52.0), CGSize::new(304.0, 156.0)),
        );
        image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        theme::style_view_layer(&image, Some(&palette.muted_bg), None, 8.0);
        content.addSubview(&image);

        let placeholder = NSImageView::initWithFrame(
            NSImageView::alloc(mtm),
            CGRect::new(CGPoint::new(146.0, 116.0), CGSize::new(28.0, 28.0)),
        );
        placeholder.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        placeholder.setContentTintColor(Some(&palette.text_tertiary));
        content.addSubview(&placeholder);

        let title = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        title.setFrame(CGRect::new(
            CGPoint::new(12.0, 27.0),
            CGSize::new(296.0, 18.0),
        ));
        title.setFont(Some(&theme::font_semibold(13.0)));
        title.setTextColor(Some(&palette.text_primary));
        title.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        content.addSubview(&title);

        let detail = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        detail.setFrame(CGRect::new(
            CGPoint::new(12.0, 9.0),
            CGSize::new(296.0, 16.0),
        ));
        detail.setFont(Some(&theme::font_regular(11.0)));
        detail.setTextColor(Some(&palette.text_secondary));
        detail.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingMiddle);
        content.addSubview(&detail);

        Self {
            root,
            image,
            placeholder,
            title,
            detail,
            tab_id: String::new(),
        }
    }

    fn set_snapshot(&self, image: Option<&NSImage>) {
        self.image.setImage(image);
        self.placeholder.setHidden(image.is_some());
    }

    fn update(&mut self, tab: &TabEntry, favicon: Option<&NSImage>) {
        self.tab_id.clone_from(&tab.id);
        let host = host_of(&tab.url);
        let title = if tab.title.trim().is_empty() {
            short_host_or_title(&tab.url)
        } else {
            tab.title.clone()
        };
        let detail = match (host.is_empty(), tab.web_view.is_none()) {
            (true, true) => "Sleeping".to_string(),
            (false, true) => format!("{host} · Sleeping"),
            _ => host,
        };
        self.title.setStringValue(&NSString::from_str(&title));
        self.detail.setStringValue(&NSString::from_str(&detail));
        let globe = icons::icon("globe", 27.0);
        self.placeholder.setImage(favicon.or(globe.as_deref()));
        self.set_snapshot(tab.cached_thumb().map(|image| &**image));
    }
}

impl BrowserController {
    fn hide_tab_preview(&mut self) {
        self.tab_hover.generation = self.tab_hover.generation.wrapping_add(1);
        self.tab_hover.target = None;
        if let Some(card) = self.tab_hover.card.take() {
            card.root.removeFromSuperview();
        }
    }

    fn preview_tab_at(&self, point: CGPoint) -> Option<(String, CGRect)> {
        if self.command_bar.is_some()
            || self.switcher.is_some()
            || self.peek.is_some()
            || self.workspace_ui.open.is_some()
            || self.drag_ghost.is_some()
            || self.t3_menu_is_shown()
            || self
                .group_editor
                .as_ref()
                .is_some_and(|group| group.popover.isShown())
            || self.window.attachedSheet().is_some()
        {
            return None;
        }
        let root = self.window.contentView()?;
        let mut hit = root.hitTest(point)?;
        loop {
            let candidate = hit.clone();
            if let Ok(chip) = candidate.downcast::<crate::tab_chip::TabChip>() {
                let tag = chip.tab_tag()?;
                let anchor = chip.convertRect_toView(chip.bounds(), Some(&root));
                return Some((self.tab_btn_ids.get(tag as usize)?.clone(), anchor));
            }
            if let Ok(button) = hit.clone().downcast::<NSButton>() {
                if button.action() == Some(sel!(onSelectTab:)) {
                    let parent = unsafe { button.superview() };
                    if let Some(chip) =
                        parent.and_then(|view| view.downcast::<crate::tab_chip::TabChip>().ok())
                    {
                        hit = Retained::into_super(chip);
                        continue;
                    }
                    let anchor = button.convertRect_toView(button.bounds(), Some(&root));
                    return Some((self.tab_btn_ids.get(button.tag() as usize)?.clone(), anchor));
                }
            }
            hit = unsafe { hit.superview() }?;
        }
    }

    fn move_tab_preview(&mut self, point: CGPoint) {
        let Some((id, anchor)) = self.preview_tab_at(point) else {
            if self.tab_hover.target.take().is_none() {
                return;
            }
            let strip = if self.config.appearance.side_tabs && !self.zen {
                &**self.side_scroll
            } else {
                &*self.tab_strip_container
            };
            let bounds = strip.convertRect_toView(strip.bounds(), None);
            let in_strip = point.x >= bounds.origin.x
                && point.x < bounds.origin.x + bounds.size.width
                && point.y >= bounds.origin.y
                && point.y < bounds.origin.y + bounds.size.height;
            if self.tab_hover.card.is_some() && in_strip {
                // A pointer update can land in the gap between two chips.
                self.tab_hover.generation = self.tab_hover.generation.wrapping_add(1);
                let generation = self.tab_hover.generation;
                let delay = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(65))
                    .expect("tab gap delay");
                let _ = DispatchQueue::main().after(delay, move || {
                    with_controller(|c| {
                        if c.tab_hover.generation == generation {
                            c.hide_tab_preview();
                        }
                    });
                });
            } else {
                self.hide_tab_preview();
            }
            return;
        };
        if self.tab_hover.target.as_deref() == Some(&id) {
            return;
        }
        self.tab_hover.target = Some(id.clone());
        self.tab_hover.generation = self.tab_hover.generation.wrapping_add(1);
        if self.tab_hover.card.is_some() {
            self.show_tab_preview(&id, anchor);
            return;
        }

        let generation = self.tab_hover.generation;
        let delay = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(350))
            .expect("tab hover delay");
        let _ = DispatchQueue::main().after(delay, move || {
            with_controller(|c| {
                if c.tab_hover.generation != generation {
                    return;
                }
                let point = c.window.mouseLocationOutsideOfEventStream();
                match c.preview_tab_at(point) {
                    Some((current, frame)) if current == id && c.window.isKeyWindow() => {
                        c.show_tab_preview(&id, frame);
                    }
                    _ => c.hide_tab_preview(),
                }
            });
        });
    }

    fn show_tab_preview(&mut self, id: &str, anchor: CGRect) {
        let Some(root) = self.window.contentView() else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let size = root.bounds().size;
        let vertical = self.config.appearance.side_tabs && !self.zen;
        let (x, y) = if vertical {
            (
                SIDE_TABS_WIDTH + 12.0,
                anchor.origin.y + anchor.size.height - TAB_PREVIEW_HEIGHT,
            )
        } else {
            (
                anchor.origin.x + (anchor.size.width - TAB_PREVIEW_WIDTH) / 2.0,
                anchor.origin.y - TAB_PREVIEW_HEIGHT - 8.0,
            )
        };
        let frame = CGRect::new(
            CGPoint::new(
                x.clamp(8.0, (size.width - TAB_PREVIEW_WIDTH - 8.0).max(8.0)),
                y.clamp(8.0, (size.height - TAB_PREVIEW_HEIGHT - 8.0).max(8.0)),
            ),
            CGSize::new(TAB_PREVIEW_WIDTH, TAB_PREVIEW_HEIGHT),
        );

        let new = self.tab_hover.card.is_none();
        let card = self.tab_hover.card.get_or_insert_with(|| {
            TabPreview::new(
                self.mtm,
                frame,
                &self.palette,
                self.config.appearance.liquid_glass,
            )
        });
        card.root.setFrame(frame);
        card.update(
            tab,
            self.favicons.get(&host_of(&tab.url)).map(|image| &**image),
        );
        if new {
            root.addSubview_positioned_relativeTo(&card.root, NSWindowOrderingMode::Above, None);
            anim::pop_in(&card.root, 0.98, 0.19);
        }
        self.snapshot_tab(id);
    }
}
