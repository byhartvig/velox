use crate::ai_drawer::{AiDrawerView, AI_DRAWER_WIDTH};
use crate::group_editor::{self, GroupEditor};
use crate::icons;
use crate::anim;
use crate::tab_switcher::{CardInfo, TabSwitcher};
use crate::settings::{SettingsPanel, SETTINGS_WIDTH};
use crate::command_bar::{CommandBar, Suggestion};
use crate::theme::{self, ThemePalette};
use crate::webview::{self, VeloxWebDelegate};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::{define_class, msg_send, sel, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType,
    NSButton, NSEventModifierFlags, NSMenu, NSMenuItem,
    NSTextField, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask, NSWindowTitleVisibility,
    NSImage, NSWindowButton, NSAnimatablePropertyContainer, NSControlTextEditingDelegate,
    NSTextFieldDelegate, NSAlert,
};
use std::collections::{HashMap, HashSet};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSString, NSTimer, NSURL, NSURLRequest};
use objc2_web_kit::{WKContentRuleList, WKWebView, WKWebViewConfiguration};
use std::cell::RefCell;
use std::sync::mpsc;
use std::time::Instant;
use velox_core::ai_cli::{self, DiscoveredAiCli};
use velox_core::config::{CustomFocusMod, VeloxConfig};
use velox_core::focus_mods::{active_mods_for_url, build_injection_script};
use velox_core::ipc::{
    BrowserStatus, IpcRequest, IpcResponse, PopupSummary, TabSummary,
};
use velox_core::memory::MemorySample;
use velox_core::storage::{BrowserStorage, PersistedTab, TabGroupRecord, GROUP_COLORS};

thread_local! {
    static CONTROLLER: RefCell<Option<BrowserController>> = const { RefCell::new(None) };
    /// Full URL of the active tab; the omnibox shows a short host until it is focused.
    static OMNIBOX_FULL_URL: RefCell<String> = const { RefCell::new(String::new()) };
    /// Fill shown behind the omnibox only while editing.
    static OMNIBOX_EDIT_BG: RefCell<Option<Retained<objc2_app_kit::NSColor>>> = const { RefCell::new(None) };
}

define_class!(
    /// Omnibox that shows a clean host/query at rest and the full URL while editing.
    #[unsafe(super(NSTextField, objc2_app_kit::NSControl, NSView, objc2_app_kit::NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxOmniboxField"]
    pub struct VeloxOmniboxField;

    impl VeloxOmniboxField {
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            let ok: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if ok {
                let full = OMNIBOX_FULL_URL.with(|u| u.borrow().clone());
                self.setStringValue(&NSString::from_str(&full));
                if let Some(sv) = unsafe { self.superview() } {
                    OMNIBOX_EDIT_BG.with(|c| {
                        theme::style_view_layer(&sv, c.borrow().as_deref(), None, 8.0)
                    });
                }
                if let Some(editor) = self.currentEditor() {
                    unsafe { editor.selectAll(None) };
                }
            }
            ok
        }

        #[unsafe(method(textDidEndEditing:))]
        fn text_did_end_editing(&self, note: &NSNotification) {
            let _: () = unsafe { msg_send![super(self), textDidEndEditing: note] };
            let full = OMNIBOX_FULL_URL.with(|u| u.borrow().clone());
            self.setStringValue(&NSString::from_str(&display_location(&full)));
            if let Some(sv) = unsafe { self.superview() } {
                theme::style_view_layer(&sv, None, None, 8.0);
            }
        }
    }
);

/// Clean omnibox text at rest: search query on search engines, otherwise the bare host.
fn display_location(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else {
        return url.to_string();
    };
    let host = parsed.host_str().unwrap_or("").trim_start_matches("www.").to_string();
    const SEARCH_HOSTS: [&str; 5] = ["duckduckgo.com", "kagi.com", "search.brave.com", "startpage.com", "qwant.com"];
    if SEARCH_HOSTS.iter().any(|h| host.ends_with(h)) {
        if let Some((_, q)) = parsed.query_pairs().find(|(k, _)| k == "q" || k == "query") {
            if !q.trim().is_empty() {
                return q.into_owned();
            }
        }
    }
    if host.is_empty() {
        url.to_string()
    } else {
        host
    }
}

pub struct TabEntry {
    pub id: String,
    pub group_id: Option<String>,
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub last_active: Instant,
    pub web_view: Option<Retained<WKWebView>>,
    pub delegate: Option<Retained<VeloxWebDelegate>>,
    /// Shared thumbnail for the tab switcher and hover preview.
    pub thumb: Option<(u64, Retained<NSImage>)>,
    pub indexed_generation: Option<u64>,
    indexed_at: Instant,
    pub space_id: String,
    pub muted: bool,
    /// Currently playing media (polled from WebKit)
    pub audible: bool,
    pub last_active_unix: i64,
}

impl TabEntry {
    fn document_generation(&self) -> Option<u64> {
        self.delegate.as_ref().map(|delegate| delegate.document_generation())
    }

    fn recently_indexed(&self, generation: u64) -> bool {
        self.indexed_generation == Some(generation)
            && self.indexed_at.elapsed() < std::time::Duration::from_secs(30)
    }

    fn cached_thumb(&self) -> Option<&Retained<NSImage>> {
        let (generation, thumb) = self.thumb.as_ref()?;
        (self.web_view.is_none() || self.document_generation() == Some(*generation)).then_some(thumb)
    }
}

const SIDE_TABS_WIDTH: CGFloat = 230.0;

/// Side panels share one slot on the right; opening one shrinks the page card.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SideKind {
    Ai,
    Settings,
    History,
    Inspector,
    ReviewPreview,
    Changes,
    Terminal,
    Files,
    Code,
    T3(i64),
    T3Launcher,
    /// Dock web app by index into config.dock_apps
    App(usize),
}

impl SideKind {
    fn width(self) -> CGFloat {
        match self {
            SideKind::Ai => AI_DRAWER_WIDTH,
            SideKind::Settings => SETTINGS_WIDTH,
            SideKind::App(_) | SideKind::T3(_) | SideKind::T3Launcher => crate::dock::APP_WIDTH,
            SideKind::Inspector => 540.0,
            SideKind::ReviewPreview => 420.0,
            SideKind::Changes => 460.0,
            SideKind::Terminal => 520.0,
            SideKind::Files => 365.0,
            SideKind::Code => 690.0,
            SideKind::History => crate::history_panel::HISTORY_WIDTH,
        }
    }
}

pub struct PopupWindowEntry {
    pub id: String,
    pub window: Retained<NSWindow>,
    pub url_label: Retained<NSTextField>,
    pub web_view: Retained<WKWebView>,
    pub _delegate: Retained<VeloxWebDelegate>,
    pub url: String,
    pub title: String,
}

pub struct BrowserController {
    mtm: MainThreadMarker,
    config: VeloxConfig,
    storage: BrowserStorage,
    palette: ThemePalette,
    action_target: Retained<VeloxActionTarget>,
    window: Retained<NSWindow>,
    top_bar: Retained<NSView>,
    top_bar_divider: Retained<NSView>,
    tab_strip_container: Retained<NSView>,
    ram_badge: Retained<NSTextField>,
    memory_sample: MemorySample,
    memory_sampling: bool,
    deferred: crate::perf::DeferredWork,
    strip_batch: bool,
    strip_dirty: bool,
    cli_discovery_in_flight: bool,
    cli_requests: Vec<std::sync::mpsc::Sender<IpcResponse>>,
    agent_tab_requests: HashMap<String, std::rc::Rc<()>>,
    btn_back: Retained<NSButton>,
    btn_forward: Retained<NSButton>,
    btn_reload: Retained<NSButton>,
    omnibox_box: Retained<NSView>,
    lock_icon_btn: Retained<NSButton>,
    omnibox_field: Retained<NSTextField>,
    btn_focus: Retained<NSButton>,
    btn_update: Retained<NSButton>,
    btn_ai: Retained<NSButton>,
    btn_hibernate: Retained<NSButton>,
    btn_settings: Retained<NSButton>,
    web_viewport: Retained<NSView>,
    ai_drawer: AiDrawerView,
    side_open: bool,
    settings_panel: Option<SettingsPanel>,
    side_kind: SideKind,
    command_bar: Option<CommandBar>,
    tabs: Vec<TabEntry>,
    groups: Vec<TabGroupRecord>,
    active_tab_id: Option<String>,
    popups: Vec<PopupWindowEntry>,
    content_rules: Option<Retained<WKContentRuleList>>,
    discovered_clis: Vec<DiscoveredAiCli>,
    /// Maps dynamically created button tags to tab/group actions
    tab_btn_ids: Vec<String>,
    tab_title_buttons: HashMap<String, Retained<NSButton>>,
    group_btn_ids: Vec<String>,
    group_editor: Option<GroupEditor>,
    switcher: Option<TabSwitcher>,
    tab_hover: TabHover,
    find_bar: Option<crate::overlays::FindBar>,
    permission: Option<(crate::overlays::PermissionPrompt, String, block2::RcBlock<dyn Fn(objc2_web_kit::WKPermissionDecision)>)>,
    peek: Option<(crate::overlays::Peek, Retained<VeloxWebDelegate>)>,
    closed_tabs: Vec<ClosedTab>,
    /// Partner page currently shown next to the active tab
    split_tab_id: Option<String>,
    split_viewport: Retained<NSView>,
    /// Remembered split: (left, right) tab ids, shown whenever one of them is active
    split_pair: Option<(String, String)>,
    /// Width share of the left pane
    split_ratio: f64,
    continuity: Continuity,
    split_divider: Retained<crate::split_divider::SplitDivider>,
    /// Tab a dragged tab would split with, plus its highlight
    drag_tab_target: Option<(String, Retained<NSView>)>,
    zen: bool,
    btn_downloads: Retained<NSButton>,
    download_ring: Retained<objc2_app_kit::NSProgressIndicator>,
    btn_space: Retained<NSButton>,
    blocklist: Option<Retained<WKContentRuleList>>,
    _media_timer: Option<Retained<NSTimer>>,
    cred_prompt: Option<(crate::overlays::PermissionPrompt, CredAction)>,
    dock: crate::dock::Dock,
    usage_data: Vec<velox_core::ai_usage::ProviderUsage>,
    usage_loading: bool,
    drag_ghost: Option<Retained<NSView>>,
    drag_zone: Option<Retained<NSView>>,
    /// Start page data fetched with the user's logins: (fetched at, JSON)
    brief_yt: Option<(Instant, String)>,
    brief_x: Option<(Instant, String)>,
    brief_loading: bool,
    t3_panel: Option<T3Panel>,
    t3_launcher: T3Launcher,
    inspector: InspectorSession,
    projects: ProjectSession,
    terminal: TerminalSession,
    dev_preview: DevPreviewSession,
    developer: DeveloperSession,
    workspace_ui: WorkspaceUi,
    review: ReviewDrawer,
    agent: agent_control::AgentControl,
    ipc_screenshot: std::sync::Arc<std::sync::atomic::AtomicBool>,
    app_panels: HashMap<String, (crate::dock::AppPanel, Retained<VeloxWebDelegate>)>,
    history_panel: Option<crate::history_panel::HistoryPanel>,
    private_store: Option<Retained<objc2_web_kit::WKWebsiteDataStore>>,
    /// Tabs whose ad blocking is currently lifted (site on the allow-list)
    unblocked_tabs: HashSet<String>,
    toast: Option<Retained<NSView>>,
    side_scroll: Retained<objc2_app_kit::NSScrollView>,
    mini: Option<crate::mini_player::MiniPlayer>,
    usage_tip: Option<crate::dock::UsageTip>,
    usage_tip_pinned: bool,
    usage_fetched: Option<Instant>,
    mini_placeholder: Option<Retained<NSView>>,
    /// Open this tab in the mini player once the switch away from it finishes
    pending_mini: Option<String>,
    last_media_tab: Option<String>,
    now_playing: Option<String>,
    zen_bar_shown: bool,
    launch_cover: Option<(Retained<NSView>, Instant)>,
    /// Liquid Glass panel hosting the AI drawer
    drawer_host: Retained<NSView>,
    _key_monitor: Option<Retained<objc2::runtime::AnyObject>>,
    /// host -> favicon (small, capped cache)
    favicons: HashMap<String, Retained<NSImage>>,
    favicon_pending: HashSet<String>,
    _timer: Option<Retained<NSTimer>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxActionTarget"]
    pub struct VeloxActionTarget;

    unsafe impl NSObjectProtocol for VeloxActionTarget {}

    unsafe impl NSApplicationDelegate for VeloxActionTarget {
        #[unsafe(method(applicationWillTerminate:))]
        fn app_will_terminate(&self, _note: &NSNotification) {
            with_controller(|c| {
                c.persist_session();
                c.shutdown_terminals();
            });
            let _ = std::fs::remove_file(velox_core::ipc_socket_path());
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> objc2_app_kit::NSApplicationTerminateReply {
            let waiting = with_controller(|c| c.save_launch_frame()).unwrap_or(false);
            if waiting {
                // Fail-safe: never hang quitting
                let _ = DispatchQueue::main().after(
                    dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(1200)).unwrap_or(dispatch2::DispatchTime::NOW),
                    || finish_terminate(),
                );
                objc2_app_kit::NSApplicationTerminateReply::TerminateLater
            } else {
                objc2_app_kit::NSApplicationTerminateReply::TerminateNow
            }
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &objc2_foundation::NSArray<NSURL>) {
            let list: Vec<String> = urls.to_vec().iter().filter_map(|u| u.absoluteString().map(|s| s.to_string())).collect();
            with_controller(|c| {
                for u in list {
                    if u.starts_with("velox://") {
                        c.handle_velox_url(&u);
                    } else {
                        c.open_tab(Some(u), None, true);
                    }
                }
            });
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last(&self, _app: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSControlTextEditingDelegate for VeloxActionTarget {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, note: &NSNotification) {
            let obj = note.object().map(|o| Retained::as_ptr(&o) as *const std::ffi::c_void);
            with_controller(|c| {
                let is_find = c.find_bar.as_ref().is_some_and(|f| Some(Retained::as_ptr(&f.field) as *const std::ffi::c_void) == obj);
                let is_history = c.history_panel.as_ref().is_some_and(|h| Some(Retained::as_ptr(&h.field) as *const std::ffi::c_void) == obj);
                if is_find {
                    c.find(false);
                } else if is_history {
                    c.refresh_history_panel();
                } else {
                    c.refresh_command_suggestions();
                }
            });
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn control_do_command(
            &self,
            _control: &objc2_app_kit::NSControl,
            _text_view: &objc2_app_kit::NSTextView,
            command: objc2::runtime::Sel,
        ) -> objc2::runtime::Bool {
            let find_open = with_controller(|c| c.find_bar.is_some() && c.command_bar.is_none()).unwrap_or(false);
            if find_open {
                if command == sel!(cancelOperation:) {
                    with_controller(|c| c.close_find_bar());
                    return objc2::runtime::Bool::YES;
                }
                return objc2::runtime::Bool::NO;
            }
            let open = with_controller(|c| c.command_bar.is_some()).unwrap_or(false);
            if !open {
                return objc2::runtime::Bool::NO;
            }
            if command == sel!(moveDown:) {
                with_controller(|c| c.move_command_selection(1));
                objc2::runtime::Bool::YES
            } else if command == sel!(moveUp:) {
                with_controller(|c| c.move_command_selection(-1));
                objc2::runtime::Bool::YES
            } else if command == sel!(cancelOperation:) {
                with_controller(|c| c.close_command_bar());
                objc2::runtime::Bool::YES
            } else if command == sel!(deleteBackward:) && with_controller(|c| c.clear_scope_if_empty()).unwrap_or(false) {
                objc2::runtime::Bool::YES
            } else if command == sel!(insertTab:) {
                // Tab completes "@yo" → YouTube badge
                let id = with_controller(|c| {
                    c.command_bar.as_ref().and_then(|b| b.suggestions.get(b.selected)).and_then(|s| s.target.strip_prefix("pickscope:").map(String::from))
                })
                .flatten();
                match id {
                    Some(id) => {
                        with_controller(|c| c.apply_scope(&id));
                        objc2::runtime::Bool::YES
                    }
                    None => objc2::runtime::Bool::NO,
                }
            } else {
                objc2::runtime::Bool::NO
            }
        }
    }

    unsafe impl NSTextFieldDelegate for VeloxActionTarget {}

    unsafe impl NSWindowDelegate for VeloxActionTarget {
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _note: &NSNotification) {
            with_controller(|c| {
                c.hide_tab_preview();
                c.layout_all();
            });
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _note: &NSNotification) {
            with_controller(|c| c.hide_tab_preview());
        }

        #[unsafe(method(windowDidExitFullScreen:))]
        fn window_did_exit_full_screen(&self, _note: &NSNotification) {
            with_controller(|c| c.layout_all());
        }
    }

    impl VeloxActionTarget {
        #[unsafe(method(updater:willInstallUpdateOnQuit:immediateInstallationBlock:))]
        fn update_ready(&self, _: &objc2::runtime::AnyObject, _: &objc2::runtime::AnyObject,
                        install: &block2::DynBlock<dyn Fn()>) -> bool {
            PENDING_INSTALL.with(|slot| slot.replace(Some(install.copy())));
            DispatchQueue::main().exec_async(|| { with_controller(|c| c.layout_chrome()); });
            true
        }

        #[unsafe(method(onRestartUpdate:))]
        fn restart_update(&self, _: &objc2::runtime::AnyObject) {
            let handler = PENDING_INSTALL.with(|slot| slot.borrow().clone());
            if let Some(install) = handler {
                with_controller(|c| c.persist_session());
                install.call(());
            }
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &objc2_app_kit::NSEvent) {}

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &objc2_app_kit::NSEvent) {
            with_controller(|c| c.hide_tab_preview());
        }

        #[unsafe(method(onMenuBeginTracking:))]
        fn on_menu_begin_tracking(&self, _note: &NSNotification) {
            with_controller(|c| c.hide_tab_preview());
        }

        #[unsafe(method(onNewWindow:))]
        fn on_new_window(&self,_s:Option<&NSObject>){
            with_controller(|c| c.new_page_tab(false));
        }
        #[unsafe(method(onPageNavigate:))]
        fn on_page_navigate(&self,s:Option<&NSTextField>){
            with_controller(|c|if let (Some(id),Some(s))=(c.focused_page_window(),s){c.navigate_tab(&id,&s.stringValue().to_string());});
        }
        #[unsafe(method(onPageReturn:))]
        fn on_page_return(&self,_s:Option<&NSObject>){
            with_controller(|c|if let Some(id)=c.focused_page_window(){
                if let Some(space)=c.tabs.iter().find(|t|t.id==id).map(|t|t.space_id.clone()){c.switch_space(&space);}
                c.activate_tab(&id); c.window.makeKeyAndOrderFront(None);
            });
        }
        #[unsafe(method(onNewTab:))]
        fn on_new_tab(&self, _sender: Option<&NSObject>) {
            with_controller(|c| if c.focused_page_window().is_some() { c.new_page_tab(true); } else { c.open_command_bar(None, ""); });
        }

        #[unsafe(method(onCloseTab:))]
        fn on_close_tab(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(id)=c.focused_page_window(){c.close_tab(&id);return}
                if let Some(id) = c.active_tab_id.clone() {
                    c.close_tab(&id);
                }
            });
        }

