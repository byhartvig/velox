//! AI chat side panel. The chat itself is a tiny local HTML app inside a transparent
//! WKWebView (`assets/chat.html`) so it gets real text selection, markdown, code blocks,
//! an auto-growing composer and smooth scrolling. It talks to the controller through the
//! `veloxChat` script message handler; the controller drives it with `window.chat.*`.

use crate::theme::ThemePalette;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSColor, NSMenu, NSMenuItem, NSView};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSNumber, NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKWebView, WKWebViewConfiguration};
use std::cell::Cell;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use velox_core::ai_cli::DiscoveredAiCli;

pub const AI_DRAWER_WIDTH: CGFloat = 380.0;
const HANDLER_NAME: &str = "veloxChat";
/// How many earlier turns are replayed to the CLI so follow-up questions work.
const HISTORY_TURNS: usize = 8;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxChatHandler"]
    pub struct VeloxChatHandler;

    unsafe impl NSObjectProtocol for VeloxChatHandler {}

    unsafe impl WKScriptMessageHandler for VeloxChatHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _ucc: &WKUserContentController, message: &WKScriptMessage) {
            unsafe {
                let body = message.body();
                let is_string: bool = msg_send![&*body, isKindOfClass: objc2::class!(NSString)];
                if !is_string {
                    return;
                }
                let s: &NSString = &*(Retained::as_ptr(&body) as *const NSString);
                crate::app::on_chat_message(&s.to_string());
            }
        }
    }
);

#[derive(Clone)]
pub struct Turn {
    pub user: String,
    pub assistant: String,
}

pub struct AiDrawerView {
    pub root: Retained<NSView>,
    pub web: Retained<WKWebView>,
    pub model_menu: Retained<NSMenu>,
    _handler: Retained<VeloxChatHandler>,
    cli_idx: Cell<usize>,
    pub discovered_clis: Vec<DiscoveredAiCli>,
    pub last_extracted_css: Option<String>,
    pub context_on: bool,
    /// Ask across every tab in the space instead of just the current page
    pub all_tabs: bool,
    loaded: bool,
    ready: bool,
    pending_js: Vec<String>,
    /// Finished turns of the current conversation.
    pub history: Vec<Turn>,
    /// The request in flight / last sent: (prompt for the CLI, label shown in the bubble).
    pub last_request: Option<(String, String)>,
    pub busy: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    /// Bumped on "new chat" and stop so late results from an old run are dropped.
    pub generation: u64,
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn css_color(c: &NSColor) -> String {
    let (mut r, mut g, mut b, mut a): (CGFloat, CGFloat, CGFloat, CGFloat) = (0.0, 0.0, 0.0, 1.0);
    unsafe {
        let _: () = msg_send![c, getRed: &mut r, green: &mut g, blue: &mut b, alpha: &mut a];
    }
    format!("rgba({},{},{},{:.3})", (r * 255.0).round(), (g * 255.0).round(), (b * 255.0).round(), a)
}

impl AiDrawerView {
    pub fn new(
        mtm: MainThreadMarker,
        height: CGFloat,
        palette: &ThemePalette,
        include_page_text: bool,
    ) -> Self {
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(AI_DRAWER_WIDTH, height));
        let root = NSView::initWithFrame(NSView::alloc(mtm), frame);

        let handler: Retained<VeloxChatHandler> = unsafe { msg_send![VeloxChatHandler::alloc(mtm), init] };
        let web = unsafe {
            let cfg = WKWebViewConfiguration::new(mtm);
            cfg.userContentController()
                .addScriptMessageHandler_name(ProtocolObject::from_ref(&*handler), &NSString::from_str(HANDLER_NAME));
            let web = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &cfg);
            // Let the frosted window show through
            let no = NSNumber::new_bool(false);
            let _: () = msg_send![&*web, setValue: &*no, forKey: &*NSString::from_str("drawsBackground")];
            web.setAllowsMagnification(false);
            web
        };
        root.addSubview(&web);

