// A detached tab retains its original WebKit view, history and workspace store.
struct PageWindow {
    window: Retained<NSWindow>,
    field: Retained<NSTextField>,
}
fn page_window_title(title: &str, space: &str) -> String {
    let title = if title.is_empty() || title == "about:blank" {
        "New Tab"
    } else {
        title
    };
    if space == "private" {
        format!("{title} · Private")
    } else {
        title.into()
    }
}
impl BrowserController {
    fn focused_page_window(&self) -> Option<String> {
        self.continuity
            .windows
            .iter()
            .find(|(_, p)| p.window.isKeyWindow())
            .map(|(id, _)| id.clone())
    }
    fn new_page_tab(&mut self, grouped: bool) {
        let anchor = self.focused_page_window();
        let space = anchor
            .as_ref()
            .and_then(|id| self.tabs.iter().find(|t| &t.id == id))
            .map(|t| t.space_id.clone())
            .unwrap_or_else(|| self.config.current_space.clone());
        let id = self
            .open_tab_resolved("about:blank".into(), None, false, space)
            .id;
        self.detach_page(&id);
        if grouped
            && let Some(parent) = anchor.as_deref()
            && let Some(child) = self.continuity.windows.get(&id)
        {
            self.group_page(parent, &id);
            child.window.makeKeyAndOrderFront(None);
            child.window.makeFirstResponder(Some(&child.field));
            unsafe { child.field.selectText(None) };
        }
        self.persist_session();
    }

    fn group_page(&self, parent_id: &str, child_id: &str) {
        if let Some(parent) = self.continuity.windows.get(parent_id)
            && let Some(child) = self.continuity.windows.get(child_id)
            && parent_id != child_id
            && parent.window.tabbingIdentifier() == child.window.tabbingIdentifier()
            && !parent.window.tabbedWindows().is_some_and(|group| {
                group
                    .iter()
                    .any(|w| w.windowNumber() == child.window.windowNumber())
            })
        {
            parent
                .window
                .addTabbedWindow_ordered(&child.window, objc2_app_kit::NSWindowOrderingMode::Above);
        }
    }

    fn save_page_windows(&self, tabs: &[PersistedTab]) {
        let path = velox_core::data_dir().join("windows.json");
        if self.continuity.windows.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        let by_number: HashMap<_, _> = self
            .continuity
            .windows
            .iter()
            .filter(|(id, _)| tabs.iter().any(|t| t.id == **id))
            .map(|(id, p)| (p.window.windowNumber(), id))
            .collect();
        let mut seen = HashSet::new();
        let mut groups = Vec::new();
        for (number, id) in &by_number {
            if seen.contains(number) {
                continue;
            }
            let window = &self.continuity.windows[*id].window;
            let group = window
                .tabbedWindows()
                .map(|g| g.to_vec())
                .unwrap_or_else(|| vec![window.clone()]);
            let ids: Vec<_> = group
                .iter()
                .filter_map(|w| {
                    let n = w.windowNumber();
                    if seen.insert(n) {
                        by_number.get(&n).copied()
                    } else {
                        None
                    }
                })
                .collect();
            if !ids.is_empty() {
                groups.push(ids);
            }
        }
        if let Ok(bytes) = serde_json::to_vec(&groups) {
            let _ = std::fs::write(path, bytes);
        }
    }

    fn restore_page_windows(&mut self, groups: Vec<Vec<String>>) {
        let mut seen = HashSet::new();
        for group in groups {
            let mut last: Option<String> = None;
            for id in group {
                if !seen.insert(id.clone())
                    || self.active_tab_id.as_ref() == Some(&id)
                    || self.split_contains(&id)
                    || !self
                        .tabs
                        .iter()
                        .any(|t| t.id == id && t.space_id != "private")
                {
                    continue;
                }
                self.detach_page(&id);
                if let Some(parent) = last {
                    self.group_page(&parent, &id);
                }
                last = Some(id);
            }
        }
        self.persist_session();
    }

