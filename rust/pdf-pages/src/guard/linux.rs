//! Landlock, seccomp and resource limits, as for the server's document worker in
//! `rust/backend/src/files/engines/guard.rs`. The two should become one once both are in.
use super::{Guard, MOST_SECONDS};
use landlock::{
    ABI, Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetError, RulesetStatus, Scope,
};
use rustix::process::{Resource, Rlimit, setrlimit};
use std::io;

pub(super) fn close(memory: u64) -> io::Result<Guard> {
    warm_up();
    limit(memory)?;
    // Both of the others need it, and set it too.
    let _ = rustix::thread::set_no_new_privs(true);
    let landlock = landlock();
    // Last, because Landlock's calls aren't on the list.
    let seccomp = filter();
    Ok(Guard {
        closed: is_closed(&landlock, seccomp),
        memory: true,
        ends: seccomp,
    })
}

/// The C library looks up the machine's memory the first time that it sorts, and the time
/// zone the first time that it is asked for a date. Later it would end the process.
fn warm_up() {
    extern "C" fn same(_: *const libc::c_void, _: *const libc::c_void) -> libc::c_int {
        0
    }
    let mut numbers = [0u64; 1024];
    let now = 0;
    // SAFETY: the array has as many elements of that size as it says, `same` reads none of
    // them, and `parts` is a place for the date. A date of zeros is a valid one.
    unsafe {
        let size = size_of::<u64>();
        libc::qsort(numbers.as_mut_ptr().cast(), numbers.len(), size, Some(same));
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut parts);
    }
}

fn limit(memory: u64) -> io::Result<()> {
    let limit = |resource, most: u64| {
        let limit = Rlimit {
            current: Some(most),
            maximum: Some(most),
        };
        setrlimit(resource, limit)
    };
    let memory = memory.saturating_mul(1 << 20);
    limit(Resource::Data, memory)?;
    // The program itself and its libraries come on top.
    limit(Resource::As, memory.saturating_add(1 << 30))?;
    limit(Resource::Cpu, MOST_SECONDS)?;
    // No copy of the file is left behind by a crash, and none can be written.
    limit(Resource::Core, 0)?;
    limit(Resource::Fsize, 0)?;
    Ok(())
}

/// Whether nothing can be opened any more. The filter alone sees to that. Landlock does only with
/// all of what is asked for here, which Linux has since 7.2: before, some connections stay open.
fn is_closed(landlock: &RulesetStatus, seccomp: bool) -> bool {
    seccomp || *landlock == RulesetStatus::FullyEnforced
}

fn landlock() -> RulesetStatus {
    let close = || -> Result<_, RulesetError> {
        Ruleset::default()
            .handle_access(AccessFs::from_all(ABI::V10))?
            .handle_access(AccessNet::from_all(ABI::V10))?
            .scope(Scope::from_all(ABI::V10))?
            .create()?
            .restrict_self()
    };
    close().map_or(RulesetStatus::NotEnforced, |status| status.ruleset)
}

/// What PDFium, the allocator and the end of a process need. None of them takes a name of
/// anything outside, and none reaches another process.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const ALLOWED: &[libc::c_long] = &[
    libc::SYS_read,
    libc::SYS_readv,
    libc::SYS_write,
    libc::SYS_writev,
    libc::SYS_close,
    libc::SYS_fstat,
    libc::SYS_lseek,
    libc::SYS_brk,
    libc::SYS_mmap,
    libc::SYS_mprotect,
    libc::SYS_mremap,
    libc::SYS_munmap,
    libc::SYS_madvise,
    libc::SYS_futex,
    libc::SYS_sched_yield,
    libc::SYS_getrandom,
    libc::SYS_clock_gettime,
    libc::SYS_gettimeofday,
    libc::SYS_getpid,
    libc::SYS_gettid,
    libc::SYS_rt_sigaction,
    libc::SYS_rt_sigprocmask,
    libc::SYS_rt_sigreturn,
    libc::SYS_sigaltstack,
    libc::SYS_restart_syscall,
    libc::SYS_exit,
    libc::SYS_exit_group,
];

/// Any call that isn't on the list ends the process before it does anything. An error
/// instead could be overlooked, and leave something out of a page without a word.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn filter() -> bool {
    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
        SeccompRule, TargetArch, apply_filter,
    };
    use std::collections::BTreeMap;
    // Only if the argument at this place is this number.
    let only = |place, number: u32| {
        let (whole, same) = (SeccompCmpArgLen::Dword, SeccompCmpOp::Eq);
        let is = SeccompCondition::new(place, whole, same, number.into()).ok()?;
        Some(vec![SeccompRule::new(vec![is]).ok()?])
    };
    let close = || {
        let each = ALLOWED.iter().map(|call| (*call, Vec::new()));
        let mut rules: BTreeMap<i64, Vec<SeccompRule>> = each.collect();
        // A program that gives up, as without memory, sends itself a signal. Without these
        // it would look as if it had made a forbidden call.
        let own = std::process::id();
        rules.insert(libc::SYS_tgkill, only(0, own)?);
        rules.insert(libc::SYS_tkill, only(0, own)?);
        // Rust's library asks whether what it closes is open.
        rules.insert(libc::SYS_fcntl, only(1, libc::F_GETFD.unsigned_abs())?);
        let refuse = SeccompAction::KillProcess;
        let machine = TargetArch::try_from(std::env::consts::ARCH).ok()?;
        let filter = SeccompFilter::new(rules, refuse, SeccompAction::Allow, machine).ok()?;
        let filter = BpfProgram::try_from(filter).ok()?;
        apply_filter(&filter).ok()
    };
    close().is_some()
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn filter() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_landlock_does_not_close_the_process() {
        use RulesetStatus::{FullyEnforced, NotEnforced, PartiallyEnforced};
        for (landlock, alone) in [
            (NotEnforced, false),
            (PartiallyEnforced, false),
            (FullyEnforced, true),
        ] {
            assert_eq!(is_closed(&landlock, false), alone, "{landlock:?}");
            assert!(is_closed(&landlock, true), "{landlock:?}");
        }
    }
}
