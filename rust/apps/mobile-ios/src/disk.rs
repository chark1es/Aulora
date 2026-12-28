//! What SQLite wants to know about the drive that a store is on. package.sh has it ask here
//! instead of the system, because Apple wants a reason for that question and has none that
//! fits. On a phone the answer never changes: an app's own folder is on Apple's file system.

use std::ffi::c_int;

/// Stands in for `fstatfs`. SQLite only looks whether the name of the file system begins with
/// `msdos` or `exfat`, which need more care. An empty name says no.
///
/// # Safety
///
/// `found` has to point to a `statfs` that may be written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aulora_fstatfs(_file: c_int, found: *mut libc::statfs) -> c_int {
    // SAFETY: the caller says so, and zeros are good for each of its fields.
    unsafe { found.write_bytes(0, 1) };
    0
}
