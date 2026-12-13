struct TerminalPanel {
    panel: crate::dock::AppPanel,
    _delegate: Retained<crate::terminal::TerminalDelegate>,
    ready: bool,
}

struct TerminalProcess {
    id: u64,
    checkout: crate::dev_preview::Checkout,
    label: String,
    cwd: std::path::PathBuf,
    dev_port: Option<u16>,
    pty: crate::pty::Pty,
}

#[derive(Default)]
struct TerminalSession {
    panel: Option<TerminalPanel>,
    processes: Vec<TerminalProcess>,
    selected: HashMap<crate::dev_preview::Checkout, u64>,
    next_id: u64,
    bottom: bool,
}

impl BrowserController {
    fn terminal_is_open(&self) -> bool {
        (self.terminal.bottom || (self.side_open && self.side_kind == SideKind::Terminal))
            && self.config.current_space != "private"
    }

    fn terminal_checkout(&self) -> Option<crate::dev_preview::Checkout> {
        if self.config.current_space == "private" {
            return None;
        }
        let root = match self.current_repo() {
            Some(repo) => expand_home(&repo.path).canonicalize().ok()?,
            None => std::env::var_os("HOME")
                .map(std::path::PathBuf::from)?
                .canonicalize()
                .ok()?,
        };
        root.is_dir().then(|| crate::dev_preview::Checkout {
            workspace: self.config.current_space.clone(),
            root,
        })
    }

    fn toggle_terminal(&mut self) {
        if self.terminal_is_open() {
            if self.terminal.bottom {
                self.terminal.bottom = false;
                if let Some(panel) = &self.terminal.panel {
                    panel.panel.root.removeFromSuperview();
                }
                self.layout_content();
            } else {
                self.set_side_panel(None);
            }
            self.focus_page();
        } else {
            self.open_terminal(true);
        }
    }

    fn open_terminal(&mut self, create_shell: bool) {
        if self.config.current_space == "private" {
            self.show_toast("Terminal is unavailable in private browsing");
            return;
        }
        if self.terminal.panel.is_none() {
            let (view, delegate) = crate::terminal::panel(self.mtm);
            let panel = crate::dock::AppPanel::headerless(self.mtm, view, 120.0);
            panel
                .web_view
                .layer()
                .inspect(|layer| layer.setCornerRadius(0.0));
            self.terminal.panel = Some(TerminalPanel {
                panel,
                _delegate: delegate,
                ready: false,
            });
        }
        if create_shell
            && let Some(checkout) = self.terminal_checkout()
            && !self
                .terminal
                .processes
                .iter()
                .any(|process| process.checkout == checkout)
        {
            self.new_terminal_shell(checkout);
        }
        if self.terminal.bottom
            || (self.side_open
                && matches!(self.side_kind, SideKind::T3(_) | SideKind::T3Launcher)
                && self.content_frames(true).0.size.width >= 460.)
        {
            self.terminal.bottom = true;
            if let (Some(root), Some(panel)) = (self.window.contentView(), &self.terminal.panel) {
                root.addSubview(&panel.panel.root);
            }
            self.layout_content();
        } else {
            self.set_side_panel(Some(SideKind::Terminal));
        }
        self.render_terminal();
        self.focus_terminal();
        self.schedule_preview_probe();
    }

    fn focus_terminal(&self) {
        if let Some(panel) = &self.terminal.panel {
            let _ = self.window.makeFirstResponder(Some(&panel.panel.web_view));
            webview::run_js_void(&panel.panel.web_view, "window.veloxTerminalFocus?.()");
        }
    }

    fn new_terminal_shell(&mut self, checkout: crate::dev_preview::Checkout) {
        let cwd = checkout.root.clone();
        let number = (1..=8)
            .find(|number| {
                let name = format!("Shell {number}");
                !self.terminal.processes.iter().any(|process| {
                    process.checkout == checkout
                        && process.dev_port.is_none()
                        && process.label == name
                })
            })
            .unwrap_or(8);
        if let Err(error) = self.spawn_terminal(checkout, cwd, format!("Shell {number}"), None) {
            self.show_toast(&format!("Could not start shell · {error}"));
        }
    }

