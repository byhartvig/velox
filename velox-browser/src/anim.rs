//! Small animation toolkit: short ease-out springs and crossfades (150–260ms), all skipped
//! when animations are disabled in Settings or macOS "Reduce motion" is on.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext, NSView, NSWorkspace};
use objc2_foundation::{NSNumber, NSString};
use objc2_quartz_core::{
    kCAMediaTimingFunctionEaseOut, kCATransitionFade, CABasicAnimation, CAMediaTiming,
    CAMediaTimingFunction, CATransition,
};
use std::cell::Cell;
use std::ptr::NonNull;

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(true) };
}

/// Called whenever config changes.
pub fn configure(enabled_in_settings: bool) {
    let reduce = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    ENABLED.with(|e| e.set(enabled_in_settings && !reduce));
}

pub fn enabled() -> bool {
    ENABLED.with(|e| e.get())
}

fn ease_out() -> Retained<CAMediaTimingFunction> {
    CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionEaseOut })
}

/// Animate view property changes made through `view.animator()` inside `changes`.
pub fn animate(duration: f64, changes: impl Fn() + 'static, completion: Option<Box<dyn Fn()>>) {
    if !enabled() {
        changes();
        if let Some(c) = completion {
            c();
        }
        return;
    }
    let changes_block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
        let ctx = unsafe { ctx.as_ref() };
        ctx.setDuration(duration);
        ctx.setTimingFunction(Some(&ease_out()));
        ctx.setAllowsImplicitAnimation(true);
        changes();
    });
    match completion {
        Some(c) => {
            let done = RcBlock::new(move || c());
            NSAnimationContext::runAnimationGroup_completionHandler(&changes_block, Some(&done));
        }
        None => NSAnimationContext::runAnimationGroup_completionHandler(&changes_block, None),
    }
}

/// Soft spring: slight overshoot, settles quickly. Used for side panels.
pub fn animate_spring(duration: f64, changes: impl Fn() + 'static, completion: Option<Box<dyn Fn()>>) {
    if !enabled() {
        changes();
        if let Some(c) = completion {
            c();
        }
        return;
    }
    let changes_block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
        let ctx = unsafe { ctx.as_ref() };
        ctx.setDuration(duration);
        ctx.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(0.22, 1.12, 0.36, 1.0)));
        ctx.setAllowsImplicitAnimation(true);
        changes();
    });
    match completion {
        Some(c) => {
            let done = RcBlock::new(move || c());
            NSAnimationContext::runAnimationGroup_completionHandler(&changes_block, Some(&done));
        }
        None => NSAnimationContext::runAnimationGroup_completionHandler(&changes_block, None),
    }
}

/// Crossfade the next content change of `view` (e.g. swapping the active web view).
pub fn crossfade(view: &NSView, duration: f64) {
    if !enabled() {
        return;
    }
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        let t = CATransition::new();
        unsafe { t.setType(kCATransitionFade) };
        t.setDuration(duration);
        t.setTimingFunction(Some(&ease_out()));
        layer.addAnimation_forKey(&t, Some(&NSString::from_str("velox.crossfade")));
    }
}

/// Fade + gentle scale-up from the center ("pop in") for overlays.
pub fn pop_in(view: &NSView, from_scale: f64, duration: f64) {
    if !enabled() {
        view.setAlphaValue(1.0);
        return;
    }
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        let f = view.frame();
        layer.setAnchorPoint(objc2_core_foundation::CGPoint::new(0.5, 0.5));
        layer.setPosition(objc2_core_foundation::CGPoint::new(
            f.origin.x + f.size.width / 2.0,
            f.origin.y + f.size.height / 2.0,
        ));
        let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.scale")));
        unsafe {
            a.setFromValue(Some(&NSNumber::new_f64(from_scale)));
            a.setToValue(Some(&NSNumber::new_f64(1.0)));
        }
        a.setDuration(duration);
        a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(0.2, 0.9, 0.25, 1.05)));
        layer.addAnimation_forKey(&a, Some(&NSString::from_str("velox.pop")));
    }
    view.setAlphaValue(0.0);
    let v = view.retain();
    animate(duration * 0.8, move || v.animator().setAlphaValue(1.0), None);
}

/// Fade out, then run `done` (e.g. remove the view).
pub fn fade_out(view: &NSView, duration: f64, done: impl Fn() + 'static) {
    let v = view.retain();
    animate(duration, move || v.animator().setAlphaValue(0.0), Some(Box::new(done)));
}

#[allow(dead_code)]
pub fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}
