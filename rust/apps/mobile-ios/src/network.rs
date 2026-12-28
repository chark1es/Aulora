//! Hears from iOS when the network comes, goes or becomes another one, so that a connection
//! doesn't have to find out by waiting.
//!
//! There are no bindings for `Network`, so its five functions are here.
use std::ffi::{c_int, c_void};
use std::ptr::from_ref;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;

/// `nw_path_status_unsatisfied`. The others mean that a connection may work.
const NOTHING: c_int = 2;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> *mut c_void;
    fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *const c_void);
    fn nw_path_monitor_set_update_handler(monitor: *mut c_void, handler: *mut c_void);
    fn nw_path_monitor_start(monitor: *mut c_void);
    fn nw_path_get_status(path: *mut c_void) -> c_int;
}

/// Tells for as long as it is kept.
pub struct Network {
    _monitor: Retained<AnyObject>,
}

impl Network {
    /// `changed` hears on the main thread whether there is a network, first about how it is
    /// now. Without this, a lost network is noticed a little later.
    pub fn watch(changed: fn(bool)) -> Option<Self> {
        // SAFETY: takes nothing. What it returns belongs to the caller, and is an object like
        // any other.
        let monitor: Retained<AnyObject> =
            unsafe { Retained::from_raw(nw_path_monitor_create().cast()) }?;
        let handler = RcBlock::new(move |path: *mut c_void| {
            // SAFETY: a valid path for the whole call.
            let status = unsafe { nw_path_get_status(path) };
            changed(status != NOTHING);
        });
        // SAFETY: the monitor that was just made, not started yet. It copies the block and
        // keeps the queue, which is the main thread's.
        unsafe {
            let raw = Retained::as_ptr(&monitor).cast_mut().cast();
            nw_path_monitor_set_queue(raw, from_ref(DispatchQueue::main()).cast());
            nw_path_monitor_set_update_handler(raw, RcBlock::as_ptr(&handler).cast());
            nw_path_monitor_start(raw);
        }
        Some(Self { _monitor: monitor })
    }
}
