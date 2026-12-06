//! Site mods: alternative UIs per site (e.g. YouTube Theater, X Calm, a clean Hacker News).
//! Each site has a "style" choice stored per site key: "off", "focus" (the configurable
//! YouTube/X focus mods) or the id of one of the built-in mods below.

pub struct SiteMod {
    pub id: &'static str,
    pub name: &'static str,
    /// Comma-separated host patterns; the first is the site key used for the saved choice.
    pub hosts: &'static str,
    pub icon: &'static str,
    pub description: &'static str,
    pub css: &'static str,
    pub js: &'static str,
    /// Also apply the site's Focus style (e.g. Cinema only restyles watch pages)
    pub keep_focus: bool,
}

impl SiteMod {
    pub fn site_key(&self) -> &'static str {
        self.hosts.split(',').next().unwrap_or("").trim()
    }
}

/// Sites that have the configurable "Focus" style (YouTube / X)
pub const FOCUS_SITES: &[(&str, &str)] = &[("youtube.com", "youtube.com, m.youtube.com"), ("x.com", "x.com, twitter.com")];

pub static SITE_MODS: &[SiteMod] = &[
    SiteMod {
        id: "yt-cinema",
        name: "Cinema",
        hosts: "youtube.com, m.youtube.com",
        icon: "tv",
        description: "Just the video with Velox's own floating player",
        css: r#"
html[data-velox-cinema], html[data-velox-cinema] body, html[data-velox-cinema] ytd-app,
html[data-velox-cinema] ytd-page-manager, html[data-velox-cinema] ytd-watch-flexy { background: #000 !important; overflow: hidden !important; }
html[data-velox-cinema] #masthead-container, html[data-velox-cinema] #below, html[data-velox-cinema] #secondary,
html[data-velox-cinema] tp-yt-app-drawer, html[data-velox-cinema] ytd-mini-guide-renderer, html[data-velox-cinema] #chat,
html[data-velox-cinema] ytd-engagement-panel-section-list-renderer, html[data-velox-cinema] .ytp-endscreen-content,
html[data-velox-cinema] .ytp-ce-element, html[data-velox-cinema] .ytp-paid-content-overlay,
html[data-velox-cinema] .ytp-chrome-top, html[data-velox-cinema] .ytp-chrome-bottom, html[data-velox-cinema] .ytp-gradient-top,
html[data-velox-cinema] .ytp-gradient-bottom, html[data-velox-cinema] .ytp-large-play-button, html[data-velox-cinema] .ytp-pause-overlay,
html[data-velox-cinema] .ytp-watermark, html[data-velox-cinema] .ytp-suggested-action, html[data-velox-cinema] .ytp-bezel { display: none !important; }
html[data-velox-cinema] ytd-page-manager { margin: 0 !important; }
html[data-velox-cinema] #movie_player {
  position: fixed !important; top: 72px !important; bottom: 132px !important; left: 0 !important; right: 0 !important;
  width: 100vw !important; height: calc(100vh - 204px) !important; z-index: 1000 !important; background: #000 !important;
}
html[data-velox-cinema-full] #movie_player { top: 0 !important; bottom: 0 !important; height: 100vh !important; }
html[data-velox-cinema] #movie_player .html5-video-container, html[data-velox-cinema] #movie_player video {
  width: 100% !important; height: 100% !important; left: 0 !important; top: 0 !important; object-fit: contain !important;
}
html[data-velox-cinema] .ytp-caption-window-bottom { margin-bottom: 8px !important; }
#velox-cinema { all: initial; }
#velox-cinema * { box-sizing: border-box; font-family: -apple-system, BlinkMacSystemFont, "Inter", system-ui, sans-serif; -webkit-user-select: none; user-select: none; }
#velox-cinema .vc-glass {
  position: fixed; z-index: 2147483646; color: #f4f4f6;
  background: rgba(22, 22, 24, .72); -webkit-backdrop-filter: blur(24px) saturate(1.5); backdrop-filter: blur(24px) saturate(1.5);
  box-shadow: 0 10px 40px rgba(0, 0, 0, .45), inset 0 0 0 .5px rgba(255, 255, 255, .08);
  transition: opacity .25s ease, transform .25s ease;
}
#velox-cinema button { all: unset; display: flex; align-items: center; justify-content: center; cursor: pointer; color: #f4f4f6; border-radius: 16px; transition: background .15s ease, color .15s ease; }
#velox-cinema button:hover { background: rgba(255, 255, 255, .12); }
#velox-cinema .vc-back { top: 16px; left: 16px; width: 40px; height: 40px; border-radius: 20px; display: flex; align-items: center; justify-content: center; cursor: pointer; }
#velox-cinema .vc-bar { bottom: 24px; left: 50%; transform: translateX(-50%); width: min(860px, 94vw); border-radius: 24px; padding: 10px 12px 10px; }
#velox-cinema .vc-track { position: relative; height: 16px; margin: 0 6px 6px; cursor: pointer; display: flex; align-items: center; }
#velox-cinema .vc-rail { position: absolute; left: 0; right: 0; height: 4px; border-radius: 2px; background: rgba(255, 255, 255, .16); transition: height .15s ease; overflow: hidden; }
#velox-cinema .vc-track:hover .vc-rail { height: 6px; border-radius: 3px; }
#velox-cinema .vc-buf { position: absolute; left: 0; top: 0; bottom: 0; background: rgba(255, 255, 255, .22); }
#velox-cinema .vc-fill { position: absolute; left: 0; top: 0; bottom: 0; background: #f4f4f6; }
#velox-cinema .vc-knob { position: absolute; width: 12px; height: 12px; margin-left: -6px; border-radius: 6px; background: #fff; box-shadow: 0 1px 4px rgba(0,0,0,.4); opacity: 0; transition: opacity .15s ease; }
#velox-cinema .vc-track:hover .vc-knob, #velox-cinema .vc-track.drag .vc-knob { opacity: 1; }
#velox-cinema .vc-tip { position: absolute; bottom: 20px; transform: translateX(-50%); padding: 3px 8px; border-radius: 8px; background: rgba(0,0,0,.75); font-size: 11.5px; font-variant-numeric: tabular-nums; opacity: 0; pointer-events: none; transition: opacity .12s ease; color: #fff; }
#velox-cinema .vc-track:hover .vc-tip { opacity: 1; }
#velox-cinema .vc-row { position: relative; display: flex; align-items: center; height: 40px; gap: 4px; }
#velox-cinema .vc-left { display: flex; align-items: center; gap: 10px; min-width: 0; flex: 1; }
#velox-cinema .vc-center { position: absolute; left: 50%; transform: translateX(-50%); display: flex; align-items: center; gap: 6px; }
#velox-cinema .vc-right { display: flex; align-items: center; gap: 2px; flex: 1; justify-content: flex-end; }
#velox-cinema .vc-av { width: 32px; height: 32px; border-radius: 16px; object-fit: cover; background: #2a2a2e; flex: none; }
#velox-cinema .vc-name { font-size: 13.5px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 190px; color: #f4f4f6; text-decoration: none; cursor: pointer; }
#velox-cinema .vc-ic { width: 34px; height: 34px; }
#velox-cinema .vc-play { width: 44px; height: 44px; border-radius: 22px; background: #f4f4f6; color: #111113; }
#velox-cinema .vc-play:hover { background: #fff; }
#velox-cinema .vc-play svg { fill: currentColor; stroke: none; }
#velox-cinema .vc-time { font-size: 12px; font-variant-numeric: tabular-nums; color: rgba(244,244,246,.7); padding: 0 8px; white-space: nowrap; }
#velox-cinema .vc-like { height: 32px; padding: 0 12px 0 10px; gap: 6px; font-size: 12.5px; font-weight: 600; background: rgba(255,255,255,.1); margin-right: 4px; }
#velox-cinema .vc-like.on { background: #f4f4f6; color: #111113; }
#velox-cinema .vc-like.on svg { fill: #111113; }
#velox-cinema .vc-speed { width: auto; min-width: 34px; height: 34px; padding: 0 6px; font-size: 12px; font-weight: 600; font-variant-numeric: tabular-nums; }
#velox-cinema .vc-on { color: #fff; background: rgba(255,255,255,.16); }
#velox-cinema .vc-vol { display: flex; align-items: center; }
#velox-cinema .vc-vol input { -webkit-appearance: none; appearance: none; width: 0; opacity: 0; height: 4px; border-radius: 2px; background: rgba(255,255,255,.25); transition: width .2s ease, opacity .2s ease, margin .2s ease; margin: 0; }
#velox-cinema .vc-vol:hover input { width: 72px; opacity: 1; margin: 0 8px 0 2px; }
#velox-cinema .vc-vol input::-webkit-slider-thumb { -webkit-appearance: none; width: 12px; height: 12px; border-radius: 6px; background: #fff; }
#velox-cinema svg { width: 18px; height: 18px; stroke: currentColor; fill: none; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; flex: none; }
#velox-cinema .vc-play svg { width: 20px; height: 20px; }
html[data-velox-cinema-idle] #velox-cinema .vc-glass { opacity: 0; pointer-events: none; }
html[data-velox-cinema-idle] #velox-cinema .vc-bar { transform: translateX(-50%) translateY(10px); }
html[data-velox-cinema-idle], html[data-velox-cinema-idle] * { cursor: none !important; }

