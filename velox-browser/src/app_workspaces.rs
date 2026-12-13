// Workspace switcher dropdown and "New workspace" modal (overlay over the whole window).

struct WorkspaceOverlay {
    view: Retained<WKWebView>,
    _delegate: Retained<crate::workspaces::WorkspacesDelegate>,
    ready: bool,
}

#[derive(Default)]
struct WorkspaceUi {
    overlay: Option<WorkspaceOverlay>,
    open: Option<crate::workspaces::Mode>,
    branches: HashMap<String, String>,
    repos: Option<Vec<crate::workspaces::Repo>>,
    repos_error: Option<String>,
    repos_loading: bool,
    picked: Option<crate::workspaces::Picked>,
    /// ⌘K: the switcher opens centred like a command menu instead of under the pill.
    centered: bool,
    inbox: AgentInbox,
    handoff: Option<BrowserHandoff>,
    pending_draft: Option<HandoffDraft>,
    agent_badge: usize,
}

const WORKSPACE_COLORS: &[(&str, &str)] = &[
    ("Blue", "#3B87FF"),
    ("Violet", "#8B5CF6"),
    ("Pink", "#EC4899"),
    ("Red", "#EF4444"),
    ("Orange", "#F97316"),
    ("Amber", "#EAB308"),
    ("Green", "#22C55E"),
    ("Teal", "#14B8A6"),
    ("Gray", "#8A8F98"),
];

impl BrowserController {
    fn open_workspaces(&mut self, mode: crate::workspaces::Mode) {
        self.hide_tab_preview();
        self.close_command_bar();
        self.close_switcher(false);
        if self.workspace_ui.overlay.is_none() {
            let (view, delegate) = crate::workspaces::overlay(self.mtm);
            self.workspace_ui.overlay = Some(WorkspaceOverlay { view, _delegate: delegate, ready: false });
        }
        let Some(root) = self.window.contentView() else { return };
        let view = self.workspace_ui.overlay.as_ref().map(|o| o.view.clone()).expect("overlay");
        view.setFrame(root.bounds());
        view.setAutoresizingMask(
            objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        view.removeFromSuperview();
        root.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Above, None);
        view.setHidden(false);
        self.workspace_ui.open = Some(mode);
        self.workspace_ui.picked = None;
        self.render_workspaces_with_focus(true);
        if mode == crate::workspaces::Mode::Switcher {
            self.load_workspace_branches();
        }
        if mode == crate::workspaces::Mode::Create {
            self.load_github_repos(false);
        }
    }

    fn close_workspaces(&mut self) {
        self.workspace_ui.centered = false;
        self.workspace_ui.handoff = None;
        if self.workspace_ui.open.take().is_none() {
            return;
        }
        if let Some(o) = &self.workspace_ui.overlay {
            o.view.setHidden(true);
            o.view.removeFromSuperview();
        }
        self.focus_page();
    }

    fn workspace_list(&self) -> Vec<crate::workspaces::Workspace> {
        self.config
            .spaces
            .iter()
            .filter(|s| s.id != "private")
            .map(|s| crate::workspaces::Workspace {
                id: s.id.clone(),
                name: s.name.clone(),
                color: s.color.clone(),
                github: s.repo.github.clone(),
                path: s.repo.path.clone(),
                branch: self.workspace_ui.branches.get(&s.id).cloned().unwrap_or_default(),
                tabs: self.tabs.iter().filter(|t| t.space_id == s.id).count(),
                current: s.id == self.config.current_space,
                removable: s.id != "default",
                agent_status: self.workspace_agent_status(&s.id),
                icon: if s.icon_custom { crate::icons::body(&s.icon).unwrap_or("").to_string() } else { String::new() },
            })
            .collect()
    }

    fn render_workspaces(&self) {
        self.render_workspaces_with_focus(false);
    }

