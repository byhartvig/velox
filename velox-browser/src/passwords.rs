//! Passwords in the macOS Keychain + page bridge (WKScriptMessageHandler).
//!
//! - A small injected script reports login forms, form submits (username + password) and link
//!   hovers (for DNS prefetch) to the app as JSON strings.
//! - Credentials are stored as Keychain generic passwords (service "Velox · <host>").
//! - Filling never happens silently: the user confirms with "Fill" first, which protects
//!   against invisible-form credential harvesting.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKUserContentController};
use security_framework::item::{ItemClass, ItemSearchOptions, Limit, SearchResult};
use security_framework::passwords::{get_generic_password, set_generic_password};
use std::cell::RefCell;

pub const HANDLER_NAME: &str = "veloxBridge";

pub const BRIDGE_JS: &str = r#"(() => {
  if (window.__veloxBridge) return; window.__veloxBridge = 1;
  const post = m => { try { webkit.messageHandlers.veloxBridge.postMessage(JSON.stringify(m)); } catch (e) {} };
  const visible = el => !!(el && (el.offsetWidth || el.offsetHeight || el.getClientRects().length));
  const pwField = () => [...document.querySelectorAll('input[type=password]')].find(visible);
  const userField = pw => {
    const scope = pw.form || document;
    const c = [...scope.querySelectorAll('input[autocomplete~=username],input[type=email],input[type=text],input[type=tel],input:not([type])')]
      .filter(visible).filter(i => i.compareDocumentPosition(pw) & Node.DOCUMENT_POSITION_FOLLOWING);
    return c[c.length - 1] || null;
  };
  let lastSent = '';
  const capture = () => {
    const pw = pwField(); if (!pw || !pw.value) return;
    const u = userField(pw); const user = u ? u.value.trim() : '';
    const key = user + '\u0000' + pw.value; if (key === lastSent) return; lastSent = key;
    post({ kind: 'submit', user, pass: pw.value });
  };
  document.addEventListener('submit', capture, true);
  document.addEventListener('click', e => { if (e.target.closest && e.target.closest('button,input[type=submit],[role=button]') && pwField()) setTimeout(capture, 0); }, true);
  document.addEventListener('keydown', e => { if (e.key === 'Enter' && e.target && e.target.type === 'password') capture(); }, true);
  let announced = false;
  const announce = () => { if (!announced && pwField()) { announced = true; post({ kind: 'login-form' }); } };
  announce();
  new MutationObserver(announce).observe(document.documentElement, { childList: true, subtree: true });
  window.__veloxFill = (u, p) => {
    const pw = pwField(); if (!pw) return false;
    const set = (el, v) => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
      setter.call(el, v); el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true }));
    };
    const uf = userField(pw); if (uf && u) set(uf, u); set(pw, p); pw.focus(); return true;
  };
  // Video speed keys on any site: [ slower, ] faster, \ normal (not while typing)
  document.addEventListener('keydown', e => {
    const t = e.target; if (e.metaKey || e.ctrlKey || e.altKey || (t && (t.isContentEditable || /input|textarea|select/i.test(t.tagName)))) return;
    if (!['[', ']', '\\'].includes(e.key)) return;
    const v = [...document.querySelectorAll('video')].find(x => !x.paused) || document.querySelector('video'); if (!v) return;
    v.playbackRate = e.key === '\\' ? 1 : Math.min(4, Math.max(0.25, Math.round((v.playbackRate + (e.key === ']' ? 0.25 : -0.25)) * 100) / 100));
    let pill = document.getElementById('velox-speed');
    if (!pill) { pill = document.createElement('div'); pill.id = 'velox-speed';
      pill.style.cssText = 'position:fixed;top:16px;left:50%;transform:translateX(-50%);z-index:2147483647;padding:6px 12px;border-radius:999px;background:rgba(17,17,19,.78);color:#fff;font:500 13px -apple-system,system-ui;backdrop-filter:blur(12px);transition:opacity .3s';
      document.documentElement.appendChild(pill); }
    pill.textContent = v.playbackRate + '×'; pill.style.opacity = '1';
    clearTimeout(window.__veloxSpeedT); window.__veloxSpeedT = setTimeout(() => pill.style.opacity = '0', 900);
    e.preventDefault(); e.stopPropagation();
  }, true);
  // Hover → DNS prefetch (throttled, hosts only)
  let lastHost = '';
  document.addEventListener('mouseover', e => {
    const a = e.target.closest && e.target.closest('a[href]'); if (!a) return;
    try { const h = new URL(a.href, location.href).hostname; if (h && h !== lastHost && h !== location.hostname) { lastHost = h; post({ kind: 'hover', host: h }); } } catch (e) {}
  }, { passive: true, capture: true });
})();"#;

