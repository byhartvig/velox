// Comments on live pages, and following the T3 threads they become.
// Included into app.rs (shares its imports and BrowserController).
use velox_core::comments::{self as cm, BatchStatus};

/// Follows comment batches through T3's read-only shell endpoint.
#[derive(Default)]
struct CommentWatch {
    probe: Option<t3_live::Probe>,
    generation: u64,
    scheduled: bool,
    environment_id: String,
    states: Vec<cm::ThreadState>,
    /// The current workspace project's latest threads, newest first
    recent: Vec<String>,
    /// Why live status is unavailable, if it is
    problem: Option<&'static str>,
    /// The tab in comment mode
    mode_tab: Option<String>,
}

const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
const WATCH_RETRY: std::time::Duration = std::time::Duration::from_secs(20);

fn shots_dir() -> std::path::PathBuf {
    velox_core::config_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(std::env::temp_dir)
        .join("comment-shots")
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn png_data_url(path: &Option<String>) -> Option<String> {
    let bytes = std::fs::read(path.as_ref()?).ok()?;
    (bytes.len() < 3_000_000).then(|| format!("data:image/png;base64,{}", base64(&bytes)))
}

fn status_label(s: BatchStatus) -> &'static str {
    match s {
        BatchStatus::Sending => "Waiting for Send in T3",
        BatchStatus::Working => "T3 is working",
        BatchStatus::NeedsYou => "T3 needs you",
        BatchStatus::Done => "Done — check it",
        BatchStatus::Failed => "T3 hit a problem",
        BatchStatus::Unsent => "Not sent",
        BatchStatus::Closed => "Closed",
    }
}

impl BrowserController {
    fn commentable(&self, i: usize) -> bool {
        let t = &self.tabs[i];
        t.space_id != "private" && (t.url.starts_with("http://") || t.url.starts_with("https://") || t.url.starts_with("file:"))
    }

    /// What a tab's comment overlay shows.
    fn comment_page_state(&self, i: usize) -> serde_json::Value {
        let tab = &self.tabs[i];
        let page = tab.web_view.as_ref().and_then(|w| unsafe { w.URL() }).and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_else(|| tab.url.clone());
        let comments = if self.commentable(i) { self.storage.page_comments(&tab.space_id, &page) } else { Vec::new() };
        let mut batches = serde_json::Map::new();
        for id in comments.iter().filter_map(|c| c.batch) {
            if let Some(b) = self.storage.batch(id) {
                batches.insert(id.to_string(), serde_json::json!({
                    "id": b.id, "status": b.status.as_str(), "report": b.report, "thread": b.thread_id.is_some(),
                }));
            }
        }
        serde_json::json!({
            "mode": self.comments.mode_tab.as_deref() == Some(tab.id.as_str()) && self.commentable(i),
            "comments": comments.iter().map(|c| serde_json::json!({
                "id": c.id, "selector": c.selector, "label": c.label, "text": c.text, "batch": c.batch,
            })).collect::<Vec<_>>(),
            "batches": batches,
            "t3": self.storage.t3_launcher_origin().is_ok_and(|o| !o.is_empty()),
            "dark": self.palette.is_dark,
            "accent": self.config.appearance.accent_hex,
        })
    }

    fn push_comments_to(&self, i: usize) {
        if let Some(wv) = self.tabs[i].web_view.as_ref() {
            crate::page_comments::render(wv, self.mtm, &self.comment_page_state(i));
        }
    }

    /// Refreshes every awake page that has or had comments, plus the workspace home.
    fn push_comments_everywhere(&self) {
        for i in 0..self.tabs.len() {
            if self.tabs[i].web_view.is_some() && self.commentable(i) {
                self.push_comments_to(i);
            }
        }
        self.push_workspace_pages();
    }

    /// ⇧⌘M: click anything on the page to leave a comment for T3.
    fn toggle_comment_mode(&mut self) {
        let Some(i) = self.active_tab_idx() else { return };
        if self.tabs[i].space_id == "private" {
            self.show_toast("Comments aren't kept in private browsing");
            return;
        }
        if !self.commentable(i) {
            self.show_toast("Open a web page to comment on it");
            return;
        }
        let id = self.tabs[i].id.clone();
        let on = self.comments.mode_tab.as_deref() != Some(id.as_str());
        self.set_comment_mode(&id, on);
    }

