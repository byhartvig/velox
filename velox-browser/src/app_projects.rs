// Project spaces: a space can point at a GitHub repo and its local checkout. This file
// owns the Changes panel, the T3 branch selector and linking/cloning repos.

struct ChangesPanel {
    panel: crate::dock::AppPanel,
    _delegate: Retained<crate::changes::ChangesDelegate>,
    ready: bool,
}

#[derive(Default)]
struct ProjectSession {
    changes: Option<ChangesPanel>,
    status: Option<velox_core::git::Status>,
    branches: Vec<velox_core::git::Branch>,
    /// Repo path the status and branches belong to.
    repo: String,
    loading: bool,
    busy: Option<&'static str>,
    error: Option<String>,
    generation: u64,
    cloning: bool,
}

fn expand_home(path: &str) -> std::path::PathBuf {
    let path = path.trim();
    match (path.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => std::path::Path::new(&home).join(rest),
        _ => std::path::PathBuf::from(path),
    }
}

impl BrowserController {
    /// Local checkout of the current space's project, if it has one.
    fn current_repo(&self) -> Option<velox_core::config::SpaceRepo> {
        self.config
            .spaces
            .iter()
            .find(|s| s.id == self.config.current_space)
            .map(|s| s.repo.clone())
            .filter(|r| r.is_set())
    }

    fn changes_is_open(&self) -> bool {
        self.side_open && self.side_kind == SideKind::Changes
    }

    fn open_changes(&mut self) {
        if self.config.current_space == "private" {
            self.show_toast("Projects are unavailable in private browsing");
            return;
        }
        if self.projects.changes.is_none() {
            let (view, delegate) = crate::changes::panel(self.mtm);
            let panel = crate::dock::AppPanel::headerless(self.mtm, view, 120.0);
            panel.web_view.layer().inspect(|l| l.setCornerRadius(0.0));
            self.projects.changes = Some(ChangesPanel { panel, _delegate: delegate, ready: false });
        }
        if self.changes_is_open() {
            self.refresh_project();
            return;
        }
        self.set_side_panel(Some(SideKind::Changes));
        self.refresh_project();
    }