        #[unsafe(method(onAddressBar:))]
        fn on_address_bar(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.open_command_bar(None, ""));
        }

        #[unsafe(method(onFocusOmnibox:))]
        fn on_focus_omnibox(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(id)=c.focused_page_window(){let p=&c.continuity.windows[&id];p.window.makeFirstResponder(Some(&p.field));unsafe {p.field.selectText(None)};}
                else {c.cycle_browser_focus();}
            });
        }

        #[unsafe(method(onStepTab:))]
        fn on_step_tab(&self, sender: Option<&NSMenuItem>) {
            if let Some(item) = sender {
                with_controller(|c| c.step_tab(item.tag()));
            }
        }

        #[unsafe(method(onWorkspaceNumber:))]
        fn on_workspace_number(&self, sender: Option<&NSMenuItem>) {
            if let Some(number) = sender.map(|item| item.tag()).filter(|n| (1..=9).contains(n)) {
                with_controller(|c| c.select_workspace_number(number as usize));
            }
        }

        #[unsafe(method(onCommandBarSubmit:))]
        fn on_command_bar_submit(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.submit_command_bar(None));
        }

        #[unsafe(method(onCommandBarPick:))]
        fn on_command_bar_pick(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let idx = b.tag() as usize;
            with_controller(|c| c.submit_command_bar(Some(idx)));
        }

        #[unsafe(method(onCommandBarStyle:))]
        fn on_command_bar_style(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let tag = b.tag();
            with_controller(|c| {
                if tag == -3 {
                    c.close_command_bar();
                }
                c.pick_site_style(tag);
                c.refresh_command_styles();
            });
        }

        #[unsafe(method(onCommandBarDismiss:))]
        fn on_command_bar_dismiss(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.close_command_bar());
        }

        #[unsafe(method(onOmniboxSubmit:))]
        fn on_omnibox_submit(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                let input = c.omnibox_field.stringValue().to_string();
                c.navigate_active(&input);
            });
        }

        #[unsafe(method(onBack:))]
        fn on_back(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(wv) = c.navigation_view() {
                    let _ = unsafe { wv.goBack() };
                }
            });
        }

        #[unsafe(method(onForward:))]
        fn on_forward(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(wv) = c.navigation_view() {
                    let _ = unsafe { wv.goForward() };
                }
            });
        }

        #[unsafe(method(onReload:))]
        fn on_reload(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(wv) = c.navigation_view() {
                    let _ = unsafe { wv.reload() };
                }
            });
        }

        #[unsafe(method(onSelectTab:))]
        fn on_select_tab(&self, sender: Option<&NSButton>) {
            if let Some(btn) = sender {
                let idx = btn.tag() as usize;
                with_controller(|c| {
                    if let Some(id) = c.tab_btn_ids.get(idx).cloned() {
                        if c.active_tab_id.as_deref() == Some(id.as_str()) {
                            // Clicking the active tab edits its address
                            c.open_command_bar(Some(id), "");
                        } else {
                            c.activate_tab(&id);
                        }
                    }
                });
            }
        }

        #[unsafe(method(onCloseTabBtn:))]
        fn on_close_tab_btn(&self, sender: Option<&NSButton>) {
            if let Some(btn) = sender {
                let idx = btn.tag() as usize;
                with_controller(|c| {
                    if let Some(id) = c.tab_btn_ids.get(idx).cloned() {
                        c.close_tab(&id);
                    }
                });
            }
        }

        #[unsafe(method(onToggleGroupBtn:))]
        fn on_toggle_group_btn(&self, sender: Option<&NSButton>) {
            if let Some(btn) = sender {
                let idx = btn.tag() as usize;
                with_controller(|c| {
                    if let Some(gid) = c.group_btn_ids.get(idx).cloned() {
                        c.toggle_tab_group(&gid);
                    }
                });
            }
        }

        #[unsafe(method(onNewGroup:))]
        fn on_new_group(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                let name = format!("Group {}", c.groups.len() + 1);
                let g = c.create_tab_group(&name);
                if let Some(active) = c.active_tab_id.clone() {
                    c.assign_tab_group(&active, Some(g.id.clone()));
                }
                c.open_group_editor(&g.id);
            });
        }

        /// Tab context menu. tag = strip_index * 1000 + code
        /// (0 new group, 1 remove from group, 2 sleep, 3 close, 100+g move to group g)
        #[unsafe(method(onTabMenu:))]
        fn on_tab_menu(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let (idx, code) = ((item.tag() / 1000) as usize, item.tag() % 1000);
            with_controller(|c| {
                let Some(id) = c.tab_btn_ids.get(idx).cloned() else { return };
                match code {
                    0 => {
                        let name = format!("Group {}", c.groups.len() + 1);
                        let g = c.create_tab_group(&name);
                        c.assign_tab_group(&id, Some(g.id.clone()));
                        c.open_group_editor(&g.id);
                    }
                    1 => {
                        c.assign_tab_group(&id, None);
                    }
                    2 => {
                        c.hibernate_tab(&id);
                    }
                    3 => {
                        c.close_tab(&id);
                    }
                    4 => c.toggle_pin(&id),
                    7 => c.toggle_favorite(&id),
                    8 | 9 | 10 | 11 => c.site_setting(&id, code),
                    16 => c.detach_page(&id),
                    12 => c.open_mini(&id),
                    13..=15 => c.tab_grant(&id,code-13),
                    5 => c.open_split(&id),
                    6 => c.toggle_mute(&id),
                    g if g >= 100 => {
                        if let Some(gid) = c.groups.get((g - 100) as usize).map(|g| g.id.clone()) {
                            c.assign_tab_group(&id, Some(gid));
                        }
                    }
                    _ => {}
                }
            });
        }

        /// Group chip context menu. tag = group_index * 1000 + code
        /// (0 edit, 1 collapse/expand, 2 ungroup, 3 close tabs)
        #[unsafe(method(onGroupMenu:))]
        fn on_group_menu(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let (idx, code) = ((item.tag() / 1000) as usize, item.tag() % 1000);
            with_controller(|c| {
                let Some(gid) = c.group_btn_ids.get(idx).cloned() else { return };
                match code {
                    0 => {
                        c.open_group_editor(&gid);
                    }
                    1 => {
                        c.toggle_tab_group(&gid);
                    }
                    2 => {
                        c.delete_tab_group(&gid);
                    }
                    4 => {
                        let ids: Vec<String> = c
                            .tabs
                            .iter()
                            .filter(|t| t.group_id.as_deref() == Some(gid.as_str()))
                            .map(|t| t.id.clone())
                            .collect();
                        c.ai_summarize_tabs(ids);
                    }
                    3 => {
                        let ids: Vec<String> = c
                            .tabs
                            .iter()
                            .filter(|t| t.group_id.as_deref() == Some(gid.as_str()))
                            .map(|t| t.id.clone())
                            .collect();
                        for id in ids {
                            c.close_tab(&id);
                        }
                        c.delete_tab_group(&gid);
                    }
                    _ => {}
                }
            });
        }

        #[unsafe(method(onGroupEditorName:))]
        fn on_group_editor_name(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                let Some((gid, name)) = c.group_editor.as_ref().map(|e| (e.group_id.clone(), e.name())) else { return };
                if !name.trim().is_empty() {
                    let _ = c.update_tab_group(&gid, Some(name), None, None);
                }
            });
        }

        #[unsafe(method(onGroupEditorSwatch:))]
        fn on_group_editor_swatch(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let idx = b.tag() as usize;
            with_controller(|c| {
                let Some(gid) = c.group_editor.as_ref().map(|e| e.group_id.clone()) else { return };
                if let Some((_, hex)) = GROUP_COLORS.get(idx) {
                    let _ = c.update_tab_group(&gid, None, Some(hex.to_string()), None);
                }
            });
        }

        #[unsafe(method(onGroupEditorPickColor:))]
        fn on_group_editor_pick_color(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let current = with_controller(|c| {
                c.group_editor
                    .as_ref()
                    .and_then(|e| c.groups.iter().find(|g| g.id == e.group_id))
                    .map(|g| g.color.clone())
            })
            .flatten();
            let panel = objc2_app_kit::NSColorPanel::sharedColorPanel(mtm);
            panel.setShowsAlpha(false);
            if let Some(hex) = current {
                panel.setColor(&group_editor::hex_color(&hex, 1.0));
            }
            unsafe {
                panel.setTarget(Some(self));
                panel.setAction(Some(sel!(onGroupEditorCustomColor:)));
            }
            panel.setContinuous(true);
            panel.orderFront(None);
        }

        #[unsafe(method(onGroupEditorCustomColor:))]
        fn on_group_editor_custom_color(&self, sender: Option<&objc2_app_kit::NSColorPanel>) {
            let Some(panel) = sender else { return };
            let hex = group_editor::color_hex(&panel.color());
            with_controller(|c| {
                let Some(gid) = c.group_editor.as_ref().map(|e| e.group_id.clone()) else { return };
                if let Some(hex) = hex {
                    let _ = c.update_tab_group(&gid, None, Some(hex), None);
                }
            });
        }

        #[unsafe(method(onGroupEditorSearch:))]
        fn on_group_editor_search(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                let Some(gid) = c.group_editor.as_ref().map(|e| e.group_id.clone()) else { return };
                let Some(group) = c.groups.iter().find(|g| g.id == gid).cloned() else { return };
                let target: Retained<VeloxActionTarget> = c.action_target.clone();
                let (mtm, palette) = (c.mtm, &c.palette);
                if let Some(ed) = c.group_editor.as_mut() {
                    let q = ed.query();
                    ed.rebuild_grid(mtm, &q, &group, palette, &target);
                }
            });
        }

        #[unsafe(method(onGroupEditorIcon:))]
        fn on_group_editor_icon(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let idx = b.tag() as usize;
            with_controller(|c| {
                let Some((gid, name)) = c
                    .group_editor
                    .as_ref()
                    .and_then(|e| e.icon_names.get(idx).map(|n| (e.group_id.clone(), n.to_string())))
                else {
                    return;
                };
                let _ = c.update_tab_group(&gid, None, None, Some(name));
            });
        }

        #[unsafe(method(onFind:))]
        fn on_find(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if !c.code_shortcut("window.veloxCodeFind?.()") { c.open_find_bar(); }
            });
        }

        #[unsafe(method(onFindNext:))]
        fn on_find_next(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if !c.code_shortcut("window.veloxCodeGoto?.()") { c.find(false); }
            });
        }

        #[unsafe(method(onFindPrevious:))]
        fn on_find_previous(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.find(true));
        }

        #[unsafe(method(onFindClose:))]
        fn on_find_close(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.close_find_bar());
        }

        #[unsafe(method(onReopenClosedTab:))]
        fn on_reopen_closed_tab(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.reopen_closed_tab());
        }

        #[unsafe(method(onQuickOpen:))]
        fn on_quick_open(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.open_quick_open());
        }

        #[unsafe(method(onFiles:))]
        fn on_files(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.open_files());
        }

        #[unsafe(method(onPrint:))]
        fn on_print(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.print_page());
        }

        #[unsafe(method(onSelectTabNumber:))]
        fn on_select_tab_number(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let n = item.tag() as usize;
            with_controller(|c| c.select_tab_number(n));
        }

        #[unsafe(method(onZoomIn:))]
        fn on_zoom_in(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.zoom(0.1));
        }

        #[unsafe(method(onZoomOut:))]
        fn on_zoom_out(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.zoom(-0.1));
        }

        #[unsafe(method(onZoomReset:))]
        fn on_zoom_reset(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.zoom(0.0));
        }

        #[unsafe(method(onReader:))]
        fn on_reader(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.toggle_reader());
        }

        #[unsafe(method(onZen:))]
        fn on_zen(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.toggle_zen());
        }

        #[unsafe(method(onPip:))]
        fn on_pip(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.toggle_pip());
        }

        #[unsafe(method(onSplitToggle:))]
        fn on_split_toggle(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if c.split_pair.is_some() {
                    c.close_split();
                } else {
                    c.run_command("split");
                }
            });
        }

        #[unsafe(method(onTogglePinActive:))]
        fn on_toggle_pin_active(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(id) = c.active_tab_id.clone() {
                    c.toggle_pin(&id);
                }
            });
        }

        #[unsafe(method(onMuteActive:))]
        fn on_mute_active(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(id) = c.active_tab_id.clone() {
                    c.toggle_mute(&id);
                }
            });
        }

        #[unsafe(method(onTabMute:))]
        fn on_tab_mute(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let idx = b.tag() as usize;
            with_controller(|c| {
                if let Some(id) = c.tab_btn_ids.get(idx).cloned() {
                    c.toggle_mute(&id);
                }
            });
        }

        #[unsafe(method(onToggleBrowserAgents:))]
        fn on_toggle_browser_agents(&self, _sender: Option<&NSObject>) {
            with_controller(|controller| controller.toggle_agent_pause());
        }

        #[unsafe(method(onDownloadsMenu:))]
        fn on_downloads_menu(&self, _s: Option<&NSObject>) {
            pop_downloads_menu();
        }

        #[unsafe(method(onRevealDownload:))]
        fn on_reveal_download(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let tag = item.tag();
            with_controller(|c| c.reveal_download(tag));
        }

        #[unsafe(method(onSpaceMenu:))]
        fn on_space_menu(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if c.workspace_ui.open.is_some() {
                    c.close_workspaces();
                } else {
                    c.open_workspaces(crate::workspaces::Mode::Switcher);
                }
            });
        }

        #[unsafe(method(onSpacePick:))]
        fn on_space_pick(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let tag = item.tag();
            with_controller(|c| match tag {
                -1 => c.open_workspaces(crate::workspaces::Mode::Create),
                -2 => c.delete_current_space(),
                i => {
                    if let Some(id) = c.config.spaces.get(i as usize).map(|s| s.id.clone()) {
                        c.switch_space(&id);
                    }
                }
            });
        }

        #[unsafe(method(onWorkspacePalette:))]
        fn on_workspace_palette(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if c.workspace_ui.open.is_some() {
                    c.close_workspaces();
                } else {
                    c.workspace_ui.centered = true;
                    c.open_workspaces(crate::workspaces::Mode::Switcher);
                    c.show_preview_badges();
                    c.schedule_preview_probe();
                }
            });
        }

        #[unsafe(method(onTerminal:))]
        fn on_terminal(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.toggle_terminal());
        }

        #[unsafe(method(onLocalPreview:))]
        fn on_local_preview(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.open_local_preview());
        }

        #[unsafe(method(onPreviewErrorsSend:))]
        fn on_preview_errors_send(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.on_preview_errors_send());
        }

        #[unsafe(method(onNewSpace:))]
        fn on_new_space(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.open_workspaces(crate::workspaces::Mode::Create));
        }

        #[unsafe(method(onSiteStylePick:))]
        fn on_site_style_pick(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let tag = item.tag();
            with_controller(|c| c.pick_site_style(tag));
        }

        #[unsafe(method(onDockItem:))]
        fn on_dock_item(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let tag = b.tag();
            with_controller(|c| c.dock_item_clicked(tag));
        }

        #[unsafe(method(onDockRemove:))]
        fn on_dock_remove(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let tag = item.tag();
            with_controller(|c| c.remove_dock_app(tag as usize + 1));
        }

        #[unsafe(method(onT3Unpin:))]
        fn on_t3_unpin(&self, sender: Option<&NSMenuItem>) {
            if let Some(item) = sender {
                with_controller(|c| c.unpin_t3(item.tag() as i64));
            }
        }

        #[unsafe(method(onT3OpenPin:))]
        fn on_t3_open_pin(&self, sender: Option<&NSMenuItem>) {
            if let Some(item) = sender {
                with_controller(|c| c.open_t3_pin(item.tag() as i64));
            }
        }

        #[unsafe(method(onT3OpenOfficial:))]
        fn on_t3_open_official(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.open_official_t3(false));
        }

        #[unsafe(method(onT3Configure:))]
        fn on_t3_configure(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.configure_t3_launcher());
        }

        #[unsafe(method(onInspector:))]
        fn on_inspector(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.open_inspector());
        }

        #[unsafe(method(onReviewPreview:))]
        fn on_review_preview(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.open_review_preview());
        }

        #[unsafe(method(onAgents:))]
        fn on_agents(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.open_agents());
        }

        #[unsafe(method(onSendToAgent:))]
        fn on_send_to_agent(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                if c.window.attachedSheet().is_none() {
                    c.open_handoff(Vec::new());
                }
            });
        }

        #[unsafe(method(onDockUnpin:))]
        fn on_dock_unpin(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let tag = item.tag();
            with_controller(|c| c.unpin_dock_chat(tag));
        }

        #[unsafe(method(onDockPinStyle:))]
        fn on_dock_pin_style(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let tag = item.tag();
            with_controller(|c| c.style_dock_pin(tag));
        }

        #[unsafe(method(onT3PinToDock:))]
        fn on_t3_pin_to_dock(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.pin_current_t3_chat());
        }

        #[unsafe(method(onChanges:))]
        fn on_changes(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.open_changes());
        }

        #[unsafe(method(onChatBrowser:))]
        fn on_chat_browser(&self,_s:Option<&NSObject>){
            with_controller(|c| {
                if c.config.current_space!="private" && c.side_open && matches!(c.side_kind,SideKind::T3(_) | SideKind::T3Launcher) {
                    if let Some(panel)=&c.t3_panel {
                        c.window.makeFirstResponder(Some(&panel.panel.web_view));
                        crate::t3_panel::choose_browser(&panel.panel.web_view);
                    }
                }
            });
        }
        #[unsafe(method(onT3Branch:))]
        fn on_t3_branch(&self, _s: Option<&NSObject>) {
            // Menu tracking runs a nested event loop. Release the controller
            // borrow before it starts so the selected item can reach its action.
            DispatchQueue::main().exec_async(|| {
                if let Some((menu, button)) = with_controller(|c| c.build_t3_branch_menu()).flatten() {
                    let _ = menu.popUpMenuPositioningItem_atLocation_inView(
                        None, CGPoint::new(0.0, -4.0), Some(&button),
                    );
                }
            });
        }

        #[unsafe(method(onBranchItem:))]
        fn on_branch_item(&self, sender: Option<&NSObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let index = item.tag();
            with_controller(|c| {
                if !c.t3_branch_uses_workspace_checkout() { return; }
                if let Some(branch) = usize::try_from(index).ok().and_then(|i| c.projects.branches.get(i)).map(|b| b.name.clone()) {
                    c.switch_project_branch(branch);
                }
            });
        }

        #[unsafe(method(onNewBranch:))]
        fn on_new_branch(&self, _s: Option<&NSObject>) {
            DispatchQueue::main().exec_async(|| { with_controller(|c| { if c.t3_branch_uses_workspace_checkout() { c.prompt_new_branch(); } }); });
        }

        #[unsafe(method(onLinkRepo:))]
        fn on_link_repo(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.open_velox_page("velox://settings#spaces"));
        }

        #[unsafe(method(onDockClose:))]
        fn on_dock_close(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.set_side_panel(None));
        }

        #[unsafe(method(onUsageRefresh:))]
        fn on_usage_refresh(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.refresh_usage());
        }

        #[unsafe(method(onUsageOpenGrok:))]
        fn on_usage_open_grok(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                c.open_tab(Some("https://grok.com".into()), None, true);
            });
        }

        #[unsafe(method(onDockAppOpenTab:))]
        fn on_dock_app_open_tab(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if let SideKind::App(i) = c.side_kind {
                    if let Some(url) = c.config.dock_apps.get(i).map(|a| a.url.clone()) {
                        c.set_side_panel(None);
                        c.open_tab(Some(url), None, true);
                    }
                }
            });
        }

        #[unsafe(method(onHistoryOpen:))]
        fn on_history_open(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let i = b.tag() as usize;
            with_controller(|c| {
                if let Some(url) = c.history_panel.as_ref().and_then(|h| h.entries.get(i)).map(|e| e.url.clone()) {
                    c.open_tab(Some(url), None, true);
                }
            });
        }

        #[unsafe(method(onHistoryDelete:))]
        fn on_history_delete(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let i = item.tag() as usize;
            with_controller(|c| {
                if let Some(url) = c.history_panel.as_ref().and_then(|h| h.entries.get(i)).map(|e| e.url.clone()) {
                    let _ = c.storage.delete_history_url(&url);
                    c.refresh_history_panel();
                }
            });
        }

        #[unsafe(method(onHistoryClearHour:))]
        fn on_history_clear_hour(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                let _ = c.storage.delete_history_since(now_unix() - 3600);
                c.refresh_history_panel();
                c.show_toast("Cleared the last hour");
            });
        }

        #[unsafe(method(onReadLater:))]
        fn on_read_later(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.save_page_sheet());
        }

        #[unsafe(method(onReadLaterList:))]
        fn on_read_later_list(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.run_command("later-list"));
        }

        #[unsafe(method(onMorningBrief:))]
        fn on_morning_brief(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.run_command("brief"));
        }

        #[unsafe(method(onToggleFavorite:))]
        fn on_toggle_favorite(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(id) = c.active_tab_id.clone() {
                    c.toggle_favorite(&id);
                }
            });
        }

        #[unsafe(method(onShowHistory:))]
        fn on_show_history(&self, _s: Option<&NSObject>) {
            with_controller(|c| {
                let open = !(c.side_open && c.side_kind == SideKind::History);
                c.set_side_panel(if open { Some(SideKind::History) } else { None });
            });
        }

        #[unsafe(method(onPrivateMode:))]
        fn on_private_mode(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.new_private_tab());
        }

        #[unsafe(method(onEndPrivate:))]
        fn on_end_private(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.end_private());
        }

        #[unsafe(method(onFindT3Chat:))]
        fn on_find_t3_chat(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.toggle_t3_menu());
        }

        #[unsafe(method(onReturnChat:))]
        fn on_return_chat(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.return_chat());
        }

        #[unsafe(method(onScreenshot:))]
        fn on_screenshot(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.copy_screenshot());
        }

        #[unsafe(method(onMiniPlayer:))]
        fn on_mini_player(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.toggle_mini_for_best_tab());
        }

        #[unsafe(method(onMiniClose:))]
        fn on_mini_close(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.close_mini(false));
        }

        #[unsafe(method(onMiniReturn:))]
        fn on_mini_return_action(&self, _s: Option<&NSObject>) {
            on_mini_return();
        }

        #[unsafe(method(onMiniToggle:))]
        fn on_mini_toggle(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.mini_control("toggle"));
        }

        #[unsafe(method(onMiniBack:))]
        fn on_mini_back(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.mini_control("back"));
        }

        #[unsafe(method(onMiniFwd:))]
        fn on_mini_fwd(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.mini_control("fwd"));
        }

        #[unsafe(method(onCredAccept:))]
        fn on_cred_accept(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.answer_credentials(true));
        }

        #[unsafe(method(onCredDecline:))]
        fn on_cred_decline(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.answer_credentials(false));
        }

        #[unsafe(method(onPermissionAllow:))]
        fn on_permission_allow(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.answer_permission(true));
        }

        #[unsafe(method(onPermissionDeny:))]
        fn on_permission_deny(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.answer_permission(false));
        }

        #[unsafe(method(onPeekOpen:))]
        fn on_peek_open(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.close_peek(true));
        }

        #[unsafe(method(onPeekClose:))]
        fn on_peek_close(&self, _s: Option<&NSObject>) {
            with_controller(|c| c.close_peek(false));
        }

        #[unsafe(method(onMediaTick:))]
        fn on_media_tick(&self, _t: Option<&NSTimer>) {
            with_controller(|c| c.media_tick());
        }

        #[unsafe(method(onSwitcherPick:))]
        fn on_switcher_pick(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            let idx = b.tag() as usize;
            with_controller(|c| {
                if let Some(sw) = c.switcher.as_mut() {
                    sw.select(idx);
                }
                c.close_switcher(true);
            });
        }

        #[unsafe(method(onToggleFocusMods:))]
        fn on_toggle_focus_mods(&self, sender: Option<&NSObject>) {
            // From the toolbar button: show the style menu for this site; from the menu: toggle all
            let from_button = sender.is_some_and(|s| s.isKindOfClass(objc2::class!(NSButton)));
            if from_button {
                pop_site_style_menu();
                return;
            }
            with_controller(|c| {
                c.config.focus_mods.master_enabled = !c.config.focus_mods.master_enabled;
                let _ = c.config.save(&velox_core::config_path());
                c.reapply_focus_mods_all_live();
                c.refresh_top_bar_state();
            });
        }

        #[unsafe(method(onHibernateInactive:))]
        fn on_hibernate_inactive(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                c.hibernate_all_inactive();
            });
        }

        #[unsafe(method(onToggleAiDrawer:))]
        fn on_toggle_ai_drawer(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                let open = !(c.side_open && c.side_kind == SideKind::Ai);
                c.set_side_panel(if open { Some(SideKind::Ai) } else { None });
            });
        }

        #[unsafe(method(onAiContextToggle:))]
        fn on_ai_context_toggle(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                c.config.ai.include_page_text = c.ai_drawer.toggle_context(&c.palette);
                let _ = c.config.save(&velox_core::config_path());
            });
        }

        #[unsafe(method(onAiSummarize:))]
        fn on_ai_summarize(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                c.run_ai_in_drawer(
                    "Summarize this page concisely in 5 clear bullet points.".to_string(),
                    "Summarize".to_string(),
                );
            });
        }

        #[unsafe(method(onAiKeyPoints:))]
        fn on_ai_key_points(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                c.run_ai_in_drawer(
                    "Extract the key facts, decisions, and actionable takeaways from this page."
                        .to_string(),
                    "Key points".to_string(),
                );
            });
        }

        #[unsafe(method(onAiMakeFocusCss:))]
        fn on_ai_make_focus_css(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                c.run_ai_in_drawer(
                    "Generate a clean Focus Mod CSS snippet inside a ```css ... ``` block that hides distracting sidebars, ads, upsells, and algorithmic recommendation clutter on this website while keeping the primary content readable."
                        .to_string(),
                    "Make a focus mode for this site".to_string(),
                );
            });
        }

        #[unsafe(method(onAiApplyFocusCss:))]
        fn on_ai_apply_focus_css(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                c.apply_ai_generated_focus_mod();
            });
        }

        #[unsafe(method(onOpenSettings:))]
        fn on_open_settings(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.open_settings_page());
        }

        #[unsafe(method(onSettingsSave:))]
        fn on_settings_save(&self, _sender: Option<&NSObject>) {
            with_controller(|c| c.save_settings_from_panel());
        }

        #[unsafe(method(onSettingsPick:))]
        fn on_settings_pick(&self, sender: Option<&NSObject>) {
            let Some(s) = sender else { return };
            let tag: isize = unsafe { msg_send![s, tag] };
            with_controller(|c| {
                let clis = c.discovered_clis.clone();
                crate::settings::apply_pick(tag, &mut c.config, &clis);
                c.save_settings_from_panel();
                c.mount_side_content(SideKind::Settings, true);
                c.layout_all();
            });
        }

        #[unsafe(method(onSettingsOpenMenu:))]
        fn on_settings_open_menu(&self, sender: Option<&NSButton>) {
            let Some(b) = sender else { return };
            if let Some(menu) = b.menu() {
                let h = b.bounds().size.height;
                let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, CGPoint::new(0.0, h + 4.0), Some(b));
            }
        }

        #[unsafe(method(onAiPickCli:))]
        fn on_ai_pick_cli(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let idx = item.tag() as usize;
            with_controller(|c| {if c.discovered_clis.get(idx).is_some_and(|p|p.id!=c.ai_drawer.selected_cli_id()){c.ai_drawer.new_chat();} c.ai_drawer.pick_cli(idx, &c.palette);});
        }

        #[unsafe(method(onSettingsAdvanced:))]
        fn on_settings_advanced(&self, _sender: Option<&NSObject>) {
            crate::settings::toggle_advanced();
            with_controller(|c| {
                c.mount_side_content(SideKind::Settings, true);
                c.layout_all();
            });
        }

        #[unsafe(method(onSettingsAddFocusMod:))]
        fn on_settings_add_focus_mod(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                if let Some(m) = c.settings_panel.as_ref().and_then(|p| p.take_custom_mod()) {
                    c.config.focus_mods.custom_mods.push(m);
                }
                c.save_settings_from_panel();
            });
        }

        #[unsafe(method(onSettingsClearHistory:))]
        fn on_settings_clear_history(&self, _sender: Option<&NSObject>) {
            with_controller(|c| {
                let _ = c.storage.clear_history();
                if let Some(ref sp) = c.settings_panel {
                    sp.refresh_history(&[]);
                }
                c.refresh_history_panel();
            });
        }

        #[unsafe(method(onMaintenanceTick:))]
        fn on_maintenance_tick(&self, _timer: Option<&NSTimer>) {
            with_controller(|c| c.maintenance_tick());
        }
    }
);

impl VeloxActionTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// Runs `f` with the controller. Re-entrant calls (AppKit/WebKit calling back synchronously
/// while we're already inside) are skipped instead of panicking.
fn with_controller<R>(f: impl FnOnce(&mut BrowserController) -> R) -> Option<R> {
    CONTROLLER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut guard) => guard.as_mut().map(f),
        Err(_) => None,
    })
}

