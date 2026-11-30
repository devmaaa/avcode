//! The Darwin calls used to locate and identify local IPC peers.

#![allow(unsafe_code)]

use std::ffi::CStr;
use std::mem::{MaybeUninit, size_of};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

pub(super) fn user_temp() -> Option<PathBuf> {
    let mut path = [0; libc::PATH_MAX as usize];
    // SAFETY: confstr can write at most path.len() bytes into this buffer.
    let length = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            path.as_mut_ptr(),
            path.len(),
        )
    };
    if length == 0 || length > path.len() {
        return None;
    }
    // SAFETY: a successful, untruncated confstr result includes a trailing NUL.
    let path = unsafe { CStr::from_ptr(path.as_ptr()) };
    Some(std::ffi::OsStr::from_bytes(path.to_bytes()).into())
}

pub(super) fn process(pid: u32) -> Option<(u32, u64)> {
    let pid = i32::try_from(pid).ok()?;
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = i32::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: PROC_PIDTBSDINFO writes one proc_bsdinfo into this sized buffer.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: proc_pidinfo reported that it wrote the complete structure.
    let info = unsafe { info.assume_init() };
    let start = info
        .pbi_start_tvsec
        .checked_mul(1_000_000)?
        .checked_add(info.pbi_start_tvusec)?;
    (info.pbi_pid == pid as u32 && start != 0).then_some((info.pbi_ppid, start))
}
