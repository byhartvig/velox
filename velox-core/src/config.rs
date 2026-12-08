use serde::{Deserialize, Serialize};
use std::path::Path;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivateSearchEngine {
    DuckDuckGo,
    Kagi,
    Brave,
    Startpage,
    Qwant,
    Custom,
}

impl Default for PrivateSearchEngine {
    fn default() -> Self {
        Self::DuckDuckGo
    }
}

impl PrivateSearchEngine {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Kagi => "Kagi",
            Self::Brave => "Brave Search",
            Self::Startpage => "Startpage",
            Self::Qwant => "Qwant",
            Self::Custom => "Custom",
        }
    }

    pub fn home_url(&self, custom_template: &str) -> String {
        match self {
            Self::DuckDuckGo => "https://duckduckgo.com/".to_string(),
            Self::Kagi => "https://kagi.com/".to_string(),
            Self::Brave => "https://search.brave.com/".to_string(),
            Self::Startpage => "https://www.startpage.com/".to_string(),
            Self::Qwant => "https://www.qwant.com/".to_string(),
            Self::Custom => {
                if let Ok(parsed) = Url::parse(custom_template) {
                    format!("{}://{}/", parsed.scheme(), parsed.host_str().unwrap_or("duckduckgo.com"))
                } else {
                    "https://duckduckgo.com/".to_string()
                }
            }
        }
    }

    pub fn search_url(&self, query: &str, custom_template: &str) -> String {
        let encoded = url_encode_query(query);
        let template = match self {
            Self::DuckDuckGo => "https://duckduckgo.com/?q={query}",
            Self::Kagi => "https://kagi.com/search?q={query}",
            Self::Brave => "https://search.brave.com/search?q={query}",
            Self::Startpage => "https://www.startpage.com/do/dsearch?query={query}",
            Self::Qwant => "https://www.qwant.com/?q={query}",
            Self::Custom => {
                if custom_template.contains("{query}") {
                    custom_template
                } else {
                    "https://duckduckgo.com/?q={query}"
                }
            }
        };
        template.replace("{query}", &encoded)
    }

    pub fn all() -> &'static [PrivateSearchEngine] {
        &[
            Self::DuckDuckGo,
            Self::Kagi,
            Self::Brave,
            Self::Startpage,
            Self::Qwant,
            Self::Custom,
        ]
    }
}

fn url_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            b => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

