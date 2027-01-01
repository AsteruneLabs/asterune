use std::sync::Mutex;

static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn install() {
    #[cfg(target_os = "macos")]
    macos::install();
}

pub fn take() -> Vec<String> {
    std::mem::take(
        &mut *OPENED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn opened(link: String) {
    OPENED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(link);
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{ClassType, DeclaredClass, declare_class, msg_send, msg_send_id, mutability, sel};
    use objc2_foundation::{
        MainThreadMarker, NSAppleEventDescriptor, NSAppleEventManager, NSString,
    };

    const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
    const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    declare_class!(
        struct LinkHandler;

        unsafe impl ClassType for LinkHandler {
            type Super = NSObject;
            type Mutability = mutability::MainThreadOnly;
            const NAME: &'static str = "AsteruneLinkHandler";
        }

        impl DeclaredClass for LinkHandler {}

        unsafe impl LinkHandler {
            #[method(handleGetURLEvent:withReplyEvent:)]
            fn handle_get_url(
                &self,
                event: &NSAppleEventDescriptor,
                _reply: &NSAppleEventDescriptor,
            ) {
                let descriptor: Option<Retained<NSAppleEventDescriptor>> =
                    unsafe { msg_send_id![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
                let link: Option<Retained<NSString>> = descriptor
                    .and_then(|descriptor| unsafe { msg_send_id![&descriptor, stringValue] });
                if let Some(link) = link {
                    super::opened(link.to_string());
                }
            }
        }
    );

    pub(super) fn install() {
        let Some(main_thread) = MainThreadMarker::new() else {
            tracing::warn!("Opened links are listened for on the main thread only");
            return;
        };
        let handler: Retained<LinkHandler> =
            unsafe { msg_send_id![main_thread.alloc::<LinkHandler>(), init] };
        let manager = unsafe { NSAppleEventManager::sharedAppleEventManager() };
        let _: () = unsafe {
            msg_send![
                &manager,
                setEventHandler: &*handler,
                andSelector: sel!(handleGetURLEvent:withReplyEvent:),
                forEventClass: GET_URL,
                andEventID: GET_URL
            ]
        };
        std::mem::forget(handler);
    }
}
