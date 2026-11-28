use std::{
    fmt,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use block2::{DynBlock, RcBlock};
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{Bool, ProtocolObject},
    sel, AnyThread, DefinedClass, MainThreadMarker,
};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSBundle, NSDictionary, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use tauri::{AppHandle, Manager};
use tokio::sync::oneshot;

use crate::core::{CommandError, CommandResult};

const PERMISSION_TIMEOUT: Duration = Duration::from_secs(60);

static DELEGATE: OnceLock<Retained<NextMailNotificationDelegate>> = OnceLock::new();

#[derive(Debug)]
struct MacNotificationError;

impl fmt::Display for MacNotificationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("macOS user notification operation failed")
    }
}

impl std::error::Error for MacNotificationError {}

struct DelegateIvars {
    app: AppHandle,
}

define_class!(
    // SAFETY:
    // - `NSObject` has no subclassing requirements.
    // - `NextMailNotificationDelegate` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "NextMailUserNotificationCenterDelegate"]
    #[ivars = DelegateIvars]
    struct NextMailNotificationDelegate;

    unsafe impl NSObjectProtocol for NextMailNotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NextMailNotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present_notification(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion_handler: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let options = UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound;
            completion_handler.call((options,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive_notification_response(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion_handler: &DynBlock<dyn Fn()>,
        ) {
            let action_id = response.actionIdentifier().to_string();
            // SAFETY: `UNNotificationDefaultActionIdentifier` is an Apple framework string constant.
            let default_action_id = unsafe { UNNotificationDefaultActionIdentifier }.to_string();
            if super::is_default_macos_action(&action_id, &default_action_id) {
                let app = &self.ivars().app;
                crate::tray_runtime::show_main_window(app);
                let user_info = response.notification().request().content().userInfo();
                let key = NSString::from_str(super::TARGET_KEY);
                let token = user_info
                    .objectForKey(&key)
                    .and_then(|value| value.downcast_ref::<NSString>().map(ToString::to_string));
                if let Some(token) = token.as_deref() {
                    super::activate(app, token);
                }
            }
            completion_handler.call(());
        }
    }
);

impl NextMailNotificationDelegate {
    fn new(app: AppHandle) -> Retained<Self> {
        let this = Self::alloc().set_ivars(DelegateIvars { app });
        // SAFETY: Calling `NSObject`'s designated initializer `init`.
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) fn is_bundled_app() -> bool {
    let bundle = NSBundle::mainBundle();
    let bundle_id = bundle.bundleIdentifier().map(|id| id.to_string());
    let bundle_path = bundle.bundlePath().to_string();
    super::is_macos_app_bundle(bundle_id.as_deref(), &bundle_path)
}

pub(super) fn setup(app: &AppHandle) {
    let delegate = DELEGATE.get_or_init(|| NextMailNotificationDelegate::new(app.clone()));
    let delegate_ref: &NextMailNotificationDelegate = delegate;
    let protocol_delegate: &ProtocolObject<dyn UNUserNotificationCenterDelegate> =
        ProtocolObject::from_ref(delegate_ref);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.setDelegate(Some(protocol_delegate));
}

fn request_authorization() -> oneshot::Receiver<Result<bool, ()>> {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let (tx, rx) = oneshot::channel::<Result<bool, ()>>();
    let sender = Mutex::new(Some(tx));
    let block = RcBlock::new(move |granted: Bool, error: *mut NSError| {
        let result = if error.is_null() {
            Ok(granted.as_bool())
        } else {
            Err(())
        };
        if let Some(tx) = sender.lock().ok().and_then(|mut guard| guard.take()) {
            let _ = tx.send(result);
        }
    });
    let options = UNAuthorizationOptions::Alert
        | UNAuthorizationOptions::Sound
        | UNAuthorizationOptions::Badge;
    center.requestAuthorizationWithOptions_completionHandler(options, &block);
    rx
}

pub(super) async fn ensure_permission() -> CommandResult<()> {
    let rx = request_authorization();

    match tokio::time::timeout(PERMISSION_TIMEOUT, rx).await {
        Ok(Ok(Ok(true))) => Ok(()),
        Ok(Ok(Ok(false))) => Err(CommandError::new("notification.system_permission_denied")),
        Ok(Ok(Err(()))) => Err(crate::diagnostics::command_error(
            "notification.system_permission_failed",
            false,
            &MacNotificationError,
        )),
        Ok(Err(_)) | Err(_) => Err(CommandError::new("notification.system_permission_failed")),
    }
}

pub(super) fn present(app: &AppHandle, title: &str, body: &str, token: &str) {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));

    let key = NSString::from_str(super::TARGET_KEY);
    let value = NSString::from_str(token);
    let key_ref: &NSString = &key;
    let value_ref: &NSString = &value;
    let user_info = NSDictionary::from_slices(&[key_ref], &[value_ref]);
    // SAFETY: `user_info` maps immutable `NSString` keys and values, which are valid
    // property-list objects expected by `UNMutableNotificationContent.userInfo`.
    let raw_user_info: &NSDictionary = unsafe { user_info.cast_unchecked() };
    unsafe { content.setUserInfo(raw_user_info) };

    let identifier = NSString::from_str(token);
    let request =
        UNNotificationRequest::requestWithIdentifier_content_trigger(&identifier, &content, None);

    let app_for_error = app.clone();
    let token_for_error = token.to_owned();
    let block = RcBlock::new(move |error: *mut NSError| {
        if !error.is_null() {
            let state = app_for_error.state::<crate::state::AppState>();
            let _ = state.notifications.take_system_target(&token_for_error);
            let _ = crate::diagnostics::command_error(
                "notification.system_send_failed",
                true,
                &MacNotificationError,
            );
        }
    });
    center.addNotificationRequest_withCompletionHandler(&request, Some(&block));
}

pub(super) fn activate_app(app: &AppHandle) {
    if let Some(mtm) = MainThreadMarker::new() {
        activate_ns_app(mtm);
        return;
    }
    if let Err(error) = app.run_on_main_thread(|| {
        if let Some(mtm) = MainThreadMarker::new() {
            activate_ns_app(mtm);
        }
    }) {
        tracing::warn!(
            error_type = std::any::type_name_of_val(&error),
            "macos application activation dispatch failed"
        );
    }
}

fn activate_ns_app(mtm: MainThreadMarker) {
    let ns_app = NSApplication::sharedApplication(mtm);
    ns_app.unhide(None);
    if ns_app.respondsToSelector(sel!(activate)) {
        ns_app.activate();
    }
    #[allow(deprecated)]
    ns_app.activateIgnoringOtherApps(true);
}
