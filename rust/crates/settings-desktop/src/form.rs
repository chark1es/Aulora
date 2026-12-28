//! What a page is made of. Every control gets its ID, role and name here, and whatever this
//! person may not do is there with the reason.

use std::rc::Rc;

use aulora_api::{Id, Query};
use aulora_settings::{Field, May, Page, Paged, Seen};
use aulora_tokens::Palette;
use aulora_ui_gpui::{
    Field as Input,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, Context, Div, ObjectFit, Role, SharedString, Stateful, Window, div, img, prelude::*,
};

use crate::{
    view::{Act, View},
    when::moment,
};

const OFFLINE: &str = "You’re offline. This shows once you’re connected.";
const LOADING: &str = "Loading…";

pub(crate) struct Form<'a, 'b> {
    pub host: Host,
    pub colors: &'static Palette,
    pub w: &'a mut Window,
    pub cx: &'a mut Context<'b, View>,
    items: Vec<AnyElement>,
    /// How many places there are to save on this page.
    saves: usize,
}

/// A button in a row: its ID, its words, whether it can be used, and what it does. The words
/// are read out together with those of the row.
pub(crate) struct Button {
    pub id: String,
    pub words: SharedString,
    pub may: May,
    pub act: Act,
}

pub(crate) fn button(
    id: impl Into<String>,
    words: impl Into<SharedString>,
    may: May,
    act: impl Fn(&mut View, &mut Window, &mut Context<View>) + 'static,
) -> Button {
    Button {
        id: id.into(),
        words: words.into(),
        may,
        act: Rc::new(act),
    }
}

impl<'a, 'b> Form<'a, 'b> {
    pub fn new(host: Host, w: &'a mut Window, cx: &'a mut Context<'b, View>) -> Self {
        Self {
            colors: host.colors(cx),
            host,
            w,
            cx,
            items: vec![],
            saves: 0,
        }
    }