pub fn run_browser() {
    let mtm = MainThreadMarker::new().expect("Velox Browser must run on macOS main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

    let first_run = !velox_core::config_path().exists() && !velox_core::data_dir().join("velox.sqlite").exists();
    let mut config = VeloxConfig::load_or_default(&velox_core::config_path());
    let marker = velox_core::data_dir().join("last-release");
    let version = env!("CARGO_PKG_VERSION");
    let signed = objc2_foundation::NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&NSString::from_str("SUPublicEDKey")).is_some();
    let release_changed = signed && !first_run && std::fs::read_to_string(&marker).as_deref().ok() != Some(version);
    if signed { let _ = std::fs::write(marker, version); }
    if !first_run && std::fs::read_to_string(velox_core::config_path()).is_ok_and(|s| !s.contains("usage_enabled")) {
        config.ai.usage_enabled = true;
    }
    if first_run { config.ai.check_updates = signed; config.appearance.theme=velox_core::config::ThemeMode::Light; let _ = config.save(&velox_core::config_path()); }
    let storage = BrowserStorage::open(&velox_core::db_path())
        .unwrap_or_else(|_| BrowserStorage::open_in_memory().expect("in-memory sqlite"));
    let palette = ThemePalette::from_config(&config.appearance);
    let target = VeloxActionTarget::new(mtm);

    app.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*target)));
    setup_main_menu(mtm, &app, &target);
    unsafe {
        objc2_foundation::NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &target,
            sel!(onMenuBeginTracking:),
            Some(objc2_app_kit::NSMenuDidBeginTrackingNotification),
            None,
        );
    }

    // Main macOS window with full-size translucent top bar
    let win_w: CGFloat = 1280.0;
    let win_h: CGFloat = 840.0;
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::FullSizeContentView;
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            CGRect::new(CGPoint::new(100.0, 90.0), CGSize::new(win_w, win_h)),
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str("Velox"));
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    window.setMinSize(CGSize::new(760.0, 480.0));
    window.setMovableByWindowBackground(true);
    window.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*target)));
    theme::apply_window_appearance(&window, palette.is_dark);

    // All-glass window: frosted translucent backdrop; content floats on it as rounded cards
    let root = theme::window_backdrop(mtm, CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(win_w, win_h)));
    if config.appearance.liquid_glass {
        window.setOpaque(false);
        window.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
    }

    let bar_h = config.appearance.top_bar_density.total_height();
    // The bar sits directly on the window glass (no separate slab)
    let top_bar = NSView::initWithFrame(
        NSView::alloc(mtm),
        CGRect::new(CGPoint::new(0.0, win_h - bar_h), CGSize::new(win_w, bar_h)),
    );

    let top_bar_divider = NSView::initWithFrame(
        NSView::alloc(mtm),
        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(win_w, 1.0)),
    );
    top_bar.addSubview(&top_bar_divider);

    let tab_strip_container = NSView::initWithFrame(
        NSView::alloc(mtm),
        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(win_w, 36.0)),
    );
    top_bar.addSubview(&tab_strip_container);

    let ram_badge = NSTextField::labelWithString(&NSString::from_str("— MB"), mtm);
    ram_badge.setFont(Some(&theme::font_mono_digits(11.0)));
    ram_badge.setAlignment(objc2_app_kit::NSTextAlignment::Right);
    top_bar.addSubview(&ram_badge);

    // Row 2 controls
    let target_obj: &objc2::runtime::AnyObject = &target;
    let btn_back = make_toolbar_icon(mtm, "chevron-left", target_obj, sel!(onBack:));
    let btn_forward = make_toolbar_icon(mtm, "chevron-right", target_obj, sel!(onForward:));
    let btn_reload = make_toolbar_icon(mtm, "rotate-cw", target_obj, sel!(onReload:));
    top_bar.addSubview(&btn_back);
    top_bar.addSubview(&btn_forward);
    top_bar.addSubview(&btn_reload);

    let omnibox_box = NSView::initWithFrame(
        NSView::alloc(mtm),
        CGRect::new(CGPoint::new(110.0, 6.0), CGSize::new(620.0, 28.0)),
    );
    let lock_icon_btn = make_toolbar_icon(mtm, "search", target_obj, sel!(onAddressBar:));
    omnibox_box.addSubview(&lock_icon_btn);

    let omnibox_field: Retained<NSTextField> = {
        let f: Retained<VeloxOmniboxField> = unsafe {
            msg_send![
                VeloxOmniboxField::alloc(mtm),
                initWithFrame: CGRect::new(CGPoint::new(28.0, 3.0), CGSize::new(580.0, 22.0))
            ]
        };
        Retained::into_super(f)
    };
    omnibox_field.setBezeled(false);
    omnibox_field.setDrawsBackground(false);
    omnibox_field.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
    omnibox_field.setAlignment(objc2_app_kit::NSTextAlignment::Left);
    omnibox_field.setFont(Some(&theme::font_regular(13.0)));
    if let Some(cell) = omnibox_field.cell() {
        cell.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        cell.setScrollable(true);
    }
    omnibox_field.setPlaceholderString(Some(&NSString::from_str(&format!(
        "Search with {} or enter address",
        config.privacy.search_engine.display_name()
    ))));
    unsafe {
        omnibox_field.setTarget(Some(target_obj));
        omnibox_field.setAction(Some(sel!(onOmniboxSubmit:)));
    }
    omnibox_box.addSubview(&omnibox_field);
    // The address field in the top bar is a launcher: a click opens the command center.
    omnibox_field.setEditable(false);
    omnibox_field.setSelectable(false);
    omnibox_field.setPlaceholderString(Some(&NSString::from_str("Search or enter address")));
    let address_hit = NSButton::initWithFrame(NSButton::alloc(mtm), omnibox_box.bounds());
    address_hit.setBordered(false);
    address_hit.setTitle(&NSString::from_str(""));
    address_hit.setTransparent(true);
    address_hit.setAutoresizingMask(
        objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    address_hit.setToolTip(Some(&NSString::from_str("Go to a page (⌘T)")));
    unsafe {
        address_hit.setTarget(Some(target_obj));
        address_hit.setAction(Some(sel!(onAddressBar:)));
    }
    crate::hover::attach_cursor(&address_hit);
    omnibox_box.addSubview(&address_hit);
    top_bar.addSubview(&omnibox_box);

    let btn_focus = make_toolbar_icon(mtm, "swatch-book", target_obj, sel!(onToggleFocusMods:));
    btn_focus.setToolTip(Some(&NSString::from_str("Focus mode (⇧⌘F)")));
    // Agents: running T3 agents grouped by workspace. The AI drawer stays on ⌘J.
    let btn_update = make_toolbar_icon(mtm, "rotate-cw", target_obj, sel!(onRestartUpdate:));
    btn_update.setToolTip(Some(&NSString::from_str("Restart to update Velox, or install when you quit")));
    btn_update.setHidden(true);
    top_bar.addSubview(&btn_update);
    let btn_ai = make_toolbar_icon(mtm, "bot", target_obj, sel!(onAgents:));
    btn_ai.setToolTip(Some(&NSString::from_str("Agents")));
    btn_ai.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeft);
    btn_ai.setImageHugsTitle(true);
    let btn_hibernate = make_toolbar_icon(mtm, "moon", target_obj, sel!(onHibernateInactive:));
    btn_hibernate.setHidden(true); // available via ⇧⌘H and the File menu
    let btn_settings = make_toolbar_icon(mtm, "settings-2", target_obj, sel!(onOpenSettings:));
    btn_settings.setToolTip(Some(&NSString::from_str("Settings (⌘,)")));
    top_bar.addSubview(&btn_focus);
    top_bar.addSubview(&btn_ai);
    top_bar.addSubview(&btn_hibernate);
    top_bar.addSubview(&btn_settings);

    let btn_downloads = make_toolbar_icon(mtm, "arrow-down-to-line", target_obj, sel!(onDownloadsMenu:));
    btn_downloads.setHidden(true);
    top_bar.addSubview(&btn_downloads);
    let download_ring = objc2_app_kit::NSProgressIndicator::initWithFrame(
        objc2_app_kit::NSProgressIndicator::alloc(mtm),
        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(16.0, 16.0)),
    );
    download_ring.setStyle(objc2_app_kit::NSProgressIndicatorStyle::Spinning);
    download_ring.setIndeterminate(false);
    download_ring.setControlSize(objc2_app_kit::NSControlSize::Small);
    download_ring.setMinValue(0.0);
    download_ring.setMaxValue(100.0);
    download_ring.setHidden(true);
    top_bar.addSubview(&download_ring);
    let btn_space = make_toolbar_icon(mtm, "house", target_obj, sel!(onSpaceMenu:));
    btn_space.setHidden(true);
    top_bar.addSubview(&btn_space);

    let web_viewport = NSView::initWithFrame(
        NSView::alloc(mtm),
        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(win_w, win_h - bar_h)),
    );
    web_viewport.setWantsLayer(true);
    root.addSubview(&web_viewport);
    let split_viewport = NSView::initWithFrame(NSView::alloc(mtm), CGRect::ZERO);
    split_viewport.setWantsLayer(true);
    split_viewport.setHidden(true);
    root.addSubview(&split_viewport);
    let split_divider = crate::split_divider::SplitDivider::new(mtm);
    root.addSubview(&split_divider);

    let ai_drawer = AiDrawerView::new(
        mtm,
        win_h - bar_h,
        &palette,
        config.ai.include_page_text,
    );
    // Side panels sit straight on the frosted window, like the top bar — no separate slab
    let drawer_host = NSView::initWithFrame(
        NSView::alloc(mtm),
        CGRect::new(CGPoint::new(win_w, 0.0), CGSize::new(AI_DRAWER_WIDTH, win_h - bar_h)),
    );
    drawer_host.setWantsLayer(true);
    drawer_host.setHidden(true);
    root.addSubview(&drawer_host);
    let side_scroll = objc2_app_kit::NSScrollView::initWithFrame(objc2_app_kit::NSScrollView::alloc(mtm), CGRect::ZERO);
    side_scroll.setDrawsBackground(false);
    side_scroll.setHasVerticalScroller(true);
    side_scroll.setAutohidesScrollers(true);
    side_scroll.setHidden(true);
    root.addSubview(&side_scroll);
    let dock = crate::dock::Dock::new(mtm);
    root.addSubview(&dock.panel);
    root.addSubview(&top_bar);

    window.setContentView(Some(&root));

    let timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            5.0,
            target_obj,
            sel!(onMaintenanceTick:),
            None,
            true,
        )
    };

    let media_timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(1.5, target_obj, sel!(onMediaTick:), None, true)
    };
    let groups = storage.load_tab_groups().unwrap_or_default();
    let saved_tabs = storage.load_session_tabs().unwrap_or_default();

    let mut ctrl = BrowserController {
        mtm,
        config,
        storage,
        palette,
        action_target: target.clone(),
        window: window.clone(),
        top_bar,
        top_bar_divider,
        tab_strip_container,
        ram_badge,
        memory_sample: MemorySample::default(),
        memory_sampling: false,
        deferred: Default::default(),
        strip_batch: false,
        strip_dirty: false,
        cli_discovery_in_flight: false,
        cli_requests: Vec::new(),
        agent_tab_requests: HashMap::new(),
        btn_back,
        btn_forward,
        btn_reload,
        omnibox_box,
        lock_icon_btn,
        omnibox_field,
        btn_focus,
        btn_update,
        btn_ai,
        btn_hibernate,
        btn_settings,
        web_viewport,
        ai_drawer,
        side_open: false,
        settings_panel: None,
        side_kind: SideKind::Ai,
        command_bar: None,
        tabs: Vec::new(),
        groups,
        active_tab_id: None,
        popups: Vec::new(),
        content_rules: None,
        discovered_clis: Vec::new(),
        tab_btn_ids: Vec::new(),
        tab_title_buttons: HashMap::new(),
        group_btn_ids: Vec::new(),
        group_editor: None,
        switcher: None,
        tab_hover: TabHover::default(),
        find_bar: None,
        permission: None,
        peek: None,
        closed_tabs: Vec::new(),
        split_tab_id: None,
        split_viewport,
        split_pair: None,
        split_ratio: 0.5,
        continuity: Continuity::default(),
        split_divider,
        drag_tab_target: None,
        zen: false,
        btn_downloads,
        download_ring,
        btn_space,
        blocklist: None,
        _media_timer: Some(media_timer),
        cred_prompt: None,
        dock,
        usage_data: Vec::new(),
        drag_ghost: None,
        drag_zone: None,
        brief_yt: None,
        brief_x: None,
        brief_loading: false,
        usage_loading: false,
        t3_panel: None,
        t3_launcher: T3Launcher::default(),
        inspector: InspectorSession::default(),
        projects: ProjectSession::default(),
        terminal: TerminalSession::default(),
        dev_preview: DevPreviewSession::default(),
        developer: DeveloperSession::default(),
        workspace_ui: WorkspaceUi::default(),
        review: ReviewDrawer::default(),
        ipc_screenshot: Default::default(),
        app_panels: HashMap::new(),
        history_panel: None,
        private_store: None,
        unblocked_tabs: HashSet::new(),
        toast: None,
        side_scroll,
        mini: None,
        usage_tip: None,
        usage_tip_pinned: false,
        usage_fetched: None,
        mini_placeholder: None,
        pending_mini: None,
        last_media_tab: None,
        now_playing: None,
        zen_bar_shown: false,
        launch_cover: None,
        drawer_host,
        _key_monitor: None,
        agent: Default::default(),
        favicons: HashMap::new(),
        favicon_pending: HashSet::new(),
        _timer: Some(timer),
    };
    for (host, icon) in [("settings", "settings"), ("later", "bookmark"), ("start", "sunrise")] {
        if let Some(img) = icons::icon(icon, 15.0) {
            ctrl.favicons.insert(host.into(), img);
        }
    }

    ctrl.strip_batch = true;
    ctrl.apply_theme_to_chrome();

    // Restore metadata before mounting only the most recently active tab in this workspace.
    let mut first_in_space = None;
    if !saved_tabs.is_empty() {
        let archive_days = ctrl.config.memory.auto_archive_days as i64;
        let cutoff = now_unix() - archive_days * 86_400;
        let saved_tabs: Vec<PersistedTab> = saved_tabs
            .into_iter()
            .filter(|st| archive_days == 0 || st.pinned || st.last_active_at == 0 || st.last_active_at >= cutoff)
            .collect();
        ctrl.config.spaces.retain(|s| s.id != "private");
        if !ctrl.config.spaces.iter().any(|s| s.id == ctrl.config.current_space) {
            ctrl.config.current_space = "default".into();
        }
        let current_space = ctrl.config.current_space.clone();
        first_in_space = saved_tabs
            .iter()
            .filter(|st| st.space_id == current_space)
            .max_by_key(|st| st.last_active_at)
            .map(|st| st.id.clone());
        for st in saved_tabs {
            if st.space_id == "private" { continue; }
            if st.scroll_y > 0.0 {
                ctrl.continuity.scroll.insert(st.id.clone(), (st.url.clone(), st.scroll_y));
                ctrl.continuity.pending.insert(st.id.clone());
            }
            ctrl.tabs.push(TabEntry {
                id: st.id,
                group_id: st.group_id,
                url: st.url,
                title: st.title,
                pinned: st.pinned,
                last_active: Instant::now(),
                web_view: None,
                delegate: None,
                thumb: None,
                indexed_generation: None,
                indexed_at: Instant::now(),
                space_id: st.space_id,
                muted: false,
                audible: false,
                last_active_unix: st.last_active_at,
            });
        }
    }
    ctrl.continuity.widgets = std::fs::read(velox_core::data_dir().join("widgets.json")).ok().and_then(|b|serde_json::from_slice(&b).ok());
    let saved_windows: Vec<Vec<String>> = std::fs::read(velox_core::data_dir().join("windows.json")).ok()
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    ctrl.continuity.layouts = load_layouts();
    if first_in_space.is_some() {
        first_in_space = ctrl.restore_layout().or(first_in_space);
    }
    ctrl.refresh_space_button();
    ctrl.layout_chrome();
    ctrl.layout_content();
    ctrl.strip_batch = false;
    ctrl.strip_dirty = false;
    if let Some(id) = first_in_space {
        ctrl.activate_tab(&id);
    } else {
        let home = ctrl.config.privacy.homepage_url.clone();
        ctrl.open_tab(Some(home), None, true);
    }
    if !saved_windows.is_empty() { ctrl.restore_page_windows(saved_windows); }
    ctrl.refresh_top_bar_state();

    CONTROLLER.with(|cell| {
        *cell.borrow_mut() = Some(ctrl);
    });

    // Compile privacy content blocker rules asynchronously
    webview::compile_privacy_rules(mtm, |rules| {
        with_controller(|c| {
            c.apply_rules_to_live(&rules);
            c.content_rules = Some(rules);
        });
    });
    webview::load_blocklist(|rules| {
        with_controller(|c| {
            c.apply_rules_to_live(&rules);
            c.blocklist = Some(rules);
        });
    });

    // Start local Unix socket IPC server for `velox-mcp`
    if std::env::var("VELOX_DEVELOPER_IPC").as_deref()==Ok("1") {
        crate::ipc_server::start_ipc_server(handle_ipc_on_main);
    }
    crate::ipc_server::start_agent_server(agent_control::handle_agent_on_main);
    crate::review_ipc::start(handle_review_ipc_on_main);

    window.center();
    window.makeKeyAndOrderFront(None);
    crate::perf::event("first_chrome", format_args!(""));
    crate::perf::after(std::time::Duration::from_millis(40), || {
        with_controller(|c| {
            c.discover_clis();
            c.request_memory_sample();
            c.refresh_agents();
        });
        start_agent_polling();
    });
    crate::perf::after(std::time::Duration::from_millis(900), move || {
        with_controller(|c| {
            if first_run { c.open_tab(Some("velox://settings/#welcome".into()),None,true); }
            else if release_changed { c.open_tab(Some("velox://settings/#whats-new".into()),None,true); }
            else { c.maybe_morning_brief(); }
            if signed || c.config.ai.check_updates { c.check_release(false); }
        });
    });
    install_browser_event_monitor();
    install_tab_drag_monitor();
    crate::media::install();
    window.setAcceptsMouseMovedEvents(true);
    if let Some(root) = window.contentView() {
        use objc2_app_kit::{NSTrackingArea, NSTrackingAreaOptions as O};
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                root.bounds(),
                O::MouseEnteredAndExited | O::ActiveInKeyWindow | O::InVisibleRect,
                Some(&target),
                None,
            )
        };
        root.addTrackingArea(&tracking);
    }
    with_controller(|c| c.show_launch_cover());

    // Start with focus on the page, not the address field
    with_controller(|c| {
        let wv = c.active_webview();
        let _ = c.window.makeFirstResponder(wv.as_deref().map(|w| &**w as &objc2_app_kit::NSResponder));
    });
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    app.run();
}

