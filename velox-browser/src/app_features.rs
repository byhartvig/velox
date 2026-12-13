// Included into `app.rs` (same module): everyday browser features —
// downloads, find, permissions, dialogs, uploads, peek, reopen, print, zoom, PiP, mute,
// reader, zen mode, split view, pinned tabs, spaces, auto-archive, memory pressure.

pub enum JsDialogReply {
    Alert(block2::RcBlock<dyn Fn()>),
    Confirm(block2::RcBlock<dyn Fn(objc2::runtime::Bool)>),
    Prompt(block2::RcBlock<dyn Fn(*mut NSString)>),
}

pub struct ClosedTab {
    url: String,
    title: String,
    group_id: Option<String>,
    space_id: String,
    index: usize,
}

const READER_JS: &str = r#"(() => {
  const ID = 'velox-reader';
  const ex = document.getElementById(ID);
  if (ex) { ex.remove(); document.documentElement.style.overflow = ''; return 'off'; }
  const textLen = e => [...e.querySelectorAll('p')].reduce((s, p) => s + (p.innerText || '').length, 0);
  let best = null, score = 0;
  for (const c of document.querySelectorAll('article, main, [role=main], .post, .article, .entry-content, #content')) {
    const s = textLen(c); if (s > score) { score = s; best = c; }
  }
  if (!best || score < 500) {
    const m = new Map();
    document.querySelectorAll('p').forEach(p => { const a = p.parentElement; if (a) m.set(a, (m.get(a) || 0) + (p.innerText || '').length); });
    for (const [e, s] of m) if (s > score) { score = s; best = e; }
  }
  if (!best || score < 200) return 'none';
  const body = best.cloneNode(true);
  body.querySelectorAll('script,style,noscript,iframe,nav,aside,footer,form,button,input,svg,[aria-hidden=true],[class*=share],[class*=related],[class*=newsletter],[class*=promo],[class*=advert],[id*=ad-]').forEach(n => n.remove());
  body.querySelectorAll('*').forEach(n => { n.removeAttribute('style'); n.removeAttribute('class'); n.removeAttribute('id'); });
  const title = ((document.querySelector('h1') || {}).innerText || document.title || '').trim();
  const h = body.querySelector('h1'); if (h && h.innerText.trim() === title) h.remove();
  const words = (body.innerText || '').split(/\s+/).length;
  const w = document.createElement('div'); w.id = ID;
  w.innerHTML = `<style>
    #${ID}{position:fixed;inset:0;z-index:2147483647;overflow:auto;background:__BG__;color:__FG__;
      font:19px/1.75 -apple-system,BlinkMacSystemFont,"Inter",system-ui,sans-serif;-webkit-font-smoothing:antialiased}
    #${ID} .c{max-width:680px;margin:0 auto;padding:88px 28px 160px}
    #${ID} h1.t{font-size:36px;line-height:1.18;letter-spacing:-.022em;font-weight:650;margin:0 0 10px}
    #${ID} .m{color:__MUTED__;font-size:14px;margin:0 0 44px}
    #${ID} h2,#${ID} h3{line-height:1.3;letter-spacing:-.01em;margin:1.8em 0 .5em}
    #${ID} p{margin:0 0 1.15em}
    #${ID} img,#${ID} video,#${ID} figure{max-width:100%;height:auto;border-radius:12px;margin:1.2em 0}
    #${ID} figcaption{color:__MUTED__;font-size:14px}
    #${ID} a{color:__ACCENT__;text-decoration:none}
    #${ID} blockquote{margin:1.4em 0;padding:0 0 0 18px;border-left:2px solid __LINE__;color:__MUTED__}
    #${ID} pre,#${ID} code{font:14px/1.6 ui-monospace,SFMono-Regular,Menlo,monospace}
    #${ID} pre{overflow:auto;background:__LINE__;padding:16px;border-radius:10px}
  </style><div class="c"><h1 class="t"></h1><p class="m"></p></div>`;
  w.querySelector('.t').textContent = title;
  w.querySelector('.m').textContent = location.hostname.replace(/^www\./, '') + '  ·  ' + Math.max(1, Math.round(words / 230)) + ' min read';
  w.querySelector('.c').appendChild(body);
  document.body.appendChild(w);
  document.documentElement.style.overflow = 'hidden';
  const k = e => { if (e.key === 'Escape') { w.remove(); document.documentElement.style.overflow = ''; document.removeEventListener('keydown', k); } };
  document.addEventListener('keydown', k);
  return 'on';
})()"#;

const PIP_JS: &str = r#"(() => {
  const vids = [...document.querySelectorAll('video')];
  const v = vids.filter(v => v.readyState > 0).sort((a, b) => (b.clientWidth * b.clientHeight) - (a.clientWidth * a.clientHeight))[0] || vids[0];
  if (!v) return 'none';
  if (v.webkitSupportsPresentationMode && v.webkitSupportsPresentationMode('picture-in-picture')) {
    v.webkitSetPresentationMode(v.webkitPresentationMode === 'picture-in-picture' ? 'inline' : 'picture-in-picture');
    return 'ok';
  }
  if (document.pictureInPictureElement) { document.exitPictureInPicture(); return 'exit'; }
  if (v.requestPictureInPicture) { v.requestPictureInPicture(); return 'ok'; }
  return 'unsupported';
})()"#;

fn mute_js(muted: bool) -> String {
    format!(
        r#"(m => {{ window.__veloxMuted = m;
  document.querySelectorAll('video,audio').forEach(e => e.muted = m);
  if (!window.__veloxMuteObs) {{
    window.__veloxMuteObs = new MutationObserver(() => {{ if (window.__veloxMuted) document.querySelectorAll('video,audio').forEach(e => e.muted = true); }});
    window.__veloxMuteObs.observe(document.documentElement, {{ childList: true, subtree: true }});
  }} }})({muted})"#
    )
}

