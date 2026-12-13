struct T3Panel {
    panel: crate::dock::AppPanel,
    _navigation: Retained<crate::t3_panel::T3NavigationDelegate>,
    store_id: String,
}

struct InspectorPanel {
    panel: crate::dock::AppPanel,
    _delegate: Retained<crate::inspector::InspectorDelegate>,
    ready: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct InspectorSource {
    tab_id: String,
    url: String,
    web_view: usize,
    document_generation: u64,
}

struct InspectorPick {
    source: InspectorSource,
    capture: crate::inspector::Capture,
}

struct InspectorT3Target {
    id: String,
    space: String,
    target: ReviewTarget,
}

#[derive(Default)]
struct InspectorSession {
    panel: Option<InspectorPanel>,
    generation: u64,
    point_edit: bool,
    picking: Option<Retained<crate::inspector::FramePicker>>,
    capture: Option<InspectorPick>,
    active_t3: Option<InspectorT3Target>,
    viewport: (Option<f64>, Option<f64>),
    status: &'static str,
}

fn resolve_t3_pin(
    storage: &BrowserStorage,
    space: &str,
    id: i64,
) -> Result<(velox_core::storage::T3Pin, velox_core::t3::ThreadLink), String> {
    let pin = (space != "private")
        .then(|| storage.t3_pins(space))
        .transpose()?
        .and_then(|pins| pins.into_iter().find(|pin| pin.id == id))
        .ok_or("This T3 thread is no longer pinned in this space.")?;
    let link = storage.t3_link(&pin.url)?;
    Ok((pin, link))
}

// Keep navigation conditional on a successful clipboard write.
fn copy_then_open_t3<T>(
    text: &str,
    copy: impl FnOnce(&str) -> bool,
    open: impl FnOnce() -> T,
) -> Option<T> {
    copy(text).then(open)
}

impl BrowserController {
    fn t3_pins(&self) -> Vec<velox_core::storage::T3Pin> {
        if self.config.current_space == "private" {
            return Vec::new();
        }
        self.storage
            .t3_pins(&self.config.current_space)
            .unwrap_or_default()
    }

    fn visible_chat_url(&self) -> Option<url::Url> {
        if self.continuity.chat.is_none() || self.config.current_space == "private" {
            return None;
        }
        let raw = unsafe { self.t3_panel.as_ref()?.panel.web_view.URL() }?.absoluteString()?;
        url::Url::parse(&raw.to_string()).ok()
    }

    fn current_chat_pin(&self) -> Option<i64> {
        let url = self.visible_chat_url()?;
        self.t3_pins()
            .into_iter()
            .find(|pin| {
                self.storage
                    .t3_link(&pin.url)
                    .is_ok_and(|link| link.web_url() == url)
            })
            .map(|pin| pin.id)
    }

    // Follow navigation within the T3 single-page app as well as native dock actions.
    fn sync_chat_pin(&mut self) {
        if self.continuity.chat.is_none() || self.config.current_space == "private" {
            return;
        }
        let pin = self.current_chat_pin();
        let kind = pin.map_or(SideKind::T3Launcher, SideKind::T3);
        if let Some(panel) = self.t3_panel.as_ref() {
            panel.panel.set_pin_state(pin.is_some(), &self.palette);
            let name = self
                .t3_header_thread()
                .map(|t| t.title.clone())
                .or_else(|| {
                    self.t3_pins()
                        .into_iter()
                        .find(|p| Some(p.id) == pin)
                        .map(|p| p.name())
                });
            panel.panel.set_title(name.as_deref().unwrap_or("T3 Code"));
        }
        let changed = self.continuity.chat != Some(kind);
        self.continuity.chat = Some(kind);
        if matches!(self.side_kind, SideKind::T3(_) | SideKind::T3Launcher) {
            self.side_kind = kind;
        }
        if changed || pin.is_some() {
            self.layout_dock();
            self.remember_layout();
        }
        self.render_t3_menu();
    }

    fn refresh_chat_pins(&mut self) {
        self.sync_chat_pin();
        self.layout_dock();
        self.update_t3_dock_context_menu();
        self.render_t3_menu();
        self.render_inspector();
        self.push_page_states();
        self.persist_session();
    }