impl BrowserController {
    fn discover_clis(&mut self) {
        if self.cli_discovery_in_flight {
            return;
        }
        self.cli_discovery_in_flight = true;
        let config = self.config.ai.clone();
        std::thread::spawn(move || {
            let _span = crate::perf::Span::new("ai_cli_discovery");
            let clis = ai_cli::discover_ai_clis(&config);
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    c.cli_discovery_in_flight = false;
                    if config.providers != c.config.ai.providers { c.discover_clis(); return; }
                    c.discovered_clis = clis.clone();
                    c.ai_drawer.set_models(c.mtm, &*c.action_target, clis, &c.config.ai.preferred_cli);
                    c.sync_workspace_assistant();
                    c.push_settings_state();
                    for reply in std::mem::take(&mut c.cli_requests) {
                        let _ = reply.send(IpcResponse::success(&c.discovered_clis));
                    }
                });
            });
        });
    }

    fn active_tab_idx(&self) -> Option<usize> {
        let id = self.active_tab_id.as_deref()?;
        self.tabs.iter().position(|t| t.id == id)
    }

    fn active_webview(&self) -> Option<Retained<WKWebView>> {
        let idx = self.active_tab_idx()?;
        self.tabs[idx].web_view.clone()
    }

    fn apply_theme_to_chrome(&mut self) {
        self.palette = ThemePalette::from_config(&self.config.appearance);
        theme::apply_window_appearance(&self.window, self.palette.is_dark);

        let glass = self.config.appearance.liquid_glass;
        anim::configure(self.config.appearance.animations);
        self.window.setOpaque(!glass);
        let win_bg = if glass {
            objc2_app_kit::NSColor::clearColor()
        } else {
            self.palette.window_bg.clone()
        };
        self.window.setBackgroundColor(Some(&win_bg));
        if let Some(root) = self.window.contentView() {
            // Opaque fallback paints over the frosted backdrop
            // Glass stays light and calm: a soft wash of the window color over the blur
            let wash = self.palette.window_bg.colorWithAlphaComponent(if self.palette.is_dark { 0.35 } else { 0.62 });
            theme::style_view_layer(&root, Some(if glass { &*wash } else { &*self.palette.window_bg }), None, 0.0);
        }
        theme::style_view_layer(&self.top_bar_divider, Some(&self.palette.divider), None, 0.0);
        self.top_bar_divider.setHidden(glass);
        theme::style_view_layer(&self.drawer_host, if glass { None } else { Some(&self.palette.window_bg) }, None, 0.0);
        theme::style_view_layer(&self.omnibox_box, Some(&self.palette.muted_bg), None, 8.0);
        OMNIBOX_EDIT_BG.with(|c| *c.borrow_mut() = Some(self.palette.muted_bg.clone()));
        self.omnibox_field
            .setTextColor(Some(&self.palette.text_primary));
        self.omnibox_field
            .setPlaceholderString(Some(&NSString::from_str(&format!(
                "Search with {} or enter address",
                self.config.privacy.search_engine.display_name()
            ))));

        for btn in [
            &self.btn_back,
            &self.btn_forward,
            &self.btn_reload,
            &self.btn_hibernate,
            &self.btn_settings,
            &self.btn_focus,
            &self.btn_ai,
        ] {
            btn.setContentTintColor(Some(&self.palette.text_secondary));
        }

        self.ram_badge.setTextColor(Some(&self.palette.text_tertiary));
        self.ai_drawer.apply_theme(&self.palette);
        self.refresh_top_bar_state();
        self.rebuild_tab_strip();
    }

    fn layout_all(&mut self) {
        let _span = crate::perf::Span::new("layout");
        self.layout_chrome();
        self.layout_content();
        self.rebuild_tab_strip();
    }

    fn layout_chrome(&mut self) {
        let _span = crate::perf::Span::new("layout_chrome");
        let Some(root) = self.window.contentView() else {
            return;
        };
        let bounds = root.bounds();
        let w = bounds.size.width;
        let h = bounds.size.height;
        let is_fullscreen = self.window.styleMask().contains(NSWindowStyleMask::FullScreen);
        let bar_h = self.config.appearance.top_bar_density.total_height();

        self.top_bar.setFrame(CGRect::new(
            CGPoint::new(0.0, h - bar_h),
            CGSize::new(w, bar_h),
        ));
        self.top_bar_divider.setFrame(CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(w, 1.0),
        ));
        self.position_traffic_lights(bar_h);

        // Single row: [traffic lights] [nav?] [omnibox] [tabs … +] [ram?] [focus ai settings]
        let cy = (bar_h - 26.0) / 2.0;
        // Left: back, forward, reload and the address launcher, then the tabs.
        let mut x: CGFloat = if is_fullscreen { 12.0 } else { 84.0 };
        for btn in [&self.btn_back, &self.btn_forward, &self.btn_reload] {
            btn.setHidden(false);
            btn.setFrame(CGRect::new(CGPoint::new(x, cy), CGSize::new(26.0, 26.0)));
            x += 28.0;
        }
        x += 6.0;
        let address_w: CGFloat = 260.0;
        self.omnibox_box.setHidden(false);
        self.omnibox_box.setFrame(CGRect::new(CGPoint::new(x, cy - 1.0), CGSize::new(address_w, 28.0)));
        self.omnibox_field.setFrame(CGRect::new(CGPoint::new(28.0, 5.0), CGSize::new(address_w - 36.0, 18.0)));
        x += address_w + 10.0;

        let rx = self.layout_right_controls();
        self.tab_strip_container.setFrame(CGRect::new(
            CGPoint::new(x, 0.0),
            CGSize::new((rx - 8.0 - x).max(120.0), bar_h),
        ));
        let side = self.config.appearance.side_tabs && !self.zen;
        self.tab_strip_container.setHidden(side);
        self.refresh_ram_badge();
        self.side_scroll.setHidden(!side);
        if side {
            let inset: CGFloat = if self.config.appearance.liquid_glass { 6.0 } else { 0.0 };
            let content_h = (h - bar_h - inset).max(120.0);
            self.side_scroll.setFrame(CGRect::new(CGPoint::new(inset, inset), CGSize::new(SIDE_TABS_WIDTH, content_h)));
        }

    }

    fn layout_right_controls(&self) -> CGFloat {
        let frame = self.top_bar.bounds();
        let w = frame.size.width;
        let bar_h = frame.size.height;
        let cy = (bar_h - 26.0) / 2.0;
        // Right: the workspace switcher just before the agents button.
        let mut rx = w - 10.0;
        self.btn_settings.setHidden(true);
        self.btn_focus.setHidden(true);
        let ready = PENDING_INSTALL.with(|slot| slot.borrow().is_some());
        self.btn_update.setHidden(!ready);
        if ready {
            self.btn_update.setTitle(&NSString::from_str(if w >= 900.0 { " Restart to update" } else { "" }));
            self.btn_update.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeft);
            self.btn_update.setContentTintColor(Some(&objc2_app_kit::NSColor::controlAccentColor()));
            let width = (self.btn_update.fittingSize().width + 12.0).max(28.0);
            rx -= width;
            self.btn_update.setFrame(CGRect::new(CGPoint::new(rx, cy), CGSize::new(width, 26.0)));
            rx -= 6.0;
        }
        let agents_w = (self.btn_ai.fittingSize().width + 10.0).max(28.0);
        rx -= agents_w;
        self.btn_ai.setFrame(CGRect::new(CGPoint::new(rx, cy), CGSize::new(agents_w, 26.0)));
        rx -= 6.0;
        let space_w = (self.btn_space.fittingSize().width + 20.0).clamp(64.0, 200.0);
        rx -= space_w;
        self.btn_space.setFrame(CGRect::new(CGPoint::new(rx, cy - 1.0), CGSize::new(space_w, 28.0)));
        self.position_workspace_chevron();
        rx -= 6.0;
        let show_ram = self.config.appearance.show_ram_badge;
        self.ram_badge.setHidden(!show_ram);
        if show_ram {
            rx -= 104.0;
            self.ram_badge.setFrame(CGRect::new(
                CGPoint::new(rx, (bar_h - 16.0) / 2.0),
                CGSize::new(100.0, 16.0),
            ));
        }
        self.btn_hibernate.setHidden(true);
        if !self.btn_downloads.isHidden() {
            rx -= 30.0;
            self.btn_downloads.setFrame(CGRect::new(CGPoint::new(rx, cy), CGSize::new(28.0, 26.0)));
            self.download_ring.setFrame(CGRect::new(CGPoint::new(rx + 6.0, cy + 5.0), CGSize::new(16.0, 16.0)));
            rx -= 2.0;
        }

        rx
    }

    fn layout_content(&mut self) {
        let _span = crate::perf::Span::new("layout_content");
        // Content: in glass mode the page floats as a rounded card on the frosted window
        let (full_web, drawer_frame) = self.content_frames(self.side_open);
        let glass = self.config.appearance.liquid_glass && !self.zen;
        // Split view: two page cards side by side
        if self.terminal.bottom {
            if let Some(terminal) = &self.terminal.panel {
                let frame = CGRect::new(CGPoint::new(full_web.origin.x,drawer_frame.origin.y),CGSize::new(full_web.size.width,(full_web.origin.y-drawer_frame.origin.y-6.).max(1.)));
                terminal.panel.root.setFrame(frame);
                terminal.panel.layout_size(frame.size);
            }
        }
        let web_frame = self.layout_split(full_web, glass);
        self.web_viewport.setFrame(web_frame);
        self.sync_agent_overlays();
        theme::style_view_layer(
            &self.web_viewport,
            Some(&self.palette.window_bg),
            None,
            if glass { 10.0 } else { 0.0 },
        );
        self.style_split_focus();
        if let Some(wv) = self.active_webview() {
            self.resize_inspector_page(&wv, self.web_viewport.bounds());
            wv.setNeedsLayout(true);
            wv.setNeedsDisplay(true);
        }
        self.ai_drawer.layout(drawer_frame.size.height);
        if let Some(ref sp) = self.settings_panel {
            sp.layout(drawer_frame.size.height);
        }
        if let Some(ref hp) = self.history_panel {
            hp.layout(drawer_frame.size.height);
        }
        for (p, _) in self.app_panels.values() {
            p.layout(drawer_frame.size.height);
        }
        match self.side_kind {
            SideKind::Inspector => {
                if let Some(inspector) = &self.inspector.panel {
                    inspector.panel.layout_size(drawer_frame.size);
                }
            }
            SideKind::ReviewPreview => {
                if let Some(review) = &self.review.panel {
                    review.panel.layout_size(drawer_frame.size);
                }
            }
            SideKind::Changes => {
                if let Some(changes) = &self.projects.changes {
                    changes.panel.layout_size(drawer_frame.size);
                }
            }
            SideKind::Terminal => {
                if let Some(terminal) = &self.terminal.panel {
                    terminal.panel.layout_size(drawer_frame.size);
                }
            }
            SideKind::Files | SideKind::Code => {
                if let Some(panel) = if self.side_kind == SideKind::Files { &self.developer.panel } else { &self.developer.code } {
                    panel.panel.layout_size(drawer_frame.size);
                }
            }
            SideKind::T3(_) | SideKind::T3Launcher => {
                if let Some(t3) = &self.t3_panel {
                    t3.panel.layout_size(drawer_frame.size);
                }
            }
            _ => {}
        }
        self.layout_dock();
        self.drawer_host.setFrame(drawer_frame);

        self.render_inspector();
    }

    fn layout_right_buttons(&mut self) {
        let _span = crate::perf::Span::new("layout_right_controls");
        let rx = self.layout_right_controls();
        let mut frame = self.tab_strip_container.frame();
        let width = (rx - 8.0 - frame.origin.x).max(120.0);
        if frame.size.width != width {
            frame.size.width = width;
            self.tab_strip_container.setFrame(frame);
            if !self.tab_strip_container.isHidden() {
                self.rebuild_tab_strip();
            }
        }
    }

    fn apply_rules_to_live(&self, rules: &WKContentRuleList) {
        if !(self.config.memory.content_blocking_enabled && self.config.privacy.block_trackers) {
            return;
        }
        for t in &self.tabs {
            if let Some(ref wv) = t.web_view {
                unsafe { wv.configuration().userContentController().addContentRuleList(rules) };
                if let Some(content) = t.delegate.as_ref().and_then(|d| d.popup_content()) {
                    unsafe { content.addContentRuleList(rules) };
                }
            }
        }
    }

    /// (web viewport frame, drawer frame) — drawer frame is off-screen when closed.
    fn content_frames(&self, drawer_open: bool) -> (CGRect, CGRect) {
        let Some(root) = self.window.contentView() else {
            return (CGRect::ZERO, CGRect::ZERO);
        };
        let b = root.bounds();
        let (w, h) = (b.size.width, b.size.height);
        let bar_h = if self.zen { 0.0 } else { self.config.appearance.top_bar_density.total_height() };
        let inset: CGFloat = if self.config.appearance.liquid_glass && !self.zen { 6.0 } else { 0.0 };
        let view_h = (h - bar_h - inset).max(120.0);
        let gap: CGFloat = if self.config.appearance.liquid_glass { 8.0 } else { 0.0 };
        let dock_w = if self.config.appearance.show_dock && !self.zen { crate::dock::DOCK_WIDTH + gap.max(6.0) } else { 0.0 };
        let left_w = if self.config.appearance.side_tabs && !self.zen { SIDE_TABS_WIDTH + gap.max(6.0) } else { 0.0 };
        let available = w - 2.0 * inset - dock_w - left_w;
        let preferred_width = self.side_kind.width();
        let adaptive = matches!(self.side_kind, SideKind::Inspector | SideKind::ReviewPreview | SideKind::Changes | SideKind::Terminal | SideKind::Files | SideKind::Code | SideKind::T3(_) | SideKind::T3Launcher);
        let min_page_width = if adaptive && drawer_open { 200.0 } else { 280.0 };
        let side_w = if adaptive {
            preferred_width.min((available - gap - min_page_width).max(160.0))
        } else {
            preferred_width
        };
        let drawer_w = if drawer_open { side_w + gap } else { 0.0 };
        let web_w = (available - drawer_w).max(min_page_width);
        let bottom = if self.terminal.bottom { (view_h*0.33).min(320.) + 6. } else {0.};
        let web = CGRect::new(CGPoint::new(inset + left_w, inset+bottom), CGSize::new(web_w, view_h-bottom));
        let drawer_x = if drawer_open { inset + left_w + web_w + gap } else { w + 24.0 };
        let drawer = CGRect::new(CGPoint::new(drawer_x, inset), CGSize::new(side_w, view_h));
        (web, drawer)
    }

    /// Puts the right content (AI drawer or Settings) into the glass side host.
    fn mount_side_content(&mut self, kind: SideKind, rebuild: bool) {
        let size = self.content_frames(true).1.size;
        let height = size.height;
        match kind {
            SideKind::Inspector => {
                if let Some(inspector) = &self.inspector.panel {
                    inspector.panel.layout_size(size);
                    theme::glass_set_content(&self.drawer_host, &inspector.panel.root);
                }
            }
            SideKind::ReviewPreview => {
                if let Some(review) = &self.review.panel {
                    review.panel.layout_size(size);
                    theme::glass_set_content(&self.drawer_host, &review.panel.root);
                }
            }
            SideKind::Changes => {
                if let Some(changes) = &self.projects.changes {
                    changes.panel.layout_size(size);
                    theme::glass_set_content(&self.drawer_host, &changes.panel.root);
                }
                self.show_preview_badges();
                self.schedule_preview_probe();
            }
            SideKind::Terminal => {
                if let Some(terminal) = &self.terminal.panel {
                    terminal.panel.layout_size(size);
                    theme::glass_set_content(&self.drawer_host, &terminal.panel.root);
                }
            }
            SideKind::Files | SideKind::Code => {
                if let Some(panel) = if kind == SideKind::Files { &self.developer.panel } else { &self.developer.code } {
                    panel.panel.layout_size(size);
                    theme::glass_set_content(&self.drawer_host, &panel.panel.root);
                }
            }
            SideKind::T3(_) | SideKind::T3Launcher => {
                if let Some(t3) = &self.t3_panel {
                    t3.panel.layout_size(size);
                    theme::glass_set_content(&self.drawer_host, &t3.panel.root);
                }
            }
            SideKind::Ai => {
                self.settings_panel = None; // free it while hidden
                self.ai_drawer.layout(height);
                theme::glass_set_content(&self.drawer_host, &self.ai_drawer.root);
                self.ai_drawer.focus();
            }
            SideKind::Settings => {
                if rebuild || self.settings_panel.is_none() {
                    let keep_scroll = self.settings_panel.as_ref().map(|p| p.scroll_offset());
                    let history = self.storage.search_history("", 8).unwrap_or_default();
                    let target_obj: &objc2::runtime::AnyObject = &self.action_target;
                    self.settings_panel = Some(SettingsPanel::new(
                        self.mtm,
                        &self.config,
                        &self.palette,
                        target_obj,
                        self.discovered_clis.clone(),
                        &history,
                        height,
                    ));
                    if let (Some(p), Some(off)) = (self.settings_panel.as_ref(), keep_scroll) {
                        p.set_scroll_offset(off);
                    }
                }
                if let Some(ref sp) = self.settings_panel {
                    theme::glass_set_content(&self.drawer_host, &sp.root);
                }
            }
            SideKind::History => {
                if self.history_panel.is_none() {
                    let target: Retained<VeloxActionTarget> = self.action_target.clone();
                    let delegate = objc2::runtime::ProtocolObject::from_ref(&*target);
                    self.history_panel = Some(crate::history_panel::HistoryPanel::new(self.mtm, height, &self.palette, &target, delegate));
                }
                if let Some(ref hp) = self.history_panel {
                    hp.layout(height);
                    theme::glass_set_content(&self.drawer_host, &hp.root);
                }
                self.refresh_history_panel();
            }
            SideKind::App(i) => {
                let Some(app) = self.config.dock_apps.get(i).cloned() else { return };
                if !self.app_panels.contains_key(&app.id) {
                    let delegate = VeloxWebDelegate::new(self.mtm, format!("app:{}", app.id), true);
                    let wv = webview::build_tab_webview(
                        self.mtm,
                        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(400.0, height)),
                        &self.config,
                        &delegate,
                        self.content_rules.as_deref(),
                        self.blocklist.as_deref(),
                        None,
                    );
                    if let Some(u) = NSURL::URLWithString(&NSString::from_str(&app.url)) {
                        let _ = unsafe { wv.loadRequest(&NSURLRequest::requestWithURL(&u)) };
                    }
                    let target: Retained<VeloxActionTarget> = self.action_target.clone();
                    let panel = crate::dock::AppPanel::new(self.mtm, &app.name, wv, height, &self.palette, &target);
                    self.app_panels.insert(app.id.clone(), (panel, delegate));
                }
                if let Some((panel, _)) = self.app_panels.get(&app.id) {
                    panel.layout(height);
                    theme::glass_set_content(&self.drawer_host, &panel.root);
                }
            }
        }
        self.layout_dock();
    }

    /// Opens / switches / closes the right side panel. The page card shrinks with a soft
    /// spring while the glass panel glides in; switching panels crossfades in place.
    fn set_side_panel(&mut self, kind: Option<SideKind>) {
        if let Some(chat @ (SideKind::T3(_) | SideKind::T3Launcher)) = kind {
            self.continuity.chat = Some(chat);
        }
        self.cancel_review_share_on_panel_change(kind);
        if self.side_open && Some(self.side_kind) != kind
            && matches!(self.side_kind, SideKind::T3(_) | SideKind::T3Launcher)
        {
            self.review.selected_t3 = self.selected_review_chat();
        }
        if kind != Some(SideKind::T3Launcher) {
            self.t3_launcher.composer = None;
        }
        if self.inspector_is_open() && kind != Some(SideKind::Inspector) {
            self.reset_inspector_capture("");
            self.inspector.viewport = (None, None);
        }
        let viewport = self.web_viewport.clone();
        let host = self.drawer_host.clone();
        if let Some(ref wv) = self.active_webview() {
            wv.setAutoresizingMask(
                objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
                    | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
            );
        }
        match kind {
            Some(k) if self.side_open && self.side_kind == k => {}
            Some(k) if self.side_open => {
                anim::crossfade(&host, 0.2);
                self.side_kind = k;
                self.mount_side_content(k, false);
                let (web, drawer) = self.content_frames(true);
                anim::animate_spring(
                    0.36,
                    move || {
                        host.animator().setFrame(drawer);
                        viewport.animator().setFrame(web);
                    },
                    Some(Box::new(|| {
                        with_controller(|c| c.layout_content());
                    })),
                );
            }
            Some(k) => {
                self.side_kind = k;
                self.side_open = true;
                self.mount_side_content(k, false);
                let (web, drawer) = self.content_frames(true);
                host.setFrame(CGRect::new(CGPoint::new(drawer.origin.x + 40.0, drawer.origin.y), drawer.size));
                host.setAlphaValue(0.0);
                host.setHidden(false);
                anim::animate_spring(
                    0.38,
                    move || {
                        host.animator().setFrame(drawer);
                        host.animator().setAlphaValue(1.0);
                        viewport.animator().setFrame(web);
                    },
                    Some(Box::new(|| {
                        with_controller(|c| c.layout_content());
                    })),
                );
            }
            None => {
                if !self.side_open {
                    return;
                }
                self.side_open = false;
                if self.focus_is_in(&host) {
                    self.focus_page();
                }
                let (web, _) = self.content_frames(false);
                let (_, drawer_open) = self.content_frames(true);
                let exit = CGRect::new(CGPoint::new(drawer_open.origin.x + 40.0, drawer_open.origin.y), drawer_open.size);
                let host2 = host.clone();
                anim::animate_spring(
                    0.32,
                    move || {
                        host.animator().setFrame(exit);
                        host.animator().setAlphaValue(0.0);
                        viewport.animator().setFrame(web);
                    },
                    Some(Box::new(move || {
                        with_controller(|c| {
                            if !c.side_open {
                                host2.setHidden(true);
                                host2.setAlphaValue(1.0);
                                c.settings_panel = None;
                            }
                            c.layout_content();
                        });
                    })),
                );
            }
        }
        self.refresh_top_bar_state();
    }

    // ---- Floating search / address bar -------------------------------------------------------

    fn open_command_bar(&mut self, target_tab: Option<String>, query: &str) {
        self.hide_tab_preview();
        self.close_workspaces();
        self.close_command_bar();
        if let Some(sw) = self.switcher.take() {
            sw.dismiss();
        }
        let initial = match (&target_tab, query.is_empty()) {
            (_, false) => query.to_string(),
            (Some(id), true) => self.tabs.iter().find(|t| &t.id == id && t.url!="about:blank").map(|t| t.url.clone()).unwrap_or_default(),
            (None, true) => String::new(),
        };
        let Some(root) = self.window.contentView() else { return };
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let delegate = objc2::runtime::ProtocolObject::from_ref(&*target);
        let bar = CommandBar::open(
            self.mtm,
            &root,
            self.web_viewport.frame(),
            &initial,
            target_tab,
            &self.palette,
            &target,
            delegate,
        );
        self.command_bar = Some(bar);
        self.refresh_command_styles();
        if !query.is_empty() || initial.is_empty() {
            self.refresh_command_suggestions();
        }
    }

    /// Turns the bar into a site search (from Tab or picking "@youtube" in the list).
    fn apply_scope(&mut self, id: &str) {
        let Some(sc) = crate::command_bar::Scope::by_id(id) else { return };
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let palette = &self.palette;
        if let Some(bar) = self.command_bar.as_mut() {
            bar.set_scope(Some(sc), "", palette, &target);
            if let Some(win) = bar.field.window() {
                let _ = win.makeFirstResponder(Some(&bar.field));
            }
        }
        self.refresh_command_suggestions();
    }

    /// ⌫ on an empty scoped bar removes the badge.
    fn clear_scope_if_empty(&mut self) -> bool {
        let Some(bar) = self.command_bar.as_ref() else { return false };
        if bar.scope.is_none() || !bar.text().is_empty() {
            return false;
        }
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let palette = &self.palette;
        if let Some(bar) = self.command_bar.as_mut() {
            bar.set_scope(None, "", palette, &target);
        }
        self.refresh_command_suggestions();
        true
    }

    /// Site-style chips in the bar when it edits the current tab's address.
    fn refresh_command_styles(&mut self) {
        let editing_active = self.command_bar.as_ref().is_some_and(|b| b.target_tab.is_some() && b.target_tab == self.active_tab_id);
        let mut styles: Vec<(isize, String, bool)> = Vec::new();
        if editing_active {
            let host = self.current_host();
            if velox_core::site_mods::site_key_for_host(&host).is_some() {
                let on = self.config.focus_mods.master_enabled;
                let choice = velox_core::focus_mods::style_choice(&self.config.focus_mods, &host);
                styles.push((-1, "Original".into(), !on || choice == "off"));
                if velox_core::site_mods::has_focus_style(&host) {
                    styles.push((-2, "Focus".into(), on && choice == "focus"));
                }
                for (i, m) in velox_core::site_mods::SITE_MODS.iter().enumerate() {
                    if velox_core::focus_mods::host_matches_pattern(&host, m.hosts) {
                        styles.push((i as isize, m.name.to_string(), on && choice == m.id));
                    }
                }
            }
            if !host.is_empty() && !host.starts_with("velox") {
                styles.push((-3, "AI style".into(), false));
            }
        }
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let palette = &self.palette;
        if let Some(bar) = self.command_bar.as_mut() {
            bar.set_styles(styles, palette, &target);
        }
    }

    fn close_command_bar(&mut self) {
        if let Some(bar) = self.command_bar.take() {
            bar.dismiss();
            if let Some(wv) = self.active_webview() {
                let _ = self.window.makeFirstResponder(Some(&wv));
            }
        }
    }

    fn move_command_selection(&mut self, delta: isize) {
        let palette = &self.palette;
        if let Some(bar) = self.command_bar.as_mut() {
            bar.move_selection(delta, palette);
        }
    }

    /// Suggestions: go / search first, then matching open tabs, then history.
    fn refresh_command_suggestions(&mut self) {
        let Some(q) = self.command_bar.as_ref().map(|b| b.text()) else { return };
        // `@youtube ` / `@x ` → turn the prefix into a site badge
        if self.command_bar.as_ref().is_some_and(|b| b.scope.is_none()) {
            if let Some((scope, rest)) = crate::command_bar::parse_scope_prefix(&q) {
                let target: Retained<VeloxActionTarget> = self.action_target.clone();
                let palette = &self.palette;
                if let Some(bar) = self.command_bar.as_mut() {
                    bar.set_scope(Some(scope), &rest, palette, &target);
                }
                return self.refresh_command_suggestions();
            }
        }
        let scope = self.command_bar.as_ref().and_then(|b| b.scope);
        let q = q.trim().to_string();
        let private = self.config.current_space == "private";
        let mut out: Vec<Suggestion> = Vec::new();
        if let Some(sc) = scope {
            out.push(Suggestion {
                title: if q.is_empty() { format!("Open {}", sc.name) } else { q.clone() },
                detail: if q.is_empty() { String::new() } else { format!("Search {}", sc.name) },
                target: format!("scope:{}:{}", sc.id, q),
                icon: None,
                lucide: if q.is_empty() { "arrow-up-right" } else { "search" },
            });
            // Earlier visits on that site that match
            let site = host_of(sc.home).trim_start_matches("www.").to_string();
            let ql = q.to_lowercase();
            for h in if private { vec![] } else { self.storage.search_history(&q, 40).unwrap_or_default() } {
                if out.len() >= 7 || !host_of(&h.url).ends_with(&site) || h.title.trim().is_empty() {
                    continue;
                }
                if !ql.is_empty() && !h.title.to_lowercase().contains(&ql) {
                    continue;
                }
                out.push(Suggestion {
                    title: h.title.clone(),
                    detail: short_host_or_title(&h.url),
                    target: h.url.clone(),
                    icon: self.favicons.get(&host_of(&h.url)).cloned(),
                    lucide: "history",
                });
            }
        } else if q.starts_with('@') && !q.contains(' ') {
            // Offer the sites you can search
            let part = q[1..].to_lowercase();
            for sc in crate::command_bar::SCOPES.iter().filter(|s| s.aliases.iter().any(|a| a.starts_with(&part))) {
                out.push(Suggestion {
                    title: format!("@{}", sc.aliases[0]),
                    detail: format!("Search {}", sc.name),
                    target: format!("pickscope:{}", sc.id),
                    icon: self.favicons.get(&host_of(sc.home)).cloned(),
                    lucide: "at-sign",
                });
            }
        } else if q.is_empty() {
            for (url, title) in (!private).then(|| self.storage.list_favorites()).unwrap_or_default().into_iter().take(8) {
                out.push(Suggestion {
                    title: if title.is_empty() { url.clone() } else { title },
                    detail: short_host_or_title(&url),
                    target: url.clone(),
                    icon: self.favicons.get(&host_of(&url)).cloned(),
                    lucide: "star",
                });
            }
        } else if q.starts_with('>') {
            out = self.command_suggestions(&q);
        } else if !q.is_empty() {
            let looks_like_url = q.starts_with("http://")
                || q.starts_with("https://")
                || (q.contains('.') && !q.contains(' '))
                || q.starts_with("localhost");
            out.push(Suggestion {
                title: q.clone(),
                detail: if looks_like_url {
                    "Open".into()
                } else {
                    format!("Search {}", self.config.privacy.search_engine.display_name())
                },
                target: q.clone(),
                icon: None,
                lucide: if looks_like_url { "arrow-up-right" } else { "search" },
            });
            let ql = q.to_lowercase();
            for t in self
                .tabs
                .iter()
                .filter(|t| t.space_id == self.config.current_space)
                .filter(|t| t.title.to_lowercase().contains(&ql) || t.url.to_lowercase().contains(&ql))
                .take(3)
            {
                out.push(Suggestion {
                    title: if t.title.is_empty() { short_host_or_title(&t.url) } else { t.title.clone() },
                    detail: "Switch to tab".into(),
                    target: format!("tab:{}", t.id),
                    icon: self.favicons.get(&host_of(&t.url)).cloned(),
                    lucide: "app-window",
                });
            }
            // Found by what the page said (local content index), with "today / yesterday" understood
            let (words, since) = content_query(&q);
            if !private && words.chars().count() >= 3 {
                for hit in self.storage.search_pages(&words, 6, since) {
                    if out.len() >= 6 || out.iter().any(|s| s.target == hit.url) {
                        continue;
                    }
                    let open = self.tabs.iter().find(|t| t.url == hit.url && t.space_id == self.config.current_space);
                    let snippet: String = hit.snippet.chars().take(80).collect();
                    out.push(Suggestion {
                        title: if hit.title.trim().is_empty() { short_host_or_title(&hit.url) } else { hit.title.clone() },
                        detail: if open.is_some() { "Open tab · found in page".into() } else { format!("“{}”", snippet.trim()) },
                        target: open.map(|t| format!("tab:{}", t.id)).unwrap_or_else(|| hit.url.clone()),
                        icon: self.favicons.get(&host_of(&hit.url)).cloned(),
                        lucide: "file-search",
                    });
                }
            }
            for h in if private { vec![] } else { self.storage.search_history(&q, 8).unwrap_or_default() } {
                let h_title = if h.title.trim().is_empty() { h.url.clone() } else { h.title.clone() };
                let dup = out.iter().any(|s| s.target == h.url || s.title == h_title)
                    || self.tabs.iter().any(|t| t.url == h.url);
                if out.len() >= 8 || dup {
                    continue;
                }
                out.push(Suggestion {
                    title: if h.title.trim().is_empty() { h.url.clone() } else { h.title.clone() },
                    detail: short_host_or_title(&h.url),
                    target: h.url.clone(),
                    icon: self.favicons.get(&host_of(&h.url)).cloned(),
                    lucide: "history",
                });
            }
        }
        // Natural-language finding: "the github PR about auth from yesterday"
        if scope.is_none() && q.len() >= 2 && !q.starts_with(['>', '@']) && !q.contains("://") {
            for (i, action) in self.command_suggestions(&q).into_iter().take(2).enumerate() {
                out.insert((i+1).min(out.len()), action);
            }
            out.truncate(8);
        }
        if !private && scope.is_none() && !q.starts_with('>') && !q.starts_with('@') && q.split_whitespace().count() >= 3 {
            out.push(Suggestion {
                title: format!("Ask AI to find “{q}”"),
                detail: "Searches your tabs and recent pages".into(),
                target: format!("aifind:{q}"),
                icon: None,
                lucide: "sparkles",
            });
        }
        // Warm DNS for the likely destinations before Return is pressed
        for sug in out.iter().take(if private { 0 } else { 3 }) {
            let h = host_of(&self.config.resolve_omnibox_input(&sug.target));
            if !h.is_empty() && !sug.target.starts_with("cmd:") && !sug.target.starts_with("tab:") {
                crate::passwords::dns_prefetch(h);
            }
        }
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let palette = &self.palette;
        if let Some(bar) = self.command_bar.as_mut() {
            bar.set_suggestions(out, palette, &target);
        }
    }

    fn submit_command_bar(&mut self, pick: Option<usize>) {
        let Some(bar) = self.command_bar.as_ref() else { return };
        let text = bar.text();
        let idx = pick.unwrap_or(bar.selected);
        let chosen = bar.suggestions.get(idx).map(|s| s.target.clone()).unwrap_or(text.clone());
        // Picking "@youtube" from the list = become that scope, keep the bar open
        if let Some(id) = chosen.strip_prefix("pickscope:") {
            self.apply_scope(id);
            return;
        }
        if let Some(q) = chosen.strip_prefix("aifind:") {
            let q = q.to_string();
            self.ai_find(&q);
            return;
        }
        // In a scope, Return searches the site (unless a history row was chosen)
        let chosen = match (bar.scope, chosen.strip_prefix("scope:")) {
            (_, Some(rest)) => {
                let (id, q) = rest.split_once(':').unwrap_or((rest, ""));
                crate::command_bar::Scope::by_id(id).map(|s| s.url_for(q)).unwrap_or_default()
            }
            (Some(sc), None) if bar.suggestions.is_empty() => sc.url_for(&text),
            _ => chosen,
        };
        let target_tab = bar.target_tab.clone();
        self.close_command_bar();
        if chosen.trim().is_empty() {
            return;
        }
        if let Some(cmd) = chosen.strip_prefix("cmd:") {
            self.run_user_command(cmd);
        } else if let Some(cmd) = chosen.trim().strip_prefix('>') {
            self.run_user_command(cmd.trim());
        } else if let Some(id) = chosen.strip_prefix("tab:") {
            self.activate_tab(id);
        } else if let Some(id) = target_tab {
            self.navigate_tab(&id, &chosen);
        } else {
            self.open_tab(Some(chosen), None, true);
        }
    }

    // ---- Ctrl+Tab switcher ------------------------------------------------------------------

    /// All tabs in tab-bar order (groups in place, including collapsed groups' tabs).
    fn tab_display_order(&self) -> Vec<usize> {
        let cur = self.config.current_space.as_str();
        let mut out: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.pinned && t.space_id == cur && !self.continuity.windows.contains_key(&t.id))
            .map(|(i, _)| i)
            .collect();
        let mut seen_groups: HashSet<&str> = HashSet::new();
        for (ti, tab) in self.tabs.iter().enumerate() {
            if tab.pinned || tab.space_id != cur || self.continuity.windows.contains_key(&tab.id) {
                continue;
            }
            match tab.group_id.as_deref().filter(|g| self.groups.iter().any(|x| x.id == *g)) {
                Some(gid) => {
                    if seen_groups.insert(gid) {
                        for (tj, t) in self.tabs.iter().enumerate() {
                            if t.group_id.as_deref() == Some(gid) && !t.pinned && t.space_id == cur && !self.continuity.windows.contains_key(&t.id) {
                                out.push(tj);
                            }
                        }
                    }
                }
                None => out.push(ti),
            }
        }
        out
    }

    fn snapshot_tab(&mut self, tab_id: &str) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else { return };
        let Some(generation) = tab.document_generation() else { return };
        if tab.cached_thumb().is_none() {
            crate::perf::enqueue(&mut self.deferred.thumbnails, tab_id, generation);
            self.schedule_idle_work();
        }
    }

    fn capture_tab_thumbnail(&mut self, id: String, generation: u64) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        if tab.document_generation() != Some(generation) || tab.cached_thumb().is_some() {
            return;
        }
        let Some(wv) = &tab.web_view else { return };
        if unsafe { wv.isLoading() } {
            return;
        }
        let in_flight = self.deferred.snapshot_in_flight.clone();
        in_flight.set(true);
        let span = std::rc::Rc::new(crate::perf::Span::new("snapshot"));
        let cfg = unsafe { objc2_web_kit::WKSnapshotConfiguration::new(self.mtm) };
        unsafe { cfg.setSnapshotWidth(Some(&objc2_foundation::NSNumber::new_f64(TAB_PREVIEW_WIDTH))) };
        let block = block2::RcBlock::new(move |img: *mut NSImage, _err: *mut objc2_foundation::NSError| {
            let _span = &span;
            in_flight.set(false);
            with_controller(|c| {
                c.schedule_idle_work();
                let Some(img) = (unsafe { Retained::retain(img) }) else { return };
                let Some(tab) = c.tabs.iter_mut().find(|t| t.id == id && t.document_generation() == Some(generation)) else {
                    return;
                };
                if let Some(sw) = c.switcher.as_ref() {
                    sw.update_thumb(&id, &img);
                }
                if let Some(card) = c.tab_hover.card.as_ref().filter(|card| card.tab_id == id) {
                    card.set_snapshot(Some(&img));
                }
                tab.thumb = Some((generation, img));
            });
        });
        unsafe { wv.takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &block) };
    }

    fn schedule_idle_work(&mut self) {
        let waiting_for_thumbnail = !self.deferred.snapshot_in_flight.get() && !self.deferred.thumbnails.is_empty();
        if self.deferred.scheduled || !(waiting_for_thumbnail || !self.deferred.index.is_empty() || !self.deferred.writes.is_empty()) {
            return;
        }
        self.deferred.scheduled = true;
        crate::perf::after(crate::perf::INTERACTION_SETTLE, || {
            with_controller(|c| c.run_idle_work());
        });
    }

    fn run_idle_work(&mut self) {
        self.deferred.scheduled = false;
        if self.deferred.last_input.elapsed() >= crate::perf::INTERACTION_SETTLE {
            if !self.deferred.snapshot_in_flight.get() {
                if let Some((id, generation)) = self.deferred.thumbnails.pop_front() {
                    self.capture_tab_thumbnail(id, generation);
                }
            }
            if let Some((id, generation)) = self.deferred.index.pop_front() {
                self.index_tab_text(&id, generation);
            }
            if let Some(write) = self.deferred.writes.pop_front() {
                let (id, generation, url, title, text) = write;
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id && tab.document_generation() == Some(generation)) {
                    let _span = crate::perf::Span::new("sqlite_fts");
                    if self.storage.index_page(&url, &title, &text).is_ok() {
                        tab.indexed_generation = Some(generation);
                        tab.indexed_at = Instant::now();
                    }
                }
            }
        }
        self.schedule_idle_work();
    }

    fn open_switcher(&mut self, delta: isize) {
        self.hide_tab_preview();
        if let Some(sw) = self.switcher.as_mut() {
            sw.step(delta);
            return;
        }
        let order = self.tab_display_order();
        if order.len() < 2 {
            return;
        }
        if let Some(ed) = self.group_editor.take() {
            ed.popover.close();
        }
        let active_pos = order
            .iter()
            .position(|&i| self.active_tab_id.as_deref() == Some(self.tabs[i].id.as_str()))
            .unwrap_or(0);
        let start = (active_pos as isize + delta).rem_euclid(order.len() as isize) as usize;
        let infos: Vec<CardInfo> = order
            .iter()
            .map(|&i| {
                let t = &self.tabs[i];
                let group = t
                    .group_id
                    .as_ref()
                    .and_then(|gid| self.groups.iter().find(|g| &g.id == gid))
                    .map(|g| (g.name.clone(), g.color.clone(), g.icon.clone()));
                CardInfo {
                    tab_id: t.id.clone(),
                    title: if t.title.trim().is_empty() { short_host_or_title(&t.url) } else { t.title.clone() },
                    favicon: self.favicons.get(&host_of(&t.url)).cloned(),
                    thumb: t.cached_thumb().cloned(),
                    sleeping: t.web_view.is_none(),
                    group,
                }
            })
            .collect();
        let Some(root) = self.window.contentView() else { return };
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        self.switcher = Some(TabSwitcher::open(self.mtm, &root, infos, start, &self.palette, &target));
        // Fresh picture of the page we're on right now
        if let Some(id) = self.active_tab_id.clone() {
            self.snapshot_tab(&id);
        }
    }

    fn close_switcher(&mut self, commit: bool) {
        let Some(sw) = self.switcher.take() else { return };
        let target = sw.selected_tab_id();
        sw.dismiss();
        if commit {
            if let Some(id) = target {
                if self.active_tab_id.as_deref() != Some(id.as_str()) {
                    self.activate_tab(&id);
                }
            }
        }
    }

    /// Vertically centers the macOS traffic lights inside the single-row bar.
    fn position_traffic_lights(&self, bar_h: CGFloat) {
        let Some(close) = self.window.standardWindowButton(NSWindowButton::CloseButton) else {
            return;
        };
        let Some(mini) = self.window.standardWindowButton(NSWindowButton::MiniaturizeButton) else {
            return;
        };
        let Some(zoom) = self.window.standardWindowButton(NSWindowButton::ZoomButton) else {
            return;
        };
        let Some(container) = (unsafe { close.superview().and_then(|v| v.superview()) }) else {
            return;
        };
        let btn_h = close.frame().size.height;
        let top = ((bar_h - btn_h) / 2.0).round();
        let mut frame = container.frame();
        frame.size.height = btn_h + top;
        frame.origin.y = self.window.frame().size.height - frame.size.height;
        container.setFrame(frame);
        let spacing = 20.0;
        for (i, b) in [&close, &mini, &zoom].into_iter().enumerate() {
            let mut f = b.frame();
            f.origin.x = 14.0 + i as CGFloat * spacing;
            f.origin.y = 0.0;
            b.setFrameOrigin(f.origin);
        }
    }

    fn tab_menu(&self, strip_idx: usize, tab: &TabEntry) -> Retained<NSMenu> {
        let mtm = self.mtm;
        let target: &objc2::runtime::AnyObject = &self.action_target;
        let menu = NSMenu::new(mtm);
        let base = strip_idx as isize * 1000;
        menu.addItem(&context_item(mtm,"Move tab to new window",Some("app-window"),sel!(onTabMenu:),base+16,target));
        menu.addItem(&context_item(mtm, "Add to new group", Some("folder-plus"), sel!(onTabMenu:), base, target));
        if !self.groups.is_empty() {
            let sub = NSMenu::new(mtm);
            for (gi, g) in self.groups.iter().enumerate() {
                if tab.group_id.as_deref() == Some(g.id.as_str()) {
                    continue;
                }
                let item = context_item(mtm, &g.name, Some(&g.icon), sel!(onTabMenu:), base + 100 + gi as isize, target);
                sub.addItem(&item);
            }
            if sub.numberOfItems() > 0 {
                let holder = context_item(mtm, "Move to group", Some("folder-input"), sel!(onTabMenu:), -1, target);
                unsafe { holder.setAction(None) };
                holder.setSubmenu(Some(&sub));
                menu.addItem(&holder);
            }
        }
        if tab.group_id.is_some() {
            menu.addItem(&context_item(mtm, "Remove from group", Some("folder-minus"), sel!(onTabMenu:), base + 1, target));
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&context_item(mtm, if tab.pinned { "Unpin tab" } else { "Pin tab" }, Some(if tab.pinned { "pin-off" } else { "pin" }), sel!(onTabMenu:), base + 4, target));
        if tab.space_id != "private" {
            let sub = NSMenu::new(mtm);
            let grant = self.agent.allowed(&tab.id,&tab.url);
            for (i,label) in ["Stop and block this tab","Read only","Allow interaction"].iter().enumerate() {
                let item = context_item(mtm,label,None,sel!(onTabMenu:),base+13+i as isize,target);
                if (i==1 && grant==Some(false)) || (i==2 && grant==Some(true)) {item.setState(1);}
                sub.addItem(&item);
            }
            let holder = context_item(mtm,"Browser agents on this site",Some("bot"),sel!(onTabMenu:),-1,target);
            unsafe {holder.setAction(None)};
            holder.setSubmenu(Some(&sub));
            menu.addItem(&holder);
        }
        let fav = self.storage.is_favorite(&tab.url);
        menu.addItem(&context_item(mtm, if fav { "Remove from favorites" } else { "Add to favorites" }, Some("star"), sel!(onTabMenu:), base + 7, target));
        let host = host_of(&tab.url).trim_start_matches("www.").to_string();
        if !host.is_empty() {
            let sub = NSMenu::new(mtm);
            let allow = self.config.privacy.ad_allowlist.iter().any(|h| h == &host);
            let zoom_saved = self.config.privacy.site_zoom.contains_key(&host);
            sub.addItem(&context_item(mtm, if allow { "Block ads again" } else { "Allow ads on this site" }, Some("shield"), sel!(onTabMenu:), base + 8, target));
            sub.addItem(&context_item(mtm, if zoom_saved { "Forget zoom level" } else { "Remember zoom level" }, Some("zoom-in"), sel!(onTabMenu:), base + 9, target));
            sub.addItem(&context_item(mtm, "Reset camera & microphone", Some("video-off"), sel!(onTabMenu:), base + 10, target));
            sub.addItem(&context_item(mtm, "Clear site data", Some("trash-2"), sel!(onTabMenu:), base + 11, target));
            let holder = context_item(mtm, &format!("Site settings · {host}"), Some("sliders-horizontal"), sel!(onTabMenu:), -1, target);
            unsafe { holder.setAction(None) };
            holder.setSubmenu(Some(&sub));
            menu.addItem(&holder);
        }
        if self.active_tab_id.as_deref() != Some(tab.id.as_str()) {
            menu.addItem(&context_item(mtm, "Open in split view", Some("columns-2"), sel!(onTabMenu:), base + 5, target));
        }
        if tab.audible || tab.muted {
            menu.addItem(&context_item(mtm, if tab.muted { "Unmute tab" } else { "Mute tab" }, Some(if tab.muted { "volume-2" } else { "volume-x" }), sel!(onTabMenu:), base + 6, target));
        }
        if tab.web_view.is_some() {
            menu.addItem(&context_item(mtm, "Open in mini player", Some("picture-in-picture"), sel!(onTabMenu:), base + 12, target));
            menu.addItem(&context_item(mtm, "Sleep tab", Some("moon"), sel!(onTabMenu:), base + 2, target));
        }
        menu.addItem(&context_item(mtm, "Close tab", Some("x"), sel!(onTabMenu:), base + 3, target));
        menu
    }

    fn group_menu(&self, group_idx: usize, group: &TabGroupRecord) -> Retained<NSMenu> {
        let mtm = self.mtm;
        let target: &objc2::runtime::AnyObject = &self.action_target;
        let menu = NSMenu::new(mtm);
        let base = group_idx as isize * 1000;
        menu.addItem(&context_item(mtm, "Edit group…", Some("pencil"), sel!(onGroupMenu:), base, target));
        menu.addItem(&context_item(
            mtm,
            if group.collapsed { "Expand" } else { "Collapse" },
            Some(if group.collapsed { "chevrons-left-right" } else { "chevrons-right-left" }),
            sel!(onGroupMenu:),
            base + 1,
            target,
        ));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&context_item(mtm, "Ungroup", Some("ungroup"), sel!(onGroupMenu:), base + 2, target));
        menu.addItem(&context_item(mtm, "Close group", Some("x"), sel!(onGroupMenu:), base + 3, target));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&context_item(mtm, "Summarize group with AI", Some("sparkles"), sel!(onGroupMenu:), base + 4, target));
        menu
    }

    fn rebuild_tab_strip(&mut self) {
        if self.strip_batch {
            self.strip_dirty = true;
            return;
        }
        let _span = crate::perf::Span::new("strip");
        crate::perf::strip_update();
        self.tab_title_buttons.clear();
        if self.config.appearance.side_tabs && !self.zen {
            self.tab_btn_ids.clear();
            self.group_btn_ids.clear();
            self.rebuild_side_tabs();
            return;
        }
        anim::crossfade(&self.tab_strip_container, 0.16);
        let existing: Vec<Retained<NSView>> = self.tab_strip_container.subviews().to_vec();
        for sv in existing {
            sv.removeFromSuperview();
        }
        self.tab_btn_ids.clear();
        self.group_btn_ids.clear();

        let strip_h = self.tab_strip_container.bounds().size.height;
        let strip_w = self.tab_strip_container.bounds().size.width;
        let item_h: CGFloat = 28.0;
        let item_y = (strip_h - item_h) / 2.0;
        let target_retained = self.action_target.clone();
        let target_obj: &objc2::runtime::AnyObject = &target_retained;
        let show_groups = self.config.appearance.show_tab_groups;
        let is_dark = self.palette.is_dark;

        // Sequence: group chip followed by its tabs (at the position of its first tab),
        // then ungrouped tabs in their natural order.
        enum Item {
            Group(usize),
            Tab(usize),
        }
        let mut seq: Vec<Item> = Vec::new();
        let mut emitted: HashSet<String> = HashSet::new();
        let cur_space = self.config.current_space.clone();
        for (ti, tab) in self.tabs.iter().enumerate() {
            if tab.pinned || tab.space_id != cur_space || self.continuity.windows.contains_key(&tab.id) {
                continue;
            }
            let gidx = tab
                .group_id
                .as_ref()
                .filter(|_| show_groups)
                .and_then(|gid| self.groups.iter().position(|g| &g.id == gid));
            match gidx {
                Some(gi) => {
                    let gid = self.groups[gi].id.clone();
                    if emitted.insert(gid.clone()) {
                        seq.push(Item::Group(gi));
                        let collapsed = self.groups[gi].collapsed;
                        for (tj, t) in self.tabs.iter().enumerate() {
                            if t.group_id.as_deref() != Some(gid.as_str()) || t.pinned || t.space_id != cur_space || self.continuity.windows.contains_key(&t.id) {
                                continue;
                            }
                            let is_active = self.active_tab_id.as_deref() == Some(t.id.as_str());
                            if !collapsed || is_active {
                                seq.push(Item::Tab(tj));
                            }
                        }
                    }
                }
                None => seq.push(Item::Tab(ti)),
            }
        }
        // Empty groups still get a chip so they can be edited / filled (only in the main space).
        if show_groups && cur_space == "default" {
            for (gi, g) in self.groups.iter().enumerate() {
                if !emitted.contains(&g.id) {
                    seq.push(Item::Group(gi));
                }
            }
        }

        let chip_w = |g: &TabGroupRecord, count: usize| -> CGFloat {
            if g.collapsed {
                30.0 + format!("{count}").len() as CGFloat * 7.5 + 8.0
            } else {
                30.0 + g.name.chars().count() as CGFloat * 6.9 + 10.0
            }
        };
        let n_tabs = seq.iter().filter(|i| matches!(i, Item::Tab(_))).count().max(1);
        let chips_total: CGFloat = seq
            .iter()
            .map(|i| match i {
                Item::Group(gi) => {
                    let g = &self.groups[*gi];
                    let count = self.tabs.iter().filter(|t| t.group_id.as_deref() == Some(g.id.as_str())).count();
                    chip_w(g, count) + 4.0
                }
                _ => 0.0,
            })
            .sum();
        let plus_w: CGFloat = 30.0;
        let pinned: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.pinned && t.space_id == cur_space && !self.continuity.windows.contains_key(&t.id))
            .map(|(i, _)| i)
            .collect();
        let pinned_w: CGFloat = if pinned.is_empty() { 0.0 } else { pinned.len() as CGFloat * 34.0 + 8.0 };
        let tab_w = ((strip_w - pinned_w - chips_total - plus_w) / n_tabs as CGFloat - 2.0).clamp(56.0, 220.0);
        let active_in_seq = seq.iter().any(|i| match i {
            Item::Tab(ti) => self.active_tab_id.as_deref() == Some(self.tabs[*ti].id.as_str()),
            _ => false,
        });
        let mut active_placed = !active_in_seq;

        let mut x: CGFloat = 0.0;
        let mut span: Option<(String, CGFloat)> = None; // (hex, start_x) of the open group span
        let mut spans: Vec<(String, CGFloat, CGFloat)> = Vec::new();
        let mut views: Vec<Retained<NSView>> = Vec::new();
        let split_pair = self.split_pair.clone();
        let mut split_drawn = false;

        // Pinned tabs: icon only, always first
        for &ti in &pinned {
            let tab = &self.tabs[ti];
            let tag = self.tab_btn_ids.len() as isize;
            self.tab_btn_ids.push(tab.id.clone());
            let is_active = self.active_tab_id.as_deref() == Some(tab.id.as_str());
            let b = NSButton::initWithFrame(self.mtm.alloc(), CGRect::new(CGPoint::new(x, item_y), CGSize::new(32.0, item_h)));
            b.setBordered(false);
            b.setTitle(&NSString::from_str(""));
            b.setTag(tag);
            match self.favicons.get(&host_of(&tab.url)) {
                Some(img) => b.setImage(Some(img)),
                None => {
                    b.setImage(icons::icon("globe", 15.0).as_deref());
                    b.setContentTintColor(Some(&self.palette.text_tertiary));
                }
            }
            if is_active {
                theme::style_view_layer(&b, Some(&self.palette.muted_bg), None, 8.0);
            }
            if tab.web_view.is_none() {
                b.setAlphaValue(0.6);
            }
            b.setToolTip(Some(&NSString::from_str(if tab.title.is_empty() { &tab.url } else { &tab.title })));
            unsafe {
                b.setTarget(Some(target_obj));
                b.setAction(Some(sel!(onSelectTab:)));
                b.setMenu(Some(&self.tab_menu(tag as usize, tab)));
            }
            if self.agent.controls(&tab.id) {
                crate::agent_overlay::add_tab_dot(&b, 1.0);
            }
            views.push(b.into_super().into_super());
            x += 34.0;
        }
        if !pinned.is_empty() {
            x += 8.0;
        }

        for item in &seq {
            match *item {
                Item::Group(gi) => {
                    if let Some((hex, sx)) = span.take() {
                        spans.push((hex, sx, x - 2.0));
                    }
                    let g = self.groups[gi].clone();
                    let count = self.tabs.iter().filter(|t| t.group_id.as_deref() == Some(g.id.as_str())).count();
                    let w = chip_w(&g, count);
                    if x + w > strip_w - plus_w {
                        break;
                    }
                    let tag = self.group_btn_ids.len() as isize;
                    self.group_btn_ids.push(g.id.clone());
                    let title = if g.collapsed { format!("{count}") } else { g.name.clone() };
                    let btn = unsafe {
                        NSButton::buttonWithTitle_target_action(
                            &NSString::from_str(&title),
                            Some(target_obj),
                            Some(sel!(onToggleGroupBtn:)),
                            self.mtm,
                        )
                    };
                    btn.setTag(tag);
                    btn.setBordered(false);
                    btn.setFont(Some(&theme::font_semibold(12.0)));
                    btn.setImage(icons::icon(&g.icon, 15.0).as_deref());
                    btn.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
                    btn.setImageHugsTitle(true);
                    let color = group_editor::hex_color(&g.color, 1.0);
                    btn.setContentTintColor(Some(&color));
                    btn.setAttributedTitle(&colored_title(&title, &color, &theme::font_semibold(12.0)));
                    btn.setToolTip(Some(&NSString::from_str(&format!(
                        "{} — click to {}, right-click for options",
                        g.name,
                        if g.collapsed { "expand" } else { "collapse" }
                    ))));
                    unsafe { btn.setMenu(Some(&self.group_menu(gi, &g))) };
                    btn.setFrame(CGRect::new(CGPoint::new(x, item_y), CGSize::new(w, item_h)));
                    if g.collapsed {
                        // Folded: just a 10% wash of the group color
                        let wash = group_editor::hex_color(&g.color, 0.10);
                        theme::style_view_layer(&btn, Some(&wash), None, 8.0);
                    } else {
                        span = Some((g.color.clone(), x));
                    }
                    views.push(btn.into_super().into_super());
                    x += w + 4.0;
                }
                Item::Tab(ti) => {
                    // The two tabs of a split share one chip, at the first one's position
                    if let Some((l, r)) = split_pair.as_ref().filter(|(l, r)| *l == self.tabs[ti].id || *r == self.tabs[ti].id) {
                        if split_drawn {
                            continue;
                        }
                        let w = tab_w * 2.0 + 2.0;
                        if x + w > strip_w - plus_w {
                            continue;
                        }
                        if let Some((hex, sx)) = span.take() {
                            spans.push((hex, sx, x - 2.0));
                        }
                        let chip = self.split_chip(l, r, CGRect::new(CGPoint::new(x, item_y), CGSize::new(w, item_h)));
                        if self.active_tab_id.as_deref().is_some_and(|a| a == l || a == r) {
                            active_placed = true;
                        }
                        views.push(chip);
                        x += w + 2.0;
                        split_drawn = true;
                        continue;
                    }
                    let tab = &self.tabs[ti];
                    let is_active_tab = self.active_tab_id.as_deref() == Some(tab.id.as_str());
                    // Always keep room for the active tab when the row overflows
                    let reserve = if !active_placed && !is_active_tab { tab_w + 2.0 } else { 0.0 };
                    if x + tab_w > strip_w - plus_w - reserve {
                        continue;
                    }
                    if is_active_tab {
                        active_placed = true;
                    }
                    let in_open_group = span.is_some()
                        && tab.group_id.is_some()
                        && self.groups.iter().any(|g| Some(&g.id) == tab.group_id.as_ref() && !g.collapsed);
                    if !in_open_group {
                        if let Some((hex, sx)) = span.take() {
                            spans.push((hex, sx, x - 2.0));
                        }
                    }
                    let is_active = self.active_tab_id.as_deref() == Some(tab.id.as_str());
                    let is_hibernated = tab.web_view.is_none();
                    let tag = self.tab_btn_ids.len() as isize;
                    self.tab_btn_ids.push(tab.id.clone());

                    let chip = crate::tab_chip::TabChip::new(
                        self.mtm,
                        CGRect::new(CGPoint::new(x, item_y), CGSize::new(tab_w, item_h)),
                        is_active,
                    );
                    if is_active {
                        theme::style_view_layer(&chip,Some(&self.palette.muted_bg),None,8.0);
                    }
                    let raw_title = if tab.title.trim().is_empty() {
                        short_host_or_title(&tab.url)
                    } else {
                        tab.title.clone()
                    };
                    let title_btn = unsafe {
                        NSButton::buttonWithTitle_target_action(
                            &NSString::from_str(&raw_title),
                            Some(target_obj),
                            Some(sel!(onSelectTab:)),
                            self.mtm,
                        )
                    };
                    title_btn.setTag(tag);
                    title_btn.setBordered(false);
                    // Inactive tabs stay readable: secondary text, not tertiary
                    let text_color = if is_active {
                        &self.palette.text_primary
                    } else {
                        &self.palette.text_secondary
                    };
                    let font = if is_active { theme::font_medium(12.0) } else { theme::font_regular(12.0) };
                    title_btn.setAttributedTitle(&colored_title(&raw_title, text_color, &font));
                    title_btn.setAlignment(objc2_app_kit::NSTextAlignment::Left);
                    title_btn.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
                    title_btn.setImageHugsTitle(true);
                    if let Some(cell) = title_btn.cell() {
                        cell.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
                    }
                    let host = host_of(&tab.url);
                    match self.favicons.get(&host) {
                        Some(img) => title_btn.setImage(Some(img)),
                        None => {
                            title_btn.setImage(icons::icon("globe", 14.0).as_deref());
                            title_btn.setContentTintColor(Some(&self.palette.text_tertiary));
                        }
                    }
                    if is_hibernated {
                        title_btn.setAlphaValue(0.72);
                        title_btn.setToolTip(Some(&NSString::from_str(&format!("{raw_title}\nSleeping — click to wake"))));
                    } else {
                        title_btn.setToolTip(Some(&NSString::from_str(&raw_title)));
                    }
                    let close_w = 22.0; // room for the close button (shown on hover / active)
                    let audio_w = if tab.audible || tab.muted { 20.0 } else { 0.0 };
                    // Hug the text so the speaker sits right after the title, not at the far edge
                    let max_title_w = (tab_w - 8.0 - close_w - audio_w).max(30.0);
                    let title_w = if audio_w > 0.0 { title_btn.intrinsicContentSize().width.min(max_title_w) } else { max_title_w };
                    title_btn.setFrame(CGRect::new(CGPoint::new(8.0, 0.0), CGSize::new(title_w, item_h)));
                    if audio_w > 0.0 {
                        let sp = NSButton::initWithFrame(
                            self.mtm.alloc(),
                            CGRect::new(CGPoint::new(8.0 + title_w + 2.0, (item_h - 18.0) / 2.0), CGSize::new(18.0, 18.0)),
                        );
                        sp.setBordered(false);
                        sp.setTitle(&NSString::from_str(""));
                        sp.setTag(tag);
                        sp.setImage(icons::icon(if tab.muted { "volume-x" } else { "volume-2" }, 13.0).as_deref());
                        sp.setContentTintColor(Some(if tab.muted { &self.palette.text_tertiary } else { &self.palette.accent }));
                        sp.setToolTip(Some(&NSString::from_str(if tab.muted { "Unmute tab" } else { "Mute tab" })));
                        unsafe {
                            sp.setTarget(Some(target_obj));
                            sp.setAction(Some(sel!(onTabMute:)));
                        }
                        chip.addSubview(&sp);
                    }
                    unsafe { title_btn.setMenu(Some(&self.tab_menu(tag as usize, tab))) };
                    chip.addSubview(&title_btn);
                    self.tab_title_buttons.insert(tab.id.clone(), title_btn);

                    {
                        let close_btn = NSButton::initWithFrame(
                            self.mtm.alloc(),
                            CGRect::new(
                                CGPoint::new(tab_w - 22.0, (item_h - 18.0) / 2.0),
                                CGSize::new(18.0, 18.0),
                            ),
                        );
                        close_btn.setTag(tag);
                        close_btn.setBordered(false);
                        close_btn.setTitle(&NSString::from_str(""));
                        close_btn.setImage(icons::icon("x", 13.0).as_deref());
                        close_btn.setContentTintColor(Some(&self.palette.text_secondary));
                        close_btn.setToolTip(Some(&NSString::from_str(if is_active { "Close tab (⌘W)" } else { "Close tab" })));
                        unsafe {
                            close_btn.setTarget(Some(target_obj));
                            close_btn.setAction(Some(sel!(onCloseTabBtn:)));
                        }
                        crate::hover::attach(&close_btn);
                        chip.set_close_button(&close_btn);
                        chip.addSubview(&close_btn);
                    }
                    if self.agent.controls(&tab.id) {
                        crate::agent_overlay::add_tab_dot(&chip, 19.0);
                    }
                    views.push(objc2::rc::Retained::into_super(chip));
                    x += tab_w + 2.0;
                }
            }
        }
        if let Some((hex, sx)) = span.take() {
            spans.push((hex, sx, x - 2.0));
        }

        // Soft tinted backgrounds behind expanded groups (drawn first, below items)
        for (hex, sx, ex) in spans {
            let bg = NSView::initWithFrame(
                self.mtm.alloc(),
                CGRect::new(CGPoint::new(sx, item_y), CGSize::new((ex - sx).max(10.0), item_h)),
            );
            // Unfolded: soft horizontal gradient of the group color, fading out to the right
            theme::gradient_fill(
                &bg,
                &group_editor::hex_color(&hex, if is_dark { 0.30 } else { 0.18 }),
                &group_editor::hex_color(&hex, if is_dark { 0.04 } else { 0.02 }),
                8.0,
            );
            self.tab_strip_container.addSubview(&bg);
        }
        for v in &views {
            self.tab_strip_container.addSubview(v);
        }

        // `+` New Tab
        let add_btn = NSButton::initWithFrame(
            self.mtm.alloc(),
            CGRect::new(CGPoint::new(x + 2.0, (strip_h - 26.0) / 2.0), CGSize::new(26.0, 26.0)),
        );
        add_btn.setBordered(false);
        add_btn.setTitle(&NSString::from_str(""));
        add_btn.setImage(icons::icon("plus", 15.0).as_deref());
        add_btn.setContentTintColor(Some(&self.palette.text_secondary));
        add_btn.setToolTip(Some(&NSString::from_str("New tab (⌘T)")));
        unsafe {
            add_btn.setTarget(Some(target_obj));
            add_btn.setAction(Some(sel!(onNewTab:)));
        }
        crate::hover::attach(&add_btn);
        self.tab_strip_container.addSubview(&add_btn);

        self.request_missing_favicons();
    }

    fn refresh_top_bar_state(&self) {
        let active = self.active_tab_idx().map(|i| &self.tabs[i]);
        let url = active.map(|t| t.url.as_str()).unwrap_or("");
        let is_https = url.starts_with("https://") || url.is_empty();

        self.lock_icon_btn
            .setImage(icons::icon(if is_https { "lock" } else { "lock-open" }, 13.0).as_deref());
        self.lock_icon_btn.setContentTintColor(Some(&self.palette.text_tertiary));
        self.lock_icon_btn.setToolTip(Some(&NSString::from_str(if is_https {
            "Secure connection (HTTPS)"
        } else {
            "Not secure"
        })));

        let editing = self
            .window
            .firstResponder()
            .map(|r| {
                let p1 = &*r as *const _ as *const std::ffi::c_void;
                let p2 = &*self.omnibox_field as *const _ as *const std::ffi::c_void;
                let editor = self.omnibox_field.currentEditor();
                p1 == p2
                    || editor
                        .map(|e| &*e as *const _ as *const std::ffi::c_void == p1)
                        .unwrap_or(false)
            })
            .unwrap_or(false);
        OMNIBOX_FULL_URL.with(|u| *u.borrow_mut() = url.to_string());
        if !editing {
            self.omnibox_field
                .setStringValue(&NSString::from_str(&display_location(url)));
        }

        // Focus & AI: icon-only, accent tint when active (no fills, no labels)
        let mods = active_mods_for_url(url, &self.config.focus_mods);
        let focus_on = self.config.focus_mods.master_enabled && !mods.is_empty();
        self.btn_focus.setContentTintColor(Some(if focus_on {
            &self.palette.accent
        } else {
            &self.palette.text_secondary
        }));
        let focus_tip = match mods.first() {
            Some(m) if focus_on => format!("Site style: {} — click to change", m.name),
            _ => "Site style — click to choose".to_string(),
        };
        self.btn_focus.setToolTip(Some(&NSString::from_str(&focus_tip)));
        self.btn_settings.setContentTintColor(Some(if self.side_open && self.side_kind == SideKind::Settings {
            &self.palette.accent
        } else {
            &self.palette.text_secondary
        }));
    }

    // ---- Favicons -------------------------------------------------------------------------

    /// Fetches `/favicon.ico` for hosts we have no icon for yet (e.g. restored sleeping tabs).
    fn request_missing_favicons(&mut self) {
        let hosts: Vec<String> = self
            .tabs
            .iter()
            .map(|t| host_of(&t.url))
            .filter(|h| !h.is_empty() && !self.favicons.contains_key(h) && !self.favicon_pending.contains(h))
            .collect();
        for host in hosts {
            let url = format!("https://{host}/favicon.ico");
            self.fetch_favicon(host, url);
        }
    }

    /// Downloads a favicon off the main thread and swaps it into the strip when ready.
    fn fetch_favicon(&mut self, host: String, icon_url: String) {
        if !self.favicon_pending.insert(format!("{host}|{icon_url}")) && self.favicons.contains_key(&host) {
            return;
        }
        self.favicon_pending.insert(host.clone());
        std::thread::spawn(move || {
            let bytes: Option<Vec<u8>> = (|| {
                let ns_url = NSURL::URLWithString(&NSString::from_str(&icon_url))?;
                let data = objc2_foundation::NSData::dataWithContentsOfURL(&ns_url)?;
                let v = data.to_vec();
                (!v.is_empty() && v.len() < 512 * 1024).then_some(v)
            })();
            let Some(bytes) = bytes else { return };
            DispatchQueue::main().exec_async(move || {
                let data = objc2_foundation::NSData::with_bytes(&bytes);
                let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) else { return };
                if img.size().width < 1.0 {
                    return;
                }
                img.setSize(CGSize::new(14.0, 14.0));
                with_controller(|c| {
                    if c.favicons.len() > 96 {
                        c.favicons.clear();
                    }
                    c.favicons.insert(host, img);
                    c.rebuild_tab_strip();
                });
            });
        });
    }

    /// Asks the page for its declared icon (PNG/SVG preferred) after load.
    fn request_page_favicon(&self, wv: &WKWebView, page_url: &str) {
        let host = host_of(page_url);
        if host.is_empty() {
            return;
        }
        let js = r#"(() => { const l = [...document.querySelectorAll("link[rel~='icon'],link[rel='shortcut icon'],link[rel='apple-touch-icon']")]; const p = l.find(x => /svg|png/.test((x.type || '') + x.href)) || l[0]; return p ? p.href : (location.origin + '/favicon.ico'); })()"#;
        webview::eval_js_string(wv, js, move |res| {
            let Ok(raw) = res else { return };
            let Ok(href) = serde_json::from_str::<String>(&raw) else { return };
            if !href.starts_with("https://") {
                return;
            }
            let host = host.clone();
            with_controller(|c| {
                if !c.favicons.contains_key(&host) || c.favicon_pending.contains(&host) {
                    c.favicon_pending.remove(&host);
                    c.fetch_favicon(host, href);
                }
            });
        });
    }

    fn refresh_ram_badge(&self) {
        if self.ram_badge.isHidden() {
            return;
        }
        let bytes = self.memory_sample.footprint_bytes();
        let live = self.tabs.iter().filter(|t| t.web_view.is_some()).count();
        let text = if bytes == 0 {
            format!("— MB · {live}/{}", self.tabs.len())
        } else {
            format!("{:.0} MB · {live}/{}", bytes as f64 / (1024.0 * 1024.0), self.tabs.len())
        };
        let text = NSString::from_str(&text);
        if self.ram_badge.stringValue() != text {
            self.ram_badge.setStringValue(&text);
        }
    }

    fn ensure_tab_awake(&mut self, tab_id: &str) -> Option<Retained<WKWebView>> {
        let idx = self.tabs.iter().position(|t| t.id == tab_id)?;
        if let Some(ref wv) = self.tabs[idx].web_view {
            return Some(wv.clone());
        }
        let frame = self.web_viewport.bounds();
        let delegate = VeloxWebDelegate::new(self.mtm, tab_id.to_string(), false);
        let space = self.tabs[idx].space_id.clone();
        let store = self.agent.isolated_store(tab_id).or_else(||self.preview_data_store(tab_id)).or_else(|| self.space_data_store(&space));
        let wv = webview::build_tab_webview(
            self.mtm,
            frame,
            &self.config,
            &delegate,
            self.content_rules.as_deref(),
            self.blocklist.as_deref(),
            store.as_deref(),
        );
        if self.tabs[idx].muted {
            webview::run_js_void(&wv, &mute_js(true));
        }
        self.install_agent_recorder(tab_id, &wv);
        self.install_preview_errors(tab_id, &wv);
        let url_str = self.tabs[idx].url.clone();
        if let Some(ns_url) = NSURL::URLWithString(&NSString::from_str(&url_str)) {
            let req = NSURLRequest::requestWithURL(&ns_url);
            let _ = unsafe { wv.loadRequest(&req) };
        }
        self.tabs[idx].web_view = Some(wv.clone());
        self.tabs[idx].delegate = Some(delegate);
        self.tabs[idx].last_active = Instant::now();
        Some(wv)
    }

    fn open_tab(
        &mut self,
        url: Option<String>,
        group_id: Option<String>,
        activate: bool,
    ) -> TabSummary {
        let resolved = match url {
            Some(u) if !u.trim().is_empty() => self.config.resolve_omnibox_input(&u),
            _ => self.config.privacy.homepage_url.clone(),
        };
        self.open_tab_resolved(resolved, group_id, activate, self.config.current_space.clone())
    }

    fn open_tab_resolved(
        &mut self,
        resolved: String,
        group_id: Option<String>,
        activate: bool,
        space_id: String,
    ) -> TabSummary {
        let in_current_space = space_id == self.config.current_space;
        let id = self.allocate_tab(resolved, group_id, space_id);
        if in_current_space && (activate || self.active_tab_id.is_none()) {
            self.activate_tab(&id);
        } else {
            // A new background tab starts as metadata.
            self.rebuild_tab_strip();
            self.refresh_ram_badge();
        }
        self.persist_session();
        self.tab_summary(&id).expect("newly created tab")
    }
    fn allocate_tab(&mut self, resolved: String, group_id: Option<String>, space_id: String) -> String {
        let id = format!("tab_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        self.tabs.push(TabEntry {
            id: id.clone(),
            group_id,
            url: resolved.clone(),
            title: short_host_or_title(&resolved),
            pinned: false,
            last_active: Instant::now(),
            web_view: None,
            delegate: None,
            thumb: None,
            indexed_generation: None,
            indexed_at: Instant::now(),
            space_id,
            muted: false,
            audible: false,
            last_active_unix: now_unix(),
        });
        id
    }

    fn activate_tab(&mut self, tab_id: &str) -> bool {
        self.reattach_window(tab_id);
        let _span = crate::perf::Span::new("activate_tab");
        if crate::perf::enabled() {
            let warm = self.tabs.iter().any(|t| t.id == tab_id && t.web_view.is_some());
            crate::perf::event("activate_begin", format_args!("warm={warm}"));
        }
        self.deferred.last_input = Instant::now();
        self.hide_tab_preview();
        if !self.tabs.iter().any(|t| t.id == tab_id) {
            return false;
        }
        if self.active_tab_id.as_deref()!=Some(tab_id) { self.sample_scroll(); }
        if self.inspector_is_open() && self.active_tab_id.as_deref() != Some(tab_id) {
            self.reset_inspector_capture("Pick an element on the page.");
        }
        // Detach previous active WKWebView from viewport (reduces GPU memory and avoids
        // macOS WebKit CALayerHost compositing glitches with setHidden(true/false))
        if let Some(prev_idx) = self.active_tab_idx() {
            if self.tabs[prev_idx].id != tab_id {
                self.tabs[prev_idx].last_active = Instant::now();
                let prev_id = self.tabs[prev_idx].id.clone();
                // Moving focus between the two halves of a split: no fade, no pause
                let same_split = self.split_contains(&prev_id) && self.split_contains(tab_id);
                self.snapshot_tab(&prev_id);
                self.queue_tab_index(&prev_id);
                let prev_is_mini = self.mini.as_ref().is_some_and(|m| m.tab_id == prev_id);
                if self.config.memory.auto_pip && self.tabs[prev_idx].audible && !prev_is_mini {
                    self.pending_mini = Some(prev_id.clone());
                } else if self.config.memory.pause_background_media && self.tabs[prev_idx].audible && !same_split {
                    if let Some(ref wv) = self.tabs[prev_idx].web_view {
                        unsafe { wv.pauseAllMediaPlaybackWithCompletionHandler(None) };
                    }
                }
                if !same_split {
                    anim::crossfade(&self.web_viewport, 0.18);
                }
                if !prev_is_mini {
                    if let Some(ref wv) = self.tabs[prev_idx].web_view {
                        wv.removeFromSuperview();
                    }
                }
            }
        }
        if let Some(ed) = self.group_editor.take() {
            ed.popover.close();
        }
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            t.last_active_unix = now_unix();
            t.last_active = Instant::now();
        }
        self.active_tab_id = Some(tab_id.to_string());
        if let Some(p) = self.mini_placeholder.take() {
            p.removeFromSuperview();
        }
        let is_mini = self.mini.as_ref().is_some_and(|m| m.tab_id == tab_id);
        if is_mini {
            self.show_mini_placeholder();
        } else if let Some(wv) = self.ensure_tab_awake(tab_id) {
            wv.setHidden(false);
            wv.setAutoresizingMask(
                objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
                    | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            if !unsafe { wv.superview() }.is_some_and(|s| std::ptr::eq(&*s, &*self.web_viewport)) {
                // (it may be coming from the split pane)
                wv.removeFromSuperview();
                self.web_viewport.addSubview(&wv);
            }
            self.split_tab_id.take_if(|p| p == tab_id);
            self.sync_split();
            self.resize_inspector_page(&wv, self.web_viewport.bounds());
            wv.setNeedsLayout(true);
            wv.setNeedsDisplay(true);
            self.window.displayIfNeeded();
            let _ = self.window.makeFirstResponder(Some(&wv));
            crate::perf::event("tab_visible", format_args!(""));
        }
        self.rebuild_tab_strip();
        self.refresh_top_bar_state();
        self.refresh_ram_badge();
        if let Some(id) = self.pending_mini.take() {
            self.open_mini(&id);
        }
        self.refresh_preview_pill();
        if self.dev_preview.tabs.contains_key(tab_id) {
            self.schedule_preview_probe();
        }
        self.render_inspector();
        self.sync_agent_overlays();
        if self.review_is_open() {self.render_review();}
        true
    }

    fn close_tab(&mut self, tab_id: &str) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        if self.split_contains(tab_id) {
            self.close_split();
        }
        if self.mini.as_ref().is_some_and(|m| m.tab_id == tab_id) {
            if let Some(m) = self.mini.take() {
                let _ = m.close();
            }
        }
        self.continuity.scroll.remove(tab_id);
        self.continuity.pending.remove(tab_id);
        self.reattach_window(tab_id);
        let isolated = self.agent.isolated(tab_id);
        self.agent.remove_tab(tab_id);
        let mut removed = self.tabs.remove(pos);
        self.agent_tab_requests.remove(tab_id);
        let preview = self.dev_preview.tabs.remove(tab_id).is_some();
        if !removed.url.is_empty() && !preview && !isolated {
            self.closed_tabs.push(ClosedTab {
                url: removed.url.clone(),
                title: removed.title.clone(),
                group_id: removed.group_id.clone(),
                space_id: removed.space_id.clone(),
                index: pos,
            });
            if self.closed_tabs.len() > 25 {
                self.closed_tabs.remove(0);
            }
        }
        if let Some(wv) = removed.web_view.take() {
            unsafe { wv.stopLoading() };
            wv.removeFromSuperview();
        }
        removed.delegate = None;

        let cur = self.config.current_space.clone();
        let space_has_tabs = self.tabs.iter().any(|t| t.space_id == cur && !self.continuity.windows.contains_key(&t.id));
        if !space_has_tabs {
            let home = if cur=="private" {"about:blank".into()} else {self.config.privacy.homepage_url.clone()};
            self.active_tab_id = None;
            self.open_tab(Some(home), None, true);
        } else if self.active_tab_id.as_deref() == Some(tab_id) {
            // Next tab in the same space (to the right, else to the left)
            let next_id = self.tabs[pos.min(self.tabs.len())..]
                .iter()
                .find(|t| t.space_id == cur && !self.continuity.windows.contains_key(&t.id))
                .or_else(|| self.tabs[..pos.min(self.tabs.len())].iter().rev().find(|t| t.space_id == cur && !self.continuity.windows.contains_key(&t.id)))
                .map(|t| t.id.clone())
                .unwrap_or_default();
            self.active_tab_id = None;
            self.activate_tab(&next_id);
        } else {
            self.rebuild_tab_strip();
            self.refresh_ram_badge();
        }
        self.persist_session();
        true
    }

    fn navigate_active(&mut self, raw_input: &str) -> Option<String> {
        let target_id = self.active_tab_id.clone()?;
        self.navigate_tab(&target_id, raw_input)
    }

    fn navigate_tab(&mut self, tab_id: &str, raw_input: &str) -> Option<String> {
        let resolved = self.config.resolve_omnibox_input(raw_input);
        let idx = self.tabs.iter().position(|t| t.id == tab_id)?;
        self.tabs[idx].url = resolved.clone();
        self.tabs[idx].last_active = Instant::now();
        if let Some(wv) = self.ensure_tab_awake(tab_id) {
            if let Some(ns_url) = NSURL::URLWithString(&NSString::from_str(&resolved)) {
                let req = NSURLRequest::requestWithURL(&ns_url);
                let _ = unsafe { wv.loadRequest(&req) };
            }
        }
        self.refresh_top_bar_state();
        self.rebuild_tab_strip();
        self.persist_session();
        Some(resolved)
    }

    fn tab_can_hibernate(&self, tab: &TabEntry) -> bool {
        !tab.pinned
            && !tab.audible
            && self.active_tab_id.as_deref() != Some(&tab.id)
            && self.split_tab_id.as_deref() != Some(&tab.id)
            && !self.mini.as_ref().is_some_and(|mini| mini.tab_id == tab.id)
            && !self.continuity.windows.contains_key(&tab.id)
            && !self.agent.controls(&tab.id)
            && !self.agent_tab_requests.get(&tab.id).is_some_and(|request| std::rc::Rc::strong_count(request) > 1)
            && tab.web_view.as_ref().is_some_and(|view| !webview::is_playing_audio(view))
    }

    fn hibernate_tab(&mut self, tab_id: &str) -> bool {
        self.hibernate_tabs(std::iter::once(tab_id)) > 0
    }

    fn hibernate_tabs<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) -> usize {
        let mut count = 0;
        let mut redraw_strip = false;
        for id in ids {
            let Some(idx) = self.tabs.iter().position(|tab| tab.id == id && self.tab_can_hibernate(tab)) else {
                continue;
            };
            let tab = &mut self.tabs[idx];
            let old_url = tab.url.clone();
            let old_title = tab.title.clone();
            let Some(wv) = tab.web_view.take() else { continue };
            if tab.thumb.as_ref().is_some_and(|(generation, _)| Some(*generation) != tab.document_generation()) {
                tab.thumb = None;
            }
            unsafe {
                if let Some(url) = wv.URL().and_then(|u| u.absoluteString()) {
                    tab.url = url.to_string();
                }
                if let Some(title) = wv.title().map(|t| t.to_string()).filter(|t| !t.is_empty()) {
                    tab.title = title;
                }
                wv.stopLoading();
            }
            wv.removeFromSuperview();
            tab.delegate = None;
            if let Some(button) = self.tab_title_buttons.get(id) {
                if tab.title == old_title && tab.url == old_url {
                    button.setAlphaValue(0.72);
                    let title = if tab.title.trim().is_empty() { short_host_or_title(&tab.url) } else { tab.title.clone() };
                    button.setToolTip(Some(&NSString::from_str(&format!("{title}\nSleeping — click to wake"))));
                    unsafe { button.setMenu(Some(&self.tab_menu(button.tag() as usize, &self.tabs[idx]))) };
                } else {
                    redraw_strip = true;
                }
            }
            count += 1;
        }
        if redraw_strip {
            self.rebuild_tab_strip();
        }
        if count > 0 {
            self.refresh_ram_badge();
        }
        count
    }

    fn hibernate_all_inactive(&mut self) -> usize {
        let ids: Vec<_> = self.tabs.iter().filter(|t| self.tab_can_hibernate(t)).map(|t| t.id.clone()).collect();
        self.hibernate_tabs(ids.iter().map(String::as_str))
    }

    fn enforce_hibernation_policy(&mut self) {
        let budget = self.config.memory.budget_gib.max(1).saturating_mul(1024 * 1024 * 1024);
        let footprint = self.memory_sample.footprint_bytes();
        let pressure = self.config.memory.sleep_on_memory_pressure && self.memory_sample.pressure >= 2;
        if footprint < budget - budget / 20 && !pressure {
            return;
        }

        // Re-sample after each batch because a WebKit process can serve multiple tabs.
        let mut candidates: Vec<_> = self.tabs.iter().filter(|t| self.tab_can_hibernate(t)).collect();
        candidates.sort_by_key(|t| t.last_active);
        let mut estimated = footprint;
        let target = budget - budget / 10;
        let mut victims = Vec::new();
        for tab in candidates.into_iter().take(4) {
            let pid = tab.web_view.as_ref().and_then(|view| webview::web_process_id(view));
            let other_live_views = self.tabs.iter().filter(|other| other.id != tab.id
                && other.web_view.as_ref().and_then(|view| webview::web_process_id(view)) == pid
                && !victims.contains(&other.id));
            if let Some(process) = pid.filter(|_| other_live_views.count() == 0).and_then(|pid| self.memory_sample.webkit.get(&pid)) {
                estimated = estimated.saturating_sub(process.footprint);
            }
            victims.push(tab.id.clone());
            if !pressure && estimated <= target {
                break;
            }
        }
        if self.hibernate_tabs(victims.iter().map(String::as_str)) > 0 {
            crate::perf::after(std::time::Duration::from_secs(1), || {
                with_controller(|c| c.request_memory_sample());
            });
        }
    }

    fn request_memory_sample(&mut self) {
        if self.memory_sampling {
            return;
        }
        self.memory_sampling = true;
        let views = self.tabs.iter().filter_map(|tab| tab.web_view.clone())
            .chain(self.popups.iter().map(|popup| popup.web_view.clone()))
            .chain(self.app_panels.values().map(|(panel, _)| panel.web_view.clone()))
            .chain(self.peek.iter().map(|(peek, _)| peek.web_view.clone()))
            .chain(self.t3_panel.iter().map(|panel| panel.panel.web_view.clone()))
            .chain(self.inspector.panel.iter().map(|panel| panel.panel.web_view.clone()))
            .chain(self.review.panel.iter().map(|panel| panel.panel.web_view.clone()))
            .chain(self.projects.changes.iter().map(|panel| panel.panel.web_view.clone()))
            .chain(self.workspace_ui.overlay.iter().map(|overlay| overlay.view.clone()))
            .chain(std::iter::once(self.ai_drawer.web.clone()));
        let pids = {
            let _span = crate::perf::Span::new("memory_attribution");
            webview::process_ids(views)
        };
        std::thread::spawn(move || {
            let _span = crate::perf::Span::new("memory_sample");
            let sample = MemorySample::collect(pids);
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    c.memory_sampling = false;
                    crate::perf::event("footprint", format_args!("bytes={} helpers={}", sample.footprint_bytes(), sample.webkit.len()));
                    c.memory_sample = sample;
                    c.refresh_ram_badge();
                    c.enforce_hibernation_policy();
                });
            });
        });
    }

    fn maintenance_tick(&mut self) {
        crate::perf::event("t3_probe", format_args!("ready={}", self.t3_launcher.status == T3Status::Ready));
        self.request_memory_sample();
    }

    fn create_tab_group(&mut self, name: &str) -> TabGroupRecord {
        // Cycle through the palette, skipping Gray, so new groups are distinguishable
        let used: Vec<&str> = self.groups.iter().map(|g| g.color.as_str()).collect();
        let color = GROUP_COLORS
            .iter()
            .skip(1)
            .map(|(_, h)| *h)
            .find(|h| !used.iter().any(|u| u.eq_ignore_ascii_case(h)))
            .unwrap_or(GROUP_COLORS[1 + self.groups.len() % (GROUP_COLORS.len() - 1)].1)
            .to_string();
        let g = TabGroupRecord {
            id: format!("grp_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
            name: name.trim().to_string(),
            collapsed: false,
            position: self.groups.len() as i64,
            color,
            icon: velox_core::storage::default_group_icon(),
        };
        self.groups.push(g.clone());
        let _ = self.storage.save_tab_groups(&self.groups);
        self.rebuild_tab_strip();
        g
    }

    fn update_tab_group(
        &mut self,
        group_id: &str,
        name: Option<String>,
        color: Option<String>,
        icon: Option<String>,
    ) -> Result<TabGroupRecord, String> {
        if let Some(ref c) = color {
            if velox_core::config::parse_hex_rgb(c).is_none() {
                return Err(format!("invalid color '{c}', expected #RRGGBB"));
            }
        }
        if let Some(ref i) = icon {
            if !icons::exists(i) {
                return Err(format!("unknown Lucide icon '{i}'"));
            }
        }
        let Some(g) = self.groups.iter_mut().find(|g| g.id == group_id) else {
            return Err(format!("no group {group_id}"));
        };
        if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
            g.name = n.trim().to_string();
        }
        if let Some(c) = color {
            g.color = c.to_ascii_uppercase();
        }
        if let Some(i) = icon {
            g.icon = i;
        }
        let updated = g.clone();
        let _ = self.storage.save_tab_groups(&self.groups);
        self.rebuild_tab_strip();
        if let Some(ed) = self.group_editor.as_ref().filter(|e| e.group_id == group_id) {
            ed.refresh(&updated, &self.palette);
        }
        Ok(updated)
    }

    fn delete_tab_group(&mut self, group_id: &str) -> bool {
        let before = self.groups.len();
        self.groups.retain(|g| g.id != group_id);
        if self.groups.len() == before {
            return false;
        }
        for t in self.tabs.iter_mut() {
            if t.group_id.as_deref() == Some(group_id) {
                t.group_id = None;
            }
        }
        if let Some(ed) = self.group_editor.take() {
            ed.popover.close();
        }
        let _ = self.storage.save_tab_groups(&self.groups);
        self.persist_session();
        self.rebuild_tab_strip();
        true
    }

    /// Opens the color / icon / name popover anchored under the group's chip.
    fn open_group_editor(&mut self, group_id: &str) -> bool {
        self.hide_tab_preview();
        if let Some(ed) = self.group_editor.take() {
            ed.popover.close();
        }
        let Some(group) = self.groups.iter().find(|g| g.id == group_id).cloned() else {
            return false;
        };
        if group.collapsed {
            self.toggle_tab_group(group_id);
        }
        self.rebuild_tab_strip();
        let anchor_rect = self
            .group_btn_ids
            .iter()
            .position(|id| id == group_id)
            .and_then(|tag| {
                self.tab_strip_container
                    .subviews()
                    .to_vec()
                    .into_iter()
                    .filter_map(|v| v.downcast::<NSButton>().ok())
                    .find(|b| b.tag() == tag as isize && b.action() == Some(sel!(onToggleGroupBtn:)))
                    .map(|b| b.frame())
            })
            .unwrap_or_else(|| {
                CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(40.0, self.tab_strip_container.bounds().size.height))
            });
        let target: Retained<VeloxActionTarget> = self.action_target.clone();
        let editor = GroupEditor::open(
            self.mtm,
            &self.tab_strip_container,
            anchor_rect,
            &group,
            &self.palette,
            &target,
        );
        self.group_editor = Some(editor);
        true
    }

    fn assign_tab_group(&mut self, tab_id: &str, group_id: Option<String>) -> bool {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.group_id = group_id;
            self.persist_session();
            self.rebuild_tab_strip();
            true
        } else {
            false
        }
    }

    fn toggle_tab_group(&mut self, group_id: &str) -> bool {
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == group_id) {
            g.collapsed = !g.collapsed;
            let _ = self.storage.save_tab_groups(&self.groups);
            self.rebuild_tab_strip();
            true
        } else {
            false
        }
    }

    fn reapply_focus_mods_all_live(&self) {
        for tab in &self.tabs {
            if let Some(ref wv) = tab.web_view {
                let mods = active_mods_for_url(&tab.url, &self.config.focus_mods);
                let js = build_injection_script(&mods, &self.config.appearance.global_user_css);
                webview::run_js_void(wv, &js);
                unsafe { wv.setPageZoom(self.config.appearance.default_zoom.clamp(0.5, 2.5)) };
            }
        }
    }

    fn run_ai_in_drawer(&mut self, prompt: String, label: String) {
        if self.ai_drawer.busy {
            return;
        }
        let task = if label == prompt {
            match prompt.split_whitespace().next() {
                Some("/code") => "coding", Some("/research") => "research", Some("/debug") => "debug",
                Some("/summarize") => "summary", _ => "chat"
            }
        } else if label.contains("style") || label.contains("focus mode") { "coding" }
          else if label.starts_with("Summarize") || label == "Key points" { "summary" }
          else { "chat" };
        let cli = self.assistant_for(task);
        if cli != self.ai_drawer.selected_cli_id() {
            let Some(i) = self.discovered_clis.iter().position(|p| p.id == cli) else {
                self.ai_drawer.note("Choose an available assistant in AI Providers."); return;
            };
            self.ai_drawer.new_chat();
            self.ai_drawer.pick_cli(i,&self.palette);
        }
        self.ai_drawer.last_request = Some((prompt.clone(), label.clone()));
        self.ai_drawer.set_busy(&label);
        self.start_ai_run(prompt);
    }

    /// Runs the last request again, replacing the previous answer.
    fn retry_ai_in_drawer(&mut self) {
        if self.ai_drawer.busy {
            return;
        }
        let Some((prompt, label)) = self.ai_drawer.last_request.clone() else { return };
        if self.ai_drawer.history.last().map(|t| t.user == label).unwrap_or(false) {
            self.ai_drawer.history.pop();
        }
        self.ai_drawer.set_busy_retry();
        self.start_ai_run(prompt);
    }

    fn stop_ai_in_drawer(&mut self) {
        if let Some(c) = self.ai_drawer.cancel.take() {
            c.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if self.ai_drawer.busy {
            self.ai_drawer.generation += 1;
            self.ai_drawer.note("Stopped");
        }
    }

    fn start_ai_run(&mut self, prompt: String) {

        let cli_id = self.ai_drawer.selected_cli_id();
        let message = self.ai_drawer.compose_prompt(&prompt);
        let full_prompt = format!("{}{}",self.space_ai_preamble(),message);
        let mut ai_cfg = self.config.ai.clone();
        ai_cfg.include_page_text = self.ai_drawer.context_on;
        if self.ai_drawer.all_tabs {
            ai_cfg.max_context_chars = ai_cfg.max_context_chars.max(48_000);
        }
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.ai_drawer.cancel = Some(cancel.clone());
        let run_gen = self.ai_drawer.generation;

        let run = move |ctx: Option<velox_core::ai_cli::PageContext>| {
            std::thread::spawn(move || {
                let result = ai_cli::run_ai_cli_cancellable(&cli_id, &full_prompt, ctx.as_ref(), &ai_cfg, Some(cancel));
                DispatchQueue::main().exec_async(move || {
                    with_controller(|c| {
                        if c.ai_drawer.generation != run_gen {
                            return; // stopped or a new chat was started
                        }
                        let h = c.web_viewport.bounds().size.height;
                        match result {
                            Ok(resp) => {
                                let css = ai_cli::extract_css_block(&resp.output);
                                c.ai_drawer.set_response("", &resp.output, css, h);
                            }
                            Err(err) => c.ai_drawer.set_response("Assistant error", &err, None, h),
                        }
                    });
                });
            });
        };
        if !self.ai_drawer.context_on { run(None); return; }
        if self.ai_drawer.all_tabs {
            // "All tabs": every tab in this space — live text when awake, the saved text when asleep
            let ids: Vec<String> = self
                .tabs
                .iter()
                .filter(|t| t.space_id == self.config.current_space && t.url.starts_with("http"))
                .map(|t| t.id.clone())
                .collect();
            self.collect_tabs_text(ids, 3500, move |text| {
                run(Some(velox_core::ai_cli::PageContext {
                    url: "(all open tabs)".into(),
                    title: "All open tabs in this space".into(),
                    text,
                    selection: String::new(),
                }));
            });
            return;
        }
        if let Some(wv) = self.active_webview() {
            let once = std::cell::Cell::new(Some(run));
            webview::extract_page_context_js(&wv, move |ctx| {
                if let Some(f) = once.take() {
                    f(Some(ctx));
                }
            });
        } else {
            run(None);
        }
    }

    /// Text of several tabs, joined with headers ("# title\nurl\n\ntext"). Calls `done` once.
    fn collect_tabs_text(&self, ids: Vec<String>, per_tab: usize, done: impl FnOnce(String) + 'static) {
        let parts: std::rc::Rc<std::cell::RefCell<Vec<(usize, String)>>> = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let pending = std::rc::Rc::new(std::cell::Cell::new(ids.len()));
        let done = std::rc::Rc::new(std::cell::Cell::new(Some(Box::new(done) as Box<dyn FnOnce(String)>)));
        let finish = {
            let parts = parts.clone();
            let done = done.clone();
            move || {
                let mut p = parts.borrow_mut();
                p.sort_by_key(|(i, _)| *i);
                let text = p.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>().join("\n\n---\n\n");
                if let Some(f) = done.take() {
                    f(text);
                }
            }
        };
        let finish = std::rc::Rc::new(finish);
        if ids.is_empty() {
            finish();
            return;
        }
        for (i, id) in ids.into_iter().enumerate() {
            let Some(t) = self.tabs.iter().find(|t| t.id == id) else {
                pending.set(pending.get() - 1);
                continue;
            };
            match t.web_view.clone() {
                Some(wv) => {
                    let (parts, pending, finish) = (parts.clone(), pending.clone(), finish.clone());
                    webview::extract_page_context_js(&wv, move |ctx| {
                        let text: String = ctx.text.chars().take(per_tab).collect();
                        parts.borrow_mut().push((i, format!("# {}\n{}\n\n{}", ctx.title, ctx.url, text)));
                        pending.set(pending.get() - 1);
                        if pending.get() == 0 {
                            finish();
                        }
                    });
                }
                None => {
                    let saved: String = self.storage.page_text_for(&t.url).unwrap_or_default().chars().take(per_tab).collect();
                    let body = if saved.is_empty() { "(asleep — title only)".to_string() } else { saved };
                    parts.borrow_mut().push((i, format!("# {}\n{}\n\n{}", t.title, t.url, body)));
                    pending.set(pending.get() - 1);
                }
            }
        }
        if pending.get() == 0 {
            finish();
        }
    }

    fn apply_ai_generated_focus_mod(&mut self) {
        let Some(css) = self.ai_drawer.last_extracted_css.clone() else {
            return;
        };
        let host = self
            .active_tab_idx()
            .and_then(|i| url::Url::parse(&self.tabs[i].url).ok())
            .and_then(|u| u.host_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "example.com".to_string());

        self.config.focus_mods.custom_mods.push(CustomFocusMod {
            id: format!("ai_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
            name: format!("AI Focus: {}", host),
            host_pattern: host.clone(),
            enabled: true,
            css,
            js: String::new(),
        });
        let _ = self.config.save(&velox_core::config_path());
        self.reapply_focus_mods_all_live();
        self.refresh_top_bar_state();
        self.ai_drawer.mark_applied(&host);
    }

    fn save_settings_from_panel(&mut self) {
        let was_dark = self.palette.is_dark;
        let was_glass = self.config.appearance.liquid_glass;
        if let Some(ref sp) = self.settings_panel {
            sp.collect_into(&mut self.config);
        }
        let _ = self.config.save(&velox_core::config_path());
        self.apply_theme_to_chrome();
        // Re-render the panel itself when its look changed
        if (self.palette.is_dark != was_dark || self.config.appearance.liquid_glass != was_glass)
            && self.side_open
            && self.side_kind == SideKind::Settings
        {
            self.mount_side_content(SideKind::Settings, true);
        }
        self.layout_all();
        self.reapply_focus_mods_all_live();
        self.enforce_hibernation_policy();
    }

    fn persist_session(&self) {
        let _span = crate::perf::Span::new("sqlite_session");
        let persisted: Vec<PersistedTab> = self
            .tabs
            .iter()
            .filter(|t| t.space_id != "private" && !self.agent.isolated(&t.id) && !self.dev_preview.tabs.contains_key(&t.id))
            .enumerate()
            .map(|(i, t)| PersistedTab {
                id: t.id.clone(),
                group_id: t.group_id.clone(),
                url: t.url.clone(),
                title: t.title.clone(),
                position: i as i64,
                pinned: t.pinned,
                scroll_y: self.continuity.scroll.get(&t.id).filter(|(url,_)| url == &t.url).map_or(0.0, |(_,y)| *y),
                last_active_at: t.last_active_unix,
                space_id: t.space_id.clone(),
            })
            .collect();
        self.save_layouts(&persisted);
        self.save_page_windows(&persisted);
        let _ = self.storage.save_session_tabs(&persisted);
        let _ = self.storage.save_tab_groups(&self.groups);
    }

    fn tab_summary(&self, id: &str) -> Option<TabSummary> {
        let t = self.tabs.iter().find(|t| t.id == id)?;
        let mods = active_mods_for_url(&t.url, &self.config.focus_mods)
            .into_iter()
            .map(|m| m.name)
            .collect();
        Some(TabSummary {
            id: t.id.clone(),
            group_id: t.group_id.clone(),
            url: t.url.clone(),
            title: t.title.clone(),
            is_active: self.active_tab_id.as_deref() == Some(t.id.as_str()),
            is_hibernated: t.web_view.is_none(),
            is_https: t.url.starts_with("https://"),
            active_focus_mods: mods,
        })
    }

    fn browser_status(&self) -> BrowserStatus {
        let active_webviews = self.tabs.iter().filter(|t| t.web_view.is_some()).count();
        BrowserStatus {
            app_name: "Velox Browser".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            pid: std::process::id(),
            search_engine: self.config.privacy.search_engine.display_name().to_string(),
            https_only_mode: self.config.privacy.https_only_mode,
            theme: format!("{:?}", self.config.appearance.theme),
            accent_hex: self.config.appearance.accent_hex.clone(),
            focus_mods_master_enabled: self.config.focus_mods.master_enabled,
            memory: self.memory_sample.stats(active_webviews, self.tabs.len()),
            active_tab_id: self.active_tab_id.clone(),
            tab_groups_count: self.groups.len(),
            history_count: self.storage.history_count(),
            open_popups_count: self.popups.len(),
            discovered_ai_clis: self.discovered_clis.iter().map(|c| c.id.clone()).collect(),
        }
    }
}

// ===== Delegate Callbacks called from `webview.rs` =====

pub fn maybe_https_upgrade(url_str: &str) -> Option<String> {
    with_controller(|c| {
        if !c.config.privacy.https_only_mode {
            return None;
        }
        if let Ok(mut parsed) = url::Url::parse(url_str) {
            if parsed.scheme() == "http" && !velox_core::config::is_local_host(parsed.host_str()) {
                let _ = parsed.set_scheme("https");
                return Some(parsed.to_string());
            }
        }
        None
    })
    .flatten()
}

pub fn on_open_target_blank(source_tab_id: &str, url: &str) {
    with_controller(|c| {
        c.open_related_tab(source_tab_id,url,true);
    });
}

pub fn on_tab_navigated(tab_id: &str, url: &str, title: &str, finished: bool) {
    with_controller(|c| {
        let mut chrome_changed = false;
        let is_active = c.active_tab_id.as_deref() == Some(tab_id);
        if let Some(tab) = c.tabs.iter_mut().find(|t| t.id == tab_id) {
            if !url.is_empty() {
                if let Some(page)=c.continuity.windows.get(tab_id) {
                    if page.field.currentEditor().is_none(){page.field.setStringValue(&NSString::from_str(url));}
                }
                c.agent.origin_changed(tab_id,url);
                chrome_changed = tab.url != url;
                tab.url = url.to_string();
            }
            if !title.is_empty() && tab.title != title {
                chrome_changed = true;
                tab.title = title.to_string();
                if let Some(page) = c.continuity.windows.get(tab_id) {
                    page.window.setTitle(&NSString::from_str(&page_window_title(title, &tab.space_id)));
                }
            }
            chrome_changed &= tab.space_id == c.config.current_space;
            if finished {
                if tab.space_id != "private" && !c.agent.isolated(tab_id) && !tab.url.starts_with("velox:") && !c.dev_preview.tabs.contains_key(tab_id) {
                    let _span = crate::perf::Span::new("sqlite_visit");
                    let _ = c.storage.record_visit(&tab.url, &tab.title);
                }
                if let Some(ref wv) = tab.web_view {
                    let mods = active_mods_for_url(&tab.url, &c.config.focus_mods);
                    let js = build_injection_script(&mods, &c.config.appearance.global_user_css);
                    webview::run_js_void(wv, &js);
                    if tab.muted {
                        webview::run_js_void(wv, &mute_js(true));
                    }
                    let (wv, url) = (wv.clone(), tab.url.clone());
                    c.request_page_favicon(&wv, &url);

                }
            }
        }
        if finished {
            c.restore_scroll(tab_id);
            c.queue_tab_index(tab_id);
            if !is_active {
                c.snapshot_tab(tab_id);
            }
        }
        c.apply_site_prefs(tab_id);
        if finished && c.active_tab_id.as_deref() == Some(tab_id) {
            static FIRST_CONTENT: std::sync::Once = std::sync::Once::new();
            FIRST_CONTENT.call_once(|| crate::perf::event("first_content", format_args!("")));
            crate::perf::event("content_ready", format_args!(""));
            c.remove_launch_cover();
        }
        if finished {
            if let Some(m) = c.mini.as_ref().filter(|m| m.tab_id == tab_id) {
                webview::run_js_void(&m.web_view, &crate::mini_player::mini_js(true));
            }
        }
        if chrome_changed {
            c.rebuild_tab_strip();
        }
        if is_active {
            c.refresh_top_bar_state();
            c.render_inspector();
        }
    });
}

pub fn on_tab_load_ended(_tab_id: &str) {
    with_controller(|c| {
        c.refresh_top_bar_state();
        c.render_inspector();
    });
}

pub fn open_oauth_popup(
    configuration: &WKWebViewConfiguration,
    url: &str,
    width: CGFloat,
    height: CGFloat,
) -> Option<Retained<WKWebView>> {
    with_controller(|c| {
        let id = format!("pop_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let bar_h: CGFloat = 34.0;
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Resizable;
        let pop_win = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(c.mtm),
                CGRect::new(
                    CGPoint::new(320.0, 180.0),
                    CGSize::new(width, height + bar_h),
                ),
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        pop_win.setTitle(&NSString::from_str("Sign In — Velox OAuth"));
        unsafe { pop_win.setReleasedWhenClosed(false) };
        theme::apply_window_appearance(&pop_win, c.palette.is_dark);

        let content = NSView::initWithFrame(
            NSView::alloc(c.mtm),
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width, height + bar_h)),
        );
        theme::style_view_layer(&content, Some(&c.palette.window_bg), None, 0.0);

        // Read-only HTTPS verification bar for OAuth security
        let url_label = NSTextField::labelWithString(
            &NSString::from_str(&format!("🔒 {}", url)),
            c.mtm,
        );
        url_label.setFont(Some(&theme::font_regular(12.0)));
        url_label.setTextColor(Some(&c.palette.text_secondary));
        url_label.setFrame(CGRect::new(
            CGPoint::new(12.0, height + 8.0),
            CGSize::new(width - 24.0, 18.0),
        ));
        content.addSubview(&url_label);

        let div = NSView::initWithFrame(
            NSView::alloc(c.mtm),
            CGRect::new(CGPoint::new(0.0, height), CGSize::new(width, 1.0)),
        );
        theme::style_view_layer(&div, Some(&c.palette.divider), None, 0.0);
        content.addSubview(&div);

        // Build popup WKWebView with WebKit's EXACT `configuration` (preserves window.opener + cookies!)
        let delegate = VeloxWebDelegate::new(c.mtm, id.clone(), true);
        let wv = unsafe {
            let wv = WKWebView::initWithFrame_configuration(
                WKWebView::alloc(c.mtm),
                CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width, height)),
                configuration,
            );
            wv.setCustomUserAgent(Some(&NSString::from_str(webview::SAFARI_COMPAT_UA)));
            wv.setNavigationDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*delegate)));
            wv.setUIDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*delegate)));
            wv
        };
        content.addSubview(&wv);

        pop_win.setContentView(Some(&content));
        pop_win.center();
        pop_win.makeKeyAndOrderFront(None);

        c.popups.push(PopupWindowEntry {
            id,
            window: pop_win,
            url_label,
            web_view: wv.clone(),
            _delegate: delegate,
            url: url.to_string(),
            title: "Sign In".to_string(),
        });

        wv
    })
}

