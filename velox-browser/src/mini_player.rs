//! Mini player: the tab's own web view moves into a small floating glass window that stays above
//! every app and Space. Because it's the real page (not a copy of the frames), DRM video
//! (Netflix, HBO Max, Disney+) keeps playing and the site's own subtitles stay visible.
//! A page script reduces the page to "video + subtitles" while mini.

use crate::icons;
use crate::theme;
use objc2::rc::Retained;
use objc2::{define_class, msg_send, sel, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSColor, NSEvent, NSPanel, NSScreen, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_web_kit::WKWebView;

/// Turns the page into "just the video and its subtitles" (or back). Site-aware for YouTube;
/// everywhere else it finds the biggest video and keeps the player box that holds it (which is
/// where Netflix / HBO Max / Disney+ / Prime render their subtitles).
pub fn mini_js(on: bool) -> String {
    format!(
        r#"(on => {{
  const html = document.documentElement;
  const STYLE = 'velox-mini-style';
  document.querySelectorAll('[data-velox-mini-target]').forEach(e => e.removeAttribute('data-velox-mini-target'));
  const old = document.getElementById(STYLE); if (old) old.remove();
  if (!on) {{ html.removeAttribute('data-velox-mini'); window.dispatchEvent(new Event('resize')); return 'off'; }}
  html.setAttribute('data-velox-mini', '');
  const vids = [...document.querySelectorAll('video')].filter(v => v.offsetWidth > 0 || v.readyState > 0);
  const v = vids.sort((a, b) => (b.offsetWidth * b.offsetHeight) - (a.offsetWidth * a.offsetHeight))[0];
  let css = '';
  if (location.hostname.endsWith('youtube.com')) {{
    // Doubled attribute = higher specificity than the Cinema layout rules
    css = `html[data-velox-mini][data-velox-mini] #movie_player{{position:fixed!important;inset:0!important;top:0!important;bottom:0!important;width:100vw!important;height:100vh!important;z-index:2147483640!important;background:#000!important}}
      html[data-velox-mini][data-velox-mini] #movie_player video,html[data-velox-mini][data-velox-mini] #movie_player .html5-video-container{{width:100%!important;height:100%!important;left:0!important;top:0!important;object-fit:contain!important}}
      #velox-cinema,#masthead-container,.ytp-chrome-top,.ytp-chrome-bottom,.ytp-gradient-top,.ytp-gradient-bottom,.ytp-ce-element,.ytp-endscreen-content,.ytp-pause-overlay{{display:none!important}}
      html,body{{overflow:hidden!important;background:#000!important}}`;
  }} else if (v) {{
    // Per-site: the player box + the only parts we keep (picture and subtitles)
    const SITES = [
      {{ host: /(^|\.)(hbomax|max)\.com$/, box: '[data-testid="playerContainer"]', keep: '[data-testid="VideoElement"], [data-testid="caption_renderer_overlay"]', close: '[data-testid="player-ux-track-dismiss-button"], [data-testid="player-ux-ipd-dismiss"]' }},
      {{ host: /(^|\.)netflix\.com$/, box: '.watch-video--player-view, [data-uia="player"], .watch-video', keep: 'video, .player-timedtext', close: '[data-uia*="close"]' }},
      {{ host: /(^|\.)disneyplus\.com$/, box: '.btm-media-player, #hudson-wrapper, .media-player', keep: 'video, .dss-subtitle-renderer-wrapper, .hive-subtitle-renderer-wrapper', close: '' }},
      {{ host: /(^|\.)(primevideo|amazon)\.[a-z.]+$/, box: '.webPlayerSDKContainer, .webPlayerContainer', keep: 'video, .atvwebplayersdk-captions-overlay', close: '' }},
    ];
    const site = SITES.find(x => x.host.test(location.hostname));
    // Close any open menu (e.g. a subtitle picker) before shrinking
    if (site && site.close) document.querySelectorAll(site.close).forEach(b => {{ try {{ b.click(); }} catch (_) {{}} }});
    document.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Escape', bubbles: true }}));
    let box = site && document.querySelector(site.box);
    if (!box) {{
      // Generic: highest ancestor that is still about the video's size
      box = v; let p = v.parentElement; const vw = v.getBoundingClientRect();
      while (p && p !== document.body) {{ const r = p.getBoundingClientRect(); if (r.width > vw.width * 1.6 || r.height > vw.height * 1.6) break; box = p; p = p.parentElement; }}
    }}
    box.setAttribute('data-velox-mini-target', '');
    const keep = (site ? site.keep + ', ' : '') + 'video, [data-testid*="caption" i], [class*="caption" i], [class*="subtitle" i], [class*="timedtext" i], [class*="cue" i]';
    const keepAll = keep.split(',').map(x => x.trim()).filter(Boolean).map(x => `${{x}}, ${{x}} *`).join(', ');
    css = `html,body{{overflow:hidden!important;background:#000!important}}
      body *{{visibility:hidden!important}}
      ${{keepAll}}{{visibility:visible!important}}
      [role="dialog"],[role="menu"],[aria-modal="true"],[data-testid="track_selector"],[data-testid="player_drawer"],[data-testid="content_discovery"],[data-testid="up_next"]{{display:none!important}}
      [data-velox-mini-target]{{position:fixed!important;inset:0!important;width:100vw!important;height:100vh!important;max-width:none!important;max-height:none!important;z-index:2147483640!important;background:#000!important;transform:none!important}}
      [data-velox-mini-target] video{{width:100%!important;height:100%!important;object-fit:contain!important}}`;
  }}
  // Keep subtitles readable at small sizes
  css += `video::cue{{font-size:15px}}
    .player-timedtext, [data-testid="CueBoxContainer"], .dss-subtitle-renderer-wrapper, .atvwebplayersdk-captions-overlay, .ytp-caption-window-container {{visibility:visible!important}}`;
  const s = document.createElement('style'); s.id = STYLE; s.textContent = css; (document.head || html).appendChild(s);
  window.dispatchEvent(new Event('resize'));
  return v ? 'on' : 'novideo';
}})({on})"#
    )
}