    fn unpin_t3(&mut self, id: i64) {
        if self.config.current_space == "private" {
            return;
        }
        match self.storage.unpin_t3_thread(&self.config.current_space, id) {
            Ok(true) => {
                self.t3_launcher.cached.retain(|(key, _)| *key != id);
                if let Some(layout) = self.continuity.layouts.get_mut(&self.config.current_space) {
                    if layout.pin == Some(id) {
                        layout.pin = None;
                    }
                }
                self.refresh_chat_pins();
                self.show_toast("Removed from dock");
            }
            Ok(false) => self.render_t3_menu(),
            Err(_) => self.show_toast("Could not unpin the T3 chat"),
        }
    }

    // Keep at most three inactive chats in this workspace. Never copy editor contents.
    fn park_pinned_chat(&mut self, next: &url::Url) {
        let Some(id) = self.current_chat_pin() else {
            return;
        };
        if self.visible_chat_url().as_ref() == Some(next) {
            return;
        }
        if let Some(panel) = self.t3_panel.take() {
            self.t3_launcher.cached.retain(|(key, _)| *key != id);
            self.t3_launcher.cached.push((id, panel));
            if self.t3_launcher.cached.len() > 3 {
                self.t3_launcher.cached.remove(0);
            }
        }
    }

    fn prepare_t3(&mut self, id: i64) -> Result<Retained<NSURLRequest>, String> {
        if self
            .ipc_screenshot
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err("A window capture is in progress. Try again when it finishes.".into());
        }
        let (pin, link) = resolve_t3_pin(&self.storage, &self.config.current_space, id)?;
        let request =
            crate::t3_panel::request(&link.web_url()).ok_or("Could not open the T3 link.")?;
        let store_id = self
            .storage
            .t3_store_identifier(&link, &uuid::Uuid::new_v4().to_string())?;
        let target = link.web_url();
        // Take the destination first so returning to the oldest chat never evicts it.
        let cached = self
            .t3_launcher
            .cached
            .iter()
            .position(|(key, _)| *key == id)
            .map(|index| self.t3_launcher.cached.remove(index).1);
        self.park_pinned_chat(&target);
        if let Some(cached) = cached {
            if cached.store_id == store_id
                && unsafe { cached.panel.web_view.URL() }
                    .and_then(|u| u.absoluteString())
                    .is_some_and(|s| s.to_string() == target.as_str())
            {
                self.t3_panel = Some(cached);
            }
        }
        if self
            .t3_panel
            .as_ref()
            .is_none_or(|panel| panel.store_id != store_id)
        {
            let uuid = objc2_foundation::NSUUID::initWithUUIDString(
                objc2_foundation::NSUUID::alloc(),
                &NSString::from_str(&store_id),
            )
            .ok_or("Could not open the T3 data store.")?;
            let store = unsafe {
                objc2_web_kit::WKWebsiteDataStore::dataStoreForIdentifier(&uuid, self.mtm)
            };
            let (view, navigation) =
                crate::t3_panel::build(self.mtm, link.url.origin().ascii_serialization(), &store);
            let panel = crate::dock::AppPanel::t3(
                self.mtm,
                &pin.name(),
                view,
                120.0,
                &self.palette,
                &*self.action_target,
            );
            self.t3_panel = Some(T3Panel {
                panel,
                _navigation: navigation,
                store_id,
            });
        }
        if let Some(t3) = &self.t3_panel {
            t3.panel.set_title(&pin.name());
            t3.panel.set_pin_state(true, &self.palette);
        }
        self.refresh_t3_branch();
        self.refresh_project();
        Ok(request)
    }

    fn open_t3_request(&mut self, id: i64, request: &NSURLRequest) -> bool {
        let kind = SideKind::T3(id);
        if self.side_open && self.side_kind == kind {
            self.mount_side_content(kind, false);
        } else {
            self.set_side_panel(Some(kind));
        }
        let Some(t3) = self.t3_panel.as_ref() else {
            return false;
        };
        if unsafe { t3.panel.web_view.URL() }.is_some_and(|url| Some(url) == request.URL()) {
            self.focus_side_panel();
            self.sync_chat_pin();
            self.mark_displayed_agent_read();
            return true;
        }
        unsafe { t3.panel.web_view.loadRequest(request) }.is_some()
    }