pub fn on_popup_navigated(popup_id: &str, url: &str, title: &str) {
    with_controller(|c| {
        if let Some(p) = c.popups.iter_mut().find(|p| p.id == popup_id) {
            if !url.is_empty() {
                p.url = url.to_string();
                let icon = if url.starts_with("https://") {
                    "🔒"
                } else {
                    "⚠"
                };
                p.url_label
                    .setStringValue(&NSString::from_str(&format!("{} {}", icon, url)));
            }
            if !title.is_empty() {
                p.title = title.to_string();
                p.window
                    .setTitle(&NSString::from_str(&format!("{} — Velox", title)));
            }
        }
    });
}

pub fn close_popup_by_id(popup_id: &str) {
    with_controller(|c| {
        if let Some(pos) = c.popups.iter().position(|p| p.id == popup_id) {
            let pop = c.popups.remove(pos);
            unsafe { pop.web_view.stopLoading() };
            pop.window.orderOut(None);
        }
    });
}

// ===== IPC Dispatcher for `velox-mcp` =====

fn handle_ipc_on_main(req: IpcRequest, reply: mpsc::Sender<IpcResponse>) {
    let fallback_reply = reply.clone();
    let handled = with_controller(|c| match req {
        IpcRequest::Status => {
            let _ = reply.send(IpcResponse::success(c.browser_status()));
        }
        IpcRequest::ListTabs => {
            let list: Vec<TabSummary> = c
                .tabs
                .iter()
                .filter_map(|t| c.tab_summary(&t.id))
                .collect();
            let _ = reply.send(IpcResponse::success(list));
        }
        IpcRequest::OpenTab {
            url,
            group_id,
            activate,
        } => {
            let tab = c.open_tab(url, group_id, activate.unwrap_or(true));
            let _ = reply.send(IpcResponse::success(tab));
        }
        IpcRequest::CloseTab { tab_id } => {
            let ok = c.close_tab(&tab_id);
            if ok {
                let _ = reply.send(IpcResponse::success(serde_json::json!({ "closed": tab_id })));
            } else {
                let _ = reply.send(IpcResponse::err(format!("Tab not found: {}", tab_id)));
            }
        }
        IpcRequest::ActivateTab { tab_id } => {
            if c.activate_tab(&tab_id) {
                let _ = reply.send(IpcResponse::success(c.tab_summary(&tab_id)));
            } else {
                let _ = reply.send(IpcResponse::err(format!("Tab not found: {}", tab_id)));
            }
        }
        IpcRequest::Navigate { input, tab_id } => {
            let target = tab_id.or_else(|| c.active_tab_id.clone());
            match target.and_then(|id| c.navigate_tab(&id, &input).map(|u| (id, u))) {
                Some((id, url)) => {
                    let _ = reply.send(IpcResponse::success(serde_json::json!({
                        "tab_id": id,
                        "url": url,
                        "is_https": url.starts_with("https://"),
                    })));
                }
                None => {
                    let _ = reply.send(IpcResponse::err("No matching tab to navigate"));
                }
            }
        }
        IpcRequest::HibernateTab { tab_id } => {
            let hibernated = c.hibernate_tab(&tab_id);
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "tab_id": tab_id,
                "hibernated": hibernated,
                "memory": c.browser_status().memory,
            })));
        }
        IpcRequest::HibernateInactive => {
            let count = c.hibernate_all_inactive();
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "hibernated_count": count,
                "memory": c.browser_status().memory,
            })));
        }
        IpcRequest::WakeTab { tab_id } => {
            let awake = c.ensure_tab_awake(&tab_id).is_some();
            c.rebuild_tab_strip();
            c.refresh_ram_badge();
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "tab_id": tab_id,
                "awake": awake,
            })));
        }
        IpcRequest::ListTabGroups => {
            let _ = reply.send(IpcResponse::success(&c.groups));
        }
        IpcRequest::CreateTabGroup { name } => {
            let g = c.create_tab_group(&name);
            let _ = reply.send(IpcResponse::success(g));
        }
        IpcRequest::AssignTabGroup { tab_id, group_id } => {
            let ok = c.assign_tab_group(&tab_id, group_id.clone());
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "assigned": ok,
                "tab_id": tab_id,
                "group_id": group_id,
            })));
        }
        IpcRequest::UpdateTabGroup { group_id, name, color, icon } => {
            match c.update_tab_group(&group_id, name, color, icon) {
                Ok(g) => {
                    let _ = reply.send(IpcResponse::success(g));
                }
                Err(e) => {
                    let _ = reply.send(IpcResponse::err(e));
                }
            }
        }
        IpcRequest::DeleteTabGroup { group_id } => {
            let ok = c.delete_tab_group(&group_id);
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "deleted": ok,
                "group_id": group_id,
            })));
        }
        IpcRequest::RunCommand { command } => {
            let native = command.trim().trim_start_matches('>').trim();
            if matches!(native, "review preview" | "inspect review preview") {
                let _ = reply.send(IpcResponse::err("Open Review preview from the View menu in Velox."));
                return;
            }
            if native.starts_with("pin t3") || native.starts_with("trust t3") || native.starts_with("t3-open:") {
                let _ = reply.send(IpcResponse::err("Use the T3 Code icon in the Velox dock."));
                return;
            }
            if let Some(q) = command.strip_prefix("find:") {
                c.open_find_bar();
                if let Some(f) = c.find_bar.as_ref() {
                    f.field.setStringValue(&NSString::from_str(q));
                }
                c.find(false);
            } else if let Some(u) = command.strip_prefix("peek:") {
                c.show_peek(u);
            } else if let Some(u) = command.strip_prefix("download:") {
                if let Some(wv) = c.active_webview() {
                    if let Some(ns_url) = NSURL::URLWithString(&NSString::from_str(u)) {
                        let req = NSURLRequest::requestWithURL(&ns_url);
                        let block = block2::RcBlock::new(|d: std::ptr::NonNull<objc2_web_kit::WKDownload>| {
                            crate::downloads::track(MainThreadMarker::new().expect("main"), unsafe { d.as_ref() }, false);
                        });
                        unsafe { wv.startDownloadUsingRequest_completionHandler(&req, &block) };
                    }
                }
            } else if command == "mute" {
                if let Some(id) = c.active_tab_id.clone() {
                    c.toggle_mute(&id);
                }
            } else if command == "close-find" {
                c.close_find_bar();
            } else if command == "close-peek" {
                c.close_peek(false);
            } else {
                c.run_command(&command);
            }
            let (dl_active, dl_frac) = crate::downloads::progress();
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "command": command,
                "zen": c.zen,
                "split_tab_id": c.split_tab_id,
                "current_space": c.config.current_space,
                "spaces": c.config.spaces.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
                "find_open": c.find_bar.is_some(),
                "peek_open": c.peek.is_some(),
                "closed_tabs": c.closed_tabs.len(),
                "pinned": c.tabs.iter().filter(|t| t.pinned).count(),
                "downloads": crate::downloads::list().into_iter().map(|(_, n, f, e)| serde_json::json!({"name": n, "finished": f, "failed": e})).collect::<Vec<_>>(),
                "downloads_active": dl_active,
                "downloads_progress": dl_frac,
                "audible_tabs": c.tabs.iter().filter(|t| t.audible).count(),
                "muted_tabs": c.tabs.iter().filter(|t| t.muted).count(),
                "cred_prompt_open": c.cred_prompt.is_some(),
            })));
        }
        IpcRequest::CommandBar { query, close } => {
            if close.unwrap_or(false) {
                c.close_command_bar();
            } else {
                match query.as_deref() {
                    // No query = edit the current tab's address (like ⌘L / clicking the active tab)
                    None => {
                        let id = c.active_tab_id.clone();
                        c.open_command_bar(id, "");
                    }
                    Some(q) => c.open_command_bar(None, q),
                }
            }
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "open": c.command_bar.is_some(),
                "styles": c.command_bar.as_ref().map(|b| b.styles.iter().map(|(_, l, on)| format!("{l}{}", if *on { " *" } else { "" })).collect::<Vec<_>>()),
                "suggestions": c.command_bar.as_ref().map(|b| b.suggestions.iter().map(|s| s.title.clone()).collect::<Vec<_>>()),
            })));
        }
        IpcRequest::TabSwitcher { action } => {
            match action.as_str() {
                "next" => c.open_switcher(1),
                "prev" => c.open_switcher(-1),
                "commit" => c.close_switcher(true),
                _ => c.close_switcher(false),
            }
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "open": c.switcher.is_some(),
                "selected_tab_id": c.switcher.as_ref().and_then(|s| s.selected_tab_id()),
                "order": c.switcher.as_ref().map(|s| s.tab_ids.clone()),
                "active_tab_id": c.active_tab_id,
            })));
        }
        IpcRequest::OpenGroupEditor { group_id } => {
            let ok = c.open_group_editor(&group_id);
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "opened": ok,
                "group_id": group_id,
            })));
        }
        IpcRequest::ToggleTabGroup { group_id } => {
            let ok = c.toggle_tab_group(&group_id);
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "toggled": ok,
                "group_id": group_id,
            })));
        }
        IpcRequest::SearchHistory { query, limit } => {
            match c.storage.search_history(&query, limit.unwrap_or(30)) {
                Ok(entries) => {
                    let _ = reply.send(IpcResponse::success(entries));
                }
                Err(e) => {
                    let _ = reply.send(IpcResponse::err(e));
                }
            }
        }
        IpcRequest::ClearHistory => {
            let _ = c.storage.clear_history();
            let _ = reply.send(IpcResponse::success(serde_json::json!({ "cleared": true })));
        }
        IpcRequest::GetPageContent { tab_id } => {
            let id = tab_id.or_else(|| c.active_tab_id.clone());
            let Some((id, wv)) = id.and_then(|id| {
                let wv = c.tabs.iter().find(|t| t.id == id)?.web_view.clone()?;
                Some((id, wv))
            }) else {
                let _ = reply.send(IpcResponse::err("Target tab is hibernated or not found"));
                return;
            };
            let request = c.agent_tab_requests.entry(id).or_default().clone();
            webview::extract_page_context_js(&wv, move |ctx| {
                let _guard = &request;
                let _ = reply.send(IpcResponse::success(ctx));
            });
        }
        IpcRequest::EvalJs { script, tab_id } => {
            let id = tab_id.or_else(|| c.active_tab_id.clone());
            let Some((id, wv)) = id.and_then(|id| {
                let wv = c.tabs.iter().find(|t| t.id == id)?.web_view.clone()?;
                Some((id, wv))
            }) else {
                let _ = reply.send(IpcResponse::err("Target tab is hibernated or not found"));
                return;
            };
            let request = c.agent_tab_requests.entry(id).or_default().clone();
            webview::eval_js_string(&wv, &script, move |res| {
                let _guard = &request;
                let response = match res {
                    Ok(value) => {
                        let value = serde_json::from_str(&value).unwrap_or(serde_json::Value::String(value));
                        IpcResponse::success(value)
                    }
                    Err(error) => IpcResponse::err(error),
                };
                let _ = reply.send(response);
            });
        }
        IpcRequest::ListFocusMods => {
            let _ = reply.send(IpcResponse::success(&c.config.focus_mods));
        }
        IpcRequest::SetFocusMod { target, enabled } => {
            match target.to_ascii_lowercase().as_str() {
                "master" | "all" => c.config.focus_mods.master_enabled = enabled,
                "youtube" | "yt" => c.config.focus_mods.youtube.enabled = enabled,
                "x" | "twitter" => c.config.focus_mods.x.enabled = enabled,
                other => {
                    for m in &mut c.config.focus_mods.custom_mods {
                        if m.id == other || m.name.eq_ignore_ascii_case(other) {
                            m.enabled = enabled;
                        }
                    }
                }
            }
            let _ = c.config.save(&velox_core::config_path());
            c.reapply_focus_mods_all_live();
            c.refresh_top_bar_state();
            let _ = reply.send(IpcResponse::success(&c.config.focus_mods));
        }
        IpcRequest::AddCustomFocusMod { mod_def } => {
            c.config.focus_mods.custom_mods.retain(|m| m.id != mod_def.id);
            c.config.focus_mods.custom_mods.push(mod_def);
            let _ = c.config.save(&velox_core::config_path());
            c.reapply_focus_mods_all_live();
            c.refresh_top_bar_state();
            let _ = reply.send(IpcResponse::success(&c.config.focus_mods));
        }
        IpcRequest::GetConfig => {
            let _ = reply.send(IpcResponse::success(&c.config));
        }
        IpcRequest::UpdateConfig { patch } => {
            let mut merged = serde_json::to_value(&c.config).unwrap_or_default();
            deep_merge(&mut merged, &patch);
            match serde_json::from_value::<VeloxConfig>(merged) {
                Ok(new_cfg) => {
                    c.config = new_cfg;
                    let _ = c.config.save(&velox_core::config_path());
                    c.apply_theme_to_chrome();
                    c.layout_all();
                    c.reapply_focus_mods_all_live();
                    let _ = reply.send(IpcResponse::success(&c.config));
                }
                Err(e) => {
                    let _ = reply.send(IpcResponse::err(format!("Invalid config patch: {}", e)));
                }
            }
        }
        IpcRequest::ListAiClis => {
            c.cli_requests.push(reply);
            c.discover_clis();
        }
        IpcRequest::AskAi {
            prompt,
            cli_id,
            include_page_context,
        } => {
            let chosen_cli = cli_id.unwrap_or_else(|| c.config.ai.preferred_cli.clone());
            let mut ai_cfg = c.config.ai.clone();
            if let Some(inc) = include_page_context {
                ai_cfg.include_page_text = inc;
            }
            if ai_cfg.include_page_text {
                if let Some(wv) = c.active_webview() {
                    let reply_cb = reply.clone();
                    webview::extract_page_context_js(&wv, move |ctx| {
                        let chosen_cli = chosen_cli.clone();
                        let prompt = prompt.clone();
                        let ai_cfg = ai_cfg.clone();
                        let reply_t = reply_cb.clone();
                        std::thread::spawn(move || {
                            match ai_cli::run_ai_cli(&chosen_cli, &prompt, Some(&ctx), &ai_cfg) {
                                Ok(resp) => {
                                    let _ = reply_t.send(IpcResponse::success(resp));
                                }
                                Err(e) => {
                                    let _ = reply_t.send(IpcResponse::err(e));
                                }
                            }
                        });
                    });
                    return;
                }
            }
            std::thread::spawn(move || {
                match ai_cli::run_ai_cli(&chosen_cli, &prompt, None, &ai_cfg) {
                    Ok(resp) => {
                        let _ = reply.send(IpcResponse::success(resp));
                    }
                    Err(e) => {
                        let _ = reply.send(IpcResponse::err(e));
                    }
                }
            });
        }
        IpcRequest::ToggleAiDrawer { open } => {
            let is_ai = c.side_open && c.side_kind == SideKind::Ai;
            let want = open.unwrap_or(!is_ai);
            if want {
                c.set_side_panel(Some(SideKind::Ai));
            } else if is_ai {
                c.set_side_panel(None);
            }
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "ai_drawer_open": c.side_open && c.side_kind == SideKind::Ai
            })));
        }
        IpcRequest::OpenSettings { open } => {
            let should_open = open.unwrap_or(true);
            if should_open {
                c.set_side_panel(Some(SideKind::Settings));
            } else if c.side_kind == SideKind::Settings {
                c.set_side_panel(None);
            }
            let _ = reply.send(IpcResponse::success(serde_json::json!({
                "settings_open": should_open
            })));
        }
        IpcRequest::ListPopups => {
            let list: Vec<PopupSummary> = c
                .popups
                .iter()
                .map(|p| PopupSummary {
                    id: p.id.clone(),
                    url: p.url.clone(),
                    title: p.title.clone(),
                    is_https: p.url.starts_with("https://"),
                })
                .collect();
            let _ = reply.send(IpcResponse::success(list));
        }
        IpcRequest::ClosePopup { popup_id } => {
            if let Some(pos) = c.popups.iter().position(|p| p.id == popup_id) {
                let pop = c.popups.remove(pos);
                unsafe { pop.web_view.stopLoading() };
                pop.window.orderOut(None);
                let _ = reply.send(IpcResponse::success(serde_json::json!({ "closed": popup_id })));
            } else {
                let _ = reply.send(IpcResponse::err(format!("Popup not found: {}", popup_id)));
            }
        }
        IpcRequest::CaptureScreenshot { output_path } => {
            use std::sync::atomic::Ordering;
            if matches!(c.side_kind, SideKind::ReviewPreview | SideKind::T3(_) | SideKind::T3Launcher)
                && !c.drawer_host.isHidden()
            {
                let _ = reply.send(IpcResponse::err("Close the review or T3 panel before capturing the Velox window."));
                return;
            }
            if c.ipc_screenshot.swap(true, Ordering::AcqRel) {
                let _ = reply.send(IpcResponse::err("A window capture is already in progress."));
                return;
            }
            let capture_in_progress = c.ipc_screenshot.clone();
            // Activate app and bring target window frontmost so macOS WindowServer un-occludes
            // the window and WebKit commits the live WKWebView frame before screencapture.
            let app = NSApplication::sharedApplication(c.mtm);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            c.window.makeKeyAndOrderFront(None);
            c.window.displayIfNeeded();
            let wid = c.window.windowNumber();
            let region = if output_path.contains("group") {
                let f = c.window.frame();
                let screen_h = objc2_app_kit::NSScreen::mainScreen(c.mtm)
                    .map(|s| s.frame().size.height)
                    .unwrap_or(f.size.height);
                Some(format!(
                    "{},{},{},{}",
                    f.origin.x,
                    screen_h - f.origin.y - f.size.height,
                    f.size.width,
                    f.size.height
                ))
            } else {
                None
            };
            std::thread::spawn(move || {
                // Allow WebKit + WindowServer to composite the un-occluded WKWebView layer
                std::thread::sleep(std::time::Duration::from_millis(450));
                let wid_s = wid.to_string();
                let args: Vec<&str> = match region.as_deref() {
                    Some(r) => vec!["-R", r, "-x", &output_path],
                    None => vec!["-l", &wid_s, "-o", "-x", &output_path],
                };
                let out = std::process::Command::new("/usr/sbin/screencapture")
                    .args(&args)
                    .output();
                capture_in_progress.store(false, Ordering::Release);
                match out {
                    Ok(o) if o.status.success() => {
                        let _ = reply.send(IpcResponse::success(serde_json::json!({
                            "path": output_path,
                            "window_id": wid,
                        })));
                    }
                    Ok(o) => {
                        let _ = reply.send(IpcResponse::err(format!(
                            "screencapture failed: {}",
                            String::from_utf8_lossy(&o.stderr)
                        )));
                    }
                    Err(e) => {
                        let _ = reply.send(IpcResponse::err(e.to_string()));
                    }
                }
            });
        }
    });

    if handled.is_none() {
        let _ = fallback_reply.send(IpcResponse::err("Browser controller not initialized"));
    }
}