    fn render_workspaces_with_focus(&self, focus: bool) {
        if focus {
            self.focus_workspaces();
        }
        let (Some(o), Some(mode)) = (self.workspace_ui.overlay.as_ref().filter(|o| o.ready), self.workspace_ui.open) else {
            return;
        };
        // Drop the switcher under the workspace button, in CSS pixels from the top left.
        let anchor = self
            .window
            .contentView()
            .map(|root| {
                if mode == crate::workspaces::Mode::Agents {
                    let f = self.btn_ai.convertRect_toView(self.btn_ai.bounds(), Some(&root));
                    return ((f.origin.x + f.size.width - 380.0).max(8.0), root.bounds().size.height - f.origin.y + 6.0);
                }
                if self.workspace_ui.centered {
                    // Same placement as the ⌘L command center: centred over the page card,
                    // 14 % down from its top.
                    let (x, top, _) = self.palette_geometry(&root);
                    return (x, top);
                }
                let f = self.btn_space.convertRect_toView(self.btn_space.bounds(), Some(&root));
                // Right-aligned to the pill, which sits at the right of the top bar.
                ((f.origin.x + f.size.width - 380.0).max(8.0), root.bounds().size.height - f.origin.y + 6.0)
            })
            .unwrap_or((84.0, 46.0));
        let workspaces = self.workspace_list();
        let mut agents = if matches!(mode, crate::workspaces::Mode::Agents | crate::workspaces::Mode::Handoff) {
            self.agent_targets()
        } else {
            Vec::new()
        };
        if mode == crate::workspaces::Mode::Handoff {
            for pin in self.t3_pins() {
                let Ok(link) = self.storage.t3_link(&pin.url) else {
                    continue;
                };
                let key = AgentKey {
                    origin: link.url.origin().ascii_serialization(),
                    environment: pin.environment_id.clone(),
                    thread: pin.thread_id.clone(),
                };
                if let Some(agent) = agents.iter_mut().find(|agent| {
                    serde_json::from_str::<AgentKey>(&agent.id).as_ref().ok() == Some(&key)
                }) {
                    agent.id = format!("pin:{}", pin.id);
                    agent.workspace = Some(self.config.current_space.clone());
                    continue;
                }
                agents.push(crate::workspaces::Agent {
                    id: format!("pin:{}", pin.id),
                    title: pin.name(),
                    workspace: Some(self.config.current_space.clone()),
                    status: AgentStatus::UnknownStale,
                    project: None,
                    suggestion: None,
                    branch: None,
                    checkout: None,
                    unread: false,
                    waiting: false,
                });
            }
        }
        let home = std::env::var("HOME").unwrap_or_default();
        crate::workspaces::render(
            &o.view,
            &crate::workspaces::State {
                mode,
                theme: if self.palette.is_dark { "dark" } else { "light" },
                anchor,
                centered: self.workspace_ui.centered,
                palette_width: self.window.contentView().map(|r| self.palette_geometry(&r).2).unwrap_or(680.0),
                workspaces: &workspaces,
                repos: self.workspace_ui.repos.as_deref(),
                repos_error: self.workspace_ui.repos_error.as_deref(),
                repos_loading: self.workspace_ui.repos_loading,
                picked: self.workspace_ui.picked.as_ref(),
                dev_dir: &format!("{}/Documents/Dev", home),
                agents: &agents,
                handoff: self.workspace_ui.handoff.as_ref().map(|handoff| crate::workspaces::Handoff {
                    key: handoff.key.to_string(),
                    active_pin: self.current_chat_pin().map(|id| format!("pin:{id}")),
                    crop: handoff.crop.as_deref(),
                    sections: handoff.sections.as_deref().unwrap_or(&[]),
                    loading: handoff.sections.is_none(),
                    source_workspace: &handoff.workspace,
                }),
                agents_stale: self.workspace_ui.inbox.stale,
                agents_synced_at: self.workspace_ui.inbox.synced_at,
                agents_loading: self.t3_launcher.probing,
                agents_message: self.agents_message(),
                colors: WORKSPACE_COLORS,
            },
            focus,
        );
    }

