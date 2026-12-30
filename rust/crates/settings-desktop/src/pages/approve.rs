//! What a revision of a bot changes, before a person lets it run. An AI client can write one and
//! never deploy it, so this is where somebody reads it.

use aulora_api::{
    Id,
    bots::{Bot, Bots, Deploy, GetRunner, GetSource, Revision, Source, TakeOver},
};
use aulora_client_notes::{Kind, Part, folded, lines};
use aulora_settings::{
    Page,
    bot::{FileChange, changes, plain, variables},
    words::{self, RIGHTS},
};
use aulora_ui_gpui::kit;
use gpui::{Role, SharedString, div, prelude::*};
use std::rc::Rc;

use super::{about, account::change, bots::runner, called, may};
use crate::{form::Form, view::View, when::moment};

/// Drawing a large file all at once takes too long. The rest comes with a button.
const AT_ONCE: usize = 500;
/// How many lines are shown around a change.
const AROUND: usize = 3;
/// Said before the code.
const HIDES: &str = "There are letters in here that nobody sees, or that change the order in which others are read. \
                     Each stands as a mark such as [U+202E]. Code with them can do something else than it seems to.";

#[derive(Debug, PartialEq)]
enum Row {
    Line(Kind, String),
    /// So many lines that are the same.
    Same(usize),
}

impl Row {
    /// As a screen reader says it.
    fn spoken(&self) -> String {
        match self {
            Self::Line(kind, text) => {
                let empty = text.trim().is_empty();
                let text = if empty {
                    "an empty line"
                } else {
                    text.as_str()
                };
                match kind {
                    Kind::Same => text.to_owned(),
                    Kind::Removed => format!("Removed: {text}"),
                    Kind::Added => format!("Added: {text}"),
                }
            }
            Self::Same(1) => "One line is the same".into(),
            Self::Same(many) => format!("{many} lines are the same"),
        }
    }
}

struct File {
    title: String,
    rows: Vec<Row>,
    /// Something in it stands as a mark, because nobody would see it otherwise.
    hides: bool,
}

impl File {
    fn new(change: FileChange<'_>) -> Self {
        let what = match (change.before, change.after) {
            (None, _) => "new",
            (_, None) => "deleted",
            _ => "changed",
        };
        let texts = [
            change.path,
            change.before.unwrap_or_default(),
            change.after.unwrap_or_default(),
        ];
        let [path, before, after] = texts.map(plain);
        let all = lines(&before.0, &after.0);
        let mut rows = vec![];
        for part in folded(&all, AROUND) {
            match part {
                Part::Lines(lines) => {
                    let lines = lines.iter();
                    rows.extend(lines.map(|line| Row::Line(line.kind, line.text.to_owned())));
                }
                Part::Skipped(many) => rows.push(Row::Same(many)),
            }
        }
        Self {
            title: format!("{}, {what}", path.0),
            rows,
            hides: path.1 || before.1 || after.1,
        }
    }
}

/// A revision beside the one that runs. Neither ever changes, so it is worked out once.
pub(crate) struct Compared {
    next: Revision,
    runs: Option<Revision>,
    variables: Vec<String>,
    files: Vec<File>,
    hides: bool,
}

impl Compared {
    fn new(next: &Source, runs: Option<&Source>) -> Self {
        let files: Vec<File> = changes(runs, next).into_iter().map(File::new).collect();
        let variables: Vec<_> = variables(runs, next)
            .iter()
            .map(|words| plain(words))
            .collect();
        Self {
            next: next.revision.clone(),
            runs: runs.map(|runs| runs.revision.clone()),
            hides: files.iter().any(|file| file.hides) || variables.iter().any(|(_, hides)| *hides),
            variables: variables.into_iter().map(|(words, _)| words).collect(),
            files,
        }
    }
}

/// Nothing until both are here.
fn compared(view: &mut View, bot: &Id, revision: i64, form: &Form) -> Option<Rc<Compared>> {
    let model = view.model.clone()?;
    let settings = &model.read(form.cx).settings;
    let found = settings.comparison(bot, revision)?;
    let runs = found.runs.map(|runs| &runs.revision);
    let known = view.compared.as_ref();
    let known = known.filter(|one| one.next == found.next.revision && one.runs.as_ref() == runs);
    if let Some(known) = known {
        return Some(known.clone());
    }
    let new = Rc::new(Compared::new(found.next, found.runs));
    view.compared = Some(new.clone());
    Some(new)
}