fn deep_merge(dst: &mut serde_json::Value, patch: &serde_json::Value) {
    if let (Some(dst_map), Some(patch_map)) = (dst.as_object_mut(), patch.as_object()) {
        for (k, v) in patch_map {
            if let Some(existing) = dst_map.get_mut(k) {
                deep_merge(existing, v);
            } else {
                dst_map.insert(k.clone(), v.clone());
            }
        }
    } else {
        *dst = patch.clone();
    }
}

fn setup_main_menu(mtm: MainThreadMarker, app: &NSApplication, target: &VeloxActionTarget) {
    let main_menu = NSMenu::new(mtm);
    let target_obj: &objc2::runtime::AnyObject = target;

    // App Menu
    let app_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Velox"));
    add_menu_item(mtm, &app_menu, "Settings…", sel!(onOpenSettings:), ",", Some(target_obj), None);
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_item(mtm, &app_menu, "Quit Velox", sel!(terminate:), "q", None, None);
    app_item.setSubmenu(Some(&app_menu));
    main_menu.addItem(&app_item);

    // File / Tabs Menu
    let file_item = NSMenuItem::new(mtm);
    let file_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("File"));
    add_menu_item(mtm, &file_menu, "New Window", sel!(onNewWindow:), "n", Some(target_obj), None);
    add_menu_item(mtm, &file_menu, "New Tab", sel!(onNewTab:), "t", Some(target_obj), None);
    add_menu_item(mtm, &file_menu, "Close Tab", sel!(onCloseTab:), "w", Some(target_obj), None);
    add_menu_item(mtm, &file_menu, "Cycle Browser Focus", sel!(onFocusOmnibox:), "l", Some(target_obj), None);
    add_menu_item(mtm, &file_menu, "Cycle Browser Focus", sel!(onFocusOmnibox:), "\u{f709}", Some(target_obj), Some(NSEventModifierFlags::empty()));
    add_menu_item(mtm, &file_menu, "Reload Page", sel!(onReload:), "r", Some(target_obj), None);
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_item(
        mtm,
        &file_menu,
        "New Tab Group",
        sel!(onNewGroup:),
        "g",
        Some(target_obj),
        Some(NSEventModifierFlags::Command | NSEventModifierFlags::Shift),
    );
    add_menu_item(
        mtm,
        &file_menu,
        "Hibernate Inactive Tabs",
        sel!(onHibernateInactive:),
        "h",
        Some(target_obj),
        Some(NSEventModifierFlags::Command | NSEventModifierFlags::Shift),
    );
    file_item.setSubmenu(Some(&file_menu));
    main_menu.addItem(&file_item);

    // Edit Menu (enables standard ⌘C / ⌘V / ⌘X / ⌘A in omnibox & web pages!)
    let edit_item = NSMenuItem::new(mtm);
    let edit_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Edit"));
    add_menu_item(mtm, &edit_menu, "Cut", sel!(cut:), "x", None, None);
    add_menu_item(mtm, &edit_menu, "Copy", sel!(copy:), "c", None, None);
    add_menu_item(mtm, &edit_menu, "Paste", sel!(paste:), "v", None, None);
    add_menu_item(mtm, &edit_menu, "Select All", sel!(selectAll:), "a", None, None);
    edit_item.setSubmenu(Some(&edit_menu));
    main_menu.addItem(&edit_item);

    let cmd = NSEventModifierFlags::Command;
    let cmd_shift = NSEventModifierFlags::Command | NSEventModifierFlags::Shift;
    let cmd_opt = NSEventModifierFlags::Command | NSEventModifierFlags::Option;

    // Browsing essentials
    add_menu_item(mtm, &file_menu, "Reopen Closed Tab", sel!(onReopenClosedTab:), "t", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &file_menu, "Quick Open…", sel!(onQuickOpen:), "p", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &file_menu, "Workspace Files", sel!(onFiles:), "", Some(target_obj), None);
    add_menu_item(mtm, &file_menu, "Open Local Preview", sel!(onLocalPreview:), "o", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &file_menu, "Print…", sel!(onPrint:), "p", Some(target_obj), Some(cmd_opt));
    add_menu_item(mtm, &file_menu, "End Private Session", sel!(onEndPrivate:), "", Some(target_obj), None);
    add_menu_item(mtm, &file_menu, "New Private Tab", sel!(onPrivateMode:), "n", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &file_menu, "Switch Workspace…", sel!(onWorkspacePalette:), "k", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &file_menu, "New Workspace…", sel!(onNewSpace:), "k", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &file_menu, "Copy Screenshot of Page", sel!(onScreenshot:), "s", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &edit_menu, "Find…", sel!(onFind:), "f", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &edit_menu, "Find Next", sel!(onFindNext:), "g", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &edit_menu, "Find Previous", sel!(onFindPrevious:), "g", Some(target_obj), Some(cmd_shift));

    let view_item = NSMenuItem::new(mtm);
    let view_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("View"));
    add_menu_item(mtm, &view_menu, "Agents", sel!(onAgents:), "a", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &view_menu, "Terminal", sel!(onTerminal:), "`", Some(target_obj), Some(NSEventModifierFlags::Control));
    add_menu_item(mtm, &view_menu, "Send to agent…", sel!(onSendToAgent:), "j", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &view_menu, "Zoom In", sel!(onZoomIn:), "=", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &view_menu, "Zoom In", sel!(onZoomIn:), "+", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &view_menu, "Zoom Out", sel!(onZoomOut:), "-", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &view_menu, "Actual Size", sel!(onZoomReset:), "0", Some(target_obj), Some(cmd));
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_item(mtm, &view_menu, "Reader", sel!(onReader:), "r", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &view_menu, "Zen Mode", sel!(onZen:), "\\", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &view_menu, "Picture in Picture", sel!(onPip:), "p", Some(target_obj), Some(cmd_opt | cmd_shift));
    add_menu_item(mtm, &view_menu, "Mini Player", sel!(onMiniPlayer:), "m", Some(target_obj), Some(NSEventModifierFlags::Command | NSEventModifierFlags::Control));
    add_menu_item(mtm, &view_menu, "Split View", sel!(onSplitToggle:), "s", Some(target_obj), Some(cmd_opt));
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_item(mtm, &view_menu, "Inspector", sel!(onInspector:), "", Some(target_obj), None);
    add_menu_item(mtm, &view_menu, "Review preview", sel!(onReviewPreview:), "", Some(target_obj), None);
    add_menu_item(mtm, &view_menu, "History", sel!(onShowHistory:), "y", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &view_menu, "Save Page…", sel!(onReadLater:), "d", Some(target_obj), Some(cmd));
    add_menu_item(mtm, &view_menu, "Library", sel!(onReadLaterList:), "d", Some(target_obj), Some(cmd_shift));
    add_menu_item(mtm, &view_menu, "Add to Favorites", sel!(onToggleFavorite:), "d", Some(target_obj), Some(cmd_opt));
    add_menu_item(mtm, &view_menu, "Find T3 Chats…", sel!(onFindT3Chat:), "k", Some(target_obj), Some(cmd_opt));
    add_menu_item(mtm, &view_menu, "Back to T3 Chat", sel!(onReturnChat:), "j", Some(target_obj), Some(cmd_opt));
    add_menu_item(mtm, &view_menu, "Start Page", sel!(onMorningBrief:), "b", Some(target_obj), Some(cmd_shift));
    view_item.setSubmenu(Some(&view_menu));
    main_menu.addItem(&view_item);

    let tabs_item = NSMenuItem::new(mtm);
    let tabs_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Tabs"));
    add_menu_item(mtm, &tabs_menu, "Pin Tab", sel!(onTogglePinActive:), "", Some(target_obj), None);
    add_menu_item(mtm, &tabs_menu, "Mute Tab", sel!(onMuteActive:), "m", Some(target_obj), Some(NSEventModifierFlags::Control));
    tabs_menu.addItem(&NSMenuItem::separatorItem(mtm));
    for (title, key, delta) in [("Previous Tab", "\u{f702}", -1), ("Next Tab", "\u{f703}", 1)] {
        let item = add_menu_item(mtm, &tabs_menu, title, sel!(onStepTab:), key, Some(target_obj), Some(cmd_opt));
        item.setTag(delta);
    }
    tabs_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let workspace_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Workspaces"));
    for n in 1..=9 {
        let key = n.to_string();
        let title = if n == 9 { "Last Tab".to_string() } else { format!("Tab {n}") };
        add_menu_item(mtm, &tabs_menu, &title, sel!(onSelectTabNumber:), &key, Some(target_obj), Some(cmd))
            .setTag(n);
        add_menu_item(
            mtm, &workspace_menu, &format!("Workspace {n}"), sel!(onWorkspaceNumber:), &key,
            Some(target_obj), Some(cmd | NSEventModifierFlags::Control),
        )
        .setTag(n);
    }
    let workspace_item = NSMenuItem::new(mtm);
    workspace_item.setSubmenu(Some(&workspace_menu));
    file_menu.addItem(&workspace_item);
    tabs_item.setSubmenu(Some(&tabs_menu));
    main_menu.addItem(&tabs_item);

    // Focus & AI Menu
    let tools_item = NSMenuItem::new(mtm);
    let tools_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Focus & AI"));
    add_menu_item(
        mtm,
        &tools_menu,
        "Toggle Focus Mods",
        sel!(onToggleFocusMods:),
        "f",
        Some(target_obj),
        Some(NSEventModifierFlags::Command | NSEventModifierFlags::Shift),
    );
    add_menu_item(
        mtm,
        &tools_menu,
        "Toggle AI CLI Drawer",
        sel!(onToggleAiDrawer:),
        "j",
        Some(target_obj),
        None,
    );
    add_menu_item(mtm, &tools_menu, "Back", sel!(onBack:), "[", Some(target_obj), None);
    add_menu_item(mtm, &tools_menu, "Forward", sel!(onForward:), "]", Some(target_obj), None);
    tools_item.setSubmenu(Some(&tools_menu));
    main_menu.addItem(&tools_item);

    app.setMainMenu(Some(&main_menu));
}

