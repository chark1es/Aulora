//! What a tab shows: the library or one note, for as long as somebody is signed in.

use aulora_api::Id;
use aulora_feature::HostAccount as _;
use aulora_ui_gpui::{
    features::{Host, Screen},
    kit,
};
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Window, prelude::*,
};

use crate::{library::Library, model::Model, note::NoteView};

/// What the tab's route names.
#[derive(Clone)]
pub(crate) enum What {
    Library,
    Note(Id),
}

enum Shown {
    Library(Entity<Library>),
    Note(Entity<NoteView>),
}

pub(crate) struct NotesScreen(Entity<View>);

impl NotesScreen {
    pub fn new(what: What, host: Host, cx: &mut App) -> Self {
        Self(cx.new(|cx| View::new(what, host, cx)))
    }

    /// Once the note is there.
    fn to_title(view: &mut View, cx: &mut Context<View>) {
        if let Some((_, Shown::Note(note))) = &view.shown
            && std::mem::take(&mut view.enters_title)
        {
            note.update(cx, |note, cx| note.enter_title(cx));
        }
    }
}

impl Screen for NotesScreen {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus_handle(cx)
    }

    /// This device keeps what someone writes, so a tab can close. Only if it can't, the words
    /// are nowhere else.
    fn unsaved(&self, cx: &App) -> bool {
        self.revision(cx) > 0
    }

    fn part(&self, focus: Option<&FocusHandle>, cx: &App) -> Option<String> {
        let Some((_, Shown::Note(note))) = &self.0.read(cx).shown else {
            return None;
        };
        let is_title = note.read(cx).is_title(focus?, cx);
        is_title.then(|| "title".to_owned())
    }

    fn come_back(&self, _: &str, cx: &mut App) {
        self.0.update(cx, |view, cx| {
            view.enters_title = true;
            Self::to_title(view, cx);
        });
    }

    fn revision(&self, cx: &App) -> u64 {
        match &self.0.read(cx).shown {
            Some((_, Shown::Note(note))) => note.read(cx).at_risk(cx),
            _ => 0,
        }
    }
}

struct View {
    host: Host,
    what: What,
    /// For the account with this number. Someone who signs in again has another one.
    shown: Option<(u64, Shown)>,
    /// Someone was in the title before the window closed.
    enters_title: bool,
    focus: FocusHandle,
}

impl View {
    fn new(what: What, host: Host, cx: &mut Context<Self>) -> Self {
        Self::soon(cx);
        Self {
            host,
            what,
            shown: None,
            enters_title: false,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// The shell opens the screen, or draws it, and can't be asked until it is done.
    fn soon(cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, Self::settle);
        });
    }

    fn number(&self, cx: &App) -> Option<u64> {
        self.host.account(cx).map(|access| access.number())
    }

    /// Follows who is signed in.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let access = self.host.account(cx);
        let number = access.as_ref().map(|access| access.number());
        if self.shown.as_ref().map(|shown| shown.0) == number {
            return;
        }
        let model = access.and_then(|access| Model::of(&access, cx));
        self.shown = number.zip(model).map(|(number, model)| {
            let host = self.host.clone();
            let shown = match &self.what {
                What::Library => Shown::Library(cx.new(|cx| Library::new(host, model, cx))),
                What::Note(note) => {
                    let note = note.clone();
                    Shown::Note(cx.new(|cx| NoteView::new(host, model, note, cx)))
                }
            };
            (number, shown)
        });
        NotesScreen::to_title(self, cx);
        cx.notify();
    }
}

impl Focusable for View {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.shown {
            Some((_, Shown::Library(library))) => library.focus_handle(cx),
            Some((_, Shown::Note(note))) => note.focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

impl Render for View {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.shown.as_ref().map(|shown| shown.0) != self.number(cx) {
            Self::soon(cx);
        }
        // The tab was chosen before there was anything in it.
        if self.focus.is_focused(w) && self.shown.is_some() {
            w.focus(&self.focus_handle(cx), cx);
        }
        let colors = self.host.colors(cx);
        match &self.shown {
            Some((_, Shown::Library(library))) => library.clone().into_any_element(),
            Some((_, Shown::Note(note))) => note.clone().into_any_element(),
            None => {
                let id = |name: &str| self.host.control_id(&format!("notes.{name}"));
                let words = "Nobody is signed in here.";
                kit::page(id("waits"), "Notes")
                    .track_focus(&self.focus)
                    .child(kit::column().child(kit::status(colors, id("status"), words, false)))
                    .into_any_element()
            }
        }
    }
}
