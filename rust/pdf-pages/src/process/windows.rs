//! Windows: the process starts in an AppContainer without any capability, which keeps it
//! from the person's files and from the network, and in a job, which limits its memory,
//! lets it start nothing and ends it together with the app.
use super::{Ending, Started};
use std::{
    ffi::{OsStr, OsString, c_void},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::{Mutex, PoisonError},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation},
    Security::{
        FreeSid,
        Isolation::{CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName},
        PSID, SECURITY_CAPABILITIES,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_UILIMIT_DESKTOP,
            JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
            JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
            JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
            JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_UI_RESTRICTIONS,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicUIRestrictions,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{
            CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
            InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, ResumeThread,
            STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
            WaitForSingleObject,
        },
    },
};

/// The name of the container. It is the same for every version of the app.
const NAME: &str = "Aulora.PdfPages";

pub(crate) struct Running {
    process: OwnedHandle,
    /// Closing it ends the process.
    _job: OwnedHandle,
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn check(done: i32) -> io::Result<()> {
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The identity of the container, made on first use.
struct Container(PSID);

impl Container {
    fn open() -> io::Result<Self> {
        // Two at once would find each other's half made.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let name = wide(NAME);
        let mut sid = null_mut();
        // SAFETY: the texts end with a zero, no capability is given, and `sid` is a place
        // for the answer.
        let failed = unsafe {
            let (name, none) = (name.as_ptr(), null());
            let made = CreateAppContainerProfile(name, name, name, none, 0, &mut sid);
            // It is there already, or this account may not make one. Its identity follows
            // from the name either way.
            match made {
                0 => 0,
                _ => DeriveAppContainerSidFromAppContainerName(name, &mut sid),
            }
        };
        if failed != 0 || sid.is_null() {
            return Err(io::Error::from_raw_os_error(failed));
        }
        Ok(Self(sid))
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        // SAFETY: both functions above say to free it like this.
        unsafe {
            FreeSid(self.0);
        }
    }
}

/// What the new process gets beside the usual. What it points to has to live longer.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0;
        // SAFETY: the first call only asks for the size, and always fails.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
        }
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: the list is as large as asked for, and aligned for a pointer.
        check(unsafe {
            InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), count, 0, &mut size)
        })?;
        Ok(Self(list))
    }

    /// # Safety
    /// `value` has to be what goes with `kind`, and has to stay where it is until the
    /// process has started.
    unsafe fn set<T>(&mut self, kind: u32, value: &[T]) -> io::Result<()> {
        // SAFETY: the list was initialized, and the rest is as the caller promises.
        check(unsafe {
            UpdateProcThreadAttribute(
                self.0.as_mut_ptr().cast(),
                0,
                kind as usize,
                value.as_ptr().cast(),
                size_of_val(value),
                null_mut(),
                null(),
            )
        })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: it was initialized in `new`.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}

/// The app's variables can hold secrets. Windows itself needs these two: without the first
/// it starts nothing in a container, and replaces it with the container's own folder.
fn variables() -> Vec<u16> {
    let mut all = Vec::new();
    for (name, usual) in [("LOCALAPPDATA", "C:\\"), ("SystemRoot", "C:\\Windows")] {
        let mut variable = OsString::from(name);
        variable.push("=");
        variable.push(std::env::var_os(name).unwrap_or_else(|| usual.into()));
        all.extend(wide(variable));
    }
    all.push(0);
    all
}

fn job(memory: u64) -> io::Result<OwnedHandle> {
    // SAFETY: both arguments may be null. The handle is new and belongs to nobody else.
    let job = unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(job)
    };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
        | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.ProcessMemoryLimit = usize::try_from(memory.saturating_mul(1 << 20)).unwrap_or(0);
    let screen = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    // SAFETY: each value is of the type that goes with its number, and has that size.
    unsafe {
        check(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        check(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicUIRestrictions,
            (&raw const screen).cast(),
            size_of_val(&screen) as u32,
        ))?;
    }
    Ok(job)
}

/// `memory` is in MiB.
pub(crate) fn start(program: &Path, argument: Option<&str>, memory: u64) -> io::Result<Started> {
    let (theirs, input) = io::pipe()?;
    let (output, ours) = io::pipe()?;
    let job = job(memory)?;
    let container = Container::open()?;
    let handles: [HANDLE; 2] = [theirs.as_raw_handle(), ours.as_raw_handle()];
    for handle in handles {
        // SAFETY: the handle is open.
        check(unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) })?;
    }
    let capabilities = [SECURITY_CAPABILITIES {
        AppContainerSid: container.0,
        ..Default::default()
    }];
    let mut attributes = Attributes::new(2)?;
    // SAFETY: both values are what goes with their kind, and live until this returns.
    unsafe {
        attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities)?;
        // It inherits these two and nothing else that the app has open.
        attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
    }
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.lpAttributeList = attributes.0.as_mut_ptr().cast();
    let variables = variables();
    let (path, folder) = (wide(program), program.parent().map(wide));
    // The argument is a word of ours, never something with spaces or quotes.
    let mut command = wide(format!(
        "\"aulora-pdf-worker\" {}",
        argument.unwrap_or_default()
    ));
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: every text ends with a zero, the variables with two, and everything that is
    // pointed to lives until this returns.
    check(unsafe {
        CreateProcessW(
            path.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED
                | CREATE_UNICODE_ENVIRONMENT
                | DETACHED_PROCESS
                | EXTENDED_STARTUPINFO_PRESENT,
            variables.as_ptr().cast::<c_void>(),
            folder.as_ref().map_or(null(), |folder| folder.as_ptr()),
            (&raw const startup).cast(),
            &mut made,
        )
    })?;
    // SAFETY: both handles are new and belong to nobody else.
    let (process, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(made.hProcess),
            OwnedHandle::from_raw_handle(made.hThread),
        )
    };
    // It hasn't run yet, so nothing of it is ever outside of the job.
    // SAFETY: the three handles are open.
    let ready = unsafe {
        check(AssignProcessToJobObject(
            job.as_raw_handle(),
            process.as_raw_handle(),
        ))
        .and_then(|()| match ResumeThread(thread.as_raw_handle()) {
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Ok(()),
        })
    };
    let running = Running { process, _job: job };
    if let Err(e) = ready {
        running.end();
        return Err(e);
    }
    Ok(Started {
        running,
        input,
        output,
    })
}

impl Running {
    /// Ends it if it hasn't ended, and waits. Windows doesn't end it for something that
    /// it may not do: that only fails.
    pub fn end(&self) -> Ending {
        // SAFETY: the handle is open. Ending what has ended fails, and does no harm.
        unsafe {
            TerminateProcess(self.process.as_raw_handle(), 1);
            WaitForSingleObject(self.process.as_raw_handle(), INFINITE);
        }
        Ending::Other
    }

    /// The most memory that it has had so far, in bytes.
    pub fn memory(&self) -> Option<u64> {
        let mut found = PROCESS_MEMORY_COUNTERS::default();
        let size = size_of_val(&found) as u32;
        // SAFETY: the handle is open, and `found` has the size that is given.
        let known =
            unsafe { K32GetProcessMemoryInfo(self.process.as_raw_handle(), &mut found, size) };
        (known != 0).then_some(found.PeakWorkingSetSize as u64)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.end();
    }
}