    fn open_t3_pin(&mut self, id: i64) {
        if self.continuity.chat == Some(SideKind::T3(id))
            && resolve_t3_pin(&self.storage, &self.config.current_space, id).is_ok_and(
                |(_, link)| {
                    self.t3_panel
                        .as_ref()
                        .and_then(|p| unsafe { p.panel.web_view.URL() })
                        .and_then(|url| url.absoluteString())
                        .is_some_and(|s| s.to_string() == link.web_url().as_str())
                },
            )
        {
            self.return_chat();
            return;
        }
        match self.prepare_t3(id) {
            Ok(request) => {
                self.open_t3_request(id, &request);
            }
            Err(error) => self.show_toast(&error),
        }
    }

    fn open_inspector(&mut self) {
        if self.side_open && self.side_kind == SideKind::Inspector {
            self.render_inspector();
            return;
        }
        self.inspector.active_t3 = match self.selected_review_chat() {
            Some(target @ ReviewTarget::Launcher { .. })
                if self.review_target_url(&target).is_ok() =>
            {
                Some(InspectorT3Target {
                    id: format!("active-{}", uuid::Uuid::new_v4()),
                    space: self.config.current_space.clone(),
                    target,
                })
            }
            _ => None,
        };
        if self.inspector.panel.is_none() {
            let (view, delegate) = crate::inspector::panel(self.mtm);
            let panel = crate::dock::AppPanel::headerless(self.mtm, view, 120.0);
            self.inspector.panel = Some(InspectorPanel {
                panel,
                _delegate: delegate,
                ready: false,
            });
        }
        self.reset_inspector_capture("Pick an element on the page.");
        self.set_side_panel(Some(SideKind::Inspector));
        self.render_inspector();
    }

    fn inspector_is_open(&self) -> bool {
        self.side_open && self.side_kind == SideKind::Inspector
    }

    fn active_inspector_t3(&self) -> Option<(&InspectorT3Target, url::Url)> {
        let active = self.inspector.active_t3.as_ref()?;
        if active.space != self.config.current_space {
            return None;
        }
        let url = self.review_target_url(&active.target).ok()?;
        Some((active, url))
    }

    fn displayed_inspector_webview(&self) -> Option<Retained<WKWebView>> {
        let view = self.active_webview()?;
        let host = unsafe { view.superview() }?;
        (std::ptr::eq(&*host, &*self.web_viewport) && !view.isHiddenOrHasHiddenAncestor())
            .then_some(view)
    }