fn service(host: &str) -> String {
    format!("Velox · {}", host.trim_start_matches("www."))
}

pub fn save(host: &str, user: &str, pass: &str) -> bool {
    set_generic_password(&service(host), user, pass.as_bytes()).is_ok()
}

pub fn get(host: &str, user: &str) -> Option<String> {
    get_generic_password(&service(host), user).ok().and_then(|b| String::from_utf8(b).ok())
}

/// Saved account names for a site (no passwords are read here).
pub fn accounts(host: &str) -> Vec<String> {
    let Ok(results) = ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(&service(host))
        .load_attributes(true)
        .limit(Limit::All)
        .search()
    else {
        return Vec::new();
    };
    results
        .into_iter()
        .filter_map(|r| match r {
            SearchResult::Dict(_) => r.simplify_dict().and_then(|d| d.get("acct").cloned()),
            _ => None,
        })
        .collect()
}

thread_local! {
    static HANDLER: RefCell<Option<Retained<VeloxBridgeHandler>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxBridgeHandler"]
    pub struct VeloxBridgeHandler;

    unsafe impl NSObjectProtocol for VeloxBridgeHandler {}

    unsafe impl WKScriptMessageHandler for VeloxBridgeHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _ucc: &WKUserContentController, message: &WKScriptMessage) {
            unsafe {
                if !message.frameInfo().isMainFrame() {
                    return;
                }
                let body = message.body();
                let is_string: bool = msg_send![&*body, isKindOfClass: objc2::class!(NSString)];
                if !is_string {
                    return;
                }
                let s: &NSString = &*(Retained::as_ptr(&body) as *const NSString);
                let json = s.to_string();
                let origin = message.frameInfo().securityOrigin();
                let host = origin.host().to_string();
                if origin.protocol().to_string() == "velox" {
                    // Only our own velox://settings page can reach the settings bridge
                    if let Some(wv) = message.webView() {
                        match host.as_str() {
                            "settings" => crate::app::on_settings_message(&wv, &json),
                            "later" | "start" => crate::app::on_page_message(&wv, &host, &json),
                            "workspace" => crate::app::on_workspace_message(&wv, &json),
                            _ => {}
                        }
                    }
                    return;
                }
                let secure = origin.protocol().to_string() == "https";
                let Some(wv) = message.webView() else { return };
                crate::app::on_bridge_message(&wv, &host, secure, &json);
            }
        }
    }
);

/// Registers the bridge (script + message handler) on a content controller.
pub fn install(mtm: MainThreadMarker, ucc: &WKUserContentController) {
    let handler = HANDLER.with(|h| {
        h.borrow_mut()
            .get_or_insert_with(|| unsafe { msg_send![VeloxBridgeHandler::alloc(mtm), init] })
            .clone()
    });
    unsafe {
        ucc.addScriptMessageHandler_name(ProtocolObject::from_ref(&*handler), &NSString::from_str(HANDLER_NAME));
        let script = objc2_web_kit::WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            objc2_web_kit::WKUserScript::alloc(mtm),
            &NSString::from_str(BRIDGE_JS),
            objc2_web_kit::WKUserScriptInjectionTime::AtDocumentEnd,
            true,
        );
        ucc.addUserScript(&script);
    }
}

/// Resolves a host on a background thread so the system DNS cache is warm before the click.
pub fn dns_prefetch(host: String) {
    thread_local! {
        static SEEN: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new());
    }
    let fresh = SEEN.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() > 500 {
            s.clear();
        }
        s.insert(host.clone())
    });
    if !fresh || host.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        use std::net::ToSocketAddrs;
        let _ = (host.as_str(), 443).to_socket_addrs();
    });
}