    fn set_comment_mode(&mut self, tab_id: &str, on: bool) {
        let previous = self.comments.mode_tab.take();
        if on {
            self.comments.mode_tab = Some(tab_id.to_string());
        }
        for id in [previous.as_deref(), Some(tab_id)].into_iter().flatten() {
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.push_comments_to(i);
            }
        }
    }

    /// Opens `url` in a new tab with comment mode on.
    fn comment_on_url(&mut self, url: &str) {
        let tab = self.open_tab(Some(url.to_string()), None, true);
        self.comments.mode_tab = Some(tab.id);
    }

    /// The page's drafts become one T3 thread.
    fn send_page_comments(&mut self, i: usize) {
        if !self.commentable(i) {
            return;
        }
        let Some(ws) = self.current_workspace() else { return };
        let tab = &self.tabs[i];
        if tab.space_id != ws.id {
            return;
        }
        let (tab_id, url, title) = (tab.id.clone(), tab.url.clone(), tab.title.clone());
        let (batch, comments) = match self.storage.start_batch(&ws.id, &url, &title, None) {
            Ok(v) => v,
            Err(e) => {
                self.show_toast(&e);
                return;
            }
        };
        if self.comments.mode_tab.as_deref() == Some(tab_id.as_str()) {
            self.comments.mode_tab = None;
        }
        let before = shots_dir().join(format!("{}-before.png", batch.id));
        self.snapshot_tab_png(&tab_id, before, batch.id, false);
        if !self.send_to_t3(cm::handoff(&comments, &url, &title), T3Destination::NewThread) {
            let _ = self.storage.set_batch_status(batch.id, BatchStatus::Unsent, "");
        }
        self.push_comments_everywhere();
        self.ensure_comment_watch(std::time::Duration::from_secs(2));
    }

    /// Saves a small PNG of a tab and records it on the batch.
    fn snapshot_tab_png(&self, tab_id: &str, path: std::path::PathBuf, batch: i64, after: bool) {
        let Some(wv) = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| t.web_view.clone()) else { return };
        let _ = std::fs::create_dir_all(shots_dir());
        let cfg = unsafe { objc2_web_kit::WKSnapshotConfiguration::new(self.mtm) };
        unsafe { cfg.setSnapshotWidth(Some(&objc2_foundation::NSNumber::new_f64(720.0))) };
        let block = block2::RcBlock::new(move |img: *mut NSImage, _e: *mut objc2_foundation::NSError| {
            let Some(img) = (unsafe { img.as_ref() }) else { return };
            let Some(tiff) = img.TIFFRepresentation() else { return };
            let Some(rep) = objc2_app_kit::NSBitmapImageRep::imageRepWithData(&tiff) else { return };
            let props = objc2_foundation::NSDictionary::new();
            let Some(data) = (unsafe { rep.representationUsingType_properties(objc2_app_kit::NSBitmapImageFileType::PNG, &props) }) else { return };
            if std::fs::write(&path, data.to_vec()).is_ok() {
                let path = path.to_string_lossy().to_string();
                with_controller(move |c| {
                    let _ = c.storage.set_batch_snapshot(batch, after, &path);
                    c.push_workspace_pages();
                });
            }
        });
        unsafe { wv.takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &block) };
    }

    fn open_batch_thread(&mut self, batch: i64) {
        let Some(thread) = self.storage.batch(batch).and_then(|b| b.thread_id) else {
            self.open_official_t3(false);
            return;
        };
        self.open_t3_thread_id(&thread);
    }

    fn open_t3_thread_id(&mut self, thread: &str) {
        let origin = self.storage.t3_launcher_origin().unwrap_or_default();
        let env = if self.comments.environment_id.is_empty() { self.t3_launcher.environment_id.clone() } else { self.comments.environment_id.clone() };
        match t3_live::direct_thread_url(&origin, &env, thread) {
            Some(url) if velox_core::t3::loopback_origin(&origin).is_some() => {
                if let Err(e) = self.load_t3_launcher_panel(&url) {
                    self.show_toast(&e);
                }
            }
            _ => self.open_official_t3(false),
        }
    }

    fn close_comment_batch(&mut self, batch: i64, reopen: bool) {
        let Some(b) = self.storage.batch(batch) else { return };
        if self.storage.close_batch(&b.workspace, batch, reopen).unwrap_or(false) {
            for p in [&b.before, &b.after].into_iter().flatten() {
                let _ = std::fs::remove_file(p);
            }
            if reopen {
                self.show_toast("Comments are back on the page. Edit them and send again.");
            }
        }
        self.push_comments_everywhere();
    }

    // ---- following T3 -------------------------------------------------------------

    fn comment_watch_needed(&self) -> bool {
        !self.storage.live_batches().is_empty()
            || self.tabs.iter().any(|t| t.url.starts_with(crate::settings_page::WORKSPACE_URL) && t.web_view.is_some())
    }

    fn ensure_comment_watch(&mut self, delay: std::time::Duration) {
        if self.comments.scheduled {
            return;
        }
        self.comments.scheduled = true;
        schedule_t3(delay, || {
            with_controller(|c| {
                c.comments.scheduled = false;
                c.tick_comment_watch();
            });
        });
    }

    fn tick_comment_watch(&mut self) {
        // Drafts that sat unsent in T3 go back on the page
        let now = chrono::Utc::now().timestamp();
        let mut expired = false;
        for b in self.storage.live_batches() {
            if b.status == BatchStatus::Sending && b.thread_id.is_none() && now - b.created_at > cm::UNSENT_AFTER_SECS {
                let _ = self.storage.set_batch_status(b.id, BatchStatus::Unsent, "");
                expired = true;
            }
        }
        if expired {
            self.show_toast("A T3 draft was never sent, so its comments are back on the page");
            self.push_comments_everywhere();
        }
        if !self.comment_watch_needed() || self.comments.probe.is_some() {
            return;
        }
        let origin = self.storage.t3_launcher_origin().unwrap_or_default();
        if velox_core::t3::loopback_origin(&origin).is_none() {
            // Hosted T3 can't be read from here; status stays at "sent"
            self.comments.problem = Some(if origin.is_empty() { "T3 isn't connected" } else { "Live status needs a local T3 server" });
            self.push_workspace_pages();
            return;
        }
        let live = self.storage.live_batches();
        let ids: Vec<String> = live.iter().filter_map(|b| b.thread_id.clone()).collect();
        let since = live.iter().filter(|b| b.thread_id.is_none()).map(|b| b.created_at).min().map(|t| (t - 10) * 1000).unwrap_or(0);
        let project = self
            .current_workspace()
            .and_then(|ws| cm::project_hint(&velox_core::workspace::t3_project(&ws), &ws.repo.path))
            .unwrap_or_default();
        let args = serde_json::json!({ "ids": ids, "since": since, "project": project }).to_string();
        self.comments.generation = self.comments.generation.wrapping_add(1);
        let generation = self.comments.generation;
        let probe = self
            .t3_launcher_store(&origin)
            .ok()
            .and_then(|(_, store)| t3_live::Probe::new(self.mtm, &origin, generation, &store, Some(args)));
        let Some(probe) = probe else {
            self.comments.problem = Some("Could not open the T3 session");
            self.ensure_comment_watch(WATCH_RETRY);
            return;
        };
        probe.load();
        self.comments.probe = Some(probe);
        schedule_t3(std::time::Duration::from_secs(20), move || on_t3_watch_result(generation, Snapshot::Offline));
    }

    fn finish_comment_watch(&mut self, snapshot: Snapshot) {
        let mut next = WATCH_EVERY;
        match snapshot {
            Snapshot::Watch { environment_id, states, recent } => {
                self.comments.problem = None;
                self.comments.environment_id = environment_id;
                self.comments.recent = recent;
                self.comments.states = states;
                self.apply_thread_states();
            }
            Snapshot::Pairing => {
                self.comments.problem = Some("Pair Velox with T3 (open T3 from the dock once)");
                next = WATCH_RETRY;
            }
            Snapshot::Offline => {
                self.comments.problem = Some("T3 is offline");
                next = WATCH_RETRY;
            }
            Snapshot::Unsupported => {
                self.comments.problem = Some("Live status needs T3 Code v0.1.13 or v0.1.14");
                next = WATCH_RETRY * 3;
            }
            _ => {
                self.comments.problem = Some("Could not read T3's threads");
                next = WATCH_RETRY;
            }
        }
        self.push_workspace_pages();
        if self.comment_watch_needed() {
            self.ensure_comment_watch(next);
        }
    }

    /// Binds new threads to batches and moves each batch along with its thread.
    fn apply_thread_states(&mut self) {
        let live = self.storage.live_batches();
        // Bind per workspace, with that workspace's project
        let mut workspaces: Vec<String> = live.iter().map(|b| b.workspace.clone()).collect();
        workspaces.dedup();
        for w in workspaces {
            let hint = self.config.spaces.iter().find(|s| s.id == w).and_then(|s| cm::project_hint(&velox_core::workspace::t3_project(s), &s.repo.path));
            let mine: Vec<cm::Batch> = live.iter().filter(|b| b.workspace == w).cloned().collect();
            for (batch, thread) in cm::bind(&mine, &self.comments.states, hint.as_deref()) {
                let _ = self.storage.bind_batch(batch, &thread);
            }
        }
        let mut changed = false;
        for b in self.storage.live_batches() {
            let Some(thread) = b.thread_id.as_deref().and_then(|id| self.comments.states.iter().find(|s| s.id == id)) else { continue };
            let Some((status, report)) = cm::advance(&b, thread) else { continue };
            let title = thread.title.clone();
            let _ = self.storage.set_batch_status(b.id, status, &report);
            changed = true;
            if status != b.status {
                self.on_batch_status(&b, status, &title);
            }
        }
        if changed {
            self.push_comments_everywhere();
        }
    }

    fn on_batch_status(&mut self, b: &cm::Batch, status: BatchStatus, thread_title: &str) {
        let name = if thread_title.is_empty() { b.title.as_str() } else { thread_title };
        match status {
            BatchStatus::Done => {
                self.show_toast(&format!("T3 finished “{name}” — reloading the page to check"));
                self.reload_batch_page(b);
            }
            BatchStatus::NeedsYou => self.show_toast(&format!("T3 needs you on “{name}”")),
            BatchStatus::Failed => self.show_toast(&format!("T3 hit a problem on “{name}”")),
            _ => {}
        }
    }

    /// Reloads the tabs showing the batch's page, then takes the "after" picture.
    fn reload_batch_page(&mut self, b: &cm::Batch) {
        let tabs: Vec<(String, Retained<WKWebView>)> = self
            .tabs
            .iter()
            .filter(|t| t.space_id == b.workspace && cm::page_key(&t.url) == b.page)
            .filter_map(|t| t.web_view.clone().map(|w| (t.id.clone(), w)))
            .collect();
        for (_, wv) in &tabs {
            unsafe { wv.reload() };
        }
        if let Some((tab_id, _)) = tabs.into_iter().next() {
            let batch = b.id;
            schedule_t3(std::time::Duration::from_millis(2500), move || {
                with_controller(|c| {
                    let path = shots_dir().join(format!("{batch}-after.png"));
                    c.snapshot_tab_png(&tab_id, path, batch, true);
                });
            });
        }
    }

    /// Activity, drafts and project threads for the workspace home.
    fn workspace_activity_state(&self, ws: &velox_core::config::SpaceConfig) -> serde_json::Value {
        let batches = self.storage.open_batches(&ws.id);
        let activity: Vec<serde_json::Value> = batches
            .iter()
            .enumerate()
            .map(|(n, b)| {
                let comments: Vec<String> = self.storage.batch_comments(b.id).into_iter().map(|c| c.text).collect();
                let shots = n < 6 && matches!(b.status, BatchStatus::Done | BatchStatus::NeedsYou | BatchStatus::Failed);
                serde_json::json!({
                    "id": b.id, "page": b.page, "title": b.title, "status": b.status.as_str(), "label": status_label(b.status),
                    "report": b.report, "comments": comments, "thread": b.thread_id.is_some(), "updated": b.updated_at,
                    "before": if shots { png_data_url(&b.before) } else { None },
                    "after": if shots { png_data_url(&b.after) } else { None },
                })
            })
            .collect();
        let drafts: Vec<serde_json::Value> = self
            .storage
            .draft_pages(&ws.id)
            .into_iter()
            .map(|(page, count)| serde_json::json!({ "page": page, "count": count }))
            .collect();
        let bound: std::collections::HashSet<&str> = batches.iter().filter_map(|b| b.thread_id.as_deref()).collect();
        let threads: Vec<serde_json::Value> = self
            .comments
            .recent
            .iter()
            .filter(|id| !bound.contains(id.as_str()))
            .filter_map(|id| self.comments.states.iter().find(|s| &s.id == id))
            .take(8)
            .map(|s| {
                let state = if s.needs_you { "needs-you" } else if s.active { "working" } else if matches!(s.status.as_deref(), Some("failed" | "interrupted")) { "failed" } else { "idle" };
                serde_json::json!({ "id": s.id, "title": s.title, "state": state, "message": s.message })
            })
            .collect();
        serde_json::json!({ "activity": activity, "drafts": drafts, "threads": threads, "live": self.comments.problem.is_none(), "problem": self.comments.problem })
    }
}

