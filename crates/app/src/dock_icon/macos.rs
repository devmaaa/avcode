//! Hands the Dev icon to AppKit.
#![allow(
    unsafe_code,
    reason = "GPUI does not expose the application's Dock icon"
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

static ICON: &[u8] = include_bytes!("../../../../branding/icons/dev/app-icon-macos.png");

/// Sets the Dock icon and says whether AppKit could read the picture.
pub(super) fn show() -> bool {
    // SAFETY: The caller holds GPUI's `App`, so this runs on the main thread
    // after the application object exists. The picture's bytes are static and
    // AppKit is told not to free them. Both objects made here are released
    // after the application has retained the image.
    unsafe {
        let with_bytes: unsafe extern "C" fn(Object, Selector, *const c_void, usize, i8) -> Object =
            transmute(objc_msgSend as unsafe extern "C" fn());
        let data = with_bytes(
            send(objc_getClass(c"NSData".as_ptr()), c"alloc"),
            sel_registerName(c"initWithBytesNoCopy:length:freeWhenDone:".as_ptr()),
            ICON.as_ptr().cast(),
            ICON.len(),
            0,
        );
        if data.is_null() {
            return false;
        }
        let image = send_with(
            send(objc_getClass(c"NSImage".as_ptr()), c"alloc"),
            c"initWithData:",
            data,
        );
        if !image.is_null() {
            let application = send(
                objc_getClass(c"NSApplication".as_ptr()),
                c"sharedApplication",
            );
            tell(application, c"setApplicationIconImage:", image);
            release(image);
        }
        release(data);
        !image.is_null()
    }
}

/// Calls an Objective-C selector taking no arguments and returning an object.
unsafe fn send(object: Object, selector: &CStr) -> Object {
    // SAFETY: The caller supplies a selector with this Objective-C signature.
    unsafe {
        let send: unsafe extern "C" fn(Object, Selector) -> Object =
            transmute(objc_msgSend as unsafe extern "C" fn());
        send(object, sel_registerName(selector.as_ptr()))
    }
}

/// Calls an Objective-C selector taking one object and returning an object.
unsafe fn send_with(object: Object, selector: &CStr, argument: Object) -> Object {
    // SAFETY: The caller supplies a selector with this Objective-C signature.
    unsafe {
        let send: unsafe extern "C" fn(Object, Selector, Object) -> Object =
            transmute(objc_msgSend as unsafe extern "C" fn());
        send(object, sel_registerName(selector.as_ptr()), argument)
    }
}

/// Calls an Objective-C selector taking one object and returning nothing.
unsafe fn tell(object: Object, selector: &CStr, argument: Object) {
    // SAFETY: The caller supplies a selector with this Objective-C signature.
    unsafe {
        let send: unsafe extern "C" fn(Object, Selector, Object) =
            transmute(objc_msgSend as unsafe extern "C" fn());
        send(object, sel_registerName(selector.as_ptr()), argument);
    }
}

/// Gives up this file's ownership of an object it allocated.
unsafe fn release(object: Object) {
    // SAFETY: The caller owns one reference to a live object.
    unsafe {
        let send: unsafe extern "C" fn(Object, Selector) =
            transmute(objc_msgSend as unsafe extern "C" fn());
        send(object, sel_registerName(c"release".as_ptr()));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_embedded_picture_is_a_png() {
        assert!(super::ICON.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
