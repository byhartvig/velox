// ---- Workspaces & handing work to T3 ----------------------------------------------------------
//
// A workspace (stored as a space) is a project: its own logins and tabs, notes, repo folder,
// dev server, links, and the T3 project + agent/model its threads start with. Work goes to T3
// through T3's own prompt links: ⇧⌘A / `> agent` / Inspector / workspace home open a T3 draft
// in the right project (or a follow-up in a pinned thread) and the person sends it in T3.

use velox_core::workspace::{self as ws_core, Handoff, Live, Outcome, WorkspacePatch, WorkspaceRequest, WorkspaceTab};

/// Where a handoff goes in T3.
#[derive(Clone, Copy, PartialEq, Eq)]
enum T3Destination {
    /// A new thread in the workspace's T3 project, with its agent and model
    NewThread,
    /// A follow-up in a thread pinned to this workspace
    Pinned(i64),
}

/// `velox-mcp` next to the browser binary (target/… while developing, Velox.app/Contents/MacOS when bundled).
fn mcp_binary_path() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("velox-mcp")))
        .unwrap_or_else(|| std::path::PathBuf::from("velox-mcp"))
}

impl BrowserController {
    fn workspace_live(&self) -> Live {
        Live {
            tabs: self
                .tabs
                .iter()
                .filter(|t| t.space_id != "private")
                .map(|t| WorkspaceTab {
                    id: t.id.clone(),
                    workspace: t.space_id.clone(),
                    title: t.title.clone(),
                    url: t.url.clone(),
                    active: self.active_tab_id.as_deref() == Some(t.id.as_str()),
                })
                .collect(),
        }
    }

    /// Runs a workspace request from an agent (IPC) or the workspace page, then updates the UI.
    fn run_workspace_request(&mut self, req: WorkspaceRequest) -> Result<serde_json::Value, String> {
        let live = self.workspace_live();
        let out = ws_core::handle(req, &mut self.config, Some(&live), || uuid::Uuid::new_v4().to_string().to_uppercase())?;
        self.apply_workspace_outcome(&out);
        Ok(out.data)
    }

    fn apply_workspace_outcome(&mut self, out: &Outcome) {
        if out.config_changed {
            let _ = self.config.save(&velox_core::config_path());
            self.refresh_space_button();
        }
        if let Some(id) = out.switch_to.clone() {
            self.switch_space(&id);
        }
        if out.config_changed || out.switch_to.is_some() {
            self.push_workspace_pages();
        }
    }

    fn current_workspace(&self) -> Option<velox_core::config::SpaceConfig> {
        ws_core::resolve(&self.config, None).ok().cloned()
    }

    fn update_workspace(&mut self, patch: WorkspacePatch) -> Result<(), String> {
        self.run_workspace_request(WorkspaceRequest::Update { workspace: None, patch }).map(|_| ())
    }

    /// Fills in the T3 repository from the repo folder's `origin` remote when it's empty.
    fn detect_workspace_t3_repo(&mut self, announce: bool) {
        let Some(ws) = self.current_workspace() else { return };
        if ws.repo.path.is_empty() {
            if announce {
                self.show_toast("Set the repo folder first");
            }
            return;
        }
        match ws_core::detect_t3_repository(&ws.repo.path) {
            Some(repo) => {
                let _ = self.update_workspace(WorkspacePatch { t3_repo: Some(repo.clone()), ..WorkspacePatch::default() });
                if announce {
                    self.show_toast(&format!("T3 project: {repo}"));
                }
            }
            None if announce => self.show_toast("No git remote named origin in the repo folder"),
            None => {}
        }
    }

    /// "T3 · owner/name · Codex gpt-5.5", for the command bar.
    fn t3_target_label(&self) -> String {
        let Some(ws) = self.current_workspace() else { return "T3".into() };
        let project = ws_core::t3_project(&ws);
        let project = if project.is_empty() { "pick a project".to_string() } else { project };
        let agent = ws_core::T3_PROVIDERS.iter().find(|(id, _)| *id == ws.t3_provider).map(|(_, n)| *n);
        match (agent, ws.t3_model.is_empty()) {
            (Some(agent), false) => format!("T3 · {project} · {agent} {}", ws.t3_model),
            (Some(agent), true) => format!("T3 · {project} · {agent}"),
            (None, _) => format!("T3 · {project}"),
        }
    }