fn add_menu_item(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    title: &str,
    action: objc2::runtime::Sel,
    key: &str,
    target: Option<&objc2::runtime::AnyObject>,
    mods: Option<NSEventModifierFlags>,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key),
        )
    };
    if let Some(t) = target {
        unsafe { item.setTarget(Some(t)) };
    }
    if let Some(m) = mods {
        item.setKeyEquivalentModifierMask(m);
    }
    menu.addItem(&item);
    item
}

fn make_toolbar_icon(
    mtm: MainThreadMarker,
    symbol: &str,
    target: &objc2::runtime::AnyObject,
    action: objc2::runtime::Sel,
) -> Retained<NSButton> {
    let btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(26.0, 26.0)),
    );
    btn.setBordered(false);
    btn.setTitle(&NSString::from_str(""));
    btn.setImage(icons::icon(symbol, 16.0).as_deref());
    unsafe {
        btn.setTarget(Some(target));
        btn.setAction(Some(action));
    }
    crate::hover::attach(&btn);
    btn
}

/// Keep browser chrome shortcuts scoped to the main window and its popovers.
fn install_browser_event_monitor() {
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
    let handler = block2::RcBlock::new(|ev: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let event = unsafe { ev.as_ref() };
        let flags = event.modifierFlags();
        if event.r#type() == NSEventType::KeyDown && event.keyCode() == 109
            && flags.contains(NSEventModifierFlags::Shift)
            && !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control | NSEventModifierFlags::Option)
        {
            if let Some((menu, view)) = with_controller(|c| c.focused_context_menu(event)).flatten() {
                let bounds = view.bounds();
                let point = CGPoint::new(bounds.origin.x, bounds.origin.y + bounds.size.height / 2.0);
                let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, point, Some(&view));
                return std::ptr::null_mut();
            }
        }
        let consumed = with_controller(|c| {
            let main = event.window(c.mtm).is_some_and(|window| std::ptr::eq(&*window, &*c.window));
            let ctrl = flags.contains(NSEventModifierFlags::Control);
            match event.r#type() {
                NSEventType::MouseMoved if main => {
                    let p = event.locationInWindow();
                    c.zen_mouse_moved(p.y);
                    if c.window.isKeyWindow() {
                        c.move_tab_preview(p);
                    }
                }
                NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown
                | NSEventType::LeftMouseDragged | NSEventType::RightMouseDragged | NSEventType::OtherMouseDragged
                | NSEventType::ScrollWheel => {
                    c.deferred.last_input = Instant::now();
                    c.hide_tab_preview();
                }
                NSEventType::FlagsChanged if !ctrl && c.switcher.is_some() => {
                    c.deferred.last_input = Instant::now();
                    crate::perf::event("key", format_args!("code=control_release"));
                    c.close_switcher(true);
                }
                NSEventType::KeyDown => {
                    let code = event.keyCode();
                    let app = NSApplication::sharedApplication(c.mtm);
                    if let Some(sheet) = c.window.attachedSheet() {
                        use objc2_app_kit::NSUserInterfaceItemIdentification;
                        if code == 53 && sheet.identifier().is_some_and(|id| id.to_string() == WEB_ALERT_WINDOW_ID) {
                            c.window.endSheet_returnCode(&sheet, objc2_app_kit::NSAlertFirstButtonReturn);
                            return true;
                        }
                        return false;
                    }
                    if app.modalWindow().is_some() {
                        return false;
                    }
                    if !main {
                        return c.handle_popup_window_key(event);
                    }
                    c.deferred.last_input = Instant::now();
                    c.hide_tab_preview();
                    let command = flags.contains(NSEventModifierFlags::Command);
                    let shift = flags.contains(NSEventModifierFlags::Shift);
                    let option = flags.contains(NSEventModifierFlags::Option);
                    if (code == 48 && ctrl)
                        || (matches!(code, 123 | 124) && command && option)
                        || (c.switcher.is_some() && matches!(code, 36 | 76))
                        || (c.workspace_ui.open == Some(crate::workspaces::Mode::Switcher)
                            && matches!(code, 18..=23 | 25 | 26 | 28 | 36 | 76))
                    {
                        crate::perf::event("key", format_args!(""));
                    }
                    if code == 53 && !command && !ctrl && !option {
                        return event.isARepeat() || c.agent_escape() || c.dismiss_with_escape();
                    }
                    if code == 48 && ctrl && !command && !option {
                        c.open_switcher(if shift { -1 } else { 1 });
                        return true;
                    }
                    if c.switcher.is_some() {
                        match code {
                            36 | 76 => c.close_switcher(true),
                            123 | 126 => c.open_switcher(-1),
                            124 | 125 => c.open_switcher(1),
                            _ => {}
                        }
                        return true;
                    }
                    if code == 97 && !ctrl && !command && !option && !shift {
                        if !event.isARepeat() {
                            c.cycle_browser_focus();
                        }
                        return true;
                    }
                    if matches!(code, 123 | 124) && command && option && !ctrl && !shift {
                        c.step_tab(if code == 123 { -1 } else { 1 });
                        return true;
                    }
                    if matches!(code, 36 | 76) && !event.isARepeat() && !ctrl && !command && !option && !shift
                        && c.activate_popup_default()
                    {
                        return true;
                    }
                    if code == 46 && ctrl && command && !option && !shift {
                        c.toggle_mini_for_best_tab();
                        return true;
                    }
                }
                _ => {}
            }
            false
        }).unwrap_or(false);
        if consumed { std::ptr::null_mut() } else { ev.as_ptr() }
    });
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::KeyDown | NSEventMask::FlagsChanged | NSEventMask::MouseMoved
                | NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown
                | NSEventMask::LeftMouseDragged | NSEventMask::RightMouseDragged | NSEventMask::OtherMouseDragged
                | NSEventMask::ScrollWheel,
            &handler,
        )
    };
    with_controller(|c| c._key_monitor = monitor);
}