fn blocked_page_html(host: &str, accent: &str) -> String {
    format!(
        r#"<!doctype html><meta charset=utf-8><title>Blocked</title>
<style>html,body{{height:100%;margin:0}}body{{display:flex;align-items:center;justify-content:center;
font:15px/1.6 -apple-system,system-ui,sans-serif;background:#FAFAFA;color:#111113}}
@media (prefers-color-scheme:dark){{body{{background:#111113;color:#F4F4F6}}}}
.c{{text-align:center;max-width:420px}}h1{{font-size:22px;font-weight:600;margin:0 0 6px;letter-spacing:-.01em}}
p{{color:#8E8E96;margin:0}}b{{color:{accent};font-weight:500}}</style>
<div class=c><h1>Stay focused</h1><p><b>{host}</b> is blocked while Focus mode is on.</p></div>"#
    )
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Menus run a nested event loop, so they must pop up *outside* the controller borrow,
/// otherwise the picked item's action couldn't reach the controller.
fn pop_menu_under(menu: &NSMenu, button: &NSButton) {
    let h = button.bounds().size.height;
    let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, CGPoint::new(0.0, h + 6.0), Some(button));
}

pub fn pop_downloads_menu() {
    if let Some((m, b)) = with_controller(|c| (c.build_downloads_menu(), c.btn_downloads.clone())) {
        pop_menu_under(&m, &b);
    }
}

// ---- Entry points called from WebKit / download delegates ----------------------------------

pub fn on_downloads_changed() {
    with_controller(|c| c.refresh_downloads_button());
}

pub fn open_background_tab(source_tab_id: &str, url: &str) {
    with_controller(|c| {
        c.open_related_tab(source_tab_id,url,false);
    });
}

pub fn open_peek(url: &str) {
    let url = url.to_string();
    // Defer: we're inside WebKit's policy callback
    DispatchQueue::main().exec_async(move || {
        with_controller(|c| c.show_peek(&url));
    });
}

pub fn is_blocked_site(url: &str) -> bool {
    with_controller(|c| {
        if !c.config.focus_mods.master_enabled || c.config.focus_mods.blocked_sites.is_empty() {
            return false;
        }
        let host = host_of(url).trim_start_matches("www.").to_string();
        c.config.focus_mods.blocked_sites.iter().any(|b| {
            let b = b.trim().trim_start_matches("www.");
            !b.is_empty() && (host == b || host.ends_with(&format!(".{b}")))
        })
    })
    .unwrap_or(false)
}

pub fn show_blocked_page(web_view: &WKWebView, url: &str) {
    let host = host_of(url).trim_start_matches("www.").to_string();
    let accent = with_controller(|c| c.config.appearance.accent_hex.clone()).unwrap_or_else(|| "#0066FF".into());
    let html = blocked_page_html(&host, &accent);
    unsafe {
        let _ = web_view.loadHTMLString_baseURL(&NSString::from_str(&html), None);
    }
}

pub fn request_permission(host: String, what: String, handler: block2::RcBlock<dyn Fn(objc2_web_kit::WKPermissionDecision)>) {
    let handler2 = handler.clone();
    let handled = with_controller(move |c| c.ask_permission(host, what, handler2)).is_some();
    if !handled {
        handler.call((objc2_web_kit::WKPermissionDecision::Deny,));
    }
}

pub fn run_open_panel(multiple: bool, dirs: bool, handler: block2::RcBlock<dyn Fn(*mut objc2_foundation::NSArray<NSURL>)>) {
    let Some(window) = with_controller(|c| c.window.clone()) else {
        handler.call((std::ptr::null_mut(),));
        return;
    };
    begin_open_panel(&window, multiple, dirs, handler);
}

fn begin_open_panel(
    window: &NSWindow,
    multiple: bool,
    dirs: bool,
    handler: block2::RcBlock<dyn Fn(*mut objc2_foundation::NSArray<NSURL>)>,
) {
    let mtm = MainThreadMarker::new().expect("main");
    let panel = objc2_app_kit::NSOpenPanel::openPanel(mtm);
    panel.setAllowsMultipleSelection(multiple);
    panel.setCanChooseDirectories(dirs);
    panel.setCanChooseFiles(true);
    let p2 = panel.clone();
    let done = block2::RcBlock::new(move |resp: objc2_app_kit::NSModalResponse| {
        if resp == objc2_app_kit::NSModalResponseOK {
            let urls = p2.URLs();
            handler.call((Retained::as_ptr(&urls) as *mut _,));
        } else {
            handler.call((std::ptr::null_mut(),));
        }
    });
    panel.beginSheetModalForWindow_completionHandler(window, &done);
}

pub fn js_dialog(host: String, message: String, default_text: Option<String>, reply: JsDialogReply) {
    let Some((window, palette)) = with_controller(|c| (c.window.clone(), ThemePalette::from_config(&c.config.appearance))) else { return };
    let mut dialog = crate::dialog::Dialog::new(if host.is_empty() { "This page says" } else { &host }).body(&message).primary("OK");
    if matches!(reply, JsDialogReply::Alert(_)) {
        dialog = dialog.cancel(None);
    }
    if let Some(d) = default_text.as_deref() {
        dialog = dialog.input(d, "");
    }
    // WebKit needs exactly one answer; the dialog guarantees one callback.
    dialog.show(&window, &palette, move |response| {
        let ok = matches!(response, crate::dialog::Response::Primary(_));
        match &reply {
            JsDialogReply::Alert(h) => h.call(()),
            JsDialogReply::Confirm(h) => h.call((objc2::runtime::Bool::new(ok),)),
            JsDialogReply::Prompt(h) => match response {
                crate::dialog::Response::Primary(text) => {
                    let v = NSString::from_str(&text);
                    h.call((Retained::as_ptr(&v) as *mut NSString,));
                }
                _ => h.call((std::ptr::null_mut(),)),
            },
        }
    });
}

impl BrowserController {
    // ---- Downloads --------------------------------------------------------------------------

    fn refresh_downloads_button(&mut self) {
        let (active, fraction) = crate::downloads::progress();
        let any = crate::downloads::has_any();
        self.btn_downloads.setHidden(!any);
        if active > 0 {
            self.download_ring.setHidden(false);
            self.download_ring.setDoubleValue(fraction * 100.0);
            self.btn_downloads.setImage(None);
            self.btn_downloads.setToolTip(Some(&NSString::from_str(&format!("Downloading {} file{} — {:.0}%", active, if active == 1 { "" } else { "s" }, fraction * 100.0))));
        } else {
            self.download_ring.setHidden(true);
            self.btn_downloads.setImage(icons::icon("arrow-down-to-line", 16.0).as_deref());
            self.btn_downloads.setToolTip(Some(&NSString::from_str("Downloads")));
        }
        self.btn_downloads.setContentTintColor(Some(&self.palette.text_secondary));
        self.layout_right_buttons();
    }

    fn build_downloads_menu(&self) -> Retained<NSMenu> {
        let mtm = self.mtm;
        let target: &objc2::runtime::AnyObject = &self.action_target;
        let menu = NSMenu::new(mtm);
        for (i, name, finished, failed) in crate::downloads::list() {
            let label = if failed {
                if crate::downloads::retry(i).is_some() {format!("Retry {name}")} else {format!("{name} — failed")}
            } else if !finished {
                format!("{name} — downloading")
            } else {
                name
            };
            let icon = if failed { "circle-alert" } else if finished { "file" } else { "loader" };
            menu.addItem(&context_item(mtm, &label, Some(icon), sel!(onRevealDownload:), i as isize, target));
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&context_item(mtm, "Open Downloads folder", Some("folder-open"), sel!(onRevealDownload:), -1, target));
        menu.addItem(&context_item(mtm, "Clear list", Some("x"), sel!(onRevealDownload:), -2, target));
        menu
    }

    fn reveal_download(&mut self, tag: isize) {
        match tag {
            -2 => {
                crate::downloads::clear_finished();
                self.refresh_downloads_button();
            }
            -1 => {
                let dir = crate::downloads::downloads_dir();
                let url = NSURL::fileURLWithPath(&NSString::from_str(&dir.to_string_lossy()));
                let _ = objc2_app_kit::NSWorkspace::sharedWorkspace().openURL(&url);
            }
            i => {
                if let Some(source) = crate::downloads::retry(i as usize) {
                    if let (Some(view),Some(url)) = (self.active_webview(),NSURL::URLWithString(&NSString::from_str(&source))) {
                        let req = NSURLRequest::requestWithURL(&url);
                        let persistent = unsafe {view.configuration().websiteDataStore().isPersistent()};
                        let block = block2::RcBlock::new(move |d: std::ptr::NonNull<objc2_web_kit::WKDownload>| {
                            crate::downloads::track(MainThreadMarker::new().expect("main"),unsafe {d.as_ref()},persistent);
                        });
                        unsafe {view.startDownloadUsingRequest_completionHandler(&req,&block)};
                    }
                    return;
                }
                if let Some(path) = crate::downloads::path_of(i as usize).filter(|p| p.exists()) {
                    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
                    let arr = objc2_foundation::NSArray::from_retained_slice(&[url]);
                    objc2_app_kit::NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&arr);
                }
            }
        }
    }

    // ---- Find in page -------------------------------------------------------------------------

    fn open_find_bar(&mut self) {
        if let Some(fb) = self.find_bar.as_ref() {
            if let Some(w) = fb.field.window() {
                let _ = w.makeFirstResponder(Some(&fb.field));
            }
            return;
        }
        let Some(root) = self.window.contentView() else { return };
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let delegate = objc2::runtime::ProtocolObject::from_ref(&*target);
        self.find_bar = Some(crate::overlays::FindBar::open(self.mtm, &root, self.web_viewport.frame(), &self.palette, &target, delegate));
    }

    fn find(&mut self, backwards: bool) {
        let Some(q) = self.find_bar.as_ref().map(|f| f.query()) else {
            self.open_find_bar();
            return;
        };
        let Some(wv) = self.active_webview() else { return };
        if q.is_empty() {
            if let Some(f) = self.find_bar.as_ref() {
                f.set_found(None);
            }
            return;
        }
        unsafe {
            let cfg = objc2_web_kit::WKFindConfiguration::new(self.mtm);
            cfg.setBackwards(backwards);
            cfg.setWraps(true);
            cfg.setCaseSensitive(false);
            let block = block2::RcBlock::new(|result: std::ptr::NonNull<objc2_web_kit::WKFindResult>| {
                let found = result.as_ref().matchFound();
                with_controller(|c| {
                    if let Some(f) = c.find_bar.as_ref() {
                        f.set_found(Some(found));
                    }
                });
            });
            wv.findString_withConfiguration_completionHandler(&NSString::from_str(&q), Some(&cfg), &block);
        }
    }

    fn close_find_bar(&mut self) {
        if let Some(fb) = self.find_bar.take() {
            fb.dismiss();
            if let Some(wv) = self.active_webview() {
                let _ = self.window.makeFirstResponder(Some(&wv));
            }
        }
    }

    // ---- Permissions ----------------------------------------------------------------------------

    fn ask_permission(&mut self, host: String, what: String, handler: block2::RcBlock<dyn Fn(objc2_web_kit::WKPermissionDecision)>) {
        let key = format!("{host}|{what}");
        if let Some(&allowed) = self.config.privacy.site_permissions.get(&key) {
            handler.call((if allowed {
                objc2_web_kit::WKPermissionDecision::Grant
            } else {
                objc2_web_kit::WKPermissionDecision::Deny
            },));
            return;
        }
        if let Some((prompt, _, old)) = self.permission.take() {
            prompt.dismiss();
            old.call((objc2_web_kit::WKPermissionDecision::Deny,));
        }
        let Some(root) = self.window.contentView() else { return };
        let icon = if what.contains("camera") { "video" } else { "mic" };
        let msg = format!("{} wants to use your {}", host.trim_start_matches("www."), what);
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let prompt = crate::overlays::PermissionPrompt::open(self.mtm, &root, self.web_viewport.frame(), &msg, icon, &self.palette, &target);
        if self.workspace_ui.open.is_none() && self.command_bar.is_none() && self.switcher.is_none() && self.peek.is_none() {
            let _ = self.window.makeFirstResponder(Some(&prompt.cancel));
        }
        self.permission = Some((prompt, key, handler));
    }

    fn cancel_permission(&mut self) {
        if let Some((prompt, _, handler)) = self.permission.take() {
            if self.focus_is_in(&prompt.panel) {
                self.focus_page();
            }
            prompt.dismiss();
            handler.call((objc2_web_kit::WKPermissionDecision::Deny,));
        }
    }

    fn answer_permission(&mut self, allow: bool) {
        if let Some((prompt, key, handler)) = self.permission.take() {
            if self.focus_is_in(&prompt.panel) {
                self.focus_page();
            }
            prompt.dismiss();
            self.config.privacy.site_permissions.insert(key, allow);
            let _ = self.config.save(&velox_core::config_path());
            handler.call((if allow {
                objc2_web_kit::WKPermissionDecision::Grant
            } else {
                objc2_web_kit::WKPermissionDecision::Deny
            },));
        }
    }

    // ---- Peek -----------------------------------------------------------------------------------

    fn show_peek(&mut self, url: &str) {
        self.hide_tab_preview();
        self.close_peek(false);
        let Some(root) = self.window.contentView() else { return };
        let delegate = VeloxWebDelegate::new(self.mtm, "peek".into(), true);
        let wv = webview::build_tab_webview(
            self.mtm,
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(400.0, 300.0)),
            &self.config,
            &delegate,
            self.content_rules.as_deref(),
            self.blocklist.as_deref(),
            self.space_data_store(&self.config.current_space.clone()).as_deref(),
        );
        if let Some(ns_url) = NSURL::URLWithString(&NSString::from_str(url)) {
            let _ = unsafe { wv.loadRequest(&NSURLRequest::requestWithURL(&ns_url)) };
        }
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let peek = crate::overlays::Peek::open(self.mtm, &root, self.web_viewport.frame(), wv, url, &self.palette, &target);
        let _ = self.window.makeFirstResponder(Some(&peek.default_button));
        self.peek = Some((peek, delegate));
    }

    fn close_peek(&mut self, promote: bool) {
        if let Some((peek, _delegate)) = self.peek.take() {
            let url = unsafe { peek.web_view.URL() }
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_else(|| peek.url.clone());
            if self.focus_is_in(&peek.panel) {
                self.focus_page();
            }
            let wv = peek.dismiss();
            unsafe { wv.stopLoading() };
            if promote {
                self.open_tab(Some(url), None, true);
            }
        }
    }

    // ---- Reopen / print / tab index / zoom ----------------------------------------------------

    fn reopen_closed_tab(&mut self) {
        let Some(index) = self.closed_tabs.iter().rposition(|t| t.space_id == self.config.current_space) else { return };
        let ct = self.closed_tabs.remove(index);
        self.switch_space(&ct.space_id.clone());
        let id = format!("tab_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        let idx = ct.index.min(self.tabs.len());
        self.tabs.insert(
            idx,
            TabEntry {
                id: id.clone(),
                group_id: ct.group_id.filter(|g| self.groups.iter().any(|x| &x.id == g)),
                url: ct.url,
                title: ct.title,
                pinned: false,
                last_active: Instant::now(),
                web_view: None,
                delegate: None,
                thumb: None,
                indexed_generation: None,
                indexed_at: Instant::now(),
                space_id: ct.space_id,
                muted: false,
                audible: false,
                last_active_unix: now_unix(),
            },
        );
        self.activate_tab(&id);
        self.persist_session();
    }

    fn print_page(&self) {
        let Some(wv) = self.navigation_view() else { return };
        unsafe {
            let info = objc2_app_kit::NSPrintInfo::sharedPrintInfo();
            let op = wv.printOperationWithPrintInfo(&info);
            if let Some(view) = op.view() {
                view.setFrame(wv.bounds());
            }
            op.setShowsPrintPanel(true);
            op.setShowsProgressPanel(true);
            op.runOperationModalForWindow_delegate_didRunSelector_contextInfo(&self.window, None, None, std::ptr::null_mut());
        }
    }

    /// ⌘1–8 jump to that tab, ⌘9 to the last one (tab-bar order, current space).
    fn select_tab_number(&mut self, n: usize) {
        if let Some(id) = self.focused_page_window() {
            if let Some(group) = self.continuity.windows[&id].window.tabbedWindows() {
                let windows = group.to_vec();
                if let Some(window) = if n >= 9 { windows.last() } else { windows.get(n.saturating_sub(1)) } {
                    window.makeKeyAndOrderFront(None);
                }
            }
            return;
        }
        let order = self.tab_display_order();
        if order.is_empty() {
            return;
        }
        let pos = if n >= 9 { order.len() - 1 } else { (n - 1).min(order.len() - 1) };
        let id = self.tabs[order[pos]].id.clone();
        self.close_workspaces();
        self.close_command_bar();
        self.activate_tab(&id);
    }

    fn zoom(&mut self, delta: f64) {
        let Some(wv) = self.navigation_view() else { return };
        let current = unsafe { wv.pageZoom() };
        let next = if delta == 0.0 {
            self.config.appearance.default_zoom
        } else {
            (current + delta).clamp(0.5, 3.0)
        };
        unsafe { wv.setPageZoom(next) };
        if self.inspector_is_open() {
            self.layout_all();
        }
    }

    // ---- Media: PiP, mute, audio indicator -----------------------------------------------------

    fn toggle_pip(&self) {
        if let Some(wv) = self.active_webview() {
            webview::run_js_void(&wv, PIP_JS);
        }
    }

    fn toggle_mute(&mut self, tab_id: &str) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        tab.muted = !tab.muted;
        if let Some(ref wv) = tab.web_view {
            webview::run_js_void(wv, &mute_js(tab.muted));
        }
        self.rebuild_tab_strip();
    }

    /// Polls which live tabs are playing media (cheap, WebKit-native) for the speaker icon.
    fn media_tick(&mut self) {
        let closed:Vec<_>=self.continuity.windows.iter().filter(|(_,p)|!p.window.isVisible() && !p.window.isMiniaturized() && p.window.tabbedWindows().is_none_or(|tabs| tabs.len() < 2) && !NSApplication::sharedApplication(self.mtm).isHidden()).map(|(id,_)|id.clone()).collect();
        for id in closed {self.close_tab(&id);}
        self.sample_scroll();
        let (active, _) = crate::downloads::progress();
        if active > 0 {
            self.refresh_downloads_button();
        }
        for t in self.tabs.iter().filter(|t| t.web_view.is_some()) {
            let wv = t.web_view.clone().unwrap();
            let id = t.id.clone();
            let block = block2::RcBlock::new(move |state: objc2_web_kit::WKMediaPlaybackState| {
                let playing = state == objc2_web_kit::WKMediaPlaybackState::Playing;
                let id = id.clone();
                with_controller(move |c| {
                    if let Some(t) = c.tabs.iter_mut().find(|t| t.id == id) {
                        if t.audible != playing {
                            t.audible = playing;
                            c.rebuild_tab_strip();
                        }
                    }
                });
            });
            unsafe { wv.requestMediaPlaybackStateWithCompletionHandler(&block) };
        }
        for t in self.tabs.iter_mut().filter(|t| t.web_view.is_none() && t.audible) {
            t.audible = false;
        }
        self.update_now_playing();
        // Keep AI usage fresh in the background (cheap: two local calls every 10 minutes)
        if self.usage_fetched.is_none_or(|t| t.elapsed().as_secs() > 600) && !self.usage_loading {
            self.refresh_usage();
        }
        if self.mini.is_some() {
            self.mini_control("state");
        }
        if self.launch_cover.as_ref().is_some_and(|(_, at)| at.elapsed().as_secs() >= 5) {
            self.remove_launch_cover();
        }
    }

    // ---- Reader / Zen ------------------------------------------------------------------------

    fn toggle_reader(&self) {
        let Some(wv) = self.active_webview() else { return };
        let p = &self.palette;
        let (bg, fg, muted, line) = if p.is_dark {
            ("#111113", "#ECECEF", "#8E8E96", "rgba(255,255,255,.08)")
        } else {
            ("#FBFBFA", "#1A1A1C", "#8E8E96", "rgba(0,0,0,.06)")
        };
        let js = READER_JS
            .replace("__BG__", bg)
            .replace("__FG__", fg)
            .replace("__MUTED__", muted)
            .replace("__LINE__", line)
            .replace("__ACCENT__", &self.config.appearance.accent_hex);
        webview::run_js_void(&wv, &js);
    }

    fn toggle_zen(&mut self) {
        self.zen = !self.zen;
        self.zen_bar_shown = false;
        theme::style_view_layer(&self.top_bar, None, None, 0.0);
        self.top_bar.setHidden(self.zen);
        anim::crossfade(&self.web_viewport, 0.2);
        self.layout_all();
    }

    // ---- Pinned tabs ---------------------------------------------------------------------------

    fn toggle_pin(&mut self, tab_id: &str) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) else { return };
        let mut tab = self.tabs.remove(pos);
        tab.pinned = !tab.pinned;
        if tab.pinned {
            tab.group_id = None;
            let insert_at = self.tabs.iter().take_while(|t| t.pinned).count();
            self.tabs.insert(insert_at, tab);
        } else {
            let insert_at = self.tabs.iter().take_while(|t| t.pinned).count();
            self.tabs.insert(insert_at, tab);
        }
        self.persist_session();
        self.rebuild_tab_strip();
    }

    // ---- Spaces ----------------------------------------------------------------------------------

    /// Each non-default space keeps its own cookies & logins (persistent WebKit data store).
    fn space_data_store(&self, space_id: &str) -> Option<Retained<objc2_web_kit::WKWebsiteDataStore>> {
        if space_id == "default" {
            return None;
        }
        if space_id == "private" {
            return self.private_store.clone();
        }
        let uuid = objc2_foundation::NSUUID::initWithUUIDString(objc2_foundation::NSUUID::alloc(), &NSString::from_str(space_id))?;
        Some(unsafe { objc2_web_kit::WKWebsiteDataStore::dataStoreForIdentifier(&uuid, self.mtm) })
    }

    fn create_space(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(existing) = self.config.spaces.iter().find(|s| s.name.eq_ignore_ascii_case(name)).map(|s| s.id.clone()) {
            self.switch_space(&existing);
            return;
        }
        let used: Vec<String> = self.config.spaces.iter().map(|s| s.color.clone()).collect();
        let color = GROUP_COLORS
            .iter()
            .skip(1)
            .map(|(_, h)| h.to_string())
            .find(|h| !used.iter().any(|u| u.eq_ignore_ascii_case(h)))
            .unwrap_or_else(|| "#8B5CF6".into());
        let icon = match name.to_lowercase().as_str() {
            n if n.contains("work") => "briefcase",
            n if n.contains("school") || n.contains("study") => "graduation-cap",
            n if n.contains("fun") || n.contains("play") || n.contains("game") => "gamepad-2",
            _ => "circle",
        };
        let id = uuid::Uuid::new_v4().to_string().to_uppercase();
        self.config.spaces.push(velox_core::config::SpaceConfig {
            id: id.clone(),
            name: name.to_string(),
            color,
            icon: icon.into(),
            ai_context: String::new(),
            icon_custom: false,
            repo: Default::default(),
        });
        let _ = self.config.save(&velox_core::config_path());
        self.switch_space(&id);
    }

    fn switch_space(&mut self, space_id: &str) {
        if !self.config.spaces.iter().any(|s| s.id == space_id) || self.config.current_space == space_id {
            return;
        }
        let _span = crate::perf::Span::new("switch_workspace");
        let strips = crate::perf::strip_updates();
        self.strip_batch = true;
        self.close_command_bar();
        self.remember_layout();
        self.continuity.chat = None;
        self.t3_launcher.cached.clear();
        self.detach_split_partner();
        self.split_pair = None;
        self.close_t3_menu();
        self.review.discard();
        self.review.draft = None;
        let mut review_was_open = false;
        if let Some(review) = self.review.panel.take() {
            if self.side_kind == SideKind::ReviewPreview {
                self.drawer_host.setHidden(true);
                self.side_open = false;
                review_was_open = true;
            }
            review.panel.root.removeFromSuperview();
            // A crossfade can still contain the outgoing Review view after it was unmounted.
            if let Some(layer) = self.drawer_host.layer() {
                layer.removeAnimationForKey(&NSString::from_str("velox.crossfade"));
            }
        }
        if self.side_open && matches!(self.side_kind, SideKind::Inspector | SideKind::T3(_) | SideKind::T3Launcher) {
            self.set_side_panel(None);
        }
        self.review.selected_t3 = None;
        self.inspector.active_t3 = None;
        if space_id == "private" {
            self.on_agent_private_workspace();
        }
        if self.terminal_is_open() && space_id == "private" {
            self.toggle_terminal();
        }
        self.config.current_space = space_id.to_string();
        self.ai_drawer.new_chat();
        self.sync_workspace_assistant();
        self.refresh_agent_badge();
        if self.terminal_is_open() {
            self.render_terminal();
            self.schedule_preview_probe();
        }
        self.show_preview_badges();
        let _span = crate::perf::Span::new("workspace_config");
        let _ = self.config.save(&velox_core::config_path());
        drop(_span);
        self.refresh_project();
        let target = self.restore_layout().or_else(|| self.tabs.iter().filter(|t| t.space_id == space_id).max_by_key(|t| (t.last_active_unix, t.last_active)).map(|t| t.id.clone()));
        match target {
            Some(id) => {
                self.activate_tab(&id);
            }
            None => {
                let home = if space_id == "private" { "about:blank".into() } else { self.config.privacy.homepage_url.clone() };
                self.open_tab(Some(home), None, true);
            }
        }
        self.push_page_states();
        self.refresh_space_button();
        // A web app panel from another space shouldn't stay open
        if let (true, SideKind::App(i)) = (self.side_open, self.side_kind) {
            if self.config.dock_apps.get(i).is_some_and(|a| !a.space_id.is_empty() && a.space_id != space_id) {
                self.set_side_panel(None);
            }
        }
        self.layout_right_buttons();
        if review_was_open {
            self.layout_content();
        } else {
            self.layout_dock();
        }
        self.strip_batch = false;
        if std::mem::take(&mut self.strip_dirty) {
            self.rebuild_tab_strip();
        }
        crate::perf::event("workspace_strips", format_args!("count={}", crate::perf::strip_updates() - strips));
    }

    /// Queue the current document for content search, excluding private workspaces.
    fn queue_tab_index(&mut self, tab_id: &str) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else { return };
        let Some(generation) = tab.document_generation() else { return };
        if self.agent.isolated(tab_id) || tab.recently_indexed(generation) || tab.space_id == "private"
            || !(tab.url.starts_with("https://") || tab.url.starts_with("http://"))
        {
            return;
        }
        crate::perf::enqueue(&mut self.deferred.index, tab_id, generation);
        self.schedule_idle_work();
    }

    fn index_tab_text(&self, tab_id: &str, generation: u64) {
        if self.dev_preview.tabs.contains_key(tab_id) {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else { return };
        if tab.document_generation() != Some(generation) || tab.recently_indexed(generation) {
            return;
        }
        let Some(wv) = &tab.web_view else { return };
        if unsafe { wv.isLoading() } {
            return;
        }
        let id = tab_id.to_string();
        let js = r#"(() => { const m = document.querySelector('article, main, [role=main]') || document.body; return JSON.stringify({ u: location.href, t: document.title || '', x: (m ? m.innerText : '').replace(/\s+/g, ' ').trim().slice(0, 20000) }); })()"#;
        webview::eval_js_string(wv, js, move |result| {
            let Ok(raw) = result else { return };
            let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&raw) else { return };
            if let Some(inner) = value.as_str().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) {
                value = inner;
            }
            let url = value["u"].as_str().unwrap_or("");
            let title = value["t"].as_str().unwrap_or("");
            let text = value["x"].as_str().unwrap_or("");
            if text.len() < 40 || !(url.starts_with("https://") || url.starts_with("http://")) {
                return;
            }
            with_controller(|c| {
                if c.tabs.iter().any(|tab| tab.id == id && tab.document_generation() == Some(generation)
                    && !tab.recently_indexed(generation))
                {
                    c.deferred.writes.retain(|(queued_id, ..)| queued_id != &id);
                    c.deferred.writes.push_back((id.clone(), generation, url.into(), title.into(), text.into()));
                    c.schedule_idle_work();
                }
            });
        });
    }

    /// "Ask AI to find": the assistant picks the best matches among open tabs and recent pages.
    fn ai_find(&mut self, q: &str) {
        let (_, since) = content_query(q);
        let since = since.unwrap_or(now_unix() - 14 * 86_400);
        let mut cands: Vec<(String, String, String)> = Vec::new(); // (target, title, line)
        for t in self.tabs.iter().filter(|t| t.space_id == self.config.current_space && t.url.starts_with("http")) {
            cands.push((format!("tab:{}", t.id), t.title.clone(), format!("{} — {} — (open tab)", t.title, t.url)));
        }
        for p in self.storage.recent_pages(90, since) {
            if cands.iter().any(|c| c.2.contains(&p.url)) {
                continue;
            }
            let when = chrono::DateTime::from_timestamp(p.updated_at, 0)
                .map(|d| d.with_timezone(&chrono::Local).format("%a %d %b %H:%M").to_string())
                .unwrap_or_default();
            let snip: String = p.snippet.chars().take(160).collect();
            cands.push((p.url.clone(), p.title.clone(), format!("{} — {} — seen {} — {}", p.title, p.url, when, snip)));
        }
        cands.truncate(110);
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let palette = &self.palette;
        if let Some(bar) = self.command_bar.as_mut() {
            bar.set_suggestions(
                vec![Suggestion { title: "Finding…".into(), detail: String::new(), target: String::new(), icon: None, lucide: "sparkles" }],
                palette,
                &target,
            );
        }
        if cands.is_empty() {
            return;
        }
        let list = cands.iter().enumerate().map(|(i, c)| format!("{}. {}", i + 1, c.2)).collect::<Vec<_>>().join("\n");
        let today = chrono::Local::now().format("%A %d %B %Y").to_string();
        let prompt = format!(
            "Today is {today}. The user is looking for a page they saw. Their description: \"{q}\"\n\nCandidates:\n{list}\n\nReply with ONLY the numbers of the best matching candidates (at most 5, best first), comma separated, e.g. \"4, 12\". Reply \"none\" if nothing fits."
        );
        let cli = self.assistant_for("search");
        let mut cfg = self.config.ai.clone();
        cfg.include_page_text = false;
        let query = q.to_string();
        std::thread::spawn(move || {
            let res = ai_cli::run_ai_cli(&cli, &prompt, None, &cfg);
            DispatchQueue::main().exec_async(move || {
                with_controller(move |c| {
                    if c.command_bar.as_ref().is_none_or(|b| b.text().trim() != query.trim()) {
                        return; // the user moved on
                    }
                    let picks: Vec<usize> = match &res {
                        Ok(r) => r
                            .output
                            .split(|ch: char| !ch.is_ascii_digit())
                            .filter_map(|n| n.parse::<usize>().ok())
                            .filter(|n| *n >= 1 && *n <= cands.len())
                            .take(5)
                            .collect(),
                        Err(_) => Vec::new(),
                    };
                    let mut out: Vec<Suggestion> = Vec::new();
                    for n in picks {
                        let (target, title, _) = &cands[n - 1];
                        if out.iter().any(|s| &s.target == target) {
                            continue;
                        }
                        let url = target.strip_prefix("tab:").and_then(|id| c.tabs.iter().find(|t| t.id == id)).map(|t| t.url.clone()).unwrap_or_else(|| target.clone());
                        out.push(Suggestion {
                            title: if title.trim().is_empty() { short_host_or_title(&url) } else { title.clone() },
                            detail: if target.starts_with("tab:") { "Open tab".into() } else { short_host_or_title(&url) },
                            target: target.clone(),
                            icon: c.favicons.get(&host_of(&url)).cloned(),
                            lucide: "sparkles",
                        });
                    }
                    if out.is_empty() {
                        out.push(Suggestion {
                            title: match &res { Err(e) => format!("AI couldn't search: {}", e.chars().take(60).collect::<String>()), Ok(_) => "Nothing matched — try other words".into() },
                            detail: String::new(),
                            target: String::new(),
                            icon: None,
                            lucide: "search-x",
                        });
                    }
                    let target: Retained<VeloxActionTarget> = c.action_target.clone();
                    let palette = &c.palette;
                    if let Some(bar) = c.command_bar.as_mut() {
                        bar.set_suggestions(out, palette, &target);
                    }
                });
            });
        });
    }

    /// The current space's notes for the assistant, as a prompt preamble ("" when none).
    fn space_ai_preamble(&self) -> String {
        match self.config.spaces.iter().find(|s| s.id == self.config.current_space) {
            Some(sp) if !sp.ai_context.trim().is_empty() => format!(
                "Workspace context (the user is working in their \"{}\" space):\n{}\n\n",
                sp.name,
                sp.ai_context.trim()
            ),
            _ => String::new(),
        }
    }

    fn refresh_space_button(&self) {
        self.style_workspace_pill();
    }

    fn delete_current_space(&mut self) {
        let id = self.config.current_space.clone();
        if id == "default" {
            return;
        }
        let ids: Vec<String> = self.tabs.iter().filter(|t| t.space_id == id).map(|t| t.id.clone()).collect();
        self.switch_space("default");
        for t in ids {
            self.close_tab(&t);
        }
        self.config.spaces.retain(|s| s.id != id);
        self.remove_workspace_dev_state(&id);
        let _ = self.storage.remove_space_t3_pins(&id);
        let _ = self.config.save(&velox_core::config_path());
        // Remove that space's cookies & storage from disk
        if let Ok(uuid) = uuid::Uuid::parse_str(&id) {
            if let Some(ns) = objc2_foundation::NSUUID::initWithUUIDString(objc2_foundation::NSUUID::alloc(), &NSString::from_str(&uuid.to_string())) {
                let done = block2::RcBlock::new(|_e: *mut objc2_foundation::NSError| {});
                unsafe { objc2_web_kit::WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(&ns, &done, self.mtm) };
            }
        }
        self.refresh_space_button();
        self.layout_all();
    }

    // ---- Command bar commands (">") -------------------------------------------------------------

    fn command_suggestions(&self, q: &str) -> Vec<Suggestion> {
        let raw = q.trim_start_matches('>').trim();
        let q = raw.to_lowercase();
        if q == "t3" || q.starts_with("t3 ") {
            let search = q.strip_prefix("t3").unwrap_or_default().trim();
            let mut pins: Vec<_> = self.t3_pins().into_iter()
                .filter(|pin| pin.name().to_lowercase().contains(search) || pin.thread_id.to_lowercase().contains(search))
                .take(8)
                .map(|pin| Suggestion {
                    title: pin.name(),
                    detail: "Pinned T3 chat".into(),
                    target: format!("cmd:t3-open:{}", pin.id),
                    icon: None,
                    lucide: "message-square",
                })
                .collect();
            pins.push(Suggestion {
                title: "Find T3 chats".into(),
                detail: "Search all chats · ⌥⌘K".into(),
                target: "cmd:t3-chats".into(),
                icon: None,
                lucide: "message-square",
            });
            return pins;
        }
        let mut cmds: Vec<(String, String, &'static str)> = [
            ("Reader mode", "cmd:reader", "book-open"),
            ("Picture in picture", "cmd:pip", "picture-in-picture-2"),
            ("Mini player (keeps subtitles)", "cmd:mini", "picture-in-picture"),
            ("Zen mode", "cmd:zen", "maximize-2"),
            ("Find on page", "cmd:find", "search"),
            ("Split view with last tab", "cmd:split", "columns-2"),
            ("Close split view", "cmd:unsplit", "square"),
            ("Pin or unpin this tab", "cmd:pin", "pin"),
            ("Ask agent to change an element…", "cmd:point-edit", "mouse-pointer-2"),
            ("Inspector", "cmd:inspect", "scan-line"),
            ("Review preview", "cmd:review preview", "scan-line"),
            ("Reopen closed tab", "cmd:reopen", "rotate-ccw"),
            ("Print", "cmd:print", "printer"),
            ("Downloads", "cmd:downloads", "arrow-down-to-line"),
            ("Settings", "cmd:settings", "settings-2"),
            ("Ask AI about this page", "cmd:ai", "sparkles"),
            ("New tab group", "cmd:group", "folder-plus"),
            ("History", "cmd:history", "history"),
            ("Add to favorites", "cmd:favorite", "star"),
            ("End private session", "cmd:end-private", "x"),
            ("Move tab to new window", "cmd:move-window", "app-window"),
            ("Terminal", "cmd:terminal", "terminal"),
            ("Open local preview", "cmd:preview", "play"),
            ("Send to agent…", "cmd:send-agent", "send"),
            ("Find T3 chats", "cmd:t3-chats", "message-square"),
            ("Back to T3 chat", "cmd:return-chat", "message-square"),
            (if self.current_chat_pin().is_some() {"Unpin T3 chat from dock"} else {"Pin T3 chat to dock"}, "cmd:pin-chat", "pin"),
            ("Recent browser agent actions", "cmd:activity", "history"),
            ("Pause or resume all browser agents", "cmd:pause-agents", "pause"),
            ("Agent inbox", "cmd:agents", "inbox"),
            ("Switch workspace", "cmd:workspaces", "layers"),
            ("New private tab", "cmd:private", "venetian-mask"),
            ("Copy screenshot of page", "cmd:screenshot", "camera"),
            ("Organize tabs with AI", "cmd:organize", "wand-sparkles"),
            ("AI usage", "cmd:usage", "gauge"),
            ("Save page · Favorites or Read later (⌘D)", "cmd:save-page", "bookmark-plus"),
            ("Library · Favorites, history and read later", "cmd:later-list", "bookmark"),
            ("Start page", "cmd:brief", "sunrise"),
            ("Summarize this page", "cmd:summarize", "text"),
            ("Translate this page to English", "cmd:translate:English", "languages"),
            ("Translate this page to Danish", "cmd:translate:Danish", "languages"),
            ("Copy page as Markdown", "cmd:copy-md", "file-code"),
            ("Copy link", "cmd:copy-link", "link"),
            ("Share link…", "cmd:share", "share"),
            ("Ask all my tabs", "cmd:ask-tabs", "messages-square"),
            ("Space notes for the AI", "cmd:space-notes", "notebook-pen"),
            ("Files in this workspace", "cmd:files", "folder"),
            ("Quick Open", "cmd:quick-open", "file-search"),
            ("Changes in this project", "cmd:changes", "git-compare"),
        ]
        .into_iter()
        .filter(|(_, c, _)| match *c {
            "cmd:split" => self.split_pair.is_none() && self.tabs.iter().filter(|t| t.space_id == self.config.current_space).count()>1,
            "cmd:unsplit" => self.split_pair.is_some(),
            "cmd:end-private" => self.config.current_space == "private",
            "cmd:return-chat" => self.config.current_space != "private" && (self.continuity.chat.is_some() || self.last_pinned_chat().is_some()),
            "cmd:pin-chat" => self.side_open && matches!(self.side_kind, SideKind::T3(_) | SideKind::T3Launcher),
            "cmd:agents" | "cmd:send-agent" | "cmd:terminal" | "cmd:preview" | "cmd:history" | "cmd:brief" | "cmd:later-list" => self.config.current_space != "private",
            _ => true,
        })
        .map(|(t, c, i)| (t.to_string(), c.to_string(), i))
        .collect();
        for sp in &self.config.spaces {
            if sp.id != self.config.current_space {
                cmds.push((format!("Switch to {}", sp.name), format!("cmd:space-id:{}", sp.id), "layers"));
            }
        }
        let mut out: Vec<Suggestion> = cmds
            .into_iter()
            .filter(|(t, _, _)| q.is_empty() || t.to_lowercase().contains(&q) || (q == "home" && t == "Start page"))
            .take(8)
            .map(|(t, target, icon)| Suggestion { title: t, detail: String::new(), target, icon: None, lucide: icon })
            .collect();
        if let Some(url) = q.strip_prefix("app ").map(str::trim).filter(|n| !n.is_empty()) {
            out.insert(0, Suggestion {
                title: format!("Add {url} to the dock"),
                detail: "App".into(),
                target: format!("cmd:app:{url}"),
                icon: None,
                lucide: "app-window",
            });
        }
        if let Some(repo) = q.strip_prefix("project ").map(str::trim).filter(|n| !n.is_empty()) {
            if let Some(slug) = velox_core::git::parse_github(repo) {
                out.insert(0, Suggestion {
                    title: format!("Open project {slug}"),
                    detail: "GitHub · clones if needed".into(),
                    target: format!("cmd:project:{slug}"),
                    icon: None,
                    lucide: "folder-git-2",
                });
            }
        } else if q.is_empty() || "project".starts_with(&q) || q.starts_with("pro") {
            out.push(Suggestion {
                title: "New project from GitHub… (type “> project owner/repo”)".into(),
                detail: String::new(),
                target: "cmd:new-workspace".into(),
                icon: None,
                lucide: "folder-git-2",
            });
        }
        if let Some(name) = q.strip_prefix("space ").map(str::trim).filter(|n| !n.is_empty()) {
            out.insert(
                0,
                Suggestion {
                    title: format!("Space “{name}”"),
                    detail: "Create or switch".into(),
                    target: format!("cmd:space:{name}"),
                    icon: None,
                    lucide: "layers",
                },
            );
        } else if q.is_empty() || "space".contains(&q) || q.starts_with("sp") {
            out.push(Suggestion {
                title: "New space… (type “> space Work”)".into(),
                detail: String::new(),
                target: "cmd:new-workspace".into(),
                icon: None,
                lucide: "layers",
            });
        }
        out
    }

    fn run_user_command(&mut self, cmd: &str) {
        match cmd {
            "review preview" | "inspect review preview" => self.open_review_preview(),
            _ => self.run_command(cmd),
        }
    }

    fn run_command(&mut self, cmd: &str) {
        let active = self.active_tab_id.clone();
        match cmd {
            "new-window-tab" => self.new_page_tab(true),
            "move-window" => { if let Some(id)=active {self.detach_page(&id);} }
            "point-edit" => {
                if !self.inspector_is_open() { self.open_inspector(); }
                self.pick_inspector_element();
                self.inspector.point_edit = self.inspector.picking.is_some();
            }
            "inspect" => self.open_inspector(),
            "workspaces" => self.open_workspaces(crate::workspaces::Mode::Switcher),
            "activity" => self.show_agent_activity(),
            "pause-agents" => self.toggle_agent_pause(),
            "agents" => self.open_workspaces(crate::workspaces::Mode::Agents),
            "terminal" => self.toggle_terminal(),
            "changes" => self.open_changes(),
            "files" => self.open_files(),
            "quick-open" => self.open_quick_open(),
            cmd if cmd.starts_with("project:") => {
                let repo = cmd["project:".len()..].to_string();
                self.create_project_space(&repo);
            }
            cmd if cmd.starts_with("t3-open:") => {
                if let Ok(id) = cmd["t3-open:".len()..].parse() {
                    self.open_t3_pin(id);
                }
            }
            "reader" => self.toggle_reader(),
            "pip" => self.toggle_pip(),
            "zen" => self.toggle_zen(),
            "find" => self.open_find_bar(),
            "split" => {
                let other = self
                    .tabs
                    .iter()
                    .filter(|t| Some(&t.id) != active.as_ref() && t.space_id == self.config.current_space)
                    .max_by_key(|t| t.last_active_unix)
                    .map(|t| t.id.clone());
                if let Some(o) = other {
                    self.open_split(&o);
                }
            }
            "unsplit" => self.close_split(),
            "delete-space" => self.delete_current_space(),
            "mini" => self.toggle_mini_for_best_tab(),
            "mini-close" => self.close_mini(false),
            "mini-return" => self.close_mini(true),
            "history" => self.set_side_panel(Some(SideKind::History)),
            "private" => self.new_private_tab(),
            "end-private" => self.end_private(),
            "preview" => self.open_local_preview(),
            "new-workspace" => self.open_workspaces(crate::workspaces::Mode::Create),
            "send-agent" => self.open_handoff(vec![]),
            "t3-chats" => self.toggle_t3_menu(),
            "return-chat" => self.return_chat(),
            "pin-chat" => self.pin_current_t3_chat(),
            "screenshot" => self.copy_screenshot(),
            "organize" => self.ai_organize_tabs(),
            "favorite" => {
                if let Some(id) = active.clone() {
                    self.toggle_favorite(&id);
                }
            }
            "usage" => {
                self.usage_tip_pinned = true;
                self.show_usage_tip(0);
            }
            "close-panel" => self.set_side_panel(None),
            c if c.starts_with("style:") => {
                let id = c.trim_start_matches("style:");
                let tag = match id {
                    "off" => -1,
                    "focus" => -2,
                    other => velox_core::site_mods::SITE_MODS.iter().position(|m| m.id == other).map(|i| i as isize).unwrap_or(-99),
                };
                self.pick_site_style(tag);
            }
            c if c.starts_with("app:") => {
                let url = c.trim_start_matches("app:").trim().to_string();
                self.add_dock_app(&url);
            }
            "cred-accept" => self.answer_credentials(true),
            "cred-decline" => self.answer_credentials(false),
            "media-toggle" => self.media_command(crate::media::MediaAction::Toggle),
            "pin" => {
                if let Some(id) = active {
                    self.toggle_pin(&id);
                }
            }
            "reopen" => self.reopen_closed_tab(),
            "print" => self.print_page(),
            "downloads" => DispatchQueue::main().exec_async(pop_downloads_menu),
            "settings" => self.open_settings_page(),
            "save-page" => self.save_page_sheet(),
            "later" => self.save_read_later(),
            "later-list" => self.open_velox_page(crate::settings_page::LATER_URL),
            "brief" => self.open_velox_page(crate::settings_page::START_URL),
            "summarize" => {
                self.set_side_panel(Some(SideKind::Ai));
                self.run_ai_in_drawer("Summarize this page concisely in 5 clear bullet points.".into(), "Summarize this page".into());
            }
            c if c.starts_with("translate:") => {
                let lang = c.trim_start_matches("translate:").to_string();
                self.set_side_panel(Some(SideKind::Ai));
                self.run_ai_in_drawer(
                    format!("Translate the main content of this page into {lang}. Keep headings and lists, skip navigation and ads."),
                    format!("Translate to {lang}"),
                );
            }
            "copy-md" => self.copy_page_markdown(),
            "copy-link" => {
                if let Some(url) = self.active_tab_idx().map(|i| self.tabs[i].url.clone()) {
                    let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
                    pb.clearContents();
                    unsafe { pb.setString_forType(&NSString::from_str(&url), objc2_app_kit::NSPasteboardTypeString) };
                    self.show_toast("Link copied");
                }
            }
            "share" => self.share_link(),
            "ask-tabs" => {
                self.set_side_panel(Some(SideKind::Ai));
                self.ai_drawer.set_scope_all_tabs(true);
            }
            "space-notes" => self.open_velox_page("velox://settings#spaces"),
            "ai" => self.set_side_panel(Some(SideKind::Ai)),
            "group" => {
                let name = format!("Group {}", self.groups.len() + 1);
                let g = self.create_tab_group(&name);
                if let Some(id) = active {
                    self.assign_tab_group(&id, Some(g.id.clone()));
                }
                self.open_group_editor(&g.id);
            }
            c if c.starts_with("space-id:") => {
                let id = c.trim_start_matches("space-id:").to_string();
                self.switch_space(&id);
            }
            c if c.starts_with("space:") => {
                let name = c.trim_start_matches("space:").to_string();
                self.create_space(&name);
            }
            _ => {}
        }
    }
}

// ---- Passwords, media keys, instant start, zen reveal ------------------------------------------

pub enum CredAction {
    Save { host: String, user: String, pass: String },
    Fill { host: String, user: String, web_view: Retained<WKWebView> },
}

/// Messages from the injected page bridge (see passwords.rs).
pub fn on_bridge_message(web_view: &WKWebView, host: &str, secure: bool, json: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let host = host.to_string();
    match v["kind"].as_str() {
        Some("mini") => {
            // From the Cinema player's mini button: find which tab this page belongs to
            let ptr = web_view as *const WKWebView;
            with_controller(|c| {
                let id = c.tabs.iter().find(|t| t.web_view.as_ref().is_some_and(|w| Retained::as_ptr(w) == ptr)).map(|t| t.id.clone());
                if let Some(id) = id {
                    c.open_mini(&id);
                }
            });
        }
        Some("hover") => {
            if let Some(h) = v["host"].as_str() {
                crate::passwords::dns_prefetch(h.to_string());
            }
        }
        Some("submit") if secure => {
            let user = v["user"].as_str().unwrap_or("").to_string();
            let pass = v["pass"].as_str().unwrap_or("").to_string();
            if pass.is_empty() || crate::passwords::get(&host, &user).as_deref() == Some(pass.as_str()) {
                return;
            }
            let action = CredAction::Save { host, user, pass };
            // Script messages arrive on the main thread outside any controller borrow
            with_controller(|c| c.show_cred_prompt(action));
        }
        Some("login-form") if secure => {
            let accounts = crate::passwords::accounts(&host);
            let Some(user) = accounts.into_iter().next() else { return };
            let wv = objc2::Message::retain(web_view);
            let action = CredAction::Fill { host, user, web_view: wv };
            // Script messages arrive on the main thread outside any controller borrow
            with_controller(|c| c.show_cred_prompt(action));
        }
        _ => {}
    }
}

pub fn on_media_command(action: crate::media::MediaAction) {
    with_controller(|c| c.media_command(action));
}

/// Completes a deferred quit (after the launch frame was written, or by the fail-safe).
fn finish_terminate() {
    let mtm = MainThreadMarker::new().expect("main");
    NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(true);
}

fn launch_frame_paths() -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = velox_core::config_path().parent().map(|p| p.to_path_buf()).unwrap_or_else(std::env::temp_dir);
    (dir.join("last_frame.png"), dir.join("last_frame.url"))
}

impl BrowserController {
    fn show_cred_prompt(&mut self, action: CredAction) {
        if let Some((p, _)) = self.cred_prompt.take() {
            p.dismiss();
        }
        let Some(root) = self.window.contentView() else { return };
        let (msg, icon, deny, allow) = match &action {
            CredAction::Save { host, user, .. } => (
                if user.is_empty() {
                    format!("Save password for {}?", host.trim_start_matches("www."))
                } else {
                    format!("Save password for {user}?")
                },
                "key-round",
                "Not now",
                "Save",
            ),
            CredAction::Fill { user, .. } => (format!("Sign in as {user}?"), "key-round", "Not now", "Fill"),
        };
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let prompt = crate::overlays::PermissionPrompt::open_with(
            self.mtm,
            &root,
            self.web_viewport.frame(),
            &msg,
            icon,
            (deny, sel!(onCredDecline:)),
            (allow, sel!(onCredAccept:)),
            &self.palette,
            &target,
        );
        if self.workspace_ui.open.is_none() && self.command_bar.is_none() && self.switcher.is_none() && self.peek.is_none() {
            let _ = self.window.makeFirstResponder(Some(&prompt.cancel));
        }
        self.cred_prompt = Some((prompt, action));
    }

    fn answer_credentials(&mut self, accept: bool) {
        let Some((prompt, action)) = self.cred_prompt.take() else { return };
        if self.focus_is_in(&prompt.panel) {
            self.focus_page();
        }
        prompt.dismiss();
        if !accept {
            return;
        }
        match action {
            CredAction::Save { host, user, pass } => {
                crate::passwords::save(&host, &user, &pass);
            }
            CredAction::Fill { host, user, web_view } => {
                if let Some(pass) = crate::passwords::get(&host, &user) {
                    let js = format!(
                        "window.__veloxFill && window.__veloxFill({}, {})",
                        serde_json::to_string(&user).unwrap_or_default(),
                        serde_json::to_string(&pass).unwrap_or_default()
                    );
                    webview::run_js_void(&web_view, &js);
                }
            }
        }
    }

    fn media_command(&mut self, action: crate::media::MediaAction) {
        use crate::media::*;
        let target = self
            .tabs
            .iter()
            .find(|t| t.audible && t.web_view.is_some())
            .or_else(|| self.last_media_tab.as_ref().and_then(|id| self.tabs.iter().find(|t| &t.id == id && t.web_view.is_some())))
            .or_else(|| self.active_tab_idx().map(|i| &self.tabs[i]))
            .and_then(|t| t.web_view.clone());
        let Some(wv) = target else { return };
        let js = match action {
            MediaAction::Toggle => TOGGLE_JS,
            MediaAction::Play => PLAY_JS,
            MediaAction::Pause => PAUSE_JS,
            MediaAction::Next => NEXT_JS,
            MediaAction::Previous => PREV_JS,
        };
        webview::run_js_void(&wv, js);
    }

    /// Updates Control Center's Now Playing from whichever tab is playing.
    fn update_now_playing(&mut self) {
        let playing = self.tabs.iter().find(|t| t.audible).map(|t| (t.id.clone(), t.title.clone(), host_of(&t.url)));
        match playing {
            Some((id, title, host)) => {
                self.last_media_tab = Some(id.clone());
                if self.now_playing.as_deref() != Some(title.as_str()) {
                    crate::media::set_now_playing(Some((&title, host.trim_start_matches("www."))));
                    self.now_playing = Some(title);
                }
            }
            None => {
                if self.now_playing.take().is_some() {
                    crate::media::set_now_playing(None);
                }
            }
        }
    }

    /// Writes a picture of the current page so the next launch can show it instantly.
    fn save_launch_frame(&mut self) -> bool {
        self.persist_session();
        if self.config.current_space=="private" || self.active_tab_id.as_ref().is_some_and(|id| self.agent.isolated(id) || self.dev_preview.tabs.contains_key(id)) {
            return false;
        }
        let Some(wv) = self.active_webview() else { return false };
        let url = self.active_tab_idx().map(|i| self.tabs[i].url.clone()).unwrap_or_default();
        let (png, url_path) = launch_frame_paths();
        let cfg = unsafe { objc2_web_kit::WKSnapshotConfiguration::new(self.mtm) };
        let block = block2::RcBlock::new(move |img: *mut NSImage, _e: *mut objc2_foundation::NSError| {
            if let Some(img) = unsafe { img.as_ref() } {
                if let Some(tiff) = img.TIFFRepresentation() {
                    if let Some(rep) = objc2_app_kit::NSBitmapImageRep::imageRepWithData(&tiff) {
                        let props = objc2_foundation::NSDictionary::new();
                        if let Some(data) = unsafe { rep.representationUsingType_properties(objc2_app_kit::NSBitmapImageFileType::PNG, &props) } {
                            let _ = std::fs::write(&png, data.to_vec());
                            let _ = std::fs::write(&url_path, &url);
                        }
                    }
                }
            }
            finish_terminate();
        });
        unsafe { wv.takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &block) };
        true
    }

    /// Instant start: show last session's page picture until the real page has loaded.
    fn show_launch_cover(&mut self) {
        let (png, url_path) = launch_frame_paths();
        let Ok(saved_url) = std::fs::read_to_string(&url_path) else { return };
        let active_url = self.active_tab_idx().map(|i| self.tabs[i].url.clone()).unwrap_or_default();
        if saved_url.trim() != active_url.trim() {
            return;
        }
        let Some(img) = NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&png.to_string_lossy())) else { return };
        let Some(root) = self.window.contentView() else { return };
        let cover = NSView::initWithFrame(NSView::alloc(self.mtm), self.web_viewport.frame());
        cover.setWantsLayer(true);
        if let Some(layer) = cover.layer() {
            unsafe {
                let _: () = msg_send![&*layer, setContents: &*img];
                let _: () = msg_send![&*layer, setContentsGravity: &*NSString::from_str("resizeAspectFill")];
            }
            layer.setCornerRadius(if self.config.appearance.liquid_glass { 10.0 } else { 0.0 });
            layer.setMasksToBounds(true);
        }
        root.addSubview_positioned_relativeTo(&cover, objc2_app_kit::NSWindowOrderingMode::Above, Some(&self.web_viewport));
        self.launch_cover = Some((cover, Instant::now()));
    }

    fn remove_launch_cover(&mut self) {
        if let Some((cover, _)) = self.launch_cover.take() {
            let c2 = cover.clone();
            anim::fade_out(&cover, 0.2, move || c2.removeFromSuperview());
        }
    }

    /// Zen mode: touching the top edge brings the bar back; moving away hides it again.
    fn zen_mouse_moved(&mut self, y: CGFloat) {
        if !self.zen {
            return;
        }
        let h = self.window.contentView().map(|v| v.bounds().size.height).unwrap_or(0.0);
        let bar_h = self.config.appearance.top_bar_density.total_height();
        if !self.zen_bar_shown && y >= h - 3.0 {
            self.zen_bar_shown = true;
            let wash = self.palette.window_bg.colorWithAlphaComponent(0.94);
            theme::style_view_layer(&self.top_bar, Some(&wash), None, 0.0);
            self.top_bar.setAlphaValue(0.0);
            self.top_bar.setHidden(false);
            let bar = self.top_bar.clone();
            anim::animate(0.16, move || bar.animator().setAlphaValue(1.0), None);
        } else if self.zen_bar_shown && y < h - bar_h - 28.0 {
            self.zen_bar_shown = false;
            let bar = self.top_bar.clone();
            let bar2 = bar.clone();
            anim::fade_out(&bar, 0.14, move || {
                bar2.setHidden(true);
                bar2.setAlphaValue(1.0);
            });
        }
    }
}

