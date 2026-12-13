use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_foundation::{CGRect, CGSize};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSString, NSURL,
    NSURLRequest,
};
use objc2_web_kit::{
    WKContentWorld, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKScriptMessage,
    WKScriptMessageHandler, WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;
use url::Url;

const SCHEME: &str = "velox-inspector";
const PANEL_URL: &str = "velox-inspector://panel/index.html";
const HTML: &str = include_str!("../assets/inspector.html");
const PAGE_HELPER: &str = include_str!("../assets/inspector_page.js");
const MAX_CAPTURE_BYTES: usize = 16_384;
const MAX_PANEL_MESSAGE: usize = 65_536;
const MAX_DEVTOOLS_REPLY: usize = 4 * 1024 * 1024;
const MAX_CONTEXT_BYTES: usize = 60_000;

const _: () = assert!(!HTML.is_empty(), "Inspector panel must contain HTML");

#[path = "inspector_frames.rs"]
mod frames;
pub use frames::FramePicker;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Message {
    Ready,
    ReviewPreview,
    Pick,
    Cancel,
    #[serde(alias = "clear-selection")]
    Clear,
    Close,
    ResetViewport,
    Viewport {
        width: Option<f64>,
        height: Option<f64>,
    },
    Handoff {
        doc: String,
        sections: Vec<(String, String)>,
    },
    CopyToT3 {
        #[serde(rename = "pinId")]
        pin_id: String,
        /// Context composed and reviewed by the user in the Agent tab.
        #[serde(default)]
        context: Option<String>,
    },
    /// DevTools request from the panel, answered through `window.veloxDevtoolsReply`.
    Devtools {
        id: u32,
        op: String,
        #[serde(default)]
        args: serde_json::Value,
    },
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub fn from_webview(bounds: CGSize, visible: CGSize, zoom: f64) -> Option<Self> {
        if ![
            bounds.width,
            bounds.height,
            visible.width,
            visible.height,
            zoom,
        ]
        .into_iter()
        .all(|n| n.is_finite() && n > 0.0)
        {
            return None;
        }
        let width = bounds.width.min(visible.width) / zoom;
        let height = bounds.height.min(visible.height) / zoom;
        (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
            .then_some(Self { width, height })
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct Bounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capture {
    tag: String,
    selector: String,
    bounds: Bounds,
    viewport: Size,
    styles: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    react_component: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    in_frame: bool,
}

impl Capture {
    pub fn from_picker(raw: &str) -> Option<Self> {
        let mut capture: Self = serde_json::from_str(raw).ok()?;
        if !valid_identifier(&capture.tag, 64)
            || !plain_text(&capture.selector, 512)
            || ![capture.bounds.x, capture.bounds.y]
                .into_iter()
                .all(|n| n.abs() <= 100_000.0)
            || ![
                capture.bounds.width,
                capture.bounds.height,
                capture.viewport.width,
                capture.viewport.height,
            ]
            .into_iter()
            .all(|n| (0.0..=100_000.0).contains(&n))
        {
            return None;
        }
        // Attribute values are deliberately excluded even if a picker emits them.
        if capture.selector.contains(['[', ']', '"', '\'', '=']) {
            capture.selector = capture.tag.clone();
        }
        capture.styles.retain(|property, value| {
            let property = property.replace('-', "").to_ascii_lowercase();
            matches!(
                property.as_str(),
                "display"
                    | "position"
                    | "boxsizing"
                    | "width"
                    | "height"
                    | "minwidth"
                    | "minheight"
                    | "maxwidth"
                    | "maxheight"
                    | "color"
                    | "backgroundcolor"
                    | "fontsize"
                    | "fontfamily"
                    | "fontweight"
                    | "lineheight"
                    | "letterspacing"
                    | "textalign"
                    | "texttransform"
                    | "margin"
                    | "margintop"
                    | "marginright"
                    | "marginbottom"
                    | "marginleft"
                    | "padding"
                    | "paddingtop"
                    | "paddingright"
                    | "paddingbottom"
                    | "paddingleft"
                    | "border"
                    | "bordercolor"
                    | "borderradius"
                    | "borderwidth"
                    | "borderstyle"
                    | "opacity"
                    | "overflow"
                    | "overflowx"
                    | "overflowy"
                    | "flexdirection"
                    | "flexwrap"
                    | "alignitems"
                    | "alignself"
                    | "justifycontent"
                    | "gap"
                    | "rowgap"
                    | "columngap"
                    | "gridtemplatecolumns"
                    | "gridtemplaterows"
                    | "visibility"
                    | "zindex"
            ) && plain_text(value, 160)
                && !value.to_ascii_lowercase().contains("url(")
        });
        capture.react_component = capture
            .react_component
            .filter(|name| valid_identifier(name, 100));
        Some(capture)
    }

    pub fn crop_rect(&self, size:objc2_core_foundation::CGSize, zoom:f64) -> Option<objc2_core_foundation::CGRect> {
        use objc2_core_foundation::{CGRect,CGPoint,CGSize};
        if self.in_frame || zoom<=0. {return None;}
        let b=&self.bounds;
        let x=(b.x*zoom).max(0.);
        let y=(b.y*zoom).max(0.);
        let w=((b.x+b.width)*zoom).min(size.width)-x;
        let h=((b.y+b.height)*zoom).min(size.height)-y;
        (w>0. && h>0.).then(||CGRect::new(CGPoint::new(x,y),CGSize::new(w,h)))
    }

    pub fn handoff(&self) -> String {
        format!(
            "Velox Inspector — selected element\n{}",
            serde_json::to_string_pretty(self).expect("validated Inspector capture")
        )
    }
}

fn plain_text(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn valid_identifier(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'$'))
}

#[derive(Serialize)]
pub struct Pin {
    pub id: String,
    pub name: String,
}

#[derive(Serialize)]
pub struct SecuritySignal<'a> {
    pub signal: &'a str,
    pub label: &'a str,
    pub value: &'a str,
    pub level: &'a str,
}

#[derive(Serialize)]
pub struct Security<'a> {
    pub signals: Vec<SecuritySignal<'a>>,
}

impl<'a> Security<'a> {
    pub fn from_webkit(
        scheme: &'a str,
        secure_content: bool,
        headers: Option<&BTreeMap<&'static str, bool>>,
    ) -> Self {
        let mut signals = vec![
            SecuritySignal {
                signal: "scheme",
                label: "Page scheme",
                value: if scheme == "https" { "HTTPS" } else { "HTTP" },
                level: if scheme == "https" { "ok" } else { "note" },
            },
            SecuritySignal {
                signal: "secure-content",
                label: "Only secure content (WebKit)",
                value: if secure_content { "Yes" } else { "No" },
                level: if secure_content { "ok" } else { "note" },
            },
        ];
        if let Some(headers) = headers {
            signals.extend(headers.iter().map(|(&header, &present)| SecuritySignal {
                signal: header,
                label: header,
                value: if present { "Present" } else { "Not observed" },
                level: if present { "ok" } else { "note" },
            }));
        }
        Self { signals }
    }
}

#[derive(Serialize)]
pub struct State<'a> {
    pub pins: Vec<Pin>,
    #[serde(rename = "selectedPinId")]
    pub selected_pin_id: Option<&'a str>,
    pub capture: Option<&'a Capture>,
    pub picking: bool,
    pub security: Option<Security<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Size>,
    #[serde(rename = "host", serialize_with = "serialize_host")]
    pub page_url: Option<&'a Url>,
    pub theme: &'a str,
    pub opaque: bool,
    pub status: &'a str,
    /// Changes whenever the inspected document changes, so the panel reloads its tree.
    pub doc: Option<String>,
    /// Origin and path of the inspected page, without query or fragment.
    pub page: Option<String>,
}

