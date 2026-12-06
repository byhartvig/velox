use objc2::rc::Retained;
use objc2::runtime::AnyClass;
use objc2::{msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSColor, NSFont, NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold,
    NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindow,
};
use objc2_core_foundation::{CGFloat, CGRect};
use velox_core::config::{AppearanceConfig, ThemeMode};

#[allow(dead_code)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub window_bg: Retained<NSColor>,
    pub top_bar_tint: Retained<NSColor>,
    pub elevated_bg: Retained<NSColor>,
    pub muted_bg: Retained<NSColor>,
    pub hover_bg: Retained<NSColor>,
    pub text_primary: Retained<NSColor>,
    pub text_secondary: Retained<NSColor>,
    pub text_tertiary: Retained<NSColor>,
    pub divider: Retained<NSColor>,
    pub accent: Retained<NSColor>,
    pub accent_soft: Retained<NSColor>,
    pub secure_green: Retained<NSColor>,
}

impl ThemePalette {
    pub fn from_config(cfg: &AppearanceConfig) -> Self {
        let is_dark = match cfg.theme {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::System => is_macos_dark_mode(),
        };
        let (ar, ag, ab) = velox_core::config::parse_hex_rgb(&cfg.accent_hex)
            .unwrap_or((0.0, 0.4, 1.0));
        let accent = NSColor::colorWithSRGBRed_green_blue_alpha(ar, ag, ab, 1.0);
        let accent_soft = NSColor::colorWithSRGBRed_green_blue_alpha(
            ar,
            ag,
            ab,
            if is_dark { 0.20 } else { 0.11 },
        );

        if is_dark {
            Self {
                is_dark: true,
                window_bg: rgb(0x11, 0x11, 0x13, 1.0),
                top_bar_tint: rgb(0x18, 0x18, 0x1B, cfg.glass_opacity.clamp(0.55, 1.0)),
                elevated_bg: rgb(0x1F, 0x1F, 0x23, 1.0),
                muted_bg: rgb(0x27, 0x27, 0x2C, 1.0),
                hover_bg: rgb(0x30, 0x30, 0x36, 1.0),
                text_primary: rgb(0xF4, 0xF4, 0xF6, 1.0),
                text_secondary: rgb(0xA1, 0xA1, 0xAA, 1.0),
                text_tertiary: rgb(0x71, 0x71, 0x7A, 1.0),
                divider: NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.09),
                accent,
                accent_soft,
                secure_green: rgb(0x22, 0xC5, 0x5E, 1.0),
            }
        } else {
            Self {
                is_dark: false,
                window_bg: rgb(0xFA, 0xFA, 0xFA, 1.0),
                top_bar_tint: rgb(0xFF, 0xFF, 0xFF, cfg.glass_opacity.clamp(0.55, 1.0)),
                elevated_bg: rgb(0xFF, 0xFF, 0xFF, 1.0),
                muted_bg: rgb(0xF2, 0xF2, 0xF4, 1.0),
                hover_bg: rgb(0xE8, 0xE8, 0xEC, 1.0),
                text_primary: rgb(0x11, 0x11, 0x13, 1.0),
                text_secondary: rgb(0x63, 0x63, 0x6B, 1.0),
                text_tertiary: rgb(0x8E, 0x8E, 0x96, 1.0),
                divider: NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.07),
                accent,
                accent_soft,
                secure_green: rgb(0x16, 0xA3, 0x4A, 1.0),
            }
        }
    }
}

pub fn rgb(r: u8, g: u8, b: u8, a: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        r as f64 / 255.0,
        g as f64 / 255.0,
        b as f64 / 255.0,
        a,
    )
}

fn is_macos_dark_mode() -> bool {
    let out = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleInterfaceStyle"])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .to_ascii_lowercase()
            .contains("dark"),
        Err(_) => false,
    }
}

pub fn apply_window_appearance(window: &NSWindow, is_dark: bool) {
    let name = unsafe {
        if is_dark {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        }
    };
    if let Some(app) = NSAppearance::appearanceNamed(name) {
        window.setAppearance(Some(&app));
    }
}

/// Frosted, translucent window backdrop (desktop shows through, blurred) — the base of the
/// all-glass look. Chrome sits directly on it; content floats on top as rounded cards.
pub fn window_backdrop(mtm: MainThreadMarker, frame: CGRect) -> Retained<NSView> {
    let vev = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
    vev.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
    vev.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    vev.setState(NSVisualEffectState::Active);
    vev.setWantsLayer(true);
    vev.into_super()
}