// ---- Site styles, dock, AI usage -------------------------------------------------------------

/// Toolbar style button → menu of styles for the current site (popped outside the borrow).
pub fn pop_site_style_menu() {
    let Some((menu, button)) = with_controller(|c| (c.build_site_style_menu(), c.btn_focus.clone())) else { return };
    pop_menu_under(&menu, &button);
}

impl BrowserController {
    fn current_host(&self) -> String {
        self.active_tab_idx().map(|i| host_of(&self.tabs[i].url)).unwrap_or_default()
    }

    fn build_site_style_menu(&self) -> Retained<NSMenu> {
        let mtm = self.mtm;
        let target: &objc2::runtime::AnyObject = &self.action_target;
        let menu = NSMenu::new(mtm);
        let host = self.current_host();
        let key = velox_core::site_mods::site_key_for_host(&host);
        let choice = velox_core::focus_mods::style_choice(&self.config.focus_mods, &host);
        match key {
            Some(k) => {
                let header = context_item(mtm, &format!("Style for {k}"), None, sel!(onSiteStylePick:), -100, target);
                header.setEnabled(false);
                menu.addItem(&header);
                let add = |title: &str, icon: &str, tag: isize, on: bool| {
                    let it = context_item(mtm, title, Some(icon), sel!(onSiteStylePick:), tag, target);
                    if on {
                        it.setState(objc2_app_kit::NSControlStateValueOn);
                    }
                    menu.addItem(&it);
                };
                add("Original", "circle", -1, choice == "off");
                if velox_core::site_mods::has_focus_style(&host) {
                    add("Focus", "eye-off", -2, choice == "focus");
                }
                for (i, m) in velox_core::site_mods::SITE_MODS.iter().enumerate() {
                    if velox_core::focus_mods::host_matches_pattern(&host, m.hosts) {
                        add(m.name, m.icon, i as isize, choice == m.id);
                    }
                }
            }
            None => {
                let header = context_item(mtm, "No built-in styles for this site", None, sel!(onSiteStylePick:), -100, target);
                header.setEnabled(false);
                menu.addItem(&header);
            }
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&context_item(mtm, "Make a style with AI…", Some("sparkles"), sel!(onSiteStylePick:), -3, target));
        let all = context_item(mtm, "Site styles on", Some("swatch-book"), sel!(onSiteStylePick:), -4, target);
        if self.config.focus_mods.master_enabled {
            all.setState(objc2_app_kit::NSControlStateValueOn);
        }
        menu.addItem(&all);
        menu
    }

