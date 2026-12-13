// Workspace files, Quick Open, and the local code drawer.
use crate::files::{self, Message as FilesMessage, Page as DeveloperPage};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct DeveloperPanel {
    panel: crate::dock::AppPanel,
    _delegate: Retained<files::Delegate>,
    ready: bool,
}

struct QuickOpenOverlay {
    view: Retained<WKWebView>,
    _delegate: Retained<files::Delegate>,
    ready: bool,
}

#[derive(Default)]
struct DeveloperSession {
    panel: Option<DeveloperPanel>,
    code: Option<DeveloperPanel>,
    quick: Option<QuickOpenOverlay>,
    quick_open: bool,
    workspace: String,
    checkout: String,
    index: Option<Arc<files::Index>>,
    generation: u64,
    loading: bool,
    error: Option<String>,
    ids: HashMap<u64, files::Entry>,
    paths: HashMap<String, u64>,
    next_id: u64,
    document: Option<crate::code_viewer::Document>,
    code_request: u64,
}

const EDITOR_DEFAULT: &str = "VeloxEditorCommand";

fn editor_command() -> String {
    objc2_foundation::NSUserDefaults::standardUserDefaults()
        .stringForKey(&NSString::from_str(EDITOR_DEFAULT))
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("VELOX_EDITOR").ok())
        .unwrap_or_default()
}

fn find_editor(name: &str) -> Option<PathBuf> {
    let executable = |path: &Path| {
        path.metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    };
    let path = Path::new(name);
    if path.is_absolute() {
        return executable(path).then(|| path.to_owned());
    }
    if path.components().count() != 1 || name.starts_with('-') {
        return None;
    }
    let locations = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&locations)
        .filter(|dir| dir.is_absolute())
        .chain(
            [
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/Applications/Visual Studio Code.app/Contents/Resources/app/bin",
                "/Applications/Cursor.app/Contents/Resources/app/bin",
            ]
            .into_iter()
            .map(PathBuf::from),
        )
        .map(|dir| dir.join(name))
        .find(|path| executable(path))
}

