//! The macOS side: an object that takes the "open documents" Apple Event,
//! and, once the app owns quitting, the "quit" event and the app menu's
//! Quit item. The event manager's handler and the menu are reached by
//! calling their Objective-C methods directly, as the bindings for them
//! need crates this project does not use.

#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject, Sel};
use objc2::{AllocAnyThread, define_class, msg_send, sel};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSString,
};

/// Apple Event codes (four characters read as a big-endian number).
const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
const QUIT_APPLICATION: u32 = u32::from_be_bytes(*b"quit");

/// The one listener, kept for the app's life.
static LISTENER: AtomicPtr<Listener> = AtomicPtr::new(std::ptr::null_mut());
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "OffGridSlicerOpenFiles"]
    struct Listener;

    impl Listener {
        #[unsafe(method(willFinishLaunching:))]
        fn will_finish_launching(&self, _note: &NSNotification) {
            self.take_open_documents();
        }

        #[unsafe(method(openDocuments:withReply:))]
        fn open_documents(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            super::arrived(paths_in(event));
        }

        #[unsafe(method(quitApplication:withReply:))]
        fn quit_application(&self, _event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            super::asked_to_quit();
        }

        #[unsafe(method(quitFromMenu:))]
        fn quit_from_menu(&self, _sender: Option<&AnyObject>) {
            super::asked_to_quit();
        }
    }
);

impl Listener {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: NSObject's init on a freshly allocated object.
        unsafe { msg_send![super(this), init] }
    }

    /// Make this object the handler of "open documents" events.
    fn take_open_documents(&self) {
        self.handle(sel!(openDocuments:withReply:), OPEN_DOCUMENTS);
    }

    /// Make `method` of this object the handler of core event `event`.
    fn handle(&self, method: Sel, event: u32) {
        let manager = NSAppleEventManager::sharedAppleEventManager();
        // SAFETY: -[NSAppleEventManager setEventHandler:andSelector:
        // forEventClass:andEventID:] takes an object, a selector it
        // implements with the (event, reply) signature above, and two
        // FourCharCodes (UInt32). The object lives for the app's life.
        unsafe {
            let _: () = msg_send![
                &*manager,
                setEventHandler: self,
                andSelector: method,
                forEventClass: CORE_EVENT_CLASS,
                andEventID: event
            ];
        }
    }
}

pub(crate) fn own_quit() {
    // SAFETY: set once by `install` from a listener that is never released.
    let Some(listener) = (unsafe { LISTENER.load(Ordering::SeqCst).as_ref() }) else {
        return;
    };
    listener.handle(sel!(quitApplication:withReply:), QUIT_APPLICATION);
    let Some(app) = AnyClass::get(c"NSApplication") else {
        return;
    };
    // SAFETY: +[NSApplication sharedApplication] and -[NSApplication
    // mainMenu] return the app object and its menu (or nil); called on the
    // main thread, as `own_quit` requires.
    let menu: *mut AnyObject = unsafe {
        let app: *mut AnyObject = msg_send![app, sharedApplication];
        msg_send![app, mainMenu]
    };
    retarget_quit(menu, listener);
}

/// Put `name` in the menu's titles where the app's file name is ("Quit
/// offgrid-slicer" becomes "Quit OffGrid Slicer"), in `menu` and its submenus.
pub(crate) fn name_menu(name: &str) {
    let (Some(app), Some(info)) = (
        AnyClass::get(c"NSApplication"),
        AnyClass::get(c"NSProcessInfo"),
    ) else {
        return;
    };
    // SAFETY: as in `own_quit`; -[NSProcessInfo processName] returns an
    // NSString.
    let (menu, file): (*mut AnyObject, Retained<NSString>) = unsafe {
        let app: *mut AnyObject = msg_send![app, sharedApplication];
        let info: *mut AnyObject = msg_send![info, processInfo];
        (msg_send![app, mainMenu], msg_send![info, processName])
    };
    let file = file.to_string();
    if file != name {
        retitle(menu, &file, name);
    }
}

fn retitle(menu: *mut AnyObject, from: &str, to: &str) {
    if menu.is_null() {
        return;
    }
    // SAFETY: `menu` is an NSMenu (see `retarget_quit`); an item's -title is
    // an NSString and -setTitle: takes one.
    unsafe {
        let count: isize = msg_send![menu, numberOfItems];
        for i in 0..count {
            let item: *mut AnyObject = msg_send![menu, itemAtIndex: i];
            if item.is_null() {
                continue;
            }
            let title: Retained<NSString> = msg_send![item, title];
            let title = title.to_string();
            if title.contains(from) {
                let new = NSString::from_str(&title.replace(from, to));
                let _: () = msg_send![item, setTitle: &*new];
            }
            let submenu: *mut AnyObject = msg_send![item, submenu];
            retitle(submenu, from, to);
        }
    }
}

/// Point every menu item that quits the app (action `terminate:`) at the
/// listener's `quitFromMenu:` instead, in `menu` and its submenus.
fn retarget_quit(menu: *mut AnyObject, listener: &Listener) {
    if menu.is_null() {
        return;
    }
    // SAFETY: `menu` is an NSMenu; -numberOfItems returns an NSInteger and
    // -itemAtIndex: an NSMenuItem for each index below it. An item's
    // -action is a selector or NULL, -submenu an NSMenu or nil, and
    // -setTarget: / -setAction: take an object and a selector it
    // implements (`quitFromMenu:` takes the sender).
    unsafe {
        let count: isize = msg_send![menu, numberOfItems];
        for i in 0..count {
            let item: *mut AnyObject = msg_send![menu, itemAtIndex: i];
            if item.is_null() {
                continue;
            }
            let action: Option<Sel> = msg_send![item, action];
            if action == Some(sel!(terminate:)) {
                let _: () = msg_send![item, setTarget: listener];
                let _: () = msg_send![item, setAction: sel!(quitFromMenu:)];
            }
            let submenu: *mut AnyObject = msg_send![item, submenu];
            retarget_quit(submenu, listener);
        }
    }
}

pub(crate) fn install() {
    let listener = Listener::new();
    // AppKit sets its own handlers as the app finishes launching and then
    // sends the files it was launched for, so the handler is set (again)
    // from the "will finish launching" notice, between the two.
    let name = NSString::from_str("NSApplicationWillFinishLaunchingNotification");
    // SAFETY: the listener implements `willFinishLaunching:` taking one
    // NSNotification, and is never released (see below).
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &listener,
            sel!(willFinishLaunching:),
            Some(&name),
            None,
        );
    }
    listener.take_open_documents();
    // The notification centre, event manager and menu do not keep it
    // alive: it is never released.
    LISTENER.store(Retained::into_raw(listener), Ordering::SeqCst);
}

/// The file paths in an "open documents" event: a list of file URLs (or,
/// from some senders, a single one).
fn paths_in(event: &NSAppleEventDescriptor) -> Vec<PathBuf> {
    // SAFETY: -[NSAppleEventDescriptor paramDescriptorForKeyword:] takes an
    // AEKeyword (UInt32) and returns a descriptor or nil.
    let list: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
    let Some(list) = list else {
        return Vec::new();
    };
    let count = list.numberOfItems();
    let items: Vec<Retained<NSAppleEventDescriptor>> = if count > 0 {
        (1..=count)
            .filter_map(|i| list.descriptorAtIndex(i))
            .collect()
    } else {
        vec![list]
    };
    items
        .iter()
        .filter_map(|d| d.fileURLValue())
        .filter_map(|url| url.path())
        .map(|p| PathBuf::from(p.to_string()))
        .collect()
}
