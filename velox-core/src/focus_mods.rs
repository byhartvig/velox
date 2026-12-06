use crate::config::{CustomFocusMod, FocusModsConfig, XFocusConfig, YouTubeFocusConfig};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveFocusMod {
    pub id: String,
    pub name: String,
    pub css: String,
    pub js: String,
}

/// Checks if a hostname matches a comma-separated list of domain patterns
/// (e.g. `"youtube.com, youtu.be"` matches `www.youtube.com` and `m.youtube.com`).
pub fn host_matches_pattern(host: &str, patterns: &str) -> bool {
    let host = host.to_ascii_lowercase();
    for raw in patterns.split(',') {
        let pat = raw.trim().to_ascii_lowercase();
        if pat.is_empty() {
            continue;
        }
        let clean = pat.trim_start_matches("*.").trim_start_matches('.');
        if host == clean || host.ends_with(&format!(".{}", clean)) {
            return true;
        }
    }
    false
}

/// Computes all Focus Mods that apply to the given URL based on current configuration.
pub fn active_mods_for_url(url_str: &str, cfg: &FocusModsConfig) -> Vec<ActiveFocusMod> {
    if !cfg.master_enabled {
        return Vec::new();
    }
    let host = match Url::parse(url_str)
        .ok()
        .and_then(|u| u.host_str().map(|s| s.to_ascii_lowercase()))
    {
        Some(h) => h,
        None => return Vec::new(),
    };

    let mut mods = Vec::new();
    let choice = style_choice(cfg, &host);

    if let Some(m) = crate::site_mods::by_id(&choice) {
        if host_matches_pattern(&host, m.hosts) {
            mods.push(ActiveFocusMod {
                id: m.id.to_string(),
                name: format!("{} {}", site_label(m.site_key()), m.name),
                css: m.css.to_string(),
                js: m.js.to_string(),
            });
        }
    }

    let keeps_focus = crate::site_mods::by_id(&choice).is_some_and(|m| m.keep_focus);
    let focus_on = choice == "focus" || keeps_focus;
    if focus_on && cfg.youtube.enabled && host_matches_pattern(&host, "youtube.com, m.youtube.com") {
        mods.push(ActiveFocusMod {
            id: "builtin_youtube".to_string(),
            name: "YouTube Focus".to_string(),
            css: build_youtube_css(&cfg.youtube),
            js: build_youtube_js(&cfg.youtube),
        });
    }

    if focus_on && cfg.x.enabled && host_matches_pattern(&host, "x.com, twitter.com") {
        mods.push(ActiveFocusMod {
            id: "builtin_x".to_string(),
            name: "X Focus".to_string(),
            css: build_x_css(&cfg.x),
            js: build_x_js(&cfg.x),
        });
    }

    for custom in &cfg.custom_mods {
        if custom.enabled && host_matches_pattern(&host, &custom.host_pattern) {
            mods.push(ActiveFocusMod {
                id: custom.id.clone(),
                name: custom.name.clone(),
                css: custom.css.clone(),
                js: custom.js.clone(),
            });
        }
    }

    mods
}

/// The style chosen for a host: saved choice, else "focus" on YouTube/X, else "off".
pub fn style_choice(cfg: &FocusModsConfig, host: &str) -> String {
    match crate::site_mods::site_key_for_host(host) {
        Some(key) => cfg
            .site_choice
            .get(key)
            .cloned()
            .unwrap_or_else(|| crate::site_mods::default_choice(key).to_string()),
        None => "off".into(),
    }
}

fn site_label(key: &str) -> &str {
    match key {
        "youtube.com" => "YouTube",
        "x.com" => "X",
        "news.ycombinator.com" => "Hacker News",
        "reddit.com" => "Reddit",
        "wikipedia.org" => "Wikipedia",
        k => k,
    }
}