    /// tag: -1 original, -2 focus, -3 AI, -4 toggle all, >=0 index in SITE_MODS
    fn pick_site_style(&mut self, tag: isize) {
        let host = self.current_host();
        match tag {
            -3 => {
                self.set_side_panel(Some(SideKind::Ai));
                self.run_ai_in_drawer(
                    "Generate a clean Focus Mod CSS snippet inside a ```css ... ``` block that hides distracting sidebars, ads, upsells, and algorithmic recommendation clutter on this website while keeping the primary content readable.".into(),
                    "Make a style for this site".into(),
                );
                return;
            }
            -4 => self.config.focus_mods.master_enabled = !self.config.focus_mods.master_enabled,
            _ => {
                let Some(key) = velox_core::site_mods::site_key_for_host(&host) else { return };
                let value = match tag {
                    -1 => "off".to_string(),
                    -2 => "focus".to_string(),
                    i if i >= 0 => match velox_core::site_mods::SITE_MODS.get(i as usize) {
                        Some(m) => m.id.to_string(),
                        None => return,
                    },
                    _ => return,
                };
                self.config.focus_mods.master_enabled = true;
                self.config.focus_mods.site_choice.insert(key.to_string(), value);
            }
        }
        let _ = self.config.save(&velox_core::config_path());
        // New style everywhere: future pages via the document-start script, open pages now
        self.reapply_focus_mods_all_live();
        if let Some(wv) = self.active_webview() {
            unsafe {
                let _ = wv.reload();
            }
        }
        self.refresh_top_bar_state();
    }

    fn layout_dock(&mut self) {
        let show = self.config.appearance.show_dock && !self.zen;
        self.dock.panel.setHidden(!show);
        if !show {
            self.close_t3_menu();
            return;
        }
        let Some(root) = self.window.contentView() else { return };
        let b = root.bounds();
        let (web, _) = self.content_frames(false);
        let mut items = vec![
            crate::dock::DockItem { tag: 0, title: "Claude".into(), icon: "sparkles", image: crate::dock::brand_logo("claude", 18.0), active: self.usage_tip.as_ref().is_some_and(|t| t.tag == 0), ring: crate::dock::usage_used(self.usage_data.first()), avatar: None },
            crate::dock::DockItem { tag: 1, title: "Gemini".into(), icon: "sparkles", image: crate::dock::brand_logo("gemini", 18.0), active: self.usage_tip.as_ref().is_some_and(|t| t.tag == 1), ring: crate::dock::usage_used(self.usage_data.get(1)), avatar: None },
            crate::dock::DockItem { tag: 2, title: "ChatGPT".into(), icon: "sparkles", image: crate::dock::brand_logo("openai", 18.0), active: self.usage_tip.as_ref().is_some_and(|t| t.tag == 2), ring: crate::dock::usage_used(self.usage_data.get(2)), avatar: None },
        ];
        // Keep the search popover anchored while adding or removing pins.
        let pins = self.pinned_dock_items();
        items.push(crate::dock::DockItem {
            tag: crate::dock::T3_LAUNCHER_TAG,
            title: "Find T3 chats (⌥⌘K)".into(),
            icon: "messages-square",
            image: None,
            active: false,
            ring: None,
            avatar: None,
        });
        // T3 chats pinned to this workspace
        let mut shown = 1 + pins.len();
        items.extend(pins);
        // Apps for every space plus the current space's own apps
        let cur = self.config.current_space.clone();
        for (i, a) in self.config.dock_apps.iter().enumerate() {
            if !(a.space_id.is_empty() || a.space_id == cur) {
                continue;
            }
            shown += 1;
            items.push(crate::dock::DockItem {
                tag: 100 + i as isize,
                title: a.name.clone(),
                icon: "app-window",
                image: self.favicons.get(&host_of(&a.url)).cloned(),
                active: self.side_open && self.side_kind == SideKind::App(i),
                ring: None,
                avatar: None,
            });
        }
        items.push(crate::dock::DockItem { tag: -1, title: "Add an app (any website)".into(), icon: "plus", image: None, active: false, ring: None, avatar: None });
        let h = crate::dock::Dock::height_for(shown).min(web.size.height);
        let inset = if self.config.appearance.liquid_glass { 6.0 } else { 0.0 };
        let frame = CGRect::new(
            CGPoint::new(b.size.width - inset - crate::dock::DOCK_WIDTH, web.origin.y + (web.size.height - h) / 2.0),
            CGSize::new(crate::dock::DOCK_WIDTH, h),
        );
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        self.dock.rebuild(self.mtm, &items, &self.palette, &target, frame);
        self.update_t3_dock_context_menu();
        // Favicons for web apps
        let missing: Vec<String> = self
            .config
            .dock_apps
            .iter()
            .map(|a| host_of(&a.url))
            .filter(|h| !h.is_empty() && !self.favicons.contains_key(h) && !self.favicon_pending.contains(h))
            .collect();
        for h in missing {
            let url = format!("https://{h}/favicon.ico");
            self.fetch_favicon(h, url);
        }
    }