/* ---- Cinema on the front page, search and other pages ---- */
html[data-velox-yt], html[data-velox-yt] body, html[data-velox-yt] ytd-app { background: #0f0f0f !important; }
html[data-velox-yt] #masthead-container, html[data-velox-yt] tp-yt-app-drawer, html[data-velox-yt] ytd-mini-guide-renderer,
html[data-velox-yt] #guide, html[data-velox-yt] ytd-feed-filter-chip-bar-renderer, html[data-velox-yt] #chips-wrapper,
html[data-velox-yt] ytd-rich-section-renderer, html[data-velox-yt] ytd-ad-slot-renderer, html[data-velox-yt] ytd-in-feed-ad-layout-renderer,
html[data-velox-yt] ytd-statement-banner-renderer, html[data-velox-yt] ytd-banner-promo-renderer, html[data-velox-yt] #big-yoodle { display: none !important; }
html[data-velox-yt] ytd-app { --ytd-masthead-height: 0px !important; }
html[data-velox-yt] ytd-page-manager { margin-left: 0 !important; margin-top: 0 !important; }
html[data-velox-yt] ytd-browse, html[data-velox-yt] ytd-search { padding-top: 80px !important; }
html[data-velox-yt] ytd-thumbnail, html[data-velox-yt] ytd-thumbnail img, html[data-velox-yt] yt-thumbnail-view-model,
html[data-velox-yt] .yt-lockup-view-model-wiz__content-image, html[data-velox-yt] yt-image img { border-radius: 14px !important; }
html[data-velox-yt="home"] ytd-browse[page-subtype="home"]::after { content: none !important; }
html[data-velox-yt="home"] ytd-rich-grid-renderer { max-width: 1320px; margin: 0 auto !important; }
html[data-velox-yt="search"] ytd-two-column-search-results-renderer { max-width: 980px !important; margin: 0 auto !important; padding: 0 24px; }
html[data-velox-yt="search"] ytd-two-column-search-results-renderer #primary { max-width: 980px !important; }
html[data-velox-yt="search"] ytd-search-header-renderer, html[data-velox-yt="search"] ytd-search-sub-menu-renderer,
html[data-velox-yt="search"] ytd-shelf-renderer, html[data-velox-yt="search"] ytd-horizontal-card-list-renderer,
html[data-velox-yt="search"] ytd-reel-shelf-renderer, html[data-velox-yt="search"] grid-shelf-view-model,
html[data-velox-yt="search"] ytd-search-pyv-renderer, html[data-velox-yt="search"] ytd-promoted-sparkles-web-renderer,
html[data-velox-yt="search"] ytd-video-renderer .metadata-snippet-container, html[data-velox-yt="search"] ytd-video-renderer #description-text,
html[data-velox-yt="search"] ytd-video-renderer ytd-badge-supported-renderer, html[data-velox-yt="search"] ytd-video-renderer #expandable-metadata,
html[data-velox-yt="search"] ytd-background-promo-renderer, html[data-velox-yt="search"] ytd-message-renderer,
html[data-velox-yt="search"] yt-official-card-view-model, html[data-velox-yt="search"] ytd-clarification-renderer,
html[data-velox-yt="search"] ytd-info-panel-container-renderer { display: none !important; }
/* Search: two-column grid, title + stats on the thumbnail */
html[data-velox-yt="search"] ytd-two-column-search-results-renderer, html[data-velox-yt="search"] ytd-two-column-search-results-renderer #primary { max-width: 1180px !important; }
html[data-velox-yt="search"] ytd-item-section-renderer > #contents { display: grid !important; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 22px 20px; }
html[data-velox-yt="search"] ytd-item-section-renderer > #contents > :not(ytd-video-renderer) { grid-column: 1 / -1; }
html[data-velox-yt="search"] ytd-video-renderer { margin: 0 !important; max-width: none !important; }
html[data-velox-yt="search"] ytd-video-renderer #dismissible { display: block !important; position: relative !important; border-radius: 16px; overflow: hidden; background: #1a1a1a; }
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail, html[data-velox-yt="search"] ytd-video-renderer #dismissible > ytd-thumbnail[size] { width: 100% !important; max-width: none !important; min-width: 0 !important; margin: 0 !important; flex: none !important; }
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail a#thumbnail { width: 100% !important; height: auto !important; aspect-ratio: 16 / 9; display: block !important; }
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail a#thumbnail yt-image, html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail a#thumbnail img { width: 100% !important; height: 100% !important; object-fit: cover !important; }
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail, html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail img,
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail #thumbnail { border-radius: 0 !important; }
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail img { transition: transform .4s cubic-bezier(.3,.7,.3,1); }
html[data-velox-yt="search"] ytd-video-renderer:hover ytd-thumbnail img { transform: scale(1.03); }
html[data-velox-yt="search"] ytd-video-renderer .text-wrapper { position: absolute !important; left: 0; right: 0; bottom: 0; max-width: none !important; margin: 0 !important;
  padding: 56px 16px 13px !important; background: linear-gradient(to bottom, rgba(0,0,0,0), rgba(0,0,0,.55) 40%, rgba(0,0,0,.88)); pointer-events: none; z-index: 2; }
html[data-velox-yt="search"] ytd-video-renderer #meta, html[data-velox-yt="search"] ytd-video-renderer #title-wrapper { margin: 0 !important; padding: 0 !important; }
html[data-velox-yt="search"] ytd-video-renderer #video-title { color: #fff !important; font-size: 15.5px !important; line-height: 1.35 !important; font-weight: 600 !important;
  max-height: none !important; display: -webkit-box !important; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; text-shadow: 0 1px 8px rgba(0,0,0,.4); }
html[data-velox-yt="search"] ytd-video-renderer ytd-video-meta-block, html[data-velox-yt="search"] ytd-video-renderer #metadata-line { margin-top: 4px !important; }
html[data-velox-yt="search"] ytd-video-renderer #metadata-line span, html[data-velox-yt="search"] ytd-video-renderer #channel-info #channel-name,
html[data-velox-yt="search"] ytd-video-renderer #channel-info #channel-name * { color: rgba(255,255,255,.72) !important; font-size: 12.5px !important; line-height: 1.4 !important; }
html[data-velox-yt="search"] ytd-video-renderer #channel-info { display: flex !important; padding: 2px 0 0 !important; margin: 0 !important; }
html[data-velox-yt="search"] ytd-video-renderer #channel-info #avatar, html[data-velox-yt="search"] ytd-video-renderer #channel-info #channel-thumbnail,
html[data-velox-yt="search"] ytd-video-renderer #menu, html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail-overlay-now-playing-renderer,
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail-overlay-toggle-button-renderer, html[data-velox-yt="search"] ytd-video-renderer #mouseover-overlay,
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail-overlay-hover-text-renderer { display: none !important; }
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail-overlay-time-status-renderer { top: 10px !important; bottom: auto !important; right: 10px !important; margin: 0 !important; z-index: 3; }
html[data-velox-yt="search"] ytd-video-renderer ytd-thumbnail-overlay-time-status-renderer .badge-shape-wiz, html[data-velox-yt="search"] ytd-video-renderer badge-shape { border-radius: 8px !important; background: rgba(0,0,0,.6) !important; -webkit-backdrop-filter: blur(10px); backdrop-filter: blur(10px); }
html[data-velox-yt="search"] ytd-channel-renderer { padding: 8px 0 !important; }
html[data-velox-yt="home"] ytd-rich-grid-renderer { --ytd-rich-grid-items-per-row: 2 !important; --ytd-rich-grid-posts-per-row: 2 !important; }

#velox-ytb { position: fixed; inset: 0; pointer-events: none; z-index: 2147483000; font: 14px/1.4 -apple-system, BlinkMacSystemFont, system-ui, sans-serif; -webkit-font-smoothing: antialiased; color: #f1f1f1; }
#velox-ytb .g { position: absolute; pointer-events: auto; display: flex; align-items: center; background: rgba(32,32,34,.72); -webkit-backdrop-filter: blur(24px) saturate(1.6); backdrop-filter: blur(24px) saturate(1.6);
  box-shadow: 0 0 0 .5px rgba(255,255,255,.1), 0 8px 30px rgba(0,0,0,.5); transition: opacity .25s ease, transform .35s cubic-bezier(.3,.7,.3,1), top .35s cubic-bezier(.3,.7,.3,1), width .35s cubic-bezier(.3,.7,.3,1), height .35s ease; }
#velox-ytb .hid { opacity: 0; pointer-events: none; }
#velox-ytb svg { width: 18px; height: 18px; stroke: currentColor; fill: none; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; flex: none; }
#velox-ytb .yb-back { top: 14px; left: 16px; width: 40px; height: 40px; border-radius: 20px; justify-content: center; cursor: pointer; }
#velox-ytb .yb-back:hover { background: rgba(60,60,64,.8); }
#velox-ytb .yb-s { top: 14px; left: 50%; transform: translateX(-50%); width: min(560px, calc(100vw - 150px)); height: 42px; border-radius: 21px; padding: 0 6px 0 16px; gap: 10px; }
#velox-ytb .yb-s.hero.with-subs { top: 22vh; }
#velox-ytb .yb-subs { position: absolute; pointer-events: auto; left: 50%; transform: translateX(-50%); top: calc(22vh + 96px); width: min(1280px, calc(100vw - 48px));
  transition: opacity .4s ease, transform .5s cubic-bezier(.3,.7,.3,1); }
#velox-ytb .yb-subs.hid { opacity: 0; pointer-events: none; transform: translateX(-50%) translateY(14px); }
#velox-ytb .yb-subs h3 { margin: 0 0 12px 4px; font-size: 14px; font-weight: 600; color: rgba(241,241,241,.85); letter-spacing: -.005em; }
#velox-ytb .yb-row { display: flex; gap: 14px; overflow-x: auto; scroll-snap-type: x mandatory; scroll-behavior: smooth; padding: 4px 4px 10px; scrollbar-width: none;
  -webkit-mask-image: linear-gradient(to right, transparent 0, #000 24px, #000 calc(100% - 24px), transparent 100%); mask-image: linear-gradient(to right, transparent 0, #000 24px, #000 calc(100% - 24px), transparent 100%); }
#velox-ytb .yb-row::-webkit-scrollbar { display: none; }
#velox-ytb .yb-card { position: relative; flex: none; width: 300px; aspect-ratio: 16 / 9; border-radius: 14px; overflow: hidden; background: #1c1c1e; cursor: pointer; scroll-snap-align: start;
  transition: transform .3s cubic-bezier(.3,.7,.3,1), box-shadow .3s ease; }
#velox-ytb .yb-card:hover { transform: translateY(-3px); box-shadow: 0 12px 30px rgba(0,0,0,.5); }
#velox-ytb .yb-card img { width: 100%; height: 100%; object-fit: cover; display: block; transition: transform .4s cubic-bezier(.3,.7,.3,1); }
#velox-ytb .yb-card:hover img { transform: scale(1.04); }
#velox-ytb .yb-card .ov { position: absolute; left: 0; right: 0; bottom: 0; padding: 40px 12px 10px; background: linear-gradient(to bottom, rgba(0,0,0,0), rgba(0,0,0,.6) 45%, rgba(0,0,0,.9)); }
#velox-ytb .yb-card .t { color: #fff; font-size: 13.5px; font-weight: 600; line-height: 1.3; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
#velox-ytb .yb-card .m { color: rgba(255,255,255,.7); font-size: 12px; margin-top: 3px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
#velox-ytb .yb-card .d { position: absolute; top: 8px; right: 8px; padding: 2px 6px; border-radius: 7px; background: rgba(0,0,0,.6); -webkit-backdrop-filter: blur(10px); backdrop-filter: blur(10px);
  color: #fff; font-size: 11.5px; font-weight: 600; font-variant-numeric: tabular-nums; }
#velox-ytb .yb-arrow { position: absolute; top: calc(50% + 12px); transform: translateY(-50%); width: 38px; height: 38px; border-radius: 19px; display: flex; align-items: center; justify-content: center;
  background: rgba(32,32,34,.8); -webkit-backdrop-filter: blur(20px); backdrop-filter: blur(20px); box-shadow: 0 0 0 .5px rgba(255,255,255,.12), 0 6px 20px rgba(0,0,0,.5);
  cursor: pointer; opacity: 0; transition: opacity .2s ease; z-index: 2; color: #f1f1f1; }
#velox-ytb .yb-subs:hover .yb-arrow { opacity: 1; }
#velox-ytb .yb-arrow.l { left: -10px; } #velox-ytb .yb-arrow.r { right: -10px; }
#velox-ytb .yb-arrow[disabled] { opacity: 0 !important; pointer-events: none; }
#velox-ytb .yb-s.hero { top: 36vh; width: min(640px, calc(100vw - 80px)); height: 56px; border-radius: 28px; padding-left: 22px; }
#velox-ytb .yb-s svg { opacity: .6; }
#velox-ytb .yb-s .yt { width: 26px; height: 18px; border-radius: 5px; background: #FF0033; display: flex; align-items: center; justify-content: center; flex: none; }
#velox-ytb .yb-s .yt svg { width: 10px; height: 10px; fill: #fff; stroke: none; opacity: 1; }
#velox-ytb .yb-s input { all: unset; flex: 1; min-width: 0; height: 100%; font-size: 15px; color: #f1f1f1; }
#velox-ytb .yb-s.hero input { font-size: 18px; }
#velox-ytb .yb-s input::placeholder { color: rgba(241,241,241,.45); }
#velox-ytb .go { all: unset; width: 32px; height: 32px; border-radius: 16px; background: #f1f1f1; color: #0f0f0f; display: flex; align-items: center; justify-content: center; flex: none; cursor: pointer;
  transition: opacity .2s ease, transform .3s cubic-bezier(.3,.7,.3,1), background .15s ease; }
#velox-ytb .go:hover { background: #fff; }
#velox-ytb .go svg { width: 16px; height: 16px; opacity: 1 !important; }
#velox-ytb .yb-s.hero .go { width: 42px; height: 42px; border-radius: 21px; }
#velox-ytb .yb-b { top: 14px; right: 16px; width: 40px; height: 40px; border-radius: 20px; overflow: hidden; transition: opacity .25s ease; }
#velox-ytb .yb-b .ic { all: unset; width: 40px; height: 40px; flex: none; display: flex; align-items: center; justify-content: center; cursor: pointer; }
#velox-ytb .yb-b input { all: unset; flex: 1; min-width: 0; width: 0; opacity: 0; font-size: 14.5px; color: #f1f1f1; transition: opacity .2s ease .1s; }
#velox-ytb .yb-b input::placeholder { color: rgba(241,241,241,.45); }
#velox-ytb .yb-b .go { opacity: 0; transform: scale(.5); margin-right: 4px; pointer-events: none; }
#velox-ytb .yb-b.open { width: min(380px, calc(100vw - 120px)); }
#velox-ytb .yb-b.open input { opacity: 1; }
#velox-ytb .yb-b.open .go { opacity: 1; transform: none; pointer-events: auto; }
"#,
        js: r#"
