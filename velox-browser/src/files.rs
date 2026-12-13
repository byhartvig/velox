//! Local developer-tool pages and the worker-side workspace file index.
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_foundation::CGRect;
use objc2_foundation::{
    NSData, NSDictionary, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSString, NSURL,
    NSURLRequest,
};
use objc2_web_kit::{
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKScriptMessage,
    WKScriptMessageHandler, WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Files,
    QuickOpen,
    Code,
}

impl Page {
    fn scheme(self) -> &'static str {
        match self {
            Self::Files => "velox-files",
            Self::QuickOpen => "velox-quick-open",
            Self::Code => "velox-code",
        }
    }

    fn url(self) -> String {
        format!("{}://panel/index.html", self.scheme())
    }

    fn html(self) -> &'static str {
        match self {
            Self::Files | Self::QuickOpen => include_str!("../assets/files.html"),
            Self::Code => include_str!("../assets/code.html"),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Message {
    Ready,
    Close,
    Refresh,
    List {
        id: u64,
        ignored: bool,
        request: u64,
    },
    Search {
        query: String,
        request: u64,
    },
    Open {
        id: u64,
    },
    Editor {
        id: u64,
    },
    Reveal {
        id: u64,
    },
    Copy {
        id: u64,
    },
    SetEditor {
        command: String,
    },
    CodeEditor {
        document: u64,
        line: usize,
    },
    /// Agent integration hook. The native document supplies the workspace-relative path.
    SendSelectionToAgent {
        document: u64,
        text: String,
        first: usize,
        last: usize,
    },
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxDeveloperPageDelegate"]
    #[ivars = Page]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKScriptMessageHandler for Delegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let page = *self.ivars();
            let parsed = unsafe {
                let frame = message.frameInfo();
                if !frame.isMainFrame()
                    || !frame
                        .request()
                        .URL()
                        .and_then(|u| u.absoluteString())
                        .is_some_and(|url| url.to_string() == page.url())
                {
                    return;
                }
                let body = message.body();
                let Some(raw) = body.downcast_ref::<NSString>() else {
                    return;
                };
                if raw.length() > 65_536 {
                    return;
                }
                serde_json::from_str::<Message>(&raw.to_string()).ok()
            };
            if let Some(message) = parsed {
                crate::app::on_files_message(page, message);
            }
        }
    }

    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allowed = unsafe {
                action.targetFrame().is_some_and(|f| f.isMainFrame())
                    && action
                        .request()
                        .URL()
                        .and_then(|u| u.absoluteString())
                        .is_some_and(|url| url.to_string() == self.ivars().url())
            };
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
    }

    unsafe impl WKURLSchemeHandler for Delegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            unsafe {
                let Some(url) = task.request().URL() else {
                    return;
                };
                let allowed = url
                    .absoluteString()
                    .is_some_and(|s| s.to_string() == self.ivars().url());
                let keys = [
                    NSString::from_str("Content-Type"),
                    NSString::from_str("Content-Security-Policy"),
                ];
                let values = [
                    NSString::from_str("text/html; charset=utf-8"),
                    NSString::from_str(
                        "default-src 'none'; script-src 'nonce-velox-local'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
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
                    task.didReceiveData(&NSData::with_bytes(self.ivars().html().as_bytes()));
                }
                task.didFinish();
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _view: &WKWebView, _task: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }
);

pub fn view(mtm: MainThreadMarker, page: Page) -> (Retained<WKWebView>, Retained<Delegate>) {
    unsafe {
        let delegate: Retained<Delegate> =
            msg_send![super(Delegate::alloc(mtm).set_ivars(page)), init];
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        config.userContentController().addScriptMessageHandler_name(
            ProtocolObject::from_ref(&*delegate),
            &NSString::from_str("veloxFiles"),
        );
        config.setURLSchemeHandler_forURLScheme(
            Some(ProtocolObject::from_ref(&*delegate)),
            &NSString::from_str(page.scheme()),
        );
        let view =
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::ZERO, &config);
        crate::t3_panel::make_transparent(&view);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let url =
            NSURL::URLWithString(&NSString::from_str(&page.url())).expect("Developer page URL");
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
        (view, delegate)
    }
}

pub fn render(view: &WKWebView, method: &str, data: &impl serde::Serialize) {
    if let Ok(json) = serde_json::to_string(data) {
        crate::webview::run_js_void(view, &format!("window.{method}?.({json})"));
    }
}

#[derive(Clone)]
struct IndexedFile {
    folded: String,
}

pub struct Index {
    pub root: PathBuf,
    files: BTreeMap<String, IndexedFile>,
    markers: HashMap<String, &'static str>,
}

pub struct Entry {
    pub path: String,
    pub directory: bool,
    pub marker: &'static str,
}

