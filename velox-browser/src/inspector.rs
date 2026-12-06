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
    WKContentWorld, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKScriptMessage, WKScriptMessageHandler, WKURLSchemeHandler, WKURLSchemeTask,
    WKUserContentController, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;
use url::Url;

const SCHEME: &str = "velox-inspector";
const PANEL_URL: &str = "velox-inspector://panel/index.html";
const HTML: &str = include_str!("../assets/inspector.html");
const PICKER: &str = include_str!("../assets/inspector_picker.js");
const MAX_CAPTURE_BYTES: usize = 16_384;

const _: () = {
    assert!(!HTML.is_empty(), "Inspector panel must contain HTML");
    assert!(
        !PICKER.is_empty(),
        "Inspector picker must contain JavaScript"
    );
};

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
    CopyToT3 {
        #[serde(rename = "pinId")]
        pin_id: String,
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
                if raw.length() > 1024 {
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

pub fn pick(view: &WKWebView, mtm: MainThreadMarker, callback: impl Fn(Option<String>) + 'static) {
    // Capture at most one bounded JSON value. The named world keeps this code and its
    // intrinsics separate from scripts on the inspected page.
    let script = format!(
        "const start = location.href;\nlet clicked = false;\nconst confirm = (event) => {{ clicked = event.isTrusted; }};\nwindow.addEventListener('click', confirm, true);\ntry {{\nconst value = await (async (mode) => {{\n{PICKER}\n}})('pick');\nif (!clicked || location.href !== start) return null;\nconst data = JSON.stringify(value);\nreturn data && data.length <= {MAX_CAPTURE_BYTES} ? data : null;\n}} finally {{ window.removeEventListener('click', confirm, true); }}",
    );
    in_picker_world(view, mtm, &script, callback);
}

pub fn cancel_pick(view: &WKWebView, mtm: MainThreadMarker) {
    in_picker_world(
        view,
        mtm,
        &format!("return (async (mode) => {{\n{PICKER}\n}})('cancel');"),
        |_| {},
    );
}

fn in_picker_world(
    view: &WKWebView,
    mtm: MainThreadMarker,
    script: &str,
    callback: impl Fn(Option<String>) + 'static,
) {
    let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
        let text = unsafe { result.as_ref() }
            .filter(|_| error.is_null())
            .and_then(|object| object.downcast_ref::<NSString>())
            .map(ToString::to_string)
            .filter(|raw| raw.len() <= MAX_CAPTURE_BYTES);
        callback(text);
    });
    unsafe {
        let world =
            WKContentWorld::worldWithName(&NSString::from_str("Velox Inspector Picker"), mtm);
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(script),
            None,
            None,
            &world,
            Some(&block),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        };
        let payload = serde_json::to_value(&state).unwrap();
        assert_eq!(payload["selectedPinId"], active_id);
        assert_eq!(payload["pins"][0]["id"], active_id);
        assert_eq!(payload["pins"][1]["id"], "42");
        let message = serde_json::json!({ "kind": "copy-to-t3", "pinId": active_id });
        assert!(matches!(
            serde_json::from_value::<Message>(message).unwrap(),
            Message::CopyToT3 { pin_id } if pin_id == active_id && pin_id.parse::<i64>().is_err()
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
    }
}
