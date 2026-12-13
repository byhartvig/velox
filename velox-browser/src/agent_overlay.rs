use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSButton, NSColor, NSImage, NSImageView, NSView, NSWindowOrderingMode, NSWorkspace,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSData, NSNumber, NSObject, NSString, NSTimer, NSValue};
use objc2_quartz_core::{
    CABasicAnimation, CAGradientLayer, CAKeyframeAnimation, CALayer, CAMediaTiming,
    CAMediaTimingFunction, kCAGradientLayerConic,
};
use objc2_web_kit::WKWebView;
use std::cell::Cell;

define_class!(
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxAgentChrome"]
    struct Chrome;

    impl Chrome {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: CGPoint) -> Option<Retained<NSView>> {
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            hit.filter(|view| AsRef::<AnyObject>::as_ref(&**view).downcast_ref::<NSButton>().is_some())
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> Bool {
            Bool::NO
        }
    }
);

/// Apple-system-like vivid spectrum; the low-alpha stops make bright and dim stretches
/// that travel around the edge as the gradients turn.
const SPECTRUM: [(&str, f64); 9] = [
    ("#0A84FF", 1.0), ("#BF5AF2", 0.55), ("#FF375F", 1.0), ("#FF9F0A", 0.35), ("#FFD60A", 0.9),
    ("#30D158", 0.4), ("#64D2FF", 1.0), ("#5E5CE6", 0.5), ("#0A84FF", 1.0),
];
/// Glow layers: (band width, blur radius, opacity, seconds per turn, clockwise).
const LAYERS: [(f64, f64, f32, f64, bool); 3] = [
    (2.0, 1.2, 0.95, 7.0, true),
    (5.0, 4.0, 0.50, 11.0, false),
    (14.0, 10.0, 0.34, 16.0, true),
];
/// Cursor colours (Figma-style multiplayer cursors); one per agent label.
const CURSOR_COLORS: [&str; 6] = ["#3B87FF", "#9864F5", "#F2489C", "#F97316", "#14B8A6", "#22A55B"];

pub(crate) struct AgentOverlay {
    pub(crate) tab: String,
    label: String,
    root: Retained<Chrome>,
    button: Retained<NSButton>,
    /// Clips the glow to the page card's rounded rect, so it fades in from the edge.
    glow: Option<Retained<CALayer>>,
    /// (blurred container, conic gradient, ring mask) per glow layer.
    layers: Vec<(Retained<CALayer>, Retained<CAGradientLayer>, Retained<CALayer>)>,
    glow_size: Cell<CGSize>,
    cursor: Retained<NSView>,
    tip: CGPoint,
    ripple: Retained<CALayer>,
    reduce_motion: Cell<bool>,
}

