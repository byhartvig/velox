// Project spaces: a space can point at a GitHub repo and its local checkout. This file
// owns the Changes panel, the T3 branch selector and linking/cloning repos.

use velox_core::git::{self, DiffSide, FileDiff};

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
    diffs: HashMap<(String, bool), FileDiff>,
    pr_draft: Option<git::PrDraft>,
    pr_status: Option<serde_json::Value>,
    pr_checked: bool,
    action_error: Option<String>,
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
        self.sync_file_workspace();
        self.projects.generation = self.projects.generation.wrapping_add(1);
        self.projects.diffs.clear();
        let Some(repo) = self.current_repo() else {
            self.projects.status = None;
            self.projects.branches.clear();
            self.projects.repo.clear();
            self.clear_project_pr();
            self.projects.loading = false;
            self.projects.error = None;
            self.render_changes();
            self.refresh_t3_branch();
            return;
        };
        let generation = self.projects.generation;
        let path = expand_home(&repo.path);
        if self.projects.repo != repo.path {
            self.clear_project_pr();
            self.projects.action_error = None;
            self.projects.status = None;
            self.projects.branches.clear();
        }
        self.projects.repo = repo.path.clone();
        self.projects.loading = true;
        self.render_changes();
        std::thread::spawn(move || {
            let result = git::checkout(&path).and_then(|root| {
                git::status(&root).and_then(|status| git::branches(&root).map(|branches| (status, branches)))
            });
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
                if self.projects.status.as_ref().is_some_and(|prior|
                    prior.branch != status.branch || prior.head.sha != status.head.sha || prior.upstream != status.upstream)
                {
                    self.clear_project_pr();
                }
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
        if self.review_is_open() { self.render_review(); }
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
                error: self.projects.error.as_deref().or(self.projects.action_error.as_deref()),
                status: self.projects.status.as_ref(),
                branches: &self.projects.branches,
                pins,
                generation: self.projects.generation,
                pr_draft: self.projects.pr_draft.as_ref(),
                pr_status: self.projects.pr_status.as_ref(),
                pr_checked: self.projects.pr_checked,
            },
        );
    }

    /// Updates the branch pill on the T3 panel.
    fn refresh_t3_branch(&self) {
        let Some(t3) = &self.t3_panel else { return };
        let thread = self.t3_header_thread();
        let checkout = thread.and_then(t3_live::Thread::checkout);
        let text = if let Some(path) = checkout {
            let folder = std::path::Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
            let branch = thread.and_then(|thread| thread.branch.as_deref()).unwrap_or("Unknown branch");
            format!("{branch} · {folder}")
        } else {
            "Unknown checkout".into()
        };
        t3.panel.set_branch(&text, &self.palette);
        if let Some(button) = t3.panel.branch_button() {
            let tooltip = checkout.map(|path| {
                if self.workspace_ui.inbox.stale {
                    NSString::from_str(&format!("Last synced checkout · {path}"))
                } else {
                    NSString::from_str(path)
                }
            });
            button.setToolTip(tooltip.as_deref());
        }
        if self.side_open && matches!(self.side_kind, SideKind::T3(_) | SideKind::T3Launcher) {
            t3.panel.layout_size(t3.panel.root.frame().size);
        }
    }

    fn t3_branch_uses_workspace_checkout(&self) -> bool {
        if self.workspace_ui.inbox.stale {
            return false;
        }
        self.t3_header_thread().and_then(t3_live::Thread::checkout).and_then(canonical_checkout)
            .zip(self.current_repo().and_then(|repo| canonical_checkout(&repo.path)))
            .is_some_and(|(thread, workspace)| thread == workspace)
    }

    fn build_t3_branch_menu(&self) -> Option<(Retained<NSMenu>, Retained<NSButton>)> {
        let button = self.t3_panel.as_ref()?.panel.branch_button()?.retain();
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
        if !self.t3_branch_uses_workspace_checkout() {
            let checkout = self.t3_header_thread().and_then(t3_live::Thread::checkout);
            add(checkout.unwrap_or("Unknown checkout"), None, 0, false, false);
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
        Some((menu, button))
    }

    fn clear_project_pr(&mut self) {
        self.projects.pr_draft = None;
        self.projects.pr_status = None;
        self.projects.pr_checked = false;
    }

    fn project_snapshot(&self, revision: &str) -> Option<git::Status> {
        if self.projects.loading || self.projects.busy.is_some() || self.projects.cloning {
            return None;
        }
        let repo = self.current_repo()?;
        self.projects.status.as_ref().filter(|status|
            self.projects.repo == repo.path && status.revision == revision
        ).cloned()
    }

    fn current_project_revision(&self) -> String {
        self.projects.status.as_ref().map(|status| status.revision.clone()).unwrap_or_default()
    }

    fn switch_project_branch(&mut self, branch: String) {
        self.run_project_action(&self.current_project_revision(), "Switching branch…", move |root, status| {
            git::check_revision(root, &status.revision)?;
            git::switch(root, &branch)?;
            Ok(ProjectResult::Updated(format!("Switched to {branch}")))
        });
    }

    fn create_project_branch(&mut self, name: String) {
        self.run_project_action(&self.current_project_revision(), "Creating branch…", move |root, status| {
            git::check_revision(root, &status.revision)?;
            git::create_branch(root, &name)?;
            Ok(ProjectResult::Updated(format!("Created and switched to {name}")))
        });
    }

    fn run_project_action(
        &mut self,
        revision: &str,
        label: &'static str,
        action: impl FnOnce(&Path, &git::Status) -> Result<ProjectResult, String> + Send + 'static,
    ) {
        let Some(status) = self.project_snapshot(revision) else {
            self.show_toast("Wait for the current checkout to finish refreshing");
            return;
        };
        let configured = self.projects.repo.clone();
        let workspace = self.config.current_space.clone();
        self.projects.busy = Some(label);
        self.projects.action_error = None;
        self.render_changes();
        std::thread::spawn(move || {
            let root = Path::new(&status.repo);
            let result = git::checkout(&expand_home(&configured)).and_then(|current| {
                if current != root {
                    return Err("The workspace now points to another checkout.".into());
                }
                action(root, &status)
            });
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    c.projects.busy = None;
                    if c.projects.repo != configured || c.config.current_space != workspace {
                        c.render_changes();
                        return;
                    }
                    match result {
                        Ok(ProjectResult::Updated(message)) => {
                            c.show_toast(&message);
                            c.refresh_project();
                            if c.files_active(DeveloperPage::Files) || c.files_active(DeveloperPage::QuickOpen) {
                                c.refresh_files();
                            }
                        }
                        Ok(ProjectResult::Draft(draft)) => {
                            c.projects.pr_draft = Some(draft);
                            c.render_changes();
                        }
                        Ok(ProjectResult::PrStatus(pr)) => {
                            c.projects.pr_status = pr;
                            c.projects.pr_checked = true;
                            c.render_changes();
                        }
                        Ok(ProjectResult::PrCreated(pr)) => {
                            c.projects.pr_status = pr;
                            c.projects.pr_checked = c.projects.pr_status.is_some();
                            c.projects.pr_draft = None;
                            c.show_toast("Draft pull request created");
                            c.render_changes();
                        }
                        Err(error) => {
                            if !c.changes_is_open() {
                                c.show_toast(&error);
                            }
                            c.projects.action_error = Some(error);
                            c.refresh_project();
                        }
                    }
                });
            });
        });
    }

    fn load_project_diff(&mut self, revision: &str, path: String, side: DiffSide) {
        let Some(status) = self.project_snapshot(revision) else { return };
        let Some(file) = project_file(&status, &path, side).cloned() else { return };
        let generation = self.projects.generation;
        std::thread::spawn(move || {
            let root = Path::new(&status.repo);
            let result = if files::is_secret(&path) || files::is_secret(&file.orig_path) {
                Err("Credential files are hidden from workspace tools.".into())
            } else {
                git::check_revision(root, &status.revision).and_then(|_| git::diff_for_side(root, &file, side))
            };
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    if c.projects.generation != generation { return; }
                    if let Ok(diff) = &result {
                        c.projects.diffs.insert((path.clone(), side == DiffSide::Staged), diff.clone());
                    }
                    if let Some(p) = &c.projects.changes {
                        crate::changes::render_diff(&p.panel.web_view, generation, &path, side, &result);
                    }
                });
            });
        });
    }

    fn prompt_new_branch(&mut self) {
        let from = self.projects.status.as_ref().map(|s| s.branch.clone()).unwrap_or_default();
        let body = if from.is_empty() {
            "Creates a branch from the current commit and switches to it.".to_string()
        } else {
            format!("Branches off {from} and switches to it. Uncommitted changes come along.")
        };
        crate::dialog::Dialog::new("New branch")
            .body(&body)
            .input("", "feat/my-change")
            .require_input()
            .primary("Create")
            .show(&self.window, &self.palette, |response| {
                let crate::dialog::Response::Primary(name) = response else { return };
                let name = name.trim().to_string();
                with_controller(|c| {
                    if velox_core::git::valid_branch_name(&name) {
                        c.create_project_branch(name);
                    } else if !name.is_empty() {
                        c.show_toast("That is not a valid branch name");
                    }
                });
            });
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
        self.send_inspector_handoff(pin_id, &text);
    }
}