    fn dock_item_clicked(&mut self, tag: isize) {
        let kind = match tag {
            crate::dock::T3_LAUNCHER_TAG => {
                self.toggle_t3_menu();
                return;
            }
            -1 => {
                self.open_command_bar(None, "> app ");
                return;
            }
            t if t >= PIN_TAG_BASE => {
                let id = (t - PIN_TAG_BASE) as i64;
                if self.side_open && self.side_kind == SideKind::T3(id) {
                    self.set_side_panel(None);
                } else {
                    self.open_t3_pin(id);
                }
                self.layout_dock();
                return;
            }
            0..=2 => {
                // Click pins the usage card open (hover shows it too)
                let pin = !(self.usage_tip_pinned && self.usage_tip.as_ref().is_some_and(|t| t.tag == tag));
                self.usage_tip_pinned = pin;
                if pin {
                    self.show_usage_tip(tag);
                } else {
                    self.hide_usage_tip();
                }
                return;
            }
            i => SideKind::App((i - 100) as usize),
        };
        if self.side_open && self.side_kind == kind {
            self.set_side_panel(None);
        } else {
            self.set_side_panel(Some(kind));
        }
        self.layout_dock();
    }

    fn add_dock_app(&mut self, raw: &str) {
        let raw = raw.trim();
        if raw.is_empty() {
            return;
        }
        let url = self.config.resolve_omnibox_input(raw);
        let host = host_of(&url).trim_start_matches("www.").to_string();
        if host.is_empty() {
            return;
        }
        let name = host.split('.').next().map(|s| {
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }).unwrap_or_else(|| host.clone());
        self.config.dock_apps.push(velox_core::config::DockApp {
            id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
            name,
            url,
            // Added inside a project space = that space's app; in the default space = everywhere
            space_id: if self.config.current_space == "default" { String::new() } else { self.config.current_space.clone() },
        });
        let _ = self.config.save(&velox_core::config_path());
        let idx = self.config.dock_apps.len() - 1;
        self.layout_dock();
        self.set_side_panel(Some(SideKind::App(idx)));
    }

    fn remove_dock_app(&mut self, dock_index: usize) {
        if dock_index == 0 || dock_index > self.config.dock_apps.len() {
            return;
        }
        let i = dock_index - 1;
        if self.side_open && matches!(self.side_kind, SideKind::App(_)) {
            self.set_side_panel(None);
        }
        let app = self.config.dock_apps.remove(i);
        if let Some((panel, _)) = self.app_panels.remove(&app.id) {
            unsafe { panel.web_view.stopLoading() };
            panel.root.removeFromSuperview();
        }
        let _ = self.config.save(&velox_core::config_path());
        self.layout_dock();
    }

    /// Reads Claude / Gemini / Grok usage on a background thread, then renders.
    fn refresh_usage(&mut self) {
        if !self.config.ai.usage_enabled || self.usage_loading {
            return;
        }
        self.usage_loading = true;
        std::thread::spawn(|| {
            let claude = velox_core::ai_usage::claude_usage();
            let gemini = velox_core::ai_usage::gemini_usage();
            let codex = velox_core::ai_usage::codex_usage();
            DispatchQueue::main().exec_async(move || {
                with_controller(move |c| c.usage_ready(claude, gemini, Some(codex)));
            });
        });
    }

    fn usage_ready(
        &mut self,
        claude: velox_core::ai_usage::ProviderUsage,
        gemini: velox_core::ai_usage::ProviderUsage,
        codex: Option<velox_core::ai_usage::ProviderUsage>,
    ) {
        self.usage_loading = false;
        if !self.config.ai.usage_enabled {return;}
        // A failed refresh (rate limit, offline) keeps the last good numbers instead of blanking them.
        let keep = |new: velox_core::ai_usage::ProviderUsage, old: Option<&velox_core::ai_usage::ProviderUsage>| match old {
            Some(old) if new.windows.is_empty() && !old.windows.is_empty() => old.clone(),
            _ => new,
        };
        let claude = keep(claude, self.usage_data.first());
        let gemini = keep(gemini, self.usage_data.get(1));
        let codex = codex.map(|c| keep(c, self.usage_data.get(2)));
        self.usage_data = vec![claude, gemini];
        if let Some(codex) = codex {
            self.usage_data.push(codex);
        }
        self.usage_fetched = Some(Instant::now());
        self.layout_dock(); // update the usage rings
        self.push_page_states(); // and the start page
        // Refresh an open card in place
        if let Some(tag) = self.usage_tip.as_ref().map(|t| t.tag) {
            self.show_usage_tip(tag);
        }
    }


}

// ---- Favorites, history, private, site settings, screenshot, velox://, AI across tabs ----------

impl BrowserController {
    fn refresh_history_panel(&mut self) {
        let Some(q) = self.history_panel.as_ref().map(|h| h.query()) else { return };
        let entries = self.storage.search_history(&q, 200).unwrap_or_default();
        let favicons = self.favicons.clone();
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let mtm = self.mtm;
        let palette = &self.palette;
        if let Some(hp) = self.history_panel.as_mut() {
            hp.render(mtm, entries, |h| favicons.get(h).or_else(|| favicons.get(&format!("www.{h}"))).cloned(), palette, &target);
        }
    }

    fn toggle_favorite(&mut self, tab_id: &str) {
        let Some(t) = self.tabs.iter().find(|t| t.id == tab_id) else { return };
        let (url, title) = (t.url.clone(), t.title.clone());
        if t.space_id=="private" || self.agent.isolated(tab_id) {self.show_toast("Open a regular tab to save a favorite");return;}
        if self.storage.is_favorite(&url) {
            let _ = self.storage.remove_favorite(&url);
            self.show_toast("Removed from favorites");
        } else {
            let _ = self.storage.add_favorite(&url, &title);
            self.show_toast("Added to favorites");
        }
        self.push_page_states();
    }

    /// 8 allow ads, 9 remember zoom, 10 reset camera/mic, 11 clear site data
    fn site_setting(&mut self, tab_id: &str, code: isize) {
        let Some(t) = self.tabs.iter().find(|t| t.id == tab_id) else { return };
        let host = host_of(&t.url).trim_start_matches("www.").to_string();
        let wv = t.web_view.clone();
        match code {
            8 => {
                let list = &mut self.config.privacy.ad_allowlist;
                if let Some(pos) = list.iter().position(|h| h == &host) {
                    list.remove(pos);
                    self.show_toast(&format!("Blocking ads on {host} again"));
                } else {
                    list.push(host.clone());
                    self.show_toast(&format!("Ads allowed on {host}"));
                }
                let _ = self.config.save(&velox_core::config_path());
                self.apply_site_prefs(tab_id);
                if let Some(wv) = wv {
                    unsafe {
                        let _ = wv.reload();
                    }
                }
            }
            9 => {
                if self.config.privacy.site_zoom.remove(&host).is_some() {
                    self.show_toast("Zoom level forgotten");
                } else if let Some(wv) = wv {
                    let z = unsafe { wv.pageZoom() };
                    self.config.privacy.site_zoom.insert(host.clone(), z);
                    self.show_toast(&format!("Zoom {:.0}% remembered for {host}", z * 100.0));
                }
                let _ = self.config.save(&velox_core::config_path());
            }
            10 => {
                self.config.privacy.site_permissions.retain(|k, _| !k.starts_with(&format!("{host}|")) && !k.starts_with(&format!("www.{host}|")));
                let _ = self.config.save(&velox_core::config_path());
                self.show_toast("Camera & microphone will ask again");
            }
            11 => {
                let space = self.tabs.iter().find(|t| t.id == tab_id).map(|t| t.space_id.clone()).unwrap_or_default();
                let store = self.agent.isolated_store(tab_id).or_else(||self.preview_data_store(tab_id)).or_else(||self.space_data_store(&space)).unwrap_or_else(|| unsafe { objc2_web_kit::WKWebsiteDataStore::defaultDataStore(self.mtm) });
                let types = unsafe { objc2_web_kit::WKWebsiteDataStore::allWebsiteDataTypes(self.mtm) };
                let host2 = host.clone();
                let store2 = store.clone();
                let types2 = types.clone();
                let fetched = block2::RcBlock::new(move |records: std::ptr::NonNull<objc2_foundation::NSArray<objc2_web_kit::WKWebsiteDataRecord>>| {
                    let recs = unsafe { records.as_ref() }.to_vec();
                    let matching: Vec<Retained<objc2_web_kit::WKWebsiteDataRecord>> = recs
                        .into_iter()
                        .filter(|r| {
                            let name = unsafe { r.displayName() }.to_string();
                            site_matches(&host2,&name)
                        })
                        .collect();
                    let arr = objc2_foundation::NSArray::from_retained_slice(&matching);
                    let cleared = format!("Cleared data for {host2}");
                    let done = block2::RcBlock::new(move || {with_controller(|c|c.show_toast(&cleared));});
                    unsafe { store2.removeDataOfTypes_forDataRecords_completionHandler(&types2, &arr, &done) };
                });
                unsafe { store.fetchDataRecordsOfTypes_completionHandler(&types, &fetched) };

            }
            _ => {}
        }
    }

    /// Per-site prefs after each navigation: ad allow-list and remembered zoom.
    fn apply_site_prefs(&mut self, tab_id: &str) {
        let Some(t) = self.tabs.iter().find(|t| t.id == tab_id) else { return };
        let Some(wv) = t.web_view.clone() else { return };
        let host = host_of(&t.url).trim_start_matches("www.").to_string();
        let allowed = self.config.privacy.ad_allowlist.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")));
        let lifted = self.unblocked_tabs.contains(tab_id);
        if let Some(bl) = self.blocklist.as_ref() {
            unsafe {
                let ucc = wv.configuration().userContentController();
                let popup_content = t.delegate.as_ref().and_then(|d| d.popup_content());
                if allowed != lifted {
                    for controller in std::iter::once(&*ucc).chain(popup_content) {
                        for rules in std::iter::once(bl).chain(self.content_rules.as_ref()) {
                            if allowed {
                                controller.removeContentRuleList(rules);
                            } else {
                                controller.addContentRuleList(rules);
                            }
                        }
                    }
                    if allowed {
                        self.unblocked_tabs.insert(tab_id.to_string());
                    } else {
                        self.unblocked_tabs.remove(tab_id);
                    }
                }
            }
        }
        if let Some(z) = self.config.privacy.site_zoom.get(&host) {
            unsafe { wv.setPageZoom(*z) };
            if self.inspector_is_open() && self.active_tab_id.as_deref() == Some(tab_id) {
                self.resize_inspector_page(&wv, self.web_viewport.bounds());
            }
        }
    }

    /// Private mode: a temporary space with no history and a throwaway cookie store.
    fn end_private(&mut self) {
        if self.config.current_space == "private" {
            let ids: Vec<String> = self.tabs.iter().filter(|t| t.space_id == "private").map(|t| t.id.clone()).collect();
            let previous = self.continuity.previous.take().filter(|id| self.config.spaces.iter().any(|s| s.id == *id)).unwrap_or_else(|| "default".into());
            self.switch_space(&previous);
            for id in ids {
                self.close_tab(&id);
            }
            self.closed_tabs.retain(|c| c.space_id != "private");
            self.config.spaces.retain(|s| s.id != "private");
            let _ = self.config.save(&velox_core::config_path());
            self.continuity.layouts.remove("private");
            self.private_store = None;
            self.refresh_space_button();
            self.layout_all();
            self.show_toast("Private tabs closed and session cleared");
            return;
        }
    }

    fn new_private_tab(&mut self) {
        if self.config.current_space == "private" {
            self.open_tab(Some("about:blank".into()), None, true);
            self.open_command_bar(self.active_tab_id.clone(), "");
            return;
        }
        self.continuity.previous = Some(self.config.current_space.clone());
        if self.private_store.is_none() {
            self.private_store = Some(unsafe { objc2_web_kit::WKWebsiteDataStore::nonPersistentDataStore(self.mtm) });
        }
        if !self.config.spaces.iter().any(|s| s.id == "private") {
            self.config.spaces.push(velox_core::config::SpaceConfig {
                id: "private".into(),
                name: "Private".into(),
                color: "#52525B".into(),
                icon: "venetian-mask".into(),
                ai_context: String::new(),
                icon_custom: false,
                repo: Default::default(),
            });
        }
        let existing = self.tabs.iter().any(|t| t.space_id == "private");
        self.switch_space("private");
        if existing { self.open_tab(Some("about:blank".into()), None, true); }
        self.open_command_bar(self.active_tab_id.clone(), "");
    }

    fn show_toast(&mut self, text: &str) {
        if let Some(old) = self.toast.take() {
            old.removeFromSuperview();
        }
        let Some(root) = self.window.contentView() else { return };
        let panel = crate::overlays::toast(self.mtm, &root, self.web_viewport.frame(), text, &self.palette);
        self.toast = Some(panel);
        let _ = DispatchQueue::main().after(
            dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(1700)).unwrap_or(dispatch2::DispatchTime::NOW),
            || {
                with_controller(|c| c.hide_toast());
            },
        );
    }

    fn hide_toast(&mut self) {
        if let Some(p) = self.toast.take() {
            let p2 = p.clone();
            anim::fade_out(&p, 0.25, move || p2.removeFromSuperview());
        }
    }

    fn copy_screenshot(&mut self) {
        let Some(wv) = self.active_webview() else { return };
        let block = block2::RcBlock::new(|img: *mut NSImage, _e: *mut objc2_foundation::NSError| {
            let Some(img) = (unsafe { img.as_ref() }) else { return };
            let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
            pb.clearContents();
            if let Some(tiff) = img.TIFFRepresentation() {
                let ty = unsafe { objc2_app_kit::NSPasteboardTypeTIFF };
                pb.setData_forType(Some(&tiff), ty);
            }
            with_controller(|c| c.show_toast("Screenshot copied"));
        });
        unsafe { wv.takeSnapshotWithConfiguration_completionHandler(None, &block) };
    }

    /// velox://command/<name>, velox://space/<name>, velox://open?url=…, velox://search?q=…
    /// Opens Settings as a tab (or switches to the one already open).
    fn open_settings_page(&mut self) {
        if let Some(id) = self
            .tabs
            .iter()
            .find(|t| crate::settings_page::is_settings_url(&t.url) && t.space_id == self.config.current_space)
            .map(|t| t.id.clone())
        {
            self.activate_tab(&id);
        } else {
            self.open_tab(Some(crate::settings_page::SETTINGS_URL.to_string()), None, true);
        }
    }

    /// Sends the current settings to every open settings page.
    fn push_settings_state(&self) {
        let mut state = crate::settings_page::state(&self.config, &self.discovered_clis, self.palette.is_dark);
        state["meta"]["connections"] = serde_json::json!({
            "t3": self.agents_message().unwrap_or("Connected"),
            "preview": self.preview_summary().unwrap_or_else(||"No preview detected. Open Local Preview to check this workspace.".into()),
            "agent": self.agent.status_label()
        });
        let js = format!("window.veloxSettings && veloxSettings.load({state})");
        for t in &self.tabs {
            if crate::settings_page::is_settings_url(&t.url) {
                if let Some(ref wv) = t.web_view {
                    webview::run_js_void(wv, &js);
                }
            }
        }
    }

    /// Applies a config change made on the settings page, instantly.
    fn apply_settings_change(&mut self, path: &str, value: serde_json::Value) {
        let Some(new_cfg) = crate::settings_page::apply_set(&self.config, path, value) else {
            self.push_settings_state(); // undo the page's optimistic change
            return;
        };
        let blocking_changed = new_cfg.privacy.block_trackers != self.config.privacy.block_trackers
            || new_cfg.privacy.ad_allowlist != self.config.privacy.ad_allowlist;
        let dock_changed = new_cfg.dock_apps != self.config.dock_apps || new_cfg.appearance.show_dock != self.config.appearance.show_dock;
        let style_changed = new_cfg.focus_mods.site_choice != self.config.focus_mods.site_choice;
        self.config = new_cfg;
        if path == "/ai/check_updates" { sparkle_update(self.config.ai.check_updates,false); }
        if path == "/ai/usage_enabled" {
            self.usage_data.clear(); self.usage_fetched=None; self.refresh_usage();
        }
        if path == "/ai/routes" || path == "/ai/preferred_cli" {
            self.ai_drawer.new_chat();
            self.sync_workspace_assistant();
        }
        if path == "/ai/include_page_text" && self.ai_drawer.context_on != self.config.ai.include_page_text {
            self.ai_drawer.toggle_context(&self.palette);
        }
        let _ = self.config.save(&velox_core::config_path());
        self.apply_theme_to_chrome();
        self.ai_drawer.apply_theme(&self.palette);
        if dock_changed {
            self.layout_dock();
        }
        self.layout_all();
        self.reapply_focus_mods_all_live();
        self.enforce_hibernation_policy();
        if blocking_changed || style_changed {
            // Content rules and document-start styles apply on the next load of each page
            for t in &self.tabs {
                if crate::settings_page::is_settings_url(&t.url) {
                    continue;
                }
                if let Some(ref wv) = t.web_view {
                    let _ = unsafe { wv.reload() };
                }
            }
        }
        self.refresh_top_bar_state();
        self.push_settings_state();
    }

    fn handle_velox_url(&mut self, raw: &str) {
        let Ok(u) = url::Url::parse(raw) else { return };
        let kind = u.host_str().unwrap_or("");
        let arg = u.path().trim_start_matches('/').to_string();
        let arg = urlencoding_decode(&arg);
        let q: HashMap<String, String> = u.query_pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        match kind {
            "command" => self.run_command(&arg),
            "space" => self.create_space(&arg),
            "open" => {
                if let Some(url) = q.get("url") {
                    self.open_tab(Some(url.clone()), None, true);
                }
            }
            "search" => {
                if let Some(text) = q.get("q") {
                    self.open_tab(Some(text.clone()), None, true);
                }
            }
            "style" => self.run_command(&format!("style:{arg}")),
            "settings" => self.open_settings_page(),
            _ => {}
        }
        let mtm = self.mtm;
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }

    /// Reads the tabs (page text for awake tabs, titles for sleeping ones) and asks the assistant.
    fn ai_summarize_tabs(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        self.set_side_panel(Some(SideKind::Ai));
        self.ai_drawer.set_busy(&format!("Summarize {} tabs", ids.len()));
        let collected: std::rc::Rc<RefCell<Vec<String>>> = std::rc::Rc::new(RefCell::new(Vec::new()));
        let pending = std::rc::Rc::new(std::cell::Cell::new(ids.len()));
        let finish = {
            let collected = collected.clone();
            move || {
                let text = collected.borrow().join("\n\n---\n\n");
                with_controller(|c| c.run_tabs_prompt(text));
            }
        };
        let finish = std::rc::Rc::new(finish);
        for id in ids {
            let Some(t) = self.tabs.iter().find(|t| t.id == id) else {
                pending.set(pending.get() - 1);
                continue;
            };
            match t.web_view.clone() {
                Some(wv) => {
                    let collected = collected.clone();
                    let pending = pending.clone();
                    let finish = finish.clone();
                    webview::extract_page_context_js(&wv, move |ctx| {
                        let text: String = ctx.text.chars().take(6000).collect();
                        collected.borrow_mut().push(format!("# {}\n{}\n\n{}", ctx.title, ctx.url, text));
                        pending.set(pending.get() - 1);
                        if pending.get() == 0 {
                            // WebKit calls back on the main thread, outside the controller borrow
                            finish();
                        }
                    });
                }
                None => {
                    collected.borrow_mut().push(format!("# {}\n{}\n(asleep — title only)", t.title, t.url));
                    pending.set(pending.get() - 1);
                }
            }
        }
        if pending.get() == 0 {
            let text = collected.borrow().join("\n\n---\n\n");
            self.run_tabs_prompt(text);
        }
    }

    fn run_tabs_prompt(&mut self, pages: String) {
        let cli_id = self.assistant_for("summary");
        let mut cfg = self.config.ai.clone();
        cfg.include_page_text = false;
        let prompt = format!(
            "Summarize these browser tabs together. Start with the 3–5 most important takeaways across all of them, then one short line per tab.\n\n{pages}"
        );
        std::thread::spawn(move || {
            let result = ai_cli::run_ai_cli(&cli_id, &prompt, None, &cfg);
            DispatchQueue::main().exec_async(move || {
                with_controller(move |c| {
                    let h = c.web_viewport.bounds().size.height;
                    match result {
                        Ok(r) => c.ai_drawer.set_response("", &r.output, None, h),
                        Err(e) => c.ai_drawer.set_response("", &e, None, h),
                    }
                });
            });
        });
    }

    /// Asks the assistant to sort the current space's tabs into named groups with Lucide icons.
    fn ai_organize_tabs(&mut self) {
        let cur = self.config.current_space.clone();
        let list: Vec<(String, String, String)> = self
            .tabs
            .iter()
            .filter(|t| t.space_id == cur && !t.pinned)
            .map(|t| (t.id.clone(), t.title.clone(), host_of(&t.url)))
            .collect();
        if list.len() < 2 {
            return;
        }
        self.set_side_panel(Some(SideKind::Ai));
        self.ai_drawer.set_busy("Organize my tabs");
        let lines: String = list.iter().enumerate().map(|(i, (_, t, h))| format!("{i}. {t} ({h})\n")).collect();
        let prompt = format!(
            "Group these browser tabs into 2–5 groups. Reply with ONLY a JSON array like \
             [{{\"name\":\"Work\",\"icon\":\"briefcase\",\"tabs\":[0,2]}}] — icon must be a Lucide icon name. Tabs:\n{lines}"
        );
        let cli_id = self.assistant_for("organize");
        let mut cfg = self.config.ai.clone();
        cfg.include_page_text = false;
        let ids: Vec<String> = list.into_iter().map(|(id, _, _)| id).collect();
        std::thread::spawn(move || {
            let result = ai_cli::run_ai_cli(&cli_id, &prompt, None, &cfg);
            DispatchQueue::main().exec_async(move || {
                with_controller(move |c| c.apply_tab_organization(result.map(|r| r.output), ids));
            });
        });
    }

    fn apply_tab_organization(&mut self, output: Result<String, String>, ids: Vec<String>) {
        let h = self.web_viewport.bounds().size.height;
        let text = match output {
            Ok(t) => t,
            Err(e) => {
                self.ai_drawer.set_response("", &e, None, h);
                return;
            }
        };
        let json = text.find('[').and_then(|s| text.rfind(']').map(|e| &text[s..=e])).unwrap_or("");
        let Ok(groups) = serde_json::from_str::<Vec<serde_json::Value>>(json) else {
            self.ai_drawer.set_response("", "The assistant didn't return groups I could use. Try again.", None, h);
            return;
        };
        let mut summary = Vec::new();
        for g in groups {
            let name = g["name"].as_str().unwrap_or("Group").to_string();
            let rec = self.create_tab_group(&name);
            let icon = g["icon"].as_str().filter(|i| icons::exists(i)).map(String::from);
            let _ = self.update_tab_group(&rec.id, None, None, icon);
            let mut n = 0;
            for idx in g["tabs"].as_array().cloned().unwrap_or_default() {
                if let Some(id) = idx.as_u64().and_then(|i| ids.get(i as usize)) {
                    self.assign_tab_group(id, Some(rec.id.clone()));
                    n += 1;
                }
            }
            summary.push(format!("{name} — {n} tabs"));
        }
        self.ai_drawer.set_response("", &format!("Organized into:\n{}", summary.join("\n")), None, h);
        self.persist_session();
        self.rebuild_tab_strip();
    }
}

