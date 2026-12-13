#[derive(Clone, Copy)]
enum KeyboardOverlay {
    Switcher,
    Workspaces,
    QuickOpen,
    CommandBar,
    Find,
    Peek,
    Credentials,
    Permission,
}

const WEB_ALERT_WINDOW_ID: &str = "velox-web-alert";

impl BrowserController {
    fn step_tab(&mut self, delta: isize) {
        if let Some(id) = self.focused_page_window() {
            let window = &self.continuity.windows[&id].window;
            if delta < 0 { window.selectPreviousTab(None); } else { window.selectNextTab(None); }
            return;
        }
        let order = self.tab_display_order();
        if order.len() < 2 {
            return;
        }
        let current = order
            .iter()
            .position(|&i| self.active_tab_id.as_deref() == Some(self.tabs[i].id.as_str()))
            .unwrap_or(0);
        let next = (current as isize + delta).rem_euclid(order.len() as isize) as usize;
        let id = self.tabs[order[next]].id.clone();
        self.close_workspaces();
        self.close_command_bar();
        self.activate_tab(&id);
    }

    fn select_workspace_number(&mut self, number: usize) {
        let id = self
            .config
            .spaces
            .iter()
            .filter(|space| space.id != "private")
            .nth(number - 1)
            .map(|space| space.id.clone());
        if let Some(id) = id {
            self.close_workspaces();
            self.close_command_bar();
            self.switch_space(&id);
        }
    }

    fn focus_page(&self) {
        let page = self.active_webview();
        let _ = self
            .window
            .makeFirstResponder(page.as_deref().map(|view| &**view as &NSResponder));
    }

    fn focus_is_in(&self, view: &NSView) -> bool {
        self.window
            .firstResponder()
            .and_then(|responder| responder.downcast::<NSView>().ok())
            .is_some_and(|responder| {
                std::ptr::eq(&*responder, view) || responder.isDescendantOf(view)
            })
    }

    fn side_webview(&self) -> Option<&WKWebView> {
        match self.side_kind {
            SideKind::Ai => Some(&self.ai_drawer.web),
            SideKind::Inspector => Some(&self.inspector.panel.as_ref()?.panel.web_view),
            SideKind::ReviewPreview => Some(&self.review.panel.as_ref()?.panel.web_view),
            SideKind::Terminal => Some(&self.terminal.panel.as_ref()?.panel.web_view),
            SideKind::Changes => Some(&self.projects.changes.as_ref()?.panel.web_view),
            SideKind::Files => Some(&self.developer.panel.as_ref()?.panel.web_view),
            SideKind::Code => Some(&self.developer.code.as_ref()?.panel.web_view),
            SideKind::T3(_) | SideKind::T3Launcher => Some(&self.t3_panel.as_ref()?.panel.web_view),
            SideKind::App(i) => Some(
                &self
                    .app_panels
                    .get(&self.config.dock_apps.get(i)?.id)?
                    .0
                    .web_view,
            ),
            SideKind::Settings | SideKind::History => None,
        }
    }

    fn focus_side_panel(&mut self) -> bool {
        if self.side_kind == SideKind::Ai {
            self.ai_drawer.focus();
            return true;
        }
        if self.side_kind == SideKind::Terminal {
            self.focus_terminal();
            return true;
        }
        if let Some(view) = self.side_webview() {
            return self.window.makeFirstResponder(Some(view));
        }
        if let Some(history) = self
            .history_panel
            .as_ref()
            .filter(|_| self.side_kind == SideKind::History)
        {
            return self.window.makeFirstResponder(Some(&history.field));
        }
        if let Some(settings) = &self.settings_panel {
            if let Some(view) = first_key_view(&settings.root) {
                return self.window.makeFirstResponder(Some(&view));
            }
        }
        false
    }

    fn cycle_browser_focus(&mut self) {
        self.hide_tab_preview();
        self.close_switcher(false);
        if self.developer.quick_open {
            self.close_quick_open();
            return;
        }
        if self.workspace_ui.open.is_some() {
            self.close_workspaces();
            return;
        }
        if self.command_bar.is_some() {
            self.close_command_bar();
            if self.side_open {
                self.focus_side_panel();
            }
        } else if self.side_open && self.focus_is_in(&self.drawer_host) {
            self.focus_page();
        } else {
            self.open_command_bar(self.active_tab_id.clone(), "");
        }
    }