/// Builds a single self-contained JavaScript snippet that injects all active Focus Mod CSS + JS
/// into the current document cleanly, idempotently, and dynamically across SPA navigations.
/// Passing an empty list removes any previously injected Velox Focus Mod styles!
pub fn build_injection_script(mods: &[ActiveFocusMod], global_user_css: &str) -> String {
    let mut combined_css = String::new();
    let mut combined_js = String::new();
    let mut active_names: Vec<&str> = Vec::new();

    if !global_user_css.trim().is_empty() {
        combined_css.push_str(global_user_css);
        combined_css.push('\n');
    }

    for m in mods {
        active_names.push(&m.name);
        combined_css.push_str(&format!("/* Velox Focus Mod: {} */\n", m.name));
        combined_css.push_str(&m.css);
        combined_css.push('\n');
        if !m.js.trim().is_empty() {
            combined_js.push_str(&m.js);
            combined_js.push('\n');
        }
    }

    let css_json = serde_json::to_string(&combined_css).unwrap_or_else(|_| "\"\"".to_string());
    let names_json = serde_json::to_string(&active_names).unwrap_or_else(|_| "[]".to_string());

    format!(
        r#"(function() {{
  try {{
    const STYLE_ID = 'velox-focus-mod-style';
    const cssText = {css_json};
    const activeNames = {names_json};
    let el = document.getElementById(STYLE_ID);
    if (!cssText.trim()) {{
      if (el) el.remove();
      document.documentElement.removeAttribute('data-velox-focus');
      window.__veloxFocusMods = [];
      return;
    }}
    if (!el) {{
      el = document.createElement('style');
      el.id = STYLE_ID;
      el.setAttribute('data-velox', 'true');
      (document.head || document.documentElement).appendChild(el);
    }}
    if (el.textContent !== cssText) {{
      el.textContent = cssText;
    }}
    document.documentElement.setAttribute('data-velox-focus', activeNames.join(','));
    window.__veloxFocusMods = activeNames;
    {combined_js}
  }} catch (e) {{
    console.warn('[Velox Focus Mod]', e);
  }}
}})();"#
    )
}