if (!window.__veloxCinema) {
  window.__veloxCinema = 1;
  const ICONS = {"play":[["path",{"d":"M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z"}]],"chevron-right":[["path",{"d":"m9 18 6-6-6-6"}]],"pause":[["rect",{"x":"14","y":"3","width":"5","height":"18","rx":"1"}],["rect",{"x":"5","y":"3","width":"5","height":"18","rx":"1"}]],"rotate-ccw":[["path",{"d":"M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"}],["path",{"d":"M3 3v5h5"}]],"rotate-cw":[["path",{"d":"M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"}],["path",{"d":"M21 3v5h-5"}]],"volume-2":[["path",{"d":"M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"}],["path",{"d":"M16 9a5 5 0 0 1 0 6"}],["path",{"d":"M19.364 18.364a9 9 0 0 0 0-12.728"}]],"volume-1":[["path",{"d":"M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"}],["path",{"d":"M16 9a5 5 0 0 1 0 6"}]],"volume-x":[["path",{"d":"M11 4.702a.7.7 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.7.7 0 0 0 11 19.298z"}],["path",{"d":"m16.5 14.5 5-5"}],["path",{"d":"m16.5 9.5 5 5"}]],"captions":[["rect",{"width":"18","height":"14","x":"3","y":"5","rx":"2","ry":"2"}],["path",{"d":"M7 15h4m4 0h2M7 11h2m4 0h4"}]],"picture-in-picture-2":[["path",{"d":"M21 9V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v10c0 1.1.9 2 2 2h4"}],["rect",{"width":"10","height":"7","x":"12","y":"13","rx":"2"}]],"maximize":[["path",{"d":"M8 3H5a2 2 0 0 0-2 2v3"}],["path",{"d":"M21 8V5a2 2 0 0 0-2-2h-3"}],["path",{"d":"M3 16v3a2 2 0 0 0 2 2h3"}],["path",{"d":"M16 21h3a2 2 0 0 0 2-2v-3"}]],"minimize":[["path",{"d":"M8 3v3a2 2 0 0 1-2 2H3"}],["path",{"d":"M21 8h-3a2 2 0 0 1-2-2V3"}],["path",{"d":"M3 16h3a2 2 0 0 1 2 2v3"}],["path",{"d":"M16 21v-3a2 2 0 0 1 2-2h3"}]],"chevron-left":[["path",{"d":"m15 18-6-6 6-6"}]],"thumbs-up":[["path",{"d":"M15 5.88 14 10h5.83a2 2 0 0 1 1.92 2.56l-2.33 8A2 2 0 0 1 17.5 22H4a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2h2.76a2 2 0 0 0 1.79-1.11L12 2a3.13 3.13 0 0 1 3 3.88"}],["path",{"d":"M7 10v12"}]],"gauge":[["path",{"d":"m12 14 4-4"}],["path",{"d":"M3.34 19a10 10 0 1 1 17.32 0"}]]};
  const ID = 'velox-cinema';
  const NS = 'http://www.w3.org/2000/svg';
  const isWatch = () => location.pathname === '/watch';
  const video = () => document.querySelector('#movie_player video');
  const likeBtn = () => document.querySelector('like-button-view-model button, #segmented-like-button button, ytd-toggle-button-renderer#like-button button');
  const fmt = s => { if (!isFinite(s)) return '0:00'; s = Math.max(0, Math.floor(s)); const h = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60), x = String(s % 60).padStart(2, '0'); return h ? `${h}:${String(m).padStart(2, '0')}:${x}` : `${m}:${x}`; };
  const el = (tag, cls, parent) => { const e = document.createElement(tag); if (cls) e.className = cls; if (parent) parent.appendChild(e); return e; };
  const setIcon = (btn, name) => {
    if (btn.dataset.icon === name) return; btn.dataset.icon = name;
    const old = btn.querySelector('svg'); if (old) old.remove();
    const svg = document.createElementNS(NS, 'svg'); svg.setAttribute('viewBox', '0 0 24 24');
    for (const [tag, attrs] of (ICONS[name] || [])) { const n = document.createElementNS(NS, tag); for (const k in attrs) n.setAttribute(k, attrs[k]); svg.appendChild(n); }
    btn.insertBefore(svg, btn.firstChild);
  };
  const btn = (parent, cls, icon, title, onClick) => { const b = el('button', cls, parent); if (icon) setIcon(b, icon); if (title) b.title = title; b.onclick = e => { e.stopPropagation(); onClick(e); }; return b; };
  const isFull = () => !!(document.fullscreenElement || document.webkitFullscreenElement);
  const toggleFull = () => {
    if (isFull()) (document.exitFullscreen || document.webkitExitFullscreen).call(document);
    else (document.documentElement.requestFullscreen || document.documentElement.webkitRequestFullscreen).call(document.documentElement);
  };
  let ui, refs = {};
  const build = () => {
    const html = document.documentElement;
    ui = document.getElementById(ID);
    if (!isWatch()) { html.removeAttribute('data-velox-cinema'); html.removeAttribute('data-velox-cinema-idle'); if (ui) ui.remove(); return; }
    html.setAttribute('data-velox-cinema', '');
    if (!ui) {
      ui = el('div'); ui.id = ID;
      const back = el('div', 'vc-glass vc-back', ui); setIcon(back, 'chevron-left'); back.title = 'Back';
      back.onclick = () => { if (isFull()) toggleFull(); if (history.length > 1) history.back(); else location.href = '/'; };
      const bar = el('div', 'vc-glass vc-bar', ui);
      // Progress
      const track = el('div', 'vc-track', bar);
      const rail = el('div', 'vc-rail', track);
      refs.buf = el('div', 'vc-buf', rail);
      refs.fill = el('div', 'vc-fill', rail);
      refs.knob = el('div', 'vc-knob', track);
      refs.tip = el('div', 'vc-tip', track);
      const seekAt = (ev, commit) => {
        const r = track.getBoundingClientRect(); const v = video(); if (!v || !v.duration) return;
        const f = Math.min(1, Math.max(0, (ev.clientX - r.left) / r.width));
        refs.tip.style.left = (f * 100) + '%'; refs.tip.textContent = fmt(f * v.duration);
        if (commit) { v.currentTime = f * v.duration; tick(); }
      };
      track.addEventListener('pointermove', e => seekAt(e, track.classList.contains('drag')));
      track.addEventListener('pointerdown', e => { track.setPointerCapture(e.pointerId); track.classList.add('drag'); seekAt(e, true); });
      track.addEventListener('pointerup', e => { track.classList.remove('drag'); track.releasePointerCapture(e.pointerId); });
      // Row
      const row = el('div', 'vc-row', bar);
      const left = el('div', 'vc-left', row);
      refs.av = el('img', 'vc-av', left); refs.av.alt = '';
      refs.name = el('a', 'vc-name', left);
      refs.name.onclick = e => { e.preventDefault(); if (refs.name.href) location.href = refs.name.href; };
      const center = el('div', 'vc-center', row);
      btn(center, 'vc-ic', 'rotate-ccw', 'Back 10 seconds (J)', () => { const v = video(); if (v) v.currentTime = Math.max(0, v.currentTime - 10); });
      refs.play = btn(center, 'vc-play', 'play', 'Play (K)', () => { const v = video(); if (v) v.paused ? v.play() : v.pause(); });
      btn(center, 'vc-ic', 'rotate-cw', 'Forward 10 seconds (L)', () => { const v = video(); if (v) v.currentTime = Math.min(v.duration || 0, v.currentTime + 10); });
      const right = el('div', 'vc-right', row);
      refs.time = el('span', 'vc-time', right);
      refs.like = btn(right, 'vc-like', 'thumbs-up', 'Like', () => { const b = likeBtn(); if (b) b.click(); setTimeout(sync, 350); });
      refs.count = el('span', '', refs.like);
      const vol = el('div', 'vc-vol', right);
      refs.mute = btn(vol, 'vc-ic', 'volume-2', 'Mute (M)', () => { const v = video(); if (v) v.muted = !v.muted; tick(); });
      refs.volIn = el('input', '', vol); refs.volIn.type = 'range'; refs.volIn.min = 0; refs.volIn.max = 1; refs.volIn.step = 0.01;
      refs.volIn.oninput = () => { const v = video(); if (v) { v.volume = +refs.volIn.value; v.muted = v.volume === 0; } tick(); };
      refs.speed = btn(right, 'vc-speed', null, 'Playback speed ( [ and ] )', () => {
        const v = video(); if (!v) return; const steps = [1, 1.25, 1.5, 2, 0.75]; const i = steps.indexOf(v.playbackRate); v.playbackRate = steps[(i + 1) % steps.length]; tick();
      });
      refs.cc = btn(right, 'vc-ic', 'captions', 'Subtitles (C)', () => { const b = document.querySelector('.ytp-subtitles-button'); if (b) b.click(); setTimeout(tick, 150); });
      btn(right, 'vc-ic', 'picture-in-picture-2', 'Mini player (keeps subtitles)', () => {
        try { webkit.messageHandlers.veloxBridge.postMessage(JSON.stringify({ kind: 'mini' })); }
        catch (_) { const v = video(); if (v && v.webkitSetPresentationMode) v.webkitSetPresentationMode('picture-in-picture'); }
      });
      refs.full = btn(right, 'vc-ic', 'maximize', 'Fullscreen (F)', toggleFull);
      html.appendChild(ui);
    }
    sync(); tick();
    setTimeout(() => window.dispatchEvent(new Event('resize')), 120);
  };
  // Channel + like (slow-changing)
  const sync = () => {
    if (!ui || !refs.name) return;
    const owner = document.querySelector('ytd-video-owner-renderer');
    const data = owner && (owner.data || (owner.__data && owner.__data.data));
    const thumbs = data && data.thumbnail && data.thumbnail.thumbnails;
    const src = (thumbs && thumbs.length && thumbs[thumbs.length - 1].url) || '';
    if (src && refs.av.getAttribute('src') !== src) refs.av.src = src;
    const name = document.querySelector('ytd-watch-metadata #owner #channel-name a, ytd-video-owner-renderer #channel-name a, ytd-channel-name a');
    refs.name.textContent = name ? name.textContent.trim() : '';
    if (name) refs.name.href = name.href;
    const lb = likeBtn();
    refs.like.classList.toggle('on', !!lb && lb.getAttribute('aria-pressed') === 'true');
    let count = lb ? (lb.textContent || '').trim() : '';
    if (!count && lb) {
      const m = (lb.getAttribute('aria-label') || '').match(/\d[\d.,\s]*/);
      const n = m ? parseInt(m[0].replace(/[^\d]/g, ''), 10) : NaN;
      if (!isNaN(n)) count = new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 1 }).format(n);
    }
    refs.count.textContent = count;
  };
  // Playback state (fast-changing)
  const tick = () => {
    if (!ui || !refs.play) return;
    const v = video(); if (!v) return;
    const d = v.duration || 0, t = v.currentTime || 0;
    refs.fill.style.width = d ? (t / d * 100) + '%' : '0';
    refs.knob.style.left = d ? (t / d * 100) + '%' : '0';
    try { refs.buf.style.width = d && v.buffered.length ? (v.buffered.end(v.buffered.length - 1) / d * 100) + '%' : '0'; } catch (_) {}
    refs.time.textContent = `${fmt(t)} / ${fmt(d)}`;
    setIcon(refs.play, v.paused ? 'play' : 'pause');
    refs.play.title = v.paused ? 'Play (K)' : 'Pause (K)';
    setIcon(refs.mute, v.muted || v.volume === 0 ? 'volume-x' : v.volume < .5 ? 'volume-1' : 'volume-2');
    if (document.activeElement !== refs.volIn) refs.volIn.value = v.muted ? 0 : v.volume;
    refs.speed.textContent = (v.playbackRate || 1) + '×';
    const ccb = document.querySelector('.ytp-subtitles-button');
    refs.cc.style.display = ccb && ccb.style.display !== 'none' ? '' : 'none';
    refs.cc.classList.toggle('vc-on', !!ccb && ccb.getAttribute('aria-pressed') === 'true');
    setIcon(refs.full, isFull() ? 'minimize' : 'maximize');
    document.documentElement.toggleAttribute('data-velox-cinema-full', isFull());
  };
  // Controls fade away while playing; mouse movement brings them back
  let idleT;
  const wake = () => {
    document.documentElement.removeAttribute('data-velox-cinema-idle');
    clearTimeout(idleT);
    idleT = setTimeout(() => { const v = video(); if (isWatch() && v && !v.paused && !document.querySelector('#velox-cinema .vc-bar:hover')) document.documentElement.setAttribute('data-velox-cinema-idle', ''); }, 2500);
  };
  document.addEventListener('mousemove', wake, { passive: true });
  // Our fullscreen keeps the floating UI; Esc goes back when not fullscreen
  document.addEventListener('keydown', e => {
    if (!isWatch()) return;
    const t = e.target; if (t && (t.isContentEditable || /input|textarea/i.test(t.tagName))) return;
    if (e.key === 'f' && !e.metaKey && !e.ctrlKey) { e.preventDefault(); e.stopImmediatePropagation(); toggleFull(); }
    else if (e.key === 'Escape' && !isFull()) { const b = document.querySelector('#velox-cinema .vc-back'); if (b) b.click(); }
    wake();
  }, true);
  document.addEventListener('dblclick', e => { if (isWatch() && e.target.closest && e.target.closest('#movie_player')) { e.preventDefault(); e.stopImmediatePropagation(); toggleFull(); } }, true);
  document.addEventListener('fullscreenchange', tick);
  document.addEventListener('webkitfullscreenchange', tick);
  ['play', 'pause', 'timeupdate', 'volumechange', 'ratechange', 'durationchange', 'progress'].forEach(ev => document.addEventListener(ev, e => { if (e.target && e.target.tagName === 'VIDEO') { tick(); if (ev === 'pause') wake(); } }, true));
  window.addEventListener('yt-navigate-finish', () => { build(); wake(); });
  setInterval(() => { if (isWatch()) { if (!document.getElementById(ID)) build(); else sync(); } else build(); }, 1500);
  build(); wake();
}

