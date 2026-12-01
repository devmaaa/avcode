//! AppKit's accessibility display setting and change notification.
#![allow(
    unsafe_code,
    reason = "GPUI does not expose NSWorkspace accessibility settings"
)]

use std::cell::RefCell;
use std::ffi::{CStr, c_char, c_void};
use std::mem::{size_of, transmute};

use gpui_kit::{App, AsyncApp, Global};

type Object = *mut c_void;
type Selector = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Object;
    fn sel_registerName(name: *const c_char) -> Selector;
    fn objc_msgSend();
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification: Object;
}

unsafe extern "C" {
    static _NSConcreteStackBlock: c_void;
}

// An Objective-C block with no captures. The notification center copies it
// when registering and releases its copy when the observer is removed.
#[repr(C)]
struct NotificationBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*const Self, Object),
    descriptor: &'static BlockDescriptor,
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

static DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: size_of::<NotificationBlock>(),
};

thread_local! {
    static APPLICATION: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
}

struct Observer {
    center: Object,
    token: Object,
}

impl Global for Observer {}

impl Drop for Observer {
    fn drop(&mut self) {
        APPLICATION.with_borrow_mut(Option::take);
        // SAFETY: The center owns the observer token until it is removed.
        unsafe {
            let remove: unsafe extern "C" fn(Object, Selector, Object) =
                transmute(objc_msgSend as unsafe extern "C" fn());
            remove(
                self.center,
                sel_registerName(c"removeObserver:".as_ptr()),
                self.token,
            );
        }
    }
}

pub(super) fn follow_system(cx: &mut App) {
    // SAFETY: GPUI calls this on the main thread. The workspace and center
    // live for the process and the callback is delivered on the main queue.
    unsafe {
        let workspace = send_object(objc_getClass(c"NSWorkspace".as_ptr()), c"sharedWorkspace");
        let center = send_object(workspace, c"notificationCenter");
        let queue = send_object(objc_getClass(c"NSOperationQueue".as_ptr()), c"mainQueue");
        let block = NotificationBlock {
            isa: &raw const _NSConcreteStackBlock,
            flags: 0,
            reserved: 0,
            invoke: changed,
            descriptor: &DESCRIPTOR,
        };
        let add: unsafe extern "C" fn(
            Object,
            Selector,
            Object,
            Object,
            Object,
            *const NotificationBlock,
        ) -> Object = transmute(objc_msgSend as unsafe extern "C" fn());
        APPLICATION.with_borrow_mut(|app| *app = Some(cx.to_async()));
        let observer = add(
            center,
            sel_registerName(c"addObserverForName:object:queue:usingBlock:".as_ptr()),
            NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
            workspace,
            queue,
            &block,
        );
        cx.set_reduce_motion(reduces_motion(workspace));
        cx.set_global(Observer {
            center,
            token: observer,
        });
    }
}

/// Calls an Objective-C selector taking no arguments and returning an object.
unsafe fn send_object(object: Object, selector: &CStr) -> Object {
    // SAFETY: The caller supplies a selector with the declared Objective-C signature.
    unsafe {
        let send: unsafe extern "C" fn(Object, Selector) -> Object =
            transmute(objc_msgSend as unsafe extern "C" fn());
        send(object, sel_registerName(selector.as_ptr()))
    }
}

unsafe fn reduces_motion(workspace: Object) -> bool {
    // SAFETY: AppKit returns BOOL, a one-byte value on both macOS architectures.
    unsafe {
        let get: unsafe extern "C" fn(Object, Selector) -> i8 =
            transmute(objc_msgSend as unsafe extern "C" fn());
        get(
            workspace,
            sel_registerName(c"accessibilityDisplayShouldReduceMotion".as_ptr()),
        ) != 0
    }
}

unsafe extern "C" fn changed(_: *const NotificationBlock, _: Object) {
    let app = APPLICATION.with_borrow(Clone::clone);
    if let Some(app) = app {
        // Schedule the update after AppKit returns, in case App is borrowed
        // while the notification arrives.
        app.spawn(async move |cx| {
            if APPLICATION.with_borrow(Option::is_some) {
                cx.update(|cx| cx.set_reduce_motion(system_setting()));
            }
        })
        .detach();
    }
}

fn system_setting() -> bool {
    // SAFETY: Both callers run on the main queue. NSWorkspace owns the object.
    unsafe {
        let workspace = send_object(objc_getClass(c"NSWorkspace".as_ptr()), c"sharedWorkspace");
        reduces_motion(workspace)
    }
}

#[cfg(feature = "snapshots")]
pub(super) fn verify(cx: &mut gpui_kit::HeadlessAppContext) -> bool {
    let expected = system_setting();
    let initial = cx.update(|cx| {
        follow_system(cx);
        let initial = cx.reduce_motion();
        cx.set_reduce_motion(!expected);
        initial
    });
    // SAFETY: This callback uses neither argument. Deliver a change without
    // modifying the person's system accessibility preference.
    unsafe { changed(std::ptr::null(), std::ptr::null_mut()) };
    cx.run_until_parked();
    initial == expected && cx.update(|cx| cx.reduce_motion()) == expected
}