/// Origin and path for the panel and agent handoff: no credentials, query or fragment.
pub fn page_path(url: &Url) -> String {
    let mut url = url.clone();
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    url.to_string()
}

fn serialize_host<S: Serializer>(url: &Option<&Url>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(url.and_then(Url::host_str).unwrap_or_default())
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxInspectorDelegate"]
    pub struct InspectorDelegate;

    unsafe impl NSObjectProtocol for InspectorDelegate {}

    unsafe impl WKScriptMessageHandler for InspectorDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let parsed = unsafe {
                let frame = message.frameInfo();
                let Some(view) = message.webView() else {
                    return;
                };
                let source = frame.request().URL().and_then(|u| u.absoluteString());
                if !frame.isMainFrame() || !source.is_some_and(|url| url.to_string() == PANEL_URL) {
                    return;
                }
                let body = message.body();
                let Some(raw) = body.downcast_ref::<NSString>() else {
                    return;
                };
                if raw.length() > MAX_PANEL_MESSAGE {
                    return;
                }
                serde_json::from_str(&raw.to_string())
                    .ok()
                    .map(|message| (view, message))
            };
            if let Some((view, message)) = parsed {
                crate::app::on_inspector_message(&view, message);
            }
        }
    }

    unsafe impl WKNavigationDelegate for InspectorDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allowed = unsafe {
                action
                    .targetFrame()
                    .is_some_and(|frame| frame.isMainFrame())
                    && action
                        .request()
                        .URL()
                        .and_then(|u| u.absoluteString())
                        .is_some_and(|url| url.to_string() == PANEL_URL)
            };
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
    }

    unsafe impl WKURLSchemeHandler for InspectorDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            unsafe {
                let Some(url) = task.request().URL() else {
                    return;
                };
                let allowed = url
                    .absoluteString()
                    .is_some_and(|url| url.to_string() == PANEL_URL);
                let keys = [
                    NSString::from_str("Content-Type"),
                    NSString::from_str("Content-Security-Policy"),
                ];
                let values = [
                    NSString::from_str("text/html; charset=utf-8"),
                    NSString::from_str(
                        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'",
                    ),
                ];
                let headers = NSDictionary::from_retained_objects(&[&*keys[0], &*keys[1]], &values);
                let Some(response) =
                    NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                        NSHTTPURLResponse::alloc(),
                        &url,
                        if allowed { 200 } else { 404 },
                        None,
                        Some(&headers),
                    )
                else {
                    return;
                };
                task.didReceiveResponse(&response);
                if allowed {
                    task.didReceiveData(&NSData::with_bytes(HTML.as_bytes()));
                }
                task.didFinish();
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _view: &WKWebView, _task: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }
);

