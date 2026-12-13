//! Append a receipt to the authenticated T3 thread selected by the user.

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSString};
use objc2_web_kit::{WKContentWorld, WKWebView};
use std::cell::OnceCell;
use velox_core::t3::{ThreadLink, loopback_origin};

const MAX_RECEIPT_BYTES: usize = 10_000;

thread_local! {
    // Keep the isolated JavaScript world alive between bind, append, and clear.
    static DRAFT_WORLD: OnceCell<Retained<WKContentWorld>> = const { OnceCell::new() };
}

const STAGE_DRAFT: &str = r#"
let state = globalThis.veloxReviewDraft;
if (operation === 'clear') {
    if (state?.binding?.key === key) state.binding = null;
    return 'cleared';
}

const atDestination = () => location.href === expectedURL && document.URL === expectedURL;
if (!atDestination()) return 'destinationChanged';
if (Date.now() >= expiresAt) return 'unavailable';
if (operation === 'bind') {
    if (document.readyState !== 'complete' || !document.documentElement) return 'destinationChanged';
    if (state?.document !== document) {
        state = { document, binding: null };
        globalThis.veloxReviewDraft = state;
        const boundDocument = state;
        window.addEventListener('pagehide', () => { boundDocument.binding = null; });
    }
    state.binding = { key, url: expectedURL, root: document.documentElement };
    return 'bound';
}

const matchesDestination = () =>
    state?.binding?.key === key && state.binding.url === expectedURL &&
    state.document === document && state.binding.root === document.documentElement &&
    atDestination();
if (!matchesDestination()) return 'destinationChanged';

function isVisible(target) {
    if (target.getClientRects().length === 0) return false;
    const rect = target.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0 || rect.right <= 0 || rect.bottom <= 0 ||
        rect.left >= window.innerWidth || rect.top >= window.innerHeight) return false;
    if (getComputedStyle(target).visibility !== 'visible') return false;
    for (let element = target; element; element = element.parentElement) {
        const style = getComputedStyle(element);
        if (style.opacity === '0' || style.contentVisibility === 'hidden') return false;
    }
    return true;
}

const editors = Array.from(document.querySelectorAll(
    '[data-testid="composer-editor"][contenteditable="true"]'
)).filter((editor) => editor.isContentEditable && isVisible(editor));
if (editors.length === 0) {
    const prompts = Array.from(document.querySelectorAll(
        'button[type="button"][data-chat-composer-transition-prompt="true"]'
    )).filter((button) => !button.matches(':disabled') && isVisible(button));
    if (prompts.length === 1) {
        if (!matchesDestination()) return 'destinationChanged';
        if (Date.now() >= expiresAt) return 'unavailable';
        prompts[0].click();
    }
    return 'waiting';
}
if (editors.length !== 1) return 'unavailable';

const editor = editors[0];
const normalize = (text) => text.replace(/\r\n?/g, '\n').replace(/\u00a0/g, ' ');

// WebKit inserts paragraph or div siblings for newlines. innerText adds extra
// line breaks around paragraphs and their placeholder <br> elements.
function draftText() {
    const lines = [];
    let inline = null;
    for (const node of editor.childNodes) {
        if (node.nodeType === Node.ELEMENT_NODE && node.matches('p, div')) {
            if (inline !== null) lines.push(inline);
            lines.push(node.textContent === '' && node.querySelectorAll('br').length === 1
                ? '' : node.innerText);
            inline = null;
        } else {
            const text = node.nodeName === 'BR'
                ? (node.matches('.ProseMirror-trailingBreak') || editor.childNodes.length === 1
                    ? '' : '\n')
                : (node.innerText ?? node.textContent);
            inline = (inline ?? '') + text;
        }
    }
    if (inline !== null) lines.push(inline);
    return normalize(lines.join('\n'));
}

function attach(result) {
    if (!png) return result;
    if (!matchesDestination() || Date.now() >= expiresAt || !editor.isConnected) return 'destinationChanged';
    try {
        const bytes = Uint8Array.from(atob(png), ch => ch.charCodeAt(0));
        const transfer = new DataTransfer();
        transfer.items.add(new File([bytes], 'velox-element.png', {type:'image/png'}));
        const paste = new ClipboardEvent('paste', {clipboardData:transfer, bubbles:true, cancelable:true});
        if (paste.clipboardData?.files.length !== 1) return 'imageRejected';
        return editor.dispatchEvent(paste) ? 'imageRejected' : result;
    } catch { return 'imageRejected'; }
}
const before = draftText();
const normalizedReceipt = normalize(receipt);
const separator = '\n\n';
if ((separator + before + separator).includes(separator + normalizedReceipt + separator)) {
    return attach('alreadyPresent');
}

