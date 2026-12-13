//! Preview registration, bounded diagnostics, and endpoint checks.
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{
    WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView,
};
use serde::{Deserialize, Serialize};
use url::Url;
use velox_core::config::DevTaskConfig;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Checkout {
    pub workspace: String,
    pub root: PathBuf,
}

impl Checkout {
    pub fn matches(&self, task: &DevTaskConfig) -> bool {
        task.workspace == self.workspace && Path::new(&task.checkout) == self.root
    }

    pub fn cwd(&self, relative: &str) -> Option<PathBuf> {
        let path = Path::new(relative);
        if path.is_absolute() {
            return None;
        }
        let cwd = self.root.join(path).canonicalize().ok()?;
        (cwd.starts_with(&self.root) && cwd.is_dir()).then_some(cwd)
    }
}

pub fn env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && name.len() <= 128
}

pub fn loopback(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default().is_some_and(|port| port != 0))
    .then_some(url)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    Checking,
    Offline,
    Online(Url),
    Conflict(String),
}

impl Endpoint {
    pub fn label(&self) -> String {
        match self {
            Self::Checking => "Checking…".into(),
            Self::Offline => "Offline".into(),
            Self::Online(_) => "Online".into(),
            Self::Conflict(reason) => format!("Port conflict · {reason}"),
        }
    }
}

/// Only probe the explicitly registered port. A managed task must own every
/// listener reported on that port before Velox opens its preview.
pub fn probe(port: u16, task_pid: Option<i32>) -> Endpoint {
    let hosts = [
        (SocketAddr::from((Ipv4Addr::LOCALHOST, port)), "127.0.0.1"),
        (SocketAddr::from((Ipv6Addr::LOCALHOST, port)), "[::1]"),
    ];
    let Some((_, host)) = hosts.iter().find(|(address, _)| {
        TcpStream::connect_timeout(address, Duration::from_millis(180)).is_ok()
    }) else {
        return Endpoint::Offline;
    };
    if let Some(task_pid) = task_pid {
        let listeners = listener_pids(port).unwrap_or_default();
        if listeners.is_empty()
            || listeners
                .iter()
                .any(|&pid| unsafe { libc::getsid(pid) } != task_pid)
        {
            return Endpoint::Conflict("listener ownership could not be verified".into());
        }
    }
    Endpoint::Online(Url::parse(&format!("http://{host}:{port}/")).expect("loopback URL"))
}