pub fn panel(mtm: MainThreadMarker) -> (Retained<WKWebView>, Retained<InspectorDelegate>) {
    unsafe {
        let delegate: Retained<InspectorDelegate> = msg_send![InspectorDelegate::alloc(mtm), init];
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        let content = config.userContentController();
        content.addScriptMessageHandler_name(
            ProtocolObject::from_ref(&*delegate),
            &NSString::from_str("veloxInspector"),
        );
        config.setURLSchemeHandler_forURLScheme(
            Some(ProtocolObject::from_ref(&*delegate)),
            &NSString::from_str(SCHEME),
        );
        let view =
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::ZERO, &config);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let url =
            NSURL::URLWithString(&NSString::from_str(PANEL_URL)).expect("Inspector panel URL");
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
        (view, delegate)
    }
}

pub fn render(view: &WKWebView, state: &State<'_>) {
    if let Ok(json) = serde_json::to_string(state) {
        crate::webview::run_js_void(view, &format!("window.veloxInspectorState?.({json})"));
    }
}

/// Operations served by `inspector_devtools.js` in the isolated picker world.
const ISOLATED_OPS: &[&str] = &[
    "root",
    "children",
    "reveal",
    "reveal-picked",
    "reveal-marked",
    "highlight",
    "unhighlight",
    "select",
    "styles",
    "computed",
    "capture",
    "set-style",
    "set-attr",
    "set-text",
    "remove-node",
    "toggle-hidden",
    "scroll-into-view",
    "mark-selected",
    "outer-html",
    "search",
    "responsive",
    "network",
];

/// Operations that need the page's own JavaScript world (React fibers, console).
const PAGE_OPS: &[&str] = &[
    "console-install",
    "console-drain",
    "console-clear",
    "react-tree",
    "react-inspect",
    "react-rect",
    "react-mark",
];