        let mut view = Self {
            root,
            web,
            model_menu: NSMenu::new(mtm),
            _handler: handler,
            cli_idx: Cell::new(0),
            discovered_clis: Vec::new(),
            last_extracted_css: None,
            context_on: include_page_text,
            all_tabs: false,
            loaded: false,
            ready: false,
            pending_js: Vec::new(),
            history: Vec::new(),
            last_request: None,
            busy: false,
            cancel: None,
            generation: 0,
        };
        view.apply_theme(palette);
        view.sync_header();
        view
    }

    pub fn set_models(
        &mut self,
        mtm: MainThreadMarker,
        target: &objc2::runtime::AnyObject,
        clis: Vec<DiscoveredAiCli>,
        preferred_cli: &str,
    ) {
        self.model_menu.removeAllItems();
        for (i, cli) in clis.iter().enumerate() {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(&cli.name),
                    Some(sel!(onAiPickCli:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(i as isize);
            unsafe { item.setTarget(Some(target)) };
            self.model_menu.addItem(&item);
        }
        let selected = self.discovered_clis.get(self.cli_idx.get()).map(|cli| cli.id.as_str());
        let index = selected.and_then(|id| clis.iter().position(|cli| cli.id == id))
            .or_else(|| clis.iter().position(|cli| cli.id == preferred_cli))
            .unwrap_or(0);
        self.cli_idx.set(index);
        self.discovered_clis = clis;
        self.sync_header();
    }

    fn load_html(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let html = include_str!("../assets/chat.html").replace("__ICONS__", include_str!("../assets/chat_icons.json"));
        unsafe {
            let _ = self.web.loadHTMLString_baseURL(&NSString::from_str(&html), None);
        }
    }

    fn eval(&mut self, js: String) {
        if self.ready {
            crate::webview::run_js_void(&self.web, &js);
        } else {
            self.pending_js.push(js);
        }
    }

    /// The page finished loading its script; flush anything queued before that.
    pub fn on_ready(&mut self) {
        self.ready = true;
        for js in std::mem::take(&mut self.pending_js) {
            crate::webview::run_js_void(&self.web, &js);
        }
    }

    fn sync_header(&mut self) {
        let name = self
            .discovered_clis
            .get(self.cli_idx.get())
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "No assistant found".into());
        self.eval(format!("chat.model({})", js_str(&name)));
        self.sync_context();
    }

    fn context_mode(&self) -> &'static str {
        if !self.context_on {
            "off"
        } else if self.all_tabs {
            "tabs"
        } else {
            "page"
        }
    }

    fn sync_context(&mut self) {
        let m = self.context_mode();
        self.eval(format!("chat.context('{m}')"));
    }

    /// Jump straight to "All tabs" (from `> ask all my tabs`).
    pub fn set_scope_all_tabs(&mut self, on: bool) {
        self.all_tabs = on;
        if on {
            self.context_on = true;
        }
        self.sync_context();
        self.eval("chat.focus()".into());
    }

    pub fn layout(&self, height: CGFloat) {
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(AI_DRAWER_WIDTH, height));
        self.root.setFrame(frame);
        self.web.setFrame(frame);
    }

    pub fn apply_theme(&mut self, palette: &ThemePalette) {
        let dark = palette.is_dark;
        let vars = serde_json::json!({
            "--fg": css_color(&palette.text_primary),
            "--fg2": css_color(&palette.text_secondary),
            "--fg3": css_color(&palette.text_tertiary),
            "--accent": css_color(&palette.accent),
            "--accent-soft": css_color(&palette.accent_soft),
            "--muted": if dark { "rgba(255,255,255,.06)" } else { "rgba(0,0,0,.045)" },
            "--muted2": if dark { "rgba(255,255,255,.10)" } else { "rgba(0,0,0,.07)" },
            "--code": if dark { "rgba(255,255,255,.06)" } else { "rgba(0,0,0,.045)" },
            "--line": css_color(&palette.divider),
            "--on-accent": if dark { "#111113" } else { "#ffffff" },
        });
        self.eval(format!("chat.theme({vars})"));
    }

    pub fn focus(&mut self) {
        self.load_html();
        if let Some(win) = self.web.window() {
            win.makeFirstResponder(Some(&self.web));
        }
        self.eval("chat.focus()".into());
    }

    /// This page → All tabs → Off → This page
    pub fn toggle_context(&mut self, _palette: &ThemePalette) -> bool {
        match self.context_mode() {
            "page" => self.all_tabs = true,
            "tabs" => {
                self.all_tabs = false;
                self.context_on = false;
            }
            _ => self.context_on = true,
        }
        self.sync_context();
        self.context_on
    }

    pub fn pick_cli(&mut self, idx: usize, _palette: &ThemePalette) {
        if idx < self.discovered_clis.len() {
            self.cli_idx.set(idx);
            self.sync_header();
        }
    }

    pub fn selected_cli_id(&self) -> String {
        self.discovered_clis
            .get(self.cli_idx.get())
            .map(|c| c.id.clone())
            .unwrap_or_else(|| "claude".into())
    }

    pub fn selected_cli_name(&self) -> String {
        self.discovered_clis.get(self.cli_idx.get()).map(|c| c.name.clone()).unwrap_or_default()
    }

    /// Wraps a new question with the earlier turns so the CLI sees the conversation.
    pub fn compose_prompt(&self, prompt: &str) -> String {
        if self.history.is_empty() {
            return prompt.to_string();
        }
        let start = self.history.len().saturating_sub(HISTORY_TURNS);
        let mut s = String::from("This is a continuing conversation. Earlier turns:\n\n");
        for t in &self.history[start..] {
            let a: String = t.assistant.chars().take(4000).collect();
            s.push_str(&format!("User: {}\n\nAssistant: {}\n\n", t.user, a));
        }
        s.push_str(&format!("Now answer the user's new message:\n{prompt}"));
        s
    }

    /// Shows the user's bubble and the thinking indicator.
    pub fn set_busy(&mut self, label: &str) {
        self.busy = true;
        self.last_extracted_css = None;
        self.eval(format!("chat.user({})", js_str(label)));
        let name = self.selected_cli_name();
        self.eval(format!("chat.busy(true, {})", js_str(&name)));
    }

    /// Same as `set_busy` but without adding a new bubble (retry).
    pub fn set_busy_retry(&mut self) {
        self.busy = true;
        self.last_extracted_css = None;
        let name = self.selected_cli_name();
        self.eval(format!("chat.busy(true, {})", js_str(&name)));
    }

    pub fn set_response(&mut self, status: &str, text: &str, extracted_css: Option<String>, _height: CGFloat) {
        self.busy = false;
        self.cancel = None;
        self.eval("chat.busy(false)".into());
        let is_error = status == "CLI error";
        if is_error {
            self.eval(format!("chat.bot({}, {{note: true, error: true}})", js_str(text.trim())));
            return;
        }
        let has_css = extracted_css.is_some();
        self.last_extracted_css = extracted_css;
        if let Some((_, label)) = self.last_request.clone() {
            self.history.push(Turn { user: label, assistant: text.to_string() });
        }
        self.eval(format!("chat.bot({}, {{css: {has_css}}})", js_str(text.trim())));
    }

    /// A small grey line in the conversation (e.g. "Stopped").
    pub fn note(&mut self, text: &str) {
        self.busy = false;
        self.eval("chat.busy(false)".into());
        self.eval(format!("chat.bot({}, {{note: true}})", js_str(text)));
    }

    pub fn new_chat(&mut self) {
        self.generation += 1;
        if let Some(c) = self.cancel.take() {
            c.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        self.busy = false;
        self.history.clear();
        self.last_request = None;
        self.last_extracted_css = None;
        self.eval("chat.clear()".into());
        self.eval("chat.focus()".into());
    }

    pub fn mark_applied(&self, _host: &str) {
        // The chat flips its "Apply to this site" button to "Applied" itself.
    }
}
