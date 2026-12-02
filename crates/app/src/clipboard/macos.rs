//! The general pasteboard's change count: AppKit raises it on every write
//! by anyone, the same item copied again included.
#![allow(
    unsafe_code,
    reason = "GPUI does not expose the pasteboard's change count"
)]

use std::ffi::{CStr, c_char, c_void};
use std::mem::transmute;

type Object = *mut c_void;
type Selector = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Object;
    fn sel_registerName(name: *const c_char) -> Selector;
    fn objc_msgSend();
}

// NSPasteboard lives in AppKit; linking it makes the class available.
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

/// The general pasteboard's change count, or `None` when AppKit gives no
/// pasteboard.
pub(super) fn change_count() -> Option<isize> {
    // SAFETY: GPUI calls this on the main thread, and the general
    // pasteboard lives for the process.
    unsafe {
        let class = objc_getClass(c"NSPasteboard".as_ptr());
        let general = send_object(class, c"generalPasteboard");
        count_of(general)
    }
}

/// Calls an Objective-C selector taking no arguments and returning an object.
unsafe fn send_object(object: Object, selector: &CStr) -> Object {
    if object.is_null() {
        return object;
    }
    // SAFETY: The caller supplies a selector with the declared Objective-C signature.
    unsafe {
        let send: unsafe extern "C" fn(Object, Selector) -> Object =
            transmute(objc_msgSend as unsafe extern "C" fn());
        send(object, sel_registerName(selector.as_ptr()))
    }
}

/// Calls a selector taking no arguments and returning an NSInteger.
unsafe fn send_integer(object: Object, selector: &CStr) -> isize {
    // SAFETY: The caller supplies a selector with the declared Objective-C signature.
    unsafe {
        let send: unsafe extern "C" fn(Object, Selector) -> isize =
            transmute(objc_msgSend as unsafe extern "C" fn());
        send(object, sel_registerName(selector.as_ptr()))
    }
}

/// `pasteboard`'s change count, or `None` for no pasteboard.
unsafe fn count_of(pasteboard: Object) -> Option<isize> {
    // SAFETY: `pasteboard` is an NSPasteboard or null, checked here.
    (!pasteboard.is_null()).then(|| unsafe { send_integer(pasteboard, c"changeCount") })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a pasteboard of its own, so the person's clipboard is untouched:
    /// any write raises the count the guard reads.
    #[test]
    fn a_write_raises_the_pasteboard_change_count() {
        // SAFETY: A uniquely named pasteboard is created, written, read and
        // released by this test alone.
        unsafe {
            let class = objc_getClass(c"NSPasteboard".as_ptr());
            let own = send_object(class, c"pasteboardWithUniqueName");
            let before = count_of(own).expect("a pasteboard");
            let cleared = send_integer(own, c"clearContents");
            let after = count_of(own).expect("a pasteboard");
            let release: unsafe extern "C" fn(Object, Selector) =
                transmute(objc_msgSend as unsafe extern "C" fn());
            release(own, sel_registerName(c"releaseGlobally".as_ptr()));
            assert!(after > before, "{before} -> {after}");
            assert_eq!(cleared, after);
        }
        assert!(super::super::system_change_count().is_some());
    }
}