fn devtools_script(op: &str, args: &serde_json::Value) -> Option<(String, bool)> {
    let op_json = serde_json::to_string(op).ok()?;
    let args_json = serde_json::to_string(args).ok()?;
    if ISOLATED_OPS.contains(&op) {
        return Some((
            format!(
                "const r = typeof globalThis.veloxDevtools === 'function' ? globalThis.veloxDevtools({op_json}, {args_json}) : {{ error: 'Reload the page to inspect it.' }};\nreturn JSON.stringify(r);"
            ),
            false,
        ));
    }
    let helper = format!("const __velox = (() => {{\n{PAGE_HELPER}\n}})();\n");
    if PAGE_OPS.contains(&op) {
        return Some((
            format!(
                "{helper}try {{ return JSON.stringify({{ ok: await __velox.run({op_json}, {args_json}) }}); }} catch (e) {{ return JSON.stringify({{ error: String((e && e.message) || e) }}); }}"
            ),
            true,
        ));
    }
    if op == "eval" {
        let code = args.get("code")?.as_str()?;
        if code.len() > 50_000 {
            return None;
        }
        let tail = args
            .get("tail")
            .and_then(|t| t.as_str())
            .filter(|t| !t.trim().is_empty() && t.len() <= 50_000);
        let body = if let Some(tail) = tail {
            // Statements followed by a final expression, like a console.
            format!("{code}\nreturn ({tail}\n);")
        } else if args.get("mode").and_then(|m| m.as_str()) == Some("stmt") {
            format!("{code}\n")
        } else {
            format!("return ({code}\n);")
        };
        return Some((
            format!(
                "{helper}const __sel = document.querySelector('[data-velox-sel]');\nif (__sel) __sel.removeAttribute('data-velox-sel');\nlet __v;\ntry {{ __v = await (async ($0, $, $$) => {{\n{body}\n}})(__sel, typeof window.$ === 'function' ? window.$ : (s) => document.querySelector(s), typeof window.$$ === 'function' ? window.$$ : (s) => Array.from(document.querySelectorAll(s))); }} catch (e) {{ return JSON.stringify({{ ok: {{ thrown: true, value: __velox.preview(e, 2) }} }}); }}\nreturn JSON.stringify({{ ok: {{ value: __velox.preview(__v, 2), type: __v === null ? 'null' : typeof __v }} }});"
            ),
            true,
        ));
    }
    None
}

/// Runs a DevTools operation in the inspected page's main frame.
pub fn devtools(
    view: &WKWebView,
    mtm: MainThreadMarker,
    op: &str,
    args: &serde_json::Value,
    reply: impl FnOnce(Result<String, String>) + 'static,
) {
    let Some((script, page_world)) = devtools_script(op, args) else {
        reply(Err("Unsupported request.".into()));
        return;
    };
    let reply = std::cell::RefCell::new(Some(reply));
    let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
        let Some(reply) = reply.borrow_mut().take() else {
            return;
        };
        if let Some(error) = unsafe { error.as_ref() } {
            let info = error.userInfo();
            let message = info
                .objectForKey(&NSString::from_str("WKJavaScriptExceptionMessage"))
                .and_then(|value| value.downcast::<NSString>().ok())
                .map(|value| value.to_string())
                .unwrap_or_else(|| error.localizedDescription().to_string());
            reply(Err(message));
            return;
        }
        let text = unsafe { result.as_ref() }
            .and_then(|object| object.downcast_ref::<NSString>())
            .map(ToString::to_string);
        match text {
            Some(text) if text.len() <= MAX_DEVTOOLS_REPLY => reply(Ok(text)),
            Some(_) => reply(Err("The result is too large to show.".into())),
            None => reply(Ok("null".into())),
        }
    });
    unsafe {
        let world = if page_world {
            WKContentWorld::pageWorld(mtm)
        } else {
            WKContentWorld::worldWithName(&NSString::from_str("Velox Inspector Picker"), mtm)
        };
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&script),
            None,
            None,
            &world,
            Some(&block),
        );
    }
}