enum ProjectResult {
    Updated(String),
    Draft(git::PrDraft),
    PrStatus(Option<serde_json::Value>),
    PrCreated(Option<serde_json::Value>),
}

fn project_file<'a>(status: &'a git::Status, path: &str, side: DiffSide) -> Option<&'a git::FileChange> {
    status.files.iter().find(|f| f.path == path && match side {
        DiffSide::Staged => f.staged,
        DiffSide::Unstaged => f.unstaged,
    })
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
            Message::Refresh => {
                c.projects.action_error = None;
                c.refresh_project();
            }
            Message::Close => c.set_side_panel(None),
            Message::Diff { path, side, revision } => c.load_project_diff(&revision, path, side),
            Message::OpenCode { path, side, revision } => {
                let Some(status) = c.project_snapshot(&revision) else { return };
                if !status.files.iter().any(|f| f.path == path) { return; }
                let diff = side.and_then(|side| c.projects.diffs.get(&(path.clone(), side == DiffSide::Staged)).cloned());
                if side.is_none() || diff.is_some() {
                    c.open_code(PathBuf::from(status.repo), path, diff.as_ref());
                }
            }
            Message::FileAction { path, side, revision, action, hunk } => {
                let displayed = c.projects.diffs.get(&(path.clone(), side == DiffSide::Staged)).cloned();
                c.run_project_action(&revision, "Applying change…", move |root, status| {
                    let file = project_file(status, &path, side).ok_or("That changed file is unavailable.")?;
                    git::change_file(root, &status.revision, file, side, action, hunk, displayed.as_ref())?;
                    Ok(ProjectResult::Updated(match action {
                        git::FileAction::Stage => "Change staged",
                        git::FileAction::Unstage => "Change unstaged",
                        git::FileAction::Discard => "Change discarded",
                    }.into()))
                });
            }
            Message::Commit { revision, message, amend } => {
                c.run_project_action(&revision, "Committing…", move |root, status| {
                    git::commit(root, &status.revision, &message, amend)?;
                    Ok(ProjectResult::Updated(if amend { "Commit amended" } else { "Commit created" }.into()))
                });
            }
            Message::Push { revision } => {
                c.run_project_action(&revision, "Pushing…", |root, status| {
                    git::push(root, &status.revision, status)?;
                    Ok(ProjectResult::Updated("Branch pushed".into()))
                });
            }
            Message::Fetch { revision } => {
                c.run_project_action(&revision, "Fetching…", |root, _| {
                    git::fetch(root)?;
                    Ok(ProjectResult::Updated("Fetched remotes".into()))
                });
            }
            Message::Pull { revision } => {
                c.run_project_action(&revision, "Pulling…", |root, status| {
                    git::pull(root, &status.revision, status)?;
                    Ok(ProjectResult::Updated("Branch up to date".into()))
                });
            }
            Message::PreparePr { revision } => {
                c.run_project_action(&revision, "Preparing draft…", |root, status| {
                    git::check_revision(root, &status.revision)?;
                    git::pr_draft(root, status).map(ProjectResult::Draft)
                });
            }
            Message::CreatePr { revision, title, body } => {
                c.run_project_action(&revision, "Creating draft pull request…", move |root, status| {
                    git::create_draft_pr(root, &status.revision, status, &title, &body)?;
                    Ok(ProjectResult::PrCreated(git::pr_status(root, status).ok().flatten()))
                });
            }
            Message::PrStatus { revision } => {
                c.run_project_action(&revision, "Checking pull request…", |root, status| {
                    git::check_revision(root, &status.revision)?;
                    git::pr_status(root, status).map(ProjectResult::PrStatus)
                });
            }
            Message::OpenPr => {
                if let Some(url) = c.projects.pr_status.as_ref().and_then(|pr| pr["url"].as_str())
                    .and_then(|raw| url::Url::parse(raw).ok())
                    .filter(|url| url.scheme() == "https" && url.host_str() == Some("github.com"))
                {
                    c.open_tab(Some(url.to_string()), None, true);
                }
            }
            Message::OpenFiles => c.open_files(),
            Message::Handoff { path, side, revision } => c.open_changes_handoff(path, side, revision.as_deref()),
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