pub fn is_secret(path: &str) -> bool {
    path.split('/').any(|name| {
        let name = name.to_ascii_lowercase();
        name.starts_with(".env")
            || matches!(
                name.as_str(),
                ".npmrc"
                    | ".netrc"
                    | ".pypirc"
                    | ".aws"
                    | ".ssh"
                    | ".gnupg"
                    | "credentials.json"
                    | "secrets.json"
                    | "secrets.yml"
                    | "secrets.yaml"
                    | "id_rsa"
                    | "id_ed25519"
                    | "id_ecdsa"
            )
            || [".pem", ".key", ".p12", ".pfx"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
    })
}

pub fn workspace_path(root: &Path, path: &str) -> Result<PathBuf, String> {
    if is_secret(path) {
        return Err("Credential files are hidden from workspace tools.".into());
    }
    velox_core::git::checkout_path(root, path)
}

impl Index {
    pub fn load(repo: &Path, previous: Option<&Self>) -> Result<Self, String> {
        let root = velox_core::git::checkout(repo)?;
        let previous = previous.filter(|old| old.root == root);
        let mut files = BTreeMap::new();
        for path in velox_core::git::listed_files(&root)? {
            if !workspace_path(&root, &path).is_ok_and(|p| p.is_file()) {
                continue;
            }
            let entry = previous
                .and_then(|old| old.files.get(&path))
                .cloned()
                .unwrap_or_else(|| IndexedFile {
                    folded: path.to_lowercase(),
                });
            files.insert(path, entry);
        }
        let markers = velox_core::git::file_markers(&root)?;
        Ok(Self {
            root,
            files,
            markers,
        })
    }

    fn has_descendants(&self, prefix: &str) -> bool {
        self.files
            .range(prefix.to_owned()..)
            .next()
            .is_some_and(|(path, _)| path.starts_with(prefix))
    }

    pub fn list(&self, directory: &str, ignored: bool) -> Result<Vec<Entry>, String> {
        let full = if directory.is_empty() {
            self.root.clone()
        } else {
            workspace_path(&self.root, directory)?
        };
        let prefix = if directory.is_empty() {
            String::new()
        } else {
            format!("{directory}/")
        };
        let children = std::fs::read_dir(full).map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        for child in children.flatten() {
            let name = child.file_name();
            let Some(name) = name.to_str() else { continue };
            let path = format!("{prefix}{name}");
            let Ok(kind) = child.file_type() else {
                continue;
            };
            if (!kind.is_dir() && !kind.is_file()) || workspace_path(&self.root, &path).is_err() {
                continue;
            }
            let visible = if kind.is_dir() {
                self.has_descendants(&format!("{path}/"))
            } else {
                self.files.contains_key(&path)
            };
            if visible || ignored {
                entries.push(Entry {
                    marker: if visible {
                        self.marker(&path)
                    } else {
                        "ignored"
                    },
                    path,
                    directory: kind.is_dir(),
                });
            }
        }
        entries.sort_unstable_by(|a, b| {
            b.directory
                .cmp(&a.directory)
                .then_with(|| a.path.cmp(&b.path))
        });
        Ok(entries)
    }

    fn marker(&self, path: &str) -> &'static str {
        self.markers.get(path).copied().unwrap_or("")
    }

    pub fn search(&self, query: &str) -> Vec<Entry> {
        let query = query.trim().to_lowercase();
        let mut matches: Vec<_> = self
            .files
            .iter()
            .filter_map(|(path, file)| fuzzy_score(&file.folded, &query).map(|score| (score, path)))
            .collect();
        matches.sort_unstable();
        matches
            .into_iter()
            .take(100)
            .map(|(_, path)| Entry {
                path: path.clone(),
                directory: false,
                marker: self.marker(path),
            })
            .collect()
    }
}

fn fuzzy_score(path: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(path.matches('/').count());
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    if let Some(index) = name.find(query) {
        return Some(index);
    }
    if let Some(index) = path.find(query) {
        return Some(4096 + index);
    }
    let mut offset = 0;
    let mut gaps = 0;
    for ch in query.chars().filter(|c| !c.is_whitespace()) {
        let found = path[offset..].find(ch)?;
        gaps += found;
        offset += found + ch.len_utf8();
    }
    Some(8192 + gaps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_search_prefers_filename_and_accepts_subsequences() {
        assert!(fuzzy_score("src/code_viewer.rs", "code") < fuzzy_score("code/viewer.rs", "code"));
        assert!(fuzzy_score("src/code_viewer.rs", "scvr").is_some());
        assert_eq!(fuzzy_score("src/code_viewer.rs", "xyz"), None);
    }

    #[test]
    fn excludes_secrets_in_nested_paths() {
        assert!(is_secret("apps/web/.env.local"));
        assert!(is_secret("src/fixtures/some.pem"));
        assert!(!is_secret("src/env.rs"));
    }
}
