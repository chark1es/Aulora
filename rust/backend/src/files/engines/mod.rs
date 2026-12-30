//! The document engines of `rust/files`, connected to the server. They run in a process
//! of their own for each request: see the README.
mod change;
mod fit;
mod guard;
mod places;
mod process;
mod view;
mod worker;

pub(super) use fit::{Part, align, certain, follow, in_place, nearly, says};
pub use guard::WorkerHealth;
pub(super) use places::{Place, Places, half};
pub(super) use view::split;
pub use worker::document_worker;

use super::edit::{Change, Changed, Editor, Refusal};
use crate::{Env, State};
use aulora_api::{
    documents::{Edits, TextKind},
    files::Format,
};
use guard::Guard;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{io::ErrorKind, path::PathBuf, sync::Arc, time::Duration};

/// The argument that makes this program the worker.
pub const WORKER: &str = "document-worker";
/// How long a worker may take, unless `DOCUMENT_SECONDS` says otherwise.
const SECONDS: u64 = 30;
/// How long a request waits for a worker, on top of the time that one may take.
const PATIENCE: Duration = Duration::from_secs(30);

/// Runs the engines in a worker process and passes on what they say.
pub(super) struct Engines {
    program: PathBuf,
    places: Arc<Places>,
    time: Duration,
}

impl Engines {
    pub(super) fn of(env: &Env, places: Arc<Places>) -> Self {
        let number = |name: &str| env.get(name).and_then(|value| value.parse::<u64>().ok());
        let program = env.get("DOCUMENT_WORKER").map(PathBuf::from);
        Self {
            // This program, which `main` turns into a worker by its first argument.
            program: program
                .or_else(|| std::env::current_exe().ok())
                .unwrap_or_else(|| "aulora".into()),
            places,
            time: Duration::from_secs(number("DOCUMENT_SECONDS").unwrap_or(SECONDS).max(1)),
        }
    }
}

/// What the worker is asked. The versions follow it.
#[derive(Serialize, Deserialize)]
struct Task {
    format: Format,
    kind: TextKind,
    ask: Ask,
}

#[derive(Serialize, Deserialize)]
enum Ask {
    /// What keeps the worker in, without any file.
    Guard,
    View,
    Image {
        part: String,
    },
    /// The marks of a PDF drawn into its pages.
    Drawn,
    Edit {
        edits: Edits,
        by: String,
        at: i64,
        /// The second file is the other version of a conflict, and not a newer one.
        mixes: bool,
    },
}

/// What it says. `Done` is followed by the parts of a view, or by the new version.
#[derive(Serialize, Deserialize)]
enum Answer {
    Done { sections: usize, stale_charts: bool },
    No { why: String },
    Moved { why: String },
}

impl Engines {
    fn ask(&self, task: &Task, files: &[&[u8]]) -> Result<(Vec<Vec<u8>>, bool), Refusal> {
        // Without enough memory the decoder of a picture refuses instead of breaking, so
        // there would be no second try. It gets everything at once.
        let picture = matches!(task.format, Format::Png | Format::Jpeg | Format::Webp);
        let broken = || {
            Refusal::No(
                "it took too much time or memory, or it is damaged in a way that stops the editor"
                    .into(),
            )
        };
        let task = serde_json::to_vec(task).map_err(|_| broken())?;
        let mut sections = vec![task.as_slice()];
        sections.extend(files);
        let size: usize = files.iter().map(|file| file.len()).sum();
        let mut whole = picture || self.places.large(size);
        let answer = loop {
            let place = self.places.take(whole, self.time + PATIENCE);
            let place = place.ok_or(Refusal::Busy)?;
            let limits = process::Limits {
                memory: place.memory,
                time: self.time,
            };
            match process::run(&self.program, limits, &sections) {
                // A small file can unpack to a large one. It gets another try with
                // everything, unless that can't help.
                Err(e)
                    if place.shared()
                        && !matches!(
                            e.kind(),
                            ErrorKind::TimedOut | ErrorKind::PermissionDenied
                        ) =>
                {
                    whole = true;
                }
                answer => break answer,
            }
        };
        let (answer, found) = answer.map_err(|e| {
            // The kind of failure only: nothing of the file.
            eprintln!("a document worker failed: {e}");
            broken()
        })?;
        match answer {
            Answer::Done { stale_charts, .. } => Ok((found, stale_charts)),
            Answer::No { why } => Err(Refusal::No(why.into())),
            Answer::Moved { why } => Err(Refusal::Moved(why.into())),
        }
    }
}

impl Engines {
    /// What holds a worker here, or `None` if none answers.
    fn guard(&self) -> Option<Guard> {
        let task = serde_json::to_vec(&Task {
            format: Format::Text,
            kind: TextKind::Text,
            ask: Ask::Guard,
        });
        let limits = process::Limits {
            memory: places::LEAST,
            time: self.time,
        };
        let answer = process::run(&self.program, limits, &[&task.ok()?]);
        serde_json::from_slice(answer.ok()?.1.first()?).ok()
    }
}

/// Starts a worker and says what keeps it in, for `aulora doctor`.
pub async fn examine_workers(state: &State) -> (WorkerHealth, String) {
    let engines = Engines::of(state.env(), state.files().places(state.env()));
    let guard = tokio::task::spawn_blocking(move || engines.guard()).await;
    guard::health(guard.ok().flatten())
}

