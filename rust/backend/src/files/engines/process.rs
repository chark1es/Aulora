//! A worker process: started for one request, given its files, and ended whatever it does.
use super::{Answer, WORKER, guard::forbidden};
use std::{
    io::{self, ErrorKind, Read, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Mutex, PoisonError,
        mpsc::{RecvTimeoutError, channel},
    },
    time::Duration,
};

/// The most that is read of an answer. A new version is never larger than a file may be,
/// and `view` keeps to less.
const MOST: u64 = 160 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Limits {
    /// In MiB.
    pub memory: u64,
    pub time: Duration,
}

/// Each section with its length in front.
pub(super) fn send(out: &mut impl Write, sections: &[&[u8]]) -> io::Result<()> {
    for section in sections {
        out.write_all(&(section.len() as u64).to_le_bytes())?;
        out.write_all(section)?;
    }
    out.flush()
}

/// The next section, or `None` at the end.
pub(super) fn receive(from: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 8];
    let mut read = 0;
    while read < length.len() {
        match from.read(&mut length[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(more) => read += more,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let length = u64::from_le_bytes(length);
    // Only what arrives takes memory, whatever the length says.
    let mut section = Vec::new();
    from.take(length).read_to_end(&mut section)?;
    if section.len() as u64 != length {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    Ok(Some(section))
}

fn answer(from: impl Read) -> io::Result<(Answer, Vec<Vec<u8>>)> {
    let mut from = from.take(MOST);
    let first = receive(&mut from)?.ok_or(ErrorKind::UnexpectedEof)?;
    let answer: Answer = serde_json::from_slice(&first)?;
    let sections = match &answer {
        Answer::Done { sections, .. } => *sections,
        _ => 0,
    };
    let mut found = Vec::new();
    for _ in 0..sections {
        found.push(receive(&mut from)?.ok_or(ErrorKind::UnexpectedEof)?);
    }
    Ok((answer, found))
}

fn end(child: &Mutex<Child>) -> Option<ExitStatus> {
    let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
    // It may have ended by itself. Either way it is waited for, so none is left behind.
    let _ = child.kill();
    child.wait().ok()
}

/// Blocks until the worker has answered or has to be stopped, which is `TimedOut`. If it
/// did what it may not, that is `PermissionDenied`.
pub(super) fn run(
    program: &Path,
    limits: Limits,
    sections: &[&[u8]],
) -> io::Result<(Answer, Vec<Vec<u8>>)> {
    let child = Command::new(program)
        .arg(WORKER)
        .arg(limits.memory.to_string())
        .arg(limits.time.as_secs().to_string())
        // The settings hold secrets, and it needs none of them.
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // A panic's message can quote the file.
        .stderr(Stdio::null())
        .spawn()?;
    let child = Mutex::new(child);
    let pipes = {
        let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
        (child.stdin.take(), child.stdout.take())
    };
    let (Some(mut stdin), Some(stdout)) = pipes else {
        end(&child);
        return Err(ErrorKind::BrokenPipe.into());
    };
    let (done, watch) = channel::<()>();
    std::thread::scope(|scope| {
        let child = &child;
        // One that has died reads no more. The answer then says what happened.
        scope.spawn(move || send(&mut stdin, sections).is_ok());
        let clock = scope.spawn(move || {
            let late = watch.recv_timeout(limits.time) == Err(RecvTimeoutError::Timeout);
            if late {
                end(child);
            }
            late
        });
        let found = answer(stdout);
        // Its answer is complete or never will be.
        drop(done);
        let status = end(child);
        let late = clock.join().unwrap_or_default();
        match found {
            Err(_) if late => Err(ErrorKind::TimedOut.into()),
            Err(_) if status.is_some_and(forbidden) => {
                let why = "it made a system call that isn't on its list";
                Err(io::Error::new(ErrorKind::PermissionDenied, why))
            }
            found => found,
        }
    })
}