    fn spawn_terminal(
        &mut self,
        checkout: crate::dev_preview::Checkout,
        cwd: std::path::PathBuf,
        label: String,
        task: Option<&velox_core::config::DevTaskConfig>,
    ) -> std::io::Result<u64> {
        if self.terminal.processes.len() >= 24
            || self
                .terminal
                .processes
                .iter()
                .filter(|process| process.checkout == checkout)
                .count()
                >= 8
        {
            return Err(std::io::Error::other(
                "Close an exited session to make room",
            ));
        }
        let pty = crate::pty::Pty::spawn(
            &cwd,
            task.map(|task| (task.command.as_str(), task.env_names.as_slice(), task.port)),
        )?;
        self.terminal.next_id += 1;
        let id = self.terminal.next_id;
        self.terminal.selected.insert(checkout.clone(), id);
        self.terminal.processes.push(TerminalProcess {
            id,
            checkout,
            label,
            cwd,
            pty,
            dev_port: task.map(|task| task.port),
        });
        Ok(id)
    }

    fn render_terminal(&self) {
        let Some(panel) = self.terminal.panel.as_ref().filter(|panel| panel.ready) else {
            return;
        };
        let checkout = self.terminal_checkout();
        let selected = checkout
            .as_ref()
            .and_then(|checkout| self.terminal.selected.get(checkout));
        let processes: Vec<_> = self
            .terminal
            .processes
            .iter()
            .filter(|process| Some(&process.checkout) == checkout.as_ref())
            .map(|process| {
                serde_json::json!({
                    "id": process.id,
                    "label": process.label,
                    "cwd": process.cwd,
                    "exit": process.pty.output.lock().unwrap().exited,
                })
            })
            .collect();
        let task = checkout
            .as_ref()
            .and_then(|checkout| self.preview_task(checkout));
        let preview = checkout
            .as_ref()
            .and_then(|checkout| self.preview_endpoint(checkout));
        let mut state = serde_json::json!({
            "theme": if self.palette.is_dark { "dark" } else { "light" },
            "opaque": !self.config.appearance.liquid_glass,
            "workspace": self.config.current_space,
            "checkout": checkout.as_ref().map(|checkout| &checkout.root),
            "project": self.current_repo().is_some(),
            "selected": selected,
            "processes": processes,
            "keep": self.terminal.processes.iter().map(|process| process.id).collect::<Vec<_>>(),
            "preview": preview.map(|status| status.label()),
        });
        // The form never receives environment values.
        if let Some(task) = task {
            state["task"] = serde_json::json!({
                "label": task.label,
                "command": task.command,
                "cwd": task.cwd,
                "port": task.port,
                "env_names": task.env_names.join(", "),
                "capture_errors": task.capture_errors,
            });
        }
        crate::terminal::send(&panel.panel.web_view, "veloxTerminalState", state);
    }

    fn terminal_process(&self, id: u64) -> Option<&TerminalProcess> {
        let checkout = self.terminal_checkout()?;
        self.terminal
            .processes
            .iter()
            .find(|process| process.id == id && process.checkout == checkout)
    }

    fn terminal_input(&mut self, id: u64, input: crate::pty::Input) {
        let Some(process) = self.terminal_process(id) else {
            return;
        };
        if let Err(error) = process.pty.send(input) {
            self.show_toast(error);
        }
    }

    fn terminal_poll(&self, id: u64, offset: u64, sent: Option<i32>) {
        let (Some(panel), Some(process)) = (&self.terminal.panel, self.terminal_process(id)) else {
            return;
        };
        let (start, data, exit) = {
            let output = process.pty.output.lock().unwrap();
            let (start, data) = output.chunk(offset);
            (start, data, output.exited)
        };
        if start != offset || !data.is_empty() || exit != sent {
            crate::terminal::send(
                &panel.panel.web_view,
                "veloxTerminalOutput",
                serde_json::json!({ "id": id, "offset": start, "bytes": data, "exit": exit }),
            );
        }
    }