    fn load_workspace_branches(&mut self) {
        let repos: Vec<(String, std::path::PathBuf)> = self
            .config
            .spaces
            .iter()
            .filter(|s| s.repo.is_set())
            .map(|s| (s.id.clone(), expand_home(&s.repo.path)))
            .collect();
        if repos.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            let found: Vec<(String, String)> = repos
                .into_iter()
                .filter_map(|(id, path)| velox_core::git::current_branch(&path).map(|b| (id, b)))
                .collect();
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    c.workspace_ui.branches = found.into_iter().collect();
                    c.render_workspaces();
                });
            });
        });
    }

    fn load_github_repos(&mut self, force: bool) {
        if self.workspace_ui.repos_loading || (self.workspace_ui.repos.is_some() && !force) {
            return;
        }
        self.workspace_ui.repos_loading = true;
        self.workspace_ui.repos_error = None;
        self.render_workspaces();
        let linked: Vec<(String, String)> = self
            .config
            .spaces
            .iter()
            .filter(|s| !s.repo.github.is_empty())
            .map(|s| (s.repo.github.to_ascii_lowercase(), s.name.clone()))
            .collect();
        std::thread::spawn(move || {
            let result = velox_core::git::github_repos().map(|repos| {
                repos
                    .into_iter()
                    .map(|repo| {
                        let local = velox_core::git::default_clone_dir(&repo.slug)
                            .filter(|p| velox_core::git::is_repo(p))
                            .map(|p| p.display().to_string());
                        let workspace = linked.iter().find(|(g, _)| *g == repo.slug.to_ascii_lowercase()).map(|(_, n)| n.clone());
                        crate::workspaces::Repo { repo, local, workspace }
                    })
                    .collect::<Vec<_>>()
            });
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    c.workspace_ui.repos_loading = false;
                    match result {
                        Ok(repos) => c.workspace_ui.repos = Some(repos),
                        Err(e) => c.workspace_ui.repos_error = Some(e),
                    }
                    c.render_workspaces();
                });
            });
        });
    }

    fn pick_workspace_folder(&mut self) {
        let handler = block2::RcBlock::new(|urls: *mut objc2_foundation::NSArray<NSURL>| {
            let path = unsafe { urls.as_ref() }
                .and_then(|u| u.firstObject())
                .and_then(|u| u.path())
                .map(|p| p.to_string());
            let Some(path) = path else {
                with_controller(|c| c.focus_workspaces());
                return;
            };
            std::thread::spawn(move || {
                let dir = std::path::PathBuf::from(&path);
                let is_repo = velox_core::git::is_repo(&dir);
                let github = if is_repo { velox_core::git::github_of(&dir).unwrap_or_default() } else { String::new() };
                let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                DispatchQueue::main().exec_async(move || {
                    with_controller(|c| {
                        if c.workspace_ui.open != Some(crate::workspaces::Mode::Create) {
                            return;
                        }
                        c.workspace_ui.picked = Some(crate::workspaces::Picked {
                            path,
                            name: crate::workspaces::name_from_slug(&name),
                            github,
                            is_repo,
                        });
                        c.render_workspaces_with_focus(true);
                    });
                });
            });
        });
        begin_open_panel(&self.window, false, true, handler);
    }

    fn focus_workspaces(&self) {
        if let Some(o) = self.workspace_ui.overlay.as_ref().filter(|_| self.workspace_ui.open.is_some()) {
            let _ = self.window.makeFirstResponder(Some(&o.view));
        }
    }

    fn create_workspace(&mut self, name: String, color: String, github: String, path: String) {
        let name = name.trim().chars().take(60).collect::<String>();
        if name.is_empty() {
            return;
        }
        let color = WORKSPACE_COLORS
            .iter()
            .map(|(_, h)| *h)
            .find(|h| h.eq_ignore_ascii_case(&color))
            .unwrap_or(WORKSPACE_COLORS[0].1)
            .to_string();
        let has_repo = !github.trim().is_empty() || !path.trim().is_empty();
        let id = uuid::Uuid::new_v4().to_string().to_uppercase();
        self.config.spaces.push(velox_core::config::SpaceConfig {
            id: id.clone(),
            name,
            color,
            icon: if has_repo { "folder-git-2".into() } else { "circle".into() },
            ai_context: String::new(),
            icon_custom: false,
            repo: Default::default(),
        });
        let _ = self.config.save(&velox_core::config_path());
        self.close_workspaces();
        self.switch_space(&id);
        self.refresh_space_button();
        self.layout_all();
        if has_repo {
            self.link_space_repo(id, github, path);
            self.open_changes();
        }
    }

    fn delete_space(&mut self, id: &str) {
        if id == "default" || !self.config.spaces.iter().any(|s| s.id == id) {
            return;
        }
        if self.config.current_space != id {
            let previous = self.config.current_space.clone();
            self.switch_space(id);
            self.delete_current_space();
            self.switch_space(&previous);
        } else {
            self.delete_current_space();
        }
    }
}

