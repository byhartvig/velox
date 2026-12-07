use super::{Capture, MAX_CAPTURE_BYTES};
use block2::{DynBlock, RcBlock};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString, NSTimer};
use objc2_web_kit::{
    WKContentWorld, WKFrameInfo, WKScriptMessage, WKScriptMessageHandler, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView,
};
use serde::Deserialize;
use std::cell::{OnceCell, RefCell};
use std::collections::VecDeque;
use std::ptr::NonNull;

const SCRIPT: &str = include_str!("../assets/inspector_picker.js");
const DEVTOOLS: &str = include_str!("../assets/inspector_devtools.js");
const HANDLER: &str = "veloxInspectorFrame";
const MAX_CHILD_FRAMES: usize = 128;
const PICK_TIMEOUT_SECONDS: f64 = 60.0;

#[derive(Clone)]
struct FrameDocument {
    token: String,
    frame: Retained<WKFrameInfo>,
    main: bool,
}

#[derive(Default)]
struct PickerState {
    main: Option<FrameDocument>,
    children: VecDeque<FrameDocument>,
    latest_session: u32,
    active: Option<ActivePick>,
}

impl PickerState {
    fn documents(&self) -> impl Iterator<Item = &FrameDocument> {
        self.main.iter().chain(&self.children)
    }

    fn remove(&mut self, token: &str) {
        if self.main.as_ref().is_some_and(|doc| doc.token == token) {
            self.main = None;
        }
        self.children.retain(|doc| doc.token != token);
    }
}

struct ActivePick {
    session: u32,
    reading: bool,
    timer: Retained<NSTimer>,
    callback: Box<dyn FnOnce(Option<Capture>)>,
}

#[derive(Deserialize)]
struct FrameMessage {
    document: String,
    #[serde(flatten)]
    action: FrameAction,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum FrameAction {
    Register,
    Unregister,
    Candidate { session: u32 },
    Cancel { session: u32 },
}

#[derive(Default)]
pub struct FramePickerIvars {
    view: OnceCell<Weak<WKWebView>>,
    state: RefCell<PickerState>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeloxInspectorFramePicker"]
    #[ivars = FramePickerIvars]
    pub struct FramePicker;

    unsafe impl NSObjectProtocol for FramePicker {}

    unsafe impl WKScriptMessageHandler for FramePicker {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let Some(view) = self.view() else { return };
            let (body, frame, main) = unsafe {
                if !message
                    .webView()
                    .is_some_and(|source| std::ptr::eq(&*source, &*view))
                {
                    return;
                }
                let body = message.body();
                let frame = message.frameInfo();
                let main = frame.isMainFrame();
                (body, frame, main)
            };
            let Some(body) = body
                .downcast_ref::<NSString>()
                .filter(|body| body.length() <= 128)
            else {
                return;
            };
            let Ok(message) = serde_json::from_str::<FrameMessage>(&body.to_string()) else {
                return;
            };
            let token = message.document;
            // Document tokens also appear in fixed-format evaluation commands.
            if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
                return;
            }

            match message.action {
                FrameAction::Register => self.register(&view, FrameDocument { token, frame, main }),
                FrameAction::Unregister => self.ivars().state.borrow_mut().remove(&token),
                FrameAction::Candidate { session } => self.read_candidate(&view, &token, session),
                FrameAction::Cancel { session } => {
                    let valid = {
                        let state = self.ivars().state.borrow();
                        state
                            .active
                            .as_ref()
                            .is_some_and(|pick| pick.session == session)
                            && state.documents().any(|doc| doc.token == token)
                    };
                    if valid {
                        self.complete(session, None);
                    }
                }
            }
        }
    }
);

