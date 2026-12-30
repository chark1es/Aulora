//! Files that someone adds: what they are, what they say about where they were taken, and the
//! question that comes before others can read them.

use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
};

use aulora_api::{
    Id,
    files::{FilePlace, Person},
};
use aulora_client_files::making;
use aulora_conversation::Picked;
use aulora_drive::{Ask, Doing, Finding, Source, Take, Telling};
use aulora_local_files::{disk, folder};
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{Context, Div, FocusHandle, Role, SharedString, Stateful, Window, div, prelude::*};

const TOO_MANY: &str = "Only the first 2,000 files of this folder were added.";
const NOTHING: &str = "There is no file in it that can be added.";
/// What to say after nobody answered.
pub const LEFT: &str = "Nothing was added.";

/// A file as it is on the disk, and what it says.
pub struct Chosen {
    picked: Picked,
    /// The folder that it lies in, for one that came with a folder.
    within: String,
    told: disk::Told,
}

impl Chosen {
    /// Looks at one file, and `into` it if others will read it.
    pub fn look(path: &Path, into: bool) -> Result<Self, String> {
        Ok(Self::new(disk::look(path)?, String::new(), into))
    }

    fn new(picked: Picked, within: String, into: bool) -> Self {
        let told = if into {
            disk::told(&picked)
        } else {
            disk::Told::Nothing
        };
        Self {
            picked,
            within,
            told,
        }
    }

    fn finding(&self) -> Finding {
        match &self.told {
            disk::Told::Nothing => Finding::Nothing,
            disk::Told::This(kind, tells, _) => Finding::Tells(*kind, *tells),
            disk::Told::Unsure => Finding::Unsure,
        }
    }

    /// What leaves after this answer.
    fn take(self, take: Take) -> Option<(Source, String)> {
        let picked = match (take, self.told) {
            (Take::AsItIs, _) => self.picked,
            (Take::Clean, disk::Told::This(_, _, clean)) => clean,
            // There is nothing clean, so nothing goes.
            (Take::Clean | Take::Leave, _) => return None,
        };
        Some((source(picked), self.within))
    }
}

/// Single files, or a whole folder with its name.
pub struct Batch {
    pub folder: Option<String>,
    pub files: Vec<Chosen>,
}

/// What becomes of them.
pub enum Goal {
    New(FilePlace, Vec<Person>),
    /// A new version of this file, over the one that somebody saw.
    Over(Id, i64),
}

/// Files that somebody chose. None of them leaves before every question is answered.
pub struct Adding {
    pub goal: Goal,
    batches: Vec<Batch>,
    telling: Telling,
}

/// What goes to the server: for each batch the folder's name, and its files.
pub type Going = Vec<(Option<String>, Vec<(Source, String)>)>;

impl Adding {
    pub fn new(batches: Vec<Batch>, goal: Goal) -> Self {
        let files = batches.iter().flat_map(|batch| &batch.files);
        let files = files.map(|file| (file.picked.name.clone(), file.finding()));
        let telling = Telling::new(files.collect(), Doing::Add);
        Self {
            goal,
            batches,
            telling,
        }
    }

    pub fn answer(&mut self, take: Take) {
        self.telling.answer(take);
    }

    /// Nothing is left to ask, so this is what goes. Otherwise it comes back.
    pub fn settle(self) -> Result<(Goal, Going), Self> {
        let Some(takes) = self.telling.takes() else {
            return Err(self);
        };
        let mut takes = takes.into_iter();
        let mut going = vec![];
        for batch in self.batches {
            // The shorter one ends it, and both are as long as each other.
            let files = batch.files.into_iter().zip(takes.by_ref());
            let files: Vec<_> = files.filter_map(|(file, take)| file.take(take)).collect();
            if !files.is_empty() {
                going.push((batch.folder, files));
            }
        }
        Ok((self.goal, going))
    }

    /// The question with its two answers. Nothing is chosen beforehand, and `None` as an answer
    /// means that nothing goes.
    pub fn draw<V: 'static>(
        &self,
        colors: &'static aulora_tokens::Palette,
        id: impl Fn(&str) -> SharedString,
        focus: &FocusHandle,
        cx: &Context<V>,
        act: fn(&mut V, Option<Take>, &mut Window, &mut Context<V>),
    ) -> Option<Stateful<Div>> {
        let ask = self.telling.ask()?;
        Some(question(&ask, colors, id, focus, cx, act))
    }
}

/// A question with its two answers. `act` hears `None` if somebody goes away from it.
pub fn question<V: 'static>(
    ask: &Ask,
    colors: &'static aulora_tokens::Palette,
    id: impl Fn(&str) -> SharedString,
    focus: &FocusHandle,
    cx: &Context<V>,
    act: fn(&mut V, Option<Take>, &mut Window, &mut Context<V>),
) -> Stateful<Div> {
    let words = match &ask.name {
        Some(name) => format!("{name}: {}", ask.text),
        None => ask.text.clone(),
    };
    // An answer is for this very question. Another one can come while a pointer is down.
    let mut own = DefaultHasher::new();
    words.hash(&mut own);
    let own = own.finish();
    let answers = ask.answers.map(|(take, words)| {
        let name = match take {
            Take::Clean => "ask.clean",
            Take::AsItIs => "ask.as-it-is",
            Take::Leave => "ask.leave",
        };
        let name = format!("{name}.{own:x}");
        kit::button(colors, id(&name), words, Kind::Other, true)
            .on_click(cx.listener(move |this, _, w, cx| act(this, Some(take), w, cx)))
    });
    let own = id("ask");
    div()
        .id(own.clone())
        .accessibility_id(own)
        .role(Role::Group)
        .aria_label("Question about the files")
        .track_focus(focus)
        .flex()
        .flex_col()
        .flex_none()
        .gap_2()
        .mx_4()
        .my_2()
        .p_3()
        .rounded(kit::space(1))
        .bg(kit::color(colors.surface_2))
        .child(kit::status(colors, id("ask.words"), words, true))
        .child(div().flex().flex_wrap().gap_2().children(answers))
}

fn source(picked: Picked) -> Source {
    Source {
        source: picked.source,
        name: picked.name,
        mime: picked.mime,
        size: picked.size,
        modified: picked.modified,
    }
}

/// Looks at everything that someone chose, and into folders. `into` says whether others will
/// read it.
pub fn gather(paths: &[PathBuf], into: bool) -> (Vec<Batch>, Option<String>) {
    let mut problem = None;
    let (mut single, mut batches) = (vec![], vec![]);
    for path in paths {
        if !path.is_dir() {
            match Chosen::look(path, into) {
                Ok(file) => single.push(file),
                Err(why) => problem = Some(why),
            }
            continue;
        }
        let walked = folder::walk(path).unwrap_or_default();
        if walked.is_cut {
            problem = Some(TOO_MANY.into());
        } else if !walked.unread.is_empty() {
            problem = Some(format!(
                "These can’t be read: {}.",
                walked.unread.join(", ")
            ));
        }
        let files = walked.files.into_iter();
        let files = files.filter(|(own, _)| !making::is_clutter(&own.name));
        let files: Vec<_> = files
            .map(|(picked, within)| Chosen::new(picked, within, into))
            .collect();
        if files.is_empty() {
            problem = Some(NOTHING.into());
        } else {
            let name = path.file_name().map(|name| name.to_string_lossy());
            let folder = Some(name.unwrap_or_default().into_owned());
            batches.push(Batch { folder, files });
        }
    }
    if !single.is_empty() {
        batches.push(Batch {
            folder: None,
            files: single,
        });
    }
    (batches, problem)
}