/// Probe result for the comment watcher (see t3_live).
pub fn on_t3_watch_result(generation: u64, snapshot: Snapshot) {
    with_controller(|c| {
        if c.comments.generation != generation || c.comments.probe.is_none() {
            return;
        }
        // WebKit can call this from the probe's own delegate: release it later.
        schedule_t3(std::time::Duration::ZERO, move || {
            with_controller(|c| {
                if c.comments.generation != generation || c.comments.probe.take().is_none() {
                    return;
                }
                c.finish_comment_watch(snapshot);
            });
        });
    });
}

/// Messages from a page's comment overlay (its own content world).
pub fn on_comment_message(wv: &WKWebView, json: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let wv_ptr = wv as *const WKWebView as usize;
    with_controller(move |c| {
        let Some(i) = c.tabs.iter().position(|t| t.web_view.as_ref().is_some_and(|w| Retained::as_ptr(w) as usize == wv_ptr)) else { return };
        if !c.commentable(i) {
            return;
        }
        let tab = &c.tabs[i];
        let (space, tab_id) = (tab.space_id.clone(), tab.id.clone());
        let page = tab.web_view.as_ref().and_then(|w| unsafe { w.URL() }).and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_else(|| tab.url.clone());
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let id = v["id"].as_i64().unwrap_or(0);
        let batch = v["batch"].as_i64().unwrap_or(0);
        let owns = |c: &BrowserController, batch: i64| c.storage.batch(batch).is_some_and(|b| b.workspace == space);
        match v["kind"].as_str().unwrap_or("") {
            "ready" => {
                c.push_comments_to(i);
                if !c.storage.live_batches().is_empty() {
                    c.ensure_comment_watch(std::time::Duration::from_secs(1));
                }
            }
            "add" => {
                match c.storage.add_comment(&space, &page, &text("selector"), &text("label"), &text("text")) {
                    Ok(_) => c.push_comments_everywhere(),
                    Err(e) => c.show_toast(&e),
                }
            }
            "edit" => {
                let _ = c.storage.edit_comment(&space, id, &text("text"));
                c.push_comments_everywhere();
            }
            "remove" => {
                let _ = c.storage.remove_comment(&space, id);
                c.push_comments_everywhere();
            }
            "mode" => c.set_comment_mode(&tab_id, v["on"].as_bool().unwrap_or(false)),
            "send" => c.send_page_comments(i),
            "open-thread" if owns(c, batch) => c.open_batch_thread(batch),
            "accept" if owns(c, batch) => c.close_comment_batch(batch, false),
            "reopen" if owns(c, batch) => c.close_comment_batch(batch, true),
            _ => {}
        }
    });
}