impl AgentOverlay {
    pub(crate) fn attach(
        mtm: MainThreadMarker,
        viewport: &NSView,
        tab: &str,
        label: &str,
        target: &AnyObject,
        radius: f64,
        paused: bool,
    ) -> Option<Self> {
        let parent = unsafe { viewport.superview() }?;
        let root: Retained<Chrome> =
            unsafe { msg_send![mtm.alloc::<Chrome>(), initWithFrame: viewport.frame()] };
        root.setWantsLayer(true);
        // Lets the blur layer use a Core Image filter.
        let _: () = unsafe { msg_send![&*root, setLayerUsesCoreImageFilters: true] };
        let backing = root.layer()?;
        backing.setMasksToBounds(false);

        let mut layers = Vec::new();
        let glow = if paused {
            None
        } else {
            let glow = CALayer::new();
            glow.setMasksToBounds(true);
            for (width, blur_radius, opacity, ..) in LAYERS {
                let container = CALayer::new();
                if let Some(filter) = blur_filter(blur_radius) {
                    let filters = NSArray::from_retained_slice(&[filter]);
                    let _: () = unsafe { msg_send![&*container, setFilters: &*filters] };
                }
                container.setOpacity(opacity);
                let ring = gradient();
                let band = CALayer::new();
                band.setBorderColor(Some(&NSColor::whiteColor().CGColor()));
                band.setBorderWidth(width);
                unsafe { ring.setMask(Some(&band)) };
                container.addSublayer(&ring);
                glow.addSublayer(&container);
                layers.push((container, ring, band));
            }
            backing.addSublayer(&glow);
            Some(glow)
        };

        let status = if paused {
            "Browser agents paused · Resume"
        } else {
            "Agent is using this tab · Stop"
        };
        let button = NSButton::initWithFrame(mtm.alloc(), CGRect::ZERO);
        button.setBordered(false);
        button.setAttributedTitle(&super::app::colored_title(
            status,
            &NSColor::whiteColor(),
            &crate::theme::font_semibold(11.5),
        ));
        button.setToolTip(Some(&NSString::from_str(if paused {
            "Resume browser MCP access"
        } else {
            "Stop all browser agents immediately (or press Escape twice)"
        })));
        unsafe {
            button.setTarget(Some(target));
            button.setAction(Some(sel!(onToggleBrowserAgents:)));
        }
        crate::theme::style_view_layer(
            &button,
            Some(&NSColor::colorWithSRGBRed_green_blue_alpha(0.07, 0.07, 0.09, 0.82)),
            Some((&NSColor::colorWithWhite_alpha(1.0, 0.1), 1.0)),
            12.0,
        );
        if let Some(layer) = button.layer() {
            layer.setShadowColor(Some(&NSColor::blackColor().CGColor()));
            layer.setShadowOpacity(0.35);
            layer.setShadowRadius(12.0);
            layer.setShadowOffset(CGSize::new(0.0, -4.0));
        }
        crate::hover::attach(&button);
        root.addSubview(&button);

        // Figma-style cursor: a filled arrow in the agent's colour with a white edge, and a
        // name tag in the same colour just below and to the right of the tip.
        let accent = color(CURSOR_COLORS[label_hash(label) % CURSOR_COLORS.len()]);
        let arrow_size = CGSize::new(22.0, 22.0);
        let title: String = label.chars().take(36).collect();
        let name = objc2_app_kit::NSTextField::labelWithString(
            &NSString::from_str(if title.is_empty() { "Agent" } else { &title }),
            mtm,
        );
        name.setTextColor(Some(&NSColor::whiteColor()));
        name.setFont(Some(&crate::theme::font_semibold(11.5)));
        name.sizeToFit();
        let text = name.frame().size;
        let tag_size = CGSize::new(text.width + 14.0, 22.0);
        let size = CGSize::new(14.0 + tag_size.width + 4.0, arrow_size.height + tag_size.height - 4.0);
        let cursor = NSView::initWithFrame(mtm.alloc(), CGRect::new(CGPoint::ZERO, size));
        cursor.setWantsLayer(true);
        if let Some(layer) = cursor.layer() {
            layer.setMasksToBounds(false);
        }
        let arrow = NSImageView::initWithFrame(
            mtm.alloc(),
            CGRect::new(CGPoint::new(0.0, size.height - arrow_size.height), arrow_size),
        );
        arrow.setImage(cursor_image(&hex_of(&accent)).as_deref());
        arrow.setWantsLayer(true);
        if let Some(layer) = arrow.layer() {
            layer.setShadowColor(Some(&NSColor::blackColor().CGColor()));
            layer.setShadowOpacity(0.35);
            layer.setShadowRadius(3.0);
            layer.setShadowOffset(CGSize::new(0.0, -1.5));
        }
        cursor.addSubview(&arrow);
        let tag = NSView::initWithFrame(
            mtm.alloc(),
            CGRect::new(CGPoint::new(14.0, 0.0), tag_size),
        );
        crate::theme::style_view_layer(&tag, Some(&accent), None, 7.0);
        if let Some(layer) = tag.layer() {
            layer.setShadowColor(Some(&NSColor::blackColor().CGColor()));
            layer.setShadowOpacity(0.25);
            layer.setShadowRadius(6.0);
            layer.setShadowOffset(CGSize::new(0.0, -2.0));
        }
        name.setFrame(CGRect::new(
            CGPoint::new(7.0, (tag_size.height - text.height) / 2.0),
            text,
        ));
        tag.addSubview(&name);
        cursor.addSubview(&tag);
        // The arrow's tip sits at (5.5, 3.2) in its 24-unit viewBox, measured from the top left.
        let tip = CGPoint::new(5.5 / 24.0 * arrow_size.width, size.height - 3.2 / 24.0 * arrow_size.height);
        root.addSubview_positioned_relativeTo(&cursor, NSWindowOrderingMode::Below, Some(&button));

        let ripple = CALayer::new();
        ripple.setBounds(CGRect::new(CGPoint::ZERO, CGSize::new(28.0, 28.0)));
        ripple.setCornerRadius(14.0);
        ripple.setBorderWidth(2.0);
        ripple.setBorderColor(Some(&accent.CGColor()));
        ripple.setBackgroundColor(Some(&accent.colorWithAlphaComponent(0.12).CGColor()));
        ripple.setOpacity(0.0);
        backing.addSublayer(&ripple);
        parent.addSubview_positioned_relativeTo(&root, NSWindowOrderingMode::Above, Some(viewport));
        let result = Self {
            tab: tab.into(),
            label: label.into(),
            root,
            button,
            glow,
            layers,
            glow_size: Cell::new(CGSize::ZERO),
            cursor,
            tip,
            ripple,
            reduce_motion: Cell::new(!reduce_motion()),
        };
        result.layout(viewport, radius);
        // The cursor is live from the start: it rests in the middle of the page until the
        // agent's first action moves it.
        let bounds = result.root.bounds();
        result.place_cursor(CGPoint::new(bounds.size.width * 0.5, bounds.size.height * 0.5), false);
        if paused {
            result.cursor.setAlphaValue(0.0);
        }
        Some(result)
    }

