//! macOS delivery for T3's actionable inbox entries.
use crate::t3_live::AgentStatus;
use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{MainThreadMarker, define_class, msg_send};
use objc2_foundation::{NSBundle, NSDictionary, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use std::cell::{OnceCell, RefCell};

#[derive(serde::Serialize, serde::Deserialize)]
struct Destination {
    origin: String,
    environment: String,
    thread: String,
    workspace: Option<String>,
    event: String,
}

enum Authorization {
    Unrequested,
    Requesting(Vec<Retained<UNNotificationRequest>>),
    Allowed,
    Denied,
}

thread_local! {
    static DELEGATE: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
    static AUTH: RefCell<Authorization> = const { RefCell::new(Authorization::Unrequested) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "VeloxAgentNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion
                .call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive_response(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &DynBlock<dyn Fn()>,
        ) {
            let action = response.actionIdentifier();
            if &*action == unsafe { UNNotificationDefaultActionIdentifier } {
                let info = response.notification().request().content().userInfo();
                let destination = info
                    .objectForKey(&NSString::from_str("veloxAgent"))
                    .and_then(|value| value.downcast::<NSString>().ok())
                    .and_then(|value| serde_json::from_str::<Destination>(&value.to_string()).ok());
                if let Some(dest) = destination {
                    DispatchQueue::main().exec_async(move || {
                        crate::app::on_agent_notification(
                            dest.origin,
                            dest.environment,
                            dest.thread,
                            dest.workspace,
                            dest.event,
                        );
                    });
                }
            }
            completion.call(());
        }
    }
);

pub fn install(_mtm: MainThreadMarker) {
    // The command-line binary has no registered notification bundle.
    if !NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some_and(|id| id.to_string() == "dev.velox.browser")
    {
        return;
    }
    DELEGATE.with(|slot| {
        slot.get_or_init(|| {
            use objc2::AnyThread;
            let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
            UNUserNotificationCenter::currentNotificationCenter()
                .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            delegate
        });
    });
}

pub fn notify(
    mtm: MainThreadMarker,
    origin: &str,
    environment: &str,
    thread: &str,
    workspace: Option<&str>,
    event: &str,
    title: &str,
    status: AgentStatus,
) {
    let body = match status {
        AgentStatus::NeedsYou => "Needs your input in T3",
        AgentStatus::ReadyForReview => "Ready for review in T3",
        _ => return,
    };
    install(mtm);
    if !DELEGATE.with(|slot| slot.get().is_some()) {
        return;
    }
    let destination = Destination {
        origin: origin.into(),
        environment: environment.into(),
        thread: thread.into(),
        workspace: workspace.map(str::to_owned),
        event: event.into(),
    };
    let Ok(data) = serde_json::to_string(&destination) else {
        return;
    };
    let key = NSString::from_str("veloxAgent");
    let value = NSString::from_str(&data);
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    let info = NSDictionary::from_slices(&[&*key], &[&***value]);
    // The Objective-C property accepts an untyped NSDictionary.
    unsafe { content.setUserInfo(&Retained::cast_unchecked::<NSDictionary>(info)) };
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&uuid::Uuid::new_v4().to_string()),
        &content,
        None,
    );
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let authorize = AUTH.with_borrow_mut(|state| match state {
        Authorization::Denied => false,
        Authorization::Allowed => {
            center.addNotificationRequest_withCompletionHandler(&request, None);
            false
        }
        Authorization::Requesting(queue) => {
            queue.push(request);
            false
        }
        Authorization::Unrequested => {
            *state = Authorization::Requesting(vec![request]);
            true
        }
    });
    if authorize {
        let reply = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
            let granted = granted.as_bool();
            DispatchQueue::main().exec_async(move || {
                let next = if granted {
                    Authorization::Allowed
                } else {
                    Authorization::Denied
                };
                let previous = AUTH.with_borrow_mut(|state| std::mem::replace(state, next));
                if let Authorization::Requesting(queue) = previous {
                    if !granted {
                        return;
                    }
                    let center = UNUserNotificationCenter::currentNotificationCenter();
                    for request in queue {
                        center.addNotificationRequest_withCompletionHandler(&request, None);
                    }
                }
            });
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert,
            &reply,
        );
    }
}