    pub fn done(self) -> Vec<AnyElement> {
        self.items
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("settings.{name}"))
    }

    pub fn add(&mut self, element: impl IntoElement) {
        self.items.push(element.into_any_element());
    }

    // Words.

    pub fn title(&mut self, words: impl Into<SharedString>) {
        self.add(kit::title(self.id("title"), words));
    }

    pub fn section(&mut self, words: impl Into<SharedString>) {
        let words = words.into();
        let id = self.id(&format!("section.{words}"));
        self.add(kit::section(id, words).mt_4());
    }

    /// For a paragraph, which has to have an ID that is on screen only once.
    fn text_id(&self) -> SharedString {
        self.id(&format!("text.{}", self.items.len()))
    }

    pub fn text(&mut self, words: impl Into<SharedString>) {
        self.add(kit::paragraph(self.text_id(), words));
    }

    pub fn muted(&mut self, words: impl Into<SharedString>) {
        self.add(kit::note(self.colors, self.text_id(), words));
    }

    pub fn status(&mut self, id: &str, words: impl Into<SharedString>, problem: bool) {
        self.add(kit::status(self.colors, self.id(id), words, problem));
    }

    /// Why something isn't possible.
    pub fn why(&mut self, may: May) {
        if let Err(why) = may {
            self.muted(why.message());
        }
    }

    // Pictures. Screen readers pass over them, so a name or other words stand beside each.

    /// Of someone, from this frame on. It is loaded once the frame is there.
    pub fn face(&mut self, view: &mut View, user: &Id, units: u16) -> Option<AnyElement> {
        let known = view.known.as_ref()?;
        view.faces.push(user.clone());
        Some(known.read(self.cx).face(user, units))
    }

    /// Of the workspace.
    pub fn logo(&self, view: &View) -> Option<AnyElement> {
        let logo = view.known.as_ref()?.read(self.cx).logo(self.cx)?;
        let logo = img(logo)
            .flex_none()
            .size(kit::space(16))
            .rounded_lg()
            .object_fit(ObjectFit::Cover);
        Some(logo.into_any_element())
    }

    /// Someone's name with their picture, for a page about them.
    pub fn whose(&mut self, view: &mut View, user: &Id, name: impl Into<SharedString>) {
        let face = self.face(view, user, 16);
        let name = kit::paragraph(self.text_id(), name).flex_1().min_w_0();
        self.add(
            div()
                .flex()
                .items_center()
                .gap_4()
                .children(face)
                .child(name),
        );
    }

    // Answers.

    /// The answer to a question of this page. Until it is here this says how it stands, and
    /// if it is old, from when it is.
    pub fn answer<Q: Query>(&mut self, view: &View, question: &Q) -> Option<Q::Output>
    where
        Q::Output: Clone + 'static,
    {
        let model = view.model.clone()?;
        let seen = model.read(self.cx).settings.answer(question);
        let (value, note) = (seen.value.cloned(), Note::of(&seen));
        self.note(Q::NAME, note);
        value
    }

    /// The same without the answer itself, for one that is too large to copy each time.
    pub fn state<Q: Query>(&mut self, view: &View, id: &str, question: &Q)
    where
        Q::Output: 'static,
    {
        let Some(model) = &view.model else { return };
        let note = Note::of(&model.read(self.cx).settings.answer(question));
        self.note(id, note);
    }

    /// The rows of a list, with a button for more of them at its end: see [`Self::more`].
    pub fn list<Q: Paged>(&mut self, view: &View, question: &Q) -> Option<Vec<Q::Item>>
    where
        Q::Item: Clone,
    {
        let model = view.model.clone()?;
        let seen = model.read(self.cx).settings.list(question);
        let (value, note) = (seen.value.cloned(), Note::of(&seen));
        self.note(Q::NAME, note);
        value
    }

    fn note(&mut self, name: &str, note: Option<Note>) {
        let Some(note) = note else { return };
        self.status(name, note.words, note.problem);
        if note.problem {
            let id = format!("{name}.again");
            self.button(&id, "Try again", Kind::Other, |view, _, cx| {
                if let Some(page) = view.page().cloned() {
                    view.drive(cx, |settings, accounts, now| {
                        settings.refresh(accounts, &page, now)
                    });
                }
            });
        }
    }

    pub fn more<Q: Paged + Clone>(&mut self, view: &View, question: &Q) {
        let Some(model) = view.model.clone() else {
            return;
        };
        if model.read(self.cx).settings.list(question).more {
            let question = question.clone();
            self.button("more", "Show more", Kind::Other, move |view, _, cx| {
                view.drive(cx, |settings, accounts, now| {
                    settings.more(accounts, &question, now)
                });
            });
        }
    }

    // Texts.

    /// One line of the settings. Without the right it is there to read.
    pub fn line(&mut self, view: &mut View, field: Field, label: &'static str, may: May) {
        self.bound(view, field, label, may, |id, cx| Input::line(id, label, cx));
    }

    pub fn lines(&mut self, view: &mut View, field: Field, label: &'static str, may: May) {
        self.bound(view, field, label, may, |id, cx| {
            Input::text(id, label, 6, cx)
        });
    }

    pub fn code(&mut self, view: &mut View, field: Field, label: String, may: May) {
        let own = label.clone();
        self.bound(view, field, label, may, |id, cx| {
            Input::text(id, own, 24, cx)
        });
    }

    /// The same for a field whose name comes from the server.
    pub fn named(&mut self, view: &mut View, field: Field, label: String, may: May) {
        let own = label.clone();
        self.bound(view, field, label, may, |id, cx| Input::line(id, own, cx));
    }

    fn bound(
        &mut self,
        view: &mut View,
        field: Field,
        label: impl Into<SharedString>,
        may: May,
        make: impl FnOnce(SharedString, &mut gpui::App) -> Input,
    ) {
        let label = label.into();
        let Some(written) = self.written(view, &field) else {
            return;
        };
        let key = format!("{field:?}");
        if may.is_err() {
            let text = if written.text.is_empty() {
                "—".into()
            } else {
                written.text
            };
            self.row(&key, label, text, vec![]);
            return;
        }
        let enter: Act = if matches!(field, Field::File(_)) {
            // In code it begins a new line, as in any editor.
            let own = key.clone();
            Rc::new(move |view, w, cx| view.new_line(&own, w, cx))
        } else {
            Rc::new(View::save)
        };
        let input = view.input(key.clone(), Some(field.clone()), Some(enter), make, self.cx);
        self.add(input.show(self.colors, self.w, self.cx));
        if let Some(theirs) = written.meanwhile {
            self.status(
                &format!("{key}.meanwhile"),
                format!("Somebody else changed this to “{theirs}” meanwhile."),
                true,
            );
            let (own, other) = (field.clone(), field);
            self.buttons(vec![
                button(
                    format!("{key}.mine"),
                    "Keep mine",
                    Ok(()),
                    move |view, _, cx| {
                        view.insist(&own, cx);
                    },
                ),
                button(
                    format!("{key}.theirs"),
                    "Take theirs",
                    Ok(()),
                    move |view, _, cx| {
                        view.undo(&other, cx);
                    },
                ),
            ]);
        }
    }

    pub fn written(&self, view: &View, field: &Field) -> Option<aulora_settings::Written> {
        let model = view.model.as_ref()?.read(self.cx);
        let account = model.access.workspace(self.cx)?;
        Some(model.settings.field(account, view.page()?, field))
    }

    /// Whether anything on this page isn't saved.
    pub fn is_changed(&self, view: &View) -> bool {
        let page = view.model.as_ref().zip(view.page());
        page.is_some_and(|(model, page)| model.read(self.cx).settings.is_changed(page))
    }

    /// Save, and back to what the server has. Only while something isn't saved.
    pub fn save(&mut self, view: &View) {
        let Some((model, page)) = view.model.clone().zip(view.page().cloned()) else {
            return;
        };
        let settings = &model.read(self.cx).settings;
        if !settings.is_changed(&page) {
            return;
        }
        let busy = settings.is_busy(&page);
        self.saves += 1;
        let at = self.saves;
        self.status(&format!("unsaved.{at}"), "This isn’t saved yet.", false);
        self.main(&format!("save.{at}"), "Save", !busy, Rc::new(View::save));
        let undo = format!("undo.{at}");
        self.button(&undo, "Discard changes", Kind::Other, |view, _, cx| {
            view.undo_all(cx);
        });
    }

    /// A field for this tab alone, such as the name of something new.
    pub fn own(&mut self, view: &mut View, key: &str, label: &'static str, enter: Option<Act>) {
        let make = |id: SharedString, cx: &mut gpui::App| Input::line(id, label, cx);
        let input = view.input(key.to_owned(), None, enter, make, self.cx);
        self.add(input.show(self.colors, self.w, self.cx));
    }

    /// The same for something that nobody else may see.
    pub fn secret(&mut self, view: &mut View, key: &str, label: &'static str, enter: Option<Act>) {
        let make = |id: SharedString, cx: &mut gpui::App| Input::password(id, label, cx);
        let input = view.input(key.to_owned(), None, enter, make, self.cx);
        self.add(input.show(self.colors, self.w, self.cx));
    }

    // Buttons.

    fn press(&self, button: Button, spoken: Option<String>, kind: Kind) -> Stateful<Div> {
        let Button {
            id,
            words,
            may,
            act,
        } = button;
        let enabled = may.is_ok();
        kit::button(self.colors, self.id(&id), words, kind, enabled)
            .when_some(spoken, |x, spoken| x.aria_label(spoken))
            .when_some(may.err(), |x, why| x.aria_description(why.message()))
            .when(enabled, |x| {
                x.on_click(self.cx.listener(move |view, _, w, cx| act(view, w, cx)))
            })
    }

    pub fn button(
        &mut self,
        id: &str,
        words: impl Into<SharedString>,
        kind: Kind,
        act: impl Fn(&mut View, &mut Window, &mut Context<View>) + 'static,
    ) {
        let button = self.press(button(id, words, Ok(()), act), None, kind);
        self.add(div().flex().child(button));
    }

    /// What Enter does on this page.
    pub fn main(&mut self, id: &str, words: &'static str, enabled: bool, act: Act) {
        let button = kit::button(self.colors, self.id(id), words, Kind::Main, enabled);
        let button = button.when(enabled, |x| {
            x.on_click(self.cx.listener(move |view, _, w, cx| act(view, w, cx)))
        });
        self.add(div().flex().child(button));
    }

    /// A button that may not be possible. The reason stands below it.
    pub fn guarded(
        &mut self,
        id: &str,
        words: impl Into<SharedString>,
        may: May,
        act: impl Fn(&mut View, &mut Window, &mut Context<View>) + 'static,
    ) {
        let button = self.press(button(id, words, may, act), None, Kind::Other);
        self.add(div().flex().child(button));
        self.why(may);
    }

    pub fn buttons(&mut self, all: Vec<Button>) {
        let all = all.into_iter();
        let all: Vec<_> = all.map(|one| self.press(one, None, Kind::Other)).collect();
        self.add(div().flex().flex_wrap().gap_2().children(all));
    }

    /// One thing of a list, what there is to say about it, and what can be done with it.
    pub fn row(
        &mut self,
        id: &str,
        words: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        buttons: Vec<Button>,
    ) {
        self.row_with(None, id, words, detail, buttons);
    }

    /// The same about somebody, with their picture. `name` is what they are called.
    pub fn person(
        &mut self,
        view: &mut View,
        user: &Id,
        name: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        buttons: Vec<Button>,
    ) {
        let face = self.face(view, user, 9);
        self.row_with(face, user.as_str(), name, detail, buttons);
    }

    /// A row with a picture before its words.
    pub fn row_with(
        &mut self,
        picture: Option<AnyElement>,
        id: &str,
        words: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        buttons: Vec<Button>,
    ) {
        let (words, detail) = (words.into(), detail.into());
        let mut whys: Vec<String> = vec![];
        for why in buttons.iter().filter_map(|one| one.may.err()) {
            let why = why.message();
            if !whys.contains(&why) {
                whys.push(why);
            }
        }
        let buttons: Vec<_> = buttons
            .into_iter()
            .map(|one| {
                let spoken = format!("{}: {words}", one.words);
                self.press(one, Some(spoken), Kind::Other)
            })
            .collect();
        let spoken = format!("{words}. {detail}");
        let id = self.id(&format!("row.{id}"));
        let row = div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::ListItem)
            .aria_label(spoken)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .w_full()
            .py_2()
            .border_b_1()
            .border_color(kit::color(self.colors.border))
            .children(picture)
            .child(
                div()
                    .flex_1()
                    .min_w(kit::space(40))
                    .child(words)
                    .when(!detail.is_empty(), |x| {
                        x.child(kit::muted(self.colors, detail))
                    })
                    .children(whys.into_iter().map(|why| kit::muted(self.colors, why))),
            )
            .children(buttons);
        self.add(row);
    }

    /// A row that leads to a page about one thing.
    pub fn link(
        &mut self,
        id: &str,
        words: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        to: Page,
    ) {
        self.link_with(None, id, words, detail, to);
    }

    /// The same with a picture before its words.
    pub fn link_with(
        &mut self,
        picture: Option<AnyElement>,
        id: &str,
        words: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        to: Page,
    ) {
        let (words, detail) = (words.into(), detail.into());
        let spoken = format!("{words}. {detail}");
        let about = div()
            .flex_1()
            .min_w_0()
            .child(words)
            .when(!detail.is_empty(), |x| {
                x.child(kit::muted(self.colors, detail))
            });
        let line = div()
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .children(picture)
            .child(about);
        let entry = kit::entry(self.colors, self.id(&format!("link.{id}")), spoken)
            .child(line)
            .on_click(self.cx.listener(move |view, _, _, cx| {
                let from = view.page().cloned();
                view.go(to.clone(), from, cx);
            }));
        self.add(entry);
    }

    /// A secret or other words that someone has to take elsewhere.
    pub fn copyable(&mut self, id: &str, name: &str, text: &str) {
        let own = text.to_owned();
        let copy = button(format!("{id}.copy"), "Copy", Ok(()), move |view, _, cx| {
            view.copy(&own, cx);
        });
        self.row(id, text.to_owned(), name.to_owned(), vec![copy]);
    }

    // Choices.

    pub fn switch(
        &mut self,
        id: &str,
        words: impl Into<SharedString>,
        note: &'static str,
        on: bool,
        may: May,
        act: impl Fn(&mut View, bool, &mut Context<View>) + 'static,
    ) {
        let reason = may.err().map(|why| why.message());
        let note = if reason.is_some() { "" } else { note };
        self.switch_unless(id, words, note, on, reason, act);
    }

    /// The same, with another reason why nobody can use it now. It stands below the note.
    pub fn switch_unless(
        &mut self,
        id: &str,
        words: impl Into<SharedString>,
        note: &'static str,
        on: bool,
        reason: Option<String>,
        act: impl Fn(&mut View, bool, &mut Context<View>) + 'static,
    ) {
        let words = words.into();
        let enabled = reason.is_none();
        let notes = [Some(note.to_owned()), reason];
        let notes: Vec<String> = notes.into_iter().flatten().collect();
        let note = notes.join(" ").trim().to_owned();
        let switch = kit::button(self.colors, self.id(id), "", Kind::Other, enabled)
            .aria_label(words.clone())
            .when(enabled, |x| {
                x.on_click(self.cx.listener(move |view, _, _, cx| act(view, !on, cx)))
            })
            .role(Role::Switch)
            .aria_toggled(on.into())
            .when(!note.is_empty(), |x| x.aria_description(note.clone()))
            .w_full()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(words)
                    .when(!note.is_empty(), |x| x.child(kit::muted(self.colors, note))),
            )
            // The word, not only a color, says which it is.
            .child(if on { "On" } else { "Off" });
        self.add(switch);
    }

    /// One of a few. `chosen` is among the values, or nothing is chosen yet.
    pub fn choice(
        &mut self,
        id: &str,
        label: &'static str,
        options: &[(&str, &str)],
        chosen: &str,
        may: May,
        act: impl Fn(&mut View, &str, &mut Context<View>) + 'static,
    ) {
        let act = Rc::new(act);
        let options: Vec<_> = options
            .iter()
            .map(|(value, words)| {
                let (act, own) = (act.clone(), (*value).to_owned());
                let one = button(
                    format!("{id}.{value}"),
                    (*words).to_owned(),
                    may,
                    move |view, _, cx| act(view, &own, cx),
                );
                let on = *value == chosen;
                self.press(one, Some(format!("{label}: {words}")), Kind::Other)
                    .role(Role::RadioButton)
                    .aria_toggled(on.into())
                    .when(on, |x| {
                        x.bg(kit::color(self.colors.surface_3))
                            .border_color(kit::color(self.colors.control))
                    })
            })
            .collect();
        let group = self.id(&format!("{id}.group"));
        let group = div()
            .id(group.clone())
            .accessibility_id(group)
            .role(Role::RadioGroup)
            .aria_label(label)
            .flex()
            .flex_col()
            .gap_1()
            .child(kit::muted(self.colors, label))
            .child(div().flex().flex_wrap().gap_2().children(options));
        self.add(group);
        self.why(may);
    }
}

/// How an answer stands, in words.
struct Note {
    words: String,
    problem: bool,
}

impl Note {
    fn of<T>(seen: &Seen<'_, T>) -> Option<Self> {
        let from = seen.at.filter(|_| seen.old && seen.value.is_some());
        let from = from.map(|at| format!("This is from {}.", moment(at)));
        let words = match (seen.problem, from) {
            (Some(problem), Some(from)) => format!("{problem} {from}"),
            (Some(problem), None) => problem.to_owned(),
            (None, Some(from)) => from,
            (None, None) if seen.value.is_some() => return None,
            (None, None) if seen.old => OFFLINE.to_owned(),
            (None, None) => LOADING.to_owned(),
        };
        Some(Self {
            words,
            problem: seen.problem.is_some(),
        })
    }
}