pub fn revision(view: &mut View, id: &Id, revision: i64, form: &mut Form) {
    let Some(all) = form.answer(view, &Bots {}) else {
        return;
    };
    let Some(bot) = all.into_iter().find(|one| one.id == *id) else {
        form.text("This bot isn’t here any more.");
        return;
    };
    let source = |revision| GetSource {
        bot: id.clone(),
        revision: Some(revision),
    };
    let runs = bot.deployed.filter(|runs| *runs != revision);
    for one in runs.into_iter().chain([revision]) {
        form.state(view, &format!("source.{one}"), &source(one));
    }
    let Some(found) = compared(view, id, revision, form) else {
        return;
    };
    let by = called(view, &found.next.by, form.cx);
    let by = if found.next.mcp {
        format!("an AI client of {by}")
    } else {
        by
    };
    let at = moment(found.next.at);
    form.text(format!(
        "Revision {revision} of {}, made by {by}, {at}.",
        bot.name
    ));
    differences(view, form, &found, bot.deployed == Some(revision));
    approve(view, form, &bot, revision);
}

fn differences(view: &View, form: &mut Form, found: &Compared, runs: bool) {
    let words = match &found.runs {
        _ if runs => "It is deployed now. This is all of its code.".into(),
        Some(runs) => format!("Compared with revision {}, which runs now.", runs.revision),
        None => "Nothing of this bot is deployed, so all of it is new.".into(),
    };
    form.status("compared", words, false);
    let languages = found.runs.as_ref().map(|runs| runs.language);
    if languages.is_some_and(|language| language != found.next.language) {
        form.text("It is written in another language.");
    }
    if !found.variables.is_empty() {
        form.text(format!("Variables: {}.", found.variables.join(", ")));
    }
    if found.hides {
        form.status("hides", HIDES, true);
    }
    if found.files.is_empty() {
        form.text("The code is the same.");
    }
    let limit = view.picked("lines").and_then(|limit| limit.parse().ok());
    let limit: usize = limit.unwrap_or(AT_ONCE);
    let mut left = limit;
    for (at, file) in found.files.iter().enumerate() {
        form.section(file.title.clone());
        let shown = &file.rows[..file.rows.len().min(left)];
        left -= shown.len();
        if !shown.is_empty() {
            code(form, at, file, shown);
        }
    }
    let all: usize = found.files.iter().map(|file| file.rows.len()).sum();
    if all > limit {
        form.status("rest", format!("{} more lines follow.", all - limit), true);
        let more = (limit + AT_ONCE).to_string();
        form.button(
            "lines",
            "Show more",
            kit::Kind::Other,
            move |view, _, cx| {
                view.pick("lines", more.clone(), cx);
            },
        );
    }
}

/// The lines of one file, with their marks.
fn code(form: &mut Form, file: usize, of: &File, rows: &[Row]) {
    let id = |name: String| form.host.control_id(&format!("settings.code.{name}"));
    let colors = form.colors;
    let rows: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(at, row)| {
            let id = id(format!("{file}.{at}"));
            let (mark, text) = match row {
                Row::Line(kind, text) => {
                    let mark = match kind {
                        Kind::Same => " ",
                        Kind::Removed => "−",
                        Kind::Added => "+",
                    };
                    // An empty line needs its height.
                    let text = if text.is_empty() { " " } else { text.as_str() };
                    (mark, text.to_owned())
                }
                Row::Same(_) => ("⋯", row.spoken()),
            };
            let is = |other| matches!(row, Row::Line(kind, _) if *kind == other);
            let changed = is(Kind::Added) || is(Kind::Removed);
            div()
                .id(id.clone())
                .accessibility_id(id)
                .role(Role::ListItem)
                .aria_label(row.spoken())
                .w_full()
                .px_2()
                .flex()
                .gap_2()
                .when(changed, |x| x.bg(kit::color(colors.surface_2)))
                // Never by color alone: the marks say it too.
                .when(is(Kind::Removed), |x| x.line_through())
                .when(!changed, |x| x.text_color(kit::color(colors.text_muted)))
                .child(div().flex_none().w(kit::space(3)).child(mark))
                .child(div().flex_1().min_w_0().child(SharedString::from(text)))
        })
        .collect();
    let list = id(file.to_string());
    let list = div()
        .id(list.clone())
        .accessibility_id(list)
        .role(Role::List)
        .aria_label(of.title.clone())
        .w_full()
        .flex()
        .flex_col()
        .children(rows);
    form.add(list);
}