/// Builds a universal document-start user script that watches SPA route changes
/// and checks hostname inside the page (ideal for `WKUserContentController` so there is
/// zero flash of unstyled distractions even before `didFinishNavigation`).
pub fn build_universal_user_script(cfg: &FocusModsConfig, global_user_css: &str) -> String {
    if !cfg.master_enabled && global_user_css.trim().is_empty() {
        return build_injection_script(&[], "");
    }

    let yt_css = if cfg.master_enabled && cfg.youtube.enabled {
        build_youtube_css(&cfg.youtube)
    } else {
        String::new()
    };
    let yt_js = if cfg.master_enabled && cfg.youtube.enabled {
        build_youtube_js(&cfg.youtube)
    } else {
        String::new()
    };
    let x_css = if cfg.master_enabled && cfg.x.enabled {
        build_x_css(&cfg.x)
    } else {
        String::new()
    };
    let x_js = if cfg.master_enabled && cfg.x.enabled {
        build_x_js(&cfg.x)
    } else {
        String::new()
    };

    // Site styles chosen per site + which sites opted out of the default Focus style
    // Saved choices plus defaults for sites the user hasn't customized (YouTube → Cinema)
    let mut keys: Vec<&str> = crate::site_mods::SITE_MODS.iter().map(|m| m.site_key()).collect();
    keys.extend(crate::site_mods::FOCUS_SITES.iter().map(|(k, _)| *k));
    keys.sort_unstable();
    keys.dedup();
    let choice_for = |key: &str| -> String {
        cfg.site_choice.get(key).cloned().unwrap_or_else(|| crate::site_mods::default_choice(key).to_string())
    };
    let chosen: Vec<serde_json::Value> = keys
        .iter()
        .filter(|_| cfg.master_enabled)
        .filter_map(|k| crate::site_mods::by_id(&choice_for(k)))
        .map(|m| serde_json::json!({ "hosts": m.hosts, "css": m.css, "js": m.js, "name": m.name }))
        .collect();
    let focus_off: Vec<&str> = crate::site_mods::FOCUS_SITES
        .iter()
        .filter(|(key, _)| {
            let c = choice_for(key);
            c != "focus" && !crate::site_mods::by_id(&c).is_some_and(|m| m.keep_focus)
        })
        .map(|(_, pats)| *pats)
        .collect();
    let chosen_json = serde_json::to_string(&chosen).unwrap_or_else(|_| "[]".into());
    let focus_off_json = serde_json::to_string(&focus_off).unwrap_or_else(|_| "[]".into());

    let custom_rules_json = serde_json::to_string(
        &cfg.custom_mods
            .iter()
            .filter(|m| cfg.master_enabled && m.enabled)
            .collect::<Vec<&CustomFocusMod>>(),
    )
    .unwrap_or_else(|_| "[]".to_string());

    let yt_css_json = serde_json::to_string(&yt_css).unwrap_or_else(|_| "\"\"".to_string());
    let x_css_json = serde_json::to_string(&x_css).unwrap_or_else(|_| "\"\"".to_string());
    let global_css_json =
        serde_json::to_string(global_user_css).unwrap_or_else(|_| "\"\"".to_string());

    format!(
        r#"(function() {{
  const STYLE_ID = 'velox-focus-mod-style';
  const ytCss = {yt_css_json};
  const xCss = {x_css_json};
  const globalCss = {global_css_json};
  const customMods = {custom_rules_json};
  const siteMods = {chosen_json};
  const focusOff = {focus_off_json};

  function hostMatches(host, pattern) {{
    host = (host || '').toLowerCase();
    return pattern.split(',').some(raw => {{
      const clean = raw.trim().toLowerCase().replace(/^\*\./, '').replace(/^\./, '');
      return clean && (host === clean || host.endsWith('.' + clean));
    }});
  }}

  function applyVeloxFocus() {{
    const host = (window.location && window.location.hostname || '').toLowerCase();
    let css = globalCss ? globalCss + '\n' : '';
    const active = [];
    const noFocus = focusOff.some(p => hostMatches(host, p));
    for (const m of siteMods) {{
      if (hostMatches(host, m.hosts)) {{
        css += (m.css || '') + '\n';
        active.push(m.name);
        if (m.js) {{ try {{ (new Function(m.js))(); }} catch (_) {{}} }}
      }}
    }}
    if (!noFocus && ytCss && hostMatches(host, 'youtube.com, m.youtube.com')) {{
      css += ytCss + '\n';
      active.push('YouTube Focus');
      try {{ {yt_js} }} catch (_) {{}}
    }}
    if (!noFocus && xCss && hostMatches(host, 'x.com, twitter.com')) {{
      css += xCss + '\n';
      active.push('X Focus');
      try {{ {x_js} }} catch (_) {{}}
    }}
    for (const m of customMods) {{
      if (hostMatches(host, m.host_pattern)) {{
        css += (m.css || '') + '\n';
        active.push(m.name);
      }}
    }}
    let el = document.getElementById(STYLE_ID);
    if (!css.trim()) {{
      if (el) el.remove();
      if (document.documentElement) document.documentElement.removeAttribute('data-velox-focus');
      window.__veloxFocusMods = [];
      return;
    }}
    if (!el) {{
      el = document.createElement('style');
      el.id = STYLE_ID;
      el.setAttribute('data-velox', 'true');
      (document.head || document.documentElement).appendChild(el);
    }}
    if (el.textContent !== css) el.textContent = css;
    if (document.documentElement) {{
      document.documentElement.setAttribute('data-velox-focus', active.join(','));
    }}
    window.__veloxFocusMods = active;
  }}

  applyVeloxFocus();
  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', applyVeloxFocus, {{ once: true }});
  }}
  // Keep applied across YouTube / X SPA pushState route changes
  if (!window.__veloxSpaHooked) {{
    window.__veloxSpaHooked = true;
    const origPush = history.pushState;
    history.pushState = function() {{
      const ret = origPush.apply(this, arguments);
      setTimeout(applyVeloxFocus, 50);
      return ret;
    }};
    window.addEventListener('popstate', () => setTimeout(applyVeloxFocus, 50));
    window.addEventListener('yt-navigate-finish', applyVeloxFocus);
  }}
}})();"#
    )
}