/// Play / pause / seek with site-specific paths where plain <video> control breaks playback (Netflix).
pub fn control_js(action: &str) -> String {
    format!(
        r#"(a => {{
  const v = [...document.querySelectorAll('video')].sort((x, y) => (y.offsetWidth * y.offsetHeight) - (x.offsetWidth * x.offsetHeight))[0];
  if (!v) return null;
  const nf = (() => {{ try {{ const vp = netflix.appContext.state.playerApp.getAPI().videoPlayer; return vp.getVideoPlayerBySessionId(vp.getAllPlayerSessionIds()[0]); }} catch (e) {{ return null; }} }})();
  if (a === 'toggle') {{ if (nf) {{ nf.isPaused() ? nf.play() : nf.pause(); }} else {{ v.paused ? v.play() : v.pause(); }} }}
  else if (a === 'back' || a === 'fwd') {{
    const d = a === 'back' ? -10 : 10;
    if (nf) nf.seek(Math.max(0, nf.getCurrentTime() + d * 1000)); else v.currentTime = Math.max(0, Math.min(v.duration || 0, v.currentTime + d));
  }}
  return JSON.stringify({{ t: v.currentTime || 0, d: v.duration || 0, paused: v.paused }});
}})('{action}')"#
    )
}

define_class!(
    /// Covers the video: drags the window, reports hover, double-click brings the video back.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxMiniSurface"]
    pub struct MiniSurface;

    impl MiniSurface {
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn can_move(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if event.clickCount() >= 2 {
                crate::app::on_mini_return();
                return;
            }
            if let Some(w) = self.window() {
                w.performWindowDragWithEvent(event);
            }
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _e: &NSEvent) {
            crate::app::on_mini_hover(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            crate::app::on_mini_hover(false);
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            for a in self.trackingAreas().to_vec() {
                self.removeTrackingArea(&a);
            }
            let opts = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), self.bounds(), opts, Some(self), None)
            };
            self.addTrackingArea(&area);
        }
    }
);

pub struct MiniPlayer {
    pub panel: Retained<NSPanel>,
    pub tab_id: String,
    pub web_view: Retained<WKWebView>,
    controls: Retained<NSView>,
    progress: Retained<NSView>,
    progress_track: Retained<NSView>,
    play_btn: Retained<NSButton>,
    _surface: Retained<NSView>,
}

const W: CGFloat = 420.0;
const H: CGFloat = 236.0;

fn round_btn(mtm: MainThreadMarker, icon: &str, size: CGFloat, frame: CGRect, action: objc2::runtime::Sel, target: &objc2::runtime::AnyObject, tip: &str) -> Retained<NSButton> {
    let b = NSButton::initWithFrame(NSButton::alloc(mtm), frame);
    b.setBordered(false);
    b.setTitle(&NSString::from_str(""));
    b.setImage(icons::icon(icon, size).as_deref());
    b.setContentTintColor(Some(&NSColor::whiteColor()));
    b.setToolTip(Some(&NSString::from_str(tip)));
    let bg = NSColor::colorWithSRGBRed_green_blue_alpha(0.09, 0.09, 0.1, 0.72);
    theme::style_view_layer(&b, Some(&bg), None, frame.size.height / 2.0);
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(action));
    }
    b
}

