//! Most of it is done from outside: the app starts this process in an AppContainer without
//! any capability and in a job, see `process/windows.rs`. Here it only gives up making new
//! code, which it needed for nothing but loading.
use super::Guard;
use std::io;
use windows_sys::Win32::System::{
    SystemServices::{
        PROCESS_MITIGATION_DYNAMIC_CODE_POLICY, PROCESS_MITIGATION_DYNAMIC_CODE_POLICY_0,
    },
    Threading::{ProcessDynamicCodePolicy, SetProcessMitigationPolicy},
};

/// A forbidden call fails here and doesn't end the process.
pub(super) fn close(_: u64) -> io::Result<Guard> {
    let policy = PROCESS_MITIGATION_DYNAMIC_CODE_POLICY {
        // The first bit is `ProhibitDynamicCode`.
        Anonymous: PROCESS_MITIGATION_DYNAMIC_CODE_POLICY_0 { Flags: 1 },
    };
    // SAFETY: the policy is of the type that goes with its number, and has that size.
    let set = unsafe {
        SetProcessMitigationPolicy(
            ProcessDynamicCodePolicy,
            (&raw const policy).cast(),
            size_of_val(&policy),
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Guard {
        // By the container and by the job.
        closed: true,
        memory: true,
        ends: false,
    })
}
