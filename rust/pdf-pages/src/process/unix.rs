//! Linux and macOS: the process closes itself, see `guard`.
use super::{Ending, Started};
use std::{
    io,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Mutex, MutexGuard, PoisonError},
};

pub(crate) struct Running {
    child: Mutex<Child>,
    id: u32,
}

/// The limit of the memory is for Windows. Here the process sets its own.
pub(crate) fn start(program: &Path, argument: Option<&str>, _: u64) -> io::Result<Started> {
    let (theirs, input) = io::pipe()?;
    let (output, ours) = io::pipe()?;
    // It starts in another folder, where a relative path would lead somewhere else. A name
    // alone is looked up as a shell does it.
    let program = match program.components().count() {
        0 | 1 => program.to_owned(),
        _ => std::path::absolute(program)?,
    };
    let child = Command::new(program)
        .args(argument)
        // The app's variables can hold secrets, and it needs none of them. With a time
        // zone the C library doesn't look for one.
        .env_clear()
        .env("TZ", "UTC0")
        .current_dir("/")
        .stdin(theirs)
        .stdout(ours)
        // A message can quote the file.
        .stderr(Stdio::null())
        .spawn()?;
    let id = child.id();
    let running = Running {
        child: Mutex::new(child),
        id,
    };
    Ok(Started {
        running,
        input,
        output,
    })
}

impl Running {
    fn child(&self) -> MutexGuard<'_, Child> {
        self.child.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends it if it hasn't ended, and waits, so that none is left behind.
    pub fn end(&self) -> Ending {
        let mut child = self.child();
        // Whatever it did before counts, and not this.
        let status = match child.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => {
                let _ = child.kill();
                child.wait().ok()
            }
        };
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::ExitStatusExt;
            if status.and_then(|status| status.signal()) == Some(libc::SIGSYS) {
                return Ending::Forbidden;
            }
        }
        let _ = status;
        Ending::Other
    }

    /// The most memory that it has had so far, in bytes.
    #[cfg(target_os = "linux")]
    pub fn memory(&self) -> Option<u64> {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.id)).ok()?;
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix("VmHWM:"))?;
        let number = line.split_whitespace().next()?;
        Some(number.parse::<u64>().ok()? * 1024)
    }

    /// The memory that it has right now, in bytes. macOS keeps no highest value.
    #[cfg(target_os = "macos")]
    pub fn memory(&self) -> Option<u64> {
        let id = libc::c_int::try_from(self.id).ok()?;
        // SAFETY: zeros are a valid value for this struct of numbers, and it is of the
        // version that is asked for.
        let (known, info) = unsafe {
            let mut info: libc::rusage_info_v2 = std::mem::zeroed();
            let place = (&raw mut info).cast();
            let known = libc::proc_pid_rusage(id, libc::RUSAGE_INFO_V2, place);
            (known, info)
        };
        (known == 0).then_some(info.ri_phys_footprint)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.end();
    }
}