impl MiniPlayer {
    pub fn open(mtm: MainThreadMarker, tab_id: &str, web_view: Retained<WKWebView>, target: &objc2::runtime::AnyObject) -> Self {
        // Bottom-right of the current screen
        let screen = NSScreen::mainScreen(mtm).map(|s| s.visibleFrame()).unwrap_or(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1440.0, 900.0)));
        let frame = CGRect::new(
            CGPoint::new(screen.origin.x + screen.size.width - W - 24.0, screen.origin.y + 24.0),
            CGSize::new(W, H),
        );
        let panel = {
            NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless | NSWindowStyleMask::Resizable | NSWindowStyleMask::NonactivatingPanel,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        panel.setLevel(3); // floating
        panel.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary);
        panel.setHidesOnDeactivate(false);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setMovableByWindowBackground(true);
        panel.setContentAspectRatio(CGSize::new(16.0, 9.0));
        panel.setMinSize(CGSize::new(240.0, 135.0));
        unsafe { panel.setReleasedWhenClosed(false) };

        let root = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), frame.size));
        root.setWantsLayer(true);
        if let Some(l) = root.layer() {
            l.setCornerRadius(14.0);
            l.setMasksToBounds(true);
        }
        theme::style_view_layer(&root, Some(&NSColor::blackColor()), None, 14.0);
        let auto = objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable;

        web_view.removeFromSuperview();
        web_view.setFrame(root.bounds());
        web_view.setAutoresizingMask(auto);
        root.addSubview(&web_view);

        let surface: Retained<MiniSurface> = unsafe { msg_send![MiniSurface::alloc(mtm), initWithFrame: root.bounds()] };
        surface.setAutoresizingMask(auto);
        root.addSubview(&surface);

        // Hover controls
        let controls = NSView::initWithFrame(NSView::alloc(mtm), root.bounds());
        controls.setAutoresizingMask(auto);
        controls.setAlphaValue(0.0);
        let close = round_btn(mtm, "x", 13.0, CGRect::new(CGPoint::new(10.0, H - 38.0), CGSize::new(28.0, 28.0)), sel!(onMiniClose:), target, "Close mini player");
        close.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewMinYMargin);
        controls.addSubview(&close);
        let ret = round_btn(mtm, "maximize-2", 13.0, CGRect::new(CGPoint::new(W - 38.0, H - 38.0), CGSize::new(28.0, 28.0)), sel!(onMiniReturn:), target, "Back to the tab");
        ret.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewMinYMargin | objc2_app_kit::NSAutoresizingMaskOptions::ViewMinXMargin);
        controls.addSubview(&ret);
        let center = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new((W - 140.0) / 2.0, (H - 44.0) / 2.0), CGSize::new(140.0, 44.0)));
        center.setAutoresizingMask(
            objc2_app_kit::NSAutoresizingMaskOptions::ViewMinXMargin
                | objc2_app_kit::NSAutoresizingMaskOptions::ViewMaxXMargin
                | objc2_app_kit::NSAutoresizingMaskOptions::ViewMinYMargin
                | objc2_app_kit::NSAutoresizingMaskOptions::ViewMaxYMargin,
        );
        center.addSubview(&round_btn(mtm, "rotate-ccw", 14.0, CGRect::new(CGPoint::new(0.0, 6.0), CGSize::new(32.0, 32.0)), sel!(onMiniBack:), target, "Back 10 seconds"));
        let play_btn = round_btn(mtm, "pause", 17.0, CGRect::new(CGPoint::new(48.0, 0.0), CGSize::new(44.0, 44.0)), sel!(onMiniToggle:), target, "Play / pause");
        center.addSubview(&play_btn);
        center.addSubview(&round_btn(mtm, "rotate-cw", 14.0, CGRect::new(CGPoint::new(108.0, 6.0), CGSize::new(32.0, 32.0)), sel!(onMiniFwd:), target, "Forward 10 seconds"));
        controls.addSubview(&center);
        let progress_track = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(12.0, 10.0), CGSize::new(W - 24.0, 3.0)));
        progress_track.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable);
        theme::style_view_layer(&progress_track, Some(&NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.25)), None, 1.5);
        let progress = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 3.0)));
        theme::style_view_layer(&progress, Some(&NSColor::whiteColor()), None, 1.5);
        progress_track.addSubview(&progress);
        controls.addSubview(&progress_track);
        root.addSubview(&controls);

        panel.setContentView(Some(&root));
        panel.orderFrontRegardless();
        crate::anim::pop_in(&root, 0.9, 0.24);

        Self {
            panel,
            tab_id: tab_id.to_string(),
            web_view,
            controls,
            progress,
            progress_track,
            play_btn,
            _surface: surface.into_super(),
        }
    }

    pub fn set_hover(&self, on: bool) {
        let c = self.controls.clone();
        crate::anim::animate(0.18, move || {
            use objc2_app_kit::NSAnimatablePropertyContainer;
            c.animator().setAlphaValue(if on { 1.0 } else { 0.0 });
        }, None);
    }

    /// Updates the progress line and play icon from a `control_js` JSON result.
    pub fn update(&self, json: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
        let (t, d) = (v["t"].as_f64().unwrap_or(0.0), v["d"].as_f64().unwrap_or(0.0));
        let w = self.progress_track.frame().size.width;
        let frac = if d > 0.0 && d.is_finite() { (t / d).clamp(0.0, 1.0) } else { 0.0 };
        self.progress.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w * frac, 3.0)));
        let paused = v["paused"].as_bool().unwrap_or(false);
        self.play_btn.setImage(icons::icon(if paused { "play" } else { "pause" }, 17.0).as_deref());
    }

    /// Hands the web view back (caller re-attaches it) and closes the window.
    pub fn close(self) -> (String, Retained<WKWebView>) {
        self.web_view.removeFromSuperview();
        self.panel.orderOut(None);
        (self.tab_id, self.web_view)
    }
}