pub fn build_youtube_css(cfg: &YouTubeFocusConfig) -> String {
    let mut css = String::from(
        "/* Velox YouTube Focus Mod — keeps player, search, and subscriptions; hides distraction feeds */\n",
    );

    if cfg.hide_shorts {
        css.push_str(
            r#"
ytd-reel-shelf-renderer,
ytd-rich-shelf-renderer[is-shorts],
ytd-guide-entry-renderer a[title="Shorts"],
ytd-mini-guide-entry-renderer[aria-label="Shorts"],
a[href^="/shorts"],
ytm-reel-shelf-renderer,
grid-shelf-view-model:has(a[href^="/shorts"]) {
  display: none !important;
}
"#,
        );
    }

    if cfg.hide_home_feed {
        css.push_str(
            r#"
ytd-browse[page-subtype="home"] ytd-rich-grid-renderer,
ytd-browse[page-subtype="home"] #contents,
ytd-browse[page-subtype="home"] ytd-feed-filter-chip-bar-renderer {
  display: none !important;
}
ytd-browse[page-subtype="home"]::after {
  content: "Velox Focus active — use the search bar or Subscriptions";
  display: block;
  text-align: center;
  margin-top: 22vh;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif;
  font-size: 14px;
  color: rgba(128, 128, 136, 0.85);
  letter-spacing: -0.01em;
}
"#,
        );
    }

    if cfg.hide_recommendations {
        css.push_str(
            r#"
#secondary,
#related,
ytd-watch-next-secondary-results-renderer,
.ytp-suggestion-set,
.ytp-pause-overlay {
  display: none !important;
}
ytd-watch-flexy #primary {
  max-width: 1120px !important;
  margin: 0 auto !important;
}
"#,
        );
    }

    if cfg.hide_comments {
        css.push_str(
            r#"
#comments,
ytd-comments {
  display: none !important;
}
"#,
        );
    }

    if cfg.hide_end_cards {
        css.push_str(
            r#"
.ytp-ce-element,
.ytp-endscreen-content,
.html5-endscreen {
  display: none !important;
}
"#,
        );
    }

    if cfg.hide_live_chat {
        css.push_str(
            r#"
#chat,
ytd-live-chat-frame {
  display: none !important;
}
"#,
        );
    }

    css
}

pub fn build_youtube_js(cfg: &YouTubeFocusConfig) -> String {
    if !cfg.hide_shorts {
        return String::new();
    }
    // Redirect /shorts/<id> cleanly to standard /watch?v=<id> if opened directly
    r#"
if (window.location.pathname.startsWith('/shorts/')) {
  const id = window.location.pathname.split('/')[2];
  if (id) window.location.replace('/watch?v=' + id);
}
"#
    .to_string()
}

pub fn build_x_css(cfg: &XFocusConfig) -> String {
    let mut css = String::from(
        "/* Velox X Focus Mod — keeps timeline, search, composer, DMs; hides noise */\n",
    );

    if cfg.hide_trends {
        css.push_str(
            r#"
[data-testid="sidebarColumn"] [aria-label*="Timeline: Trending"],
[data-testid="sidebarColumn"] [aria-label*="Explore"],
[data-testid="trend"],
aside[aria-label*="What’s happening"],
aside[aria-label*="What's happening"] {
  display: none !important;
}
"#,
        );
    }

    if cfg.hide_who_to_follow {
        css.push_str(
            r#"
aside[aria-label="Who to follow"],
[data-testid="UserCell"][data-velox-wtf="1"] {
  display: none !important;
}
"#,
        );
    }

    if cfg.hide_grok_and_upsells {
        css.push_str(
            r#"
a[href="/i/grok"],
a[href="/i/premium_sign_up"],
a[href="/i/verified-orgs-signup"],
aside[aria-label="Subscribe to Premium"],
[data-testid="GrokDrawer"],
[data-testid="super-upsell-UpsellCardRenderProperties"] {
  display: none !important;
}
"#,
        );
    }

    if cfg.hide_metrics {
        css.push_str(
            r#"
[data-testid="reply"] span,
[data-testid="retweet"] span,
[data-testid="like"] span,
a[href$="/analytics"] {
  display: none !important;
}
"#,
        );
    }

    if cfg.center_timeline {
        css.push_str(
            r#"
[data-testid="sidebarColumn"] {
  display: none !important;
}
[data-testid="primaryColumn"] {
  max-width: 680px !important;
  margin: 0 auto !important;
}
"#,
        );
    }

    css
}