fn urlencoding_decode(s: &str) -> String {
    url::form_urlencoded::parse(format!("x={s}").as_bytes()).next().map(|(_, v)| v.to_string()).unwrap_or_default()
}

// ---- Tabs on the side -----------------------------------------------------------------------

impl BrowserController {
    /// Slim left column: pinned icons, groups (colored icon + name) with their tabs, + New tab.
    fn rebuild_side_tabs(&mut self) {
        let mtm = self.mtm;
        let w = SIDE_TABS_WIDTH;
        let target_obj: Retained<VeloxActionTarget> = self.action_target.clone();
        let cur = self.config.current_space.clone();
        let mut views: Vec<Retained<NSView>> = Vec::new();
        let mut y: CGFloat = 4.0;
        const ROW: CGFloat = 30.0;

        // Pinned: icon grid
        let pinned: Vec<usize> = self.tabs.iter().enumerate().filter(|(_, t)| t.pinned && t.space_id == cur).map(|(i, _)| i).collect();
        if !pinned.is_empty() {
            let per_row = 6;
            for (n, &ti) in pinned.iter().enumerate() {
                let t = &self.tabs[ti];
                let tag = self.tab_btn_ids.len() as isize;
                self.tab_btn_ids.push(t.id.clone());
                let x = 6.0 + (n % per_row) as CGFloat * 36.0;
                let yy = y + (n / per_row) as CGFloat * 36.0;
                let b = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(x, yy), CGSize::new(32.0, 32.0)));
                b.setBordered(false);
                b.setTitle(&NSString::from_str(""));
                b.setTag(tag);
                match self.favicons.get(&host_of(&t.url)) {
                    Some(img) => b.setImage(Some(img)),
                    None => b.setImage(icons::icon("globe", 15.0).as_deref()),
                }
                if self.active_tab_id.as_deref() == Some(t.id.as_str()) {
                    theme::style_view_layer(&b, Some(&self.palette.muted_bg), None, 8.0);
                }
                b.setToolTip(Some(&NSString::from_str(&t.title)));
                unsafe {
                    b.setTarget(Some(&target_obj));
                    b.setAction(Some(sel!(onSelectTab:)));
                    b.setMenu(Some(&self.tab_menu(tag as usize, t)));
                }
                if self.agent.controls(&t.id) {
                    crate::agent_overlay::add_tab_dot(&b, 1.0);
                }
                views.push(b.into_super().into_super());
            }
            y += ((pinned.len() + per_row - 1) / per_row) as CGFloat * 36.0 + 8.0;
        }

        // Order: same as the switcher (groups in place)
        let order = self.tab_display_order();
        let mut current_group: Option<String> = None;
        let mut group_start_y: CGFloat = 0.0;
        let mut group_color: Option<String> = None;
        let flush_group = |views: &mut Vec<Retained<NSView>>, color: &Option<String>, from: CGFloat, to: CGFloat, is_dark: bool| {
            if let Some(hex) = color {
                let bg = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(4.0, from), CGSize::new(w - 8.0, to - from)));
                theme::gradient_fill(
                    &bg,
                    &group_editor::hex_color(hex, if is_dark { 0.22 } else { 0.12 }),
                    &group_editor::hex_color(hex, if is_dark { 0.05 } else { 0.03 }),
                    10.0,
                );
                views.insert(0, bg);
            }
        };
        let pair = self.split_pair.clone().filter(|(l,r)|self.tabs.iter().all(|t|!t.pinned || (&t.id!=l && &t.id!=r)));
        let mut drawn=false;
        for ti in order {
            let t = &self.tabs[ti];
            if let Some((l,r))=pair.as_ref().filter(|(l,r)|t.id==*l || t.id==*r) {
                if !drawn {
                    views.push(self.split_chip(l,r,CGRect::new(CGPoint::new(6.,y),CGSize::new(w-12.,ROW))));
                    y+=ROW+2.;
                    drawn=true;
                }
                continue;
            }
            if t.pinned {
                continue;
            }
            if t.group_id != current_group {
                flush_group(&mut views, &group_color, group_start_y, y, self.palette.is_dark);
                group_color = None;
                current_group = t.group_id.clone();
                if let Some(gi) = t.group_id.as_ref().and_then(|g| self.groups.iter().position(|x| &x.id == g)) {
                    let g = self.groups[gi].clone();
                    y += 4.0;
                    group_start_y = y;
                    let tag = self.group_btn_ids.len() as isize;
                    self.group_btn_ids.push(g.id.clone());
                    let color = group_editor::hex_color(&g.color, 1.0);
                    let b = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(8.0, y), CGSize::new(w - 16.0, ROW)));
                    b.setBordered(false);
                    b.setTag(tag);
                    b.setAlignment(objc2_app_kit::NSTextAlignment::Left);
                    b.setImage(icons::icon(&g.icon, 15.0).as_deref());
                    b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
                    b.setImageHugsTitle(true);
                    b.setContentTintColor(Some(&color));
                    b.setAttributedTitle(&colored_title(&format!(" {}", g.name), &color, &theme::font_semibold(12.5)));
                    unsafe {
                        b.setTarget(Some(&target_obj));
                        b.setAction(Some(sel!(onToggleGroupBtn:)));
                        b.setMenu(Some(&self.group_menu(gi, &g)));
                    }
                    views.push(b.into_super().into_super());
                    y += ROW;
                    group_color = Some(g.color.clone());
                    if g.collapsed && self.active_tab_id.as_deref() != Some(t.id.as_str()) {
                        continue;
                    }
                }
            } else if let Some(g) = t.group_id.as_ref().and_then(|g| self.groups.iter().find(|x| &x.id == g)) {
                if g.collapsed && self.active_tab_id.as_deref() != Some(t.id.as_str()) {
                    continue;
                }
            }
            let indent = if t.group_id.is_some() { 14.0 } else { 0.0 };
            let is_active = self.active_tab_id.as_deref() == Some(t.id.as_str());
            let tag = self.tab_btn_ids.len() as isize;
            self.tab_btn_ids.push(t.id.clone());
            let row = crate::tab_chip::TabChip::new(mtm, CGRect::new(CGPoint::new(6.0 + indent, y), CGSize::new(w - 12.0 - indent, ROW)), is_active);
            if is_active {
                theme::style_view_layer(&row, Some(&self.palette.elevated_bg.colorWithAlphaComponent(0.85)), None, 8.0);
            }
            let title = if t.title.trim().is_empty() { short_host_or_title(&t.url) } else { t.title.clone() };
            let b = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(6.0, 0.0), CGSize::new(w - 12.0 - indent - 28.0, ROW)));
            b.setBordered(false);
            b.setTag(tag);
            b.setAlignment(objc2_app_kit::NSTextAlignment::Left);
            b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
            b.setImageHugsTitle(true);
            match self.favicons.get(&host_of(&t.url)) {
                Some(img) => b.setImage(Some(img)),
                None => {
                    b.setImage(icons::icon("globe", 14.0).as_deref());
                    b.setContentTintColor(Some(&self.palette.text_tertiary));
                }
            }
            let color = if is_active { &self.palette.text_primary } else { &self.palette.text_secondary };
            let short: String = if title.chars().count() > 26 { title.chars().take(25).collect::<String>() + "…" } else { title.clone() };
            let font = if is_active { theme::font_medium(12.5) } else { theme::font_regular(12.5) };
            b.setAttributedTitle(&colored_title(&format!("  {short}"), color, &font));
            b.setToolTip(Some(&NSString::from_str(&title)));
            if t.web_view.is_none() {
                b.setAlphaValue(0.72);
            }
            unsafe {
                b.setTarget(Some(&target_obj));
                b.setAction(Some(sel!(onSelectTab:)));
                b.setMenu(Some(&self.tab_menu(tag as usize, t)));
            }
            row.addSubview(&b);
            self.tab_title_buttons.insert(t.id.clone(), b);
            {
                let x = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(w - 12.0 - indent - 26.0, 6.0), CGSize::new(18.0, 18.0)));
                x.setBordered(false);
                x.setTitle(&NSString::from_str(""));
                x.setTag(tag);
                x.setImage(icons::icon("x", 12.0).as_deref());
                x.setContentTintColor(Some(&self.palette.text_tertiary));
                unsafe {
                    x.setTarget(Some(&target_obj));
                    x.setAction(Some(sel!(onCloseTabBtn:)));
                }
                crate::hover::attach(&x);
                row.set_close_button(&x);
                row.addSubview(&x);
            }
            if self.agent.controls(&t.id) {
                crate::agent_overlay::add_tab_dot(&row, 23.0);
            }
            views.push(objc2::rc::Retained::into_super(row));
            y += ROW + 2.0;
        }
        flush_group(&mut views, &group_color, group_start_y, y, self.palette.is_dark);

        // + New tab
        y += 6.0;
        let add = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new(12.0, y), CGSize::new(w - 24.0, ROW)));
        add.setBordered(false);
        add.setAlignment(objc2_app_kit::NSTextAlignment::Left);
        add.setImage(icons::icon("plus", 14.0).as_deref());
        add.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
        add.setImageHugsTitle(true);
        add.setContentTintColor(Some(&self.palette.text_tertiary));
        add.setAttributedTitle(&colored_title("  New tab", &self.palette.text_tertiary, &theme::font_regular(12.5)));
        unsafe {
            add.setTarget(Some(&target_obj));
            add.setAction(Some(sel!(onNewTab:)));
            crate::hover::attach(&add);
        }
        views.push(add.into_super().into_super());
        y += ROW + 8.0;

        let doc = crate::settings::flipped_view(mtm, CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, y)));
        for v in views {
            doc.addSubview(&v);
        }
        self.side_scroll.setDocumentView(Some(&doc));
        self.request_missing_favicons();
    }
}

// ---- Mini player ---------------------------------------------------------------------------------

pub fn on_mini_return() {
    with_controller(|c| c.close_mini(true));
}

pub fn on_mini_hover(on: bool) {
    with_controller(|c| {
        if let Some(m) = c.mini.as_ref() {
            m.set_hover(on);
        }
        if on {
            c.mini_control("state");
        }
    });
}

impl BrowserController {
    /// Mini player for the tab that's playing (else the active tab); toggles off if open.
    fn toggle_mini_for_best_tab(&mut self) {
        if self.mini.is_some() {
            self.close_mini(true);
            return;
        }
        let id = self
            .tabs
            .iter()
            .find(|t| t.audible && t.web_view.is_some())
            .map(|t| t.id.clone())
            .or_else(|| self.active_tab_id.clone());
        if let Some(id) = id {
            self.open_mini(&id);
        }
    }

