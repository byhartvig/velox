//! Downloads: WebKit hands us a `WKDownload`; we pick a unique path in ~/Downloads,
//! track progress, and surface it as a small ring in the top bar with a menu of recent files.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString, NSURL, NSURLResponse};
use objc2_web_kit::{WKDownload, WKDownloadDelegate};
use std::cell::RefCell;
use std::path::PathBuf;

pub struct DownloadEntry {
    pub name: String,
    pub path: PathBuf,
    pub download: Option<Retained<WKDownload>>,
    pub finished: bool,
    pub failed: bool,
    pub source: Option<String>,
    pub persistent: bool,
}

thread_local! {
    static DOWNLOADS: RefCell<Vec<DownloadEntry>> = RefCell::new(read_history());
    static DELEGATE: RefCell<Option<Retained<VeloxDownloadDelegate>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxDownloadDelegate"]
    pub struct VeloxDownloadDelegate;

    unsafe impl NSObjectProtocol for VeloxDownloadDelegate {}

    unsafe impl WKDownloadDelegate for VeloxDownloadDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_destination(
            &self,
            download: &WKDownload,
            _response: &NSURLResponse,
            suggested_filename: &NSString,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            let name = sanitize(&suggested_filename.to_string());
            let path = unique_path(&downloads_dir(), &name);
            let final_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or(name);
            DOWNLOADS.with(|d| {
                let mut d = d.borrow_mut();
                let ptr = download as *const WKDownload;
                if let Some(e) = d
                    .iter_mut()
                    .find(|e| e.download.as_ref().is_some_and(|x| &**x as *const _ == ptr))
                {
                    e.name = final_name.clone();
                    e.path = path.clone();
                }
            });
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            completion_handler.call((Retained::as_ptr(&url) as *mut NSURL,));
            crate::app::on_downloads_changed();
        }

        #[unsafe(method(downloadDidFinish:))]
        fn did_finish(&self, download: &WKDownload) {
            update(download, |e| e.finished = true);
            crate::app::on_downloads_changed();
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn did_fail(
            &self,
            download: &WKDownload,
            _error: &NSError,
            _resume: Option<&objc2_foundation::NSData>,
        ) {
            update(download, |e| e.failed = true);
            crate::app::on_downloads_changed();
        }
    }
);

fn update(download: &WKDownload, f: impl FnOnce(&mut DownloadEntry)) {
    DOWNLOADS.with(|d| {
        let mut d = d.borrow_mut();
        let ptr = download as *const WKDownload;
        if let Some(e) = d
            .iter_mut()
            .find(|e| e.download.as_ref().is_some_and(|x| &**x as *const _ == ptr))
        {
            f(e);
            if e.finished || e.failed {
                e.download = None; // release WebKit object
                save_history(&d);
            }
        }
    });
}

pub fn downloads_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Downloads")
}

fn sanitize(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| if c == '/' || c == ':' { '-' } else { c })
        .collect();
    let n = n.trim().trim_start_matches('.').to_string();
    if n.is_empty() { "download".into() } else { n }
}

fn unique_path(dir: &std::path::Path, name: &str) -> PathBuf {
    let _ = std::fs::create_dir_all(dir);
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (2..1000)
        .map(|i| dir.join(format!("{stem} {i}{ext}")))
        .find(|p| !p.exists())
        .unwrap_or(candidate)
}

/// Start tracking a download WebKit just created.
pub fn track(mtm: MainThreadMarker, download: &WKDownload, persistent: bool) {
    let source = unsafe {
        download
            .originalRequest()
            .filter(|r| r.HTTPMethod().is_some_and(|s| s.to_string() == "GET"))
            .and_then(|r| r.URL())
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
    }
    .filter(|s| persistent && retry_url(s));
    let delegate = DELEGATE.with(|d| {
        d.borrow_mut()
            .get_or_insert_with(|| unsafe { msg_send![VeloxDownloadDelegate::alloc(mtm), init] })
            .clone()
    });
    unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    let retained = download.retain();
    DOWNLOADS.with(|d| {
        let mut d = d.borrow_mut();
        d.push(DownloadEntry {
            name: "Downloading…".into(),
            path: PathBuf::new(),
            download: Some(retained),
            finished: false,
            failed: false,
            source,
            persistent,
        });
        // Keep the list short
        if d.len() > 30 {
            if let Some(i) = d.iter().position(|e| e.finished || e.failed) {
                d.remove(i);
            }
        }
    });
    // Deferred: we may be called while the controller is busy (e.g. from an IPC command)
    dispatch2::DispatchQueue::main().exec_async(crate::app::on_downloads_changed);
}

