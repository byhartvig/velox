// Agents inbox and T3 chats pinned to the dock.

use t3_live::AgentStatus;

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
struct AgentKey {
    origin: String,
    environment: String,
    thread: String,
}

#[derive(Default)]
struct AgentInbox {
    origin: String,
    environment: String,
    threads: Vec<t3_live::Thread>,
    workspace: HashMap<String, String>,
    unread: std::collections::HashSet<String>,
    stale: bool,
    synced_at: Option<i64>,
    idle_polls: u32,
}

impl AgentInbox {
    fn key(&self, thread: &str) -> AgentKey {
        AgentKey {
            origin: self.origin.clone(),
            environment: self.environment.clone(),
            thread: thread.to_owned(),
        }
    }

    fn state(&self, thread: &t3_live::Thread) -> AgentStatus {
        if self.stale { AgentStatus::UnknownStale } else { thread.state }
    }
}

fn canonical_checkout(value: &str) -> Option<std::path::PathBuf> {
    let path = expand_home(value);
    if !path.is_absolute() {
        return None;
    }
    let path = path.canonicalize().ok()?;
    path.is_dir().then_some(path)
}

// Follow Git's worktree metadata to confirm that the checkout belongs to the project.
fn common_git_dir(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let dot_git = path.join(".git");
    if dot_git.is_dir() {
        return dot_git.canonicalize().ok();
    }
    let gitfile = read_git_pointer(&dot_git)?;
    let dir = path.join(gitfile.trim().strip_prefix("gitdir: ")?);
    let common = read_git_pointer(&dir.join("commondir"))?;
    dir.join(common.trim()).canonicalize().ok()
}

