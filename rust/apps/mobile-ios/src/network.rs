//! What iOS says about the phone's means: when the network comes, goes or becomes another one,
//! so that a connection doesn't have to find out by waiting, whether it costs something, and
//! whether the battery is being saved.
//!
//! There are no bindings for `Network`, so the few functions of it are here.
use std::ffi::{c_int, c_void};
use std::ptr::{NonNull, from_ref};

use aulora_ui_uikit::turn;
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSProcessInfo,
    NSProcessInfoPowerStateDidChangeNotification,
};

/// `nw_path_status_unsatisfied`. The others mean that a connection may work.
const NOTHING: c_int = 2;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> *mut c_void;
    fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *const c_void);
    fn nw_path_monitor_set_update_handler(monitor: *mut c_void, handler: *mut c_void);
    fn nw_path_monitor_start(monitor: *mut c_void);
    fn nw_path_get_status(path: *mut c_void) -> c_int;
    fn nw_path_is_expensive(path: *mut c_void) -> bool;
    fn nw_path_is_constrained(path: *mut c_void) -> bool;
}

/// The way to the internet that the phone has now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Path {
    /// Whether there is one.
    pub there: bool,
    /// Whether it costs something, such as a mobile network, or the person has asked for less
    /// data.
    pub metered: bool,
}

/// Tells for as long as it is kept.
pub struct Network {
    _monitor: Retained<AnyObject>,
}

impl Network {
    /// `changed` hears on the main thread about the network, first about how it is now.
    /// Without this, a lost network is noticed a little later.
    pub fn watch(changed: fn(Path)) -> Option<Self> {
        // SAFETY: takes nothing. What it returns belongs to the caller, and is an object like
        // any other.
        let monitor: Retained<AnyObject> =
            unsafe { Retained::from_raw(nw_path_monitor_create().cast()) }?;
        let handler = RcBlock::new(move |path: *mut c_void| {
            // SAFETY: a valid path for the whole call.
            let path = unsafe {
                Path {
                    there: nw_path_get_status(path) != NOTHING,
                    metered: nw_path_is_expensive(path) || nw_path_is_constrained(path),
                }
            };
            changed(path);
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

/// Whether the person, or iOS by itself, has turned on Low Power Mode.
pub fn is_saving() -> bool {
    NSProcessInfo::processInfo().isLowPowerModeEnabled()
}

/// Tells about Low Power Mode for as long as it is kept.
pub struct Power {
    _observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Power {
    /// `changed` runs on the main thread, and asks [`is_saving`].
    pub fn watch(changed: fn()) -> Self {
        // iOS says it on any thread. The block holds nothing but a plain function.
        let heard = RcBlock::new(move |_: NonNull<NSNotification>| turn::wake(changed));
        // SAFETY: a constant on every iOS, and a block that may run on any thread. The center
        // copies it.
        let observer = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(NSProcessInfoPowerStateDidChangeNotification),
                None,
                None,
                &heard,
            )
        };
        Self {
            _observer: observer,
        }
    }
}