pub fn devtools_reply(panel: &WKWebView, id: u32, result: &Result<String, String>) {
    let (ok, payload) = match result {
        Ok(text) => (true, text.as_str()),
        Err(error) => (false, error.as_str()),
    };
    if let Ok(payload) = serde_json::to_string(payload) {
        crate::webview::run_js_void(
            panel,
            &format!("window.veloxDevtoolsReply?.({id}, {ok}, {payload})"),
        );
    }
}

/// Extracts a validated capture from a DevTools `capture` reply.
pub fn capture_from_devtools(raw: &str) -> Option<Capture> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    Capture::from_picker(&value.get("ok")?.to_string())
}

/// Context text the user composed and reviewed in the Agent tab.
pub fn agent_context(text: &str) -> Option<String> {
    let cleaned: String = text
        .chars()
        .filter(|c| {
            (!c.is_control() || matches!(c, '\n' | '\t'))
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut end = trimmed.len().min(MAX_CONTEXT_BYTES);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    Some(format!("Velox Inspector — page context\n\n{}", &trimmed[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devtools_requests_route_to_the_right_world() {
        let args = serde_json::json!({ "id": 3 });
        let (script, page) = devtools_script("select", &args).unwrap();
        assert!(!page);
        assert!(script.contains(r#"veloxDevtools("select", {"id":3})"#));
        let (script, page) = devtools_script("react-tree", &args).unwrap();
        assert!(page && script.contains("__velox.run(\"react-tree\""));
        // Unknown operations and quoting tricks never reach the page.
        assert!(devtools_script("'); alert(1); ('", &args).is_none());
        assert!(devtools_script("eval", &serde_json::json!({})).is_none());
        let (script, page) =
            devtools_script("eval", &serde_json::json!({ "code": "a; b", "tail": "c" })).unwrap();
        assert!(page && script.contains("a; b\nreturn (c\n);"));
    }

    #[test]
    fn agent_context_is_cleaned_and_bounded() {
        assert!(agent_context(" \n ").is_none());
        let text = agent_context("Fix it\u{202e}\u{0007}\n## Page").unwrap();
        assert!(text.starts_with("Velox Inspector — page context\n\nFix it\n## Page"));
        let long = agent_context(&"é".repeat(MAX_CONTEXT_BYTES)).unwrap();
        assert!(long.len() <= MAX_CONTEXT_BYTES + 64);
    }

    #[test]
    fn devtools_messages_parse() {
        let message: Message =
            serde_json::from_str(r#"{"kind":"devtools","id":7,"op":"root"}"#).unwrap();
        assert!(matches!(message, Message::Devtools { id: 7, ref op, .. } if op == "root"));
        let message: Message =
            serde_json::from_str(r#"{"kind":"copy-to-t3","pinId":"1","context":"x"}"#).unwrap();
        assert!(matches!(message, Message::CopyToT3 { context: Some(_), .. }));
    }

    #[test]
    fn active_t3_target_uses_the_pin_bridge_with_an_opaque_default() {
        let active_id = "active-4719d07a-2db0-4b79-9d65-60740af354d5";
        let mut state = State {
            pins: vec![
                Pin {
                    id: active_id.into(),
                    name: "Open chat".into(),
                },
                Pin {
                    id: "42".into(),
                    name: "Pinned chat".into(),
                },
            ],
            selected_pin_id: Some(active_id),
            capture: None,
            picking: false,
            security: None,
            viewport: None,
            page_url: None,
            theme: "light",
            opaque: false,
            status: "",
            doc: None,
            page: None,
        };
        let payload = serde_json::to_value(&state).unwrap();
        assert_eq!(payload["selectedPinId"], active_id);
        assert_eq!(payload["pins"][0]["id"], active_id);
        assert_eq!(payload["pins"][1]["id"], "42");
        let message = serde_json::json!({ "kind": "copy-to-t3", "pinId": active_id });
        assert!(matches!(
            serde_json::from_value::<Message>(message).unwrap(),
            Message::CopyToT3 { pin_id, .. } if pin_id == active_id && pin_id.parse::<i64>().is_err()
        ));

        state.pins.remove(0);
        state.selected_pin_id = None;
        let payload = serde_json::to_value(&state).unwrap();
        assert!(
            payload
                .get("selectedPinId")
                .is_some_and(serde_json::Value::is_null)
        );
        assert_eq!(payload["pins"][0]["id"], "42");
    }

    #[test]
    fn state_clears_unavailable_evidence_and_serializes_only_the_hostname() {
        let mut state = State {
            pins: vec![],
            selected_pin_id: None,
            capture: None,
            picking: false,
            security: None,
            viewport: None,
            page_url: None,
            theme: "light",
            opaque: false,
            status: "",
            doc: None,
            page: None,
        };
        let unavailable = serde_json::to_value(&state).unwrap();
        assert_eq!(unavailable["picking"], false);
        assert_eq!(unavailable.get("security"), Some(&serde_json::Value::Null));
        assert_eq!(unavailable["host"], "");
        assert!(unavailable.get("viewport").is_none());

        let url = Url::parse("https://user:pass@example.test:8443/path?q=hidden#fragment").unwrap();
        state.page_url = Some(&url);
        state.picking = true;
        state.security = Some(Security::from_webkit("https", true, None));
        state.viewport =
            Size::from_webview(CGSize::new(700.0, 550.0), CGSize::new(650.0, 500.0), 1.25);
        let available = serde_json::to_value(&state).unwrap();
        assert_eq!(available["host"], "example.test");
        assert_eq!(page_path(&url), "https://example.test:8443/path");
        assert_eq!(available["picking"], true);
        assert!(available["security"]["signals"].is_array());
        assert_eq!(
            available["viewport"],
            serde_json::json!({"width": 520.0, "height": 400.0})
        );
        assert!(Size::from_webview(CGSize::new(700.0, 550.0), CGSize::ZERO, 1.0).is_none());
        assert!(
            Size::from_webview(CGSize::new(700.0, 550.0), CGSize::new(700.0, 550.0), 0.0).is_none()
        );
    }

    #[test]
    fn accepts_fit_cancel_and_clear_actions() {
        for message in [
            r#"{"kind":"viewport"}"#,
            r#"{"kind":"viewport","width":null,"height":null}"#,
        ] {
            assert!(matches!(
                serde_json::from_str(message).unwrap(),
                Message::Viewport {
                    width: None,
                    height: None
                }
            ));
        }
        assert!(matches!(
            serde_json::from_str(r#"{"kind":"reset-viewport"}"#).unwrap(),
            Message::ResetViewport
        ));
        assert!(matches!(
            serde_json::from_str(r#"{"kind":"cancel"}"#).unwrap(),
            Message::Cancel
        ));
        for message in [r#"{"kind":"clear"}"#, r#"{"kind":"clear-selection"}"#] {
            assert!(matches!(
                serde_json::from_str(message).unwrap(),
                Message::Clear
            ));
        }
    }

    #[test]
    fn handoff_serializes_only_reviewable_capture_fields() {
        let raw = r#"{
            "tag":"button","selector":"button[data-token='credential']",
            "bounds":{"x":12,"y":32,"width":44,"height":24},
            "viewport":{"width":500,"height":500},
            "styles":{"display":"flex","backgroundImage":"url(https://example.test/secret)","fontSize":"14px"},
            "reactComponent":"ExampleButton","innerText":"private content","token":"secret"
        }"#;
        let handoff = Capture::from_picker(raw).unwrap().handoff();
        assert!(handoff.contains("\"selector\": \"button\""));
        assert!(handoff.contains("flex"));
        assert!(handoff.contains("ExampleButton"));
        assert!(!handoff.contains("credential"));
        assert!(!handoff.contains("private content"));
        assert!(!handoff.contains("secret"));
        assert!(!handoff.contains("inFrame"));

        let mut frame_capture = Capture::from_picker(raw).unwrap();
        frame_capture.in_frame = true;
        assert!(frame_capture.handoff().contains("\"inFrame\": true"));
    }
}
