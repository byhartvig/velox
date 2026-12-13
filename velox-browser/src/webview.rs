use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKDownload, WKFrameInfo, WKMediaCaptureType,
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationResponse, WKNavigationResponsePolicy, WKOpenPanelParameters, WKPermissionDecision,
    WKSecurityOrigin, WKUIDelegate, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
    WKWindowFeatures,
};
use std::cell::{Cell, OnceCell, RefCell};
use velox_core::config::VeloxConfig;
use velox_core::focus_mods::{build_universal_user_script, privacy_content_rules_json};

/// Hides common consent-manager banners and clicks "Reject all" / "Only necessary" when offered.
pub const COOKIE_BANNER_JS: &str = r#"(() => {
  if (window.__veloxCookies) return; window.__veloxCookies = 1;
  const HIDE = '#onetrust-banner-sdk,#onetrust-consent-sdk,.onetrust-pc-dark-filter,#CybotCookiebotDialog,#CybotCookiebotDialogBodyUnderlay,#didomi-host,.didomi-popup-backdrop,#qc-cmp2-container,#usercentrics-root,#cmpbox,#cmpbox2,.cmpboxBG,#truste-consent-track,.trustarc-banner-container,[id^=sp_message_container],.fc-consent-root,#cookie-law-info-bar,.cky-consent-container,.cky-overlay,.cc-window,.cc-banner,#cookie-notice,#CookieConsent,#gdpr-cookie-message,.osano-cm-window,#cookiescript_injected,.cookie-banner,#cookie-banner,[aria-label="cookieconsent"]';
  const REJECT = ['#onetrust-reject-all-handler','#CybotCookiebotDialogBodyButtonDecline','#didomi-notice-disagree-button','.didomi-continue-without-agreeing','.cmpboxbtnno','.fc-cta-do-not-consent','.cky-btn-reject','#truste-consent-required','.osano-cm-denyAll','[data-cookiefirst-action="reject"]'];
  // "Reject"-style wording in several languages; never anything that accepts or allows
  const WORDS = /^(reject|refuse|decline|deny|disagree|only (necessary|essential)|necessary only|essential only|use (only )?(necessary|essential)|continue without|afvis|nej tak|kun (nødvendige|nødvendig)|ablehnen|nur (notwendige|erforderliche)|tout refuser|refuser|continuer sans|rechazar|rifiuta|weigeren|avvisa|avslå)/i;
  const BAD = /accept|allow|agree|tillad|godkend|accepter|akzeptieren|zustimmen|aceptar|accetta/i;
  const style = document.createElement('style');
  style.textContent = HIDE + '{display:none!important;visibility:hidden!important}';
  (document.head || document.documentElement).appendChild(style);
  const tryReject = () => {
    for (const s of REJECT) { const b = document.querySelector(s); if (b) { b.click(); return true; } }
    const dialogs = [...document.querySelectorAll('[role=dialog],[aria-modal=true],form[action*=consent],div[class*=consent],div[id*=consent],div[class*=cookie],div[id*=cookie]')]
      .filter(d => /cookie|consent|privacy|samtykke/i.test(d.innerText || ''));
    const ok = x => { const t = (x.innerText || x.value || '').trim(); return t.length < 60 && WORDS.test(t) && !BAD.test(t); };
    for (const d of dialogs) {
      const b = [...d.querySelectorAll('button,[role=button],input[type=submit],a')].find(ok);
      if (b) { b.click(); return true; }
    }
    // Banners without dialog markup: a reject button whose nearby text talks about cookies
    for (const b of document.querySelectorAll('button,[role=button]')) {
      if (!ok(b)) continue;
      let p = b, hops = 0;
      while (p && hops++ < 6) { if (/cookie|consent|samtykke/i.test(p.innerText || '')) { b.click(); return true; } p = p.parentElement; }
    }
    return false;
  };
  const unlock = () => { if (document.querySelector(HIDE)) { document.documentElement.style.overflow = ''; if (document.body) document.body.style.overflow = ''; } };
  let n = 0; const tick = () => { if (tryReject() || ++n > 6) { unlock(); return; } setTimeout(tick, 700); };
  tick();
})();"#;

