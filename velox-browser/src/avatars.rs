//! Original pinned chat artwork shared by AppKit and the WebKit switcher.
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::NSImage;
use objc2_foundation::{NSData, NSSize};
use std::cell::RefCell;
use std::collections::HashMap;

pub struct Avatar {
    pub key: &'static str,
    pub name: &'static str,
    pub svg: String,
    eyes: &'static str,
}

fn bot(
    key: &'static str,
    name: &'static str,
    tilt: i8,
    light: &str,
    core: &str,
    eyes: &'static str,
) -> Avatar {
    let svg = include_str!("../assets/avatars/visor.svg")
        .replace("TILT", &tilt.to_string())
        .replace("EXPRESSION", eyes)
        .replace("LIGHT", light)
        .replace("CORE", core);
    Avatar {
        key,
        name,
        svg,
        eyes,
    }
}

// Build the artwork once. AppKit and the switcher use exactly the same bytes.
pub static ALL: std::sync::LazyLock<[Avatar; 8]> = std::sync::LazyLock::new(|| {
    [
        bot(
            "orbit",
            "Orbit",
            -7,
            "#48dfff",
            "#cdffff",
            "M23 27v10M41 27v10",
        ),
        bot(
            "nova",
            "Nova",
            6,
            "#bd92ff",
            "#f7eaff",
            "M18 34q5-11 10 0M36 34q5-11 10 0",
        ),
        bot(
            "pulse",
            "Pulse",
            0,
            "#74ffd0",
            "#ddfff0",
            "M16 33h8l5-10 6 19 5-9h8",
        ),
        bot(
            "wink",
            "Wink",
            -9,
            "#ffaf48",
            "#fff4c8",
            "M23 27v10M37 33h9",
        ),
        bot(
            "focus",
            "Focus",
            0,
            "#ff695e",
            "#ffe4cf",
            "M18 29l10 5M46 29l-10 5",
        ),
        bot(
            "echo",
            "Echo",
            8,
            "#88aaff",
            "#e7f2ff",
            "M18 27l8 6-8 6M36 27l8 6-8 6",
        ),
        bot(
            "spark",
            "Spark",
            -5,
            "#ff80cf",
            "#ffe4fb",
            "M18 32h10M23 27v10M36 32h10M41 27v10",
        ),
        bot("zen", "Zen", 0, "#e4edff", "#ffffff", "M17 33h10M37 33h10"),
    ]
});

// Older pins contain Lucide names. Keep their saved values until an avatar is chosen.
pub fn resolve(id: i64, key: &str) -> &'static Avatar {
    ALL.iter()
        .find(|a| a.key == key)
        .unwrap_or_else(|| &ALL[id.unsigned_abs().saturating_sub(1) as usize % ALL.len()])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    #[default]
    Idle,
    Working,
    Attention,
    Happy,
    Error,
}

