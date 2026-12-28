//! The sandbox of macOS with a profile that allows nothing. Apple calls the function
//! deprecated and has no other one for a process that isn't an app of its own. Browsers
//! use it for the same purpose.
use super::{Guard, MOST_SECONDS};
use std::{
    ffi::{CStr, c_char, c_int},
    io,
    ptr::null_mut,
};

unsafe extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
}

const NOTHING: &CStr = c"(version 1)(deny default)";

/// A forbidden call fails here and doesn't end the process. The system has no limit for
/// the memory of one process either, so the app watches it.
pub(super) fn close(_: u64) -> io::Result<Guard> {
    let time = libc::rlimit {
        rlim_cur: MOST_SECONDS,
        rlim_max: MOST_SECONDS,
    };
    // SAFETY: `time` is only read during the call.
    if unsafe { libc::setrlimit(libc::RLIMIT_CPU, &time) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut error = null_mut();
    // SAFETY: the profile ends with a zero byte, and `error` is a place for a pointer.
    let failed = unsafe { sandbox_init(NOTHING.as_ptr(), 0, &mut error) } != 0;
    if !error.is_null() {
        // SAFETY: the function above made it, and nobody else has it.
        unsafe { sandbox_free_error(error) };
    }
    if failed {
        return Err(io::Error::other("the sandbox didn't start"));
    }
    Ok(Guard {
        closed: true,
        memory: false,
        ends: false,
    })
}