    /// Reads branch and status of the current project on a background thread.
    fn refresh_project(&mut self) {
        self.projects.generation = self.projects.generation.wrapping_add(1);
        let Some(repo) = self.current_repo() else {
            self.projects.status = None;
            self.projects.branches.clear();
            self.projects.repo.clear();
            self.projects.loading = false;
            self.projects.error = None;
            self.render_changes();
            self.refresh_t3_branch();
            return;
        };
        let generation = self.projects.generation;
        let path = expand_home(&repo.path);
        if self.projects.repo != repo.path {
            self.projects.status = None;
            self.projects.branches.clear();
        }
        self.projects.repo = repo.path.clone();
        self.projects.loading = true;
        self.render_changes();
        std::thread::spawn(move || {
            let result = if velox_core::git::is_repo(&path) {
                velox_core::git::status(&path)
                    .and_then(|st| velox_core::git::branches(&path).map(|b| (st, b)))
            } else {
                Err(format!("{} is not a git repository.", path.display()))
            };
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| c.project_loaded(generation, result));
            });
        });
    }

    fn project_loaded(
        &mut self,
        generation: u64,
        result: Result<(velox_core::git::Status, Vec<velox_core::git::Branch>), String>,
    ) {
        if generation != self.projects.generation {
            return;
        }
        self.projects.loading = false;
        match result {
            Ok((status, branches)) => {
                self.projects.status = Some(status);
                self.projects.branches = branches;
                self.projects.error = None;
            }
            Err(error) => {
                self.projects.status = None;
                self.projects.branches.clear();
                self.projects.error = Some(error);
            }
        }
        self.render_changes();
        self.refresh_t3_branch();
    }

    fn render_changes(&self) {
        let Some(changes) = self.projects.changes.as_ref().filter(|c| c.ready) else {
            return;
        };
        let space = self.config.spaces.iter().find(|s| s.id == self.config.current_space);
        let repo = space.map(|s| s.repo.clone()).unwrap_or_default();
        let active = self.active_inspector_t3().map(|(active, _)| active);
        let pins = active
            .into_iter()
            .map(|a| crate::changes::Pin { id: a.id.clone(), name: a.target.name().into() })
            .chain(self.t3_pins().into_iter().map(|p| crate::changes::Pin { id: p.id.to_string(), name: p.name() }))
            .collect();
        crate::changes::render(
            &changes.panel.web_view,
            &crate::changes::State {
                theme: if self.palette.is_dark { "dark" } else { "light" },
                opaque: !self.config.appearance.liquid_glass,
                space: space.map(|s| s.name.as_str()).unwrap_or(""),
                color: space.map(|s| s.color.as_str()).unwrap_or("#3B87FF"),
                github: &repo.github,
                path: &repo.path,
                linked: repo.is_set(),
                loading: self.projects.loading || self.projects.cloning,
                busy: if self.projects.cloning { Some("Cloning the repository…") } else { self.projects.busy },
                error: self.projects.error.as_deref(),
                status: self.projects.status.as_ref(),
                branches: &self.projects.branches,
                pins,
            },
        );
    }

    /// Updates the branch pill on the T3 panel.
    fn refresh_t3_branch(&self) {
        let Some(t3) = &self.t3_panel else { return };
        let text = match (&self.projects.status, self.current_repo()) {
            (_, None) => "No project".to_string(),
            (Some(st), Some(_)) if !st.branch.is_empty() => {
                let dirty = st.files.len();
                if dirty > 0 { format!("{} · {dirty}", st.branch) } else { st.branch.clone() }
            }
            _ => "Branch".to_string(),
        };
        t3.panel.set_branch(&text, &self.palette);
        if self.side_open && matches!(self.side_kind, SideKind::T3(_) | SideKind::T3Launcher) {
            t3.panel.layout_size(t3.panel.root.frame().size);
        }
    }

    fn show_t3_branch_menu(&mut self) {
        let Some(button) = self.t3_panel.as_ref().and_then(|t| t.panel.branch_button().map(|b| b.retain())) else {
            return;
        };
        let mtm = self.mtm;
        let target: &objc2::runtime::AnyObject = &self.action_target;
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let add = |title: &str, action: Option<objc2::runtime::Sel>, tag: isize, on: bool, enabled: bool| {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), action, &NSString::from_str(""))
            };
            unsafe { item.setTarget(Some(target)) };
            item.setTag(tag);
            item.setEnabled(enabled);
            if on {
                item.setState(objc2_app_kit::NSControlStateValueOn);
            }
            menu.addItem(&item);
        };
        if self.current_repo().is_none() {
            add("This space has no project", None, 0, false, false);
            add("Link a GitHub repo…", Some(sel!(onLinkRepo:)), 0, false, true);
        } else {
            let current = self.projects.status.as_ref().map(|s| s.branch.clone()).unwrap_or_default();
            if self.projects.branches.is_empty() {
                add(if self.projects.loading { "Loading branches…" } else { "No branches" }, None, 0, false, false);
            }
            for (i, b) in self.projects.branches.iter().enumerate().take(25) {
                add(&b.name, Some(sel!(onBranchItem:)), i as isize, b.name == current, true);
            }
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            add("New branch…", Some(sel!(onNewBranch:)), 0, false, true);
            add("Show changes", Some(sel!(onChanges:)), 0, false, true);
        }
        let origin = CGPoint::new(0.0, -4.0);
        let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, origin, Some(&button));
    }

    fn switch_project_branch(&mut self, branch: String) {
        let Some(repo) = self.current_repo() else { return };
        let path = expand_home(&repo.path);
        self.projects.busy = Some("Switching branch…");
        self.render_changes();
        std::thread::spawn(move || {
            let result = velox_core::git::switch(&path, &branch).map(|_| branch);
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    c.projects.busy = None;
                    match result {
                        Ok(b) => c.show_toast(&format!("Switched to {b}")),
                        Err(e) => c.show_toast(&format!("Could not switch: {}", e.lines().next().unwrap_or(""))),
                    }
                    c.refresh_project();
                });
            });
        });
    }

    fn create_project_branch(&mut self, name: String) {
        let Some(repo) = self.current_repo() else { return };
        let path = expand_home(&repo.path);
        std::thread::spawn(move || {
            let result = velox_core::git::create_branch(&path, &name).map(|_| name);
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    match result {
                        Ok(b) => c.show_toast(&format!("Created and switched to {b}")),
                        Err(e) => c.show_toast(&format!("Could not create the branch: {}", e.lines().next().unwrap_or(""))),
                    }
                    c.refresh_project();
                });
            });
        });
    }

    fn prompt_new_branch(&mut self) {
        let mtm = self.mtm;
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str("New branch"));
        let from = self.projects.status.as_ref().map(|s| s.branch.clone()).unwrap_or_default();
        alert.setInformativeText(&NSString::from_str(&if from.is_empty() { "Creates a branch from the current commit and switches to it.".to_string() } else { format!("Branches off {from} and switches to it. Uncommitted changes come along.") }));
        alert.addButtonWithTitle(&NSString::from_str("Create"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(260.0, 24.0)));
        field.setPlaceholderString(Some(&NSString::from_str("feat/my-change")));
        alert.setAccessoryView(Some(&field));
        alert.window().setInitialFirstResponder(Some(&field));
        if alert.runModal() == objc2_app_kit::NSAlertFirstButtonReturn {
            let name = field.stringValue().to_string().trim().to_string();
            if velox_core::git::valid_branch_name(&name) {
                self.create_project_branch(name);
            } else if !name.is_empty() {
                self.show_toast("That is not a valid branch name");
            }
        }
    }

    /// Links (and clones when missing) a GitHub repo to a space.
    fn link_space_repo(&mut self, space_id: String, github: String, path: String) {
        let github = github.trim().to_string();
        let slug = if github.is_empty() { None } else { velox_core::git::parse_github(&github) };
        if !github.is_empty() && slug.is_none() {
            self.show_toast("Enter the repo as owner/name or a GitHub URL");
            return;
        }
        let dest = if path.trim().is_empty() {
            match slug.as_deref().and_then(velox_core::git::default_clone_dir) {
                Some(p) => p,
                None => {
                    self.show_toast("Enter a GitHub repo or a local folder");
                    return;
                }
            }
        } else {
            expand_home(&path)
        };
        self.projects.cloning = true;
        self.render_changes();
        std::thread::spawn(move || {
            let result = (|| -> Result<(String, String, bool), String> {
                let mut cloned = false;
                if !dest.exists() {
                    let slug = slug.clone().ok_or("That folder does not exist.")?;
                    velox_core::git::clone(&slug, &dest)?;
                    cloned = true;
                }
                if !velox_core::git::is_repo(&dest) {
                    return Err(format!("{} is not a git repository.", dest.display()));
                }
                let github = slug.or_else(|| velox_core::git::github_of(&dest)).unwrap_or_default();
                Ok((github, dest.display().to_string(), cloned))
            })();
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    c.projects.cloning = false;
                    match result {
                        Ok((github, path, cloned)) => {
                            if let Some(space) = c.config.spaces.iter_mut().find(|s| s.id == space_id) {
                                space.repo = velox_core::config::SpaceRepo { github: github.clone(), path };
                                let _ = c.config.save(&velox_core::config_path());
                            }
                            let label = if github.is_empty() { "the folder".to_string() } else { github };
                            c.show_toast(&if cloned { format!("Cloned {label}") } else { format!("Linked {label}") });
                            c.push_settings_state();
                            if c.config.current_space == space_id {
                                c.refresh_project();
                            }
                        }
                        Err(e) => {
                            c.render_changes();
                            c.show_toast(&format!("Could not link the repo: {}", e.lines().next().unwrap_or("")));
                        }
                    }
                });
            });
        });
    }

    /// `> project owner/name`: a new space for the repo (or the existing one), cloned if needed.
    fn create_project_space(&mut self, input: &str) {
        let Some(slug) = velox_core::git::parse_github(input) else {
            self.show_toast("Use owner/name or a GitHub URL");
            return;
        };
        if let Some(existing) = self.config.spaces.iter().find(|s| s.repo.github.eq_ignore_ascii_case(&slug)).map(|s| s.id.clone()) {
            self.switch_space(&existing);
            self.open_changes();
            return;
        }
        let name = slug.split('/').nth(1).unwrap_or(&slug).to_string();
        self.create_space(&name);
        let id = self.config.current_space.clone();
        if let Some(space) = self.config.spaces.iter_mut().find(|s| s.id == id) {
            space.icon = "folder-git-2".into();
        }
        self.link_space_repo(id, slug, String::new());
        self.open_changes();
    }

    fn review_changes_with_t3(&mut self, pin_id: &str, text: &str) {
        let Some(text) = crate::changes::review_text(text) else { return };
        self.send_inspector_handoff(pin_id, &text, None);
    }
}