/// What it may do is as important as what it wants to do.
fn approve(view: &mut View, form: &mut Form, bot: &Bot, revision: i64) {
    form.section("What it may do");
    let all = RIGHTS.iter().flat_map(|(_, rights)| rights.iter());
    let own = all.filter(|(one, _)| bot.grants.contains(*one));
    let own: Vec<&str> = own.map(|(_, words)| *words).collect();
    form.text(if own.is_empty() {
        "This bot has no rights yet.".to_owned()
    } else {
        format!("This bot may: {}.", own.join(", "))
    });
    let Some(found) = form.answer(view, &GetRunner {}) else {
        return;
    };
    runner(form, &found);
    if !found.hosting {
        return;
    }
    let runs = bot.deployed == Some(revision);
    let action = if runs {
        if let Some(by) = &bot.deployed_by {
            let me = about(view, form.cx, |account, _| account.kept.user.clone()).ok();
            if me.as_ref() == Some(by) {
                return form.text("You deployed it.");
            }
            form.text(format!("{} deployed it.", called(view, by, form.cx)));
        }
        form.text(words::TAKE_OVER);
        "Take it over"
    } else {
        if !bot.enabled {
            form.text("It is switched off, and starts once somebody switches it on.");
        }
        form.text("This exact code runs then, with all of the bot’s variables and rights.");
        "Deploy this revision"
    };
    let can = may(view, form.cx, |rights| rights.bot(bot));
    let (id, holder) = (bot.id.clone(), bot.deployed_by.clone());
    form.guarded("deploy", action, can, move |view, _, cx| {
        let bot = id.clone();
        if runs {
            // As it stands here. By the time that the server reads it, somebody can have stopped it.
            let holder = holder.clone();
            let command = TakeOver {
                bot,
                revision,
                holder,
            };
            change(view, command, cx);
        } else {
            change(view, Deploy { bot, revision }, cx);
        }
    });
}

/// The row of a revision leads here.
pub fn look(view: &mut View, bot: &Id, revision: i64, cx: &mut gpui::Context<View>) {
    let to = Page::Revision(bot.clone(), revision);
    view.go(to, Some(Page::Bot(bot.clone())), cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_says_what_happened_to_it() {
        let file = File::new(FileChange {
            path: "main.py",
            before: Some("a\nb\nc\nd\ne\nold\n"),
            after: Some("a\nb\nc\nd\ne\nnew\n\n"),
        });
        assert_eq!(file.title, "main.py, changed");
        let spoken: Vec<String> = file.rows.iter().map(Row::spoken).collect();
        assert_eq!(spoken[0], "2 lines are the same");
        for words in ["Removed: old", "Added: new", "Added: an empty line"] {
            assert!(spoken.iter().any(|one| one == words), "{spoken:?}");
        }
        let gone = File::new(FileChange {
            path: "lib.py",
            before: Some("a"),
            after: None,
        });
        assert_eq!(gone.title, "lib.py, deleted");
        assert_eq!(gone.rows, [Row::Line(Kind::Removed, "a".into())]);
        assert!(!file.hides && !gone.hides);
    }

    #[test]
    fn letters_that_hide_something_are_seen_and_heard() {
        let file = File::new(FileChange {
            path: "ma\u{200b}in.py",
            before: None,
            after: Some("if ok: \u{202e}}\u{2066}run()\n"),
        });
        assert!(file.hides);
        assert_eq!(file.title, "ma[U+200B]in.py, new");
        assert_eq!(
            file.rows[0].spoken(),
            "Added: if ok: [U+202E]}[U+2066]run()"
        );
    }
}
