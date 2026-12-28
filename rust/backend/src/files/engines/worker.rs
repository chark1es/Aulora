//! The worker's side: it reads one request, answers it and ends. It has no settings, no
//! database and no network connections, and holds nothing but the one file.
use super::super::edit::Refusal;
use super::{
    Answer, Ask, Task, change,
    process::{receive, send},
    view,
};
use std::{io, process::ExitCode};

/// What the operating system may give this process, so that a file that makes an engine
/// go wrong ends this process and nothing else.
#[cfg(target_os = "linux")]
fn tighten(memory: u64, seconds: u64) -> io::Result<()> {
    use rustix::process::{Resource, Rlimit, setrlimit};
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

/// Elsewhere the server's clock and the engines' own limits have to do.
#[cfg(not(target_os = "linux"))]
fn tighten(_: u64, _: u64) -> io::Result<()> {
    Ok(())
}

fn work(task: Task, files: &[Vec<u8>]) -> Result<(Vec<Vec<u8>>, bool), Refusal> {
    let missing = Refusal::No("there was nothing to read".into());
    let base = files.first().ok_or(missing)?;
    match task.ask {
        Ask::View => Ok((view::view(task.format, task.kind, base)?, false)),
        Ask::Edit { edits, by, at } => {
            let head = files.get(1).map(Vec::as_slice);
            let made = change::change(task.format, base, head, edits, &by, at)?;
            Ok((vec![made.bytes], made.stale_charts))
        }
    }
}

fn serve() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let task = receive(&mut input)?.ok_or(io::ErrorKind::UnexpectedEof)?;
    let task: Task = serde_json::from_slice(&task)?;
    let mut files = Vec::new();
    while let Some(file) = receive(&mut input)? {
        files.push(file);
    }
    let (answer, found) = match work(task, &files) {
        Ok((found, stale_charts)) => {
            let sections = found.len();
            let done = Answer::Done {
                sections,
                stale_charts,
            };
            (done, found)
        }
        Err(Refusal::No(why)) => (Answer::No { why: why.into() }, Vec::new()),
        // Only the server's side waits for anything.
        Err(Refusal::Busy) => return Err(io::ErrorKind::WouldBlock.into()),
        Err(Refusal::Moved(why)) => (Answer::Moved { why: why.into() }, Vec::new()),
    };
    let answer = serde_json::to_vec(&answer)?;
    let mut sections = vec![answer.as_slice()];
    sections.extend(found.iter().map(Vec::as_slice));
    send(&mut io::stdout().lock(), &sections)
}

/// Runs this process as a worker. `limits` are the memory in MiB and the seconds.
pub fn document_worker(limits: &[String]) -> ExitCode {
    let number = |at: usize| limits.get(at).and_then(|text| text.parse::<u64>().ok());
    let (Some(memory), Some(seconds)) = (number(0), number(1)) else {
        return ExitCode::FAILURE;
    };
    match tighten(memory, seconds).and_then(|()| serve()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