    fn workspace_page_state(&self) -> serde_json::Value {
        let base = serde_json::json!({ "dark": self.palette.is_dark, "accent": self.config.appearance.accent_hex });
        let Some(ws) = self.current_workspace() else {
            let mut st = base;
            st["private"] = serde_json::json!(true);
            return st;
        };
        let tabs: Vec<serde_json::Value> = self
            .tabs
            .iter()
            .filter(|t| t.space_id == ws.id && t.url.starts_with("http"))
            .map(|t| serde_json::json!({ "id": t.id, "title": t.title, "url": t.url, "agent": t.agent }))
            .collect();
        let pins: Vec<serde_json::Value> = self.t3_pins().iter().map(|p| serde_json::json!({ "id": p.id, "name": p.name() })).collect();
        let providers: Vec<serde_json::Value> = ws_core::T3_PROVIDERS.iter().map(|(id, name)| serde_json::json!({ "id": id, "name": name })).collect();
        let origin = self.storage.t3_launcher_origin().unwrap_or_default();
        let workspaces: Vec<serde_json::Value> = ws_core::workspaces(&self.config).map(|s| ws_core::summary(s, s.id == ws.id)).collect();
        let icons: Vec<String> = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(include_str!("../assets/settings_icons.json"))
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let mut st = base;
        st["private"] = serde_json::json!(false);
        st["workspace"] = serde_json::json!({
            "id": ws.id, "name": ws.name, "color": ws.color, "icon": ws.icon,
            "notes": ws.ai_context, "repo": ws.repo.path, "github": ws.repo.github, "t3_project": ws_core::t3_project(&ws), "dev_url": ws.dev_url, "links": ws.links,
            "t3_repo": ws.t3_repo, "t3_provider": ws.t3_provider, "t3_model": ws.t3_model,
        });
        st["t3"] = serde_json::json!({
            "origin": origin,
            "local": velox_core::t3::loopback_origin(&origin).is_some(),
            "pins": pins,
            "providers": providers,
            "mcp": mcp_binary_path().to_string_lossy(),
        });
        st["workspaces"] = serde_json::json!(workspaces);
        st["tabs"] = serde_json::json!(tabs);
        st["icons"] = serde_json::json!(icons);
        st["work"] = self.workspace_activity_state(&ws);
        st
    }

    fn push_workspace_pages(&self) {
        let url = crate::settings_page::WORKSPACE_URL;
        if self.tabs.iter().any(|t| t.url.starts_with(url) && t.web_view.is_some()) {
            let js = format!("window.veloxPage && veloxPage.load({})", self.workspace_page_state());
            self.run_on_pages(url, &js);
        }
    }

    fn open_workspace_home(&mut self) {
        self.open_velox_page(crate::settings_page::WORKSPACE_URL);
    }

    /// ⇧⌘A / `> agent <note>`: the current page (and its selection) goes to T3.
    fn hand_page_to_t3(&mut self, note: &str, destination: T3Destination) {
        let note = note.trim().to_string();
        let page = self
            .active_tab_idx()
            .map(|i| &self.tabs[i])
            .filter(|t| t.space_id != "private" && (t.url.starts_with("http") || t.url.starts_with("file:")))
            .map(|t| (t.url.clone(), t.title.clone(), t.web_view.clone()));
        let Some((url, title, web_view)) = page else {
            if note.is_empty() {
                self.open_command_bar(None, "> agent ");
            } else {
                self.send_to_t3(Handoff { note, ..Handoff::default() }, destination);
            }
            return;
        };
        let hand = Handoff { note, url, title, ..Handoff::default() };
        let Some(wv) = web_view else {
            self.send_to_t3(hand, destination);
            return;
        };
        let js = r#"(() => String(getSelection() || '').trim().slice(0, 6000))()"#;
        webview::eval_js_string(&wv, js, move |res| {
            let mut hand = hand.clone();
            hand.selection = res.ok().and_then(|raw| serde_json::from_str::<String>(&raw).ok().or(Some(raw))).unwrap_or_default();
            with_controller(move |c| {
                c.send_to_t3(hand, destination);
            });
        });
    }

