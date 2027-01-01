//! The home of Notes: folders and tags at the side, and the notes of one of them.

use std::collections::BTreeSet;

use aulora_api::{
    Id,
    notes::{
        CreateFolder, CreateNote, CreateTag, DeleteFolder, DeleteTag, Folder, MoveFolder,
        RenameFolder, Tag,
    },
};
use aulora_client_notes::{Order, Retag, Which};
use aulora_notebook::{Act, Age, Doing, Notebook, Page, Say, State, words};
use aulora_tokens::Palette;
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Role,
    SharedString, Stateful, Subscription, Window, div, prelude::*,
};

use crate::{
    list::{List, dot, rows},
    model::Model,
    moment, named, route_to,
    sent::{Filled, Sent, Then},
};

/// What the bar above the list asks for.
#[derive(Clone, PartialEq)]
enum Form {
    Note,
    Folder(Option<Id>),
    /// As the folder or the tag was when someone began.
    Rename(Folder),
    Move(Folder),
    Tag,
    EditTag(Tag),
}

pub(crate) struct Library {
    host: Host,
    model: Entity<Model>,
    which: Which,
    list: List,
    /// Notes whose row says that they aren't saved.
    unsaved: BTreeSet<Id>,
    find: Field,
    /// What the field and the search both had last.
    known: SharedString,
    form: Option<Form>,
    /// Another number each time that a form opens or closes.
    round: u64,
    name: Field,
    color: String,
    /// What was asked of the server last, and why it didn't work.
    act: Option<u64>,
    problem: Option<String>,
    /// What was in the form then, if it came from there.
    sent: Option<Sent>,
    /// It worked, and somebody has written on in the same form.
    done: Option<String>,
    /// A note that was made here. It opens with the next frame.
    made: Option<Id>,
    goes: bool,
    /// What someone has just chosen under "Sort by", for a screen reader.
    sorted: &'static str,
    /// The next frame gives the keyboard to the form, or back to the list.
    enters: Option<bool>,
    _follows: [Subscription; 3],
}

impl Library {
    pub fn new(host: Host, model: Entity<Model>, cx: &mut Context<Self>) -> Self {
        let find = Field::line(host.control_id("notes.find"), "Search notes", cx)
            .placeholder("Search notes", cx);
        let name = Field::line(host.control_id("notes.name"), "Name", cx);
        let follows = [
            cx.observe(&model, |_, _, cx| cx.notify()),
            cx.subscribe(&model, |this, _, say: &Say, cx| this.hear(say, cx)),
            find.observe(cx, Self::look),
        ];
        let mut this = Self {
            list: List::new(host.clone(), cx),
            host,
            model,
            which: Which::All,
            unsaved: BTreeSet::new(),
            find,
            known: SharedString::default(),
            form: None,
            round: 0,
            name,
            color: words::COLORS[0].1.into(),
            act: None,
            problem: None,
            sent: None,
            done: None,
            made: None,
            goes: false,
            sorted: "",
            enters: None,
            _follows: follows,
        };
        this.model
            .update(cx, |model, cx| model.with(cx, Notebook::open_library));
        this.follow_search(cx);
        this.fill(cx);
        this
    }