/// Floating Liquid Glass panel (`NSGlassEffectView`, macOS 26+) with a rounded shape,
/// falling back to a popover-material visual effect view on older systems.
pub fn glass_panel(mtm: MainThreadMarker, frame: CGRect, radius: CGFloat) -> Retained<NSView> {
    if let Some(glass_cls) = AnyClass::get(c"NSGlassEffectView") {
        let view: Option<Retained<NSView>> = unsafe {
            let alloc: *mut NSView = msg_send![glass_cls, alloc];
            let raw: *mut NSView = msg_send![alloc, initWithFrame: frame];
            Retained::from_raw(raw)
        };
        if let Some(v) = view {
            v.setWantsLayer(true);
            let responds: bool = unsafe { msg_send![&*v, respondsToSelector: objc2::sel!(setCornerRadius:)] };
            if responds {
                let _: () = unsafe { msg_send![&*v, setCornerRadius: radius] };
            }
            return v;
        }
    }
    let vev = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
    vev.setMaterial(NSVisualEffectMaterial::Popover);
    vev.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
    vev.setState(NSVisualEffectState::Active);
    vev.setWantsLayer(true);
    if let Some(layer) = vev.layer() {
        layer.setCornerRadius(radius);
        layer.setMasksToBounds(true);
    }
    vev.into_super()
}

/// Puts `content` inside a glass panel (as its `contentView` when it is an NSGlassEffectView).
pub fn glass_set_content(panel: &NSView, content: &NSView) {
    let responds: bool = unsafe { msg_send![panel, respondsToSelector: objc2::sel!(setContentView:)] };
    if responds && AnyClass::get(c"NSGlassEffectView").is_some() {
        let _: () = unsafe { msg_send![panel, setContentView: content] };
    } else {
        for sv in panel.subviews().to_vec() {
            sv.removeFromSuperview();
        }
        panel.addSubview(content);
    }
    content.setAutoresizingMask(
        objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
            | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
    );
}

/// Left-to-right gradient background (no border) on a layer-backed view.
pub fn gradient_fill(view: &NSView, from: &NSColor, to: &NSColor, corner_radius: CGFloat) {
    view.setWantsLayer(true);
    let Some(layer) = view.layer() else { return };
    layer.setCornerRadius(corner_radius);
    layer.setMasksToBounds(true);
    let grad = objc2_quartz_core::CAGradientLayer::new();
    grad.setFrame(view.bounds());
    unsafe {
        let c1: *mut objc2::runtime::AnyObject = msg_send![from, CGColor];
        let c2: *mut objc2::runtime::AnyObject = msg_send![to, CGColor];
        let ptrs = [c1, c2];
        let arr: *mut objc2::runtime::AnyObject = msg_send![
            objc2::class!(NSArray),
            arrayWithObjects: ptrs.as_ptr(),
            count: 2usize
        ];
        let _: () = msg_send![&*grad, setColors: arr];
    }
    grad.setStartPoint(objc2_core_foundation::CGPoint::new(0.0, 0.5));
    grad.setEndPoint(objc2_core_foundation::CGPoint::new(1.0, 0.5));
    layer.addSublayer(&grad);
}

pub fn style_view_layer(
    view: &NSView,
    bg: Option<&NSColor>,
    border: Option<(&NSColor, CGFloat)>,
    corner_radius: CGFloat,
) {
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setCornerRadius(corner_radius);
        layer.setMasksToBounds(true);
        if let Some(c) = bg {
            unsafe {
                let cg: *mut objc2::runtime::AnyObject = msg_send![c, CGColor];
                let _: () = msg_send![&*layer, setBackgroundColor: cg];
            }
        } else {
            unsafe {
                let nil: *mut objc2::runtime::AnyObject = std::ptr::null_mut();
                let _: () = msg_send![&*layer, setBackgroundColor: nil];
            }
        }
        if let Some((bc, bw)) = border {
            layer.setBorderWidth(bw);
            unsafe {
                let cg: *mut objc2::runtime::AnyObject = msg_send![bc, CGColor];
                let _: () = msg_send![&*layer, setBorderColor: cg];
            }
        } else {
            layer.setBorderWidth(0.0);
        }
    }
}

pub fn font_regular(size: CGFloat) -> Retained<NSFont> {
    unsafe { NSFont::systemFontOfSize_weight(size, NSFontWeightRegular) }
}

pub fn font_medium(size: CGFloat) -> Retained<NSFont> {
    unsafe { NSFont::systemFontOfSize_weight(size, NSFontWeightMedium) }
}

pub fn font_semibold(size: CGFloat) -> Retained<NSFont> {
    unsafe { NSFont::systemFontOfSize_weight(size, NSFontWeightSemibold) }
}

pub fn font_mono_digits(size: CGFloat) -> Retained<NSFont> {
    unsafe { NSFont::monospacedDigitSystemFontOfSize_weight(size, NSFontWeightMedium) }
}