const selection = document.getSelection();
if (!selection) return 'unavailable';
const range = document.createRange();
const emptyParagraph = !before && editor.childNodes.length === 1 &&
    editor.firstElementChild?.matches('p, div') ? editor.firstElementChild : null;
range.selectNodeContents(emptyParagraph ?? editor);
range.collapse(emptyParagraph !== null);
selection.removeAllRanges();
selection.addRange(range);
if (selection.rangeCount !== 1 || !selection.isCollapsed || !editor.isConnected ||
    !editor.isContentEditable || !editor.contains(selection.anchorNode) ||
    draftText() !== before) return 'unavailable';

const prefix = before ? separator : '';
if (!matchesDestination()) return 'destinationChanged';
if (Date.now() >= expiresAt) return 'unavailable';
document.execCommand('insertText', false, prefix + receipt);
if (!matchesDestination()) return 'destinationChanged';
return editor.isConnected && draftText() === before + prefix + normalizedReceipt
    ? attach('inserted')
    : 'unavailable';
"#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DraftResult {
    Bound,
    Inserted,
    AlreadyPresent,
    ImageRejected,
    /// The composer is missing or hidden. The caller may retry for the same thread.
    Waiting,
    DestinationChanged,
    Unavailable,
}

/// Bind the share to the currently loaded document before dispatching any draft write.
pub fn stage(
    view: &WKWebView,
    mtm: MainThreadMarker,
    key: uuid::Uuid,
    url: &url::Url,
    expires_at: i64,
    receipt: Option<&str>,
    png: Option<&str>,
    callback: impl Fn(DraftResult) + 'static,
) {
    let origin = url.origin().ascii_serialization();
    if loopback_origin(&origin).is_none()
        || ThreadLink::parse(url.as_str(), &[origin]).is_none()
        || receipt.is_some_and(|text| {
            text.len() > MAX_RECEIPT_BYTES || text.trim().is_empty() || text.contains('\0')
        })
    {
        callback(DraftResult::Unavailable);
        return;
    }

    let (operation, receipt) = match receipt {
        Some(text) => ("append", text),
        None => ("bind", ""),
    };
    evaluate(
        view,
        mtm,
        key,
        operation,
        url.as_str(),
        expires_at,
        receipt,
        png.unwrap_or_default(),
        Some(callback),
    );
}

/// Retire the isolated-world binding without reloading the pane or touching its draft.
pub fn clear(view: &WKWebView, mtm: MainThreadMarker, key: uuid::Uuid) {
    evaluate(view, mtm, key, "clear", "", 0, "", "", None::<fn(DraftResult)>);
}

fn evaluate(
    view: &WKWebView,
    mtm: MainThreadMarker,
    key: uuid::Uuid,
    operation: &str,
    url: &str,
    expires_at: i64,
    receipt: &str,
    png: &str,
    callback: Option<impl Fn(DraftResult) + 'static>,
) {
    let operation = NSString::from_str(operation);
    let key = NSString::from_str(&key.to_string());
    let url = NSString::from_str(url);
    let expires_at = NSNumber::new_i64(expires_at);
    let receipt = NSString::from_str(receipt);
    let png = NSString::from_str(png);
    let arguments = NSDictionary::from_slices(
        &[
            &*NSString::from_str("operation"),
            &*NSString::from_str("key"),
            &*NSString::from_str("expectedURL"),
            &*NSString::from_str("expiresAt"),
            &*NSString::from_str("receipt"),
            &*NSString::from_str("png"),
        ],
        &[&***operation, &***key, &***url, &***expires_at, &***receipt, &***png],
    );
    let completion = callback.map(|callback| {
        RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            let value = unsafe { result.as_ref() }
                .filter(|_| error.is_null())
                .and_then(|object| object.downcast_ref::<NSString>())
                .map(ToString::to_string);
            callback(match value.as_deref() {
                Some("bound") => DraftResult::Bound,
                Some("imageRejected") => DraftResult::ImageRejected,
                Some("inserted") => DraftResult::Inserted,
                Some("alreadyPresent") => DraftResult::AlreadyPresent,
                Some("waiting") => DraftResult::Waiting,
                Some("destinationChanged") => DraftResult::DestinationChanged,
                _ => DraftResult::Unavailable,
            });
        })
    });

    unsafe {
        let world = DRAFT_WORLD.with(|world| {
            world
                .get_or_init(|| {
                    WKContentWorld::worldWithName(&NSString::from_str("Velox T3 Review Draft"), mtm)
                })
                .clone()
        });
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(STAGE_DRAFT),
            Some(&arguments),
            None,
            &world,
            completion.as_deref(),
        );
    }
}