pub fn on_workspaces_message(message: crate::workspaces::Message) {
    use crate::workspaces::{Message, Mode};
    with_controller(|c| {
        let Some(o) = c.workspace_ui.overlay.as_mut() else { return };
        if matches!(message, Message::Ready) {
            o.ready = true;
            c.render_workspaces_with_focus(true);
            return;
        }
        if c.workspace_ui.open.is_none() {
            return;
        }
        match message {
            Message::Ready => {}
            Message::Close => c.close_workspaces(),
            Message::Switch { id } => {
                c.close_workspaces();
                c.switch_space(&id);
            }
            Message::OpenCreate => {
                c.workspace_ui.open = Some(Mode::Create);
                c.workspace_ui.picked = None;
                c.render_workspaces_with_focus(true);
                c.load_github_repos(false);
            }
            Message::LoadRepos => c.load_github_repos(true),
            Message::PickFolder => c.pick_workspace_folder(),
            Message::Create { name, color, github, path } => c.create_workspace(name, color, github, path),
            Message::Settings => {
                c.close_workspaces();
                c.open_velox_page("velox://settings#spaces");
            }
            Message::OpenAgent { id } => c.open_agent(&id),
            Message::BindAgent { id, workspace } if c.workspace_ui.open == Some(Mode::Agents) => c.bind_inbox_agent(&id, &workspace),
            Message::ToggleCrop {key} => {
                if c.workspace_ui.open==Some(Mode::Handoff) {c.toggle_handoff_crop(&key);}
            }
            Message::SendDraft { key, id, sections, copy } if c.workspace_ui.open == Some(Mode::Handoff) => {
                c.submit_handoff(&key, &id, &sections, copy);
            }
            Message::BindAgent { .. } | Message::SendDraft { .. } => {}
            Message::RefreshAgents => c.refresh_agents(),
            Message::OpenT3 => {
                c.close_workspaces();
                c.open_official_t3(false);
            }
            Message::Delete { id } => {
                c.delete_space(&id);
                c.render_workspaces();
            }
        }
    });
}

/// The workspace monogram: a rounded tile in the workspace colour with its initial.
fn workspace_tile(name: &str, hex: &str, icon: Option<&str>) -> Retained<objc2_app_kit::NSImage> {
    let color = group_editor::hex_color(hex, 1.0);
    // A chosen Lucide icon is drawn in the workspace colour instead of the initial.
    let glyph = icon.and_then(|body| {
        let stroke = hex.trim();
        let stroke = if stroke.starts_with('#') && stroke.len() == 7 { stroke.to_string() } else { "#8A8F98".into() };
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="{stroke}" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#);
        objc2_app_kit::NSImage::initWithData(objc2_app_kit::NSImage::alloc(), &objc2_foundation::NSData::with_bytes(svg.as_bytes()))
    });
    let fill = group_editor::hex_color(hex, 0.24);
    let letter = name.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "W".into());
    let block = block2::RcBlock::new(move |rect: CGRect| -> objc2::runtime::Bool {
        fill.setFill();
        objc2_app_kit::NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, 5.0, 5.0).fill();
        if let Some(image) = &glyph {
            image.drawInRect(CGRect::new(CGPoint::new(rect.origin.x + 3.0, rect.origin.y + 3.0), CGSize::new(rect.size.width - 6.0, rect.size.height - 6.0)));
            return objc2::runtime::Bool::YES;
        }
        let attrs = objc2_foundation::NSDictionary::from_slices(
            &[unsafe { objc2_app_kit::NSFontAttributeName }, unsafe { objc2_app_kit::NSForegroundColorAttributeName }],
            &[&*theme::font_semibold(10.5) as &objc2::runtime::AnyObject, &*color as &objc2::runtime::AnyObject],
        );
        let text = unsafe { objc2_foundation::NSAttributedString::new_with_attributes(&NSString::from_str(&letter), &attrs) };
        let size = objc2_app_kit::NSAttributedStringNSStringDrawing::size(&*text);
        objc2_app_kit::NSAttributedStringNSStringDrawing::drawAtPoint(&*text, CGPoint::new(
            rect.origin.x + (rect.size.width - size.width) / 2.0,
            rect.origin.y + (rect.size.height - size.height) / 2.0,
        ));
        objc2::runtime::Bool::YES
    });
    objc2_app_kit::NSImage::imageWithSize_flipped_drawingHandler(CGSize::new(18.0, 18.0), false, &block)
}