    fn inspector_source(&self, view: &WKWebView) -> Option<InspectorSource> {
        let tab = self.tabs.get(self.active_tab_idx()?)?;
        if unsafe { view.isLoading() } {
            return None;
        }
        let url = unsafe { view.URL() }?.absoluteString()?.to_string();
        if !url::Url::parse(&url).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
            return None;
        }
        Some(InspectorSource {
            tab_id: tab.id.clone(),
            url,
            web_view: std::ptr::from_ref(view) as usize,
            document_generation: tab.delegate.as_ref()?.document_generation(),
        })
    }

    fn render_inspector(&self) {
        let Some(inspector) = self
            .inspector
            .panel
            .as_ref()
            .filter(|p| p.ready && self.inspector_is_open())
        else {
            return;
        };
        let view = self.displayed_inspector_webview();
        let source = view.as_deref().and_then(|view| self.inspector_source(view));
        let page_url = source
            .as_ref()
            .and_then(|source| url::Url::parse(&source.url).ok());
        let security = source
            .as_ref()
            .zip(page_url.as_ref())
            .zip(view.as_ref())
            .and_then(|((source, url), view)| {
                let delegate = self.tabs.get(self.active_tab_idx()?)?.delegate.as_ref()?;
                let headers = delegate.main_frame_headers(&source.url);
                Some(crate::inspector::Security::from_webkit(
                    url.scheme(),
                    unsafe { view.hasOnlySecureContent() },
                    headers.as_ref(),
                ))
            });
        let viewport = view.as_ref().and_then(|view| {
            crate::inspector::Size::from_webview(
                view.bounds().size,
                view.visibleRect().size,
                unsafe { view.pageZoom() },
            )
        });
        let capture = self
            .inspector
            .capture
            .as_ref()
            .filter(|captured| source.as_ref() == Some(&captured.source))
            .map(|captured| &captured.capture);
        let active = self.active_inspector_t3().map(|(active, _)| active);
        let pins = active
            .into_iter()
            .map(|active| crate::inspector::Pin {
                id: active.id.clone(),
                name: active.target.name().into(),
            })
            .chain(self.t3_pins().into_iter().map(|pin| crate::inspector::Pin {
                id: pin.id.to_string(),
                name: pin.name(),
            }))
            .collect();
        crate::inspector::render(
            &inspector.panel.web_view,
            &crate::inspector::State {
                pins,
                selected_pin_id: active.map(|active| active.id.as_str()),
                capture,
                picking: self.inspector.picking.is_some(),
                security,
                viewport,
                page_url: page_url.as_ref(),
                theme: if self.palette.is_dark {
                    "dark"
                } else {
                    "light"
                },
                opaque: !self.config.appearance.liquid_glass,
                status: self.inspector.status,
                doc: source.as_ref().map(|source| {
                    format!(
                        "{}:{:x}:{}",
                        source.tab_id, source.web_view, source.document_generation
                    )
                }),
                page: page_url.as_ref().map(crate::inspector::page_path),
            },
        );
    }

    fn reset_inspector_capture(&mut self, status: &'static str) {
        self.inspector.generation = self.inspector.generation.wrapping_add(1);
        if let Some(picker) = self.inspector.picking.take() {
            picker.cancel();
        }
        self.inspector.point_edit=false;
        self.inspector.capture = None;
        self.inspector.status = status;
    }

    fn resize_inspector_page(&self, view: &WKWebView, available: CGRect) {
        let (width, height) = if self.inspector_is_open() {
            self.inspector.viewport
        } else {
            (None, None)
        };
        let zoom = unsafe { view.pageZoom() }.max(0.1);
        let width = width
            .map(|w| (w * zoom).min(available.size.width))
            .unwrap_or(available.size.width);
        let height = height
            .map(|h| (h * zoom).min(available.size.height))
            .unwrap_or(available.size.height);
        let x = (available.size.width - width) / 2.0;
        let y = available.size.height - height;
        view.setFrame(CGRect::new(CGPoint::new(x, y), CGSize::new(width, height)));
    }

    fn set_inspector_viewport(&mut self, width: Option<f64>, height: Option<f64>) {
        if ![width, height]
            .into_iter()
            .flatten()
            .all(|n| n.is_finite() && (0.0..=8192.0).contains(&n))
        {
            return;
        }
        let width = width
            .filter(|value| *value > 0.0)
            .map(|value| value.max(100.0));
        let height = height
            .filter(|value| *value > 0.0)
            .map(|value| value.max(100.0));
        if self.inspector.viewport == (width, height) {
            self.render_inspector();
            return;
        }
        self.inspector.viewport = (width, height);
        self.reset_inspector_capture(
            "Viewport updated. Pick an element to capture it at this size.",
        );
        self.layout_all();
    }

    fn current_inspector_source(&self) -> Option<(InspectorSource, Retained<WKWebView>)> {
        let view = self.displayed_inspector_webview()?;
        Some((self.inspector_source(&view)?, view))
    }

    fn pick_inspector_element(&mut self) {
        let Some((source, view)) = self.current_inspector_source() else {
            self.inspector.status = "Open a loaded web page to pick an element.";
            self.render_inspector();
            return;
        };
        if self.inspector.picking.is_some() {
            return;
        }
        let Some(picker) = self
            .active_tab_idx()
            .and_then(|index| self.tabs[index].delegate.as_ref())
            .and_then(|delegate| delegate.inspector_picker())
            .map(|picker| picker.retain())
        else {
            return;
        };
        self.reset_inspector_capture("Select an element on the page. Press Escape to cancel.");
        let generation = self.inspector.generation;
        self.inspector.picking = Some(picker.clone());
        let _ = self.window.makeFirstResponder(Some(&view));
        self.render_inspector();
        picker.pick(move |capture| {
            with_controller(|c| {
                if !c.inspector_is_open() || c.inspector.generation != generation {
                    return;
                }
                c.inspector.picking = None;
                if !c
                    .current_inspector_source()
                    .is_some_and(|(current, _)| current == source)
                {
                    c.inspector.status = "The page changed. Pick an element again.";
                } else if let Some(capture) = capture {
                    if std::mem::take(&mut c.inspector.point_edit) {
                        let evidence = capture.handoff();
                        c.inspector.capture = Some(InspectorPick {source:source.clone(),capture});
                        c.render_inspector();
                        c.open_handoff(vec![("dom".into(),evidence)]);
                        return;
                    }
                    c.inspector.capture = Some(InspectorPick {
                        source: source.clone(),
                        capture,
                    });
                    c.inspector.status = "Review the capture, then choose a T3 thread.";
                } else {
                    c.inspector.status = "No element was captured.";
                }
                c.render_inspector();
            });
        });
    }

    fn inspector_devtools(&mut self, id: u32, op: &str, args: &serde_json::Value) {
        let Some(panel) = self.inspector.panel.as_ref() else {
            return;
        };
        let panel_view = panel.panel.web_view.clone();
        let Some((source, view)) = self.current_inspector_source() else {
            crate::inspector::devtools_reply(
                &panel_view,
                id,
                &Err("Open a loaded web page to inspect it.".into()),
            );
            return;
        };
        let capture = op == "capture";
        crate::inspector::devtools(&view, self.mtm, op, args, move |result| {
            if capture {
                if let Some(captured) = result
                    .as_ref()
                    .ok()
                    .and_then(|raw| crate::inspector::capture_from_devtools(raw))
                {
                    with_controller(|c| c.store_devtools_capture(source, captured));
                }
            }
            crate::inspector::devtools_reply(&panel_view, id, &result);
        });
    }

    fn store_devtools_capture(
        &mut self,
        source: InspectorSource,
        capture: crate::inspector::Capture,
    ) {
        if !self.inspector_is_open()
            || self.inspector.picking.is_some()
            || !self
                .current_inspector_source()
                .is_some_and(|(current, _)| current == source)
        {
            return;
        }
        self.inspector.capture = Some(InspectorPick { source, capture });
        self.inspector.status = "Element selected. Add context, then choose a T3 thread.";
        self.render_inspector();
    }

    fn copy_inspector_to_t3(&mut self, id: &str, context: Option<&str>) {
        let current = self.current_inspector_source().map(|(source, _)| source);
        let composed = context.and_then(crate::inspector::agent_context);
        if let Some(handoff) = composed {
            if current.is_none() {
                self.render_inspector();
                self.show_toast("Open a loaded web page first.");
                return;
            }
            self.send_inspector_handoff(id, &handoff);
            return;
        }
        let Some(pick) = self
            .inspector
            .capture
            .as_ref()
            .filter(|pick| current.as_ref() == Some(&pick.source))
        else {
            self.reset_inspector_capture("Pick an element on the current page first.");
            self.render_inspector();
            return;
        };
        let handoff = pick.capture.handoff();
        self.send_inspector_handoff(id, &handoff);
    }

    fn send_inspector_handoff(&mut self, id: &str, handoff: &str) {
        let opened = if let Ok(id) = id.parse() {
            let request = match self.prepare_t3(id) {
                Ok(request) => request,
                Err(error) => {
                    self.render_inspector();
                    self.show_toast(&error);
                    return;
                }
            };
            copy_then_open_t3(handoff, copy_review_receipt, || {
                self.open_t3_request(id, &request)
            })
        } else if let Some((active, url)) = self
            .active_inspector_t3()
            .filter(|(active, _)| active.id == id)
        {
            if self
                .ipc_screenshot
                .load(std::sync::atomic::Ordering::Acquire)
            {
                self.render_inspector();
                self.show_toast("A window capture is in progress. Try again when it finishes.");
                return;
            }
            let target = active.target.clone();
            copy_then_open_t3(handoff, copy_review_receipt, || {
                self.open_review_t3(&target, &url).is_ok()
            })
        } else {
            self.render_inspector();
            self.show_toast("This T3 thread is no longer available.");
            return;
        };
        match opened {
            Some(true) => self.show_toast("Copied for T3. Paste it into the thread."),
            Some(false) => {
                self.render_inspector();
                self.show_toast("Copied for T3. Could not open the thread.");
            }
            None => {
                self.render_inspector();
                self.show_toast("Could not copy the Inspector context");
            }
        }
    }
}

