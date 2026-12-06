// ---- Workspaces & the agent inbox -------------------------------------------------------------
//
// A workspace (stored as a space) is a project: its own logins, tabs, notes for agents, repo
// folder, dev server and links. People hand pages to its inbox (⇧⌘A, `> agent`, Inspector →
// Agent inbox). Agents connect through velox-mcp, claim tasks and report back here.

use velox_core::workspace::{self as ws_core, Live, NewTask, Outcome, TaskStatus, WorkspaceRequest, WorkspaceTab};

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
        let out = ws_core::handle(req, &mut self.config, &self.storage, Some(&live))?;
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
        if let Some(task) = &out.reported {
            let who = if task.agent.is_empty() { "An agent".to_string() } else { task.agent.clone() };
            let title: String = task.title.chars().take(48).collect();
            match task.status {
                TaskStatus::Blocked => self.show_toast(&format!("{who} needs you: “{title}”")),
                _ => self.show_toast(&format!("{who} finished “{title}”")),
            }
        }
        if out.config_changed || out.tasks_changed || out.switch_to.is_some() {
            self.layout_dock();
            self.push_workspace_pages();
        }
    }

    fn current_workspace(&self) -> Option<velox_core::config::SpaceConfig> {
        ws_core::resolve(&self.config, None).ok().cloned()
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
            .map(|t| serde_json::json!({ "id": t.id, "title": t.title, "url": t.url }))
            .collect();
        let agents: Vec<serde_json::Value> = ws_core::STARTABLE_AGENTS
            .iter()
            .map(|(id, name)| serde_json::json!({ "id": id, "name": name, "installed": self.discovered_clis.iter().any(|c| c.id == *id) }))
            .collect();
        let mcp = mcp_binary_path().to_string_lossy().to_string();
        let setup: Vec<serde_json::Value> = ws_core::setup_commands(&mcp).into_iter().map(|(label, cmd)| serde_json::json!({ "label": label, "cmd": cmd })).collect();
        let workspaces: Vec<serde_json::Value> = ws_core::workspaces(&self.config).map(|s| ws_core::summary(s, s.id == ws.id, &self.storage)).collect();
        let icons: Vec<String> = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(include_str!("../assets/settings_icons.json"))
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let mut st = base;
        st["private"] = serde_json::json!(false);
        st["workspace"] = serde_json::json!({
            "id": ws.id, "name": ws.name, "color": ws.color, "icon": ws.icon,
            "notes": ws.ai_context, "repo": ws.repo, "dev_url": ws.dev_url, "links": ws.links,
        });
        st["workspaces"] = serde_json::json!(workspaces);
        st["tasks"] = serde_json::json!(self.storage.task_list(&ws.id, &[], 80));
        st["tabs"] = serde_json::json!(tabs);
        st["agents"] = serde_json::json!(agents);
        st["setup"] = serde_json::json!(setup);
        st["icons"] = serde_json::json!(icons);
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

    /// ⇧⌘A / `> agent <note>`: hands the current page (selection and a text excerpt) to the
    /// workspace inbox. With no page, the note alone becomes the task.
    fn hand_to_agent(&mut self, note: &str) {
        let note = note.trim().to_string();
        let Some(ws) = self.current_workspace() else {
            self.show_toast("Private tabs stay private. Switch to a workspace to hand pages to agents.");
            return;
        };
        let page = self
            .active_tab_idx()
            .map(|i| &self.tabs[i])
            .filter(|t| t.url.starts_with("http") || t.url.starts_with("file:"))
            .map(|t| (t.url.clone(), t.title.clone(), t.web_view.clone()));
        let Some((url, title, web_view)) = page else {
            if note.is_empty() {
                self.open_command_bar(None, "> agent ");
            } else {
                self.create_handoff(&ws, &note, String::new(), String::new(), String::new());
            }
            return;
        };
        let Some(wv) = web_view else {
            self.create_handoff(&ws, &note, url, title, String::new());
            return;
        };
        let js = r#"(() => { const m = document.querySelector('article, main, [role=main]') || document.body; return JSON.stringify({ s: String(getSelection() || '').trim().slice(0, 4000), x: (m ? m.innerText : '').replace(/\s+/g, ' ').trim().slice(0, 2500) }); })()"#;
        let ws_id = ws.id.clone();
        webview::eval_js_string(&wv, js, move |res| {
            let mut v = res.ok().and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok()).unwrap_or_default();
            if let Some(inner) = v.as_str().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) {
                v = inner;
            }
            let (sel, excerpt) = (v["s"].as_str().unwrap_or("").to_string(), v["x"].as_str().unwrap_or("").to_string());
            let mut context = String::new();
            if !sel.is_empty() {
                context.push_str(&format!("Selected text:\n{sel}\n\n"));
            }
            if !excerpt.is_empty() {
                context.push_str(&format!("Page excerpt:\n{excerpt}"));
            }
            let (note, url, title, ws_id) = (note.clone(), url.clone(), title.clone(), ws_id.clone());
            with_controller(move |c| {
                let ws = ws_core::workspaces(&c.config).find(|s| s.id == ws_id).cloned();
                if let Some(ws) = ws {
                    c.create_handoff(&ws, &note, url, title, context);
                }
            });
        });
    }

    fn create_handoff(&mut self, ws: &velox_core::config::SpaceConfig, note: &str, url: String, page_title: String, context: String) {
        let title = if !note.is_empty() {
            note.lines().next().unwrap_or(note).to_string()
        } else if !page_title.trim().is_empty() {
            format!("Look at “{}”", page_title.trim())
        } else {
            format!("Look at {}", short_host_or_title(&url))
        };
        let task = NewTask {
            workspace: ws.id.clone(),
            title,
            note: if note.lines().count() > 1 { note.to_string() } else { String::new() },
            url,
            page_title,
            context,
        };
        match self.storage.task_create(&task) {
            Ok(task) => {
                self.show_toast(&format!("Handed to agents in {} · #{}", ws.name, task.id));
                self.layout_dock();
                self.push_workspace_pages();
            }
            Err(e) => self.show_toast(&e),
        }
    }

    /// Inspector → "Agent inbox": the picked element becomes a task.
    fn inspector_to_inbox(&mut self, url: &str, handoff: &str) {
        let Some(ws) = self.current_workspace() else {
            self.show_toast("Private tabs stay private.");
            return;
        };
        let title = format!("Element on {}", short_host_or_title(url));
        self.create_handoff(&ws, "", url.to_string(), title.clone(), handoff.to_string());
    }

    /// Opens Terminal in the repo with the agent CLI connected to Velox for this session.
    fn start_agent(&mut self, cli: &str) {
        let Some(ws) = self.current_workspace() else { return };
        let mcp = mcp_binary_path();
        if !mcp.is_file() {
            self.show_toast("velox-mcp is missing next to Velox. Rebuild with scripts/bundle_app.sh.");
            return;
        }
        if !ws.repo.is_empty() && !std::path::Path::new(&ws_core::expand_home(&ws.repo)).is_dir() {
            self.show_toast(&format!("The repo folder doesn't exist: {}", ws.repo));
            return;
        }
        let cmd = match ws_core::agent_shell_command(cli, &ws, &mcp.to_string_lossy()) {
            Ok(cmd) => cmd,
            Err(e) => {
                self.show_toast(&e);
                return;
            }
        };
        let script = format!("tell application \"Terminal\"\nactivate\ndo script {}\nend tell", ws_core::applescript_string(&cmd));
        let name = ws_core::STARTABLE_AGENTS.iter().find(|(id, _)| *id == cli).map(|(_, n)| *n).unwrap_or(cli);
        match std::process::Command::new("/usr/bin/osascript").arg("-e").arg(script).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn() {
            Ok(_) => self.show_toast(&format!("Starting {name} in {}", ws.name)),
            Err(e) => self.show_toast(&format!("Could not open Terminal: {e}")),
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
        self.workspace_set("repo", serde_json::Value::String(path));
    }

    fn workspace_set(&mut self, field: &str, value: serde_json::Value) {
        let text = value.as_str().map(str::to_string);
        let mut req = WorkspaceRequest::Update { workspace: None, name: None, notes: None, repo: None, dev_url: None, add_link: None, remove_link: None };
        if let WorkspaceRequest::Update { name, notes, repo, dev_url, .. } = &mut req {
            match field {
                "name" => *name = text,
                "notes" => *notes = text,
                "repo" => *repo = text,
                "dev_url" => *dev_url = text,
                _ => return,
            }
        }
        if let Err(e) = self.run_workspace_request(req) {
            self.show_toast(&e);
            self.push_workspace_pages();
        }
    }

    fn workspace_link(&mut self, add: Option<velox_core::config::WorkspaceLink>, remove: Option<String>) {
        let req = WorkspaceRequest::Update { workspace: None, name: None, notes: None, repo: None, dev_url: None, add_link: add, remove_link: remove };
        if let Err(e) = self.run_workspace_request(req) {
            self.show_toast(&e);
        }
    }

    /// Dock button for the workspace (where the T3 launcher sits when T3 is on).
    fn workspace_dock_item(&self) -> crate::dock::DockItem {
        let ws = self.current_workspace();
        let counts = ws.as_ref().map(|w| self.storage.task_counts(&w.id)).unwrap_or_default();
        let n = |k: &str| counts[k].as_i64().unwrap_or(0);
        let mut title = ws.as_ref().map(|w| format!("{} — workspace home", w.name)).unwrap_or_else(|| "Workspace".into());
        let parts: Vec<String> = [("open", "open"), ("working", "working"), ("done", "done"), ("blocked", "need you")]
            .iter()
            .filter(|(k, _)| n(k) > 0)
            .map(|(k, label)| format!("{} {label}", n(k)))
            .collect();
        if !parts.is_empty() {
            title.push_str(&format!(" · {}", parts.join(", ")));
        }
        let on_page = self.active_tab_idx().is_some_and(|i| self.tabs[i].url.starts_with(crate::settings_page::WORKSPACE_URL));
        crate::dock::DockItem {
            tag: crate::dock::T3_LAUNCHER_TAG,
            title,
            icon: "folder-kanban",
            image: None,
            // Highlighted while agents wait on the person (done or blocked) or on the home page
            active: on_page || n("done") + n("blocked") > 0,
            ring: None,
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
        let id = v["id"].as_i64();
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match kind.as_str() {
            "page-ready" => c.push_workspace_pages(),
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
            "task-new" => {
                if let Some(ws) = c.current_workspace() {
                    let note = text("title");
                    c.create_handoff(&ws, &note, String::new(), String::new(), String::new());
                }
            }
            "task-archive" | "task-reopen" => {
                let status = if kind == "task-archive" { TaskStatus::Archived } else { TaskStatus::Open };
                let ws = c.current_workspace().map(|w| w.id);
                if let Some(id) = id.filter(|id| c.storage.task_get(*id).ok().flatten().is_some_and(|t| Some(t.workspace) == ws)) {
                    let _ = c.storage.task_set_status(id, status);
                    c.layout_dock();
                    c.push_workspace_pages();
                }
            }
            "set" => {
                let field = text("field");
                c.workspace_set(&field, v["value"].clone());
            }
            "link-add" => c.workspace_link(Some(velox_core::config::WorkspaceLink { name: text("name"), url: text("url") }), None),
            "link-remove" => c.workspace_link(None, Some(text("url"))),
            "choose-repo" => DispatchQueue::main().exec_async(|| {
                with_controller(|c| c.choose_workspace_repo());
            }),
            "start-agent" => {
                let cli = text("cli");
                c.start_agent(&cli);
            }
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