impl Default for ThemeMode {
    fn default() -> Self {
        // Per Design-DNA: Light mode default
        Self::Light
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopBarDensity {
    Compact,
    Comfortable,
    Minimal,
}

impl Default for TopBarDensity {
    fn default() -> Self {
        Self::Comfortable
    }
}

impl TopBarDensity {
    pub fn tab_row_height(&self) -> f64 {
        match self {
            Self::Compact => 30.0,
            Self::Comfortable => 36.0,
            Self::Minimal => 28.0,
        }
    }

    pub fn nav_row_height(&self) -> f64 {
        match self {
            Self::Compact => 34.0,
            Self::Comfortable => 40.0,
            Self::Minimal => 32.0,
        }
    }

    /// Height of the single-row top bar.
    pub fn total_height(&self) -> f64 {
        match self {
            Self::Compact => 36.0,
            Self::Comfortable => 40.0,
            Self::Minimal => 34.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    pub theme: ThemeMode,
    /// Single accent color hex (e.g. "#0066FF")
    pub accent_hex: String,
    pub top_bar_density: TopBarDensity,
    /// Enable macOS Liquid Glass / translucent vibrancy on the top bar
    pub liquid_glass: bool,
    /// 0.55..=1.0
    pub glass_opacity: f64,
    /// Default WebView page zoom (0.75..=2.0)
    pub default_zoom: f64,
    pub show_ram_badge: bool,
    /// Show back / forward / reload buttons in the single-row top bar (gestures + ⌘[ ⌘] always work)
    pub show_nav_buttons: bool,
    /// Custom motion (drawer slide, tab crossfades, Ctrl+Tab switcher). Also off with macOS "Reduce motion".
    pub animations: bool,
    /// Slim glass dock on the right with apps (AI usage + your web apps)
    pub show_dock: bool,
    /// Tabs in a slim column on the left instead of the top row
    pub side_tabs: bool,
    /// Block media *with sound* from autoplaying (silent autoplay still allowed)
    pub block_autoplay: bool,
    pub show_focus_badge: bool,
    pub show_tab_groups: bool,
    /// Optional user CSS injected on every page
    pub global_user_css: String,
    /// Open the calm start page (velox://start) on the first launch of the day
    pub morning_brief: bool,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            accent_hex: "#0066FF".to_string(),
            top_bar_density: TopBarDensity::Comfortable,
            liquid_glass: true,
            glass_opacity: 0.72,
            default_zoom: 1.0,
            show_ram_badge: false,
            show_nav_buttons: false,
            animations: true,
            block_autoplay: true,
            show_dock: true,
            side_tabs: false,
            show_focus_badge: true,
            show_tab_groups: true,
            global_user_css: String::new(),
            morning_brief: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    /// Automatically hibernate inactive tabs after N seconds (0 = disabled)
    pub auto_hibernate_secs: u64,
    /// Maximum live WKWebView instances kept in RAM at once (inactive oldest hibernate first)
    pub max_active_webviews: usize,
    /// Keep restored tabs from previous session hibernated until clicked
    pub restore_tabs_hibernated: bool,
    /// Enable WebKit WKContentRuleList tracker/ad blocking to save RAM & network
    pub content_blocking_enabled: bool,
    /// Close tabs not opened for this many days (0 = never). Archived tabs stay in history.
    pub auto_archive_days: u32,
    /// Put background tabs to sleep immediately when macOS reports memory pressure
    pub sleep_on_memory_pressure: bool,
    /// Pause video/audio when you switch away from a tab
    pub pause_background_media: bool,
    /// Pop the video into picture-in-picture when you leave a tab that's playing
    pub auto_pip: bool,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            auto_hibernate_secs: 180,
            max_active_webviews: 3,
            restore_tabs_hibernated: true,
            content_blocking_enabled: true,
            auto_archive_days: 0,
            sleep_on_memory_pressure: true,
            pause_background_media: false,
            auto_pip: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyConfig {
    pub search_engine: PrivateSearchEngine,
    pub custom_search_template: String,
    /// Automatically upgrade bare hosts and http:// URLs to https:// (except localhost / local IPs)
    pub https_only_mode: bool,
    pub block_trackers: bool,
    pub homepage_url: String,
    /// Hide cookie banners and pick "reject" where possible
    pub hide_cookie_banners: bool,
    /// Sites where ad & tracker blocking is turned off
    pub ad_allowlist: Vec<String>,
    /// Remembered page zoom per site
    pub site_zoom: std::collections::BTreeMap<String, f64>,
    /// Remembered camera / microphone decisions, keyed "host|what"
    pub site_permissions: std::collections::BTreeMap<String, bool>,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            site_permissions: std::collections::BTreeMap::new(),
            hide_cookie_banners: true,
            ad_allowlist: Vec::new(),
            site_zoom: std::collections::BTreeMap::new(),
            search_engine: PrivateSearchEngine::DuckDuckGo,
            custom_search_template: "https://duckduckgo.com/?q={query}".to_string(),
            https_only_mode: true,
            block_trackers: true,
            homepage_url: "https://duckduckgo.com/".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct YouTubeFocusConfig {
    pub enabled: bool,
    pub hide_shorts: bool,
    pub hide_home_feed: bool,
    pub hide_recommendations: bool,
    pub hide_comments: bool,
    pub hide_end_cards: bool,
    pub hide_live_chat: bool,
}

impl Default for YouTubeFocusConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hide_shorts: true,
            hide_home_feed: true,
            hide_recommendations: true,
            hide_comments: false,
            hide_end_cards: true,
            hide_live_chat: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct XFocusConfig {
    pub enabled: bool,
    pub hide_trends: bool,
    pub hide_who_to_follow: bool,
    pub hide_grok_and_upsells: bool,
    pub hide_metrics: bool,
    pub center_timeline: bool,
}

impl Default for XFocusConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hide_trends: true,
            hide_who_to_follow: true,
            hide_grok_and_upsells: true,
            hide_metrics: false,
            center_timeline: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomFocusMod {
    pub id: String,
    pub name: String,
    /// Comma-separated host patterns, e.g. "reddit.com, old.reddit.com" or "*.news.ycombinator.com"
    pub host_pattern: String,
    pub enabled: bool,
    pub css: String,
    #[serde(default)]
    pub js: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusModsConfig {
    pub master_enabled: bool,
    pub youtube: YouTubeFocusConfig,
    pub x: XFocusConfig,
    pub custom_mods: Vec<CustomFocusMod>,
    /// Sites blocked while Focus mode is on (distraction shield), e.g. "reddit.com"
    pub blocked_sites: Vec<String>,
    /// Chosen style per site key ("youtube.com" → "yt-theater" | "focus" | "off")
    pub site_choice: std::collections::BTreeMap<String, String>,
}

impl Default for FocusModsConfig {
    fn default() -> Self {
        Self {
            master_enabled: true,
            youtube: YouTubeFocusConfig::default(),
            x: XFocusConfig::default(),
            custom_mods: Vec::new(),
            blocked_sites: Vec::new(),
            site_choice: std::collections::BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomAiCli {
    pub id: String,
    pub name: String,
    pub binary: String,
    /// Arguments template; `{prompt}` is substituted with the full prompt.
    /// If `{prompt}` is omitted, the prompt is passed via stdin.
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// Preferred CLI id (e.g. "claude", "codex", "opencode", "agy", or custom id)
    pub preferred_cli: String,
    pub include_page_text: bool,
    pub max_context_chars: usize,
    pub timeout_secs: u64,
    pub custom_clis: Vec<CustomAiCli>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            preferred_cli: "claude".to_string(),
            include_page_text: true,
            max_context_chars: 12_000,
            timeout_secs: 90,
            custom_clis: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VeloxConfig {
    /// Spaces: separate sets of tabs with their own cookies/logins (e.g. Personal, Work)
    pub spaces: Vec<SpaceConfig>,
    /// Web apps in the right dock
    pub dock_apps: Vec<DockApp>,
    pub current_space: String,
    /// Day (YYYY-MM-DD) the morning brief was last shown
    pub last_brief_day: String,
    pub appearance: AppearanceConfig,
    pub memory: MemoryConfig,
    pub privacy: PrivacyConfig,
    pub focus_mods: FocusModsConfig,
    pub ai: AiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SpaceConfig {
    pub id: String,
    pub name: String,
    /// Hex color
    pub color: String,
    /// Lucide icon name
    pub icon: String,
    /// Notes the assistant gets with every question in this space (project, stack, tone…)
    #[serde(default)]
    pub ai_context: String,
    /// The project this space is about: a GitHub repo and its local checkout.
    /// Older configs stored just the folder as a string; that still loads.
    #[serde(default, deserialize_with = "space_repo_compat")]
    pub repo: SpaceRepo,
    /// The project's local dev server (e.g. `http://localhost:3000`)
    #[serde(default)]
    pub dev_url: String,
    /// Pinned project resources: docs, dashboards, staging, the issue tracker…
    #[serde(default)]
    pub links: Vec<WorkspaceLink>,
    /// Overrides the repository T3 Code knows this project by (`owner/name` on GitHub, else
    /// its URL). Empty uses `repo.github`. Prompt links open their draft in that T3 project.
    #[serde(default)]
    pub t3_repo: String,
    /// T3 provider for new threads (`claude`, `codex`, `cursor`…); empty uses T3's default
    #[serde(default)]
    pub t3_provider: String,
    /// Model for that provider (e.g. `gpt-5.5`, `opus`); empty uses the provider's default
    #[serde(default)]
    pub t3_model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkspaceLink {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct SpaceRepo {
    /// `owner/name` on GitHub (may be empty for a local-only repo)
    pub github: String,
    /// Absolute path of the local checkout
    pub path: String,
}

/// Accepts `repo = { github, path }` and the older `repo = "~/code/app"`.
fn space_repo_compat<'de, D: serde::Deserializer<'de>>(d: D) -> Result<SpaceRepo, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Folder(String),
        Repo(SpaceRepo),
    }
    Ok(match Either::deserialize(d)? {
        Either::Folder(path) => SpaceRepo { github: String::new(), path },
        Either::Repo(repo) => repo,
    })
}

impl SpaceRepo {
    pub fn is_set(&self) -> bool {
        !self.path.trim().is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DockApp {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Space this app belongs to ("" = every space)
    #[serde(default)]
    pub space_id: String,
}

pub fn default_spaces() -> Vec<SpaceConfig> {
    vec![SpaceConfig {
        id: "default".into(),
        name: "Personal".into(),
        color: "#0066FF".into(),
        icon: "house".into(),
        ai_context: String::new(),
        repo: SpaceRepo::default(),
        dev_url: String::new(),
        links: Vec::new(),
        t3_repo: String::new(),
        t3_provider: String::new(),
        t3_model: String::new(),
    }]
}

impl Default for VeloxConfig {
    fn default() -> Self {
        Self {
            spaces: default_spaces(),
            dock_apps: Vec::new(),
            current_space: "default".into(),
            last_brief_day: String::new(),
            appearance: AppearanceConfig::default(),
            memory: MemoryConfig::default(),
            privacy: PrivacyConfig::default(),
            focus_mods: FocusModsConfig::default(),
            ai: AiConfig::default(),
        }
    }
}

impl VeloxConfig {
    pub fn load_or_default(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(content) => toml::from_str(&content).unwrap_or_default(),
            Err(_) => {
                let cfg = Self::default();
                let _ = cfg.save(path);
                cfg
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let serialized = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, serialized).map_err(|e| e.to_string())
    }

    /// Resolves user input in the omnibox to a navigable URL:
    /// - Full URLs (`https://...`, `http://...`, `file://...`, `about:...`) are respected (with HTTPS upgrade if enabled for non-local hosts)
    /// - Domain-like inputs (`youtube.com`, `x.com/home`, `localhost:3000`) become `https://` (or `http://` for localhost/LAN)
    /// - Search queries use the configured private search engine (DuckDuckGo by default, never Google)
    pub fn resolve_omnibox_input(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return self
                .privacy
                .search_engine
                .home_url(&self.privacy.custom_search_template);
        }

        // Explicit scheme
        if let Ok(mut parsed) = Url::parse(trimmed) {
            match parsed.scheme() {
                "http" => {
                    if self.privacy.https_only_mode && !is_local_host(parsed.host_str()) {
                        let _ = parsed.set_scheme("https");
                    }
                    return parsed.to_string();
                }
                "https" | "file" | "about" | "data" | "velox" => return parsed.to_string(),
                _ => {}
            }
        }

        // Localhost or IP with optional port
        if !trimmed.contains(' ') {
            let host_part = trimmed.split('/').next().unwrap_or("");
            let host_only = host_part.split(':').next().unwrap_or("");
            if is_local_host(Some(host_only)) {
                return format!("http://{}", trimmed);
            }
            // Looks like a domain (has a dot, no spaces, valid-ish TLD)
            if host_only.contains('.')
                && !host_only.starts_with('.')
                && !host_only.ends_with('.')
                && host_only
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
            {
                let scheme = if self.privacy.https_only_mode {
                    "https"
                } else {
                    "http"
                };
                return format!("{}://{}", scheme, trimmed);
            }
        }

        self.privacy
            .search_engine
            .search_url(trimmed, &self.privacy.custom_search_template)
    }

    /// Parses `appearance.accent_hex` into `(r, g, b)` floats in `0.0..=1.0`.
    pub fn accent_rgb(&self) -> (f64, f64, f64) {
        parse_hex_rgb(&self.appearance.accent_hex).unwrap_or((0.0, 0.4, 1.0))
    }
}

pub fn is_local_host(host: Option<&str>) -> bool {
    match host {
        Some(h) => {
            let h = h.to_ascii_lowercase();
            h == "localhost"
                || h == "127.0.0.1"
                || h == "::1"
                || h == "[::1]"
                || h.ends_with(".local")
                || h.starts_with("192.168.")
                || h.starts_with("10.")
        }
        None => false,
    }
}

pub fn parse_hex_rgb(hex: &str) -> Option<(f64, f64, f64)> {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()? as f64 / 255.0;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()? as f64 / 255.0;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()? as f64 / 255.0;
    Some((r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_search_engine_is_private_not_google() {
        let cfg = VeloxConfig::default();
        assert_eq!(cfg.privacy.search_engine, PrivateSearchEngine::DuckDuckGo);
        let url = cfg.resolve_omnibox_input("rust macos webkit");
        assert!(url.starts_with("https://duckduckgo.com/?q="));
        assert!(!url.contains("google.com"));
    }

    #[test]
    fn https_upgrade_and_localhost_exception() {
        let cfg = VeloxConfig::default();
        assert_eq!(
            cfg.resolve_omnibox_input("youtube.com"),
            "https://youtube.com"
        );
        assert_eq!(
            cfg.resolve_omnibox_input("http://example.com/path"),
            "https://example.com/path"
        );
        assert_eq!(
            cfg.resolve_omnibox_input("localhost:3000/callback"),
            "http://localhost:3000/callback"
        );
        assert_eq!(
            cfg.resolve_omnibox_input("http://127.0.0.1:8080/oauth"),
            "http://127.0.0.1:8080/oauth"
        );
    }

    #[test]
    fn switch_private_search_engines() {
        let mut cfg = VeloxConfig::default();
        cfg.privacy.search_engine = PrivateSearchEngine::Kagi;
        assert_eq!(
            cfg.resolve_omnibox_input("hello world"),
            "https://kagi.com/search?q=hello+world"
        );
        cfg.privacy.search_engine = PrivateSearchEngine::Brave;
        assert_eq!(
            cfg.resolve_omnibox_input("rust"),
            "https://search.brave.com/search?q=rust"
        );
    }
}

#[cfg(test)]
mod space_repo_tests {
    use super::*;

    #[test]
    fn older_string_repo_still_loads() {
        let old: SpaceConfig = toml::from_str("id = \"a\"\nname = \"A\"\ncolor = \"#fff\"\nicon = \"house\"\nrepo = \"~/code/app\"\n").unwrap();
        assert_eq!(old.repo, SpaceRepo { github: String::new(), path: "~/code/app".into() });
        let new: SpaceConfig = toml::from_str("id = \"a\"\nname = \"A\"\ncolor = \"#fff\"\nicon = \"house\"\n[repo]\ngithub = \"acme/app\"\npath = \"/x\"\n").unwrap();
        assert_eq!(new.repo.github, "acme/app");
        let none: SpaceConfig = toml::from_str("id = \"a\"\nname = \"A\"\ncolor = \"#fff\"\nicon = \"house\"\n").unwrap();
        assert!(!none.repo.is_set());
    }
}