impl FramePicker {
    pub fn install(mtm: MainThreadMarker, content: &WKUserContentController) -> Retained<Self> {
        let picker: Retained<Self> = unsafe {
            let this = mtm.alloc::<Self>().set_ivars(FramePickerIvars::default());
            msg_send![super(this), init]
        };
        let world = Self::world(mtm);
        unsafe {
            content.addScriptMessageHandler_contentWorld_name(
                ProtocolObject::from_ref(&*picker),
                &world,
                &NSString::from_str(HANDLER),
            );
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                WKUserScript::alloc(mtm),
                &NSString::from_str(SCRIPT),
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
                &world,
            );
            content.addUserScript(&script);
            // DevTools agent: same isolated world, main frame only.
            let devtools =
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(DEVTOOLS),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    true,
                    &world,
                );
            content.addUserScript(&devtools);
        }
        picker
    }

    pub fn attach(&self, view: &WKWebView) {
        assert!(self.ivars().view.set(Weak::new(view)).is_ok());
    }

    fn view(&self) -> Option<Retained<WKWebView>> {
        self.ivars().view.get()?.load()
    }

    fn world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
        unsafe { WKContentWorld::worldWithName(&NSString::from_str("Velox Inspector Picker"), mtm) }
    }

    pub fn pick(&self, callback: impl FnOnce(Option<Capture>) + 'static) {
        let Some(view) = self.view() else { return };
        self.cancel();
        let mut state = self.ivars().state.borrow_mut();
        state.latest_session += 1;
        let session = state.latest_session;
        let weak = Weak::new(self);
        let timeout = RcBlock::new(move |_: NonNull<NSTimer>| {
            if let Some(picker) = weak.load() {
                picker.complete(session, None);
            }
        });
        // Created on the main run loop, which also invokes the block.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(
                PICK_TIMEOUT_SECONDS,
                false,
                &timeout,
            )
        };
        state.active = Some(ActivePick {
            session,
            reading: false,
            timer,
            callback: Box::new(callback),
        });
        let documents: Vec<_> = state.documents().cloned().collect();
        drop(state);
        for doc in documents {
            self.arm(&view, &doc, session);
        }
    }

    pub fn cancel(&self) {
        let active = self.ivars().state.borrow_mut().active.take();
        if let Some(pick) = active {
            self.disarm(&pick);
        }
    }

    pub fn clear_documents(&self) {
        self.cancel();
        let mut state = self.ivars().state.borrow_mut();
        state.main = None;
        state.children.clear();
    }

    fn register(&self, view: &WKWebView, doc: FrameDocument) {
        let (evicted, session) = {
            let mut state = self.ivars().state.borrow_mut();
            if state.documents().any(|known| known.token == doc.token) {
                return;
            }
            let evicted = if doc.main {
                state.main.replace(doc.clone())
            } else {
                let evicted = if state.children.len() == MAX_CHILD_FRAMES {
                    state.children.pop_front()
                } else {
                    None
                };
                state.children.push_back(doc.clone());
                evicted
            };
            (evicted, state.active.as_ref().map(|pick| pick.session))
        };
        if let Some(session) = session {
            if let Some(evicted) = evicted {
                self.command(view, &evicted, "cancel", session, None);
            }
            self.arm(view, &doc, session);
        }
    }

    fn arm(&self, view: &WKWebView, doc: &FrameDocument, session: u32) {
        let weak = Weak::new(self);
        let token = doc.token.clone();
        let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            if !result_string(result, error, 32).is_some_and(|value| value == token) {
                if let Some(picker) = weak.load() {
                    let mut state = picker.ivars().state.borrow_mut();
                    if state.latest_session == session {
                        state.remove(&token);
                    }
                }
            }
        });
        self.command(view, doc, "arm", session, Some(&block));
    }

    fn read_candidate(&self, view: &WKWebView, token: &str, session: u32) {
        let doc = {
            let mut state = self.ivars().state.borrow_mut();
            let Some(doc) = state.documents().find(|doc| doc.token == token).cloned() else {
                return;
            };
            let Some(pick) = state
                .active
                .as_mut()
                .filter(|pick| pick.session == session && !pick.reading)
            else {
                return;
            };
            pick.reading = true;
            doc
        };
        // Re-target the registered document and verify its token again before reading a
        // result. A frame surviving navigation can have the same WKFrameInfo identity.
        let weak = Weak::new(self);
        let token = doc.token.clone();
        let in_frame = !doc.main;
        let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            let Some(picker) = weak.load() else { return };
            let registered = {
                let mut state = picker.ivars().state.borrow_mut();
                let Some(pick) = state.active.as_mut().filter(|pick| pick.session == session)
                else {
                    return;
                };
                pick.reading = false;
                state.documents().any(|doc| doc.token == token)
            };
            if registered {
                let capture = result_string(result, error, MAX_CAPTURE_BYTES)
                    .and_then(|raw| Capture::from_picker(&raw));
                if let Some(mut capture) = capture {
                    capture.in_frame = in_frame;
                    picker.complete(session, Some(capture));
                }
            }
        });
        self.command(view, &doc, "take", session, Some(&block));
    }

    fn complete(&self, session: u32, capture: Option<Capture>) {
        let pick = {
            let mut state = self.ivars().state.borrow_mut();
            if !state
                .active
                .as_ref()
                .is_some_and(|pick| pick.session == session)
            {
                return;
            }
            state.active.take().expect("active picker session")
        };
        self.disarm(&pick);
        (pick.callback)(capture);
    }

    fn disarm(&self, pick: &ActivePick) {
        pick.timer.invalidate();
        if let Some(view) = self.view() {
            let documents: Vec<_> = self.ivars().state.borrow().documents().cloned().collect();
            for doc in documents {
                self.command(&view, &doc, "cancel", pick.session, None);
            }
        }
    }

    fn command(
        &self,
        view: &WKWebView,
        doc: &FrameDocument,
        command: &str,
        session: u32,
        completion: Option<&DynBlock<dyn Fn(*mut AnyObject, *mut NSError)>>,
    ) {
        let script = format!(
            "globalThis.veloxInspectorPicker?.('{command}', '{}', {session})",
            doc.token
        );
        unsafe {
            view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(&script),
                Some(&doc.frame),
                &Self::world(self.mtm()),
                completion,
            );
        }
    }
}

fn result_string(result: *mut AnyObject, error: *mut NSError, limit: usize) -> Option<String> {
    unsafe { result.as_ref() }
        .filter(|_| error.is_null())?
        .downcast_ref::<NSString>()
        .filter(|value| value.length() <= limit)
        .map(ToString::to_string)
        .filter(|value| value.len() <= limit)
}