fn launch_editor(
    root: &Path,
    path: &Path,
    command: &str,
    line: Option<usize>,
) -> Result<(), String> {
    let executable =
        if command.is_empty() {
            ["code", "cursor"].into_iter().find_map(find_editor)
        } else {
            Some(find_editor(command).ok_or(
                "Editor command was not found. Enter an executable name or absolute path.",
            )?)
        };
    let mut process = if let Some(executable) = executable {
        let editor_with_line = executable
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| matches!(name, "code" | "cursor"));
        let mut process = std::process::Command::new(executable);
        if let Some(line) = line.filter(|_| editor_with_line) {
            process
                .arg("--goto")
                .arg(format!("{}:{line}", path.display()));
        } else {
            process.arg(path);
        }
        process
    } else {
        let app = ["Visual Studio Code", "Cursor"]
            .into_iter()
            .find(|name| Path::new(&format!("/Applications/{name}.app")).is_dir())
            .unwrap_or("TextEdit");
        let mut process = std::process::Command::new("/usr/bin/open");
        process.args(["-a", app]).arg(path);
        process
    };
    let output = process
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("Could not open the editor: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Could not open the editor: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

impl DeveloperSession {
    fn panel(mtm: MainThreadMarker, page: DeveloperPage) -> DeveloperPanel {
        let (view, delegate) = files::view(mtm, page);
        let panel = crate::dock::AppPanel::headerless(mtm, view, 120.0);
        panel
            .web_view
            .layer()
            .inspect(|layer| layer.setCornerRadius(0.0));
        DeveloperPanel {
            panel,
            _delegate: delegate,
            ready: false,
        }
    }

    fn view(&self, page: DeveloperPage) -> Option<&WKWebView> {
        match page {
            DeveloperPage::Files => self
                .panel
                .as_ref()
                .filter(|p| p.ready)
                .map(|p| &*p.panel.web_view),
            DeveloperPage::Code => self
                .code
                .as_ref()
                .filter(|p| p.ready)
                .map(|p| &*p.panel.web_view),
            DeveloperPage::QuickOpen => self.quick.as_ref().filter(|p| p.ready).map(|p| &*p.view),
        }
    }

    fn rows(&mut self, entries: Vec<files::Entry>) -> Vec<serde_json::Value> {
        entries.into_iter().map(|entry| {
            let id = *self.paths.entry(entry.path.clone()).or_insert_with(|| {
                self.next_id += 1;
                self.next_id
            });
            let row = serde_json::json!({
                "id": id, "path": entry.path, "directory": entry.directory, "marker": entry.marker,
            });
            self.ids.insert(id, entry);
            row
        }).collect()
    }
}

impl BrowserController {
    fn sync_file_workspace(&mut self) {
        let checkout = if self.config.current_space == "private" {
            String::new()
        } else {
            self.current_repo().map(|r| r.path).unwrap_or_default()
        };
        if self.developer.workspace == self.config.current_space
            && self.developer.checkout == checkout
        {
            return;
        }
        self.close_quick_open();
        if self.side_open && self.side_kind == SideKind::Code {
            self.set_side_panel(None);
        }
        self.developer
            .workspace
            .clone_from(&self.config.current_space);
        self.developer.checkout = checkout;
        self.developer.index = None;
        self.developer.ids.clear();
        self.developer.paths.clear();
        self.developer.document = None;
        self.developer.code_request = self.developer.code_request.wrapping_add(1);
        self.developer.generation = self.developer.generation.wrapping_add(1);
        self.developer.loading = false;
        self.developer.error = None;
        self.render_file_state(DeveloperPage::Files);
        self.render_code();
        if self.files_active(DeveloperPage::Files) {
            self.refresh_files();
        }
    }

    fn files_active(&self, page: DeveloperPage) -> bool {
        match page {
            DeveloperPage::Files => self.side_open && self.side_kind == SideKind::Files,
            DeveloperPage::Code => self.side_open && self.side_kind == SideKind::Code,
            DeveloperPage::QuickOpen => self.developer.quick_open,
        }
    }

    fn open_files(&mut self) {
        self.sync_file_workspace();
        self.developer
            .panel
            .get_or_insert_with(|| DeveloperSession::panel(self.mtm, DeveloperPage::Files));
        self.set_side_panel(Some(SideKind::Files));
        self.focus_side_panel();
        self.refresh_files();
    }

    fn open_quick_open(&mut self) {
        if self.developer.quick_open {
            self.close_quick_open();
            return;
        }
        self.sync_file_workspace();
        self.hide_tab_preview();
        self.close_command_bar();
        self.close_workspaces();
        self.close_switcher(false);
        let Some(root) = self.window.contentView() else {
            return;
        };
        let overlay = self.developer.quick.get_or_insert_with(|| {
            let (view, delegate) = files::view(self.mtm, DeveloperPage::QuickOpen);
            QuickOpenOverlay {
                view,
                _delegate: delegate,
                ready: false,
            }
        });
        overlay.view.setFrame(root.bounds());
        overlay.view.setAutoresizingMask(
            objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
                | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        root.addSubview_positioned_relativeTo(&overlay.view, NSWindowOrderingMode::Above, None);
        self.developer.quick_open = true;
        self.window.makeFirstResponder(Some(&overlay.view));
        self.render_file_state(DeveloperPage::QuickOpen);
        if let Some(view) = self.developer.view(DeveloperPage::QuickOpen) {
            webview::run_js_void(view, "window.veloxFocusFiles?.()");
        }
        self.refresh_files();
    }

    fn close_quick_open(&mut self) {
        if !self.developer.quick_open {
            return;
        }
        self.developer.quick_open = false;
        if let Some(overlay) = &self.developer.quick {
            overlay.view.removeFromSuperview();
        }
        self.focus_page();
    }

    fn refresh_files(&mut self) {
        if self.developer.loading || self.developer.checkout.is_empty() {
            self.render_file_state(DeveloperPage::Files);
            self.render_file_state(DeveloperPage::QuickOpen);
            return;
        }
        let path = expand_home(&self.developer.checkout);
        let previous = self.developer.index.clone();
        let generation = self.developer.generation;
        self.developer.loading = true;
        self.render_file_state(DeveloperPage::Files);
        self.render_file_state(DeveloperPage::QuickOpen);
        std::thread::spawn(move || {
            let result = files::Index::load(&path, previous.as_deref()).map(Arc::new);
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    if c.developer.generation != generation {
                        return;
                    }
                    c.developer.loading = false;
                    match result {
                        Ok(index) => {
                            c.developer.index = Some(index);
                            c.developer.error = None;
                        }
                        Err(error) => {
                            c.developer.index = None;
                            c.developer.error = Some(error);
                        }
                    }
                    c.render_file_state(DeveloperPage::Files);
                    c.render_file_state(DeveloperPage::QuickOpen);
                });
            });
        });
    }

    fn render_file_state(&self, page: DeveloperPage) {
        let Some(view) = self.developer.view(page) else {
            return;
        };
        let workspace = self
            .config
            .spaces
            .iter()
            .find(|s| s.id == self.config.current_space);
        files::render(
            view,
            "veloxFileState",
            &serde_json::json!({
                "quick": page == DeveloperPage::QuickOpen,
                "dark": self.palette.is_dark,
                "opaque": !self.config.appearance.liquid_glass,
                "generation": self.developer.generation,
                "workspace": workspace.map(|s| s.name.as_str()).unwrap_or(""),
                "index": self.developer.index.is_some(),
                "loading": self.developer.loading,
                "error": self.developer.error.as_deref().or_else(|| self.developer.checkout.is_empty()
                    .then_some("Link a local checkout to this workspace to browse files.")),
                "editor": if page == DeveloperPage::Files { editor_command() } else { String::new() },
            }),
        );
    }

    fn file_rows(
        &mut self,
        page: DeveloperPage,
        id: u64,
        ignored: bool,
        query: Option<String>,
        request: u64,
    ) {
        let Some(index) = self.developer.index.clone() else {
            return;
        };
        let directory = if id == 0 {
            String::new()
        } else {
            let Some(entry) = self.developer.ids.get(&id).filter(|e| e.directory) else {
                return;
            };
            entry.path.clone()
        };
        let generation = self.developer.generation;
        let search = query.is_some();
        std::thread::spawn(move || {
            let result = match query {
                Some(q) => Ok(index.search(&q)),
                None => index.list(&directory, ignored),
            };
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    if c.developer.generation != generation || !c.files_active(page) {
                        return;
                    }
                    let (rows, error) = match result {
                        Ok(entries) => (c.developer.rows(entries), None),
                        Err(error) => (Vec::new(), Some(error)),
                    };
                    if let Some(view) = c.developer.view(page) {
                        files::render(view, "veloxFileRows", &serde_json::json!({
                            "parent": id, "request": request, "search": search, "rows": rows, "error": error,
                        }));
                    }
                });
            });
        });
    }

    fn open_code(&mut self, root: PathBuf, path: String, diff: Option<&velox_core::git::FileDiff>) {
        if files::is_secret(&path) || !velox_core::git::valid_checkout_path(&path) {
            self.show_toast("This path is unavailable in workspace tools");
            return;
        }
        self.close_quick_open();
        self.close_find_bar();
        self.developer.code_request = self.developer.code_request.wrapping_add(1);
        let request = self.developer.code_request;
        self.developer.document = diff.map(|diff| {
            crate::code_viewer::Document::diff(request, root.clone(), path.clone(), diff)
        });
        self.developer
            .code
            .get_or_insert_with(|| DeveloperSession::panel(self.mtm, DeveloperPage::Code));
        self.set_side_panel(Some(SideKind::Code));
        self.focus_side_panel();
        self.render_code();
        if diff.is_some() {
            return;
        }
        std::thread::spawn(move || {
            let document = crate::code_viewer::Document::file(request, &root, path);
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    if c.developer.code_request == request {
                        c.developer.document = Some(document);
                        c.render_code();
                    }
                });
            });
        });
    }

    fn render_code(&self) {
        let Some(view) = self.developer.view(DeveloperPage::Code) else {
            return;
        };
        files::render(
            view,
            "veloxCodeState",
            &serde_json::json!({
                "dark": self.palette.is_dark,
                "opaque": !self.config.appearance.liquid_glass,
                "document": self.developer.document,
            }),
        );
    }

    fn code_shortcut(&self, function: &str) -> bool {
        if self.files_active(DeveloperPage::Code) {
            if let Some(view) = self
                .developer
                .view(DeveloperPage::Code)
                .filter(|v| self.focus_is_in(v))
            {
                webview::run_js_void(view, function);
                return true;
            }
        }
        false
    }

    fn file_action(&mut self, page: DeveloperPage, id: u64, message: FilesMessage) {
        let Some(index) = &self.developer.index else {
            return;
        };
        let Some(entry) = self.developer.ids.get(&id) else {
            return;
        };
        let root = index.root.clone();
        let path = entry.path.clone();
        if matches!(message, FilesMessage::Open { .. }) && !entry.directory {
            self.open_code(root, path, None);
            return;
        }
        if matches!(message, FilesMessage::Editor { .. }) && page == DeveloperPage::QuickOpen {
            self.close_quick_open();
        }
        self.run_file_action(root, path, message, None);
    }

    fn run_file_action(
        &self,
        root: PathBuf,
        path: String,
        message: FilesMessage,
        line: Option<usize>,
    ) {
        let command = editor_command();
        std::thread::spawn(move || {
            let result = files::workspace_path(&root, &path).and_then(|full| match message {
                FilesMessage::Reveal { .. } => {
                    let status = std::process::Command::new("/usr/bin/open")
                        .arg("-R")
                        .arg(full)
                        .status()
                        .map_err(|e| e.to_string())?;
                    if !status.success() {
                        return Err("Finder could not reveal the path.".into());
                    }
                    Ok(None)
                }
                FilesMessage::Copy { .. } => Ok(Some(full.to_string_lossy().into_owned())),
                FilesMessage::Editor { .. } | FilesMessage::CodeEditor { .. } => {
                    launch_editor(&root, &full, &command, line).map(|_| None)
                }
                _ => Ok(None),
            });
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| match result {
                    Ok(Some(value)) => {
                        let board = objc2_app_kit::NSPasteboard::generalPasteboard();
                        board.clearContents();
                        unsafe {
                            board.setString_forType(
                                &NSString::from_str(&value),
                                objc2_app_kit::NSPasteboardTypeString,
                            )
                        };
                        c.show_toast("Copied path");
                    }
                    Ok(None) => {}
                    Err(error) => c.show_toast(&error),
                });
            });
        });
    }
}