    fn open_mini(&mut self, tab_id: &str) {
        if self.mini.as_ref().is_some_and(|m| m.tab_id == tab_id) {
            return;
        }
        self.close_mini(false);
        let Some(wv) = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| t.web_view.clone()) else { return };
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let mini = crate::mini_player::MiniPlayer::open(self.mtm, tab_id, wv.clone(), &target);
        webview::run_js_void(&wv, &crate::mini_player::mini_js(true));
        self.mini = Some(mini);
        if self.active_tab_id.as_deref() == Some(tab_id) {
            self.show_mini_placeholder();
        }
        self.rebuild_tab_strip();
    }

    /// `return_to_tab`: bring the video back into its tab and show it; else just close (video keeps its tab).
    fn close_mini(&mut self, return_to_tab: bool) {
        let Some(m) = self.mini.take() else { return };
        let (tab_id, wv) = m.close();
        webview::run_js_void(&wv, &crate::mini_player::mini_js(false));
        if let Some(p) = self.mini_placeholder.take() {
            p.removeFromSuperview();
        }
        if return_to_tab {
            if self.active_tab_id.as_deref() != Some(tab_id.as_str()) {
                self.activate_tab(&tab_id);
            }
            self.window.makeKeyAndOrderFront(None);
            #[allow(deprecated)]
            NSApplication::sharedApplication(self.mtm).activateIgnoringOtherApps(true);
        } else {
            unsafe { wv.pauseAllMediaPlaybackWithCompletionHandler(None) };
        }
        if self.active_tab_id.as_deref() == Some(tab_id.as_str()) {
            wv.setFrame(self.web_viewport.bounds());
            wv.setAutoresizingMask(
                objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            self.web_viewport.addSubview(&wv);
        }
        self.rebuild_tab_strip();
    }

    fn mini_control(&mut self, action: &str) {
        let Some(wv) = self.mini.as_ref().map(|m| m.web_view.clone()) else { return };
        webview::eval_js_string(&wv, &crate::mini_player::control_js(action), |res| {
            let Ok(raw) = res else { return };
            let json = serde_json::from_str::<String>(&raw).unwrap_or(raw);
            with_controller(|c| {
                if let Some(m) = c.mini.as_ref() {
                    m.update(&json);
                }
            });
        });
    }

    fn show_mini_placeholder(&mut self) {
        if self.mini_placeholder.is_some() {
            return;
        }
        let mtm = self.mtm;
        let b = self.web_viewport.bounds();
        let v = NSView::initWithFrame(NSView::alloc(mtm), b);
        v.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
        theme::style_view_layer(&v, Some(&self.palette.window_bg), None, 0.0);
        let icon = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new((b.size.width - 40.0) / 2.0, b.size.height / 2.0 + 20.0), CGSize::new(40.0, 40.0)));
        icon.setBordered(false);
        icon.setTitle(&NSString::from_str(""));
        icon.setImage(icons::icon("picture-in-picture", 26.0).as_deref());
        icon.setContentTintColor(Some(&self.palette.text_tertiary));
        icon.setEnabled(false);
        let label = NSTextField::labelWithString(&NSString::from_str("Playing in the mini player"), mtm);
        label.setFont(Some(&theme::font_medium(15.0)));
        label.setTextColor(Some(&self.palette.text_secondary));
        label.setAlignment(objc2_app_kit::NSTextAlignment::Center);
        label.setFrame(CGRect::new(CGPoint::new(0.0, b.size.height / 2.0 - 10.0), CGSize::new(b.size.width, 20.0)));
        let back = NSButton::initWithFrame(NSButton::alloc(mtm), CGRect::new(CGPoint::new((b.size.width - 140.0) / 2.0, b.size.height / 2.0 - 52.0), CGSize::new(140.0, 30.0)));
        back.setBordered(false);
        back.setAttributedTitle(&colored_title("Bring it back", &self.palette.accent, &theme::font_medium(13.0)));
        unsafe {
            back.setTarget(Some(&*self.action_target));
            back.setAction(Some(sel!(onMiniReturn:)));
        }
        for sub in [&icon as &NSView, &label, &back] {
            sub.setAutoresizingMask(
                objc2_app_kit::NSAutoresizingMaskOptions::ViewMinXMargin
                    | objc2_app_kit::NSAutoresizingMaskOptions::ViewMaxXMargin
                    | objc2_app_kit::NSAutoresizingMaskOptions::ViewMinYMargin
                    | objc2_app_kit::NSAutoresizingMaskOptions::ViewMaxYMargin,
            );
            v.addSubview(sub);
        }
        self.web_viewport.addSubview(&v);
        self.mini_placeholder = Some(v);
    }
}

// ---- Dock AI usage card ---------------------------------------------------------------------

pub fn on_dock_hover(tag: isize, entered: bool) {
    if !crate::dock::AI_TAGS.contains(&tag) {
        return;
    }
    with_controller(|c| {
        if entered {
            c.show_usage_tip(tag);
        } else if !c.usage_tip_pinned {
            c.hide_usage_tip();
        }
    });
}

impl BrowserController {
    fn show_usage_tip(&mut self, tag: isize) {
        if let Some(t) = self.usage_tip.take() {
            t.view.removeFromSuperview();
        }
        let Some(root) = self.window.contentView() else { return };
        let Some(anchor) = self.dock.anchor(tag, &root) else { return };
        let usage = self.usage_data.get(tag as usize);
        self.usage_tip = Some(crate::dock::UsageTip::show(self.mtm, &root, anchor, tag, usage, &self.palette));
        if self.usage_fetched.is_none_or(|t| t.elapsed().as_secs() > 120) {
            self.refresh_usage();
        }
    }

    fn hide_usage_tip(&mut self) {
        self.usage_tip_pinned = false;
        if let Some(t) = self.usage_tip.take() {
            t.hide();
        }
    }
}

/// Messages from the AI chat page (`assets/chat.html`).
pub fn on_chat_message(json: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let kind = v["kind"].as_str().unwrap_or("");
    match kind {
        "ready" => { with_controller(|c| c.ai_drawer.on_ready()); }
        "send" => {
            let text = v["text"].as_str().unwrap_or("").trim().to_string();
            if !text.is_empty() {
                with_controller(|c| c.run_ai_in_drawer(text.clone(), text.clone()));
            }
        }
        "stop" => { with_controller(|c| c.stop_ai_in_drawer()); }
        "retry" => { with_controller(|c| c.retry_ai_in_drawer()); }
        "new" => { with_controller(|c| c.ai_drawer.new_chat()); }
        "close" => { with_controller(|c| c.set_side_panel(None)); }
        "toggle-context" => {
            with_controller(|c| {
                c.config.ai.include_page_text = c.ai_drawer.toggle_context(&c.palette);
                let _ = c.config.save(&velox_core::config_path());
            });
        }
        "apply-css" => { with_controller(|c| c.apply_ai_generated_focus_mod()); }
        "copy" => {
            let text = v["text"].as_str().unwrap_or("");
            let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
            pb.clearContents();
            unsafe { pb.setString_forType(&NSString::from_str(text), objc2_app_kit::NSPasteboardTypeString) };
        }
        "open" => {
            let url = v["url"].as_str().unwrap_or("").to_string();
            if url.starts_with("http") {
                with_controller(|c| {
                    c.open_tab(Some(url.clone()), None, true);
                });
            }
        }
        "suggest" => {
            let (prompt, label) = match v["which"].as_str().unwrap_or("") {
                "summarize" => ("Summarize this page concisely in 5 clear bullet points.", "Summarize this page"),
                "keypoints" => ("Extract the key facts, decisions, and actionable takeaways from this page.", "Key points"),
                _ => (
                    "Generate a clean CSS snippet inside a ```css ... ``` block that hides distracting sidebars, ads, upsells, and recommendation clutter on this website while keeping the primary content readable. Briefly say what it hides.",
                    "Make a calmer style for this site",
                ),
            };
            { with_controller(|c| c.run_ai_in_drawer(prompt.to_string(), label.to_string())); }
        }
        "pick-model" => {
            // Pop the menu outside the controller borrow (menus run a nested event loop)
            let x = v["x"].as_f64().unwrap_or(16.0);
            let y = v["y"].as_f64().unwrap_or(40.0);
            let mut pair = None;
            with_controller(|c| pair = Some((c.ai_drawer.model_menu.clone(), c.ai_drawer.web.clone())));
            if let Some((menu, web)) = pair {
                let flipped: bool = unsafe { msg_send![&*web, isFlipped] };
                let h = web.bounds().size.height;
                let pt = CGPoint::new(x, if flipped { y } else { h - y });
                let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, pt, Some(&web));
            }
        }
        _ => {}
    }
}

/// Closes the tab behind a top-bar tag (middle-click on a tab).
pub fn close_tab_at(tag: isize) {
    with_controller(|c| {
        if let Some(id) = c.tab_btn_ids.get(tag as usize).cloned() {
            c.close_tab(&id);
        }
    });
}

/// Messages from the velox://settings page (origin checked by the bridge).
pub fn on_settings_message(_wv: &WKWebView, json: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    match v["kind"].as_str().unwrap_or("") {
        "provider" | "release-check" | "setup-t3" | "provider-dock" | "rescan" | "setup-library" | "setup-finish" => {
            with_controller(|c| c.provider_action(_wv,&v));
        }
        "settings-ready" => {
            with_controller(|c| c.push_settings_state());
        }
        "settings-set" => {
            let path = v["path"].as_str().unwrap_or("").to_string();
            let value = v["value"].clone();
            with_controller(|c| c.apply_settings_change(&path, value));
        }
        "space-link-repo" => {
            let id = v["space"].as_str().unwrap_or("").to_string();
            let github = v["github"].as_str().unwrap_or("").chars().take(300).collect::<String>();
            let path = v["path"].as_str().unwrap_or("").chars().take(1000).collect::<String>();
            with_controller(|c| {
                if c.config.spaces.iter().any(|s| s.id == id && s.id != "private") {
                    c.link_space_repo(id, github, path);
                }
            });
        }
        "settings-icon-search" => {
            let q: String = v["q"].as_str().unwrap_or("").chars().take(60).collect();
            let icons: Vec<serde_json::Value> = crate::icons::search(&q, 96)
                .into_iter()
                .filter_map(|name| crate::icons::body(name).map(|b| serde_json::json!({ "name": name, "body": b })))
                .collect();
            let reply = serde_json::json!({ "q": q, "icons": icons }).to_string();
            with_controller(|c| {
                for t in &c.tabs {
                    if crate::settings_page::is_settings_url(&t.url) {
                        if let Some(ref wv) = t.web_view {
                            webview::run_js_void(wv, &format!("window.veloxSettings && veloxSettings.icons && veloxSettings.icons({reply})"));
                        }
                    }
                }
            });
        }
        "settings-space-delete" => {
            let id = v["space"].as_str().unwrap_or("").to_string();
            with_controller(|c| {
                if id != "default" && id != "private" {
                    c.delete_space(&id);
                }
                c.push_settings_state();
            });
        }
        "space-unlink-repo" => {
            let id = v["space"].as_str().unwrap_or("").to_string();
            with_controller(|c| {
                if let Some(space) = c.config.spaces.iter_mut().find(|s| s.id == id) {
                    space.repo = Default::default();
                    let _ = c.config.save(&velox_core::config_path());
                }
                c.push_settings_state();
                c.refresh_project();
            });
        }
        "settings-clear-history" => {
            with_controller(|c| {
                let _ = match v["range"].as_str().unwrap_or("") {
                    "hour" => c.storage.delete_history_since(now_unix() - 3600),
                    "today" => {
                        use chrono::TimeZone;
                        let today = chrono::Local::now().date_naive().and_hms_opt(0, 0, 0);
                        let since = today
                            .and_then(|t| chrono::Local.from_local_datetime(&t).single())
                            .map(|t| t.timestamp())
                            .unwrap_or(now_unix() - 86_400);
                        c.storage.delete_history_since(since)
                    }
                    _ => c.storage.clear_history(),
                };
                c.refresh_history_panel();
            });
        }
        _ => {}
    }
}

// ---- Read later, start page, quick actions ------------------------------------------------

impl BrowserController {
    /// Switches to an open velox:// page (same path) or opens it.
    fn open_velox_page(&mut self, url: &str) {
        if self.config.current_space=="private" {self.show_toast("Leave private browsing to open this page");return;}
        let base = url.split('#').next().unwrap_or(url);
        if let Some(id) = self
            .tabs
            .iter()
            .find(|t| t.url.split('#').next() == Some(base) && t.space_id == self.config.current_space)
            .map(|t| t.id.clone())
        {
            self.activate_tab(&id);
            if url.contains('#') {
                self.navigate_tab(&id, url);
            }
        } else {
            self.open_tab(Some(url.to_string()), None, true);
        }
    }

    /// ⌘D: keep the page's text in Read later (with an AI summary), then close the tab.
    fn save_read_later(&mut self) {
        let Some(idx) = self.active_tab_idx() else { return };
        let tab = &self.tabs[idx];
        if !tab.url.starts_with("http") {
            return;
        }
        let tab_id = tab.id.clone();
        let Some(wv) = tab.web_view.clone() else {
            // Sleeping tab: save what we know
            let (url, title) = (tab.url.clone(), tab.title.clone());
            let _ = self.storage.later_add(&url, &title, &host_of(&url), "");
            self.close_tab(&tab_id);
            self.show_toast("Saved to Read later");
            self.push_page_states();
            return;
        };
        webview::extract_page_context_js(&wv, move |ctx| {
            let tab_id = tab_id.clone();
            with_controller(move |c| {
                let host = host_of(&ctx.url).trim_start_matches("www.").to_string();
                let Ok(id) = c.storage.later_add(&ctx.url, &ctx.title, &host, &ctx.text) else { return };
                c.close_tab(&tab_id);
                c.show_toast("Saved to Read later");
                c.push_page_states();
                // Two-sentence summary in the background, if an assistant is installed
                if c.config.ai.auto_summary && ctx.text.len() > 400 && !c.discovered_clis.is_empty() {
                    let cli = c.assistant_for("summary");
                    let mut cfg = c.config.ai.clone();
                    cfg.include_page_text = true;
                    std::thread::spawn(move || {
                        let r = ai_cli::run_ai_cli(
                            &cli,
                            "In two short sentences, say what this article is about and why it might be worth reading. Plain text, no preamble.",
                            Some(&ctx),
                            &cfg,
                        );
                        if let Ok(r) = r {
                            let summary = r.output.trim().to_string();
                            DispatchQueue::main().exec_async(move || {
                                with_controller(|c| {
                                    c.storage.later_set_summary(id, &summary);
                                    c.push_page_states();
                                });
                            });
                        }
                    });
                }
            });
        });
    }

