#[cfg(target_os = "macos")]
mod imp {
    use crate::session::AppEvent;
    use objc2::rc::Retained;
    use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{
        NSAppleEventDescriptor, NSAppleEventManager, NSObject, NSObjectProtocol,
    };
    use std::cell::RefCell;
    use winit::event_loop::EventLoopProxy;

    const K_INTERNET_EVENT_CLASS: u32 = u32::from_be_bytes(*b"GURL");
    const K_AE_GET_URL: u32 = u32::from_be_bytes(*b"GURL");
    const K_CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
    const K_AE_OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
    const KEY_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
    const TYPE_FILE_URL: u32 = u32::from_be_bytes(*b"furl");

    struct HandlerIvars {
        proxy: EventLoopProxy<AppEvent>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = HandlerIvars]
        struct MacAppleEventHandler;

        unsafe impl NSObjectProtocol for MacAppleEventHandler {}

        impl MacAppleEventHandler {
            #[unsafe(method(handleGetURL:withReplyEvent:))]
            fn handle_get_url(
                &self,
                event: &NSAppleEventDescriptor,
                _reply: &NSAppleEventDescriptor,
            ) {
                let urls = extract_url_strings(event);
                if !urls.is_empty() {
                    let _ = self.ivars().proxy.send_event(AppEvent::ForwardArgs(urls));
                }
            }

            #[unsafe(method(handleOpenDocuments:withReplyEvent:))]
            fn handle_open_documents(
                &self,
                event: &NSAppleEventDescriptor,
                _reply: &NSAppleEventDescriptor,
            ) {
                let paths = extract_file_paths(event);
                if !paths.is_empty() {
                    let _ = self.ivars().proxy.send_event(AppEvent::ForwardArgs(paths));
                }
            }
        }
    );

    impl MacAppleEventHandler {
        fn new(mtm: MainThreadMarker, proxy: EventLoopProxy<AppEvent>) -> Retained<Self> {
            let this = mtm.alloc().set_ivars(HandlerIvars { proxy });
            unsafe { msg_send![super(this), init] }
        }
    }

    fn direct_object_items(event: &NSAppleEventDescriptor) -> Vec<Retained<NSAppleEventDescriptor>> {
        let param: Option<Retained<NSAppleEventDescriptor>> =
            unsafe { msg_send![event, paramDescriptorForKeyword: KEY_DIRECT_OBJECT] };
        let Some(desc) = param else {
            return Vec::new();
        };
        let count = desc.numberOfItems();
        if count > 0 {
            let mut items = Vec::with_capacity(count as usize);
            for idx in 1..=count {
                if let Some(item) = desc.descriptorAtIndex(idx) {
                    items.push(item);
                }
            }
            items
        } else {
            vec![desc]
        }
    }

    fn extract_url_strings(event: &NSAppleEventDescriptor) -> Vec<String> {
        let mut out = Vec::new();
        for item in direct_object_items(event) {
            if let Some(s) = item.stringValue() {
                let val = s.to_string();
                if !val.trim().is_empty() {
                    out.push(val);
                    continue;
                }
            }
            if let Some(url) = item.fileURLValue() {
                if let Some(abs) = url.absoluteString() {
                    let val = abs.to_string();
                    if !val.trim().is_empty() {
                        out.push(val);
                    }
                }
            }
        }
        out
    }

    fn extract_file_paths(event: &NSAppleEventDescriptor) -> Vec<String> {
        let mut out = Vec::new();
        for item in direct_object_items(event) {
            let url = item.fileURLValue().or_else(|| {
                let coerced: Option<Retained<NSAppleEventDescriptor>> =
                    unsafe { msg_send![&*item, coerceToDescriptorType: TYPE_FILE_URL] };
                coerced.and_then(|c| c.fileURLValue())
            });
            if let Some(url) = url {
                if let Some(path) = url.path() {
                    let val = path.to_string();
                    if !val.trim().is_empty() {
                        out.push(val);
                    }
                }
            }
        }
        out
    }

    thread_local! {
        static AE_HANDLER: RefCell<Option<Retained<MacAppleEventHandler>>> = const { RefCell::new(None) };
    }

    pub fn install_open_handlers(proxy: EventLoopProxy<AppEvent>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        AE_HANDLER.with(|slot| {
            let mut borrow = slot.borrow_mut();
            let handler = borrow
                .get_or_insert_with(|| MacAppleEventHandler::new(mtm, proxy))
                .clone();
            let mgr = NSAppleEventManager::sharedAppleEventManager();
            unsafe {
                let _: () = msg_send![
                    &*mgr,
                    setEventHandler: &*handler,
                    andSelector: sel!(handleGetURL:withReplyEvent:),
                    forEventClass: K_INTERNET_EVENT_CLASS,
                    andEventID: K_AE_GET_URL
                ];
                let _: () = msg_send![
                    &*mgr,
                    setEventHandler: &*handler,
                    andSelector: sel!(handleOpenDocuments:withReplyEvent:),
                    forEventClass: K_CORE_EVENT_CLASS,
                    andEventID: K_AE_OPEN_DOCUMENTS
                ];
            }
        });
    }

    pub fn activate_app() {
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2_foundation::{NSString, NSURL};

        #[test]
        fn extracts_get_url_and_open_documents_apple_events() {
            let get_url_ev = NSAppleEventDescriptor::recordDescriptor();
            let raw_url = "deskbridge://auth?token=tok.abc.def&state=0123456789abcdef0123456789abcdef";
            let url_desc = NSAppleEventDescriptor::descriptorWithString(&NSString::from_str(raw_url));
            unsafe {
                let _: () = msg_send![
                    &*get_url_ev,
                    setParamDescriptor: &*url_desc,
                    forKeyword: KEY_DIRECT_OBJECT
                ];
            }
            assert_eq!(extract_url_strings(&get_url_ev), vec![raw_url.to_string()]);

            let odoc_ev = NSAppleEventDescriptor::recordDescriptor();
            let list = NSAppleEventDescriptor::listDescriptor();
            let file_url = NSURL::fileURLWithPath(&NSString::from_str("/tmp/support.deskbridge"));
            let file_desc = NSAppleEventDescriptor::descriptorWithFileURL(&file_url);
            list.insertDescriptor_atIndex(&file_desc, 1);
            unsafe {
                let _: () = msg_send![
                    &*odoc_ev,
                    setParamDescriptor: &*list,
                    forKeyword: KEY_DIRECT_OBJECT
                ];
            }
            assert_eq!(
                extract_file_paths(&odoc_ev),
                vec!["/tmp/support.deskbridge".to_string()]
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub use imp::{activate_app, install_open_handlers};

#[cfg(not(target_os = "macos"))]
pub fn install_open_handlers(_proxy: winit::event_loop::EventLoopProxy<crate::session::AppEvent>) {}

#[cfg(not(target_os = "macos"))]
pub fn activate_app() {}