/// Safari-compatible modern macOS User-Agent so OAuth providers (Google, GitHub, Apple, X)
/// and YouTube serve full modern desktop pages without "unsupported browser" errors.
pub const SAFARI_COMPAT_UA: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.3 Safari/605.1.15";

type HeaderPresence = std::collections::BTreeMap<&'static str, bool>;

pub struct WebDelegateIvars {
    pub tab_id: RefCell<String>,
    pub is_popup: bool,
    pending_headers: RefCell<Option<(String, HeaderPresence)>>,
    main_frame_headers: RefCell<Option<(String, HeaderPresence)>>,
    document_generation: Cell<u64>,
    inspector_picker: OnceCell<Retained<crate::inspector::FramePicker>>,
    popup_content: OnceCell<Retained<WKUserContentController>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxWebDelegate"]
    #[ivars = WebDelegateIvars]
    pub struct VeloxWebDelegate;

    unsafe impl NSObjectProtocol for VeloxWebDelegate {}

    unsafe impl WKNavigationDelegate for VeloxWebDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy(
            &self,
            web_view: &WKWebView,
            navigation_action: &WKNavigationAction,
            decision_handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let tab_id = self.ivars().tab_id.borrow().clone();
            unsafe {
                if let Some(url) = navigation_action.request().URL() {
                    if let Some(url_str) = url.absoluteString() {
                        let s = url_str.to_string();
                        // Upgrade plain http:// to https:// when HTTPS-only mode is enabled (non-local)
                        if let Some(upgraded) = crate::app::maybe_https_upgrade(&s) {
                            if let Some(ns_url) = NSURL::URLWithString(&NSString::from_str(&upgraded)) {
                                let req = NSURLRequest::requestWithURL(&ns_url);
                                let _ = web_view.loadRequest(&req);
                                decision_handler.call((WKNavigationActionPolicy::Cancel,));
                                return;
                            }
                        }
                        // Downloads requested by the page (e.g. <a download>)
                        if navigation_action.shouldPerformDownload() {
                            decision_handler.call((WKNavigationActionPolicy::Download,));
                            return;
                        }
                        // Link clicks with modifiers: ⌘ = background tab, ⇧ = peek
                        let is_link = navigation_action.navigationType() == objc2_web_kit::WKNavigationType::LinkActivated;
                        if is_link && !self.ivars().is_popup {
                            let flags = navigation_action.modifierFlags();
                            if flags.contains(objc2_app_kit::NSEventModifierFlags::Command) {
                                crate::app::open_background_tab(&tab_id, &s);
                                decision_handler.call((WKNavigationActionPolicy::Cancel,));
                                return;
                            }
                            if flags.contains(objc2_app_kit::NSEventModifierFlags::Shift) {
                                crate::app::open_peek(&s);
                                decision_handler.call((WKNavigationActionPolicy::Cancel,));
                                return;
                            }
                        }
                        // Distraction shield (Focus mode)
                        if navigation_action.targetFrame().is_some_and(|f| f.isMainFrame())
                            && !self.ivars().is_popup
                            && crate::app::is_blocked_site(&s)
                        {
                            crate::app::show_blocked_page(web_view, &s);
                            decision_handler.call((WKNavigationActionPolicy::Cancel,));
                            return;
                        }
                        // Handle target="_blank" links cleanly by opening in a new tab
                        if navigation_action.targetFrame().is_none() && !self.ivars().is_popup {
                            crate::app::on_open_target_blank(&tab_id, &s);
                            decision_handler.call((WKNavigationActionPolicy::Cancel,));
                            return;
                        }
                    }
                }
            }
            decision_handler.call((WKNavigationActionPolicy::Allow,));
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start_provisional(&self, _web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            if !self.ivars().is_popup {
                self.advance_document_generation();
                if let Some(picker) = self.inspector_picker() {
                    picker.cancel();
                }
                self.ivars().pending_headers.borrow_mut().take();
                crate::app::on_inspector_navigation(&self.ivars().tab_id.borrow());
                crate::app::on_preview_navigation(&self.ivars().tab_id.borrow());
            }
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn content_process_terminated(&self, _web_view: &WKWebView) {
            if !self.ivars().is_popup {
                self.advance_document_generation();
                if let Some(picker) = self.inspector_picker() {
                    picker.clear_documents();
                }
                self.ivars().pending_headers.borrow_mut().take();
                self.ivars().main_frame_headers.borrow_mut().take();
                crate::app::on_inspector_navigation(&self.ivars().tab_id.borrow());
                crate::app::on_preview_navigation(&self.ivars().tab_id.borrow());
            }
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _web_view: &WKWebView,
            response: &WKNavigationResponse,
            decision_handler: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let download = unsafe {
                // WebKit can hand us a navigation response without a response object; just allow it
                let r: Option<Retained<objc2_foundation::NSURLResponse>> = msg_send![response, response];
                let Some(r) = r else {
                    decision_handler.call((WKNavigationResponsePolicy::Allow,));
                    return;
                };
                let is_main_frame = response.isForMainFrame();
                let http = r.downcast_ref::<objc2_foundation::NSHTTPURLResponse>();
                if is_main_frame && !self.ivars().is_popup {
                    *self.ivars().pending_headers.borrow_mut() = http.and_then(|http| {
                        let url = http.URL()?.absoluteString()?.to_string();
                        let headers = [
                            "Content-Security-Policy",
                            "Strict-Transport-Security",
                            "X-Content-Type-Options",
                            "X-Frame-Options",
                            "Referrer-Policy",
                            "Permissions-Policy",
                        ].into_iter().map(|name| (name, http.valueForHTTPHeaderField(&NSString::from_str(name)).is_some())).collect();
                        Some((url, headers))
                    });
                }
                let attachment = http.and_then(|http| http.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition")))
                    .is_some_and(|value| value.to_string().to_ascii_lowercase().starts_with("attachment"));
                is_main_frame && (!response.canShowMIMEType() || attachment)
            };
            decision_handler.call((if download {
                WKNavigationResponsePolicy::Download
            } else {
                WKNavigationResponsePolicy::Allow
            },));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_became_download(&self, web_view: &WKWebView, _action: &WKNavigationAction, download: &WKDownload) {
            if !self.ivars().is_popup && unsafe { web_view.configuration().websiteDataStore().isPersistent() } {
                crate::app::agent_control::observe_agent_download(&self.ivars().tab_id.borrow(), download);
            }
            crate::downloads::track(MainThreadMarker::new().expect("main"), download, unsafe {web_view.configuration().websiteDataStore().isPersistent()});
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_became_download(&self, web_view: &WKWebView, _response: &WKNavigationResponse, download: &WKDownload) {
            if !self.ivars().is_popup && unsafe { web_view.configuration().websiteDataStore().isPersistent() } {
                crate::app::agent_control::observe_agent_download(&self.ivars().tab_id.borrow(), download);
            }
            crate::downloads::track(MainThreadMarker::new().expect("main"), download, unsafe {web_view.configuration().websiteDataStore().isPersistent()});
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let id = self.ivars().tab_id.borrow().clone();
            let (url, title) = unsafe {
                let url = web_view
                    .URL()
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let title = web_view.title().map(|s| s.to_string()).unwrap_or_default();
                (url, title)
            };
            if self.ivars().is_popup {
                crate::app::on_popup_navigated(&id, &url, &title);
            } else {
                self.advance_document_generation();
                if let Some(picker) = self.inspector_picker() {
                    picker.cancel();
                }
                *self.ivars().main_frame_headers.borrow_mut() = self.ivars().pending_headers.borrow_mut().take();
                crate::app::on_inspector_navigation(&id);
                crate::app::on_tab_navigated(&id, &url, &title, false);
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let id = self.ivars().tab_id.borrow().clone();
            let (url, title) = unsafe {
                let url = web_view
                    .URL()
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let title = web_view.title().map(|s| s.to_string()).unwrap_or_default();
                (url, title)
            };
            if self.ivars().is_popup {
                crate::app::on_popup_navigated(&id, &url, &title);
            } else {
                crate::app::on_tab_navigated(&id, &url, &title, true);
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(
            &self,
            _web_view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            let id = self.ivars().tab_id.borrow().clone();
            if !self.ivars().is_popup {
                crate::app::on_tab_load_ended(&id);
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            _web_view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            let id = self.ivars().tab_id.borrow().clone();
            if !self.ivars().is_popup {
                crate::app::on_tab_load_ended(&id);
            }
        }
    }

    impl VeloxWebDelegate {
        // WebKit's macOS SPI supplies the normal page menu before showing it.
        #[unsafe(method(_webView:getContextMenuFromProposedMenu:forElement:userInfo:completionHandler:))]
        fn page_context_menu(
            &self,
            view: &WKWebView,
            menu: &objc2_app_kit::NSMenu,
            _element: &objc2::runtime::AnyObject,
            _info: Option<&objc2::runtime::AnyObject>,
            completion: &block2::DynBlock<dyn Fn(*mut objc2_app_kit::NSMenu)>,
        ) {
            let tab_id = self.ivars().tab_id.borrow();
            if !self.ivars().is_popup && crate::app::page_can_handoff(&tab_id, view) {
                let item = unsafe {
                    objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
                        self.mtm().alloc(), &NSString::from_str("Send to agent…"),
                        Some(objc2::sel!(veloxSendPageToAgent:)), &NSString::from_str(""),
                    )
                };
                unsafe { item.setTarget(Some(self)) };
                item.setImage(crate::icons::icon("send", 17.0).as_deref());
                menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(self.mtm()));
                menu.addItem(&item);
            }
            completion.call((std::ptr::from_ref(menu).cast_mut(),));
        }

        #[unsafe(method(veloxSendPageToAgent:))]
        fn send_page_to_agent(&self, _sender: Option<&objc2_app_kit::NSMenuItem>) {
            crate::app::open_page_handoff(&self.ivars().tab_id.borrow());
        }
    }

    unsafe impl WKUIDelegate for VeloxWebDelegate {
        /// First-class OAuth popup support!
        /// Preserves WebKit's exact `configuration` (sharing cookies, session, and `window.opener`
        /// for `postMessage` OAuth flows with Google, GitHub, Apple, X, Discord, Auth0, etc.).
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_popup_webview(
            &self,
            _web_view: &WKWebView,
            configuration: &WKWebViewConfiguration,
            navigation_action: &WKNavigationAction,
            window_features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            let (url, width, height) = unsafe {
                let url = navigation_action
                    .request()
                    .URL()
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "about:blank".to_string());

                let width = window_features
                    .width()
                    .map(|n| n.doubleValue())
                    .filter(|&w| (240.0..=1600.0).contains(&w))
                    .unwrap_or(520.0);
                let height = window_features
                    .height()
                    .map(|n| n.doubleValue())
                    .filter(|&h| (240.0..=1200.0).contains(&h))
                    .unwrap_or(680.0);
                (url, width, height)
            };

            // WebKit's supplied configuration carries the opener relationship. Keep
            // that configuration and use the tab's content controller for popups.
            if let Some(content) = self.popup_content() {
                unsafe { configuration.setUserContentController(content) };
            }
            crate::app::open_oauth_popup(configuration, &url, width, height)
        }

        /// Camera / microphone for calls (Meet, Zoom, Teams, Discord…): ask once per site.
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn media_permission(
            &self,
            _web_view: &WKWebView,
            origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            kind: WKMediaCaptureType,
            decision_handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            let host = unsafe { origin.host() }.to_string();
            let what = match kind {
                WKMediaCaptureType::Camera => "camera",
                WKMediaCaptureType::Microphone => "microphone",
                _ => "camera and microphone",
            };
            crate::app::request_permission(host, what.to_string(), decision_handler.copy());
        }

        /// <input type="file"> uploads
        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_panel(
            &self,
            web_view: &WKWebView,
            parameters: &WKOpenPanelParameters,
            frame: &WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn(*mut objc2_foundation::NSArray<NSURL>)>,
        ) {
            if !self.ivars().is_popup && crate::app::agent_control::complete_agent_upload(
                &self.ivars().tab_id.borrow(), web_view, self.document_generation(),
                unsafe { frame.isMainFrame() }, completion_handler,
            ) {
                return;
            }
            let multiple = unsafe { parameters.allowsMultipleSelection() };
            let dirs = unsafe { parameters.allowsDirectories() };
            crate::app::run_open_panel(multiple, dirs, completion_handler.copy());
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn js_alert(&self, _web_view: &WKWebView, message: &NSString, frame: &WKFrameInfo, completion_handler: &block2::DynBlock<dyn Fn()>) {
            let host = frame_host(frame);
            crate::app::js_dialog(host, message.to_string(), None, crate::app::JsDialogReply::Alert(completion_handler.copy()));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn js_confirm(&self, _web_view: &WKWebView, message: &NSString, frame: &WKFrameInfo, completion_handler: &block2::DynBlock<dyn Fn(objc2::runtime::Bool)>) {
            let host = frame_host(frame);
            crate::app::js_dialog(host, message.to_string(), None, crate::app::JsDialogReply::Confirm(completion_handler.copy()));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn js_prompt(&self, _web_view: &WKWebView, prompt: &NSString, default_text: Option<&NSString>, frame: &WKFrameInfo, completion_handler: &block2::DynBlock<dyn Fn(*mut NSString)>) {
            let host = frame_host(frame);
            crate::app::js_dialog(
                host,
                prompt.to_string(),
                Some(default_text.map(|d| d.to_string()).unwrap_or_default()),
                crate::app::JsDialogReply::Prompt(completion_handler.copy()),
            );
        }

        #[unsafe(method(webViewDidClose:))]
        fn webview_did_close(&self, _web_view: &WKWebView) {
            let id = self.ivars().tab_id.borrow().clone();
            if self.ivars().is_popup {
                crate::app::close_popup_by_id(&id);
            }
        }
    }
);

fn frame_host(frame: &WKFrameInfo) -> String {
    unsafe { frame.securityOrigin().host() }.to_string()
}

fn next_document_generation() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl VeloxWebDelegate {
    fn advance_document_generation(&self) {
        self.ivars().document_generation.set(next_document_generation());
    }

    pub fn document_generation(&self) -> u64 {
        self.ivars().document_generation.get()
    }

    pub fn inspector_picker(&self) -> Option<&crate::inspector::FramePicker> {
        self.ivars().inspector_picker.get().map(|picker| &**picker)
    }

    pub fn popup_content(&self) -> Option<&WKUserContentController> {
        self.ivars().popup_content.get().map(|content| &**content)
    }

    pub fn main_frame_headers(&self, active_url: &str) -> Option<HeaderPresence> {
        self.ivars().main_frame_headers.borrow().as_ref()
            .filter(|(url, _)| url.split('#').next() == active_url.split('#').next())
            .map(|(_, headers)| headers.clone())
    }

    pub fn new(mtm: MainThreadMarker, tab_id: String, is_popup: bool) -> Retained<Self> {
        let this = mtm.alloc::<Self>();
        let this = this.set_ivars(WebDelegateIvars {
            tab_id: RefCell::new(tab_id),
            is_popup,
            pending_headers: RefCell::new(None),
            main_frame_headers: RefCell::new(None),
            document_generation: Cell::new(next_document_generation()),
            inspector_picker: OnceCell::new(),
            popup_content: OnceCell::new(),
        });
        unsafe { msg_send![super(this), init] }
    }
}

/// Builds a lightweight, privacy-tuned `WKWebView` with Focus Mods & optional tracker blocking.
pub fn build_tab_webview(
    mtm: MainThreadMarker,
    frame: CGRect,
    config: &VeloxConfig,
    delegate: &VeloxWebDelegate,
    content_rules: Option<&WKContentRuleList>,
    blocklist: Option<&WKContentRuleList>,
    data_store: Option<&WKWebsiteDataStore>,
) -> Retained<WKWebView> {
    unsafe {
        let wk_cfg = WKWebViewConfiguration::new(mtm);
        crate::settings_page::register(mtm, &wk_cfg);
        // Spaces each get their own persistent store (separate cookies & logins)
        let default_store = WKWebsiteDataStore::defaultDataStore(mtm);
        wk_cfg.setWebsiteDataStore(data_store.unwrap_or(&default_store));

        // Allow JS `window.open()` for OAuth popups initiated by user gestures
        let prefs = wk_cfg.preferences();
        prefs.setJavaScriptCanOpenWindowsAutomatically(true);
        // Real fullscreen for videos (YouTube, Netflix, our Cinema player)
        prefs.setElementFullscreenEnabled(true);

        let content = tab_content_controller(mtm, config, content_rules, blocklist);
        if !delegate.ivars().is_popup {
            // OAuth popups otherwise inherit the tab controller, including all-frame scripts.
            assert!(delegate.ivars().popup_content.set(
                tab_content_controller(mtm, config, content_rules, blocklist)
            ).is_ok());
            let picker = crate::inspector::FramePicker::install(mtm, &content);
            assert!(delegate.ivars().inspector_picker.set(picker).is_ok());
        }
        wk_cfg.setUserContentController(&content);
        // Stop media with sound from autoplaying (Safari default); silent autoplay stays allowed
        if config.appearance.block_autoplay {
            wk_cfg.setMediaTypesRequiringUserActionForPlayback(objc2_web_kit::WKAudiovisualMediaTypes::Audio);
        } else {
            wk_cfg.setMediaTypesRequiringUserActionForPlayback(objc2_web_kit::WKAudiovisualMediaTypes::None);
        }

        let wv = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &wk_cfg);
        if let Some(picker) = delegate.inspector_picker() {
            picker.attach(&wv);
        }
        wv.setCustomUserAgent(Some(&NSString::from_str(SAFARI_COMPAT_UA)));
        wv.setAllowsBackForwardNavigationGestures(true);
        wv.setAllowsMagnification(true);
        // Right-click → Inspect Element (Web Inspector)
        wv.setInspectable(true);
        wv.setPageZoom(config.appearance.default_zoom.clamp(0.5, 2.5));
        wv.setNavigationDelegate(Some(objc2::runtime::ProtocolObject::from_ref(delegate)));
        wv.setUIDelegate(Some(objc2::runtime::ProtocolObject::from_ref(delegate)));
        wv
    }
}

fn tab_content_controller(
    mtm: MainThreadMarker,
    config: &VeloxConfig,
    content_rules: Option<&WKContentRuleList>,
    blocklist: Option<&WKContentRuleList>,
) -> Retained<WKUserContentController> {
    unsafe {
        // Inject universal Focus Mods script at document start & end (zero flash of YouTube/X clutter)
        let ucc = WKUserContentController::new(mtm);
        let focus_script_src =
            build_universal_user_script(&config.focus_mods, &config.appearance.global_user_css);
        let script_start = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &NSString::from_str(&focus_script_src),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        );
        let script_end = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &NSString::from_str(&focus_script_src),
            WKUserScriptInjectionTime::AtDocumentEnd,
            true,
        );
        ucc.addUserScript(&script_start);
        ucc.addUserScript(&script_end);

        if config.memory.content_blocking_enabled && config.privacy.block_trackers {
            if let Some(rules) = content_rules {
                ucc.addContentRuleList(rules);
            }
            if let Some(rules) = blocklist {
                ucc.addContentRuleList(rules);
            }
        }
        crate::passwords::install(mtm, &ucc);
        if config.privacy.hide_cookie_banners {
            let cb = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &NSString::from_str(COOKIE_BANNER_JS),
                WKUserScriptInjectionTime::AtDocumentEnd,
                false,
            );
            ucc.addUserScript(&cb);
        }
        ucc
    }
}

/// WebKit persists compiled rule lists by identifier. Hash the exact rule bytes so
/// changing rules invalidates the cache, even when the file size stays the same.
fn rule_list_key(prefix: &str, json: &str) -> String {
    unsafe extern "C" {
        fn CC_SHA256(data: *const u8, len: u32, digest: *mut u8) -> *mut u8;
    }

    use std::fmt::Write as _;
    let mut digest = [0u8; 32];
    unsafe { CC_SHA256(json.as_ptr(), json.len().try_into().expect("rule list larger than 4 GiB"), digest.as_mut_ptr()) };
    let mut id = prefix.to_string();
    for byte in digest {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

fn cached_rule_list(
    mtm: MainThreadMarker,
    id: String,
    json: String,
    on_ready: impl Fn(Retained<WKContentRuleList>) + 'static,
) {
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else { return };
    let id = NSString::from_str(&id);
    let compile_id = id.clone();
    let compiler = store.clone();
    let on_ready = std::rc::Rc::new(on_ready);
    let lookup = RcBlock::new(move |list: *mut WKContentRuleList, _err: *mut NSError| {
        if let Some(list) = unsafe { Retained::retain(list) } {
            on_ready(list);
            return;
        }
        let on_ready = on_ready.clone();
        let compiled = RcBlock::new(move |list: *mut WKContentRuleList, _err: *mut NSError| {
            if let Some(list) = unsafe { Retained::retain(list) } {
                on_ready(list);
            }
        });
        unsafe {
            compiler.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&compile_id),
                Some(&NSString::from_str(&json)),
                Some(&compiled),
            );
        }
    });
    unsafe { store.lookUpContentRuleListForIdentifier_completionHandler(Some(&id), Some(&lookup)) };
}

pub fn compile_privacy_rules(
    mtm: MainThreadMarker,
    on_ready: impl Fn(Retained<WKContentRuleList>) + 'static,
) {
    let json = privacy_content_rules_json();
    let key = rule_list_key("velox-privacy-", &json);
    cached_rule_list(mtm, key, json, on_ready);
}

/// Evaluates arbitrary JavaScript inside a `WKWebView` and delivers a JSON-serialized string result.
pub fn eval_js_string(
    web_view: &WKWebView,
    script: &str,
    callback: impl Fn(Result<String, String>) + 'static,
) {
    let wrapped = format!(
        "(function(){{ try {{ const __r = (function(){{ return ({script}); }})(); return JSON.stringify(__r === undefined ? null : __r); }} catch(__e) {{ try {{ const __r2 = (function(){{ {script} }})(); return JSON.stringify(__r2 === undefined ? null : __r2); }} catch(__e2) {{ return JSON.stringify({{ __velox_error: String(__e2) }}); }} }} }})()"
    );
    let ns_script = NSString::from_str(&wrapped);
    let block = RcBlock::new(
        move |res_ptr: *mut objc2::runtime::AnyObject, err_ptr: *mut NSError| {
            if !err_ptr.is_null() {
                let err = unsafe { &*err_ptr };
                callback(Err(err.localizedDescription().to_string()));
                return;
            }
            if res_ptr.is_null() {
                callback(Ok("null".to_string()));
                return;
            }
            let desc: Retained<NSString> = unsafe { msg_send![res_ptr, description] };
            callback(Ok(desc.to_string()));
        },
    );
    unsafe {
        web_view.evaluateJavaScript_completionHandler(&ns_script, Some(&block));
    }
}

/// Evaluates fire-and-forget JS (e.g., live Focus Mod CSS injection).
pub fn run_js_void(web_view: &WKWebView, script: &str) {
    let ns_script = NSString::from_str(script);
    unsafe {
        web_view.evaluateJavaScript_completionHandler(&ns_script, None);
    }
}

/// Extracts readable page text + current text selection from a `WKWebView` for AI CLI context.
pub fn extract_page_context_js(
    web_view: &WKWebView,
    callback: impl Fn(velox_core::ai_cli::PageContext) + 'static,
) {
    let (url, title) = unsafe {
        let url = web_view
            .URL()
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let title = web_view.title().map(|s| s.to_string()).unwrap_or_default();
        (url, title)
    };
    let script = r#"({
      url: window.location.href || '',
      title: document.title || '',
      selection: (window.getSelection ? String(window.getSelection()) : '') || '',
      text: (document.body ? (document.body.innerText || '') : '').replace(/\s+/g, ' ').trim().slice(0, 14000)
    })"#;
    eval_js_string(web_view, script, move |res| {
        if let Ok(json_str) = res {
            if let Ok(ctx) = serde_json::from_str::<velox_core::ai_cli::PageContext>(&json_str) {
                callback(ctx);
                return;
            }
        }
        callback(velox_core::ai_cli::PageContext {
            url: url.clone(),
            title: title.clone(),
            text: String::new(),
            selection: String::new(),
        });
    });
}

/// Finds `blocklist.json` (EasyList + EasyPrivacy, see scripts/build_blocklist.py):
/// app bundle Resources, next to the binary, or the source tree during development.
fn blocklist_path() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    [
        dir.join("../Resources/blocklist.json"),
        dir.join("blocklist.json"),
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/blocklist.json")),
    ]
    .into_iter()
    .find(|p| p.exists())
}

/// Read and hash the source list on a worker; WebKit builds a compiled entry on a cache miss.
pub fn load_blocklist(on_ready: impl Fn(Retained<WKContentRuleList>) + Send + 'static) {
    std::thread::spawn(move || {
        let Some(path) = blocklist_path() else { return };
        let Ok(json) = std::fs::read_to_string(path) else { return };
        let key = rule_list_key("velox-blocklist-", &json);
        dispatch2::DispatchQueue::main().exec_async(move || {
            let mtm = MainThreadMarker::new().expect("main queue");
            cached_rule_list(mtm, key, json, on_ready);
        });
    });
}

/// Collects WebKit's own process identifiers. The pool lists include cached or detached
/// helpers; per-view SPI also covers systems without the global pool lists.
pub fn process_ids(views: impl IntoIterator<Item = Retained<WKWebView>>) -> std::collections::HashSet<i32> {
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSArray;
    let mut ids = std::collections::HashSet::new();
    if let Some(pool) = AnyClass::get(c"WKProcessPool") {
        for selector in [objc2::sel!(_networkingProcessInfo), objc2::sel!(_webContentProcessInfo)] {
            if unsafe { msg_send![pool, respondsToSelector: selector] } {
                let info: Option<Retained<NSArray<AnyObject>>> =
                    if selector == objc2::sel!(_networkingProcessInfo) {
                        unsafe { msg_send![pool, _networkingProcessInfo] }
                    } else {
                        unsafe { msg_send![pool, _webContentProcessInfo] }
                    };
                for process in info.iter().flat_map(|list| list.iter()) {
                    let pid: i32 = unsafe { msg_send![&*process, pid] };
                    ids.insert(pid);
                }
            }
        }
        if unsafe { msg_send![pool, respondsToSelector: objc2::sel!(_gpuProcessInfo)] } {
            let gpu: Option<Retained<AnyObject>> = unsafe { msg_send![pool, _gpuProcessInfo] };
            if let Some(gpu) = gpu {
                ids.insert(unsafe { msg_send![&*gpu, pid] });
            }
        }
    }
    for view in views {
        if let Some(pid) = web_process_id(&view) {
            ids.insert(pid);
        }
        let store = unsafe { view.configuration().websiteDataStore() };
        if unsafe { msg_send![&*store, respondsToSelector: objc2::sel!(_networkProcessExists)] }
            && unsafe { msg_send![&*store, _networkProcessExists] }
        {
            ids.insert(unsafe { msg_send![&*store, _networkProcessIdentifier] });
        }
        if unsafe { msg_send![&*view, respondsToSelector: objc2::sel!(_gpuProcessIdentifier)] } {
            ids.insert(unsafe { msg_send![&*view, _gpuProcessIdentifier] });
        }
    }
    ids.retain(|pid| *pid > 0);
    ids
}

/// Check WebKit's current audio state as well as the controller's polled media state.
pub fn is_playing_audio(view: &WKWebView) -> bool {
    unsafe {
        let available: bool = msg_send![view, respondsToSelector: objc2::sel!(_isPlayingAudio)];
        available && msg_send![view, _isPlayingAudio]
    }
}

pub fn web_process_id(view: &WKWebView) -> Option<i32> {
    if unsafe { msg_send![view, respondsToSelector: objc2::sel!(_webProcessIdentifier)] } {
        let pid: i32 = unsafe { msg_send![view, _webProcessIdentifier] };
        return (pid > 0).then_some(pid);
    }
    None
}