impl Mood {
    pub fn from_thread(thread: &crate::t3_live::Thread, unread: bool) -> Self {
        use crate::t3_live::AgentStatus::*;
        match thread.state {
            NeedsYou => Self::Attention,
            Running => Self::Working,
            ReadyForReview if unread => Self::Happy,
            UnknownStale
                if matches!(
                    thread.status.as_deref(),
                    Some("error" | "errored" | "failed")
                ) =>
            {
                Self::Error
            }
            _ => Self::Idle,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "",
            Self::Working => "Running",
            Self::Attention => "Needs you",
            Self::Happy => "Ready for review",
            Self::Error => "Run failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Whole,
    Shell,
    Eyes(Mood),
}

use objc2::MainThreadOnly;
use objc2_app_kit::{NSImageView, NSView};

objc2::define_class!(
    #[unsafe(super(NSImageView, objc2_app_kit::NSControl, NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxBotEyes"]
    struct BotEyes;
    impl BotEyes {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: objc2_core_foundation::CGPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }
);

impl Avatar {
    // All paths come from the bundled artwork. The shell stays still during blinks.
    pub fn layers(&self, mood: Mood) -> (String, String) {
        let eyes = match mood {
            Mood::Attention => "M17 24l10-3M37 21l10 3M23 32v7M41 32v7",
            Mood::Happy => "M17 35q6-13 12 0M35 35q6-13 12 0",
            Mood::Error => "M18 28l9 9M27 28l-9 9M37 35q4-9 10-5",
            _ => self.eyes,
        };
        let (head, face) = self
            .svg
            .split_once("<!-- eyes -->")
            .expect("visor eye group");
        let (top, _) = head.split_once("<!-- shell -->").expect("visor shell");
        (
            format!("{head}</g></svg>"),
            format!("{top}{}", face.replace(self.eyes, eyes)),
        )
    }

    pub fn image(&self, size: u8) -> Option<Retained<NSImage>> {
        self.part(size, Part::Whole)
    }
    pub fn shell(&self) -> Option<Retained<NSImage>> {
        self.part(24, Part::Shell)
    }

    fn part(&self, size: u8, part: Part) -> Option<Retained<NSImage>> {
        type Cache = HashMap<(&'static str, u8, Part), Retained<NSImage>>;
        thread_local! { static CACHE: RefCell<Cache> = RefCell::default(); }
        CACHE.with(|cache| {
            let mut images = cache.borrow_mut();
            let key = (self.key, size, part);
            if let Some(img) = images.get(&key) {
                return Some(img.clone());
            }
            let svg = match part {
                Part::Whole => self.svg.clone(),
                Part::Shell => self.layers(Mood::Idle).0,
                Part::Eyes(mood) => self.layers(mood).1,
            };
            let image =
                NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(svg.as_bytes()))?;
            image.setSize(NSSize::new(size.into(), size.into()));
            image.setTemplate(false);
            images.insert(key, image.clone());
            Some(image)
        })
    }

    pub fn attach(&self, button: &NSView, mood: Mood, tag: isize, celebrate: bool) {
        let Some(image) = self.part(24, Part::Eyes(mood)) else {
            return;
        };
        let frame = objc2_core_foundation::CGRect::new(
            objc2_core_foundation::CGPoint::new(3., 3.),
            NSSize::new(24., 24.),
        );
        let view: Retained<BotEyes> =
            unsafe { objc2::msg_send![BotEyes::alloc(button.mtm()), initWithFrame:frame] };
        view.setImage(Some(&image));
        view.setWantsLayer(true);
        button.addSubview(&view);
        // AppKit finalizes backing layers when the new dock enters the window.
        let pending = dispatch2::MainThreadBound::new(view, button.mtm());
        dispatch2::DispatchQueue::main().exec_async(move || {
            let Some(mtm) = objc2::MainThreadMarker::new() else {
                return;
            };
            let view = pending.into_inner(mtm);
            let Some(button) = (unsafe { view.superview() }) else {
                return;
            };
            if view.window().is_none() {
                return;
            }
            Self::animate(&view, &button, mood, tag, celebrate);
        });
    }

    fn animate(view: &NSView, button: &NSView, mood: Mood, tag: isize, celebrate: bool) {
        let (Some(eyes), Some(parent)) = (view.layer(), button.layer()) else {
            return;
        };
        if !motion() {
            return;
        }
        match mood {
            Mood::Idle => keyframes(
                &eyes,
                "transform.scale.y",
                &[1., 1., 0.12, 1., 1.],
                &[0., 0.68, 0.695, 0.714, 1.],
                4.6 + (tag % 7) as f64 * 0.39,
                true,
            ),
            Mood::Working => {
                keyframes(
                    &eyes,
                    "opacity",
                    &[1., 0.38, 1.],
                    &[0., 0.5, 1.],
                    1.45,
                    true,
                );
                keyframes(
                    &eyes,
                    "transform.scale",
                    &[1., 0.82, 1.],
                    &[0., 0.5, 1.],
                    1.45,
                    true,
                );
            }
            Mood::Happy if celebrate => keyframes(
                &parent,
                "transform.translation.y",
                &[0., -3., 0., -1., 0.],
                &[0., 0.32, 0.6, 0.8, 1.],
                0.44,
                false,
            ),
            Mood::Attention => keyframes(
                &eyes,
                "transform.translation.y",
                &[0., -1.6, 0., 0.],
                &[0., 0.09, 0.2, 1.],
                3.2,
                true,
            ),
            Mood::Error => keyframes(
                &eyes,
                "transform.rotation.z",
                &[0., -0.18, 0.13, 0., 0.],
                &[0., 0.06, 0.13, 0.2, 1.],
                3.8,
                true,
            ),
            _ => {}
        }
    }
}

use objc2_foundation::{NSArray, NSNumber, NSString};
use objc2_quartz_core::{CAKeyframeAnimation, CALayer, CAMediaTiming};

pub fn motion() -> bool {
    crate::anim::enabled()
        && !objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

pub fn tilt(layer: &CALayer) {
    if motion() {
        keyframes(
            layer,
            "transform.rotation.z",
            &[0., -0.19, -0.14, 0.],
            &[0., 0.31, 0.64, 1.],
            0.54,
            false,
        );
    }
}

fn keyframes(
    layer: &CALayer,
    path: &str,
    values: &[f64],
    times: &[f64],
    seconds: f64,
    repeat: bool,
) {
    let key = NSString::from_str(path);
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(&key));
    let values: Vec<Retained<objc2::runtime::AnyObject>> = values
        .iter()
        .map(|&v| NSNumber::new_f64(v).into_super().into_super().into_super())
        .collect();
    let times: Vec<_> = times.iter().copied().map(NSNumber::new_f64).collect();
    unsafe { animation.setValues(Some(&NSArray::from_retained_slice(&values))) };
    animation.setKeyTimes(Some(&NSArray::from_retained_slice(&times)));
    animation.setDuration(seconds);
    if repeat {
        animation.setRepeatCount(f32::INFINITY);
    }
    layer.addAnimation_forKey(
        &animation,
        Some(&NSString::from_str(&format!("velox.bot.{path}"))),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_defaults_and_selected_avatars() {
        for (i, avatar) in ALL.iter().enumerate() {
            assert_eq!(resolve(i as i64 + 1, "rocket").key, avatar.key);
            assert_eq!(resolve(99, avatar.key).name, avatar.name);
            assert!(avatar.image(24).is_some());
            assert!(avatar.shell().is_some());
            for mood in [
                Mood::Idle,
                Mood::Working,
                Mood::Attention,
                Mood::Happy,
                Mood::Error,
            ] {
                assert!(avatar.part(24, Part::Eyes(mood)).is_some());
            }
        }
        assert_eq!(resolve(ALL.len() as i64 + 1, "").key, ALL[0].key);
    }

    #[test]
    fn only_unread_completions_celebrate() {
        use crate::t3_live::{AgentStatus::*, Thread};
        let mut thread = Thread::default();
        assert_eq!(Mood::from_thread(&thread, false), Mood::Idle);
        thread.status = Some("failed".into());
        assert_eq!(Mood::from_thread(&thread, false), Mood::Error);
        thread.state = NeedsYou;
        assert_eq!(Mood::from_thread(&thread, false), Mood::Attention);
        thread.state = Running;
        assert_eq!(Mood::from_thread(&thread, false), Mood::Working);
        thread.state = ReadyForReview;
        assert_eq!(Mood::from_thread(&thread, true), Mood::Happy);
        assert_eq!(Mood::from_thread(&thread, false), Mood::Idle);
    }
}