fn context_item(
    mtm: MainThreadMarker,
    title: &str,
    icon: Option<&str>,
    action: objc2::runtime::Sel,
    tag: isize,
    target: &objc2::runtime::AnyObject,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(""),
        )
    };
    item.setTag(tag);
    unsafe { item.setTarget(Some(target)) };
    if let Some(i) = icon {
        item.setImage(icons::icon(i, 15.0).as_deref());
    }
    item
}

/// Button title in an explicit color (NSButton titles ignore contentTintColor).
pub(crate) fn colored_title(
    text: &str,
    color: &objc2_app_kit::NSColor,
    font: &objc2_app_kit::NSFont,
) -> Retained<objc2_foundation::NSAttributedString> {
    use objc2_app_kit::{NSFontAttributeName, NSForegroundColorAttributeName};
    use objc2_foundation::NSDictionary;
    unsafe {
        let keys: [&objc2_foundation::NSString; 2] = [NSForegroundColorAttributeName, NSFontAttributeName];
        let vals: [&objc2::runtime::AnyObject; 2] = [color.as_ref(), font.as_ref()];
        let attrs = NSDictionary::from_slices(&keys, &vals);
        objc2_foundation::NSAttributedString::new_with_attributes(&NSString::from_str(text), &attrs)
    }
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_default()
}

fn short_host_or_title(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(h) = parsed.host_str() {
            return h.trim_start_matches("www.").to_string();
        }
    }
    if url.is_empty() {
        "New Tab".to_string()
    } else {
        url.to_string()
    }
}


#[path = "agent_control.rs"]
pub(crate) mod agent_control;

include!("app_tab_preview.rs");
include!("app_keyboard.rs");
include!("app_features.rs");
include!("app_providers.rs");
include!("app_split.rs");
include!("app_t3.rs");
include!("app_t3_launcher.rs");
include!("app_review.rs");
include!("app_projects.rs");
include!("app_terminal.rs");
include!("app_dev_preview.rs");
include!("app_files.rs");
include!("app_workspaces.rs");
include!("app_agents.rs");
include!("app_handoff.rs");

/// Splits "the auth PR from yesterday" into search words + a start time (unix seconds).
fn content_query(q: &str) -> (String, Option<i64>) {
    let now = chrono::Local::now();
    let start_of = |days_back: i64| {
        (now.date_naive() - chrono::Duration::days(days_back))
            .and_hms_opt(0, 0, 0)
            .and_then(|t| t.and_local_timezone(chrono::Local).single())
            .map(|t| t.timestamp())
    };
    let lower = q.to_lowercase();
    let (since, drop): (Option<i64>, &[&str]) = if lower.contains("yesterday") || lower.contains("i går") || lower.contains("igår") {
        (start_of(1), &["yesterday", "i går", "igår", "from", "fra"])
    } else if lower.contains("today") || lower.contains("i dag") || lower.contains("idag") {
        (start_of(0), &["today", "i dag", "idag", "from", "fra"])
    } else if lower.contains("this week") || lower.contains("denne uge") || lower.contains("last week") {
        (start_of(7), &["this week", "last week", "denne uge", "from", "fra"])
    } else {
        (None, &[])
    };
    let mut words = format!(" {lower} ");
    for d in drop {
        words = words.replace(&format!(" {d} "), " ");
    }
    let stop = ["the", "a", "an", "about", "on", "of", "that", "with", "den", "det", "om", "med", "og"];
    let words = words.split_whitespace().filter(|w| !stop.contains(w)).collect::<Vec<_>>().join(" ");
    (words, since)
}
include!("app_continuity.rs");
include!("app_windows.rs");