    fn focused_context_menu(
        &mut self,
        event: &objc2_app_kit::NSEvent,
    ) -> Option<(Retained<NSMenu>, Retained<NSView>)> {
        if self.window.attachedSheet().is_some()
            || NSApplication::sharedApplication(self.mtm)
                .modalWindow()
                .is_some()
            || !event
                .window(self.mtm)
                .is_some_and(|window| std::ptr::eq(&*window, &*self.window))
        {
            return None;
        }
        let mut view = self.window.firstResponder()?.downcast::<NSView>().ok()?;
        loop {
            if let Some(menu) = view.menu() {
                self.hide_tab_preview();
                return Some((menu, view));
            }
            view = unsafe { view.superview() }?;
        }
    }

    fn handle_popup_window_key(&mut self, event: &objc2_app_kit::NSEvent) -> bool {
        let Some(window) = event.window(self.mtm) else {
            return false;
        };
        let code = event.keyCode();
        if event.modifierFlags().intersects(
            NSEventModifierFlags::Command
                | NSEventModifierFlags::Control
                | NSEventModifierFlags::Option,
        ) {
            return false;
        }
        let same_window = |view: &NSView| {
            view.window()
                .is_some_and(|host| std::ptr::eq(&*host, &*window))
        };
        let group = self.group_editor.as_ref().is_some_and(|editor| {
            editor.popover.isShown()
                && editor
                    .popover
                    .contentViewController()
                    .is_some_and(|controller| same_window(&controller.view()))
        });
        let t3 = self.t3_menu_is_shown()
            && self
                .t3_launcher
                .menu
                .as_ref()
                .is_some_and(|menu| same_window(&menu.view));
        if group && matches!(code, 36 | 76) {
            if window
                .firstResponder()
                .and_then(|r| r.downcast::<NSButton>().ok())
                .is_some()
            {
                let number = window.windowNumber();
                DispatchQueue::main().exec_async(move || {
                    let button = with_controller(|c| {
                        NSApplication::sharedApplication(c.mtm)
                            .keyWindow()
                            .filter(|window| window.windowNumber() == number)
                            .and_then(|window| window.firstResponder())
                            .and_then(|responder| responder.downcast::<NSButton>().ok())
                    })
                    .flatten();
                    if let Some(button) = button {
                        unsafe { button.performClick(None) };
                    }
                });
            } else if let Some(editor) = self.group_editor.take() {
                let name = editor.name();
                editor.popover.close();
                if !name.trim().is_empty() {
                    let _ = self.update_tab_group(&editor.group_id, Some(name), None, None);
                }
                self.focus_page();
            }
            return true;
        }
        if code != 53 {
            return false;
        }
        if group || t3 {
            return event.isARepeat() || self.dismiss_with_escape();
        }
        if self
            .mini
            .as_ref()
            .is_some_and(|mini| std::ptr::eq(&**mini.panel, &*window))
        {
            self.close_mini(false);
            return true;
        }
        if let Some(index) = self
            .popups
            .iter()
            .position(|popup| std::ptr::eq(&*popup.window, &*window))
        {
            let popup = self.popups.remove(index);
            unsafe { popup.web_view.stopLoading() };
            popup.window.close();
            return true;
        }
        if window
            .clone()
            .downcast::<objc2_app_kit::NSColorPanel>()
            .is_ok()
        {
            window.orderOut(None);
            return true;
        }
        false
    }

    fn top_keyboard_overlay(&self) -> Option<KeyboardOverlay> {
        use KeyboardOverlay::*;
        let overlays: [(KeyboardOverlay, Option<&NSView>); 8] = [
            (
                Switcher,
                self.switcher.as_ref().map(|overlay| &*overlay.panel),
            ),
            (
                Workspaces,
                self.workspace_ui
                    .overlay
                    .as_ref()
                    .filter(|_| self.workspace_ui.open.is_some())
                    .map(|overlay| &**overlay.view as &NSView),
            ),
            (
                QuickOpen,
                self.developer.quick.as_ref().filter(|_| self.developer.quick_open)
                    .map(|overlay| &**overlay.view as &NSView),
            ),
            (
                CommandBar,
                self.command_bar.as_ref().map(|overlay| &*overlay.panel),
            ),
            (Find, self.find_bar.as_ref().map(|overlay| &*overlay.panel)),
            (Peek, self.peek.as_ref().map(|(overlay, _)| &*overlay.panel)),
            (
                Credentials,
                self.cred_prompt
                    .as_ref()
                    .map(|(overlay, _)| &*overlay.panel),
            ),
            (
                Permission,
                self.permission
                    .as_ref()
                    .map(|(overlay, _, _)| &*overlay.panel),
            ),
        ];
        self.window
            .contentView()?
            .subviews()
            .to_vec()
            .into_iter()
            .rev()
            .find_map(|view| {
                overlays.iter().find_map(|&(kind, overlay)| {
                    overlay
                        .filter(|overlay| std::ptr::eq(*overlay, &*view))
                        .map(|_| kind)
                })
            })
    }