pub fn on_inspector_message(view: &WKWebView, message: crate::inspector::Message) {
    use crate::inspector::Message;
    with_controller(|c| {
        let Some(panel) = c.inspector.panel.as_mut() else {
            return;
        };
        if !std::ptr::eq(view, &*panel.panel.web_view) {
            return;
        }
        if matches!(message, Message::Ready) {
            panel.ready = true;
            install_drawer_escape(view, "#menu:not([hidden]), #tree input:focus, #side .edit-inline:focus");
            c.render_inspector();
            return;
        }
        if !panel.ready || !c.inspector_is_open() {
            return;
        }
        match message {
            Message::Ready => {}
            Message::Pick => c.pick_inspector_element(),
            Message::ReviewPreview => c.open_review_preview(),
            Message::Cancel | Message::Clear => {
                c.reset_inspector_capture("Pick an element on the page.");
                c.render_inspector();
            }
            Message::Close => c.set_side_panel(None),
            Message::ResetViewport => c.set_inspector_viewport(None, None),
            Message::Viewport { width, height } => c.set_inspector_viewport(width, height),
            Message::Handoff { doc, sections } => {
                let current_doc = c.current_inspector_source().map(|(source, _)| {
                    format!("{}:{:x}:{}", source.tab_id, source.web_view, source.document_generation)
                });
                if current_doc.as_deref() == Some(&doc) {
                    c.open_handoff(sections);
                }
            }
            Message::CopyToT3 { pin_id, context } => {
                c.copy_inspector_to_t3(&pin_id, context.as_deref())
            }
            Message::Devtools { id, op, args } => c.inspector_devtools(id, &op, &args),
        }
    });
}