if (!window.__veloxYtBrowse) {
  window.__veloxYtBrowse = 1;
  const BI = {"chevron-left":[["path",{"d":"m15 18-6-6 6-6"}]],"chevron-right":[["path",{"d":"m9 18 6-6-6-6"}]],"search":[["path",{"d":"m21 21-4.34-4.34"}],["circle",{"cx":"11","cy":"11","r":"8"}]],"play":[["path",{"d":"M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z"}]],"arrow-right":[["path",{"d":"M5 12h14"}],["path",{"d":"m12 5 7 7-7 7"}]]};
  const NS2 = 'http://www.w3.org/2000/svg';
  const bicon = n => { const s = document.createElementNS(NS2, 'svg'); s.setAttribute('viewBox', '0 0 24 24'); for (const [t, a] of BI[n]) { const e = document.createElementNS(NS2, t); for (const k in a) e.setAttribute(k, a[k]); s.appendChild(e); } return s; };
  const mk = (tag, cls) => { const e = document.createElement(tag); if (cls) e.className = cls; return e; };
  const kind = () => { const p = location.pathname; if (p === '/watch' || p.startsWith('/shorts') || p.startsWith('/embed')) return null; if (p === '/' || p === '') return 'home'; if (p === '/results') return 'search'; return 'other'; };
  const ui = mk('div'); ui.id = 'velox-ytb';
  const back = mk('div', 'g yb-back hid'); back.append(bicon('chevron-left')); back.title = 'Back';
  back.onclick = () => { if (history.length > 1) history.back(); else location.href = '/'; };
  const sbox = mk('div', 'g yb-s hid'); const logo = mk('div', 'yt'); logo.append(bicon('play'));
  const inp = mk('input'); inp.placeholder = 'Search YouTube'; inp.spellcheck = false; inp.autocomplete = 'off';
  const goY = v => { v = (v || '').trim(); if (v) location.href = '/results?search_query=' + encodeURIComponent(v).replace(/%20/g, '+'); };
  const go1 = mk('button', 'go'); go1.append(bicon('arrow-right')); go1.title = 'Search';
  go1.onclick = e => { e.stopPropagation(); goY(inp.value); };
  sbox.append(logo, inp, go1);
  sbox.onclick = () => inp.focus();
  ['keydown', 'keyup', 'keypress'].forEach(t => inp.addEventListener(t, e => e.stopPropagation()));
  inp.addEventListener('keydown', e => {
    if (e.key === 'Enter') goY(inp.value);
    if (e.key === 'Escape') inp.blur();
  });
  // Round search button (top right) that expands into a field
  const bb = mk('div', 'g yb-b hid'); const bIc = mk('button', 'ic'); bIc.append(bicon('search')); bIc.title = 'Search';
  const bIn = mk('input'); bIn.placeholder = 'Search YouTube'; bIn.spellcheck = false; bIn.autocomplete = 'off';
  const go2 = mk('button', 'go'); go2.append(bicon('arrow-right')); go2.title = 'Search';
  bb.append(bIc, bIn, go2);
  const expand = (box, input, open) => {
    if (box.classList.contains('open') === open) return;
    const from = box.getBoundingClientRect().width;
    box.classList.toggle('open', open);
    const to = box.getBoundingClientRect().width;
    try { box.animate([{ width: from + 'px' }, { width: to + 'px' }], { duration: 380, easing: 'cubic-bezier(.3,.7,.3,1)' }); } catch (_) {}
    if (open) setTimeout(() => input.focus(), 60);
  };
  bIc.onclick = () => { if (bb.classList.contains('open')) goY(bIn.value); else expand(bb, bIn, true); };
  go2.onclick = () => goY(bIn.value);
  ['keydown', 'keyup', 'keypress'].forEach(t => bIn.addEventListener(t, e => e.stopPropagation()));
  bIn.addEventListener('keydown', e => { if (e.key === 'Enter') goY(bIn.value); if (e.key === 'Escape') { bIn.value = ''; bIn.blur(); } });
  bIn.addEventListener('blur', () => setTimeout(() => { if (document.activeElement !== bIn && !bIn.value.trim()) expand(bb, bIn, false); }, 150));
  ui.append(back, sbox, bb);
  // ---- Latest from your subscriptions (slider under the start-page search) ----
  const subs = mk('div', 'yb-subs hid'); const subsH = mk('h3'); subsH.textContent = 'From your subscriptions';
  const row = mk('div', 'yb-row');
  const al = mk('div', 'yb-arrow l'); al.append(bicon('chevron-left')); const ar = mk('div', 'yb-arrow r'); ar.append(bicon('chevron-right'));
  const page = d => row.scrollBy({ left: d * row.clientWidth * 0.85, behavior: 'smooth' });
  al.onclick = () => page(-1); ar.onclick = () => page(1);
  const arrows = () => { al.toggleAttribute('disabled', row.scrollLeft < 8); ar.toggleAttribute('disabled', row.scrollLeft + row.clientWidth > row.scrollWidth - 8); };
  row.addEventListener('scroll', arrows, { passive: true });
  subs.append(subsH, al, ar, row);
  ui.append(subs);
  let subsState = 'idle'; // idle | loading | ready | none
  const txt = o => !o ? '' : (o.simpleText || o.content || (o.runs ? o.runs.map(r => r.text).join('') : ''));
  const parseFeed = data => {
    const out = []; const seen = new Set();
    const walk = (n, depth) => {
      if (!n || typeof n !== 'object' || depth > 40 || out.length >= 30) return;
      if (Array.isArray(n)) { for (const x of n) walk(x, depth + 1); return; }
      const v = n.videoRenderer || n.gridVideoRenderer;
      if (v && v.videoId && !seen.has(v.videoId)) {
        seen.add(v.videoId);
        out.push({ id: v.videoId, title: txt(v.title), ch: txt(v.ownerText || v.shortBylineText), when: txt(v.publishedTimeText), len: txt(v.lengthText) });
        return;
      }
      const l = n.lockupViewModel;
      if (l && l.contentId && (l.contentType || '').includes('VIDEO') && !seen.has(l.contentId)) {
        seen.add(l.contentId);
        const md = l.metadata && l.metadata.lockupMetadataViewModel;
        const parts = ((md && md.metadata && md.metadata.contentMetadataViewModel && md.metadata.contentMetadataViewModel.metadataRows) || [])
          .flatMap(r => (r.metadataParts || []).map(p => txt(p.text))).filter(Boolean);
        let len = '';
        JSON.stringify(l.contentImage || {}).replace(/"text":"(\d{1,2}(?:[:.]\d{2}){1,2})"/, (_, t) => { len = t; return _; });
        out.push({ id: l.contentId, title: txt(md && md.title), ch: parts[0] || '', when: parts[parts.length - 1] || '', len });
        return;
      }
      for (const k in n) walk(n[k], depth + 1);
    };
    walk(data, 0);
    return out;
  };
  const renderSubs = list => {
    row.replaceChildren();
    for (const v of list.slice(0, 24)) {
      const c = mk('div', 'yb-card'); c.title = v.title;
      const img = mk('img'); img.loading = 'lazy'; img.alt = ''; img.src = 'https://i.ytimg.com/vi/' + v.id + '/hq720.jpg';
      img.onerror = () => { if (!img.dataset.fb) { img.dataset.fb = 1; img.src = 'https://i.ytimg.com/vi/' + v.id + '/mqdefault.jpg'; } };
      const ov = mk('div', 'ov'); const t = mk('div', 't'); t.textContent = v.title; const m = mk('div', 'm'); m.textContent = [v.ch, v.when].filter(Boolean).join(' · ');
      ov.append(t, m); c.append(img, ov);
      if (v.len) { const d = mk('div', 'd'); d.textContent = v.len; c.append(d); }
      c.onclick = () => { location.href = '/watch?v=' + v.id; };
      row.append(c);
    }
    setTimeout(arrows, 50);
  };
  const loadSubs = () => {
    if (subsState !== 'idle') return;
    subsState = 'loading';
    try {
      const cached = JSON.parse(sessionStorage.getItem('vxSubs') || 'null');
      if (cached && Date.now() - cached.t < 10 * 60 * 1000 && cached.list.length) { renderSubs(cached.list); subsState = 'ready'; return; }
    } catch (_) {}
    fetch('/feed/subscriptions', { credentials: 'include' }).then(r => r.text()).then(html => {
      const m = html.match(/var ytInitialData = (\{.*?\});<\/script>/s) || html.match(/ytInitialData"?\]?\s*=\s*(\{.*?\});\s*<\/script>/s);
      const list = m ? parseFeed(JSON.parse(m[1])) : [];
      if (!list.length) { subsState = 'none'; return; }
      try { sessionStorage.setItem('vxSubs', JSON.stringify({ t: Date.now(), list })); } catch (_) {}
      renderSubs(list); subsState = 'ready';
    }).catch(() => { subsState = 'none'; });
  };
  document.addEventListener('keydown', e => {
    if (e.key === '/' && kind() && document.activeElement !== inp && document.activeElement !== bIn && !/INPUT|TEXTAREA/.test((document.activeElement || {}).tagName || '')) {
      e.preventDefault(); e.stopImmediatePropagation();
      if (!sbox.classList.contains('hid')) { inp.focus(); inp.select(); } else expand(bb, bIn, true);
    }
  }, true);
  const tickB = () => {
    if (!document.body) return;
    const k = kind(); const html = document.documentElement;
    if (!k) { html.removeAttribute('data-velox-yt'); back.classList.add('hid'); sbox.classList.add('hid'); bb.classList.add('hid'); subs.classList.add('hid'); return; }
    if (!ui.isConnected) document.body.append(ui);
    if (html.getAttribute('data-velox-yt') !== k) html.setAttribute('data-velox-yt', k);
    if (!html.hasAttribute('dark')) html.setAttribute('dark', '');
    const grid = document.querySelector('ytd-browse[page-subtype="home"] ytd-rich-grid-renderer');
    const feedHidden = !grid || getComputedStyle(grid).display === 'none' || !grid.querySelector('ytd-rich-item-renderer');
    const hero = k === 'home' && feedHidden;
    sbox.classList.toggle('hero', hero);
    if (hero) loadSubs();
    const showSubs = hero && subsState === 'ready';
    sbox.classList.toggle('with-subs', showSubs);
    subs.classList.toggle('hid', !showSubs);
    // Open field on search (shows the query) and the calm start page; a round button elsewhere
    const field = k === 'search' || hero;
    sbox.classList.toggle('hid', !field);
    bb.classList.toggle('hid', field);
    back.classList.toggle('hid', k === 'home');
    const q = k === 'search' ? (new URLSearchParams(location.search).get('search_query') || '') : '';
    if (document.activeElement !== inp && inp.dataset.q !== q) { inp.value = q; inp.dataset.q = q; }
  };
  window.addEventListener('yt-navigate-finish', tickB);
  setInterval(tickB, 500); tickB();
}
"#,
        keep_focus: true,
    },
    SiteMod {
        id: "yt-theater",
        name: "Theater",
        hosts: "youtube.com, m.youtube.com",
        icon: "clapperboard",
        description: "Big video on a dark stage, nothing else",
        css: r#"
html, body, ytd-app, ytd-page-manager, ytd-watch-flexy, #columns, #below { background: #0b0b0c !important; }
ytd-watch-flexy #secondary, ytd-watch-flexy #comments, ytd-watch-flexy #related,
ytd-merch-shelf-renderer, ytd-watch-metadata #actions, ytd-watch-metadata #owner-sub-count,
.ytp-endscreen-content, .ytp-ce-element, ytd-engagement-panel-section-list-renderer,
ytd-reel-shelf-renderer, ytd-rich-shelf-renderer[is-shorts], #chat { display: none !important; }
ytd-watch-flexy #full-bleed-container { height: calc(100vh - 120px) !important; max-height: none !important; background: #000 !important; }
ytd-watch-flexy #primary { max-width: 1180px !important; margin: 0 auto !important; }
ytd-watch-metadata h1, ytd-watch-metadata #description, ytd-watch-metadata a, #info { color: #e9e9ec !important; }
#masthead-container { opacity: 0; transition: opacity .2s ease; }
#masthead-container:hover { opacity: 1; }
"#,
        js: r#"
// YouTube's own dark theme gives the whole page a dark stage
document.documentElement.setAttribute('dark', '');
const theater = () => {
  const f = document.querySelector('ytd-watch-flexy');
  if (f && !f.hasAttribute('theater')) { const b = document.querySelector('.ytp-size-button'); if (b) b.click(); }
};
setTimeout(theater, 800); setTimeout(theater, 2500);
"#,
        keep_focus: false,
    },
    SiteMod {
        id: "yt-search",
        name: "Search only",
        hosts: "youtube.com, m.youtube.com",
        icon: "search",
        description: "No feed, no Shorts, no suggestions — just search",
        css: r#"
ytd-browse[page-subtype="home"] #contents, ytd-browse[page-subtype="home"] #chips-wrapper,
#guide, ytd-mini-guide-renderer, tp-yt-app-drawer, #guide-button,
ytd-watch-flexy #secondary, ytd-watch-flexy #comments, ytd-reel-shelf-renderer,
ytd-rich-shelf-renderer[is-shorts], a[title="Shorts"], .ytp-endscreen-content, .ytp-ce-element { display: none !important; }
ytd-browse[page-subtype="home"]::before { content: "What do you want to watch?"; display: block; text-align: center;
  margin-top: 18vh; font: 500 22px -apple-system, system-ui; color: #8e8e96; }
ytd-page-manager { margin-left: 0 !important; }
"#,
        js: "",
        keep_focus: false,
    },
    SiteMod {
        id: "x-reader",
        name: "Reader",
        hosts: "x.com, twitter.com",
        icon: "newspaper",
        description: "Just the posts, a floating For you / Following switch and a clean post view",
        css: r#"
html[data-vx-x] header[role="banner"], html[data-vx-x] [data-testid="sidebarColumn"], html[data-vx-x] [data-vx-hide],
html[data-vx-x] [data-testid="DMDrawer"], html[data-vx-x] [data-testid="chat-drawer-root"], html[data-vx-x] [data-testid="BottomBar"],
html[data-vx-x] [data-testid="FloatingActionButtonBase"], html[data-vx-x] a[href="/compose/post"],
html[data-vx-x] [data-testid="cellInnerDiv"]:has([data-testid="placementTracking"]),
html[data-vx-x]:not([data-vx-people]) [data-testid="cellInnerDiv"]:has([data-testid="UserCell"]),
html[data-vx-x] [data-testid="cellInnerDiv"]:has(h2),
html[data-vx-x] [data-testid="cellInnerDiv"]:has(a[href^="/i/connect_people"]),
html[data-vx-x] article [role="group"], html[data-vx-x] article [data-testid="caret"],
html[data-vx-x] article [aria-label="Grok actions"], html[data-vx-x] article a[href$="/analytics"],
html[data-vx-x] article [data-testid="User-Name"] > div:nth-child(2) > div > div:not(:has(time)) { display: none !important; }
html[data-vx-x] main[role="main"] { align-items: center !important; flex-grow: 1 !important; min-width: 0 !important; width: 100% !important; }
html[data-vx-x] main[role="main"] > div { width: min(640px, 100vw) !important; margin: 0 auto !important; }
html[data-vx-x] main[role="main"] > div > div { justify-content: center !important; }
html[data-vx-x] [data-testid="primaryColumn"] { max-width: 640px !important; width: 100% !important; border: 0 !important; }
html[data-vx-x] [data-testid="cellInnerDiv"] div { border-bottom-color: transparent !important; border-top-color: transparent !important; }
html[data-vx-x] article[data-testid="tweet"] { border-radius: 18px !important; padding: 4px 6px 6px !important; transition: background .15s ease; }
html[data-vx-x] [data-testid="tweetText"] { font-size: 15.5px !important; line-height: 1.5 !important; }
html[data-vx-x][data-vx-page="home"] [data-testid="primaryColumn"] { padding-top: 64px !important; }
html[data-vx-x][data-vx-page="status"] [data-testid="primaryColumn"],
html[data-vx-x][data-vx-page="other"] [data-testid="primaryColumn"] { padding-top: 56px !important; }
html[data-vx-x][data-vx-page="status"] [data-testid="primaryColumn"] { padding-bottom: 120px !important; }
/* Post view: the post, then its replies as a calm thread */
html[data-vx-x][data-vx-page="status"] article[tabindex="-1"] { padding: 8px 14px 18px !important; }
html[data-vx-x][data-vx-page="status"] article[tabindex="-1"] button[aria-haspopup="menu"]:not([data-testid="caret"]) { display: none !important; }
html[data-vx-x][data-vx-page="status"] [data-testid="primaryColumn"] { padding-top: 64px !important; }
html[data-vx-x][data-vx-page="status"] article[tabindex="-1"] [data-testid="tweetText"] { font-size: 19px !important; line-height: 1.5 !important; }
html[data-vx-x][data-vx-page="status"][data-vx-replies] [data-testid="cellInnerDiv"]:has(article[tabindex="-1"])::after {
  content: "Replies"; display: block; margin: 8px 16px 6px; padding-top: 18px; font: 600 15px/1.3 -apple-system, BlinkMacSystemFont, system-ui, sans-serif;
  color: rgba(231,233,234,.92); box-shadow: inset 0 1px 0 rgba(255,255,255,.08); }
html[data-vx-x][data-vx-page="status"] [data-testid="cellInnerDiv"]:not(:has(article[tabindex="-1"])) article[data-testid="tweet"] { padding: 10px 14px !important; margin: 2px 0 !important; }
html[data-vx-x][data-vx-page="status"] [data-testid="cellInnerDiv"]:not(:has(article[tabindex="-1"])) [data-testid="tweetText"] { font-size: 14.5px !important; line-height: 1.5 !important; color: rgba(231,233,234,.88) !important; }
html[data-vx-x][data-vx-page="status"] [data-testid="cellInnerDiv"]:not(:has(article[tabindex="-1"])) article:hover { background: rgba(255,255,255,.035) !important; }
html[data-vx-x][data-vx-page="status"] [data-testid="cellInnerDiv"]:not(:has(article)) { display: none !important; }
/* Reply box under the opened post — one pill like the search field, round → button */
html[data-vx-x] [data-vx-reply] { display: block !important; position: relative !important; margin: 8px 14px 6px !important; padding: 0 50px 0 18px !important; min-height: 46px;
  border-radius: 23px !important; background: rgba(255,255,255,.07) !important; box-shadow: 0 0 0 .5px rgba(255,255,255,.08) !important; transition: background .15s ease, box-shadow .15s ease; }
html[data-vx-x] [data-vx-reply]:focus-within { background: rgba(255,255,255,.1) !important; box-shadow: 0 0 0 .5px rgba(255,255,255,.16) !important; }
html[data-vx-x] [data-vx-reply], html[data-vx-x] [data-vx-reply] * { border-color: transparent !important; }
html[data-vx-x] [data-vx-reply] div { background-color: transparent !important; }
html[data-vx-x] [data-vx-reply] [data-vx-static] { position: static !important; }
html[data-vx-x] [data-vx-reply] [data-vx-rrow] { min-height: 0 !important; height: 0 !important; padding: 0 !important; margin: 0 !important; }
html[data-vx-x] [data-vx-reply] [data-testid^="UserAvatar-Container"], html[data-vx-x] [data-vx-reply] div:has(> [data-testid^="UserAvatar-Container"]),
html[data-vx-x] [data-vx-reply] [data-vx-quiet], html[data-vx-x] [data-vx-reply] [role="progressbar"],
html[data-vx-x] [data-vx-reply] [data-testid="toolBar"] > :not(:has([data-testid="tweetButtonInline"])) { display: none !important; }
html[data-vx-x] [data-vx-reply] > div, html[data-vx-x] [data-vx-reply] > div > div { padding-left: 0 !important; padding-right: 0 !important; }
html[data-vx-x] [data-vx-reply] div:not([data-testid="tweetTextarea_0RichTextInputContainer"]) { padding-top: 0 !important; padding-bottom: 0 !important; margin-top: 0 !important; margin-bottom: 0 !important; }
html[data-vx-x] [data-vx-reply] [data-testid="tweetTextarea_0RichTextInputContainer"] { padding: 12px 0 !important; }
html[data-vx-x] [data-vx-reply] [data-testid="tweetTextarea_0"], html[data-vx-x] [data-vx-reply] .public-DraftEditorPlaceholder-root { font-size: 15px !important; line-height: 22px !important; }
html[data-vx-x] [data-vx-reply] [data-testid="tweetButtonInline"] { position: absolute !important; right: 7px !important; bottom: 7px !important; width: 32px !important; min-width: 32px !important; height: 32px !important;
  min-height: 32px !important; padding: 0 !important; margin: 0 !important; border-radius: 16px !important; z-index: 2;
  background: #e7e9ea url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='%230f1419' stroke-width='2.2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M5 12h14'/%3E%3Cpath d='m12 5 7 7-7 7'/%3E%3C/svg%3E") center / 16px no-repeat !important; }
html[data-vx-x] [data-vx-reply] [data-testid="tweetButtonInline"] * { opacity: 0 !important; }
html[data-vx-x] [data-vx-reply] [data-testid="tweetButtonInline"][aria-disabled="true"], html[data-vx-x] [data-vx-reply] [data-testid="tweetButtonInline"]:disabled { opacity: .35 !important; }
html[data-vx-x] article[tabindex="-1"] a[href$="/quotes"], html[data-vx-x] [data-testid^="GrokDrawer"], html[data-vx-x] div:has(> [data-testid="GrokDrawerHeader"]) { display: none !important; }
/* Profile: centred, minimal header */
html[data-vx-x][data-vx-page="profile"] [data-testid="primaryColumn"] { padding-top: 64px !important; }
html[data-vx-x] [data-vx-pb] { display: block !important; margin: 0 6px !important; border-radius: 22px !important; overflow: hidden !important; }
html[data-vx-x] [data-vx-pinfo] { display: flex !important; flex-direction: column !important; align-items: center !important; text-align: center !important; padding-bottom: 6px !important; }
html[data-vx-x] [data-vx-pinfo] > * { justify-content: center !important; align-items: center !important; max-width: 520px; }
html[data-vx-x] [data-vx-prow] { display: contents !important; }
html[data-vx-x] [data-vx-prow] [data-testid^="UserAvatar-Container"] { order: -1; width: 108px !important; height: 108px !important; min-width: 108px !important; margin: -62px auto 12px !important; }
html[data-vx-x] [data-vx-prow] [data-testid^="UserAvatar-Container"] > div { width: 100% !important; height: 100% !important; }
html[data-vx-x] [data-vx-prow] > :last-child { order: 10; justify-content: center !important; margin-top: 16px !important; }
html[data-vx-x] [data-vx-prow] > :last-child > :not([data-testid$="follow"]):not(:has([data-testid$="follow"])),
html[data-vx-x] [data-vx-pinfo] [data-testid="UserProfileHeader_Items"], html[data-vx-x] [data-vx-pinfo] [data-vx-quiet],
html[data-vx-x] [data-vx-ptabs] [data-testid="ScrollSnap-prevButtonWrapper"], html[data-vx-x] [data-vx-ptabs] [data-testid="ScrollSnap-nextButtonWrapper"] { display: none !important; }
html[data-vx-x] [data-vx-prow] [data-testid$="follow"] { min-width: 110px !important; border-radius: 18px !important; }
html[data-vx-x] [data-vx-pinfo] [data-testid="UserName"], html[data-vx-x] [data-vx-pinfo] [data-testid="UserName"] div { align-items: center !important; justify-content: center !important; text-align: center !important; }
html[data-vx-x] [data-vx-pinfo] [data-testid="UserName"] span { font-size: 22px !important; font-weight: 700 !important; letter-spacing: -.01em; }
html[data-vx-x] [data-vx-pinfo] [data-testid="UserName"] [data-vx-handle], html[data-vx-x] [data-vx-pinfo] [data-testid="UserName"] [data-vx-handle] span { font-size: 15px !important; font-weight: 400 !important; opacity: .55; letter-spacing: 0; }
html[data-vx-x] [data-vx-pinfo] [data-testid="UserDescription"] { margin-top: 10px !important; }
html[data-vx-x] [data-vx-pinfo] [data-testid="UserDescription"] { font-size: 15px !important; line-height: 1.5 !important; opacity: .9; }
html[data-vx-x] [data-vx-pinfo] a[href$="/following"], html[data-vx-x] [data-vx-pinfo] a[href$="/verified_followers"], html[data-vx-x] [data-vx-pinfo] a[href$="/followers"] { margin: 0 8px !important; }
html[data-vx-x] [data-vx-ptabs], html[data-vx-x] [data-vx-ptabs] * { border-color: transparent !important; }
html[data-vx-x] [data-vx-ptabs] [role="tablist"] { justify-content: center !important; }
html[data-vx-x] [data-vx-ptabs] [role="tab"] { flex-grow: 0 !important; }
html[data-vx-x] [data-vx-ptabs] [role="tab"] > div { padding: 0 14px !important; border-radius: 16px; }
html[data-vx-x] [data-vx-ptabs] [role="tab"][aria-selected="true"] > div { background: #e7e9ea !important; }
html[data-vx-x] [data-vx-ptabs] [role="tab"][aria-selected="true"] > div * { color: #0f1419 !important; }
html[data-vx-x] [data-vx-ptabs] [role="tab"] > div > div > div:last-child:not(:has(*)) { display: none !important; }
html[data-vx-x] [data-vx-ptabs] [role="tab"] > div > div { padding: 8px 0 !important; }

/* Search: just results (posts, or people on the People tab) under a floating search bar */
html[data-vx-x][data-vx-page="search"] [data-testid="primaryColumn"] { padding-top: 72px !important; }
html[data-vx-x][data-vx-page="search"] [data-testid="cellInnerDiv"]:not(:has(article)):not(:has([data-testid="UserCell"])) { display: none !important; }
html[data-vx-x][data-vx-people] [data-testid="UserCell"] { border-radius: 14px !important; padding: 10px 14px !important; }
#vx-x .sbar { top: 12px; left: 50%; transform: translateX(-50%); padding: 4px; border-radius: 22px; gap: 2px; max-width: min(640px, calc(100vw - 140px)); }
#vx-x .sbar.hid { transform: translateX(-50%) translateY(-8px); }
#vx-x .sbar svg { width: 16px; height: 16px; margin-left: 10px; opacity: .55; }
#vx-x .sbar input { all: unset; width: 200px; min-width: 80px; flex: 1 1 200px; height: 32px; padding: 0 10px 0 8px; font-size: 14.5px; color: inherit; }
#vx-x .sbar input::placeholder { color: inherit; opacity: .45; }
#vx-x .sbar .sep { width: 1px; height: 18px; background: currentColor; opacity: .15; margin: 0 4px; flex: none; }
#vx-x .sbar .st { display: flex; gap: 2px; flex: none; }
#vx-x .sbar .st button { height: 32px; padding: 0 13px; border-radius: 16px; font-size: 13.5px; font-weight: 500; opacity: .6; white-space: nowrap; }
#vx-x .sbar .st button:hover { opacity: 1; }
#vx-x .sbar .st button.on { opacity: 1; background: #e7e9ea; color: #0f1419; font-weight: 600; }
#vx-x .go { width: 30px; height: 30px; border-radius: 15px; background: #e7e9ea; color: #0f1419; flex: none; transition: opacity .2s ease, transform .3s cubic-bezier(.3,.7,.3,1); }
#vx-x .go svg { width: 16px; height: 16px; margin: 0 !important; opacity: 1 !important; }
#vx-x .go:hover { background: #fff; }
#vx-x .sb { top: 12px; right: 16px; height: 40px; width: 40px; border-radius: 20px; overflow: hidden; padding: 0; transition: opacity .25s ease, transform .3s ease; }
#vx-x .sb.hid { transform: translateY(-8px); }
#vx-x .sb .ic { width: 40px; height: 40px; flex: none; border-radius: 20px; }
#vx-x .sb input { all: unset; flex: 1; min-width: 0; width: 0; opacity: 0; font-size: 14.5px; color: inherit; transition: opacity .2s ease .1s; }
#vx-x .sb input::placeholder { color: inherit; opacity: .45; }
#vx-x .sb .go { opacity: 0; transform: scale(.5); margin-right: 5px; pointer-events: none; }
#vx-x .sb.open { width: min(380px, calc(100vw - 120px)); }
#vx-x .sb.open input { opacity: 1; }
#vx-x .sb.open .go { opacity: 1; transform: none; pointer-events: auto; }
#vx-x .sbar .go { margin: 0 2px 0 4px; }

#vx-x { position: fixed; inset: 0; pointer-events: none; z-index: 2147483000; font: 14px/1.4 -apple-system, BlinkMacSystemFont, system-ui, sans-serif; -webkit-font-smoothing: antialiased; }
#vx-x .g { position: absolute; pointer-events: auto; display: flex; align-items: center; background: rgba(28,30,34,.72); color: #e7e9ea;
  -webkit-backdrop-filter: blur(24px) saturate(1.8); backdrop-filter: blur(24px) saturate(1.8);
  box-shadow: 0 0 0 .5px rgba(255,255,255,.1), 0 8px 30px rgba(0,0,0,.5); transition: opacity .25s ease, transform .3s cubic-bezier(.3,.7,.3,1); }
html[data-vx-dark] #vx-x .g { background: rgba(28,30,34,.72); color: #e7e9ea; box-shadow: 0 0 0 .5px rgba(255,255,255,.1), 0 8px 30px rgba(0,0,0,.5); }
#vx-x .hid { opacity: 0; pointer-events: none; transform: translateY(8px); }
#vx-x button { all: unset; cursor: pointer; display: inline-flex; align-items: center; justify-content: center; gap: 6px; box-sizing: border-box; transition: background .15s ease, color .15s ease; }
#vx-x svg { width: 18px; height: 18px; stroke: currentColor; fill: none; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; flex: none; }
#vx-x .tabs { top: 12px; left: 50%; transform: translateX(-50%); padding: 4px; border-radius: 22px; gap: 2px; }
#vx-x .tabs.hid { transform: translateX(-50%) translateY(-8px); }
#vx-x .tabs button { height: 32px; padding: 0 16px; border-radius: 16px; font-size: 14px; font-weight: 500; opacity: .6; }
#vx-x .tabs button:hover { opacity: 1; }
#vx-x .tabs button.on { opacity: 1; background: #e7e9ea; color: #0f1419; font-weight: 600; }
html[data-vx-dark] #vx-x .tabs button.on { background: #e7e9ea; color: #0f1419; }
#vx-x .back { top: 12px; left: 16px; width: 40px; height: 40px; border-radius: 20px; justify-content: center; }
#vx-x .back.hid { transform: translateX(-8px); }
#vx-x .bar { bottom: 22px; left: 50%; transform: translateX(-50%); padding: 6px 6px 6px 8px; border-radius: 26px; gap: 6px; max-width: 94vw; }
#vx-x .bar.hid { transform: translateX(-50%) translateY(10px); }
#vx-x .who { gap: 10px; padding: 0 10px 0 0; min-width: 0; }
#vx-x .av { width: 34px; height: 34px; border-radius: 17px; object-fit: cover; background: rgba(128,128,128,.25); flex: none; }
#vx-x .nm { display: flex; flex-direction: column; min-width: 0; max-width: 200px; }
#vx-x .nm b { font-size: 14px; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
#vx-x .nm span { font-size: 12.5px; opacity: .55; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
#vx-x .act { height: 38px; padding: 0 14px 0 12px; border-radius: 19px; font-size: 13.5px; font-weight: 600; font-variant-numeric: tabular-nums; background: rgba(128,128,128,.12); }
#vx-x .act:hover { background: rgba(128,128,128,.2); }
#vx-x .act.liked { color: #f91880; }
#vx-x .act.liked svg { fill: #f91880; }
#vx-x .act.open { background: #0f1419; color: #fff; }
html[data-vx-dark] #vx-x .act.open { background: #e7e9ea; color: #0f1419; }
#vx-x .back:hover, #vx-x .who:hover { opacity: .8; }
"#,
        js: r#"
if (!window.__vxReader) {
  window.__vxReader = 1;
  // Dark like YouTube: switch X to its own "Lights out" theme (once per session if it isn't)
  if (!/(?:^|; )night_mode=2/.test(document.cookie) && !sessionStorage.getItem('vxDark')) {
    sessionStorage.setItem('vxDark', '1');
    const base = location.hostname.split('.').slice(-2).join('.');
    document.cookie = 'night_mode=2; domain=.' + base + '; path=/; max-age=31536000; secure';
    location.reload();
  }
  const ICONS = {"chevron-left":[["path",{"d":"m15 18-6-6 6-6"}]],"heart":[["path",{"d":"M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5"}]],"message-circle":[["path",{"d":"M2.992 16.342a2 2 0 0 1 .094 1.167l-1.065 3.29a1 1 0 0 0 1.236 1.168l3.413-.998a2 2 0 0 1 1.099.092 10 10 0 1 0-4.777-4.719"}]],"search":[["path",{"d":"m21 21-4.34-4.34"}],["circle",{"cx":"11","cy":"11","r":"8"}]],"arrow-right":[["path",{"d":"M5 12h14"}],["path",{"d":"m12 5 7 7-7 7"}]]};
  const NS = 'http://www.w3.org/2000/svg';
  const icon = n => { const s = document.createElementNS(NS, 'svg'); s.setAttribute('viewBox', '0 0 24 24'); for (const [t, a] of ICONS[n]) { const e = document.createElementNS(NS, t); for (const k in a) e.setAttribute(k, a[k]); s.appendChild(e); } return s; };
  const el = (tag, cls, ...kids) => { const e = document.createElement(tag); if (cls) e.className = cls; for (const k of kids) if (k != null) e.append(k); return e; };
  const $ = (s, r = document) => r.querySelector(s);
  const root = document.documentElement;
  const page = () => { const p = location.pathname; if (p === '/home' || p === '/') return 'home'; if (/^\/[^/]+\/status\/\d+/.test(p)) return 'status'; if (p === '/search') return 'search';
    const m = p.match(/^\/([A-Za-z0-9_]{1,15})(?:\/(with_replies|media|highlights|articles|superfollows|likes|affiliates))?\/?$/);
    if (m && !['home', 'explore', 'notifications', 'messages', 'search', 'i', 'settings', 'compose', 'jobs', 'bookmarks', 'lists', 'communities', 'premium', 'tos', 'privacy', 'login', 'logout', 'signup'].includes(m[1].toLowerCase())) return 'profile';
    return 'other'; };
  const isDark = () => { const m = getComputedStyle(document.body).backgroundColor.match(/\d+/g); return m ? (+m[0] + +m[1] + +m[2]) / 3 < 128 : false; };

  // Floating UI
  const ui = el('div'); ui.id = 'vx-x';
  const tabs = el('div', 'g tabs hid');
  const back = el('button', 'g back hid', icon('chevron-left')); back.title = 'Back';
  back.onclick = () => { if (history.length > 1) history.back(); else location.href = '/home'; };
  const av = el('img', 'av'); av.alt = '';
  const nmB = el('b'), nmS = el('span');
  const who = el('button', 'who', av, el('div', 'nm', nmB, nmS));
  const likeCount = el('span'), replyCount = el('span');
  const like = el('button', 'act', icon('heart'), likeCount); like.title = 'Like';
  const comments = el('button', 'act', icon('message-circle'), replyCount); comments.title = 'Comments';
  const bar = el('div', 'g bar hid', who, like, comments);
  const sq = el('input'); sq.placeholder = 'Search X'; sq.spellcheck = false;
  const st = el('div', 'st');
  const goX = (v, keepTab) => { v = (v || '').trim(); if (!v) return; const f = keepTab ? new URLSearchParams(location.search).get('f') : null;
    location.href = '/search?q=' + encodeURIComponent(v) + '&src=typed_query' + (f ? '&f=' + f : ''); };
  const sqGo = el('button', 'go', icon('arrow-right')); sqGo.title = 'Search'; sqGo.onclick = () => goX(sq.value, true);
  const sbar = el('div', 'g sbar hid', icon('search'), sq, sqGo, el('div', 'sep'), st);
  sq.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Enter') goX(sq.value, true);
    if (e.key === 'Escape') sq.blur();
  });
  // Round search button (top right) that expands into a field
  const sbIn = el('input'); sbIn.placeholder = 'Search X'; sbIn.spellcheck = false;
  const sbIc = el('button', 'ic', icon('search')); sbIc.title = 'Search';
  const sbGo = el('button', 'go', icon('arrow-right')); sbGo.title = 'Search';
  const sb = el('div', 'g sb hid', sbIc, sbIn, sbGo);
  const expand = (box, input, open) => {
    if (box.classList.contains('open') === open) return;
    const from = box.getBoundingClientRect().width;
    box.classList.toggle('open', open);
    const to = box.getBoundingClientRect().width;
    try { box.animate([{ width: from + 'px' }, { width: to + 'px' }], { duration: 380, easing: 'cubic-bezier(.3,.7,.3,1)' }); } catch (_) {}
    if (open) setTimeout(() => input.focus(), 60);
  };
  sbIc.onclick = () => { if (sb.classList.contains('open')) goX(sbIn.value); else expand(sb, sbIn, true); };
  sbGo.onclick = () => goX(sbIn.value);
  sbIn.addEventListener('keydown', e => { e.stopPropagation(); if (e.key === 'Enter') goX(sbIn.value); if (e.key === 'Escape') { sbIn.value = ''; sbIn.blur(); } });
  sbIn.addEventListener('blur', () => setTimeout(() => { if (document.activeElement !== sbIn && !sbIn.value.trim()) expand(sb, sbIn, false); }, 150));
  ui.append(tabs, back, bar, sbar, sb);

  const focal = () => $('article[data-testid="tweet"][tabindex="-1"]');
  const nativeTabs = () => [...document.querySelectorAll('[data-testid="primaryColumn"] [role="tablist"] [role="tab"]')];
  const count = btn => { const t = btn ? btn.innerText.trim() : ''; return t; };
  like.onclick = () => { const f = focal(); const b = f && $('[data-testid="like"], [data-testid="unlike"]', f); if (b) { b.click(); setTimeout(tick, 250); } };
  who.onclick = () => { const f = focal(); const a = f && $('[data-testid="User-Name"] a[href^="/"]', f); if (a) a.click(); };
  comments.onclick = () => {
    const box = document.querySelector('[data-vx-reply]');
    const ed = box && box.querySelector('[data-testid="tweetTextarea_0"]');
    if (ed && document.activeElement !== ed && !ed.contains(document.activeElement)) {
      const r = box.getBoundingClientRect();
      if (r.top < 80 || r.bottom > innerHeight - 100) scrollTo({ top: scrollY + r.top - innerHeight / 3, behavior: 'smooth' });
      setTimeout(() => ed.focus(), 250);
      return;
    }
    const cells = [...document.querySelectorAll('[data-testid="cellInnerDiv"]')]; const i = cells.findIndex(c => c.querySelector('article[tabindex="-1"]'));
    const next = cells.slice(i + 1).find(c => c.querySelector('article') && c.offsetHeight);
    if (next && next.getBoundingClientRect().top > innerHeight * 0.4) scrollTo({ top: scrollY + next.getBoundingClientRect().top - 64, behavior: 'smooth' });
    else scrollTo({ top: 0, behavior: 'smooth' });
  };

  // Reply box: hide "Replying to …", "Everyone can reply" and the toolbar icons; pin the send button.
  // Recomputed on every tick because X restructures the box when it expands.
  function shapeReply(box) {
    const ed = box.querySelector('[data-testid="tweetTextarea_0"]');
    const btn = box.querySelector('[data-testid="tweetButtonInline"]');
    for (const e of box.querySelectorAll('[data-vx-quiet], [data-vx-static], [data-vx-rrow]')) { e.removeAttribute('data-vx-quiet'); e.removeAttribute('data-vx-static'); e.removeAttribute('data-vx-rrow'); }
    const safe = n => !(ed && n.contains(ed)) && !(btn && n.contains(btn));
    for (const q of box.querySelectorAll('span, div, button')) {
      const t = (q.innerText || '').trim();
      if (!/^(Replying to|Svarer|Everyone can reply|Alle kan svare)/i.test(t) || !safe(q)) continue;
      let n = q; while (n.parentElement && n.parentElement !== box && safe(n.parentElement)) n = n.parentElement;
      n.setAttribute('data-vx-quiet', '');
    }
    if (btn) {
      // Ancestors between the button and the box stop being positioned, so the button pins to the box
      for (let n = btn.parentElement; n && n !== box; n = n.parentElement) n.setAttribute('data-vx-static', '');
      const tb = box.querySelector('[data-testid="toolBar"]');
      if (tb) { let r = tb; while (r.parentElement && r.parentElement !== box && !(ed && r.parentElement.contains(ed))) r = r.parentElement; if (!(ed && r.contains(ed))) r.setAttribute('data-vx-rrow', ''); }
    }
  }
  // Hide X's own top blocks (header with tabs, composer) — we draw our own
  const blockOf = (node, pc) => { let n = node; while (n && n.parentElement && n.parentElement.parentElement !== pc) n = n.parentElement; return n && n.parentElement && n.parentElement.parentElement === pc ? n : null; };
  let lastPath = '';
  function tick() {
    if (!document.body) return;
    if (!ui.isConnected) document.body.append(ui);
    const pg = page(); const pc = $('[data-testid="primaryColumn"]');
    root.setAttribute('data-vx-x', '');
    root.setAttribute('data-vx-page', pg);
    root.toggleAttribute('data-vx-dark', isDark());
    if (location.pathname !== lastPath) { lastPath = location.pathname; root.removeAttribute('data-vx-comments'); }
    if (pc) {
      const timeline = $('section[role="region"]', pc);
      const tl = timeline && blockOf(timeline, pc);
      const host = tl ? tl.parentElement : (pc.firstElementChild || null);
      if (host) for (const b of host.children) {
        const hide = pg === 'home' ? (tl && b !== tl)
          : pg === 'search' ? (tl ? b !== tl : !!b.querySelector('[data-testid="SearchBox_Search_Input"]'))
          : !!b.querySelector('[data-testid="app-bar-back"]') && (pg === 'status' || pg === 'profile');
        if (hide) b.setAttribute('data-vx-hide', ''); else b.removeAttribute('data-vx-hide');
      }
    }
    const fa = pg === 'status' ? $('article[tabindex="-1"]') : null;
    if (fa) {
      const cell = fa.closest('[data-testid="cellInnerDiv"]');
      for (let n = fa; n && n !== cell; n = n.parentElement)
        for (const sib of (n.parentElement ? n.parentElement.children : [])) {
          if (sib === n || sib.contains(fa)) continue;
          if (sib.querySelector('[data-testid="tweetTextarea_0"]')) {
            sib.removeAttribute('data-vx-hide'); sib.setAttribute('data-vx-reply', '');
            shapeReply(sib);
          } else sib.setAttribute('data-vx-hide', '');
        }
      // Earlier posts in the thread sit above in X's virtual list: hide them and close the gap
      for (let c = cell.previousElementSibling; c; c = c.previousElementSibling) c.setAttribute('data-vx-hide', '');
      const ty = +((cell.style.transform || '').match(/translateY\((-?[\d.]+)px\)/) || [0, 0])[1];
      const list = cell.parentElement; const mt = ty ? -ty + 'px' : '';
      if (list && list.style.marginTop !== mt) list.style.marginTop = mt;
      // Stop at X's "Discover more" section: what follows isn't replies
      let past = false;
      for (let c = cell.nextElementSibling; c; c = c.nextElementSibling) {
        if (!past && c.querySelector('h2')) past = true;
        if (past) c.setAttribute('data-vx-hide', ''); else c.removeAttribute('data-vx-hide');
      }
      let replies = 0;
      for (let c = cell.nextElementSibling; c && !c.hasAttribute('data-vx-hide'); c = c.nextElementSibling) if (c.querySelector('article')) replies++;
      root.toggleAttribute('data-vx-replies', replies > 0);
    } else root.removeAttribute('data-vx-replies');
    // Reply boxes live inside the post's own cell — hide just the box, never the post
    for (const ta of document.querySelectorAll('[data-testid="cellInnerDiv"] [data-testid="tweetTextarea_0"]')) {
      const cell = ta.closest('[data-testid="cellInnerDiv"]');
      if (pg === 'status' && cell.querySelector('article[tabindex="-1"]')) continue; // the reply box under the open post stays
      let n = ta;
      while (n.parentElement && n.parentElement !== cell && !n.parentElement.querySelector('article')) n = n.parentElement;
      if (n !== cell && !n.querySelector('article')) n.setAttribute('data-vx-hide', '');
    }
    // Profile: tag banner / info / avatar row / tabs for the centred layout
    if (pg === 'profile' && pc) {
      const un = $('[data-testid="UserName"]', pc);
      const info = un && un.parentElement; const head = info && info.parentElement;
      if (info && head) {
        info.setAttribute('data-vx-pinfo', '');
        const bn = head.querySelector('a[href$="/header_photo"]'); if (bn) bn.setAttribute('data-vx-pb', '');
        const av = $('[data-testid^="UserAvatar-Container"]', info); if (av && av.parentElement) av.parentElement.setAttribute('data-vx-prow', '');
        const fy = info.querySelector('a[href$="/followers_you_follow"]'); if (fy) { let n = fy; while (n.parentElement && n.parentElement !== info) n = n.parentElement; n.setAttribute('data-vx-quiet', ''); }
        for (const c of info.children) if (/^(Followed by|Not followed by|Følges af|Ikke fulgt af)/i.test((c.innerText || '').trim())) c.setAttribute('data-vx-quiet', '');
        for (const sp of un.querySelectorAll('span')) if (!sp.children.length && sp.textContent.trim().startsWith('@')) { let n = sp; while (n.parentElement && n.parentElement !== un && n.parentElement.textContent.trim() === sp.textContent.trim()) n = n.parentElement; n.setAttribute('data-vx-handle', ''); }
        const tabsBlock = head.nextElementSibling; if (tabsBlock && tabsBlock.querySelector('[role="tablist"]')) tabsBlock.setAttribute('data-vx-ptabs', '');
      }
    }
    // Floating For you / Following
    const nt = pg === 'home' ? nativeTabs() : [];
    tabs.classList.toggle('hid', nt.length < 2);
    if (nt.length >= 2) {
      const sig = nt.map(t => t.innerText.trim() + (t.getAttribute('aria-selected') === 'true' ? '*' : '')).join('|');
      if (tabs.dataset.sig !== sig) {
        tabs.dataset.sig = sig; tabs.replaceChildren();
        nt.slice(0, 2).forEach(t => { const b = el('button', t.getAttribute('aria-selected') === 'true' ? 'on' : '', t.innerText.trim());
          b.onclick = () => { if (t.getAttribute('aria-selected') === 'true') scrollTo({ top: 0, behavior: 'smooth' }); else t.click(); setTimeout(tick, 120); }; tabs.append(b); });
      }
    }
    back.classList.toggle('hid', pg === 'home');
    // Search: floating query field + Top / Latest / People / Media
    sbar.classList.toggle('hid', pg !== 'search');
    sb.classList.toggle('hid', pg === 'search');
    if (pg === 'search') {
      const q = new URLSearchParams(location.search).get('q') || '';
      if (document.activeElement !== sq && sq.dataset.q !== q) { sq.value = q; sq.dataset.q = q; }
      const stabs = [...document.querySelectorAll('[data-testid="primaryColumn"] [role="tablist"] [role="tab"]')].slice(0, 4);
      const sig = stabs.map(t => t.innerText.trim() + (t.getAttribute('aria-selected') === 'true' ? '*' : '')).join('|');
      if (st.dataset.sig !== sig) {
        st.dataset.sig = sig; st.replaceChildren();
        stabs.forEach(t => { const b = el('button', t.getAttribute('aria-selected') === 'true' ? 'on' : '', t.innerText.trim());
          b.onclick = () => { t.click(); scrollTo({ top: 0 }); setTimeout(tick, 150); }; st.append(b); });
      }
      const sel = stabs.findIndex(t => t.getAttribute('aria-selected') === 'true');
      root.toggleAttribute('data-vx-people', sel === 2 || new URLSearchParams(location.search).get('f') === 'user');
    } else root.removeAttribute('data-vx-people');
    // Post view action bar
    const f = pg === 'status' ? focal() : null;
    bar.classList.toggle('hid', !f);
    if (f) {
      const img = $('[data-testid="Tweet-User-Avatar"] img', f); if (img && av.src !== img.src) av.src = img.src;
      const spans = [...f.querySelectorAll('[data-testid="User-Name"] span')].map(s => s.innerText.trim()).filter(Boolean);
      nmB.textContent = spans[0] || ''; nmS.textContent = spans.find(s => s.startsWith('@')) || '';
      const lb = $('[data-testid="like"], [data-testid="unlike"]', f);
      like.classList.toggle('liked', !!(lb && lb.dataset.testid === 'unlike'));
      likeCount.textContent = count(lb); likeCount.style.display = likeCount.textContent ? '' : 'none';
      replyCount.textContent = count($('[data-testid="reply"]', f)); replyCount.style.display = replyCount.textContent ? '' : 'none';
    }
  }
  tick(); setInterval(tick, 400);
}
"#,
        keep_focus: false,
    },
    SiteMod {
        id: "x-calm",
        name: "Calm",
        hosts: "x.com, twitter.com",
        icon: "leaf",
        description: "Centered timeline, no numbers, no sidebars",
        css: r#"
[data-testid="sidebarColumn"], [aria-label="Trending"], [data-testid="placementTracking"],
[aria-label="Who to follow"], a[href="/i/grok"], a[href="/i/premium_sign_up"], a[href*="/i/verified"] { display: none !important; }
[data-testid="like"] span, [data-testid="unlike"] span, [data-testid="retweet"] span, [data-testid="reply"] span,
a[href$="/analytics"], [data-testid="app-text-transition-container"] { visibility: hidden !important; }
header[role="banner"] nav a div[dir] span { display: none !important; }
main[role="main"] > div { justify-content: center !important; }
[data-testid="primaryColumn"] { max-width: 640px !important; border-color: transparent !important; }
"#,
        js: "",
        keep_focus: false,
    },
    SiteMod {
        id: "x-following",
        name: "Following only",
        hosts: "x.com, twitter.com",
        icon: "users",
        description: "Opens the Following timeline, hides For you",
        css: r#"
[data-testid="sidebarColumn"], [data-testid="placementTracking"] { display: none !important; }
[role="tablist"] [role="presentation"]:first-child { display: none !important; }
"#,
        js: r#"
const follow = () => {
  if (location.pathname !== '/home') return;
  const tabs = [...document.querySelectorAll('[role="tablist"] [role="tab"]')];
  const t = tabs.find(x => /following|følger/i.test(x.innerText));
  if (t && t.getAttribute('aria-selected') !== 'true') t.click();
};
setTimeout(follow, 700); setTimeout(follow, 2000);
"#,
        keep_focus: false,
    },
    SiteMod {
        id: "hn-clean",
        name: "Clean",
        hosts: "news.ycombinator.com",
        icon: "newspaper",
        description: "Modern typography, calm colors",
        css: r#"
body { background: #fafaf9 !important; }
#hnmain { width: min(780px, 94vw) !important; background: transparent !important; margin-top: 24px !important; }
#hnmain td, #hnmain a, .title, .subtext, .comment, .commtext { font-family: -apple-system, system-ui, sans-serif !important; }
#hnmain > tbody > tr:first-child > td { background: transparent !important; padding-bottom: 16px !important; }
.pagetop, .pagetop a, .hnname a { color: #111113 !important; font-size: 14px !important; }
.title { font-size: 15.5px !important; line-height: 1.45 !important; }
.titleline > a { color: #111113 !important; } .titleline > a:visited { color: #8e8e96 !important; }
.subtext, .subline, .comhead, .rank, .sitebit { font-size: 12.5px !important; color: #8e8e96 !important; }
.subtext a, .comhead a { color: #8e8e96 !important; }
.athing.submission + tr .subtext { padding-bottom: 10px !important; }
.votearrow { opacity: .4; }
.commtext { font-size: 15px !important; line-height: 1.6 !important; color: #1a1a1c !important; }
@media (prefers-color-scheme: dark) {
  body { background: #111113 !important; } .titleline > a, .pagetop a, .hnname a, .commtext { color: #ececef !important; }
}
"#,
        js: "",
        keep_focus: false,
    },
    SiteMod {
        id: "reddit-clean",
        name: "Clean",
        hosts: "reddit.com",
        icon: "message-circle",
        description: "Feed only: no sidebars, ads or trending",
        css: r#"
shreddit-ad-post, shreddit-comments-page-ad, [slot="right-sidebar"], #right-sidebar-container,
reddit-sidebar-nav, #left-sidebar-container, faceplate-tracker[source="trending"], [data-testid="search-trending"],
shreddit-promoted-post, games-section-badge-controller { display: none !important; }
.main-container, main { max-width: 760px !important; margin: 0 auto !important; }
"#,
        js: "",
        keep_focus: false,
    },
    SiteMod {
        id: "wiki-reader",
        name: "Reader",
        hosts: "wikipedia.org",
        icon: "book-open",
        description: "Centered article, bigger text, no clutter",
        css: r#"
#mw-panel, .vector-column-start, .vector-column-end, #p-lang-btn, .vector-page-toolbar, #siteNotice,
.mw-footer, .vector-sticky-header, .navbox, .ambox, .metadata { display: none !important; }
.mw-page-container { max-width: 760px !important; }
.mw-body, .vector-body { font-size: 17px !important; line-height: 1.7 !important; }
.mw-content-container { margin: 0 auto !important; }
"#,
        js: "",
        keep_focus: false,
    },
];

/// Site key ("youtube.com") for a host, if any built-in style exists for it.
pub fn site_key_for_host(host: &str) -> Option<&'static str> {
    let h = host.to_ascii_lowercase();
    for (key, pats) in FOCUS_SITES {
        if crate::focus_mods::host_matches_pattern(&h, pats) {
            return Some(key);
        }
    }
    SITE_MODS
        .iter()
        .find(|m| crate::focus_mods::host_matches_pattern(&h, m.hosts))
        .map(|m| m.site_key())
}

/// Built-in styles available for a host.
pub fn mods_for_host(host: &str) -> Vec<&'static SiteMod> {
    SITE_MODS
        .iter()
        .filter(|m| crate::focus_mods::host_matches_pattern(host, m.hosts))
        .collect()
}

/// Style used when the user hasn't picked one for a site.
pub fn default_choice(site_key: &str) -> &'static str {
    match site_key {
        "youtube.com" => "yt-cinema",
        "x.com" => "x-reader",
        _ => "off",
    }
}

pub fn has_focus_style(host: &str) -> bool {
    FOCUS_SITES.iter().any(|(_, p)| crate::focus_mods::host_matches_pattern(host, p))
}

pub fn by_id(id: &str) -> Option<&'static SiteMod> {
    SITE_MODS.iter().find(|m| m.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_keys_and_mods() {
        assert_eq!(site_key_for_host("www.youtube.com"), Some("youtube.com"));
        assert_eq!(site_key_for_host("news.ycombinator.com"), Some("news.ycombinator.com"));
        assert_eq!(site_key_for_host("en.wikipedia.org"), Some("wikipedia.org"));
        assert!(mods_for_host("www.youtube.com").iter().any(|m| m.id == "yt-theater"));
        assert!(has_focus_style("twitter.com"));
        assert!(site_key_for_host("example.com").is_none());
        assert!(SITE_MODS.iter().all(|m| !m.id.is_empty()));
        assert_eq!(default_choice("youtube.com"), "yt-cinema");
        assert!(by_id("yt-cinema").unwrap().keep_focus);
    }
}
