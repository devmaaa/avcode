//! Disk reserve and process memory for the private measurement data.

use std::fs::DirBuilder;
use std::io;
use std::path::Path;
use std::process::Command;

pub(super) fn private_directory(path: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path)
}

pub(super) fn available(path: &Path) -> io::Result<u64> {
    let output = Command::new("df").arg("-Pk").arg(path).output()?;
    if !output.status.success() {
        return Err(io::Error::other("could not check available disk space"));
    }
    std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|text| {
            text.lines()
                .nth(1)?
                .split_whitespace()
                .nth(3)?
                .parse::<u64>()
                .ok()
        })
        .map(|blocks| blocks.saturating_mul(1024))
        .ok_or_else(|| io::Error::other("could not read available disk space"))
}

/// Current and peak process RSS in bytes. The peak starts at process launch.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn process_memory() -> io::Result<(u64, u64)> {
    use std::mem::{MaybeUninit, size_of};

    let mut task = MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = size_of::<libc::proc_taskinfo>() as libc::c_int;
    // SAFETY: The buffer has the exact size required by PROC_PIDTASKINFO.
    let written = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTASKINFO,
            0,
            task.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return Err(io::Error::last_os_error());
    }
    let mut usage = MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage writes to a valid buffer and does not retain it.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Both calls reported that the kernel filled the buffers.
    let (task, usage) = unsafe { (task.assume_init(), usage.assume_init()) };
    Ok((task.pti_resident_size, usage.ru_maxrss as u64))
}

#[cfg(not(target_os = "macos"))]
pub fn process_memory() -> io::Result<(u64, u64)> {
    Err(io::Error::other("real session measurements require macOS"))
}

/// The process's physical footprint in bytes, as Activity Monitor shows it:
/// unlike resident size it keeps counting pages the system compressed, so
/// memory a process holds but no longer touches stays in it.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn process_footprint() -> io::Result<u64> {
    use std::mem::MaybeUninit;

    let mut usage = MaybeUninit::<libc::rusage_info_v2>::uninit();
    // SAFETY: RUSAGE_INFO_V2 writes one rusage_info_v2 into the buffer.
    let status = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V2,
            usage.as_mut_ptr().cast(),
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The call reported that the kernel filled the buffer.
    Ok(unsafe { usage.assume_init() }.ri_phys_footprint)
}

#[cfg(not(target_os = "macos"))]
pub fn process_footprint() -> io::Result<u64> {
    Err(io::Error::other("real session measurements require macOS"))
}

/// Bytes the allocator has handed out and not had back, over every malloc
/// zone. Unlike the footprint it holds no freed memory the allocator kept,
/// so a leak shows from its first byte.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn heap_in_use() -> io::Result<u64> {
    use std::mem::MaybeUninit;

    let mut stats = MaybeUninit::<libc::malloc_statistics_t>::zeroed();
    // SAFETY: A null zone asks for the sum over every zone; the call fills
    // the whole structure, which was zeroed before.
    let stats = unsafe {
        libc::malloc_zone_statistics(std::ptr::null_mut(), stats.as_mut_ptr());
        stats.assume_init()
    };
    Ok(stats.size_in_use as u64)
}

#[cfg(not(target_os = "macos"))]
pub fn heap_in_use() -> io::Result<u64> {
    Err(io::Error::other("real session measurements require macOS"))
}