pub fn on_t3_load_failed(view: &WKWebView) {
    with_controller(|c| {
        if c.side_open
            && c.t3_panel
                .as_ref()
                .is_some_and(|p| std::ptr::eq(view, &*p.panel.web_view))
        {
            match c.side_kind {
                SideKind::T3(_) => c.show_toast("Could not load the pinned T3 thread"),
                SideKind::T3Launcher => {
                    c.t3_launcher.composer = None;
                    c.show_toast("Could not load T3 Code. Open it again from the dock.");
                }
                _ => {}
            }
        }
    });
}

pub fn on_inspector_navigation(tab_id: &str) {
    with_controller(|c| {
        if c.inspector_is_open() && c.active_tab_id.as_deref() == Some(tab_id) {
            c.reset_inspector_capture("Page changed. Pick an element when it loads.");
            c.render_inspector();
        }
    });
}

#[cfg(test)]
mod t3_inspector_tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn handoff_copies_before_opening_the_current_pin() {
        let storage = BrowserStorage::open_in_memory().unwrap();
        let other_url = "https://app.t3.codes/threads/env/other";
        let current_url = "https://app.t3.codes/threads/env/current";
        storage.pin_t3_thread("personal", other_url).unwrap();
        storage.pin_t3_thread("work", current_url).unwrap();
        let id = storage.t3_pins("work").unwrap()[0].id;
        assert!(resolve_t3_pin(&storage, "personal", id).is_err());
        assert!(resolve_t3_pin(&storage, "private", id).is_err());
        let (_, link) = resolve_t3_pin(&storage, "work", id).unwrap();
        let request = crate::t3_panel::request(&link.url).unwrap();
        let requested_url = request.URL().unwrap().absoluteString().unwrap().to_string();

        let message = format!(r#"{{"kind":"copy-to-t3","pinId":"{id}"}}"#);
        assert!(matches!(
            serde_json::from_str::<crate::inspector::Message>(&message).unwrap(),
            crate::inspector::Message::CopyToT3 { pin_id, .. } if pin_id.parse() == Ok(id)
        ));
        let capture = crate::inspector::Capture::from_picker(
            r#"{
            "tag":"button","selector":"button",
            "bounds":{"x":0,"y":0,"width":44,"height":24},
            "viewport":{"width":500,"height":500},
            "styles":{"display":"flex"}
        }"#,
        )
        .unwrap();
        let handoff = capture.handoff();
        let actions = RefCell::new(Vec::new());
        assert_eq!(
            copy_then_open_t3(
                &handoff,
                |text| {
                    assert!(text.contains(r#""selector": "button""#));
                    actions.borrow_mut().push("copy");
                    true
                },
                || {
                    assert_eq!(requested_url, current_url);
                    actions.borrow_mut().push("open");
                    true
                },
            ),
            Some(true)
        );
        assert_eq!(*actions.borrow(), ["copy", "open"]);
        assert_eq!(copy_then_open_t3(&handoff, |_| true, || false), Some(false));
        assert_eq!(
            copy_then_open_t3(
                &handoff,
                |_| false,
                || panic!("opened T3 after clipboard failure"),
            ),
            None::<bool>
        );
    }
}
