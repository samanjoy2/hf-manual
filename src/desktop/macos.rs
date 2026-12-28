use std::{
    path::Path,
    process::Command,
    sync::mpsc::{self, Receiver, Sender},
};

use anyhow::{Result, ensure};
use block2::{DynBlock, RcBlock};
use objc2::{
    AllocAnyThread, DefinedClass, define_class, msg_send,
    rc::Retained,
    runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::protocol::Destination;

pub struct Instance;

/// Launch Services already brings a running app forward instead of opening it twice.
pub fn single_instance(_destination: Option<Destination>) -> Result<Option<Instance>> {
    Ok(Some(Instance))
}

fn bundled() -> bool {
    std::env::current_exe().is_ok_and(|path| {
        path.parent()
            .is_some_and(|parent| parent.ends_with("Contents/MacOS"))
    })
}

/// True for an app bundle that was copied off the disk image.
pub fn installed() -> bool {
    bundled() && std::env::current_exe().is_ok_and(|path| !path.starts_with("/Volumes"))
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and this class does not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "HFAccessDeskNotificationDelegate"]
    #[ivars = Sender<Destination>]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &DynBlock<dyn Fn()>,
        ) {
            let identifier = response.notification().request().identifier().to_string();
            if let Some(destination) = Destination::parse(identifier.as_ref()) {
                let _ = self.ivars().send(destination);
            }
            completion.call(());
        }
    }
);

impl NotificationDelegate {
    fn new(sender: Sender<Destination>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(sender);
        // SAFETY: NSObject's init takes no arguments and returns an initialized object.
        unsafe { msg_send![super(this), init] }
    }
}

pub fn listen_for_activation(initial: Option<Destination>) -> Receiver<Destination> {
    let (sender, receiver) = mpsc::channel();
    if let Some(destination) = initial {
        let _ = sender.send(destination);
    }
    // The notification center raises an exception outside an app bundle.
    if bundled() {
        let delegate = NotificationDelegate::new(sender);
        UNUserNotificationCenter::currentNotificationCenter()
            .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The center keeps a weak reference, so the delegate must live as long as the app.
        std::mem::forget(delegate);
    }
    receiver
}

pub fn notify(title: &str, body: &str, destination: Destination) -> bool {
    if !bundled() {
        return false;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    // The identifier carries the destination. A newer notice replaces the previous one.
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(destination.uri()),
        &content,
        None,
    );
    let (sender, receiver) = mpsc::channel();
    let handler = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
        if granted.as_bool() {
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request, None);
        }
        let _ = sender.send(granted.as_bool());
    });
    // macOS asks once and remembers the answer.
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &handler);
    receiver
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap_or(false)
}

pub fn launch_installer(path: &Path) -> Result<()> {
    let status = Command::new("/usr/bin/open").arg(path).status()?;
    ensure!(status.success(), "macOS could not open the disk image.");
    Ok(())
}