    fn book<'a>(&self, cx: &'a App) -> Option<&'a Notebook> {
        self.model.read(cx).book()
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        match say {
            Say::Library => self.fill(cx),
            Say::Note(note) => {
                let page = self.book(cx).and_then(|book| book.page(note));
                let unsaved = page.is_some_and(Page::is_unsaved);
                // Every letter that someone types comes here.
                let known = if unsaved {
                    !self.unsaved.insert(note.clone())
                } else {
                    !self.unsaved.remove(note)
                };
                if known {
                    return;
                }
                self.fill(cx);
            }
            Say::Found => {
                self.follow_search(cx);
                self.fill(cx);
            }
            Say::Created(note) if self.act.is_some() && self.form == Some(Form::Note) => {
                self.made = Some(note.clone());
            }
            Say::Acted { act, result } if self.act == Some(*act) => {
                self.act = None;
                self.answered(result, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    /// The server has answered. Only the form that this is about closes, and only with what was
    /// sent from it.
    fn answered(&mut self, result: &Result<(), String>, cx: &App) {
        let sent = self.sent.take();
        let now = self.filled(cx);
        let then = sent.as_ref().map(|sent| sent.then(self.round, &now));
        match (result, sent) {
            (Ok(()), _) if then == Some(Then::Same) => {
                self.goes = self.made.is_some();
                return self.close_form();
            }
            // Something is deleted, and a form for something new has nothing to do with that.
            (Ok(()), None) => {
                let is_new = |form: &Form| matches!(form, Form::Note | Form::Folder(_) | Form::Tag);
                if !self.form.as_ref().is_some_and(is_new) {
                    self.close_form();
                }
            }
            (Ok(()), Some(sent)) if then == Some(Then::WroteOn) => {
                let name = sent.filled.name.trim();
                // What they change now is what they have just saved.
                match &mut self.form {
                    Some(Form::Rename(seen)) => seen.name = name.to_owned(),
                    Some(Form::EditTag(seen)) => {
                        seen.name = name.to_owned();
                        seen.color.clone_from(&sent.filled.color);
                    }
                    _ => {}
                }
                self.done = Some(sent.done());
            }
            (Ok(()), _) => {}
            (Err(why), _) => self.problem = Some(why.clone()),
        }
        self.made = None;
    }

    fn filled(&self, cx: &App) -> Filled {
        Filled {
            name: self.name.value(cx).to_string(),
            color: self.color.clone(),
        }
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        // A folder or a tag can be deleted while someone looks at it.
        let shelves = self.book(cx).and_then(Notebook::shelves);
        let there = match &self.which {
            Which::Folder(id) => shelves.is_none_or(|it| it.folder(id).is_some()),
            Which::Tag(id) => shelves.is_none_or(|it| it.tags().iter().any(|tag| tag.id == *id)),
            _ => true,
        };
        if !there {
            self.which = Which::All;
            self.list.begin_again();
        }
        let rows = self.book(cx).map(|book| rows(book, &self.which));
        self.list.set(rows.unwrap_or_default());
    }

    fn choose(&mut self, which: Which, cx: &mut Context<Self>) {
        self.which = which;
        self.close_form();
        self.list.begin_again();
        self.find.set_value("", cx);
        self.fill(cx);
        cx.notify();
    }

    fn sort(&mut self, order: Order, cx: &mut Context<Self>) {
        self.sorted = words::sorted(order);
        self.list.begin_again();
        self.model.update(cx, |model, cx| {
            model.with(cx, |book, now| book.sort_by(order, now));
        });
        cx.notify();
    }

    /// The window's own field, or another tab, can have asked for something else.
    fn follow_search(&mut self, cx: &mut Context<Self>) {
        let text = self.book(cx).map(|book| book.search().text().to_owned());
        if let Some(text) = text.filter(|text| *text != *self.known) {
            self.known = text.into();
            self.list.begin_again();
            let field = self.find.clone();
            field.set_value(self.known.clone(), cx);
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let text = self.find.value(cx);
        if text.trim() != &*self.known && !self.find.is_composing(cx) {
            self.known = text.trim().to_owned().into();
            self.list.begin_again();
            let text = self.known.clone();
            self.model.update(cx, |model, cx| {
                model.with(cx, |book, now| book.look_for(&text, now));
            });
        }
    }

    fn open_form(&mut self, form: Form, cx: &mut Context<Self>) {
        let text = match &form {
            Form::Rename(folder) => Some(folder.name.clone()),
            Form::EditTag(tag) => {
                self.color = tag.color.clone();
                Some(tag.name.clone())
            }
            _ => None,
        };
        self.name.set_value(text.unwrap_or_default(), cx);
        self.form = Some(form);
        self.round += 1;
        (self.problem, self.done) = (None, None);
        self.enters = Some(true);
        cx.notify();
    }

    fn close_form(&mut self) {
        if self.form.take().is_some() {
            self.round += 1;
            self.enters = Some(false);
        }
        (self.problem, self.done) = (None, None);
    }

    fn act(&mut self, act: impl Into<Act>, cx: &mut Context<Self>) {
        let act = act.into();
        (self.problem, self.done) = (None, None);
        self.sent = Some(Sent {
            round: self.round,
            filled: self.filled(cx),
        });
        // The answer to one that can't even leave comes at once.
        let model = self.model.clone();
        let next = model.update(cx, |model, cx| {
            model.act(cx, |book, now| book.act(act, now))
        });
        self.act = next;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.act.is_some() {
            return;
        }
        let name = self.name.value(cx).trim().to_owned();
        let color = self.color.clone();
        let Some(form) = self.form.clone() else {
            return;
        };
        if name.is_empty() && !matches!(form, Form::Move(_)) {
            self.problem = Some("Give it a name first.".into());
            return cx.notify();
        }
        match form {
            Form::Note => {
                let folder = match &self.which {
                    Which::Folder(folder) => Some(folder.clone()),
                    _ => None,
                };
                let tags = match &self.which {
                    Which::Tag(tag) => vec![tag.clone()],
                    _ => vec![],
                };
                let title = name;
                let body = String::new();
                self.act(
                    CreateNote {
                        title,
                        body,
                        folder,
                        tags,
                    },
                    cx,
                );
            }
            Form::Folder(parent) => self.act(CreateFolder { name, parent }, cx),
            Form::Rename(seen) => {
                let shelves = self.book(cx).and_then(Notebook::shelves);
                let since = shelves.map(|it| it.folder_since(&seen));
                // The question about it stands under the field.
                if since.is_some_and(|since| since.renamed.is_some_and(|other| *other != *name)) {
                    return;
                }
                let revision = since.map_or(seen.revision, |since| since.revision);
                let folder = seen.id;
                self.act(
                    RenameFolder {
                        folder,
                        revision,
                        name,
                    },
                    cx,
                );
            }
            Form::Tag => self.act(CreateTag { name, color }, cx),
            Form::EditTag(seen) => {
                let shelves = self.book(cx).and_then(Notebook::shelves);
                let what = shelves.map(|it| it.retag(&seen, &name, &color));
                match what {
                    Some(Retag::Send(change)) => self.act(change, cx),
                    Some(Retag::Nothing) => {
                        self.close_form();
                        cx.notify();
                    }
                    // The question about it stands under the field.
                    Some(Retag::Contested(..)) | None => {}
                }
            }
            // Its buttons do that.
            Form::Move(_) => {}
        }
    }

    /// Somebody else changed the same thing, and this takes the place of theirs.
    fn keep_mine(&mut self, cx: &mut Context<Self>) {
        let shelves = self.book(cx).and_then(Notebook::shelves);
        if let (Some(Form::EditTag(seen)), Some(it)) = (&self.form, shelves) {
            if let Retag::Contested(_, mine) = it.retag(seen, &self.name.value(cx), &self.color) {
                self.act(mine, cx);
            }
            return;
        }
        let now = match &self.form {
            Some(Form::Rename(seen)) => shelves.and_then(|it| it.folder(&seen.id)).cloned(),
            _ => None,
        };
        if let Some(now) = now {
            self.form = Some(Form::Rename(now));
            self.submit(cx);
        }
    }

    /// Asks first, since nothing brings it back. The act has the revision that the person sees.
    fn ask_to_delete(
        &self,
        question: &str,
        detail: &str,
        act: Act,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        kit::ask((question, detail, "Delete"), act, w, cx, move |act, cx| {
            let _ = this.update(cx, |this, cx| {
                this.act(act, cx);
                // It isn't from the form.
                this.sent = None;
            });
        });
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("notes.{name}"))
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let plain = !stroke.modifiers.modified();
        let in_name = self.name.focus_handle(cx).is_focused(w) && !self.name.is_composing(cx);
        let in_find = self.find.focus_handle(cx).is_focused(w) && !self.find.is_composing(cx);
        let did = match stroke.key.as_str() {
            "enter" if plain && in_name && !event.is_held => {
                self.submit(cx);
                true
            }
            "escape" if plain && self.form.is_some() => {
                self.close_form();
                true
            }
            // From the field right into what it found.
            "enter" | "down" if plain && in_find => {
                w.focus(&self.list.focus, cx);
                true
            }
            "escape" if plain && in_find => {
                self.find.set_value("", cx);
                true
            }
            _ => self.list.focus.is_focused(w) && self.list.key(event, w, cx),
        };
        if did {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn place(
        &self,
        which: Which,
        key: &str,
        words: String,
        count: usize,
        colors: &'static Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let look = kit::Row {
            chosen: self.which == which,
            ..kit::Row::default()
        };
        let notes = if count == 1 { "note" } else { "notes" };
        let spoken = format!("{words}, {count} {notes}");
        kit::row(colors, self.id(key), words, spoken, look)
            .child(
                div()
                    .flex_none()
                    .text_size(kit::small())
                    .text_color(kit::color(colors.text_muted))
                    .child(count.to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.choose(which.clone(), cx)))
    }

    fn side(
        &self,
        book: &Notebook,
        now: aulora_notebook::Now,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let places = book.places();
        let all = self.place(
            Which::All,
            "all",
            "All notes".into(),
            places.all,
            colors,
            cx,
        );
        let unfiled = self.place(
            Which::Unfiled,
            "unfiled",
            "Without a folder".into(),
            places.unfiled,
            colors,
            cx,
        );
        let archived = self.place(
            Which::Archived,
            "archived",
            "Archive".into(),
            places.archived,
            colors,
            cx,
        );
        let folders = places.folders.iter().map(|branch| {
            let folder = &branch.folder;
            let words = named(&folder.name, "folder");
            let key = format!("folder.{}", folder.id);
            // Far enough in, deeper ones would only lose their names.
            let depth = u16::try_from(branch.depth.min(6)).unwrap_or(6);
            let which = Which::Folder(folder.id.clone());
            self.place(which, &key, words, branch.notes, colors, cx)
                .pl(kit::space(2 + depth * 3))
        });
        let tags = places.tags.iter().map(|(tag, count)| {
            let words = named(&tag.name, "tag");
            let key = format!("tag.{}", tag.id);
            self.place(Which::Tag(tag.id.clone()), &key, words, *count, colors, cx)
                .child(dot(&tag.color, colors))
        });
        let head = |key: &str, words: &'static str| {
            div().mt_3().px_2().child(kit::section(self.id(key), words))
        };
        let creates = book.may(Doing::Create, now).is_ok();
        let edits = book.may(Doing::Edit, now).is_ok();
        kit::side_list(colors, self.id("places"), "Folders and tags")
            .child(all)
            .child(unfiled)
            .child(head("folders", "Folders"))
            .children(folders.collect::<Vec<_>>())
            .children(creates.then(|| {
                self.button("folder.new", "New folder", Kind::Quiet, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.open_form(Form::Folder(None), cx)))
            }))
            .child(head("tags", "Tags"))
            .children(tags.collect::<Vec<_>>())
            .children(edits.then(|| {
                self.button("tag.new", "New tag", Kind::Quiet, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.open_form(Form::Tag, cx)))
            }))
            .child(div().mt_3().child(archived))
    }

    fn button(
        &self,
        key: &str,
        words: impl Into<SharedString>,
        kind: Kind,
        cx: &App,
    ) -> Stateful<Div> {
        kit::button(self.host.colors(cx), self.id(key), words, kind, true)
    }

    /// What the list shows, as its heading.
    fn name(&self, book: &Notebook) -> String {
        if !book.search().text().is_empty() {
            return "Search".into();
        }
        words::place(book, &self.which)
    }

    /// What can be done with the folder or the tag that is shown.
    fn actions(
        &self,
        book: &Notebook,
        now: aulora_notebook::Now,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let creates = book.may(Doing::Create, now).is_ok();
        let edits = book.may(Doing::Edit, now).is_ok();
        let deletes = book.may(Doing::Delete, now).is_ok();
        let mut all = vec![];
        let mut add = |key: &str, words: &'static str, form: Form| {
            let button = self.button(key, words, Kind::Other, cx);
            all.push(
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.open_form(form.clone(), cx)))
                    .into_any_element(),
            );
        };
        if !book.search().text().is_empty() {
            return all;
        }
        match &self.which {
            Which::Folder(id) => {
                if creates {
                    add(
                        "folder.inside",
                        "New folder inside",
                        Form::Folder(Some(id.clone())),
                    );
                }
                let folder = book.shelves().and_then(|it| it.folder(id));
                if let Some(folder) = folder.filter(|_| edits) {
                    add("folder.rename", "Rename", Form::Rename(folder.clone()));
                    add("folder.move", "Move", Form::Move(folder.clone()));
                }
                let empty = book.shelves().is_some_and(|it| it.is_empty(id));
                if let Some(seen) = folder.filter(|_| deletes && empty) {
                    let (folder, revision) = (id.clone(), Some(seen.revision));
                    let button = self.button("folder.delete", "Delete", Kind::Other, cx);
                    let button = button.on_click(cx.listener(move |this, _, w, cx| {
                        let folder = folder.clone();
                        let act = DeleteFolder { folder, revision }.into();
                        this.ask_to_delete("Delete this folder?", "It is empty.", act, w, cx);
                    }));
                    all.push(button.into_any_element());
                }
            }
            Which::Tag(id) => {
                let tags = book.shelves().map(|it| it.tags()).unwrap_or_default();
                let tag = tags.into_iter().find(|tag| tag.id == *id);
                let seen = tag.map(|tag| tag.revision);
                if let Some(tag) = tag.filter(|_| edits) {
                    add("tag.edit", "Edit tag", Form::EditTag(tag.clone()));
                }
                if deletes && seen.is_some() {
                    let tag = id.clone();
                    let button = self.button("tag.delete", "Delete", Kind::Other, cx);
                    let button = button.on_click(cx.listener(move |this, _, w, cx| {
                        let (tag, revision) = (tag.clone(), seen);
                        let act = DeleteTag { tag, revision }.into();
                        let detail = "Every note loses it. The notes stay.";
                        this.ask_to_delete("Delete this tag?", detail, act, w, cx);
                    }));
                    all.push(button.into_any_element());
                }
            }
            Which::All | Which::Unfiled | Which::Archived => {}
        }
        all
    }

    fn form(&self, form: &Form, book: &Notebook, w: &Window, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let busy = self.act.is_some();
        let (title, does) = match form {
            Form::Note => ("New note", "Create"),
            Form::Folder(None) => ("New folder", "Create"),
            Form::Folder(Some(_)) => ("New folder inside this one", "Create"),
            Form::Rename(_) => ("Rename the folder", "Save"),
            Form::Move(_) => ("Move the folder into", ""),
            Form::Tag => ("New tag", "Create"),
            Form::EditTag(_) => ("Edit the tag", "Save"),
        };
        let cancel = self
            .button("form.cancel", "Cancel", Kind::Quiet, cx)
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_form();
                cx.notify();
            }));
        let body = if let Form::Move(folder) = form {
            self.targets(folder, book, cx)
        } else {
            let with_color = matches!(form, Form::Tag | Form::EditTag(_));
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.name.show(colors, w, cx))
                .children(with_color.then(|| self.colors(cx)))
                .child(match self.others(form, book, cx) {
                    Some(words) => self.which(words, cx),
                    None => kit::button(colors, self.id("form.submit"), does, Kind::Main, !busy)
                        .when(!busy, |x| {
                            x.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                        })
                        .into_any_element(),
                })
                .into_any_element()
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .px_6()
            .py_3()
            .bg(kit::color(colors.surface_1))
            .child(kit::section(self.id("form.title"), title))
            .child(body)
            .child(cancel)
            .into_any_element()
    }

    /// What somebody else changed since someone began with the same, if one of the two has to
    /// go.
    fn others(&self, form: &Form, book: &Notebook, cx: &App) -> Option<String> {
        // One's own change can be here before its answer.
        if self.act.is_some() {
            return None;
        }
        let (shelves, mine) = (book.shelves()?, self.name.value(cx));
        match form {
            Form::Rename(seen) => {
                let other = shelves.folder_since(seen).renamed?;
                (*other != *mine.trim()).then(|| words::renamed(other))
            }
            Form::EditTag(seen) => {
                let Retag::Contested(now, _) = shelves.retag(seen, &mine, &self.color) else {
                    return None;
                };
                Some(words::retagged(&now))
            }
            _ => None,
        }
    }

    fn which(&self, words: String, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(kit::status(colors, self.id("form.other"), words, true))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    // None of them stands out: either way, somebody's change goes.
                    .child(
                        self.button("form.mine", "Replace it with mine", Kind::Other, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.keep_mine(cx))),
                    )
                    .child(
                        self.button("form.theirs", "Take theirs", Kind::Other, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_form();
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Everywhere that a folder can go.
    fn targets(&self, seen: &Folder, book: &Notebook, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let Some(shelves) = book.shelves() else {
            return div().into_any_element();
        };
        let folder = &seen.id;
        // Whoever chooses now does it with this in view.
        let since = shelves.folder_since(seen);
        let moved = (since.moved && self.act.is_none())
            .then(|| kit::status(colors, self.id("form.other"), words::MOVED, true));
        let revision = since.revision;
        let own = shelves.folder(folder).and_then(|own| own.parent.clone());
        let top = (None, "The top level".to_owned(), 0);
        let others = book.places().folders.iter();
        let others = others.filter(|branch| shelves.can_hold(&branch.folder.id, folder));
        let others = others.map(|branch| {
            let name = named(&branch.folder.name, "folder");
            (Some(branch.folder.id.clone()), name, branch.depth)
        });
        let rows = [top]
            .into_iter()
            .chain(others)
            .map(|(parent, name, depth)| {
                let here = parent == own;
                let key = parent.as_ref().map_or("top", Id::as_str);
                let id = self.id(&format!("target.{key}"));
                let spoken = if here {
                    format!("{name}, it is here now")
                } else {
                    name.clone()
                };
                let look = kit::Row {
                    chosen: here,
                    ..kit::Row::default()
                };
                let depth = u16::try_from(depth.min(6)).unwrap_or(6);
                let folder = folder.clone();
                kit::row(colors, id, name, spoken, look)
                    .pl(kit::space(2 + depth * 3))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // The second of two quick clicks would only be a conflict.
                        if this.act.is_some() {
                            return;
                        }
                        let (folder, parent) = (folder.clone(), parent.clone());
                        this.act(
                            MoveFolder {
                                folder,
                                revision,
                                parent,
                            },
                            cx,
                        );
                    }))
            });
        let rows = div()
            .id(self.id("targets"))
            .max_h(kit::space(60))
            .overflow_y_scroll()
            .children(rows.collect::<Vec<_>>());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(moved)
            .child(rows)
            .into_any_element()
    }

    fn colors(&self, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        // One from another client can be any color.
        let own = words::COLORS.iter().all(|(_, code)| *code != self.color);
        let own = own.then_some(("As it is", self.color.as_str()));
        let all = own.into_iter().chain(words::COLORS);
        let all = all.map(|(name, code)| {
            let chosen = code == self.color;
            let id = self.id(&format!("color.{}", code.trim_start_matches('#')));
            let code = code.to_owned();
            kit::frame(colors, id, name.to_owned())
                .aria_selected(chosen)
                .p_2()
                .when(chosen, |x| x.border_color(kit::color(colors.text)))
                .child(dot(&code, colors).size(kit::space(4)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.color = code.clone();
                    cx.notify();
                }))
        });
        div()
            .flex()
            .gap_1()
            .children(all.collect::<Vec<_>>())
            .into_any_element()
    }

    /// What comes first in every list on this computer. What a search finds has an order of its
    /// own.
    fn sorting(&self, book: &Notebook, cx: &Context<Self>) -> Option<Div> {
        const NAME: &str = "Sort by";
        if !book.search().text().is_empty() || !self.list.has_order() {
            return None;
        }
        let colors = self.host.colors(cx);
        let choices = words::ORDERS.map(|(order, words)| {
            let on = book.order() == order;
            let key = format!("sort.{order:?}").to_lowercase();
            let mark = if on { "✓ " } else { "" };
            self.button(&key, format!("{mark}{words}"), Kind::Other, cx)
                .role(Role::RadioButton)
                .aria_label(words)
                .aria_toggled(on.into())
                .when(on, |x| x.border_color(kit::color(colors.control)))
                .on_click(cx.listener(move |this, _, _, cx| this.sort(order, cx)))
        });
        let group = self.id("sort");
        let choices = div()
            .id(group.clone())
            .accessibility_id(group)
            .role(Role::RadioGroup)
            .aria_label(NAME)
            .flex()
            .flex_wrap()
            .gap_2()
            .children(choices);
        let line = div().flex().flex_wrap().items_center().gap_2();
        Some(line.child(kit::muted(colors, NAME)).child(choices))
    }

    /// How old it is, what is missing and what isn't saved.
    fn notices(&self, book: &Notebook, cx: &App) -> Vec<Stateful<Div>> {
        let colors = self.host.colors(cx);
        let mut all = vec![];
        let mut say = |key: &str, words: String, problem: bool| {
            all.push(kit::status(colors, self.id(key), words, problem));
        };
        match book.age() {
            Age::Now | Age::Unknown => {}
            Age::Since(at) => say(
                "age",
                format!("These notes are as they were on {}.", moment(at)),
                false,
            ),
        }
        if let Some(why) = book.trouble() {
            say("trouble", why.to_owned(), true);
        }
        if book.shelves().is_some() && !book.is_whole() {
            say("rest", "Loading older notes…".into(), false);
        }
        let unsaved = book.unsaved().count();
        if unsaved > 0 {
            let words = match unsaved {
                1 => "Something in one note isn’t saved yet.".to_owned(),
                many => format!("Something in {many} notes isn’t saved yet."),
            };
            say("unsaved", words, false);
        }
        if !book.search().text().is_empty() {
            say("found", words::found(book.search()), false);
        }
        if let Some(done) = &self.done {
            say("done", done.clone(), false);
        }
        if let Some(problem) = &self.problem {
            say("problem", problem.clone(), true);
        }
        all
    }

    fn nothing(&self, book: &Notebook) -> Option<&'static str> {
        if !self.list.is_empty() {
            return None;
        }
        if book.state() == State::Loading {
            return Some(if book.is_online() || book.is_unpacking() {
                "Loading…"
            } else {
                "These notes aren’t on this computer yet. They come once you’re connected."
            });
        }
        // The line about the search says it.
        let searches = !book.search().text().is_empty();
        (!searches).then_some("There is no note here.")
    }

    /// Notes that hold something unsaved, which no tab may show.
    fn left_over(&self, book: &Notebook, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let colors = self.host.colors(cx);
        // Some are gone from the list, so these are the only way to them.
        let gone = book.unsaved().filter(|(id, _)| book.summary(id).is_none());
        gone.map(|(id, page)| {
            let words = format!("Open what you wrote in {}", named(page.title(), "note"));
            let (note, host) = (id.clone(), self.host.clone());
            let id = self.id(&format!("left.{id}"));
            kit::button(colors, id, words, Kind::Quiet, true).on_click(move |_, w, cx| {
                if let Some(route) = route_to(&note) {
                    host.open(&route, Place::Here, w, cx);
                }
            })
        })
        .collect()
    }

    fn main(&self, book: &Notebook, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let now = self.model.read(cx).now(cx);
        let name = self.name(book);
        let creates = book.may(Doing::Create, now).is_ok();
        let new = creates.then(|| {
            self.button("new", "New note", Kind::Main, cx)
                .on_click(cx.listener(|this, _, _, cx| this.open_form(Form::Note, cx)))
        });
        let more = book.search().has_more().then(|| {
            let ready = !book.search().is_busy();
            let id = self.id("more");
            kit::button(colors, id, "Search older notes", Kind::Other, ready).when(ready, |x| {
                x.on_click(cx.listener(|this, _, _, cx| {
                    this.model
                        .update(cx, |model, cx| model.with(cx, Notebook::look_further));
                }))
            })
        });
        let head = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(kit::title(self.id("title"), name.clone())),
                    )
                    .children(self.actions(book, now, cx))
                    .children(new),
            )
            .child(self.find.show_bare(colors, w, cx))
            .children(self.sorting(book, cx))
            .child(kit::spoken(self.id("sorted"), self.sorted))
            .children(self.notices(book, cx))
            .children(self.left_over(book, cx))
            .children(more);
        let form = self.form.as_ref();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(head)
            .children(form.map(|form| self.form(form, book, w, cx)))
            .child(match self.nothing(book) {
                Some(words) => div()
                    .track_focus(&self.list.focus)
                    .p_6()
                    .child(kit::note(colors, self.id("nothing"), words))
                    .into_any_element(),
                None => self.list.show(name.into(), cx),
            })
    }
}