impl Editor for Engines {
    fn edits(&self, format: Format) -> bool {
        match format {
            Format::Docx | Format::Xlsx | Format::Pptx | Format::Pdf => true,
            Format::Png | Format::Jpeg | Format::Webp | Format::Text => true,
            // Its frames would be lost.
            Format::Gif => false,
            // No program on the server ever opens one of these.
            Format::Film | Format::Sound | Format::Other => false,
        }
    }

    fn view(&self, format: Format, kind: TextKind, bytes: &[u8]) -> Result<Vec<Vec<u8>>, Refusal> {
        let ask = Ask::View;
        Ok(self.ask(&Task { format, kind, ask }, &[bytes])?.0)
    }

    fn image(&self, format: Format, part: &str, bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
        let task = Task {
            format,
            kind: TextKind::Text,
            ask: Ask::Image { part: part.into() },
        };
        let found = self.ask(&task, &[bytes])?.0.pop();
        found.ok_or(Refusal::No("the engine gave nothing back".into()))
    }

    fn drawn(&self, bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
        let task = Task {
            format: Format::Pdf,
            kind: TextKind::Text,
            ask: Ask::Drawn,
        };
        let found = self.ask(&task, &[bytes])?.0.pop();
        found.ok_or(Refusal::No("the editor gave nothing back".into()))
    }

    fn apply(&self, change: &Change) -> Result<Changed, Refusal> {
        let task = Task {
            format: change.format,
            kind: change.kind,
            ask: Ask::Edit {
                edits: change.edits.clone(),
                by: change.by.name.clone(),
                at: change.by.at,
                mixes: change.other.is_some(),
            },
        };
        let mut files = vec![change.base.as_slice()];
        files.extend(change.other.as_deref().or(change.head.as_deref()));
        let (mut found, stale_charts) = self.ask(&task, &files)?;
        let bytes = found.pop();
        let bytes = bytes.ok_or(Refusal::No("the editor gave nothing back".into()))?;
        Ok(Changed {
            bytes,
            stale_charts,
        })
    }
}

/// A new, empty file. The same bytes every time.
pub(super) fn blank(format: Format) -> Result<Vec<u8>, Refusal> {
    let office = |format| aulora_documents::blank(format).map_err(Refusal::from);
    match format {
        Format::Docx => office(aulora_documents::Format::Docx),
        Format::Xlsx => office(aulora_documents::Format::Xlsx),
        Format::Pptx => office(aulora_documents::Format::Pptx),
        Format::Pdf => Ok(aulora_pdf::blank()),
        Format::Text => Ok(Vec::new()),
        Format::Png | Format::Jpeg | Format::Gif | Format::Webp => {
            Err(Refusal::No("a picture can't be made empty".into()))
        }
        Format::Film | Format::Sound | Format::Other => Err(Refusal::No(
            "a file of this kind can't be made empty".into(),
        )),
    }
}

/// How a text file is shown, by its name.
pub(super) fn kind(name: Option<&str>) -> TextKind {
    match aulora_plain::Kind::of(name.unwrap_or_default()) {
        aulora_plain::Kind::Text => TextKind::Text,
        aulora_plain::Kind::Markdown => TextKind::Markdown,
        aulora_plain::Kind::Csv => TextKind::Csv,
        aulora_plain::Kind::Code => TextKind::Code,
    }
}

// The engines' reasons are fixed sentences without anything from the file.
impl From<aulora_documents::Refusal> for Refusal {
    fn from(why: aulora_documents::Refusal) -> Self {
        Self::No(why.0.into())
    }
}
impl From<aulora_pdf::Refusal> for Refusal {
    fn from(why: aulora_pdf::Refusal) -> Self {
        Self::No(why.0.into())
    }
}
impl From<aulora_plain::Refusal> for Refusal {
    fn from(why: aulora_plain::Refusal) -> Self {
        Self::No(why.0.into())
    }
}

/// The wire's names are the engines', written `likeThis` instead of `like_this`.
fn renamed(value: Value, name: fn(&str) -> String) -> Value {
    match value {
        Value::Object(map) => {
            let each = map.into_iter();
            let each = each.map(|(key, value)| (name(&key), renamed(value, name)));
            Value::Object(each.collect())
        }
        Value::Array(list) => {
            let each = list.into_iter().map(|value| renamed(value, name));
            Value::Array(each.collect())
        }
        other => other,
    }
}

fn camel(name: &str) -> String {
    let mut made = String::with_capacity(name.len());
    let mut up = false;
    for c in name.chars() {
        match c {
            '_' => up = true,
            c if up => {
                made.push(c.to_ascii_uppercase());
                up = false;
            }
            c => made.push(c),
        }
    }
    made
}

fn snake(name: &str) -> String {
    let mut made = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            made.push('_');
        }
        made.push(c.to_ascii_lowercase());
    }
    made
}

fn converted<T: DeserializeOwned>(
    value: impl Serialize,
    name: fn(&str) -> String,
) -> Result<T, Refusal> {
    let value = serde_json::to_value(value).map(|value| renamed(value, name));
    let made = value.and_then(serde_json::from_value);
    made.map_err(|_| Refusal::No("this server and its editor don't match".into()))
}

/// From an engine's type to the wire's.
fn to_wire<T: DeserializeOwned>(value: impl Serialize) -> Result<T, Refusal> {
    converted(value, camel)
}

/// From the wire's type to an engine's.
fn from_wire<T: DeserializeOwned>(value: impl Serialize) -> Result<T, Refusal> {
    converted(value, snake)
}

#[cfg(test)]
mod tests;
