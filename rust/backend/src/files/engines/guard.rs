//! What a worker gives up before it reads a file. An engine that somebody's file took over
//! could then still compute and answer, and nothing else: it opens no file and no
//! connection, starts no program and reaches no other process.
//!
//! Each step goes on without what the kernel doesn't have. The server says so when it
//! starts, and `aulora doctor` when it is asked.
use serde::{Deserialize, Serialize};
use std::io;

/// What holds. Only Linux has any of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Guard {
    /// The system limits the memory and the computing time.
    pub limits: bool,
    pub landlock: bool,
    pub seccomp: bool,
    /// The worker tried to open one, and couldn't.
    pub no_files: bool,
    pub no_network: bool,
}

/// Closes this process for good. `memory` is in MiB.
#[cfg(target_os = "linux")]
pub(super) fn close(memory: u64, seconds: u64) -> io::Result<Guard> {
    linux::limit(memory, seconds)?;
    // Both of the others need it, and set it too. Without them it is still worth having.
    let _ = rustix::thread::set_no_new_privs(true);
    let landlock = linux::landlock();
    // After Landlock, whose calls it doesn't allow. First every other call only fails, to
    // find out here what can still be opened.
    let refuses = linux::filter(linux::Forbidden::Fails);
    let no_files = std::fs::File::open("/").is_err();
    let no_network = std::net::UdpSocket::bind("127.0.0.1:0").is_err();
    // From here on it ends the process. An engine that went on after a call that failed
    // could leave something out of a document without a word.
    let seccomp = refuses && linux::filter(linux::Forbidden::Ends);
    if refuses && !seccomp {
        return Err(io::Error::other(
            "the filter of system calls is only half there",
        ));
    }
    Ok(Guard {
        limits: true,
        landlock,
        seccomp,
        no_files,
        no_network,
    })
}

/// Whether a process was ended because it made a call that isn't on the list.
pub(super) fn forbidden(status: std::process::ExitStatus) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(libc::SIGSYS)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = status;
        false
    }
}

/// Elsewhere the server's clock and the engines' own limits have to do.
#[cfg(not(target_os = "linux"))]
pub(super) fn close(_: u64, _: u64) -> io::Result<Guard> {
    Ok(Guard::default())
}

#[cfg(target_os = "linux")]
mod linux {
    use landlock::{
        ABI, Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetError, RulesetStatus, Scope,
    };
    use rustix::process::{Resource, Rlimit, setrlimit};

    pub(super) fn limit(memory: u64, seconds: u64) -> std::io::Result<()> {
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
        limit(Resource::Cpu, seconds.max(1))?;
        // No copy of the file is left behind by a crash, and none can be written.
        limit(Resource::Core, 0)?;
        limit(Resource::Fsize, 0)?;
        Ok(())
    }

    /// Takes away every file and connection, as far as this kernel knows how. What is open
    /// already stays: the pipes to the server.
    pub(super) fn landlock() -> bool {
        let close = || -> Result<_, RulesetError> {
            Ruleset::default()
                .handle_access(AccessFs::from_all(ABI::V10))?
                .handle_access(AccessNet::from_all(ABI::V10))?
                .scope(Scope::from_all(ABI::V10))?
                .create()?
                .restrict_self()
        };
        close().is_ok_and(|status| status.ruleset != RulesetStatus::NotEnforced)
    }

    /// What becomes of a call that isn't on the list.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(super) enum Forbidden {
        Fails,
        /// The process is ended before the call does anything.
        Ends,
    }

    /// All that the engines, the allocator and the end of a process need. None of them
    /// takes a name of anything outside, and none reaches another process.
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

    /// Allows what is on the list. The stricter of two filters counts, so `Ends` can
    /// follow `Fails`, and nothing after `Ends`.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    pub(super) fn filter(others: Forbidden) -> bool {
        use seccompiler::{
            BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition,
            SeccompFilter, SeccompRule, TargetArch, apply_filter,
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
            // A program that gives up, as without memory, sends itself a signal. Without
            // these it would look as if it had made a forbidden call.
            let own = std::process::id();
            rules.insert(libc::SYS_tgkill, only(0, own)?);
            rules.insert(libc::SYS_tkill, only(0, own)?);
            // Rust's library asks whether what it closes is open.
            rules.insert(libc::SYS_fcntl, only(1, libc::F_GETFD.unsigned_abs())?);
            let refuse = match others {
                Forbidden::Fails => {
                    // For the second filter, which then takes them away.
                    rules.insert(libc::SYS_prctl, Vec::new());
                    rules.insert(libc::SYS_seccomp, Vec::new());
                    SeccompAction::Errno(libc::EPERM.unsigned_abs())
                }
                Forbidden::Ends => SeccompAction::KillProcess,
            };
            let machine = TargetArch::try_from(std::env::consts::ARCH).ok()?;
            let filter = SeccompFilter::new(rules, refuse, SeccompAction::Allow, machine).ok()?;
            let filter = BpfProgram::try_from(filter).ok()?;
            apply_filter(&filter).ok()
        };
        close().is_some()
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub(super) fn filter(_: Forbidden) -> bool {
        false
    }
}