impl Focusable for Library {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.list.focus.clone()
    }
}

impl Render for Library {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(note) = self.made.take_if(|_| std::mem::take(&mut self.goes))
            && let Some(route) = route_to(&note)
        {
            self.host.open(&route, Place::Here, w, cx);
        }
        match self.enters.take() {
            Some(true) if !matches!(self.form, Some(Form::Move(_))) => {
                w.focus(&self.name.focus_handle(cx), cx);
            }
            Some(false) => w.focus(&self.list.focus, cx),
            Some(true) | None => {}
        }
        let colors = self.host.colors(cx);
        let page = div()
            .id(self.id("library"))
            .flex()
            .size_full()
            .bg(kit::color(colors.chat))
            .on_key_down(cx.listener(Self::key));
        let book = self.book(cx);
        let Some(book) = book.filter(|book| book.state() != State::Hidden) else {
            // What it is for stays unsaid: nobody has to know that there are notes.
            let words = "You can’t see any notes here.";
            return page.child(
                kit::page(self.id("hidden"), "Notes")
                    .track_focus(&self.list.focus)
                    .child(kit::column().child(kit::paragraph(self.id("hidden.why"), words))),
            );
        };
        let now = self.model.read(cx).now(cx);
        page.child(self.side(book, now, cx))
            .child(self.main(book, w, cx))
    }
}