pub fn on_changes_message(message: crate::changes::Message) {
    use crate::changes::Message;
    with_controller(|c| {
        let Some(panel) = c.projects.changes.as_mut() else { return };
        if matches!(message, Message::Ready) {
            panel.ready = true;
            c.render_changes();
            return;
        }
        if !panel.ready || !c.changes_is_open() {
            return;
        }
        match message {
            Message::Ready => {}
            Message::Refresh => c.refresh_project(),
            Message::Close => c.set_side_panel(None),
            Message::Diff { path } => {
                let Some(repo) = c.current_repo() else { return };
                let root = expand_home(&repo.path);
                std::thread::spawn(move || {
                    let result = velox_core::git::diff(&root, &path);
                    DispatchQueue::main().exec_async(move || {
                        with_controller(|c| {
                            if let Some(p) = &c.projects.changes {
                                crate::changes::render_diff(&p.panel.web_view, &path, &result);
                            }
                        });
                    });
                });
            }
            Message::Switch { branch } => c.switch_project_branch(branch),
            Message::CreateBranch { name } => c.create_project_branch(name),
            Message::LinkRepo => c.open_velox_page("velox://settings#spaces"),
            Message::OpenGithub => {
                let Some(repo) = c.current_repo() else { return };
                if let Some(slug) = velox_core::git::parse_github(&repo.github) {
                    let branch = c.projects.status.as_ref().map(|s| s.branch.clone()).unwrap_or_default();
                    let url = if branch.is_empty() || branch == "(detached)" {
                        format!("https://github.com/{slug}")
                    } else {
                        format!("https://github.com/{slug}/tree/{}", branch.replace(' ', "%20"))
                    };
                    c.open_tab(Some(url), None, true);
                }
            }
            Message::Review { pin_id, text } => c.review_changes_with_t3(&pin_id, &text),
        }
    });
}
