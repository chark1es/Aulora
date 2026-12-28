//! An open file: what it is, whether what was typed is saved, its versions, and what it holds.

use std::collections::HashSet;

use aulora_account::Account;
use aulora_api::{
    Id,
    documents::{Content, Edits},
    files::{Decision, Side},
};
use aulora_client_files::{
    history,
    rights::Rights,
    session::{State, Stop},
    viewer::{Pdf, Shown, Viewer},
    words::{clean, size},
};
use aulora_drive::{Drive, Fresh, Say, Sheet, Take, typed};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, ObjectFit, PathPromptOptions, Role, ScrollHandle, SharedString, Stateful,
    Subscription, Window, div, img, prelude::*, px, uniform_list,
};
use jiff::tz::TimeZone;

use crate::{
    adding::{Adding, LEFT},
    browser::save_as,
    look::{
        Line, Look, Spot, Table, cell_change, letters, line_change, lines, name_of, tables,
        text_change, with_steps,
    },
    model::{Files, Heard, MOST_SHOWN, Picture},
    section::{age, moment},
};

/// Longer texts are shown, and changed elsewhere.
const MOST_TYPED: usize = 200_000;
/// So many lines of a text are in view.
const LINES: usize = 40;
/// So many pages are drawn at once.
const PAGES: usize = 3;

const TOO_LONG: &str = "This text is too long to be changed here.";
const ODD_LINES: &str = "This text has line ends that can’t be changed here yet.";
const APPROXIMATE: &str =
    "Lines and pages can break elsewhere than in the program it was made with.";
const CHARTS: &str = "Charts in this file show the old numbers until Excel opens it.";
const TOO_LARGE: &str = "This picture is too large to be shown. You can still save it.";
const BROKEN: &str = "This can’t be shown. You can still save the file.";

type Colors = &'static aulora_tokens::Palette;

/// What is beside the content.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Beside {
    History,
    Conflicts,
}

/// The content as this view draws it. It stays until the next version is here as a whole.
struct Held {
    revision: i64,
    lines: Vec<Line>,
    tables: Vec<Table>,
    content: Content,
}

/// A line or a cell that someone changes.
enum Editing {
    Line(Spot, Field),
    /// Of the table that is shown.
    Cell(usize, usize, Field),
}

/// Someone types into a text.
struct Writing {
    field: Field,
    /// What the shared state knows of it.
    known: String,
    _follows: Subscription,
}

pub struct FileView {
    files: Entity<Files>,
    host: Host,
    id: Id,
    /// The title that the tab has.
    named: SharedString,
    beside: Option<Beside>,
    /// An older version that is shown instead of the current one.
    looking: Option<i64>,
    held: Option<Held>,
    writing: Option<Writing>,
    editing: Option<Editing>,
    /// The sheet that is shown.
    table: usize,
    /// The picture's version, and its number in the model.
    picture: Option<(i64, u64)>,
    /// The first page of a PDF that is shown.
    page: usize,
    /// Pages whose text was asked for, and of which version.
    texts: (Option<i64>, HashSet<u32>),
    /// A new version that waits for an answer.
    asking: Option<Adding>,
    /// Where the question is.
    asks: FocusHandle,
    /// What gets the keyboard once it is drawn.
    next: Option<FocusHandle>,
    said: Option<(SharedString, bool)>,
    acts: Vec<u64>,
    zone: TimeZone,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _follows: [Subscription; 3],
}