    fn shutdown_terminals(&mut self) {
        let workers: Vec<_> = self
            .terminal
            .processes
            .drain(..)
            .map(|process| process.pty.shutdown())
            .collect();
        for worker in workers {
            let _ = worker.join();
        }
    }
}

pub fn on_terminal_message(message: crate::terminal::Message) {
    use crate::terminal::Message;
    with_controller(|c| {
        if let Message::Ready = message {
            if let Some(panel) = &mut c.terminal.panel {
                panel.ready = true;
            }
            c.render_terminal();
            if c.terminal_is_open() {
                c.focus_terminal();
            }
            return;
        }
        if !c.terminal_is_open() {
            return;
        }
        match message {
            Message::Ready => {}
            Message::Close => c.toggle_terminal(),
            Message::New => {
                if let Some(checkout) = c.terminal_checkout() {
                    c.new_terminal_shell(checkout);
                    c.render_terminal();
                }
            }
            Message::Select { id } => {
                if let Some(process) = c.terminal_process(id) {
                    c.terminal.selected.insert(process.checkout.clone(), id);
                    c.render_terminal();
                }
            }
            Message::Dismiss { id } => {
                let Some(process) = c.terminal_process(id) else {
                    return;
                };
                if process.pty.output.lock().unwrap().exited.is_none() {
                    return;
                }
                let checkout = process.checkout.clone();
                c.terminal.processes.retain(|process| process.id != id);
                if c.terminal.selected.get(&checkout) == Some(&id) {
                    let replacement = c
                        .terminal
                        .processes
                        .iter()
                        .rev()
                        .find(|process| process.checkout == checkout)
                        .map(|process| process.id);
                    c.terminal.selected.remove(&checkout);
                    if let Some(replacement) = replacement {
                        c.terminal.selected.insert(checkout, replacement);
                    }
                }
                c.render_terminal();
            }
            Message::Poll { id, offset, exit } => c.terminal_poll(id, offset, exit),
            Message::Input { id, text } if text.len() <= 32_768 => {
                c.terminal_input(id, crate::pty::Input::Bytes(text.into_bytes()));
            }
            Message::Input { .. } => c.show_toast("Terminal input exceeds 32 KB"),
            Message::Copy { id, text } => {
                if c.terminal_process(id).is_some() && !text.is_empty() && text.len() <= 32_768 {
                    let pasteboard = objc2_app_kit::NSPasteboard::generalPasteboard();
                    pasteboard.clearContents();
                    unsafe {
                        let _ = pasteboard.setString_forType(
                            &NSString::from_str(&text),
                            objc2_app_kit::NSPasteboardTypeString,
                        );
                    }
                }
            }
            Message::Resize { id, cols, rows }
                if (2..=400).contains(&cols) && (1..=200).contains(&rows) =>
            {
                c.terminal_input(id, crate::pty::Input::Resize { cols, rows });
            }
            Message::Resize { .. } => {}
            Message::Stop { id } => c.terminal_input(id, crate::pty::Input::Stop),
            Message::Kill { id } => c.terminal_input(id, crate::pty::Input::Kill),
            Message::Link { id, url } => {
                if c.terminal_process(id).is_some()
                    && let Some(url) = crate::dev_preview::loopback(&url)
                {
                    c.open_terminal_link(url);
                }
            }
            Message::StartDev => c.start_dev_server(),
            Message::OpenPreview => c.open_local_preview(),
            Message::SaveTask {
                label,
                command,
                cwd,
                port,
                env_names,
                capture_errors,
            } => {
                c.save_dev_task(label, command, cwd, port, &env_names, capture_errors);
            }
        }
    });
}