fn read_git_pointer(path: &std::path::Path) -> Option<String> {
    if !path.is_file() || path.metadata().ok()?.len() > 4096 {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn agent_checkout_match(
    thread: &t3_live::Thread,
    workspaces: &[(String, std::path::PathBuf)],
    managed: Option<&std::path::Path>,
) -> Option<String> {
    let actual = canonical_checkout(thread.checkout()?)?;
    let unique = |paths: Vec<&String>| {
        (paths.len() == 1).then(|| paths[0].to_owned())
    };
    let exact = workspaces.iter().filter(|(_, path)| *path == actual)
        .map(|(id, _)| id).collect::<Vec<_>>();
    if !exact.is_empty() {
        return unique(exact);
    }
    let managed = managed?;
    if thread.worktree.is_none() || !actual.starts_with(managed) {
        return None;
    }
    let root = canonical_checkout(thread.root.as_deref()?)?;
    let common = common_git_dir(&actual)?;
    if common_git_dir(&root)? != common {
        return None;
    }
    unique(workspaces.iter().filter(|(_, path)| *path == root)
        .map(|(id, _)| id).collect())
}

/// Dock tags for pinned T3 chats: PIN_TAG_BASE + pin id.
const PIN_TAG_BASE: isize = 10_000;

impl BrowserController {
    fn agent_workspace_checkouts(&self) -> Vec<(String, std::path::PathBuf)> {
        self.config.spaces.iter().filter(|space| space.id != "private")
            .filter_map(|space| Some((space.id.clone(), canonical_checkout(&space.repo.path)?)))
            .collect()
    }

    fn agent_targets(&self) -> Vec<crate::workspaces::Agent> {
        let inbox = &self.workspace_ui.inbox;
        if self.config.current_space == "private" {
            return Vec::new();
        }
        inbox.threads.iter().map(|thread| {
            let workspace = inbox.workspace.get(&thread.id).and_then(|id| {
                self.config.spaces.iter().find(|space| &space.id == id)
            });
            let suggestion = workspace.is_none().then(|| {
                self.config.spaces.iter().find(|space| {
                    space.id != "private" && !space.repo.github.is_empty() &&
                        thread.repo.as_ref().is_some_and(|repo| repo.eq_ignore_ascii_case(&space.repo.github))
                }).map(|space| space.id.clone())
            }).flatten();
            crate::workspaces::Agent {
                id: serde_json::to_string(&inbox.key(&thread.id)).unwrap_or_default(),
                title: thread.title.clone(),
                status: inbox.state(thread),
                workspace: workspace.map(|space| space.id.clone()),
                project: workspace.map(|space| space.name.clone()).or_else(|| thread.project.clone()),
                suggestion,
                unread: inbox.unread.contains(&thread.id),
                branch: thread.branch.clone(),
                checkout: thread.checkout().map(str::to_owned),
                waiting: !inbox.stale && thread.status.as_deref() == Some("waiting"),
            }
        }).collect()
    }

    fn workspace_agent_status(&self, id: &str) -> Option<AgentStatus> {
        let inbox = &self.workspace_ui.inbox;
        [AgentStatus::NeedsYou, AgentStatus::Running, AgentStatus::ReadyForReview, AgentStatus::UnknownStale]
            .into_iter().find(|&status| inbox.threads.iter().any(|thread| {
                inbox.workspace.get(&thread.id).is_some_and(|bound| bound == id)
                    && inbox.state(thread) == status
                    && (status != AgentStatus::UnknownStale || inbox.stale)
            }))
    }

    fn open_agents(&mut self) {
        if self.window.attachedSheet().is_some() {
            return;
        }
        if self.workspace_ui.open == Some(crate::workspaces::Mode::Agents) {
            self.close_workspaces();
            return;
        }
        self.open_workspaces(crate::workspaces::Mode::Agents);
        self.refresh_agents();
    }

    fn refresh_agents(&mut self) {
        if self.config.current_space == "private" || self.t3_launcher.probing {
            return;
        }
        self.refresh_t3_menu();
        self.render_workspaces();
    }

    fn agents_updated(&mut self) {
        let state = &self.t3_launcher;
        let roots = (state.status == T3Status::Ready).then(|| self.agent_workspace_checkouts());
        let inbox = &mut self.workspace_ui.inbox;
        if inbox.origin != state.origin || (!state.environment_id.is_empty() && inbox.environment != state.environment_id) {
            *inbox = AgentInbox {
                origin: state.origin.clone(),
                environment: state.environment_id.clone(),
                ..Default::default()
            };
        }
        if let Some(workspaces) = roots {
            let managed = canonical_checkout("~/.t3/worktrees");
            inbox.threads.clone_from(&state.threads);
            inbox.workspace.clear();
            inbox.unread.clear();
            inbox.stale = false;
            for thread in &inbox.threads {
                let key = inbox.key(&thread.id);
                let bound = self.storage.t3_agent_binding(&key.origin, &key.environment, &key.thread)
                    .filter(|id| self.config.spaces.iter().any(|space| &space.id == id && space.id != "private"))
                    .or_else(|| agent_checkout_match(thread, &workspaces, managed.as_deref()));
                if let Some(id) = &bound {
                    inbox.workspace.insert(thread.id.clone(), id.clone());
                }
                if let Some(event) = &thread.event {
                    let historical = inbox.synced_at.is_none() && thread.state == AgentStatus::ReadyForReview;
                    if let Ok((new, unread)) = self.storage.t3_agent_event(
                        &key.origin, &key.environment, &key.thread, event, historical,
                    ) {
                        if unread {
                            inbox.unread.insert(thread.id.clone());
                        }
                        if new && !historical {
                            crate::notifications::notify(self.mtm, &key.origin, &key.environment, &key.thread,
                                bound.as_deref(), event, &thread.title, thread.state);
                        }
                    }
                }
            }
            inbox.synced_at = Some(chrono::Utc::now().timestamp_millis());
        } else {
            inbox.stale = true;
        }
        let busy = !inbox.stale && inbox.threads.iter().any(|thread| {
            matches!(thread.state, AgentStatus::Running | AgentStatus::NeedsYou)
        });
        inbox.idle_polls = if busy { 0 } else { inbox.idle_polls.saturating_add(1) };
        if self.refresh_agent_badge() { self.layout_right_buttons(); }
        self.refresh_t3_branch();
        self.refresh_bot_states();
        self.render_workspaces();
    }

    fn refresh_agent_badge(&mut self) -> bool {
        let inbox = &self.workspace_ui.inbox;
        let count = if inbox.stale || self.config.current_space == "private" { 0 } else {
            inbox.threads.iter().filter(|thread| {
                matches!(thread.state, AgentStatus::NeedsYou) || inbox.unread.contains(&thread.id)
            }).count()
        };
        let tint = if count > 0 { &self.palette.text_primary } else { &self.palette.text_secondary };
        self.btn_ai.setContentTintColor(Some(tint));
        if count > 0 {
            let attrs = objc2_foundation::NSDictionary::from_slices(
                &[unsafe { objc2_app_kit::NSFontAttributeName }, unsafe { objc2_app_kit::NSForegroundColorAttributeName }],
                &[&*theme::font_semibold(11.5) as &objc2::runtime::AnyObject, &*self.palette.text_primary as &objc2::runtime::AnyObject],
            );
            let title = unsafe { objc2_foundation::NSAttributedString::new_with_attributes(&NSString::from_str(&format!(" {count}")), &attrs) };
            self.btn_ai.setAttributedTitle(&title);
        } else {
            self.btn_ai.setTitle(&NSString::from_str(""));
        }
        self.btn_ai.setToolTip(Some(&NSString::from_str("Agents (⇧⌘A)")));
        let changed = self.workspace_ui.agent_badge != count;
        self.workspace_ui.agent_badge = count;
        changed
    }

    fn agents_message(&self) -> Option<&'static str> {
        if self.config.current_space == "private" {
            return Some("Agents are hidden in private browsing.");
        }
        self.workspace_ui.inbox.stale.then_some(self.t3_launcher.message
            .unwrap_or("Connect a local T3 server to see your agents."))
    }

    fn resolve_inbox_agent(&self, id: &str) -> Option<(AgentKey, &t3_live::Thread)> {
        if self.config.current_space == "private" {
            return None;
        }
        let key = serde_json::from_str::<AgentKey>(id).ok()?;
        let inbox = &self.workspace_ui.inbox;
        if key != inbox.key(&key.thread)
            || self.storage.t3_launcher_origin().ok().as_deref() != Some(&key.origin)
        {
            return None;
        }
        let thread = inbox.threads.iter().find(|thread| thread.id == key.thread)?;
        Some((key, thread))
    }

    fn bind_inbox_agent(&mut self, id: &str, workspace: &str) {
        let Some((key, _)) = self.resolve_inbox_agent(id) else { return };
        if !self.config.spaces.iter().any(|space| space.id == workspace && space.id != "private") {
            return;
        }
        if self.storage.bind_t3_agent(&key.origin, &key.environment, &key.thread, workspace).is_err() {
            self.show_toast("Could not save this workspace binding");
            return;
        }
        self.workspace_ui.inbox.workspace.insert(key.thread, workspace.to_owned());
        self.render_workspaces();
    }

    fn open_agent(&mut self, id: &str) {
        let Some((key, _)) = self.resolve_inbox_agent(id) else {
            self.show_toast("Refresh Agents to find this thread.");
            return;
        };
        let checkout = self.resolve_inbox_agent(id).and_then(|(_,thread)|thread.checkout()).and_then(canonical_checkout);
        if let Err(message) = self.navigate_to_agent(&key, None) {
            self.show_toast(&message);
            return;
        }
        if let (Some(expected),Some(current))=(checkout,self.preview_checkout()) {
            if current.root != expected {
                self.show_toast("Thread uses another checkout. Preview left unchanged.");
                return;
            }
            if let Some(tab)=self.dev_preview.tabs.iter().find(|(_,p)|p.checkout==current).map(|(id,_)|id.clone()) {
                self.activate_tab(&tab);
            } else if self.preview_task(&current).is_some() {
                self.open_local_preview();
            }
        }
    }

    fn navigate_to_agent(
        &mut self,
        key: &AgentKey,
        fallback_workspace: Option<&str>,
    ) -> Result<Retained<objc2_web_kit::WKNavigation>, String> {
        let inbox = &self.workspace_ui.inbox;
        if self.storage.t3_launcher_origin().ok().as_deref() != Some(&key.origin)
            || (inbox.origin == key.origin && inbox.synced_at.is_some() && inbox.environment != key.environment)
        {
            return Err("This agent belongs to another T3 connection.".into());
        }
        let url = t3_live::direct_thread_url(&key.origin, &key.environment, &key.thread)
            .ok_or("Could not open this T3 thread.")?;
        let thread = (key == &inbox.key(&key.thread)).then(|| {
            inbox.threads.iter().find(|thread| thread.id == key.thread)
        }).flatten();
        let workspace = self.storage.t3_agent_binding(&key.origin, &key.environment, &key.thread)
            .filter(|id| self.config.spaces.iter().any(|space| &space.id == id && space.id != "private"))
            .or_else(|| {
                if let Some(thread) = thread {
                    let managed = canonical_checkout("~/.t3/worktrees");
                    agent_checkout_match(thread, &self.agent_workspace_checkouts(), managed.as_deref())
                } else {
                    fallback_workspace.map(str::to_owned)
                }
            });
        let event = thread.and_then(|thread| thread.event.clone());
        self.close_workspaces();
        if let Some(ws) = workspace.filter(|id| self.config.spaces.iter().any(|space| {
            &space.id == id && space.id != "private"
        })) {
            if ws != self.config.current_space {
                self.switch_space(&ws);
            }
        }
        let navigation = self.load_t3_launcher_panel(&url)?;
        if let Some(event) = event {
            self.storage.read_t3_agent_event(&key.origin, &key.environment, &key.thread, &event);
            self.workspace_ui.inbox.unread.remove(&key.thread);
            self.refresh_bot_states();
            if self.refresh_agent_badge() { self.layout_right_buttons(); }
        }
        Ok(navigation)
    }

    fn mark_displayed_agent_read(&mut self) {
        if !self.side_open || !matches!(self.side_kind, SideKind::T3Launcher | SideKind::T3(_)) {
            return;
        }
        let inbox = &self.workspace_ui.inbox;
        let Some(thread) = self.t3_header_thread().filter(|thread| inbox.unread.contains(&thread.id)) else {
            return;
        };
        let Some(event) = &thread.event else { return };
        let key = inbox.key(&thread.id);
        self.storage.read_t3_agent_event(&key.origin, &key.environment, &key.thread, event);
        self.workspace_ui.inbox.unread.remove(&key.thread);
        self.refresh_bot_states();
        if self.refresh_agent_badge() { self.layout_right_buttons(); }
        self.render_workspaces();
    }

    fn t3_header_thread(&self) -> Option<&t3_live::Thread> {
        let inbox = &self.workspace_ui.inbox;
        let raw = unsafe { self.t3_panel.as_ref()?.panel.web_view.URL() }?.absoluteString()?;
        let link = velox_core::t3::ThreadLink::parse(&raw.to_string(), std::slice::from_ref(&inbox.origin))?;
        if self.storage.t3_launcher_origin().ok().as_deref() != Some(&inbox.origin)
            || link.url.origin().ascii_serialization() != inbox.origin || link.environment_id != inbox.environment {
            return None;
        }
        inbox.threads.iter().find(|thread| thread.id == link.thread_id)
    }

    // ---- Pinned T3 chats in the dock ------------------------------------------------------

    fn pin_mood(&self, pin: &velox_core::storage::T3Pin) -> crate::avatars::Mood {
        use crate::avatars::Mood;
        let inbox = &self.workspace_ui.inbox;
        if inbox.stale || pin.environment_id != inbox.environment ||
            !self.storage.t3_link(&pin.url).is_ok_and(|link| link.url.origin().ascii_serialization() == inbox.origin) {
            return Mood::Idle;
        }
        inbox.threads.iter().find(|t| t.id == pin.thread_id)
            .map(|t| Mood::from_thread(t, inbox.unread.contains(&t.id))).unwrap_or_default()
    }

    fn refresh_bot_states(&mut self) {
        if self.t3_pins().iter().any(|pin| {
            self.dock.moods.get(&(PIN_TAG_BASE + pin.id as isize)) != Some(&self.pin_mood(pin))
        }) {
            self.layout_dock();
        }
        self.render_t3_menu();
    }

    fn pinned_dock_items(&self) -> Vec<crate::dock::DockItem> {
        let workspace = self.config.spaces.iter().find(|s| s.id == self.config.current_space)
            .map_or("Workspace", |s| s.name.as_str());
        self.t3_pins().into_iter().map(|pin| {
            let avatar = crate::avatars::resolve(pin.id, &pin.icon);
            let mood = self.pin_mood(&pin);
            let mut title = format!("{} · {workspace}", pin.name());
            if !mood.label().is_empty() {
                title.push_str(" · ");
                title.push_str(mood.label());
            }
            crate::dock::DockItem {
                tag: PIN_TAG_BASE + pin.id as isize,
                title,
                icon: "message-square-text",
                image: avatar.shell(),
                active: self.side_open && self.side_kind == SideKind::T3(pin.id),
                ring: None,
                avatar: Some((avatar, mood)),
            }
        }).collect()
    }

    /// Pins the chat shown in the T3 panel to the dock of the current workspace.
    fn pin_current_t3_chat(&mut self) {
        if let Some(id) = self.current_chat_pin() {
            self.unpin_t3(id);
            return;
        }
        let Some(t3) = &self.t3_panel else { return };
        let view = t3.panel.web_view.clone();
        let Some(url) = unsafe { view.URL() }
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
        else {
            self.show_toast("Open a T3 chat first");
            return;
        };
        let title = self
            .t3_header_thread()
            .map(|t| t.title.clone())
            .or_else(|| unsafe { view.title() }.map(|s| s.to_string()))
            .map(|t| t.to_string())
            .map(|t| {
                t.trim_end_matches(" - T3 Code")
                    .trim_end_matches(" · T3 Code")
                    .trim()
                    .to_string()
            })
            .filter(|t| !t.is_empty() && t != "T3 Code")
            .unwrap_or_default();
        let space = self.config.current_space.clone();
        if space == "private" {
            return;
        }
        let result = if self.side_kind == SideKind::T3Launcher
            && url::Url::parse(&url)
                .is_ok_and(|u| u.origin().ascii_serialization() == self.t3_launcher.origin)
        {
            self.t3_launcher_store(&self.t3_launcher.origin.clone())
                .and_then(|(identifier, _)| {
                    self.storage
                        .pin_t3_launcher_thread(&space, &url, &identifier)
                })
        } else {
            self.storage.pin_t3_thread(&space, &url)
        };
        match result {
            Ok(()) => {
                let _ = self.storage.set_t3_pin_title(&space, &url, &title);
                self.refresh_chat_pins();
                self.show_toast("Pinned to the dock");
            }
            Err(_) => self.show_toast("Only T3 chats (not the T3 home screen) can be pinned"),
        }
    }

    fn style_dock_pin(&mut self, tag: isize) {
        let id = (tag / 100 - PIN_TAG_BASE) as i64;
        let Some(avatar) = crate::avatars::ALL.get((tag % 100) as usize) else { return };
        if self.storage.set_t3_pin_style(&self.config.current_space, id, Some(avatar.key), None).is_err() {
            self.show_toast("Could not save this avatar");
            return;
        }
        self.layout_dock();
        self.render_t3_menu();
    }

    fn unpin_dock_chat(&mut self, tag: isize) {
        let id = (tag - PIN_TAG_BASE) as i64;
        self.unpin_t3(id);
        self.layout_dock();
    }
}

/// Poll even while Velox is hidden so macOS can surface actionable transitions.
pub fn start_agent_polling() {
    if let Some(mtm) = MainThreadMarker::new() {
        crate::notifications::install(mtm);
    }
    schedule_t3(std::time::Duration::from_secs(5), poll_agents);
}

fn poll_agents() {
    let delay = with_controller(|c| {
        c.refresh_agents();
        let idle = c.workspace_ui.inbox.idle_polls;
        (15_u64 << idle.min(3)).min(120)
    }).unwrap_or(30);
    schedule_t3(std::time::Duration::from_secs(delay), poll_agents);
}

pub fn on_agent_notification(origin: String, environment: String, thread: String, workspace: Option<String>, event: String) {
    with_controller(|c| {
        let app = NSApplication::sharedApplication(c.mtm);
        app.activate();
        c.window.makeKeyAndOrderFront(None);
        let key = AgentKey { origin, environment, thread };
        match c.navigate_to_agent(&key, workspace.as_deref()) {
            Ok(_) => c.storage.read_t3_agent_event(&key.origin, &key.environment, &key.thread, &event),
            Err(message) => c.show_toast(&message),
        }
    });
}


#[cfg(test)]
mod agent_checkout_tests {
    use super::*;
    use std::{fs, path::Path};

    #[test]
    fn checkout_match_confirms_managed_worktree_and_rejects_slug_only() {
        let fixture = std::env::temp_dir().join(format!("velox-agent-{}", uuid::Uuid::new_v4()));
        let root = fixture.join("repo");
        let linked = root.join(".git/worktrees/review");
        let managed = fixture.join("worktrees");
        let checkout = managed.join("review");
        let other = fixture.join("different");
        fs::create_dir_all(&linked).unwrap();
        fs::create_dir_all(&checkout).unwrap();
        fs::create_dir_all(other.join(".git")).unwrap();
        fs::write(checkout.join(".git"), format!("gitdir: {}\n", linked.display())).unwrap();
        fs::write(linked.join("commondir"), "../..\n").unwrap();
        let root = root.canonicalize().unwrap();
        let managed = managed.canonicalize().unwrap();
        let other = other.canonicalize().unwrap();
        let workspaces = vec![("primary".into(), root.clone()), ("other".into(), other.clone())];
        let name = |path: &Path| Some(path.to_string_lossy().to_string());
        let mut thread = t3_live::Thread {
            root: name(&root),
            worktree: name(&checkout),
            repo: Some("example/repo".into()),
            ..Default::default()
        };
        assert_eq!(agent_checkout_match(&thread, &workspaces, Some(&managed)).as_deref(), Some("primary"));
        let second = managed.join("review-two");
        let second_git = root.join(".git/worktrees/review-two");
        fs::create_dir_all(&second).unwrap();
        fs::create_dir_all(&second_git).unwrap();
        fs::write(second.join(".git"), format!("gitdir: {}\n", second_git.display())).unwrap();
        fs::write(second_git.join("commondir"), "../..\n").unwrap();
        thread.worktree = name(&second);
        assert_eq!(agent_checkout_match(&thread, &workspaces, Some(&managed)).as_deref(), Some("primary"));
        assert_ne!(thread.checkout(), checkout.to_str());
        thread.root = name(&other);
        assert_eq!(agent_checkout_match(&thread, &workspaces, Some(&managed)), None);
        thread.worktree = None;
        thread.root = None;
        assert_eq!(agent_checkout_match(&thread, &workspaces, Some(&managed)), None);
        thread.root = name(&root);
        assert_eq!(agent_checkout_match(&thread, &workspaces, Some(&managed)).as_deref(), Some("primary"));
        fs::remove_dir_all(fixture).unwrap();
    }
}

/// "#" in the T3 composer: the tabs an agent could be pointed at, current workspace first.
pub fn on_t3_tabs_request(view: &WKWebView) {
    with_controller(|c| {
        let names: HashMap<String, String> = c.config.spaces.iter().map(|s| (s.id.clone(), s.name.clone())).collect();
        let mut tabs: Vec<_> = c
            .tabs
            .iter()
            .filter(|t| t.space_id != "private" && t.url.starts_with("http"))
            .map(|t| {
                let host = url::Url::parse(&t.url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
                serde_json::json!({
                    "id": t.id,
                    "title": t.title.chars().take(120).collect::<String>(),
                    "url": clean_handoff_url(&t.url).unwrap_or_default().chars().take(400).collect::<String>(),
                    "host": host,
                    "access": match c.agent.allowed(&t.id,&t.url) {Some(true)=>"Interact",Some(false)=>"Read only",None=>"Grant access in tab menu"},
                    "controlled": c.agent.controls(&t.id),
                    "workspace": names.get(&t.space_id).cloned().unwrap_or_default(),
                    "current": t.space_id == c.config.current_space,
                    "active": c.active_tab_id.as_deref() == Some(&t.id),
                    "last": t.last_active_unix,
                })
            })
            .collect();
        tabs.sort_by(|a, b| {
            b["current"].as_bool().cmp(&a["current"].as_bool())
                .then(b["last"].as_i64().cmp(&a["last"].as_i64()))
        });
        let json = serde_json::json!({ "tabs": tabs }).to_string();
        crate::t3_panel::reply_tabs(view, &json);
    });
}