    fn navigation_view(&self) -> Option<Retained<WKWebView>> {
        if let Some(id) = self.focused_page_window() {
            return self.tabs.iter().find(|t| t.id == id)?.web_view.clone();
        }
        self.active_webview()
    }
    fn reattach_window(&mut self, id: &str) {
        if let Some(page) = self.continuity.windows.remove(id) {
            if let Some(view) = self
                .tabs
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.web_view.as_ref())
            {
                view.removeFromSuperview();
            }
            page.window.close();
        }
    }
    fn detach_page(&mut self, id: &str) {
        use objc2_app_kit::NSAutoresizingMaskOptions as Resize;
        if let Some(page) = self.continuity.windows.get(id) {
            page.window.makeKeyAndOrderFront(None);
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else {
            return;
        };
        if self.agent.controls(id) || self.mini.as_ref().is_some_and(|m| m.tab_id == id) {
            self.show_toast("Stop the agent or close the mini player first");
            return;
        }
        let url = tab.url.clone();
        let space = tab.space_id.clone();
        let title = tab.title.clone();
        let Some(view) = self.ensure_tab_awake(id) else {
            return;
        };
        self.agent.revoke_for_window(id);
        if self.split_contains(id) {
            self.close_split();
        }
        if self.active_tab_id.as_deref() == Some(id) {
            let other = self
                .tabs
                .iter()
                .find(|t| {
                    t.id != id
                        && t.space_id == self.config.current_space
                        && !self.continuity.windows.contains_key(&t.id)
                })
                .map(|t| t.id.clone());
            if let Some(other) = other {
                self.activate_tab(&other);
            } else {
                self.open_tab(Some("about:blank".into()), None, true);
            }
        }
        let mtm = self.mtm;
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::Miniaturizable;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                CGRect::new(CGPoint::new(145., 120.), CGSize::new(960., 650.)),
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setMinSize(CGSize::new(420., 280.));
        window.setTabbingIdentifier(&NSString::from_str(&format!("Velox.pages.{space}")));
        window.setTitle(&NSString::from_str(&page_window_title(&title, &space)));
        theme::apply_window_appearance(&window, self.palette.is_dark);
        let Some(root) = window.contentView() else {
            return;
        };
        let field = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            CGRect::new(CGPoint::new(110., 618.), CGSize::new(770., 24.)),
        );
        field.setStringValue(&NSString::from_str(&url));
        field.setAutoresizingMask(Resize::ViewWidthSizable | Resize::ViewMinYMargin);
        unsafe {
            field.setTarget(Some(&self.action_target));
            field.setAction(Some(sel!(onPageNavigate:)));
        }
        root.addSubview(&field);
        for (i, (icon, tip, action)) in [
            ("chevron-left", "Back", sel!(onBack:)),
            ("chevron-right", "Forward", sel!(onForward:)),
            ("rotate-cw", "Reload", sel!(onReload:)),
            ("plus", "New tab (⌘T)", sel!(onNewTab:)),
            ("panel-top", "Move back to main window", sel!(onPageReturn:)),
        ]
        .into_iter()
        .enumerate()
        {
            let button = make_toolbar_icon(mtm, icon, &self.action_target, action);
            let last = i >= 3;
            button.setFrameOrigin(CGPoint::new(
                if last {
                    892. + (i - 3) as f64 * 32.
                } else {
                    8. + 32. * i as f64
                },
                617.,
            ));
            button.setAutoresizingMask(
                Resize::ViewMinYMargin
                    | if last {
                        Resize::ViewMinXMargin
                    } else {
                        Resize::ViewMaxXMargin
                    },
            );
            button.setToolTip(Some(&NSString::from_str(tip)));
            root.addSubview(&button);
        }
        view.removeFromSuperview();
        view.setFrame(CGRect::new(CGPoint::new(0., 0.), CGSize::new(960., 610.)));
        view.setAutoresizingMask(Resize::ViewWidthSizable | Resize::ViewHeightSizable);
        view.setHidden(false);
        root.addSubview(&view);
        window.makeKeyAndOrderFront(None);
        if url == "about:blank" {
            window.makeFirstResponder(Some(&field));
            unsafe { field.selectText(None) };
        }
        self.continuity
            .windows
            .insert(id.to_owned(), PageWindow { window, field });
        self.rebuild_tab_strip();
        self.persist_session();
    }
}
