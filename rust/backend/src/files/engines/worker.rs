//! The worker's side: it reads one request, answers it and ends. It has no settings, no
//! database and no network connections, and holds nothing but the one file.
use super::super::edit::Refusal;
use super::{
    Answer, Ask, Task, change,
    guard::{self, Guard},
    process::{receive, send},
    view,
};
use std::{io, process::ExitCode};

fn work(task: Task, files: &[Vec<u8>], guard: Guard) -> Result<(Vec<Vec<u8>>, bool), Refusal> {
    let missing = Refusal::No("there was nothing to read".into());
    let base = files.first().ok_or(missing);
    match task.ask {
        Ask::Guard => {
            let odd = |_| Refusal::No("the answer can't be written".into());
            Ok((vec![serde_json::to_vec(&guard).map_err(odd)?], false))
        }
        Ask::View => Ok((view::view(task.format, task.kind, base?)?, false)),
        Ask::Image { part } => Ok((vec![view::image(task.format, &part, base?)?], false)),
        Ask::Drawn => Ok((vec![view::drawn(base?)?], false)),
        Ask::Edit {
            edits,
            by,
            at,
            mixes,
        } => {
            let (base, mut head) = (base?, files.get(1).map(Vec::as_slice));
            if let Some(other) = head.take_if(|_| mixes) {
                change::mixed(task.format, base, other, &edits)?;
            }
            let made = change::change(task.format, base, head, edits, &by, at)?;
            Ok((vec![made.bytes], made.stale_charts))
        }
    }
}

fn serve(guard: Guard) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let task = receive(&mut input)?.ok_or(io::ErrorKind::UnexpectedEof)?;
    let task: Task = serde_json::from_slice(&task)?;
    let mut files = Vec::new();
    while let Some(file) = receive(&mut input)? {
        files.push(file);
    }
    let (answer, found) = match work(task, &files, guard) {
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
    match guard::close(memory, seconds).and_then(serve) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