    pub(crate) fn matches(&self, tab: &str, label: &str) -> bool {
        self.tab == tab && self.label == label
    }

    pub(crate) fn layout(&self, viewport: &NSView, radius: f64) {
        let frame = viewport.frame();
        if self.root.frame() != frame {
            self.root.setFrame(frame);
        }
        let width = frame.size.width;
        let height = frame.size.height;
        let chip_width = if self.tab.is_empty() { 206.0 } else { 190.0 };
        self.button.setFrame(CGRect::new(
            CGPoint::new(
                ((width - chip_width) * 0.5).max(0.0),
                (height - 40.0).max(0.0),
            ),
            CGSize::new(chip_width.min(width), 26.0),
        ));
        if let Some(glow) = &self.glow {
            let bounds = CGRect::new(CGPoint::ZERO, CGSize::new(width, height));
            glow.setFrame(bounds);
            glow.setCornerRadius(radius);
            for (container, ring, band) in &self.layers {
                container.setFrame(bounds);
                ring.setFrame(bounds);
                band.setFrame(bounds);
                band.setCornerRadius(radius);
            }
            let reduce = reduce_motion();
            let resized = self.glow_size.replace(bounds.size) != bounds.size;
            if self.reduce_motion.replace(reduce) != reduce || resized {
                for (i, ((container, ring, band), (w, _, opacity, turn, clockwise))) in
                    self.layers.iter().zip(LAYERS).enumerate()
                {
                    container.removeAllAnimations();
                    ring.removeAllAnimations();
                    band.removeAllAnimations();
                    if !reduce {
                        animate_layer(container, ring, band, w, opacity, turn, clockwise, i);
                    }
                }
            }
        }
    }

    /// Moves the cursor's tip to `point` (root coordinates).
    fn place_cursor(&self, point: CGPoint, animated: bool) {
        let origin = CGPoint::new(point.x - self.tip.x, point.y - self.tip.y);
        self.cursor.setAlphaValue(1.0);
        if animated {
            let cursor = self.cursor.clone();
            crate::anim::animate(
                0.34,
                move || {
                    use objc2_app_kit::NSAnimatablePropertyContainer;
                    cursor.animator().setFrameOrigin(origin);
                },
                None,
            );
        } else {
            self.cursor.setFrameOrigin(origin);
        }
    }

    pub(crate) fn move_cursor(&self, view: &WKWebView, x: f64, y: f64, click: bool) -> bool {
        let bounds = self.root.bounds();
        let point = view.convertPoint_toView(view_point(view, x, y), Some(&self.root));
        if !point.x.is_finite()
            || !point.y.is_finite()
            || !(0.0..=bounds.size.width).contains(&point.x)
            || !(0.0..=bounds.size.height).contains(&point.y)
        {
            return false;
        }
        let motion = !reduce_motion();
        self.place_cursor(point, motion);
        if click && motion {
            // The ripple lands as the cursor arrives.
            let ripple = self.ripple.clone();
            let callback = RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
                ripple.setPosition(point);
                animate_value(&ripple, "opacity", 0.9, 0.0, 0.5, false);
                animate_value(&ripple, "transform.scale", 0.35, 1.6, 0.5, false);
            });
            let _ = unsafe {
                NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.3, false, &callback)
            };
        }
        motion
    }
}

impl Drop for AgentOverlay {
    fn drop(&mut self) {
        self.root.removeFromSuperview();
    }
}

pub(crate) fn view_point(view: &WKWebView, x: f64, y: f64) -> CGPoint {
    let zoom = unsafe { view.pageZoom() };
    let bounds = view.bounds();
    let y = if view.isFlipped() {
        y * zoom
    } else {
        bounds.size.height - y * zoom
    };
    CGPoint::new(bounds.origin.x + x * zoom, bounds.origin.y + y)
}

pub(crate) fn add_tab_dot(view: &NSView, trailing: f64) {
    view.setWantsLayer(true);
    let dot = gradient();
    dot.setFrame(CGRect::new(
        CGPoint::new(
            (view.bounds().size.width - trailing - 6.0).max(0.0),
            (view.bounds().size.height - 6.0) * 0.5,
        ),
        CGSize::new(6.0, 6.0),
    ));
    dot.setCornerRadius(3.0);
    dot.setMasksToBounds(true);
    if let Some(layer) = view.layer() {
        layer.addSublayer(&dot);
    }
}