    /// Main content → Markdown on the clipboard.
    fn copy_page_markdown(&mut self) {
        let Some(wv) = self.active_webview() else { return };
        let js = r#"(() => {
  const root = document.querySelector('article, main, [role=main]') || document.body;
  const out = [];
  const inline = n => { let s = '';
    for (const c of n.childNodes) {
      if (c.nodeType === 3) { s += c.textContent.replace(/\s+/g, ' '); continue; }
      if (c.nodeType !== 1 || getComputedStyle(c).display === 'none') continue;
      const t = c.tagName;
      if (t === 'A' && c.href) s += '[' + inline(c).trim() + '](' + c.href + ')';
      else if (t === 'STRONG' || t === 'B') s += '**' + inline(c).trim() + '**';
      else if (t === 'EM' || t === 'I') s += '*' + inline(c).trim() + '*';
      else if (t === 'CODE') s += '`' + c.textContent + '`';
      else if (t === 'BR') s += '\n';
      else if (t === 'IMG') s += c.alt ? '![' + c.alt + '](' + c.src + ')' : '';
      else s += inline(c);
    } return s; };
  const block = n => {
    for (const c of n.children) {
      if (getComputedStyle(c).display === 'none' || /^(NAV|ASIDE|FOOTER|SCRIPT|STYLE|NOSCRIPT|FORM|BUTTON)$/.test(c.tagName)) continue;
      const t = c.tagName;
      if (/^H[1-6]$/.test(t)) out.push('#'.repeat(+t[1]) + ' ' + inline(c).trim());
      else if (t === 'P') { const x = inline(c).trim(); if (x) out.push(x); }
      else if (t === 'UL' || t === 'OL') { let i = 1; const items = [...c.children].filter(li => li.tagName === 'LI').map(li => (t === 'OL' ? (i++) + '. ' : '- ') + inline(li).trim()); if (items.length) out.push(items.join('\n')); }
      else if (t === 'PRE') out.push('```\n' + c.innerText.replace(/\n$/, '') + '\n```');
      else if (t === 'BLOCKQUOTE') out.push(inline(c).trim().split('\n').map(l => '> ' + l).join('\n'));
      else if (t === 'IMG') { if (c.alt) out.push('![' + c.alt + '](' + c.src + ')'); }
      else if (t === 'TABLE') { const rows = [...c.querySelectorAll('tr')].map(r => '| ' + [...r.children].map(td => inline(td).trim().replace(/\|/g, '\\|')).join(' | ') + ' |'); if (rows.length) { const n = (rows[0].match(/\|/g) || []).length - 1; rows.splice(1, 0, '|' + ' --- |'.repeat(n)); out.push(rows.join('\n')); } }
      else block(c);
    } };
  block(root);
  return '# ' + document.title + '\n\n' + location.href + '\n\n' + out.join('\n\n').replace(/\n{3,}/g, '\n\n');
})()"#;
        webview::eval_js_string(&wv, js, |res| {
            let Some(md) = res.ok().and_then(|raw| serde_json::from_str::<String>(&raw).ok()) else { return };
            let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
            pb.clearContents();
            unsafe { pb.setString_forType(&NSString::from_str(&md), objc2_app_kit::NSPasteboardTypeString) };
            with_controller(|c| c.show_toast("Copied as Markdown"));
        });
    }

    /// macOS share sheet for the current page's link (Messages, Mail, AirDrop, Notes…).
    fn share_link(&mut self) {
        let Some(url) = self.active_tab_idx().map(|i| self.tabs[i].url.clone()) else { return };
        let Some(nsurl) = NSURL::URLWithString(&NSString::from_str(&url)) else { return };
        let items = objc2_foundation::NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(nsurl))]);
        let picker = unsafe { objc2_app_kit::NSSharingServicePicker::initWithItems(<objc2_app_kit::NSSharingServicePicker as objc2::AnyThread>::alloc(), &items) };
        let anchor = self.btn_ai.clone();
        let rect = anchor.bounds();
        picker.showRelativeToRect_ofView_preferredEdge(rect, &anchor, objc2_foundation::NSRectEdge::MinY);
    }

    /// Re-renders every open Read later / start page.
    fn push_page_states(&mut self) {
        let has = |h: &str| self.tabs.iter().any(|t| t.url.starts_with(h) && t.web_view.is_some());
        if has(crate::settings_page::LATER_URL) {
            let js = format!("window.veloxPage && veloxPage.load({})", self.later_state());
            self.run_on_pages(crate::settings_page::LATER_URL, &js);
        }
        if has(crate::settings_page::START_URL) {
            let js = format!("window.veloxPage && veloxPage.load({})", self.start_state());
            self.run_on_pages(crate::settings_page::START_URL, &js);
        }
    }

    fn run_on_pages(&self, prefix: &str, js: &str) {
        for t in self.tabs.iter().filter(|t| t.space_id == self.config.current_space && t.space_id != "private" && t.url.starts_with(prefix)) {
            if let Some(ref wv) = t.web_view {
                webview::run_js_void(wv, js);
            }
        }
    }

    fn later_state(&self) -> serde_json::Value {
        serde_json::json!({ "folders":self.storage.favorite_folders(), "favorites": self.storage.list_favorites(), "history": self.storage.search_history("", 500).unwrap_or_default(), "items": self.storage.later_list(), "dark": self.palette.is_dark, "accent": self.config.appearance.accent_hex })
    }

    fn start_state(&self) -> serde_json::Value {
        let name = objc2_foundation::NSFullUserName().to_string();
        let first = name.split_whitespace().next().unwrap_or("").to_string();
        let usage: Vec<serde_json::Value> = ["Claude", "Gemini", "ChatGPT"]
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                let u = self.usage_data.get(i)?;
                let used = crate::dock::usage_used(Some(u))?;
                let reset = u.windows.iter().max_by(|a, b| a.used_pct.total_cmp(&b.used_pct)).and_then(|w| w.resets_at.clone());
                let color = match i { 0 => "#D97757", 1 => "#7B6CF0", _ if self.palette.is_dark => "#ECECEC", _ => "#0D0D0D" };
                let windows: Vec<_> = u.windows.iter().filter(|w| w.label == "5 hours" || w.label == "Week")
                    .map(|w| serde_json::json!({ "label": if w.label == "5 hours" { "5h" } else { "Week" }, "used": w.used_pct.round() }))
                    .collect();
                Some(serde_json::json!({ "name": n, "used": (used * 100.0).round(), "reset": reset, "color": color, "logo": crate::dock::brand_svg(i), "windows": windows }))
            })
            .collect();
        let mut recent: Vec<_> = self.tabs.iter().filter(|t| t.space_id == self.config.current_space && t.space_id != "private" && t.url.starts_with("http") && !self.agent.isolated(&t.id)).collect();
        recent.sort_by_key(|t|std::cmp::Reverse(t.last_active_unix));
        let recent: Vec<_> = recent.iter().take(3).map(|t|serde_json::json!({"id":t.id,"title":if t.title.is_empty() {host_of(&t.url)} else {t.title.clone()}})).collect();
        let later: Vec<_> = self.storage.later_list().into_iter().filter(|l| !l.read).take(3).collect();
        serde_json::json!({
            "recent": recent,
            "project": self.preview_checkout().is_some(),
            "preview": self.preview_summary(),
            "pin": self.last_pinned_chat().map(|p|p.name()),
            "widgets": self.continuity.widgets,
            "name": first,
            "dark": self.palette.is_dark,
            "accent": self.config.appearance.accent_hex,
            "engine": self.config.privacy.search_engine.display_name(),
            "usage": usage,
            "later": later,
            "laterCount": self.storage.later_unread_count(),
            "yt": self.brief_yt.as_ref().and_then(|(_, j)| serde_json::from_str::<serde_json::Value>(j).ok()),
            "x": self.brief_x.as_ref().and_then(|(_, j)| serde_json::from_str::<serde_json::Value>(j).ok()),
        })
    }

    /// Refreshes YouTube subscriptions + X unread for the start page (at most every 10 min).
    fn refresh_brief_data(&mut self) {
        let visible = |key: &str| self.continuity.widgets.as_ref().is_none_or(|list|list.iter().any(|k|k==key));
        let usage=visible("usage");
        let fresh = |v: &Option<(Instant, String)>| v.as_ref().is_some_and(|(t, _)| t.elapsed().as_secs() < 600);
        let yt=visible("youtube") && !fresh(&self.brief_yt);
        let x=visible("x") && !fresh(&self.brief_x);
        if self.brief_loading || (!yt && !x && (!usage || self.usage_fetched.is_some_and(|t|t.elapsed().as_secs()<120))) {
            return;
        }
        if self.config.current_space=="private" {return;}
        self.brief_loading = yt || x;
        if usage && self.usage_fetched.is_none_or(|t| t.elapsed().as_secs() > 120) {
            self.refresh_usage();
        }
        let Some(root) = self.window.contentView() else { return };
        if yt { crate::fetcher::fetch(&root, "https://www.youtube.com/robots.txt", crate::fetcher::YT_SUBS_JS, move |res| {
            with_controller(|c| {
                if !x { c.brief_loading=false; }
                c.brief_yt = Some((Instant::now(), res.unwrap_or_else(|| "null".into())));
                c.push_page_states();
            });
        }); }
        if x { crate::fetcher::fetch(&root, "https://x.com/robots.txt", crate::fetcher::X_BADGE_JS, |res| {
            with_controller(|c| {
                let data = res.unwrap_or_else(|| {
                    let mut old = c.brief_x.as_ref().and_then(|(_,s)|serde_json::from_str::<serde_json::Value>(s).ok()).filter(|v|v.get("updated").is_some()).unwrap_or_else(||serde_json::json!({}));
                    old["stale"] = true.into();
                    old.to_string()
                });
                c.brief_x = Some((Instant::now(), data));
                c.brief_loading = false;
                c.push_page_states();
            });
        }); }
    }

    /// Opens the start page on the first launch of the day.
    fn maybe_morning_brief(&mut self) {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        if self.config.current_space == "private" || !self.config.appearance.morning_brief || self.config.last_brief_day == today {
            return;
        }
        self.config.last_brief_day = today;
        let _ = self.config.save(&velox_core::config_path());
        self.open_velox_page(crate::settings_page::START_URL);
    }
}

/// Messages from velox://later and velox://start (origin checked by the bridge).
pub fn on_page_message(wv: &WKWebView, host: &str, json: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let kind = v["kind"].as_str().unwrap_or("").to_string();
    let wv_ptr = wv as *const WKWebView as usize;
    let host = host.to_string();
    with_controller(move |c| {
        let tab_id = c.tabs.iter().find(|t| t.web_view.as_ref().is_some_and(|w| Retained::as_ptr(w) as usize == wv_ptr)).map(|t| t.id.clone());
        if c.config.current_space == "private" || !c.tabs.iter().any(|t| Some(&t.id)==tab_id.as_ref() && t.space_id==c.config.current_space && t.url.starts_with(&format!("velox://{host}"))) {return}
        match kind.as_str() {
            "widgets" if host=="start" => {
                if let Ok(prefs) = serde_json::from_value::<Vec<String>>(v["visible"].clone()) {
                    c.continuity.widgets = Some(prefs.into_iter().filter(|k|matches!(k.as_str(),"youtube"|"x"|"usage"|"later"|"recent")).take(5).collect());
                    let _ = std::fs::write(velox_core::data_dir().join("widgets.json"),serde_json::to_vec(&c.continuity.widgets).unwrap_or_default());
                    c.refresh_brief_data();
                    c.push_page_states();
                }
            }
            "resume" if host=="start" => {
                if let Some(id) = v["tab"].as_str().filter(|id|c.tabs.iter().any(|t| t.id==*id && t.space_id==c.config.current_space)) {c.activate_tab(id);}
            }
            "project-preview" if host=="start" => c.open_local_preview(),
            "project-chat" if host=="start" => {
                c.return_chat();
            }
            "move-favorite" if host=="later" => {
                if let (Some(url),Some(folder))=(v["url"].as_str(),v["folder"].as_str()) {
                    if c.storage.move_favorite(url,folder).is_ok() {c.push_page_states();}
                }
            }
            "remove-favorite" if host=="later" => {
                if let Some(url) = v["url"].as_str() {let _ = c.storage.remove_favorite(url); c.push_page_states();}
            }
            "import-favorites" if host=="later" => {
                let mut count=0;
                for item in v["items"].as_array().into_iter().flatten().take(5000) {
                    if let Some(url)=item["url"].as_str().filter(|s| library_url(s)) {
                        if !c.storage.is_favorite(url) && c.storage.add_favorite(url,&item["title"].as_str().unwrap_or("").chars().take(256).collect::<String>()).is_ok() {
                            if let Some(folder)=item["folder"].as_str() {let _=c.storage.move_favorite(url,folder);}
                            count+=1;
                        }
                    }
                }
                c.push_page_states();
                c.show_toast(&format!("Imported {count} favorites"));
            }
            "export-favorites" if host=="later" => c.export_favorites(),
            "page-ready" => {
                if host == "start" {
                    c.refresh_brief_data();
                }
                c.push_page_states();
            }
            "open" => {
                let url = v["url"].as_str().unwrap_or("").to_string();
                if let Some(id) = v["id"].as_i64() {
                    c.storage.later_set_read(id, true);
                }
                if url.starts_with("http") || url.starts_with("velox://") {
                    if v["newTab"].as_bool().unwrap_or(false) {
                        c.open_tab(Some(url), None, false);
                    } else if let Some(id) = tab_id {
                        c.navigate_tab(&id, &url);
                    }
                }
                c.push_page_states();
            }
            "later-read" => {
                if let Some(id) = v["id"].as_i64() {
                    c.storage.later_set_read(id, v["read"].as_bool().unwrap_or(true));
                    c.push_page_states();
                }
            }
            "later-remove" => {
                if let Some(id) = v["id"].as_i64() {
                    c.storage.later_remove(id);
                    c.push_page_states();
                }
            }
            "search" => {
                let q = v["q"].as_str().unwrap_or("").trim().to_string();
                if let (false, Some(id)) = (q.is_empty(), tab_id) {
                    c.navigate_tab(&id, &q);
                }
            }
            _ => {}
        }
    });
}

// ---- Drag a tab onto the page → split view ------------------------------------------------

struct TabDrag {
    tab_id: String,
    title: String,
    start: CGPoint,
    active: bool,
}

thread_local! {
    static TAB_DRAG: RefCell<Option<TabDrag>> = const { RefCell::new(None) };
    static DRAG_MONITOR: RefCell<Option<Retained<objc2::runtime::AnyObject>>> = const { RefCell::new(None) };
}

/// Mouse handling for tabs: a click selects as before; dragging a tab onto the page opens it
/// side by side. (Swallows the mouse-down on tab titles so the button doesn't start tracking.)
pub fn install_tab_drag_monitor() {
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
    let handler = block2::RcBlock::new(|ev: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let event = unsafe { ev.as_ref() };
        let p = event.locationInWindow();
        match event.r#type() {
            NSEventType::LeftMouseDown => {
                // A click in the other half of a split focuses that tab (and still reaches the page)
                with_controller(|c| {
                    if event.window(c.mtm).is_some_and(|w| std::ptr::eq(&*w, &*c.window)) {
                        c.focus_split_pane_at(p);
                    }
                });
                let flags = event.modifierFlags();
                if flags.intersects(NSEventModifierFlags::Control | NSEventModifierFlags::Command | NSEventModifierFlags::Shift | NSEventModifierFlags::Option)
                    || event.clickCount() > 1
                {
                    return ev.as_ptr();
                }
                let Some((id, title)) = with_controller(|c| {
                    c.hide_tab_preview();
                    let window = event.window(c.mtm)?;
                    std::ptr::eq(&*window, &*c.window).then(|| c.tab_title_at(p)).flatten()
                }).flatten() else { return ev.as_ptr() };
                TAB_DRAG.with(|d| *d.borrow_mut() = Some(TabDrag { tab_id: id, title, start: p, active: false }));
                std::ptr::null_mut()
            }
            NSEventType::LeftMouseDragged => {
                let state = TAB_DRAG.with(|d| {
                    let mut d = d.borrow_mut();
                    let drag = d.as_mut()?;
                    if !drag.active && ((p.x - drag.start.x).powi(2) + (p.y - drag.start.y).powi(2)).sqrt() > 6.0 {
                        drag.active = true;
                    }
                    Some((drag.active, drag.title.clone(), drag.tab_id.clone()))
                });
                match state {
                    Some((true, title, id)) => {
                        with_controller(|c| c.update_tab_drag(&id, &title, p));
                        std::ptr::null_mut()
                    }
                    Some((false, _, _)) => std::ptr::null_mut(),
                    None => ev.as_ptr(),
                }
            }
            NSEventType::LeftMouseUp => {
                let Some(drag) = TAB_DRAG.with(|d| d.borrow_mut().take()) else { return ev.as_ptr() };
                if drag.active {
                    with_controller(|c| c.finish_tab_drag(&drag.tab_id, p));
                } else {
                    with_controller(|c| c.click_tab(&drag.tab_id));
                }
                std::ptr::null_mut()
            }
            _ => ev.as_ptr(),
        }
    });
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::LeftMouseDown | NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp,
            &handler,
        )
    };
    DRAG_MONITOR.with(|m| *m.borrow_mut() = monitor);
}

impl BrowserController {
    /// The tab whose title button is under a window point (top strip or side tabs).
    fn tab_title_at(&self, p: CGPoint) -> Option<(String, String)> {
        if self.command_bar.is_some() || self.switcher.is_some() {
            return None;
        }
        let root = self.window.contentView()?;
        let hit = root.hitTest(p)?;
        let btn = hit.downcast::<NSButton>().ok()?;
        if btn.action() != Some(sel!(onSelectTab:)) {
            return None;
        }
        let id = self.tab_btn_ids.get(btn.tag() as usize)?.clone();
        let t = self.tabs.iter().find(|t| t.id == id)?;
        Some((id, if t.title.trim().is_empty() { short_host_or_title(&t.url) } else { t.title.clone() }))
    }

    /// Same as clicking a tab title: select it, or edit its address when it's already active.
    fn click_tab(&mut self, id: &str) {
        if self.active_tab_id.as_deref() == Some(id) {
            self.open_command_bar(Some(id.to_string()), "");
        } else {
            self.activate_tab(id);
        }
    }

    fn update_tab_drag(&mut self, tab_id: &str, title: &str, p: CGPoint) {
        let Some(root) = self.window.contentView() else { return };
        let mtm = self.mtm;
        // Floating ghost of the tab under the cursor
        let ghost = self.drag_ghost.get_or_insert_with(|| {
            let v = theme::glass_panel(mtm, CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(200.0, 32.0)), 10.0);
            let label = NSTextField::labelWithString(&NSString::from_str(title), mtm);
            label.setFont(Some(&theme::font_medium(12.5)));
            label.setTextColor(Some(&self.palette.text_primary));
            label.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
            label.setFrame(CGRect::new(CGPoint::new(12.0, 8.0), CGSize::new(176.0, 16.0)));
            let content = NSView::initWithFrame(NSView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(200.0, 32.0)));
            content.addSubview(&label);
            theme::glass_set_content(&v, &content);
            if let Some(l) = v.layer() {
                l.setShadowOpacity(0.25);
                l.setShadowRadius(16.0);
            }
            root.addSubview(&v);
            anim::pop_in(&v, 0.9, 0.18);
            v
        });
        let ghost = ghost.clone();
        ghost.setFrame(CGRect::new(CGPoint::new(p.x - 100.0, p.y - 16.0), CGSize::new(200.0, 32.0)));
        // Over another tab: split with that tab instead of the page drop zone
        if self.update_tab_drop_target(tab_id, p) {
            if let Some(z) = self.drag_zone.take() {
                z.removeFromSuperview();
            }
            return;
        }
        // Drop zone: right half of the page card
        let wf = self.web_viewport.frame();
        let over_page = p.x >= wf.origin.x && p.x <= wf.origin.x + wf.size.width && p.y >= wf.origin.y && p.y <= wf.origin.y + wf.size.height;
        if over_page && self.drag_zone.is_none() {
            let half = CGRect::new(
                CGPoint::new(wf.origin.x + wf.size.width / 2.0 + 4.0, wf.origin.y + 8.0),
                CGSize::new(wf.size.width / 2.0 - 12.0, wf.size.height - 16.0),
            );
            let zone = NSView::initWithFrame(NSView::alloc(mtm), half);
            theme::style_view_layer(&zone, Some(&self.palette.accent_soft), Some((&self.palette.accent, 1.5)), 14.0);
            let label = NSTextField::labelWithString(&NSString::from_str("Open side by side"), mtm);
            label.setFont(Some(&theme::font_semibold(14.0)));
            label.setTextColor(Some(&self.palette.accent));
            label.setAlignment(objc2_app_kit::NSTextAlignment::Center);
            label.setFrame(CGRect::new(CGPoint::new(0.0, half.size.height / 2.0 - 10.0), CGSize::new(half.size.width, 20.0)));
            zone.addSubview(&label);
            root.addSubview_positioned_relativeTo(&zone, objc2_app_kit::NSWindowOrderingMode::Below, Some(&ghost));
            anim::pop_in(&zone, 0.97, 0.2);
            self.drag_zone = Some(zone);
        } else if !over_page {
            if let Some(z) = self.drag_zone.take() {
                z.removeFromSuperview();
            }
        }
    }

    fn finish_tab_drag(&mut self, tab_id: &str, p: CGPoint) {
        if self.drag_tab_target.is_some() {
            if let Some(z) = self.drag_zone.take() {
                z.removeFromSuperview();
            }
            if let Some(g) = self.drag_ghost.take() {
                // The ghost shrinks into the tab it was dropped on
                let keep = g.clone();
                anim::fade_out(&g, 0.16, move || keep.removeFromSuperview());
            }
            self.finish_tab_drop_target(tab_id);
            return;
        }
        let dropped = self.drag_zone.is_some();
        if let Some(z) = self.drag_zone.take() {
            z.removeFromSuperview();
        }
        if let Some(g) = self.drag_ghost.take() {
            let keep = g.clone();
            anim::fade_out(&g, 0.12, move || keep.removeFromSuperview());
        }
        let _ = p;
        if !dropped {
            return;
        }
        if self.active_tab_id.as_deref() == Some(tab_id) {
            // Dragged the current tab: put the last other tab on the left, this one on the right
            let other = self
                .tabs
                .iter()
                .filter(|t| t.id != tab_id && t.space_id == self.config.current_space)
                .max_by_key(|t| t.last_active_unix)
                .map(|t| t.id.clone());
            let Some(o) = other else { return };
            self.activate_tab(&o);
        }
        self.open_split(tab_id);
    }
}