/// (active count, overall fraction 0..1 of active downloads)
pub fn progress() -> (usize, f64) {
    DOWNLOADS.with(|d| {
        let d = d.borrow();
        let active: Vec<&DownloadEntry> = d.iter().filter(|e| !e.finished && !e.failed).collect();
        if active.is_empty() {
            return (0, 1.0);
        }
        let sum: f64 = active
            .iter()
            .map(|e| {
                e.download
                    .as_ref()
                    .map(|dl| unsafe {
                        let p: *mut objc2::runtime::AnyObject = msg_send![&**dl, progress];
                        if p.is_null() {
                            0.0
                        } else {
                            msg_send![p, fractionCompleted]
                        }
                    })
                    .unwrap_or(0.0)
            })
            .sum();
        (active.len(), (sum / active.len() as f64).clamp(0.0, 1.0))
    })
}

pub fn has_any() -> bool {
    DOWNLOADS.with(|d| !d.borrow().is_empty())
}

/// Newest first: (index, display name, finished, failed)
pub fn list() -> Vec<(usize, String, bool, bool)> {
    DOWNLOADS.with(|d| {
        d.borrow()
            .iter()
            .enumerate()
            .rev()
            .take(10)
            .map(|(i, e)| (i, e.name.clone(), e.finished, e.failed))
            .collect()
    })
}

pub fn path_of(index: usize) -> Option<PathBuf> {
    DOWNLOADS.with(|d| d.borrow().get(index).map(|e| e.path.clone()))
}

pub fn clear_finished() {
    DOWNLOADS.with(|d| {
        let mut d = d.borrow_mut();
        d.retain(|e| !e.finished && !e.failed);
        save_history(&d);
    });
}

use objc2::Message;

fn retry_url(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
    })
}

pub fn retry(index: usize) -> Option<String> {
    DOWNLOADS.with(|d| {
        d.borrow()
            .get(index)
            .filter(|e| e.failed)
            .and_then(|e| e.source.clone())
    })
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedDownload {
    name: String,
    path: PathBuf,
    failed: bool,
    source: Option<String>,
}

fn read_history() -> Vec<DownloadEntry> {
    std::fs::read(velox_core::data_dir().join("downloads.json"))
        .ok()
        .and_then(|data| serde_json::from_slice::<Vec<SavedDownload>>(&data).ok())
        .unwrap_or_default()
        .into_iter()
        .take(30)
        .map(|d| DownloadEntry {
            name: d.name,
            path: d.path,
            download: None,
            finished: !d.failed,
            failed: d.failed,
            source: d.source.filter(|s| retry_url(s)),
            persistent: true,
        })
        .collect()
}

fn save_history(entries: &[DownloadEntry]) {
    let history: Vec<_> = entries
        .iter()
        .filter(|d| d.persistent && (d.failed || d.finished))
        .map(|d| SavedDownload {
            name: d.name.clone(),
            path: d.path.clone(),
            failed: d.failed,
            source: if d.failed { d.source.clone() } else { None },
        })
        .collect();
    if let Ok(data) = serde_json::to_vec(&history) {
        let _ = std::fs::write(velox_core::data_dir().join("downloads.json"), data);
    }
}

#[test]
fn retry_excludes_signed_and_non_http_links() {
    assert!(retry_url("https://example.test/a.zip"));
    assert!(!retry_url("https://example.test/a.zip?token=abc"));
    assert!(!retry_url("https://me:password@example.test/a"));
    assert!(!retry_url("file:///tmp/test"));
}