fn gradient() -> Retained<CAGradientLayer> {
    let gradient = CAGradientLayer::new();
    gradient.setType(unsafe { kCAGradientLayerConic });
    gradient.setStartPoint(CGPoint::new(0.5, 0.5));
    gradient.setEndPoint(CGPoint::new(1.0, 0.5));
    unsafe { gradient.setColors(Some(&colors(0))) };
    gradient
}

fn colors(_offset: usize) -> Retained<NSArray> {
    let colors: Vec<_> = SPECTRUM
        .iter()
        .map(|(hex, alpha)| crate::group_editor::hex_color(hex, *alpha).CGColor())
        .collect();
    // Core Animation expects CGColorRef values boxed as Objective-C array entries.
    // The local list keeps the CF objects alive until NSArray has retained them.
    let objects: Vec<&AnyObject> = colors
        .iter()
        .map(|color| unsafe { &*std::ptr::from_ref(&**color).cast::<AnyObject>() })
        .collect();
    NSArray::from_slice(&objects)
}

fn color(hex: &str) -> Retained<NSColor> {
    crate::group_editor::hex_color(hex, 1.0)
}

fn hex_of(color: &NSColor) -> String {
    let c = color.colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace());
    let (r, g, b) = c
        .map(|c| (c.redComponent(), c.greenComponent(), c.blueComponent()))
        .unwrap_or((0.23, 0.53, 1.0));
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b))
}

fn label_hash(label: &str) -> usize {
    label.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize))
}

fn reduce_motion() -> bool {
    !crate::anim::enabled()
        || NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// A Core Image Gaussian blur for `CALayer.filters` (needs layerUsesCoreImageFilters).
fn blur_filter(radius: f64) -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"CIFilter")?;
    let name = NSString::from_str("CIGaussianBlur");
    let filter: Option<Retained<AnyObject>> = unsafe { msg_send![class, filterWithName: &*name] };
    let filter = filter?;
    unsafe {
        let _: () = msg_send![&*filter, setDefaults];
        let _: () = msg_send![&*filter, setValue: &*NSNumber::new_f64(radius), forKey: &*NSString::from_str("inputRadius")];
        let _: () = msg_send![&*filter, setName: &*NSString::from_str("blur")];
    }
    Some(filter)
}

/// Turns one glow layer's conic gradient around the card and lets it breathe.
fn animate_layer(
    container: &CALayer,
    ring: &CAGradientLayer,
    band: &CALayer,
    width: f64,
    opacity: f32,
    turn: f64,
    clockwise: bool,
    index: usize,
) {
    let spin = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("endPoint")));
    let steps = 72;
    let offset = index as f64 * 2.1;
    let points: Vec<Retained<AnyObject>> = (0..=steps)
        .map(|i| {
            let f = i as f64 / steps as f64 * std::f64::consts::TAU;
            let a = offset + if clockwise { -f } else { f };
            let p = CGPoint::new(0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin());
            unsafe { NSValue::valueWithPoint(p) }.into_super().into_super()
        })
        .collect();
    unsafe { spin.setValues(Some(&NSArray::from_retained_slice(&points))) };
    spin.setDuration(turn);
    spin.setRepeatCount(f32::INFINITY);
    ring.addAnimation_forKey(&spin, Some(&NSString::from_str("velox.spin")));
    let beat = [1.6, 2.3, 1.9][index % 3];
    animate_value(band, "borderWidth", width * 0.55, width * 1.45, beat, true);
    animate_value(container, "opacity", opacity as f64 * 0.55, opacity as f64, beat * 0.8, true);
}

fn animate_value(layer: &CALayer, key: &str, from: f64, to: f64, duration: f64, repeat: bool) {
    let key = NSString::from_str(key);
    let animation = CABasicAnimation::animationWithKeyPath(Some(&key));
    unsafe {
        animation.setFromValue(Some(&NSNumber::new_f64(from)));
        animation.setToValue(Some(&NSNumber::new_f64(to)));
    }
    animation.setDuration(duration);
    animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(
        0.45, 0.0, 0.55, 1.0,
    )));
    if repeat {
        animation.setAutoreverses(true);
        animation.setRepeatCount(f32::INFINITY);
    }
    layer.addAnimation_forKey(&animation, Some(&key));
}

/// A Figma-style multiplayer arrow: filled with the agent colour, white outline.
fn cursor_image(hex: &str) -> Option<Retained<NSImage>> {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="22" height="22" viewBox="0 0 24 24"><path fill="{hex}" stroke="#FFFFFF" stroke-width="1.6" stroke-linejoin="round" d="M5.5 3.2 L5.5 19.4 L9.9 15.3 L12.7 21.2 L15.4 20 L12.7 14.2 L18.8 14.2 Z"/></svg>"##
    );
    NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(svg.as_bytes()))
}