impl BrowserController {
    fn position_workspace_chevron(&self) {
        let b = &self.btn_space;
        let size = b.bounds().size;
        for v in b.subviews().iter() {
            if v.isKindOfClass(<objc2_app_kit::NSImageView as objc2::ClassType>::class()) {
                v.setFrame(CGRect::new(CGPoint::new(size.width - 22.0, (size.height - 17.0) / 2.0), CGSize::new(17.0, 17.0)));
            }
        }
    }

    /// Workspace pill in the top bar: colour tile, name and a small chevron.
    fn style_workspace_pill(&self) {
        let Some(sp) = self.config.spaces.iter().find(|s| s.id == self.config.current_space) else { return };
        let b = &self.btn_space;
        b.setHidden(false);
        let icon = if sp.icon_custom { crate::icons::body(&sp.icon) } else { None };
        b.setImage(Some(&workspace_tile(&sp.name, &sp.color, icon)));
        b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeft);
        b.setImageHugsTitle(true);
        b.setContentTintColor(None);
        let title = objc2_foundation::NSMutableAttributedString::new();
        let run = |text: &str, font: Retained<objc2_app_kit::NSFont>, color: &objc2_app_kit::NSColor| {
            let attrs = objc2_foundation::NSDictionary::from_slices(
                &[unsafe { objc2_app_kit::NSFontAttributeName }, unsafe { objc2_app_kit::NSForegroundColorAttributeName }],
                &[&*font as &objc2::runtime::AnyObject, color as &objc2::runtime::AnyObject],
            );
            unsafe { objc2_foundation::NSAttributedString::new_with_attributes(&NSString::from_str(text), &attrs) }
        };
        title.appendAttributedString(&run(&format!(" {}", sp.name), theme::font_semibold(12.5), &self.palette.text_primary));
        // Room for the Lucide chevron drawn by an image view at the right edge.
        title.appendAttributedString(&run("      ", theme::font_semibold(12.5), &self.palette.text_primary));
        b.setAttributedTitle(&title);
        let has_chevron = b.subviews().iter().any(|v| v.isKindOfClass(<objc2_app_kit::NSImageView as objc2::ClassType>::class()));
        if !has_chevron {
            let chevron = objc2_app_kit::NSImageView::initWithFrame(objc2_app_kit::NSImageView::alloc(self.mtm), CGRect::ZERO);
            chevron.setImage(icons::icon("chevron-down", 17.0).as_deref());
            chevron.setContentTintColor(Some(&self.palette.text_tertiary));
            b.addSubview(&chevron);
        }
        self.position_workspace_chevron();
        b.setToolTip(Some(&NSString::from_str("Switch workspace (⌘K)")));
        b.setWantsLayer(true);
        if let Some(layer) = b.layer() {
            layer.setCornerRadius(8.0);
            layer.setBackgroundColor(Some(&self.palette.muted_bg.CGColor()));
        }
    }
}

impl BrowserController {
    /// (left, top in CSS px from the window's top left, width) of a centred command menu,
    /// using the same rule as command_bar.rs.
    fn palette_geometry(&self, root: &NSView) -> (f64, f64, f64) {
        let page = self.web_viewport.frame();
        let height = root.bounds().size.height;
        let w = 680.0f64.min(page.size.width - 64.0).max(360.0).round();
        let drop = (page.size.height * 0.14).clamp(40.0, 136.0).round();
        let x = (page.origin.x + (page.size.width - w) / 2.0).round();
        let top = height - (page.origin.y + page.size.height - drop);
        (x, top, w)
    }
}