    /// Opens a T3 draft with the handoff: in the T3 panel for a local server, else in T3's app.
    /// Opens the T3 draft. Returns whether it opened.
    fn send_to_t3(&mut self, hand: Handoff, destination: T3Destination) -> bool {
        if self.current_workspace().is_some_and(|ws| ws_core::t3_project(&ws).is_empty() && !ws.repo.path.is_empty()) {
            self.detect_workspace_t3_repo(false);
        }
        let Some(ws) = self.current_workspace() else {
            self.show_toast("Private tabs stay private. Switch to a workspace to send pages to T3.");
            return false;
        };
        let prompt = hand.prompt(&ws);
        let result = match destination {
            T3Destination::Pinned(id) => self.prepare_t3_with_prompt(id, Some(&prompt)).map(|request| {
                self.open_t3_request(id, &request);
                "Added to the thread in T3. Press Send when it looks right."
            }),
            T3Destination::NewThread => self
                .storage
                .t3_launcher_origin()
                .and_then(|origin| ws_core::t3_new_thread_link(&origin, &prompt, &ws).map(|url| (origin, url)))
                .and_then(|(origin, url)| {
                    if velox_core::t3::loopback_origin(&origin).is_some() {
                        self.load_t3_launcher_panel(&url).map(|_| ())
                    } else {
                        // Hosted T3 (or its desktop app) opens the link itself
                        let ns = NSURL::URLWithString(&NSString::from_str(url.as_str())).ok_or("Could not build the T3 link.")?;
                        objc2_app_kit::NSWorkspace::sharedWorkspace().openURL(&ns).then_some(()).ok_or_else(|| "Could not open T3.".to_string())
                    }
                })
                .map(|_| if ws.t3_repo.is_empty() { "Draft ready in T3. Pick the project, then press Send." } else { "Draft ready in T3. Press Send when it looks right." }),
        };
        match result {
            Ok(message) => {
                self.show_toast(message);
                true
            }
            Err(e) => {
                self.show_toast(&e);
                false
            }
        }
    }

    fn choose_workspace_repo(&mut self) {
        let mtm = self.mtm;
        let panel = objc2_app_kit::NSOpenPanel::openPanel(mtm);
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setAllowsMultipleSelection(false);
        panel.setPrompt(Some(&NSString::from_str("Use folder")));
        if panel.runModal() != objc2_app_kit::NSModalResponseOK {
            return;
        }
        let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) else { return };
        let home = std::env::var("HOME").unwrap_or_default();
        let path = match path.strip_prefix(&format!("{home}/")) {
            Some(rest) if !home.is_empty() => format!("~/{rest}"),
            _ => path,
        };
        self.workspace_set("repo", &path);
    }

    fn workspace_set(&mut self, field: &str, value: &str) {
        let v = Some(value.to_string());
        let patch = match field {
            "name" => WorkspacePatch { name: v, ..WorkspacePatch::default() },
            "notes" => WorkspacePatch { notes: v, ..WorkspacePatch::default() },
            "repo" => WorkspacePatch { repo: v, ..WorkspacePatch::default() },
            "dev_url" => WorkspacePatch { dev_url: v, ..WorkspacePatch::default() },
            "t3_repo" => WorkspacePatch { t3_repo: v, ..WorkspacePatch::default() },
            "t3_provider" => WorkspacePatch { t3_provider: v, ..WorkspacePatch::default() },
            "t3_model" => WorkspacePatch { t3_model: v, ..WorkspacePatch::default() },
            _ => return,
        };
        match self.update_workspace(patch) {
            Ok(()) if field == "repo" && self.current_workspace().is_some_and(|w| ws_core::t3_project(&w).is_empty()) => self.detect_workspace_t3_repo(false),
            Ok(()) => {}
            Err(e) => {
                self.show_toast(&e);
                self.push_workspace_pages();
            }
        }
    }
}