/// How well the server is protected from the files it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerHealth {
    Ok,
    /// Works, and protects less than it could.
    Warning,
    /// Files can't be shown or edited.
    Broken,
}

/// In a sentence for the operator. `None` if the worker gave no answer.
pub(super) fn health(guard: Option<Guard>) -> (WorkerHealth, String) {
    let Some(guard) = guard else {
        let why = "the process that reads files doesn't answer, so none can be shown or edited. \
                   Check DOCUMENT_WORKER if it is set, and that the machine has free memory";
        return (WorkerHealth::Broken, why.into());
    };
    if !guard.limits {
        let why = "this system limits neither the memory of the process that reads files nor \
                   what it can open. Run a server that others use on Linux";
        return (WorkerHealth::Warning, why.into());
    }
    let missing = match (guard.landlock, guard.seccomp) {
        (true, true) => None,
        (false, true) => Some("no Landlock"),
        (true, false) => Some("no seccomp filter"),
        (false, false) => Some("neither Landlock nor a seccomp filter"),
    };
    let open = match (guard.no_files, guard.no_network) {
        (true, true) => {
            let held = "the process that reads files can open no file and no connection";
            let but = missing.map(|what| format!(", with {what} on this system"));
            return (WorkerHealth::Ok, held.to_owned() + &but.unwrap_or_default());
        }
        (false, true) => "files",
        (true, false) => "connections",
        (false, false) => "files and connections",
    };
    let missing = missing.unwrap_or("a sandbox that doesn't hold");
    let why = format!(
        "the process that reads files can still open {open}, with {missing} on this system. Use \
         Linux 6.7 or later, and a container runtime that allows both Landlock and seccomp"
    );
    (WorkerHealth::Warning, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Does nothing here. The test below runs it in a process of its own.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn closed() {
        let Ok(what) = std::env::var("AULORA_TEST_CLOSED") else {
            return;
        };
        use linux::{Forbidden, filter};
        assert!(filter(Forbidden::Fails));
        assert!(std::fs::File::open("/").is_err());
        assert!(filter(Forbidden::Ends));
        match what.as_str() {
            "open" => drop(std::fs::File::open("/")),
            "connect" => drop(std::net::UdpSocket::bind("127.0.0.1:0")),
            "start" => drop(std::process::Command::new("/bin/true").status()),
            "thread" => drop(std::thread::Builder::new().spawn(|| {})),
            "abort" => std::process::abort(),
            _ => {
                let many: Vec<String> = (0..100_000).map(|n| n.to_string()).collect();
                let kept: std::collections::HashSet<&String> = many.iter().collect();
                std::process::exit(if kept.len() == 100_000 { 7 } else { 8 });
            }
        }
        std::process::exit(9);
    }

    /// An error could be overlooked, and the end of the process can't.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn a_forbidden_call_ends_the_process() {
        use std::os::unix::process::ExitStatusExt;
        let run = |what: &str| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "files::engines::guard::tests::closed"])
                .env("AULORA_TEST_CLOSED", what)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
        };
        for what in ["open", "connect", "start", "thread"] {
            let status = run(what);
            assert!(forbidden(status), "{what}: {status}");
        }
        // Giving up looks like that, and work is done as ever.
        let gave_up = run("abort");
        assert!(!forbidden(gave_up));
        assert_eq!(gave_up.signal(), Some(libc::SIGABRT));
        assert_eq!(run("work").code(), Some(7));
    }

    #[test]
    fn an_operator_reads_what_is_missing() {
        let all = Guard {
            limits: true,
            landlock: true,
            seccomp: true,
            no_files: true,
            no_network: true,
        };
        let (level, said) = health(Some(all));
        assert_eq!(level, WorkerHealth::Ok);
        assert!(!said.contains("on this system"));
        // One of the two is enough if nothing can be opened.
        let (level, said) = health(Some(Guard {
            landlock: false,
            ..all
        }));
        assert_eq!(level, WorkerHealth::Ok);
        assert!(said.ends_with("with no Landlock on this system"));
        // What the worker could still do counts, not what was set up.
        let (level, said) = health(Some(Guard {
            seccomp: false,
            no_network: false,
            ..all
        }));
        assert_eq!(level, WorkerHealth::Warning);
        assert!(said.contains("still open connections, with no seccomp filter"));
        let leaky = Guard {
            no_files: false,
            ..all
        };
        assert_eq!(health(Some(leaky)).0, WorkerHealth::Warning);
        let (level, said) = health(Some(Guard::default()));
        assert_eq!(level, WorkerHealth::Warning);
        assert!(said.contains("Linux"));
        assert_eq!(health(None).0, WorkerHealth::Broken);
    }
}