pub fn on_files_message(page: DeveloperPage, message: FilesMessage) {
    with_controller(|c| {
        if matches!(message, FilesMessage::Ready) {
            match page {
                DeveloperPage::Files => {
                    if let Some(panel) = &mut c.developer.panel {
                        panel.ready = true;
                    }
                    c.render_file_state(page);
                }
                DeveloperPage::QuickOpen => {
                    if let Some(overlay) = &mut c.developer.quick {
                        overlay.ready = true;
                    }
                    c.render_file_state(page);
                    if c.developer.quick_open {
                        if let Some(view) = c.developer.view(page) {
                            webview::run_js_void(view, "window.veloxFocusFiles?.()");
                        }
                    }
                }
                DeveloperPage::Code => {
                    if let Some(panel) = &mut c.developer.code {
                        panel.ready = true;
                    }
                    c.render_code();
                }
            }
            return;
        }
        if !c.files_active(page) {
            return;
        }
        match (page, message) {
            (DeveloperPage::QuickOpen, FilesMessage::Close) => c.close_quick_open(),
            (_, FilesMessage::Close) => c.set_side_panel(None),
            (DeveloperPage::Files | DeveloperPage::QuickOpen, FilesMessage::Refresh) => {
                c.refresh_files()
            }
            (
                DeveloperPage::Files,
                FilesMessage::List {
                    id,
                    ignored,
                    request,
                },
            ) => c.file_rows(page, id, ignored, None, request),
            (
                DeveloperPage::Files | DeveloperPage::QuickOpen,
                FilesMessage::Search { query, request },
            ) => {
                if query.len() <= 1024 {
                    c.file_rows(page, 0, false, Some(query), request);
                }
            }
            (
                DeveloperPage::Files | DeveloperPage::QuickOpen,
                action @ (FilesMessage::Open { id } | FilesMessage::Editor { id }),
            ) => c.file_action(page, id, action),
            (
                DeveloperPage::Files,
                action @ (FilesMessage::Reveal { id } | FilesMessage::Copy { id }),
            ) => {
                c.file_action(page, id, action);
            }
            (DeveloperPage::Files, FilesMessage::SetEditor { command }) => {
                let command = command.trim();
                if !command.is_empty() && find_editor(command).is_none() {
                    c.show_toast("Editor command was not found");
                    return;
                }
                unsafe {
                    objc2_foundation::NSUserDefaults::standardUserDefaults().setObject_forKey(
                        Some(&NSString::from_str(command)),
                        &NSString::from_str(EDITOR_DEFAULT),
                    );
                }
                c.show_toast("Editor preference saved");
            }
            (DeveloperPage::Code, action @ FilesMessage::CodeEditor { document, line }) => {
                let Some(doc) = c
                    .developer
                    .document
                    .as_ref()
                    .filter(|doc| doc.id == document)
                else {
                    return;
                };
                c.run_file_action(
                    doc.root.clone(),
                    doc.path.clone(),
                    action,
                    Some(line.max(1)),
                );
            }
            (
                DeveloperPage::Code,
                FilesMessage::SendSelectionToAgent {
                    document,
                    text,
                    first,
                    last,
                },
            ) => {
                let Some(doc) = c
                    .developer
                    .document
                    .as_ref()
                    .filter(|doc| doc.id == document)
                else {
                    return;
                };
                let cleaned = clean_handoff_text(&text, 12_000);
                let Some(payload) = doc.selection(first, last, &cleaned) else {
                    return;
                };
                let Some(id) = c.active_inspector_t3().map(|(active, _)| active.id.clone()) else {
                    c.show_toast("Open a T3 thread to send the selection");
                    return;
                };
                c.send_inspector_handoff(&id, &payload);
            }
            _ => {}
        }
    });
}