/// Messages from velox://workspace (origin checked by the bridge).
pub fn on_workspace_message(wv: &WKWebView, json: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let kind = v["kind"].as_str().unwrap_or("").to_string();
    let wv_ptr = wv as *const WKWebView as usize;
    with_controller(move |c| {
        let tab_id = c.tabs.iter().find(|t| t.web_view.as_ref().is_some_and(|w| Retained::as_ptr(w) as usize == wv_ptr)).map(|t| t.id.clone());
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match kind.as_str() {
            "page-ready" => {
                c.push_workspace_pages();
                c.ensure_comment_watch(std::time::Duration::from_millis(300));
            }
            "batch-open" => c.open_batch_thread(v["id"].as_i64().unwrap_or(0)),
            "batch-accept" | "batch-reopen" => {
                let id = v["id"].as_i64().unwrap_or(0);
                if c.current_workspace().is_some_and(|ws| c.storage.batch(id).is_some_and(|b| b.workspace == ws.id)) {
                    c.close_comment_batch(id, kind == "batch-reopen");
                }
            }
            "thread-open" => {
                let id = text("id");
                if c.comments.states.iter().any(|s| s.id == id) {
                    c.open_t3_thread_id(&id);
                }
            }
            "comment" => {
                let url = text("url");
                if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file:") {
                    c.comment_on_url(&url);
                }
            }
            "open" => {
                let url = text("url");
                if url.starts_with("http") || url.starts_with("velox://") || url.starts_with("file:") {
                    if v["newTab"].as_bool().unwrap_or(false) {
                        c.open_tab(Some(url), None, true);
                    } else if let Some(id) = tab_id {
                        c.navigate_tab(&id, &url);
                    }
                }
            }
            "tab" => {
                let id = text("id");
                c.activate_tab(&id);
            }
            "switch" => {
                let id = text("id");
                if ws_core::workspaces(&c.config).any(|s| s.id == id) {
                    c.switch_space(&id);
                    c.open_workspace_home();
                }
            }
            "new-workspace" => c.open_command_bar(None, "> workspace "),
            "t3-new" => {
                let note = text("prompt");
                if !note.trim().is_empty() {
                    c.send_to_t3(Handoff { note, ..Handoff::default() }, T3Destination::NewThread);
                }
            }
            "t3-pin" => {
                if let Some(id) = v["id"].as_i64() {
                    c.open_t3_pin(id);
                }
            }
            "t3-unpin" => {
                if let Some(id) = v["id"].as_i64() {
                    c.unpin_t3(id);
                    c.push_workspace_pages();
                }
            }
            "t3-open" => c.open_official_t3(false),
            "t3-connect" => c.configure_t3_launcher(),
            "t3-detect" => c.detect_workspace_t3_repo(true),
            "set" => {
                let (field, value) = (text("field"), text("value"));
                c.workspace_set(&field, &value);
            }
            "link-add" => {
                let link = velox_core::config::WorkspaceLink { name: text("name"), url: text("url") };
                if let Err(e) = c.update_workspace(WorkspacePatch { add_link: Some(link), ..WorkspacePatch::default() }) {
                    c.show_toast(&e);
                }
            }
            "link-remove" => {
                let _ = c.update_workspace(WorkspacePatch { remove_link: Some(text("url")), ..WorkspacePatch::default() });
            }
            "choose-repo" => DispatchQueue::main().exec_async(|| {
                with_controller(|c| c.choose_workspace_repo());
            }),
            "copy" => {
                let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
                pb.clearContents();
                unsafe { pb.setString_forType(&NSString::from_str(&text("text")), objc2_app_kit::NSPasteboardTypeString) };
                c.show_toast("Copied");
            }
            _ => {}
        }
    });
}
