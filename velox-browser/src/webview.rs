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
use std::ptr::NonNull;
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
        fn action_became_download(&self, _web_view: &WKWebView, _action: &WKNavigationAction, download: &WKDownload) {
            crate::downloads::track(MainThreadMarker::new().expect("main"), download);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_became_download(&self, _web_view: &WKWebView, _response: &WKNavigationResponse, download: &WKDownload) {
            crate::downloads::track(MainThreadMarker::new().expect("main"), download);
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
            _web_view: &WKWebView,
            parameters: &WKOpenPanelParameters,
            _frame: &WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn(*mut objc2_foundation::NSArray<NSURL>)>,
        ) {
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

impl VeloxWebDelegate {
    fn advance_document_generation(&self) {
        let generation = &self.ivars().document_generation;
        generation.set(generation.get().wrapping_add(1));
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
            document_generation: Cell::new(0),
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
        crate::page_comments::install(mtm, &ucc);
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

/// Compiles Velox's privacy/tracker blocking `WKContentRuleList` asynchronously once at startup.
pub fn compile_privacy_rules(
    mtm: MainThreadMarker,
    on_ready: impl Fn(Retained<WKContentRuleList>) + 'static,
) {
    unsafe {
        let Some(store) = WKContentRuleListStore::defaultStore(mtm) else {
            return;
        };
        let id = NSString::from_str("velox-privacy-trackers-v1");
        let json = NSString::from_str(&privacy_content_rules_json());
        let block = RcBlock::new(move |list_ptr: *mut WKContentRuleList, _err: *mut NSError| {
            if let Some(nn) = NonNull::new(list_ptr) {
                let retained = Retained::retain(nn.as_ptr());
                if let Some(r) = retained {
                    on_ready(r);
                }
            }
        });
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&id),
            Some(&json),
            Some(&block),
        );
    }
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

/// Ad & tracker blocklist as a native WebKit content-rule list. The compiled list is cached by
/// WebKit on disk, so only the very first launch (or a new list) pays the compile cost.
pub fn load_blocklist(mtm: MainThreadMarker, on_ready: impl Fn(Retained<WKContentRuleList>) + 'static) {
    let Some(path) = blocklist_path() else { return };
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let id = NSString::from_str(&format!("velox-blocklist-{size}"));
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else { return };
    let on_ready = std::rc::Rc::new(on_ready);
    let store2 = store.clone();
    let id2 = id.clone();
    let lookup = RcBlock::new(move |list_ptr: *mut WKContentRuleList, _err: *mut NSError| {
        if let Some(r) = NonNull::new(list_ptr).and_then(|nn| unsafe { Retained::retain(nn.as_ptr()) }) {
            on_ready(r);
            return;
        }
        // Not cached yet: compile from the JSON file (off the main thread inside WebKit)
        let Ok(json) = std::fs::read_to_string(&path) else { return };
        let ns_json = NSString::from_str(&json);
        let cb = on_ready.clone();
        let compiled = RcBlock::new(move |list_ptr: *mut WKContentRuleList, _err: *mut NSError| {
            if let Some(r) = NonNull::new(list_ptr).and_then(|nn| unsafe { Retained::retain(nn.as_ptr()) }) {
                cb(r);
            }
        });
        unsafe {
            store2.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&id2),
                Some(&ns_json),
                Some(&compiled),
            );
        }
    });
    unsafe { store.lookUpContentRuleListForIdentifier_completionHandler(Some(&id), Some(&lookup)) };
}