fn listener_pids(port: u16) -> Option<Vec<i32>> {
    let mut child = Command::new("/usr/sbin/lsof")
        .args([
            "-b",
            "-nP",
            "-a",
            &format!("-iTCP:{port}"),
            "-sTCP:LISTEN",
            "-Fp",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_millis(750);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let output = child.wait_with_output().ok()?;
                let pids = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .filter_map(|line| line.strip_prefix('p')?.parse().ok())
                    .collect();
                return Some(pids);
            }
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

pub const MAX_ERRORS: usize = 40;

#[derive(Deserialize)]
pub struct CaptureMessage {
    pub document: String,
    #[serde(default)]
    pub events: Vec<RawError>,
}

#[derive(Deserialize)]
pub struct RawError {
    kind: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    frames: Vec<RawFrame>,
    request: Option<RawRequest>,
}

#[derive(Deserialize)]
struct RawFrame {
    source: String,
    line: u32,
    column: u32,
}

#[derive(Deserialize)]
struct RawRequest {
    url: String,
    method: String,
    status: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PreviewError {
    pub kind: &'static str,
    pub message: String,
    pub frames: Vec<Frame>,
    pub request: Option<Request>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Frame {
    pub source: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Request {
    pub method: String,
    pub endpoint: String,
    pub status: Option<u16>,
}

impl RawError {
    pub fn redact(
        self,
        checkout: &Path,
        env_names: &[String],
        origin: &Url,
    ) -> Option<PreviewError> {
        let kind = match self.kind.as_str() {
            "error" => "error",
            "rejection" => "unhandled rejection",
            "console" => "console.error",
            "request" => "failed request",
            _ => return None,
        };
        let request = self.request.and_then(|request| {
            let url = Url::parse(&request.url).ok()?;
            if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
                return None;
            }
            // Paths can carry user identifiers or tokens, even without a query.
            let endpoint = if url.origin() == origin.origin() {
                origin.origin().ascii_serialization()
            } else {
                "cross-origin".into()
            };
            let method = match request.method.as_str() {
                "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS" => request.method,
                _ => "request".into(),
            };
            Some(Request {
                method,
                endpoint,
                status: request.status.filter(|s| (100..=599).contains(s)),
            })
        });
        let frames = self
            .frames
            .into_iter()
            .take(12)
            .filter_map(|frame| {
                if frame.line == 0 {
                    return None;
                }
                let source = repo_source(&frame.source, checkout, origin)?;
                Some(Frame {
                    source,
                    line: frame.line,
                    column: frame.column,
                })
            })
            .collect();
        Some(PreviewError {
            kind,
            message: redact_message(&self.message, env_names),
            frames,
            request,
        })
    }
}

/// Resolve sourceURL, file URLs, or directly served source paths. Canonicalizing
/// prevents parent segments and symlinks from exposing files outside the checkout.
fn repo_source(raw: &str, checkout: &Path, origin: &Url) -> Option<String> {
    let raw = raw.split(['?', '#']).next()?;
    if raw.len() > 2_048 || raw.contains('%') {
        return None;
    }
    let relative = if let Some(path) = raw.strip_prefix("webpack-internal:///") {
        let path = path
            .split_once("/./")
            .map(|(_, suffix)| suffix)
            .unwrap_or(path);
        PathBuf::from(path)
    } else if let Ok(url) = Url::parse(raw) {
        if url.scheme() == "file" {
            url.to_file_path()
                .ok()?
                .strip_prefix(checkout)
                .ok()?
                .to_path_buf()
        } else if url.origin() == origin.origin() {
            if let Some(absolute) = url.path().strip_prefix("/@fs/") {
                Path::new(absolute)
                    .strip_prefix(checkout)
                    .ok()?
                    .to_path_buf()
            } else {
                PathBuf::from(url.path().trim_start_matches('/'))
            }
        } else {
            return None;
        }
    } else if Path::new(raw).is_absolute() {
        Path::new(raw).strip_prefix(checkout).ok()?.to_path_buf()
    } else {
        PathBuf::from(raw)
    };
    if relative.components().any(|part| match part {
        Component::CurDir => false,
        Component::Normal(name) => name.to_str().is_none_or(|name| {
            let lower = name.to_ascii_lowercase();
            lower.starts_with('.') || lower.contains("secret") || lower.contains("credential")
        }),
        _ => true,
    }) {
        return None;
    }
    let source = checkout.join(relative).canonicalize().ok()?;
    let relative = source.strip_prefix(checkout).ok()?.to_str()?;
    let extension = source.extension()?.to_str()?;
    let safe_path = relative.split('/').all(|part| {
        let lower = part.to_ascii_lowercase();
        !lower.starts_with('.') && !lower.contains("secret") && !lower.contains("credential")
    });
    (source.is_file()
        && safe_path
        && matches!(
            extension,
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "vue" | "svelte" | "css" | "html"
        ))
    .then(|| relative.into())
}

fn redact_message(raw: &str, env_names: &[String]) -> String {
    let text = raw.split_terminator('\n').next().unwrap_or("").trim();
    let lower = text.to_ascii_lowercase();
    let sensitive = [
        "authorization",
        "bearer",
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "api-key",
        "service_role",
        "service-role",
        "private key",
        "cookie",
        ".env",
        " eyj",
        "sb_secret_",
        "supabase_key",
        "credential",
    ];
    if text.len() > 2_048
        || sensitive.iter().any(|key| lower.contains(key))
        || env_names
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .any(|value| !value.is_empty() && text.contains(&value))
    {
        return "[redacted]".into();
    }
    text.split_whitespace()
        .map(|word| {
            if word.contains("://")
                || word.contains('?') && word.contains('=')
                || word.starts_with('/')
                || word.chars().count() > 36
                || word.contains('@') && word.contains('.')
            {
                "[redacted]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(500)
        .collect()
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxPreviewErrorsDelegate"]
    struct PreviewErrorsDelegate;

    unsafe impl NSObjectProtocol for PreviewErrorsDelegate {}

    unsafe impl WKScriptMessageHandler for PreviewErrorsDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            unsafe {
                let frame = message.frameInfo();
                if !frame.isMainFrame() {
                    return;
                }
                let Some(url) = frame.request().URL().and_then(|u| u.absoluteString()) else {
                    return;
                };
                let Some(source) = loopback(&url.to_string()) else {
                    return;
                };
                let Some(view) = message.webView() else {
                    return;
                };
                let body = message.body();
                let Some(text) = body
                    .downcast_ref::<NSString>()
                    .filter(|s| s.length() <= 24_576)
                else {
                    return;
                };
                if let Ok(message) = serde_json::from_str::<CaptureMessage>(&text.to_string()) {
                    crate::app::on_preview_errors(&view, &source, message);
                }
            }
        }
    }
);

pub fn install(view: &WKWebView, mtm: MainThreadMarker, origin: &Url) {
    let Ok(origin) = serde_json::to_string(&origin.origin().ascii_serialization()) else {
        return;
    };
    let code =
        include_str!("../assets/preview_errors.js").replace("__VELOX_PREVIEW_ORIGIN__", &origin);
    unsafe {
        // The controller retains the receiver for the life of this view.
        let delegate: Retained<PreviewErrorsDelegate> =
            msg_send![PreviewErrorsDelegate::alloc(mtm), init];
        let controller = view.configuration().userContentController();
        controller.addScriptMessageHandler_name(
            ProtocolObject::from_ref(&*delegate),
            &NSString::from_str("veloxPreviewErrors"),
        );
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &NSString::from_str(&code),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        );
        controller.addUserScript(&script);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_links_only_accept_http_loopback_without_credentials() {
        for allowed in [
            "http://localhost:3000/path",
            "https://127.0.0.1:8080/",
            "http://[::1]:5173/",
        ] {
            assert!(loopback(allowed).is_some());
        }
        for blocked in [
            "http://localhost.example:3000/",
            "http://user:pass@localhost/",
            "http://192.168.1.1:80/",
            "file:///tmp/localhost",
            "http://localhost:0/",
        ] {
            assert!(loopback(blocked).is_none());
        }
    }

    #[test]
    fn port_probe_distinguishes_a_foreign_listener() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(matches!(probe(port, None), Endpoint::Online(_)));
        assert!(matches!(probe(port, Some(0)), Endpoint::Conflict(_)));
        let session = unsafe { libc::getsid(0) };
        assert!(matches!(probe(port, Some(session)), Endpoint::Online(_)));
        drop(listener);
        assert!(matches!(probe(port, None), Endpoint::Offline));
    }

    #[test]
    fn preview_events_omit_supabase_secrets_and_map_checked_sources() {
        let origin = Url::parse("http://127.0.0.1:3000/").unwrap();
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
            .canonicalize()
            .unwrap();
        let error = serde_json::from_value::<RawError>(serde_json::json!({
            "kind": "request",
            "message": "Supabase error, service_role = sentinel-do-not-send",
            "request": {
                "url": "https://test.example/path-that-must-not-leak?key=another-sentinel",
                "method": "POST",
                "status": 401
            },
            "frames": [
                {"source": "webpack-internal:///(browser)/./assets/preview_errors.js", "line": 7, "column": 4},
                {"source": "/tmp/outside.js", "line": 1, "column": 1}
            ]
        })).unwrap().redact(&checkout, &[], &origin).unwrap();
        assert_eq!(error.message, "[redacted]");
        assert_eq!(
            error.frames,
            vec![Frame {
                source: "assets/preview_errors.js".into(),
                line: 7,
                column: 4
            }]
        );
        assert_eq!(
            error.request.unwrap(),
            Request {
                method: "POST".into(),
                endpoint: "cross-origin".into(),
                status: Some(401)
            }
        );
    }
}