impl FileView {
    pub fn new(files: Entity<Files>, host: Host, id: Id, cx: &mut Context<Self>) -> Self {
        files.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.open_file(&id, now));
        });
        let follows = [
            cx.observe(&files, |this, _, cx| {
                this.follow(cx);
                cx.notify();
            }),
            cx.subscribe(&files, |this, _, heard: &Heard, cx| this.hear(&heard.0, cx)),
            cx.on_release(|this, cx| {
                let (id, picture) = (this.id.clone(), this.picture);
                this.files.update(cx, |files, cx| {
                    if let Some((_, view)) = picture {
                        files.close_picture(view, cx);
                    }
                    files.close_pages(&id);
                    files.call(cx, |drive, now| drive.close_file(&id, now));
                });
            }),
        ];
        // The shell opens the screen, and can't be asked until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, Self::follow);
        });
        Self {
            files,
            host,
            id,
            named: SharedString::default(),
            beside: None,
            looking: None,
            held: None,
            writing: None,
            editing: None,
            table: 0,
            picture: None,
            page: 0,
            texts: (None, HashSet::new()),
            asking: None,
            asks: cx.focus_handle(),
            next: None,
            said: None,
            acts: vec![],
            zone: TimeZone::system(),
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            _follows: follows,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("file.{name}"))
    }

    fn sheet<'a>(&self, cx: &'a App) -> Option<&'a Sheet> {
        self.files.read(cx).drive(cx)?.file(&self.id)
    }

    fn name(&self, cx: &App) -> String {
        let name = self.sheet(cx).and_then(|sheet| sheet.file()?.name.clone());
        clean(&name.unwrap_or_default())
    }

    fn call(
        &self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Drive, aulora_drive::Now) -> aulora_drive::Out,
    ) {
        self.files.update(cx, |files, cx| files.call(cx, call));
    }

    fn act(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Drive, aulora_drive::Now) -> (u64, aulora_drive::Out),
    ) {
        let act = self.files.update(cx, |files, cx| files.with(cx, call));
        self.acts.extend(act);
        self.said = None;
        cx.notify();
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        match say {
            Say::Acted { act, result } if self.acts.contains(act) => {
                self.acts.retain(|own| own != act);
                if let Err(why) = result {
                    self.said = Some((why.clone().into(), true));
                }
            }
            Say::Saved { act, .. } if self.acts.contains(act) => {
                self.acts.retain(|own| own != act);
                (self.looking, self.beside) = (None, None);
                self.said = Some(("Done.".into(), false));
            }
            Say::Speak(words) => self.said = Some((words.clone().into(), false)),
            // Others' changes are in it. What is on screen is no longer what is saved.
            Say::Reread(file) if *file == self.id => self.held = None,
            // The words are nowhere else any more. They stay on screen until someone took them.
            Say::Rescue(all) => {
                let own = all.iter().find(|one| one.file == self.id);
                let Some(own) = own else { return };
                cx.write_to_clipboard(ClipboardItem::new_string(own.text.clone()));
                let words = "What you typed couldn’t be saved. It is in your clipboard.";
                self.said = Some((words.into(), true));
            }
            _ => return,
        }
        cx.notify();
    }

    /// Takes over what the shared state has: the title, and the content once it is whole.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet(cx) else {
            // Nobody is signed in there any more.
            (self.held, self.writing, self.editing) = (None, None, None);
            return;
        };
        if sheet.fresh().is_gone() {
            (self.held, self.writing, self.editing) = (None, None, None);
        }
        let revision = self
            .looking
            .or(sheet.content().map(|(revision, _)| revision));
        let content = revision.and_then(|revision| {
            let (there, all) = sheet.progress(revision);
            let whole = all == Some(there);
            Some((revision, sheet.content_of(revision).filter(|_| whole)?))
        });
        let known = self.held.as_ref().map(|held| held.revision);
        // Whoever types has more on screen than the server. That comes with a later version.
        let types = sheet.unsaved().is_some() && sheet.stop().is_none() && known.is_some();
        let new = content.filter(|(revision, _)| known != Some(*revision) && !types);
        let unsaved = sheet.unsaved();
        let may = sheet.shown().is_some_and(|shown| shown.edit);
        let picture = self.wanted_picture(sheet);
        if let Some((revision, content)) = new {
            let held = Held {
                revision,
                lines: lines(content),
                tables: tables(content),
                content: content.clone(),
            };
            let looks = self.looking.is_some();
            if let Content::Text(text) = &held.content {
                let text = text.text.concat();
                let steps = unsaved.as_ref().and_then(|edits| with_steps(&text, edits));
                self.write(text, steps, may && !looks, cx);
            }
            self.table = self.table.min(held.tables.len().saturating_sub(1));
            self.held = Some(held);
            self.editing = None;
        }
        if let Some(revision) = picture {
            let id = self.id.clone();
            let old = self.picture.take();
            let view = self.files.update(cx, |files, cx| {
                if let Some((_, old)) = old {
                    files.close_picture(old, cx);
                }
                files.open_picture(&id, revision, cx)
            });
            self.picture = Some((revision, view));
        }
        self.show_pages(cx);
        let name: SharedString = self.name(cx).into();
        if name != self.named {
            self.named = name.clone();
            self.host.set_title(name, cx);
        }
    }

    /// The version whose picture has to be loaded, if it is another one than before.
    fn wanted_picture(&self, sheet: &Sheet) -> Option<i64> {
        let (file, shown) = (sheet.file()?, sheet.shown()?);
        let is_new = self
            .picture
            .is_none_or(|(revision, _)| revision != file.revision);
        let fits = file.size <= MOST_SHOWN;
        (shown.viewer == Viewer::Picture && shown.bytes && is_new && fits).then_some(file.revision)
    }

    // Typing into a text.

    /// Shows a text in a field, with what wasn't saved before. A field that changes the text by
    /// itself isn't used for typing.
    fn write(&mut self, text: String, steps: Option<String>, may: bool, cx: &mut Context<Self>) {
        let fits = may && text.len() <= MOST_TYPED;
        if !fits {
            self.writing = None;
            return;
        }
        let shown = steps.unwrap_or_else(|| text.clone());
        let field = match &self.writing {
            Some(writing) => writing.field.clone(),
            None => Field::text(self.id("text"), "Text of the file", LINES, cx),
        };
        // Known first, so that this isn't taken for typing.
        if let Some(writing) = &mut self.writing {
            writing.known.clone_from(&shown);
        }
        if *field.value(cx) != *shown {
            field.set_value(shown.clone(), cx);
        }
        if *field.value(cx) != *shown {
            self.writing = None;
            return;
        }
        if self.writing.is_none() {
            let follows = field.observe(cx, Self::typed);
            self.writing = Some(Writing {
                field,
                known: shown,
                _follows: follows,
            });
        }
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let Some(writing) = &mut self.writing else {
            return;
        };
        let value = writing.field.value(cx);
        let Some(edits) = text_change(&writing.known, &value) else {
            return;
        };
        let before = std::mem::replace(&mut writing.known, value.to_string());
        if let Err(why) = self.edit(edits, cx) {
            // It can't be kept, so it must not look as if it were.
            if let Some(writing) = &mut self.writing {
                writing.known.clone_from(&before);
                let field = writing.field.clone();
                field.set_value(before, cx);
            }
            self.said = Some((why.into(), true));
        }
        cx.notify();
    }

    fn edit(&self, edits: Edits, cx: &mut Context<Self>) -> Result<(), String> {
        let id = self.id.clone();
        let result = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.edit(&id, edits, now))
        });
        result.unwrap_or_else(|| Err("You aren’t signed in here any more.".into()))
    }

    // Changing a line or a cell.

    fn enter_line(&mut self, spot: Spot, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let field = Field::text(self.id("line"), "Text of this line", 6, cx);
        field.set_value(text.to_owned(), cx);
        w.focus(&field.focus_handle(cx), cx);
        self.editing = Some(Editing::Line(spot, field));
        cx.notify();
    }

    fn enter_cell(&mut self, row: usize, column: usize, w: &mut Window, cx: &mut Context<Self>) {
        let table = self
            .held
            .as_ref()
            .and_then(|held| held.tables.get(self.table));
        let Some(table) = table else { return };
        let cell = table.get(row, column);
        let typed = cell.map(|cell| cell.typed.clone()).unwrap_or_default();
        let label = format!("Content of {}", name_of(row, column));
        let field = Field::line(self.id("cell"), label, cx);
        field.set_value(typed, cx);
        w.focus(&field.focus_handle(cx), cx);
        self.editing = Some(Editing::Cell(row, column, field));
        cx.notify();
    }

    /// Takes over what is in the field, and shows it at once. The server's own view of it comes
    /// with the next version.
    fn finish(&mut self, cx: &mut Context<Self>) {
        let (Some(editing), Some(held)) = (self.editing.take(), &self.held) else {
            return;
        };
        cx.notify();
        let table = self.table;
        let (edits, value) = match &editing {
            Editing::Line(spot, field) => {
                let line = held.lines.iter().find(|line| line.spot == Some(*spot));
                let value = field.value(cx).to_string();
                (
                    line.and_then(|line| line_change(*spot, &line.text, &value)),
                    value,
                )
            }
            Editing::Cell(row, column, field) => {
                let value = field.value(cx).to_string();
                let table = held.tables.get(table);
                let edits =
                    table.and_then(|it| cell_change(&held.content, it, (*row, *column), &value));
                (edits, value)
            }
        };
        let Some(edits) = edits else { return };
        if let Err(why) = self.edit(edits, cx) {
            self.said = Some((why.into(), true));
            return;
        }
        let Some(held) = &mut self.held else { return };
        match editing {
            Editing::Line(spot, _) => {
                let line = held.lines.iter_mut().find(|line| line.spot == Some(spot));
                if let Some(line) = line {
                    line.text = value;
                }
            }
            Editing::Cell(row, column, _) => {
                if let Some(table) = held.tables.get_mut(table) {
                    let mut cell = table.get(row, column).cloned().unwrap_or_default();
                    // What it comes to is known only once the server has worked it out.
                    cell.shown.clone_from(&value);
                    cell.holds = matches!(held.content, Content::Workbook(_))
                        .then(|| crate::look::meant(&value));
                    (cell.typed, cell.note) = (value, None);
                    table.put(row, column, cell);
                }
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers != Modifiers::default() || event.is_held {
            return;
        }
        if stroke.key == "escape" && self.asks.contains_focused(w, cx) {
            self.answer(None, w, cx);
            cx.stop_propagation();
            return;
        }
        let field = match &self.editing {
            Some(Editing::Line(_, field) | Editing::Cell(_, _, field)) => field.clone(),
            None => return,
        };
        if !field.focus_handle(cx).is_focused(w) || field.is_composing(cx) {
            return;
        }
        match stroke.key.as_str() {
            "enter" => self.finish(cx),
            "escape" => self.editing = None,
            _ => return,
        }
        w.focus(&self.focus, cx);
        cx.notify();
        cx.stop_propagation();
    }

    // Pages of a PDF.

    fn show_pages(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        let from = self.page;
        let (of, asked) = &mut self.texts;
        self.files.update(cx, |files, cx| {
            let time = files.server_time(cx);
            let sheet = files.drive(cx).and_then(|drive| drive.file(&id));
            let Some(pages) = sheet.and_then(Sheet::pages) else {
                return;
            };
            let revision = sheet.and_then(Sheet::file).map(|file| file.revision);
            if *of != revision {
                (*of, *asked) = (revision, HashSet::new());
            }
            let to = (from + PAGES).min(pages.len());
            let wanted = pages.pictures(from..to, WIDE, time);
            if wanted.is_empty() && to > from {
                files.call(cx, |drive, now| drive.renew_pages(&id, false, now));
            } else {
                files.show_pages(&id, wanted, cx);
            }
            for page in from..to {
                let page = u32::try_from(page).unwrap_or(u32::MAX);
                if asked.insert(page) {
                    files.call(cx, |drive, now| drive.read_page(&id, page, now));
                }
            }
        });
    }

    fn turn(&mut self, on: bool, cx: &mut Context<Self>) {
        let count = self
            .sheet(cx)
            .and_then(Sheet::pages)
            .map_or(0, |it| it.len());
        self.page = if on {
            (self.page + PAGES).min(count.saturating_sub(1))
        } else {
            self.page.saturating_sub(PAGES)
        };
        self.show_pages(cx);
        cx.notify();
    }

    // What someone does beside that.

    fn replace(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Upload".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let begun = this.update(cx, |this, cx| {
                let id = this.id.clone();
                this.files
                    .update(cx, |files, cx| files.replace(id, path, cx))
            });
            let Ok(begun) = begun else { return };
            let asks = begun.await;
            let _ = this.update(cx, |this, cx| {
                if asks.is_some() {
                    this.asking = asks;
                    this.next = Some(this.asks.clone());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Someone answers the question about a new version that says where it was taken.
    fn answer(&mut self, take: Option<Take>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(mut adding) = self.asking.take() else {
            return;
        };
        match take {
            Some(take) => {
                adding.answer(take);
                let files = self.files.clone();
                self.asking = files.update(cx, |files, cx| files.send(adding, cx));
            }
            None => self.said = Some((LEFT.into(), false)),
        }
        self.next = Some(self.focus.clone());
        cx.notify();
    }

    fn open_side(&mut self, side: Beside, cx: &mut Context<Self>) {
        self.beside = (self.beside != Some(side)).then_some(side);
        self.looking = None;
        if self.beside == Some(Beside::History) {
            let id = self.id.clone();
            self.call(cx, |drive, now| drive.history(&id, now));
        }
        self.held = None;
        self.follow(cx);
        cx.notify();
    }

    /// Shows an older version, or the current one again.
    fn look_at(&mut self, revision: Option<i64>, cx: &mut Context<Self>) {
        self.looking = revision;
        if let Some(revision) = revision {
            let id = self.id.clone();
            self.call(cx, |drive, now| drive.read_version(&id, revision, now));
        }
        (self.held, self.editing) = (None, None);
        self.follow(cx);
        cx.notify();
    }

    fn decide(&mut self, conflict: i64, keep: Option<Side>, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet(cx) else { return };
        let (Some(compared), Some(file)) = (sheet.compare(conflict), sheet.file().cloned()) else {
            return;
        };
        self.act(cx, |drive, now| {
            let decision = match (keep, drive.new_id()) {
                (Some(side), _) => Decision::Keep { side },
                (None, Some(new)) => {
                    let name = file.name.clone().unwrap_or_default();
                    let name = aulora_client_files::conflict::name_beside(&name, "other version");
                    compared.keep_both(Side::Current, new, name, &file)
                }
                (None, None) => return (0, drive.tick(now)),
            };
            drive.decide(&compared, decision, now)
        });
    }

    /// Somebody else was faster. `mine` puts what was typed over the version that is shown now.
    fn settle(&mut self, mine: bool, cx: &mut Context<Self>) {
        let now_there = self.sheet(cx).and_then(|sheet| match sheet.content()?.1 {
            Content::Text(text) => Some(text.text.concat()),
            _ => None,
        });
        let own = self.writing.as_ref().map(|writing| writing.known.clone());
        let edits = match (mine, now_there, own) {
            (true, Some(there), Some(own)) => text_change(&there, &own),
            _ => None,
        };
        let id = self.id.clone();
        self.call(cx, |drive, now| drive.go_on(&id, edits, now));
        self.held = None;
        self.follow(cx);
        cx.notify();
    }
}

/// The width in which pages are drawn.
const WIDE: u32 = 960;

/// What stands beside the name, about what was typed.
fn state_words(state: State, online: bool) -> (&'static str, bool) {
    match state {
        State::Saved => ("Saved", false),
        State::Unsaved | State::Saving if online => ("Saving…", false),
        State::Unsaved | State::Saving | State::Waiting(_) => (
            "Not saved yet. It is kept on this computer and saved later.",
            false,
        ),
        State::SignIn => ("Not saved yet. Sign in again to save it.", true),
        State::Stopped => ("Not saved. Look at it below.", true),
    }
}

impl FileView {
    fn button(
        &self,
        name: &str,
        words: impl Into<SharedString>,
        enabled: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        kit::button(colors, self.id(name), words, Kind::Other, enabled).when(enabled, |x| {
            x.on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
        })
    }

    fn head(&self, sheet: &Sheet, account: &Account, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let files = self.files.read(cx);
        let now = files.server_time(cx);
        let online = files.drive(cx).is_some_and(Drive::is_online);
        let file = sheet.file();
        let rights = file.map(|file| Rights {
            file,
            user: &account.kept.user,
        });
        let may = |of: fn(&Rights<'_>) -> bool| rights.as_ref().is_some_and(of);
        let (state, problem) = state_words(sheet.saving(), online);
        let by = file.map(|file| {
            let by = if file.saved_by == account.kept.user {
                "you"
            } else {
                account.lists.called(&file.saved_by)
            };
            let bytes = size(u64::try_from(file.size).unwrap_or_default());
            format!(
                "Saved by {by}, {}, {bytes}",
                moment(file.saved_at, now, &self.zone)
            )
        });
        let shown = sheet.shown();
        let notes = [
            age(sheet.fresh(), now, &self.zone),
            shown.and_then(|shown| shown.why.as_ref().map(|why| why.message().to_owned())),
            shown
                .is_some_and(|it| it.approximate)
                .then(|| APPROXIMATE.into()),
            sheet.has_stale_charts().then(|| CHARTS.into()),
            sheet
                .is_behind()
                .then(|| "There is a newer version. It is being loaded.".into()),
            self.looking
                .map(|it| format!("You are looking at version {it}. It can’t be changed.")),
        ];
        let conflicts = sheet.conflicts().len();
        let conflicts = (conflicts > 0).then(|| {
            let words = format!("Decide between versions ({conflicts})");
            self.button("conflicts", words, true, cx, |this, cx| {
                this.open_side(Beside::Conflicts, cx);
            })
        });
        let back = self.looking.map(|_| {
            self.button(
                "current",
                "Back to the current version",
                true,
                cx,
                |this, cx| {
                    this.look_at(None, cx);
                },
            )
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(kit::title(self.id("title"), self.name(cx)))
            .children(by.map(|by| kit::muted(colors, by)))
            .child(kit::status(colors, self.id("state"), state, problem))
            .children(notes.into_iter().flatten().map(|it| kit::muted(colors, it)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(back)
                    .child(self.button(
                        "save",
                        "Save to this computer",
                        may(|it| it.read().is_ok()),
                        cx,
                        |this, cx| {
                            let name = this.name(cx);
                            save_as(&this.files, this.id.clone(), this.looking, &name, cx);
                        },
                    ))
                    .child(self.button(
                        "replace",
                        "Upload a new version",
                        may(|it| it.save().is_ok()) && online,
                        cx,
                        Self::replace,
                    ))
                    .child(
                        self.button("history", "Versions", file.is_some(), cx, |this, cx| {
                            this.open_side(Beside::History, cx);
                        }),
                    )
                    .children(conflicts),
            )
    }

    /// Why nothing is saved, and what can be done about it.
    fn stopped(&self, stop: &Stop, sheet: &Sheet, cx: &Context<Self>) -> Option<Div> {
        let colors = self.host.colors(cx);
        let words: String = match stop {
            // It goes on by itself once the new version is here.
            Stop::Read { review } if review.is_empty() && sheet.unsaved().is_none() => return None,
            Stop::Read { .. } => {
                "Others have changed this file too. Look at it as it is now.".into()
            }
            Stop::Moved { why, .. } => format!("Somebody was faster. {why}"),
            Stop::Conflict(_) => "Your version is saved beside the current one.".into(),
            Stop::Unsure => "Nobody can say whether your change arrived.".into(),
            Stop::Refused(why) => why.clone(),
            Stop::Gone => return None,
        };
        let own = sheet
            .unsaved()
            .map(|edits| typed(&edits))
            .unwrap_or_default();
        let is_text = self.writing.is_some();
        let conflict = matches!(stop, Stop::Conflict(_));
        let ways = [
            (is_text && !conflict).then(|| {
                self.button("mine", "Put my text over it", true, cx, |this, cx| {
                    this.settle(true, cx);
                })
            }),
            matches!(stop, Stop::Moved { .. }).then(|| {
                self.button("beside", "Save mine beside it", true, cx, |this, cx| {
                    let id = this.id.clone();
                    this.files.update(cx, |files, cx| {
                        files.with(cx, |drive, now| drive.save_beside(&id, now));
                    });
                })
            }),
            (!own.is_empty()).then(|| {
                let words = own.clone();
                self.button("copy", "Copy what I typed", true, cx, move |this, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
                    this.said = Some(("Copied.".into(), false));
                    cx.notify();
                })
            }),
            Some(self.button(
                "theirs",
                if conflict { "Go on" } else { "Drop mine" },
                true,
                cx,
                |this, cx| this.settle(false, cx),
            )),
        ];
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .px_6()
                .py_3()
                .child(kit::status(colors, self.id("stop"), words, true))
                .when(!own.is_empty(), |x| {
                    x.child(kit::muted(colors, format!("You typed: {own}")).line_clamp(4))
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(ways.into_iter().flatten()),
                ),
        )
    }

    fn side(&self, sheet: &Sheet, account: &Account, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let colors = self.host.colors(cx);
        let name = match self.beside? {
            Beside::History => "Versions",
            Beside::Conflicts => "Decide between versions",
        };
        let rows: Vec<Div> = match self.beside? {
            Beside::History => self.history(sheet, account, cx),
            Beside::Conflicts => self.conflicts(sheet, cx),
        };
        let id = self.id("side");
        Some(
            div()
                .id(id)
                .role(Role::Group)
                .aria_label(name)
                .flex()
                .flex_col()
                .flex_none()
                .w(kit::space(80))
                .h_full()
                .overflow_y_scroll()
                .gap_3()
                .p_4()
                .border_l_1()
                .border_color(kit::color(colors.border))
                .child(kit::section(self.id("side-title"), name))
                .children(rows),
        )
    }

    fn history(&self, sheet: &Sheet, account: &Account, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let (Some(versions), Some(file)) = (sheet.versions(), sheet.file()) else {
            return vec![];
        };
        let now = self.files.read(cx).server_time(cx);
        let user = &account.kept.user;
        let has_content = sheet.content().is_some() || self.held.is_some();
        let row = |version: &aulora_api::files::Version| {
            let rights = Rights { file, user };
            let read = history::read(version, rights);
            let restore = history::restore(version, rights);
            let by = if version.author == *user {
                "You"
            } else {
                account.lists.called(&version.author)
            };
            let revision = version.revision;
            let when = moment(version.at, now, &self.zone);
            let words = format!("Version {revision}, {by}, {when}");
            let button = |name: &str,
                          words: &'static str,
                          enabled,
                          act: fn(&mut Self, i64, &mut Context<Self>)| {
                self.button(
                    &format!("{name}.{revision}"),
                    words,
                    enabled,
                    cx,
                    move |this, cx| {
                        act(this, revision, cx);
                    },
                )
                .aria_label(format!("{words}, version {revision}"))
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(words)
                .children(read.err().map(|why| kit::muted(colors, why.message())))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .when(has_content, |x| {
                            x.child(button("look", "Look", read.is_ok(), |this, at, cx| {
                                this.look_at(Some(at), cx);
                            }))
                        })
                        .child(button("keep", "Save", read.is_ok(), |this, at, cx| {
                            let name = this.name(cx);
                            save_as(&this.files, this.id.clone(), Some(at), &name, cx);
                        }))
                        .child(button(
                            "restore",
                            "Make current",
                            restore.is_ok(),
                            |this, at, cx| {
                                let id = this.id.clone();
                                this.act(cx, |drive, now| drive.restore(&id, at, now));
                            },
                        )),
                )
        };
        versions.latest_first().map(row).collect()
    }

    fn conflicts(&self, sheet: &Sheet, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let may = sheet.file().is_some_and(|file| file.can_edit);
        let row = |conflict: &aulora_api::files::Conflict| {
            let (id, tip) = (conflict.id, conflict.tip);
            let from = if conflict.from_drive {
                "It comes from Google Drive."
            } else {
                "Somebody saved it over an older version."
            };
            let keep = |name: &str, words: &'static str, side: Option<Side>| {
                self.button(&format!("{name}.{id}"), words, may, cx, move |this, cx| {
                    this.decide(id, side, cx);
                })
            };
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(kit::text(format!(
                    "Version {tip} waits beside the current one."
                )))
                .child(kit::muted(colors, from))
                .child(self.button(
                    &format!("other.{id}"),
                    "Look at it",
                    true,
                    cx,
                    move |this, cx| {
                        this.look_at(Some(tip), cx);
                    },
                ))
                .child(keep("current", "Keep the current one", Some(Side::Current)))
                .child(keep("tip", "Keep the other one", Some(Side::Other)))
                .child(keep("both", "Keep both, as two files", None))
        };
        sheet.conflicts().iter().map(row).collect()
    }

    // The content.

    fn body(&self, sheet: &Sheet, w: &Window, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let say = |words: SharedString, problem| {
            let status = kit::status(colors, self.id("body"), words, problem);
            div().p_6().child(status).into_any_element()
        };
        let Some(shown) = sheet.shown() else {
            return say("Loading…".into(), false);
        };
        let revision = self.looking.or(sheet.file().map(|file| file.revision));
        if let Some(why) = revision.and_then(|revision| sheet.problem(revision)) {
            return say(why.to_owned().into(), true);
        }
        match shown.viewer {
            Viewer::Picture => self.drawn_picture(sheet, say, cx),
            Viewer::Pages(Pdf::Server) => self.drawn_pages(sheet, colors, cx),
            Viewer::Pages(_) | Viewer::Nothing => say(BROKEN.into(), false),
            Viewer::Text(_) | Viewer::Grid | Viewer::Word | Viewer::Workbook | Viewer::Deck => {
                let Some(held) = &self.held else {
                    return say("Loading…".into(), false);
                };
                match &held.content {
                    Content::Text(text) => self.drawn_text(text.text.concat(), shown, w, cx),
                    Content::Grid(_) | Content::Workbook(_) => self.drawn_table(held, shown, w, cx),
                    _ => self.drawn_lines(held, shown, w, cx),
                }
            }
        }
    }

    fn drawn_picture(
        &self,
        sheet: &Sheet,
        say: impl Fn(SharedString, bool) -> AnyElement,
        cx: &App,
    ) -> AnyElement {
        if sheet.file().is_some_and(|file| file.size > MOST_SHOWN) {
            return say(TOO_LARGE.into(), true);
        }
        let picture = self
            .picture
            .and_then(|(_, view)| self.files.read(cx).picture(view));
        match picture {
            Some(Picture::Here(picture)) => div()
                .id(self.id("picture"))
                .role(Role::Image)
                .aria_label(format!("Picture {}", self.name(cx)))
                .size_full()
                .p_4()
                .child(
                    img(picture.clone())
                        .size_full()
                        .object_fit(ObjectFit::ScaleDown),
                )
                .into_any_element(),
            Some(Picture::Loading) => say("Loading…".into(), false),
            Some(Picture::Failed) => say(BROKEN.into(), true),
            None => say(
                "This picture can’t be shown without a connection.".into(),
                false,
            ),
        }
    }

    fn drawn_pages(&self, sheet: &Sheet, colors: Colors, cx: &Context<Self>) -> AnyElement {
        let Some(pages) = sheet.pages() else {
            let words = "Loading… Pages need a connection.";
            let status = kit::status(colors, self.id("body"), words, false);
            return div().p_6().child(status).into_any_element();
        };
        let (count, from) = (pages.len(), self.page);
        let to = (from + PAGES).min(count);
        let files = self.files.read(cx);
        let one = |page: usize| {
            let number = u32::try_from(page).unwrap_or(u32::MAX);
            let words = format!("Page {} of {count}", page + 1);
            let text = sheet.page_text(number);
            // Screen readers get what the page says, and everybody that something is missing.
            let spoken = text.map(|text| text.text.clone()).unwrap_or_default();
            let wide = px(WIDE as f32 * 0.75);
            let drawn = match files.page(&self.id, number, WIDE) {
                Some(Picture::Here(picture)) => img(picture.clone()).size_full().into_any_element(),
                _ if !pages.readable(page) => {
                    kit::text("This page can’t be read.").into_any_element()
                }
                Some(Picture::Failed) => kit::text(BROKEN).into_any_element(),
                _ => kit::text("Loading…").into_any_element(),
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(kit::muted(colors, words.clone()))
                .child(
                    div()
                        .id(self.id(&format!("page.{page}")))
                        .role(Role::Document)
                        .aria_label(format!("{words}. {spoken}"))
                        .w(wide)
                        .h(px(pages.height(page, WIDE as f32 * 0.75)))
                        .child(drawn),
                )
        };
        let turn = |name: &str, words: &'static str, enabled: bool, on: bool| {
            self.button(name, words, enabled, cx, move |this, cx| this.turn(on, cx))
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_2()
                    .px_6()
                    .py_2()
                    .child(turn("before", "Previous pages", from > 0, false))
                    .child(turn("next", "Next pages", to < count, true)),
            )
            .child(
                div()
                    .id(self.id("pages"))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .overflow_y_scroll()
                    .gap_4()
                    .p_4()
                    .children((from..to).map(one)),
            )
            .into_any_element()
    }

    fn drawn_text(
        &self,
        text: String,
        shown: &Shown,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        if let Some(writing) = self.writing.as_ref().filter(|_| self.looking.is_none()) {
            return div()
                .flex_1()
                .min_h_0()
                .p_4()
                .child(writing.field.show_bare(colors, w, cx))
                .into_any_element();
        }
        let why = if text.len() > MOST_TYPED {
            TOO_LONG
        } else {
            ODD_LINES
        };
        let why = (shown.edit && self.looking.is_none()).then(|| kit::muted(colors, why));
        // Only the lines in view are drawn.
        let lines: Vec<SharedString> = text.lines().map(|it| it.to_owned().into()).collect();
        let list = uniform_list(self.id("lines"), lines.len(), move |range, _, _| {
            let shown = range.filter_map(|at| lines.get(at).cloned());
            shown
                .map(|line| div().whitespace_nowrap().child(line))
                .collect::<Vec<_>>()
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_2()
            .children(why)
            .child(list.flex_1().w_full())
            .into_any_element()
    }

    fn field_row(&self, field: &Field, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        div()
            .flex()
            .items_end()
            .gap_2()
            .w_full()
            .child(div().flex_1().child(field.show(colors, w, cx)))
            .child(self.button("take", "Change", true, cx, Self::finish))
            .child(self.button("leave", "Cancel", true, cx, |this, cx| {
                this.editing = None;
                cx.notify();
            }))
    }

    fn drawn_lines(
        &self,
        held: &Held,
        shown: &Shown,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let may = shown.edit && self.looking.is_none();
        let row =
            |(at, line): (usize, &Line)| {
                if let (Some(Editing::Line(spot, field)), Some(own)) = (&self.editing, line.spot)
                    && *spot == own
                {
                    return self.field_row(field, w, cx).into_any_element();
                }
                let id = self.id(&format!("line.{at}"));
                let words = if line.text.is_empty() {
                    "Empty line"
                } else {
                    line.text.as_str()
                };
                let look = |x: Stateful<Div>| match line.look {
                    Look::Heading(level) => x
                        .font_weight(gpui::FontWeight::BOLD)
                        .when(level == 1, |x| x.text_xl()),
                    Look::Slide(_) => x
                        .mt_4()
                        .text_size(kit::small())
                        .text_color(kit::color(colors.text_muted)),
                    Look::Item(level) => x.pl(kit::space(4 * (u16::from(level) + 1))),
                    Look::Cell => x
                        .pl_2()
                        .border_l_1()
                        .border_color(kit::color(colors.border)),
                    Look::Missing => x.text_color(kit::color(colors.text_muted)),
                    Look::Plain => x,
                };
                let shown = match line.look {
                    Look::Item(_) => format!("• {}", line.text),
                    Look::Missing => format!("[{}]", line.text),
                    _ => line.text.clone(),
                };
                let changes = may && line.locked.is_none();
                let row: Stateful<Div> = match line.spot.filter(|_| changes) {
                    Some(spot) => {
                        let text = line.text.clone();
                        kit::entry(colors, id, format!("Change: {words}")).on_click(cx.listener(
                            move |this, _, w, cx| {
                                this.enter_line(spot, &text, w, cx);
                            },
                        ))
                    }
                    None => div().id(id.clone()).accessibility_id(id).px_2(),
                };
                let locked = line.locked.clone().filter(|_| may);
                div()
                    .w_full()
                    .child(look(row).child(shown))
                    .children(locked.map(|why| {
                        kit::muted(colors, format!("Can’t be changed here: {why}")).px_2()
                    }))
                    .into_any_element()
            };
        div()
            .id(self.id("document"))
            .role(Role::Document)
            .aria_label(self.name(cx))
            .track_scroll(&self.scroll)
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .children(held.lines.iter().enumerate().map(row))
            .into_any_element()
    }

    fn drawn_table(
        &self,
        held: &Held,
        shown: &Shown,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let Some(table) = held.tables.get(self.table) else {
            let words = kit::status(colors, self.id("body"), "There is nothing in it.", false);
            return div().p_6().child(words).into_any_element();
        };
        let sheets: Vec<_> = held
            .tables
            .iter()
            .enumerate()
            .filter(|(_, table)| !table.name.is_empty())
            .map(|(at, table)| {
                self.button(
                    &format!("sheet.{at}"),
                    table.name.clone(),
                    true,
                    cx,
                    move |this, cx| {
                        (this.table, this.editing) = (at, None);
                        cx.notify();
                    },
                )
                .aria_selected(at == self.table)
            })
            .collect();
        let field = match &self.editing {
            Some(Editing::Cell(_, _, field)) => Some(self.field_row(field, w, cx)),
            _ => None,
        };
        // An empty row at the end takes something new.
        let grows = matches!(held.content, Content::Workbook(_)) && shown.edit;
        let (rows, columns) = (table.rows.len() + usize::from(grows), table.columns.max(1));
        let cut = table.cut.then(|| {
            kit::muted(
                colors,
                "This table is larger than what is shown here. Save it to see all.",
            )
        });
        let list = uniform_list(
            self.id("cells"),
            rows,
            cx.processor(
                move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|row| this.table_row(row, columns, cx))
                        .collect::<Vec<_>>()
                },
            ),
        );
        let heads = (0..columns).map(|column| {
            div()
                .flex_none()
                .w(kit::space(30))
                .px_2()
                .text_size(kit::small())
                .child(letters(column))
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_2()
            .when(sheets.len() > 1, |x| {
                x.child(div().flex().flex_wrap().gap_1().children(sheets))
            })
            .children(cut)
            .children(field)
            .child(
                div()
                    .id(self.id("grid"))
                    .role(Role::Table)
                    .aria_label(format!("Table {}", table.name))
                    .aria_row_count(rows)
                    .aria_column_count(columns)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .child(div().flex().flex_none().pl(kit::space(12)).children(heads))
                    .child(list.flex_1()),
            )
            .into_any_element()
    }

    fn table_row(&self, row: usize, columns: usize, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let line = div().flex().h(kit::space(8));
        let number = div()
            .flex_none()
            .w(kit::space(12))
            .text_size(kit::small())
            .child((row + 1).to_string());
        let table = self
            .held
            .as_ref()
            .and_then(|held| held.tables.get(self.table));
        let may = self.looking.is_none()
            && self
                .sheet(cx)
                .and_then(Sheet::shown)
                .is_some_and(|shown| shown.edit);
        let Some(table) = table else { return line };
        let cells = (0..columns).map(|column| {
            let cell = table.get(row, column).cloned().unwrap_or_default();
            let name = name_of(row, column);
            let note = cell.note.as_ref().map(|note| format!(". {note}"));
            let spoken = format!("{name}: {}{}", cell.shown, note.unwrap_or_default());
            let marked = cell.note.is_some();
            let own = kit::frame(colors, self.id(&format!("cell.{name}")), spoken)
                .role(if may { Role::GridCell } else { Role::Cell })
                .aria_row_index(row + 1)
                .aria_column_index(column + 1)
                .flex_none()
                .w(kit::space(30))
                .h_full()
                .px_2()
                .justify_start()
                .border_1()
                .border_color(kit::color(colors.border))
                .overflow_hidden()
                .child(div().truncate().child(cell.shown.clone()))
                .when(marked, |x| x.child("*"));
            own.when(may && !cell.locked, |x| {
                x.on_click(cx.listener(move |this, _, w, cx| this.enter_cell(row, column, w, cx)))
            })
        });
        line.child(number).children(cells)
    }
}

impl Focusable for FileView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let writing = self.writing.as_ref();
        writing.map_or_else(|| self.focus.clone(), |it| it.field.focus_handle(cx))
    }
}

impl Render for FileView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Whoever types elsewhere meanwhile goes on there.
        if let Some(next) = self
            .next
            .take()
            .filter(|_| self.focus.contains_focused(w, cx))
        {
            w.focus(&next, cx);
        }
        let cx = &*cx;
        let colors = self.host.colors(cx);
        let page = div()
            .id(self.id("page"))
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(kit::color(colors.chat))
            .on_key_down(cx.listener(Self::key));
        let files = self.files.read(cx);
        let (Some(account), Some(sheet)) = (files.account(cx), self.sheet(cx)) else {
            return page;
        };
        let said = self.said.clone().map(|(words, problem)| {
            let status = kit::status(colors, self.id("said"), words, problem);
            div().px_6().py_2().child(status)
        });
        if let Fresh::Gone(why) = sheet.fresh() {
            let status = kit::status(colors, self.id("gone"), why.clone(), true);
            return page.children(said).child(div().p_6().child(status));
        }
        let stop = sheet.stop().and_then(|stop| self.stopped(stop, sheet, cx));
        page.child(self.head(sheet, account, cx))
            .children(said)
            .children(self.asking.as_ref().and_then(|asking| {
                asking.draw(colors, |name| self.id(name), &self.asks, cx, Self::answer)
            }))
            .children(stop)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.body(sheet, w, cx)),
                    )
                    .children(self.side(sheet, account, cx)),
            )
    }
}
