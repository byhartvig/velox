//! Background fetches that need the user's own logins (YouTube subscriptions, X unread
//! counts) for the start page. One invisible WKWebView on the default data store loads a
//! tiny same-origin URL (robots.txt), runs a script that fetches the real data with the
//! session cookies, and hands the resulting string back. Jobs run one at a time.

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSView;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSString, NSURL, NSURLRequest};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};
use std::cell::RefCell;
use std::collections::VecDeque;

type Done = Box<dyn FnOnce(Option<String>)>;

struct Job {
    url: String,
    /// JS function expression; must eventually set `window.__vxRes` to a string
    start: String,
    done: Done,
}

struct Fetcher {
    web: Retained<WKWebView>,
    queue: VecDeque<Job>,
    current: Option<(Job, std::time::Instant)>,
}

thread_local! {
    static F: RefCell<Option<Fetcher>> = const { RefCell::new(None) };
}

/// Queues a fetch. `host` is any view in the window (the invisible web view is parked in it).
pub fn fetch(host: &NSView, url: &str, start_js: &str, done: impl FnOnce(Option<String>) + 'static) {
    let mtm = MainThreadMarker::new().expect("main thread");
    F.with(|f| {
        let mut f = f.borrow_mut();
        if f.is_none() {
            let cfg = unsafe { WKWebViewConfiguration::new(mtm) };
            let web = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(2.0, 2.0)), &cfg) };
            web.setAlphaValue(0.0);
            host.addSubview(&web);
            *f = Some(Fetcher { web, queue: VecDeque::new(), current: None });
        }
        if let Some(fx) = f.as_mut() {
            fx.queue.push_back(Job { url: url.to_string(), start: start_js.to_string(), done: Box::new(done) });
        }
    });
    pump();
}

/// Starts the next job if idle.
fn pump() {
    let started = F.with(|f| {
        let mut f = f.borrow_mut();
        let Some(fx) = f.as_mut() else { return false };
        if fx.current.is_some() {
            return false;
        }
        let Some(job) = fx.queue.pop_front() else { return false };
        if let Some(u) = NSURL::URLWithString(&NSString::from_str(&job.url)) {
            let _ = unsafe { fx.web.loadRequest(&NSURLRequest::requestWithURL(&u)) };
        }
        fx.current = Some((job, std::time::Instant::now()));
        true
    });
    if started {
        schedule_poll(700);
    }
}

fn schedule_poll(ms: u64) {
    let _ = dispatch2::DispatchQueue::main().after(
        dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(ms)).unwrap_or(dispatch2::DispatchTime::NOW),
        poll,
    );
}

fn finish(result: Option<String>) {
    let job = F.with(|f| f.borrow_mut().as_mut().and_then(|fx| fx.current.take()).map(|(j, _)| j));
    if let Some(j) = job {
        (j.done)(result);
    }
    pump();
}

fn poll() {
    let (web, start, timed_out) = match F.with(|f| {
        f.borrow().as_ref().and_then(|fx| fx.current.as_ref().map(|(j, t)| (fx.web.clone(), j.start.clone(), t.elapsed().as_secs() > 25)))
    }) {
        Some(x) => x,
        None => return,
    };
    if timed_out {
        finish(None);
        return;
    }
    let script = format!(
        "(() => {{ if (document.readyState !== 'complete' || location.href === 'about:blank') return '__wait'; \
           if (!window.__vxStarted) {{ window.__vxStarted = 1; try {{ ({start})(); }} catch (e) {{ window.__vxRes = ''; }} }} \
           return window.__vxRes === undefined ? '__wait' : String(window.__vxRes); }})()"
    );
    crate::webview::eval_js_string(&web, &script, move |res| {
        // eval_js_string JSON-encodes the value: a JSON string literal
        let val = res.ok().and_then(|raw| serde_json::from_str::<String>(&raw).ok());
        match val.as_deref() {
            Some("__wait") | None => schedule_poll(400),
            Some("") => finish(None),
            Some(v) => finish(Some(v.to_string())),
        }
    });
}

/// Latest videos from the user's YouTube subscriptions as a JSON array string.
pub const YT_SUBS_JS: &str = r#"function () {
  const txt = o => !o ? '' : (o.simpleText || o.content || (o.runs ? o.runs.map(r => r.text).join('') : ''));
  const parse = data => { const out = []; const seen = new Set();
    const walk = (n, d) => { if (!n || typeof n !== 'object' || d > 40 || out.length >= 18) return;
      if (Array.isArray(n)) { for (const x of n) walk(x, d + 1); return; }
      const v = n.videoRenderer || n.gridVideoRenderer;
      if (v && v.videoId && !seen.has(v.videoId)) { seen.add(v.videoId); out.push({ id: v.videoId, title: txt(v.title), ch: txt(v.ownerText || v.shortBylineText), when: txt(v.publishedTimeText), len: txt(v.lengthText) }); return; }
      const l = n.lockupViewModel;
      if (l && l.contentId && (l.contentType || '').includes('VIDEO') && !seen.has(l.contentId)) { seen.add(l.contentId);
        const md = l.metadata && l.metadata.lockupMetadataViewModel;
        const parts = ((md && md.metadata && md.metadata.contentMetadataViewModel && md.metadata.contentMetadataViewModel.metadataRows) || []).flatMap(r => (r.metadataParts || []).map(p => txt(p.text))).filter(Boolean);
        let len = ''; JSON.stringify(l.contentImage || {}).replace(/"text":"(\d{1,2}(?:[:.]\d{2}){1,2})"/, (_, t) => { len = t; return _; });
        out.push({ id: l.contentId, title: txt(md && md.title), ch: parts[0] || '', when: parts[parts.length - 1] || '', len }); return; }
      for (const k in n) walk(n[k], d + 1); };
    walk(data, 0); return out; };
  fetch('/feed/subscriptions', { credentials: 'include' }).then(r => r.text()).then(h => {
    const m = h.match(/var ytInitialData = (\{.*?\});<\/script>/s);
    window.__vxRes = m ? JSON.stringify(parse(JSON.parse(m[1]))) : '';
  }).catch(() => { window.__vxRes = ''; });
}"#;

/// X unread notifications / messages as `{"n":3,"dm":1}` (empty when signed out).
pub const X_BADGE_JS: &str = r#"function () {
  const ct0 = (document.cookie.match(/(?:^|; )ct0=([^;]+)/) || [])[1];
  if (!ct0) { window.__vxRes = JSON.stringify({signedOut:true}); return; }
  fetch('/i/api/2/badge_count/badge_count.json?supports_ntab_urt=1', { credentials: 'include', headers: {
    authorization: 'Bearer AAAAAAAAAAAAAAAAAAAAANRILgAAAAAAnNwIzUejRCOuH5E6I8xnZz4puTs%3D1Zv7ttfk8LF81IUq16cHjhLTvJu4FA33AGWWjCpTnA',
    'x-csrf-token': ct0, 'x-twitter-active-user': 'yes', 'x-twitter-auth-type': 'OAuth2Session' } })
    .then(r => r.ok ? r.json() : null)
    .then(j => {
      if (!j) { window.__vxRes = ''; return; }
      const count = v => Number.isSafeInteger(v) && v >= 0 ? v : null;
      const n = count(j.ntab_unread_count);
      const dm = count(j.chat_unread_count) ?? count(j.dm_unread_count);
      window.__vxRes = JSON.stringify({ n, dm, updated: Date.now() });
    })
    .catch(() => { window.__vxRes = ''; });
}"#;