    fn activate_popup_default(&mut self) -> bool {
        match self.top_keyboard_overlay() {
            Some(KeyboardOverlay::Peek) => {
                if self
                    .peek
                    .as_ref()
                    .is_some_and(|(peek, _)| self.focus_is_in(&peek.web_view))
                {
                    return false;
                }
                self.close_peek(true);
            }
            Some(KeyboardOverlay::Credentials) => {
                let accept = self
                    .cred_prompt
                    .as_ref()
                    .is_some_and(|(prompt, _)| self.focus_is_in(&prompt.primary));
                self.answer_credentials(accept);
            }
            Some(KeyboardOverlay::Permission) => {
                if self
                    .permission
                    .as_ref()
                    .is_some_and(|(prompt, _, _)| self.focus_is_in(&prompt.primary))
                {
                    self.answer_permission(true);
                } else {
                    self.cancel_permission();
                }
            }
            _ => return false,
        }
        true
    }

    fn dismiss_with_escape(&mut self) -> bool {
        if let Some(overlay) = self.top_keyboard_overlay() {
            match overlay {
                KeyboardOverlay::QuickOpen => self.close_quick_open(),
                KeyboardOverlay::Switcher => self.close_switcher(false),
                KeyboardOverlay::Workspaces => {
                    // The focused overlay can first dismiss its inline delete confirmation.
                    if self
                        .workspace_ui
                        .overlay
                        .as_ref()
                        .is_some_and(|overlay| overlay.ready && self.focus_is_in(&overlay.view))
                    {
                        return false;
                    }
                    self.close_workspaces();
                }
                KeyboardOverlay::CommandBar => self.close_command_bar(),
                KeyboardOverlay::Find => self.close_find_bar(),
                KeyboardOverlay::Peek => self.close_peek(false),
                KeyboardOverlay::Credentials => self.answer_credentials(false),
                KeyboardOverlay::Permission => self.cancel_permission(),
            }
        } else if self
            .group_editor
            .as_ref()
            .is_some_and(|editor| editor.popover.isShown())
        {
            if let Some(editor) = self.group_editor.take() {
                editor.popover.close();
            }
            self.focus_page();
        } else if self.t3_menu_is_shown() {
            self.close_t3_menu();
            self.focus_page();
        } else if self.usage_tip.is_some() {
            self.usage_tip_pinned = false;
            self.hide_usage_tip();
        } else if self.inspector.picking.is_some() {
            self.reset_inspector_capture("Pick an element on the page.");
            self.render_inspector();
        } else if self.side_open {
            // These bundled pages handle their own nested menus/editors before closing the drawer.
            if matches!(
                self.side_kind,
                SideKind::Inspector | SideKind::Changes | SideKind::ReviewPreview | SideKind::Terminal | SideKind::Files | SideKind::Code
            ) && self
                .side_webview()
                .is_some_and(|view| self.focus_is_in(view))
            {
                return false;
            }
            self.set_side_panel(None);
        } else {
            return false;
        }
        true
    }
}

fn first_key_view(root: &NSView) -> Option<Retained<NSView>> {
    root.subviews().to_vec().into_iter().find_map(|view| {
        if view.isHiddenOrHasHiddenAncestor() {
            None
        } else if view.canBecomeKeyView() {
            Some(view)
        } else {
            first_key_view(&view)
        }
    })
}

/// The bundled drawer documents already handle Escape for their nested controls.
/// Let those handlers run, then use the drawer's existing Close action when nothing owns the key.
fn install_drawer_escape(view: &WKWebView, nested_selector: &str) {
    let selector = serde_json::to_string(nested_selector).expect("drawer selector");
    webview::run_js_void(
        view,
        &format!(
            r#"
        (() => {{
            if (window.veloxDrawerEscapeInstalled) return;
            window.veloxDrawerEscapeInstalled = true;
            const nested = new WeakSet();
            window.addEventListener('keydown', (event) => {{
                if (event.key === 'Escape' && document.querySelector({selector})) nested.add(event);
            }}, true);
            window.addEventListener('keydown', (event) => {{
                if (event.key === 'Escape' && !event.repeat && !event.isComposing
                        && !event.defaultPrevented && !nested.has(event)) {{
                    event.preventDefault();
                    document.getElementById('close')?.click();
                }}
            }});
        }})();
    "#
        ),
    );
}
