//! `velox://settings`: Settings as a real browser page with a category sidebar.
//! The page is served by a `velox:` URL scheme handler registered on every tab, and talks
//! back through the existing `veloxBridge` handler (only accepted from the velox: origin).

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSData, NSObject, NSString, NSURLResponse};
use objc2_web_kit::{WKURLSchemeHandler, WKURLSchemeTask, WKWebView, WKWebViewConfiguration};
use serde_json::{json, Value};
use std::cell::RefCell;
use velox_core::ai_cli::DiscoveredAiCli;
use velox_core::config::{PrivateSearchEngine, VeloxConfig};

pub const SETTINGS_URL: &str = "velox://settings";

pub fn is_settings_url(url: &str) -> bool {
    url.starts_with("velox://settings")
}

pub const LATER_URL: &str = "velox://later";
pub const START_URL: &str = "velox://start";
pub const WORKSPACE_URL: &str = "velox://workspace";

/// Read later and the start page share one small stylesheet + icon set.
fn pages_html(host: &str) -> String {
    let (title, body) = match host {
        "later" => ("Read later", include_str!("../assets/later.html")),
        "workspace" => ("Workspace", include_str!("../assets/workspace.html")),
        _ => ("Start", include_str!("../assets/start.html")),
    };
    include_str!("../assets/pages_base.html")
        .replace("__TITLE__", title)
        .replace("__BODY__", body)
        .replace("__ICONS__", include_str!("../assets/settings_icons.json"))
}

fn page_html() -> String {
    include_str!("../assets/settings.html").replace("__ICONS__", include_str!("../assets/settings_icons.json"))
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxSchemeHandler"]
    pub struct VeloxSchemeHandler;

    unsafe impl NSObjectProtocol for VeloxSchemeHandler {}

    unsafe impl WKURLSchemeHandler for VeloxSchemeHandler {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _wv: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            unsafe {
                let req = task.request();
                let Some(url) = req.URL() else { return };
                let host = url.host().map(|h| h.to_string()).unwrap_or_default();
                let body = if host == "settings" {
                    page_html()
                } else if host == "later" || host == "start" || host == "workspace" {
                    pages_html(&host)
                } else {
                    "<!doctype html><title>Velox</title><body style=\"font:14px -apple-system;color:#8E8E96;padding:48px\">Nothing here.</body>".to_string()
                };
                let bytes = body.into_bytes();
                let resp = NSURLResponse::initWithURL_MIMEType_expectedContentLength_textEncodingName(
                    <NSURLResponse as objc2::AnyThread>::alloc(),
                    &url,
                    Some(&NSString::from_str("text/html")),
                    bytes.len() as isize,
                    Some(&NSString::from_str("utf-8")),
                );
                task.didReceiveResponse(&resp);
                task.didReceiveData(&NSData::with_bytes(&bytes));
                task.didFinish();
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _wv: &WKWebView, _task: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }
);

thread_local! {
    static HANDLER: RefCell<Option<Retained<VeloxSchemeHandler>>> = const { RefCell::new(None) };
}

/// Registers the `velox:` scheme on a tab configuration (before the web view is created).
pub fn register(mtm: MainThreadMarker, cfg: &WKWebViewConfiguration) {
    let handler = HANDLER.with(|h| {
        h.borrow_mut()
            .get_or_insert_with(|| unsafe { msg_send![VeloxSchemeHandler::alloc(mtm), init] })
            .clone()
    });
    unsafe { cfg.setURLSchemeHandler_forURLScheme(Some(ProtocolObject::from_ref(&*handler)), &NSString::from_str("velox")) };
}

/// Everything the page needs to render: the config plus choices that live in code.
pub fn state(cfg: &VeloxConfig, clis: &[DiscoveredAiCli], dark: bool) -> Value {
    let engines: Vec<Value> = PrivateSearchEngine::all()
        .iter()
        .map(|e| json!({ "id": serde_json::to_value(e).unwrap_or(Value::Null), "name": e.display_name() }))
        .collect();
    let accents: Vec<Value> = crate::settings::ACCENTS.iter().map(|(n, h)| json!({ "name": n, "hex": h })).collect();
    let clis: Vec<Value> = clis.iter().map(|c| json!({ "id": c.id, "name": c.name })).collect();

    // One entry per site with built-in styles
    let mut sites: Vec<(String, String)> = Vec::new();
    for (key, _) in velox_core::site_mods::FOCUS_SITES {
        sites.push((key.to_string(), String::new()));
    }
    for m in velox_core::site_mods::SITE_MODS {
        let k = m.site_key().to_string();
        if !sites.iter().any(|(s, _)| *s == k) {
            sites.push((k, String::new()));
        }
    }
    let styles: Vec<Value> = sites
        .iter()
        .map(|(site, _)| {
            let mut options = vec![json!({ "id": "off", "name": "Original", "description": "The site as it is" })];
            if velox_core::site_mods::FOCUS_SITES.iter().any(|(k, _)| k == site) {
                options.push(json!({ "id": "focus", "name": "Focus", "description": "Hides the clutter you pick under Focus" }));
            }
            for m in velox_core::site_mods::SITE_MODS.iter().filter(|m| m.site_key() == site) {
                options.push(json!({ "id": m.id, "name": m.name, "description": m.description }));
            }
            let name = match site.as_str() {
                "youtube.com" => "YouTube".to_string(),
                "x.com" => "X".to_string(),
                "news.ycombinator.com" => "Hacker News".to_string(),
                "reddit.com" | "www.reddit.com" => "Reddit".to_string(),
                s if s.contains("wikipedia") => "Wikipedia".to_string(),
                s => s.to_string(),
            };
            json!({ "site": site, "name": name, "default": velox_core::site_mods::default_choice(site), "options": options })
        })
        .collect();

    json!({
        "config": serde_json::to_value(cfg).unwrap_or(Value::Null),
        "meta": { "engines": engines, "accents": accents, "clis": clis, "styles": styles, "dark": dark },
    })
}

/// Sets `value` at a JSON pointer inside the config, creating object keys as needed.
/// Returns the new config if it still deserializes.
pub fn apply_set(cfg: &VeloxConfig, pointer: &str, value: Value) -> Option<VeloxConfig> {
    let mut root = serde_json::to_value(cfg).ok()?;
    let keys: Vec<String> = pointer.split('/').skip(1).map(|k| k.replace("~1", "/").replace("~0", "~")).collect();
    if keys.is_empty() || keys.iter().any(|k| k.starts_with("__")) {
        return None;
    }
    let mut node = &mut root;
    for k in &keys[..keys.len() - 1] {
        node = match node {
            Value::Object(map) => map.entry(k.clone()).or_insert_with(|| json!({})),
            Value::Array(arr) => arr.get_mut(k.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    let last = keys.last()?.clone();
    match node {
        Value::Object(map) => {
            // Only replace existing fields (or entries in maps like site_choice) — keeps types honest
            map.insert(last, value);
        }
        Value::Array(arr) => *arr.get_mut(last.parse::<usize>().ok()?)? = value,
        _ => return None,
    }
    serde_json::from_value(root).ok()
}