pub fn build_x_js(_cfg: &XFocusConfig) -> String {
    String::new()
}

/// Generates a lightweight WebKit `WKContentRuleList` JSON rule set to block
/// major third-party ad/tracker scripts (reduces memory, CPU, and network noise
/// while never breaking OAuth providers like accounts.google.com, github.com, appleid.apple.com).
/// WebKit content rules blocking common third-party trackers.
/// WebKit's rule regex has no `|` disjunction support, so each pattern is its own rule.
pub fn privacy_content_rules_json() -> String {
    const PATTERNS: &[&str] = &[
        r"doubleclick\.net",
        r"googlesyndication\.com",
        r"google-analytics\.com",
        r"googletagmanager\.com",
        r"adservice\.google\.",
        r"connect\.facebook\.net/en_US/fbevents",
        r"scorecardresearch\.com",
        r"taboola\.com",
        r"outbrain\.com",
        r"criteo\.com",
        r"hotjar\.com",
        r"mixpanel\.com",
        r"segment\.io/v1/t",
    ];
    let rules: Vec<serde_json::Value> = PATTERNS
        .iter()
        .map(|p| {
            serde_json::json!({
                "trigger": { "url-filter": p, "load-type": ["third-party"] },
                "action": { "type": "block" }
            })
        })
        .collect();
    serde_json::Value::Array(rules).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_rules_have_no_disjunctions() {
        let json = privacy_content_rules_json();
        let rules: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        assert!(rules.len() > 10);
        for r in rules {
            assert!(!r["trigger"]["url-filter"].as_str().unwrap().contains('|'));
        }
    }

    #[test]
    fn matches_youtube_and_x_focus_mods() {
        let cfg = FocusModsConfig::default();

        let yt = active_mods_for_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ", &cfg);
        // Default YouTube style: Cinema on watch pages + Focus everywhere else
        assert!(yt.iter().any(|m| m.id == "yt-cinema"));
        let focus = yt.iter().find(|m| m.id == "builtin_youtube").expect("focus kept");
        assert!(focus.css.contains("ytd-reel-shelf-renderer"));
        assert!(focus.css.contains("#secondary"));

        let x = active_mods_for_url("https://x.com/home", &cfg);
        // Default X style: Reader
        assert_eq!(x.len(), 1);
        assert_eq!(x[0].id, "x-reader");
        assert!(x[0].css.contains("sidebarColumn"));

        let ddg = active_mods_for_url("https://duckduckgo.com/?q=rust", &cfg);
        assert!(ddg.is_empty());
    }

    #[test]
    fn master_toggle_disables_all_mods() {
        let mut cfg = FocusModsConfig::default();
        cfg.master_enabled = false;
        assert!(active_mods_for_url("https://www.youtube.com/", &cfg).is_empty());
        assert!(active_mods_for_url("https://x.com/", &cfg).is_empty());
    }

    #[test]
    fn custom_focus_mod_matches_subdomains() {
        let mut cfg = FocusModsConfig::default();
        cfg.custom_mods.push(CustomFocusMod {
            id: "hn".into(),
            name: "HN Minimal".into(),
            host_pattern: "news.ycombinator.com".into(),
            enabled: true,
            css: ".pagetop { opacity: 0.7; }".into(),
            js: String::new(),
        });
        let mods = active_mods_for_url("https://news.ycombinator.com/news", &cfg);
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].name, "HN Minimal");
    }
}
