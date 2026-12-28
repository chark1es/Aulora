//! Files in a list of messages: those that someone adds, and those that are there.
use super::{Lane, OpenPdf, OpenPicture};
use crate::{
    chat::paper::is_pdf,
    people::{NO_DIALOG, Picture, Saving},
};
use aulora_api::{Id, attachments::Attachment, chat::Message};
use aulora_client_files::words::{clean, fit, shape, size};
use aulora_conversation::{About, Added, Going};
use aulora_local_files::{REMOVE, SEND, WARNING, picture::is_picture};
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{
    App, Context, Div, ExternalPaths, Focusable as _, KeyDownEvent, ObjectFit, PathPromptOptions,
    Role, Stateful, Window, div, img, prelude::*, px,
};
use std::path::PathBuf;

const NOT_ALLOWED: &str = "You can’t send files here.";
/// The most room for a picture in a row, and the least side of it.
const ROOM: (f32, f32, f32) = (360., 240., 48.);
/// For one whose sender didn't say how large it is.
const UNKNOWN: (f32, f32) = (240., 160.);

/// How far a file is, and whether that is a problem.
fn state(one: &Added) -> (String, bool) {
    match &one.going {
        Going::Preparing => ("Getting ready…".into(), false),
        Going::Asks => (size(one.size.unwrap_or(0)), false),
        Going::Sending { done, all, waits } => {
            let word = if *waits { "Waiting" } else { "Sending" };
            (format!("{word}, {} of {}", size(*done), size(*all)), false)
        }
        Going::There => (size(one.size.unwrap_or(0)), false),
        Going::Failed(why) => (why.clone(), true),
    }
}

/// The same for one that is being saved.
pub(in crate::chat) fn saving(how: &Saving) -> (String, bool) {
    match how {
        Saving::Going { done, all } => {
            let words = format!("Saving, {} of {}", size(*done), size(*all));
            (words, false)
        }
        Saving::Done => ("Saved".into(), false),
        Saving::Failed(why) => (why.clone(), true),
    }
}

impl Lane {
    // What someone adds.

    pub(super) fn may_attach(&self, cx: &App) -> bool {
        let rights = self.rights(cx);
        rights.is_some_and(|rights| rights.attach().is_ok())
    }

    pub(super) fn add_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if !self.may_attach(cx) {
            self.problem = Some(NOT_ALLOWED.into());
            return cx.notify();
        }
        let (number, channel, slot) = (self.number, self.channel.clone(), self.slot());
        self.people.update(cx, |people, cx| {
            people.add_files(number, &channel, &slot, paths, cx);
        });
    }

    pub(super) fn drop_files(&mut self, files: &ExternalPaths, cx: &mut Context<Self>) {
        self.add_files(files.paths().to_vec(), cx);
    }

    /// Paste, if files are in the clipboard. The field leaves those to its surroundings.
    pub(super) fn paste_files(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let stroke = &event.keystroke;
        if stroke.key != "v" || !stroke.modifiers.secondary(cx) || event.is_held {
            return false;
        }
        let item = cx.read_from_clipboard();
        let entries = item.into_iter().flat_map(gpui::ClipboardItem::into_entries);
        let files = entries.filter_map(|entry| match entry {
            gpui::ClipboardEntry::ExternalPaths(files) => Some(files.paths().to_vec()),
            _ => None,
        });
        let files: Vec<PathBuf> = files.flatten().collect();
        if files.is_empty() {
            return false;
        }
        self.add_files(files, cx);
        true
    }

    /// Asks which files, or which one takes the place of this one that failed.
    fn choose_files(&mut self, instead: Option<u64>, cx: &mut Context<Self>) {
        let number = self.number;
        self.people
            .update(cx, |people, cx| people.ask_largest(number, cx));
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: instead.is_none(),
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match (chosen, instead) {
                (Ok(Ok(Some(paths))), None) => this.add_files(paths, cx),
                (Ok(Ok(Some(paths))), Some(file)) => {
                    if let Some(path) = paths.into_iter().next() {
                        let number = this.number;
                        this.people.update(cx, |people, cx| {
                            people.pick_file(number, file, path, cx);
                        });
                    }
                }
                (Ok(Err(_)), _) => {
                    this.problem = Some(NO_DIALOG.into());
                    cx.notify();
                }
                // Nobody chose anything.
                (Ok(Ok(None)) | Err(_), _) => {}
            });
        })
        .detach();
    }

    pub(super) fn attach_button(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let colors = self.host.colors(cx);
        self.may_attach(cx).then(|| {
            kit::button(colors, self.id("attach"), "Add files", Kind::Other, true)
                .on_click(cx.listener(|this, _, _, cx| this.choose_files(None, cx)))
        })
    }

    /// The files that go with the next message, above the composer.
    pub(super) fn adding(&self, cx: &Context<Self>) -> Vec<Div> {
        let people = self.people.read(cx);
        let added = people.files(self.number, &self.channel, &self.slot());
        added.iter().map(|one| self.added(one, cx)).collect()
    }

    /// The files that an unsent message waits for.
    pub(super) fn waits_for(&self, message: &Id, cx: &Context<Self>) -> Vec<Div> {
        let added = self.people.read(cx).waits_for(self.number, message);
        added.iter().map(|one| self.added(one, cx)).collect()
    }

    /// Whether a file may leave that can say where it was taken. Nothing is chosen beforehand.
    fn question(&self, one: &Added, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let (file, name) = (one.file, clean(&one.name));
        let leaves = self
            .people
            .read(cx)
            .is_wanted(self.number, &self.channel, &self.slot());
        let more = if leaves {
            " Your message leaves after your answer."
        } else {
            ""
        };
        let answer = |word: &'static str, id: &str, sends: bool| {
            let id = self.id(&format!("added.{id}.{file}"));
            kit::button(colors, id, word, Kind::Other, true)
                .aria_label(format!("{word}: {name}"))
                .on_click(cx.listener(move |this, _, w, cx| this.answer(file, sends, w, cx)))
        };
        // It has the keyboard after someone has pressed Send.
        let asked = self.asked == Some(file);
        let question = div()
            .id(self.id(&format!("question.{file}")))
            .role(Role::Group)
            .aria_label(format!("{name}. {WARNING}{more}"))
            .when(asked, |x| x.track_focus(&self.question))
            .on_key_down(cx.listener(Self::question_key))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(kit::space(1))
            .bg(kit::color(colors.surface_2))
            .child(kit::text(name.clone()).truncate())
            .child(kit::muted(colors, format!("{WARNING}{more}")))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(answer(SEND, "anyway", true))
                    .child(answer(REMOVE, "without", false)),
            );
        div().py_1().child(question)
    }

    fn answer(&mut self, file: u64, sends: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (number, channel, slot) = (self.number, self.channel.clone(), self.slot());
        let next = self.people.update(cx, |people, cx| {
            let was_wanted = people.is_wanted(number, &channel, &slot);
            if sends {
                people.send_anyway(number, file, cx);
            } else {
                people.remove_file(number, file, cx);
            }
            let next = people.question(number, &channel, &slot);
            next.filter(|_| was_wanted)
        });
        match next {
            Some(next) => self.ask(next, w, cx),
            None => {
                self.asked = None;
                w.focus(&self.composer.focus_handle(cx), cx);
            }
        }
        cx.notify();
    }

    /// Gives the keyboard to the question about this file.
    pub(super) fn ask(&mut self, file: u64, w: &mut Window, cx: &mut Context<Self>) {
        self.asked = Some(file);
        w.focus(&self.question, cx);
        cx.notify();
    }

    /// Escape: they don't want to send the message now.
    fn question_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        let (number, channel, slot) = (self.number, self.channel.clone(), self.slot());
        self.people.update(cx, |people, cx| {
            people.take_back(number, &channel, &slot, cx);
        });
        self.asked = None;
        w.focus(&self.composer.focus_handle(cx), cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn added(&self, one: &Added, cx: &Context<Self>) -> Div {
        if one.going == Going::Asks {
            return self.question(one, cx);
        }
        let colors = self.host.colors(cx);
        let (file, name) = (one.file, clean(&one.name));
        let (words, problem) = state(one);
        let button = |word: &'static str, id: &str| {
            let id = self.id(&format!("added.{id}.{file}"));
            kit::button(colors, id, word, Kind::Quiet, true).aria_label(format!("{word} {name}"))
        };
        let again = problem && one.size.is_some();
        let status = kit::status(colors, self.id(&format!("added.{file}")), words, problem);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .py_1()
            .child(
                kit::paragraph(self.id(&format!("added.name.{file}")), name.clone())
                    .min_w_0()
                    .truncate(),
            )
            .child(status)
            .when(again, |x| {
                x.child(button("Try again", "again").on_click(cx.listener(
                    move |this, _, _, cx| {
                        let number = this.number;
                        this.people.update(cx, |people, cx| {
                            people.send_file_again(number, file, cx);
                        });
                    },
                )))
            })
            .when(problem, |x| {
                x.child(
                    button("Replace", "choose").on_click(
                        cx.listener(move |this, _, _, cx| this.choose_files(Some(file), cx)),
                    ),
                )
            })
            .child(
                button("Remove", "remove").on_click(cx.listener(move |this, _, _, cx| {
                    let number = this.number;
                    this.people
                        .update(cx, |people, cx| people.remove_file(number, file, cx));
                })),
            )
    }

    // What is there.

    /// Everything about the files of these messages that a row shows.
    pub(super) fn describe(&self, files: Vec<Id>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        let (people, number, channel) = (self.people.clone(), self.number, self.channel.clone());
        // The accounts can be what is speaking right now.
        cx.defer(move |cx| {
            people.update(cx, |people, cx| {
                people.describe(number, &channel, files, cx);
            });
        });
    }

    /// Rows are higher once it is known what is in them.
    pub(super) fn files_known(&mut self, files: &[Id], cx: &App) {
        let Some(line) = self.line(cx) else { return };
        let has = |at: usize| {
            let row = line.row(at);
            row.is_some_and(|row| row.message.attachments.iter().any(|id| files.contains(id)))
        };
        let keys = line.keys().enumerate().filter(|(at, _)| has(*at));
        for (at, key) in keys {
            self.list.change(at, super::row_key(key));
        }
    }

    /// Loads the pictures of the rows that are in view, the newest first.
    pub(super) fn look_at_pictures(&self, cx: &mut Context<Self>) {
        let Some(line) = self.line(cx) else { return };
        let rows = self.list.in_view().rev();
        let files: Vec<Id> = rows
            .filter_map(|at| line.row(at))
            .flat_map(|row| row.message.attachments.iter().cloned())
            .collect();
        if !files.is_empty() {
            let number = self.number;
            self.people
                .update(cx, |people, cx| people.show_pictures(number, &files, cx));
        }
    }

    pub(super) fn files(&self, message: &Message, here: bool, cx: &Context<Self>) -> Vec<Div> {
        if message.deleted_at.is_some() {
            return vec![];
        }
        let colors = self.host.colors(cx);
        let people = self.people.read(cx);
        let pictures = message.attachments.iter().filter(|id| {
            let about = people.file(self.number, id);
            matches!(about, About::Here(about) if is_picture(about.mime.as_deref()))
        });
        let pictures: Vec<Id> = pictures.cloned().collect();
        let files = message.attachments.iter();
        let files = files.map(|id| match people.file(self.number, id) {
            About::Unknown => kit::muted(colors, "Loading a file…"),
            About::Gone => kit::muted(colors, "This file isn’t there any more."),
            About::Here(about) => {
                let open = pictures.iter().position(|picture| picture == id);
                let open = open.map(|at| (message.id.clone(), pictures.clone(), at));
                self.file(about, &message.id, open, here, cx)
            }
        });
        files.collect()
    }

    /// The same for screen readers, who hear a row as a whole.
    pub(super) fn spoken_files(&self, message: &Message, cx: &App) -> String {
        let people = self.people.read(cx);
        let files = message.attachments.iter().map(|id| {
            if let About::Here(about) = people.file(self.number, id) {
                let name = clean(about.name.as_deref().unwrap_or_default());
                format!(". File {name}, {}", size(about.size))
            } else {
                ". A file".to_owned()
            }
        });
        files.collect()
    }

    /// `open` is what a press on the picture shows: its message, all of its pictures, and which.
    fn file(
        &self,
        about: &Attachment,
        message: &Id,
        open: Option<(Id, Vec<Id>, usize)>,
        here: bool,
        cx: &Context<Self>,
    ) -> Div {
        let colors = self.host.colors(cx);
        let people = self.people.read(cx);
        let name = clean(about.name.as_deref().unwrap_or_default());
        let player = self.player(about, &name, message, here, cx);
        let status = people.saving(self.number, &about.id).map(saving);
        let busy = matches!(
            people.saving(self.number, &about.id),
            Some(Saving::Going { .. })
        );
        let file = about.id.clone();
        let save = self.id(&format!("save.{}", about.id));
        let save = kit::button(colors, save, "Save", Kind::Quiet, !busy)
            .aria_label(format!("Save {name}"))
            .tab_stop(here)
            .when(!busy, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| {
                    let number = this.number;
                    this.people
                        .update(cx, |people, cx| people.save_as(number, &file, cx));
                }))
            });
        let pdf = is_pdf(about.mime.as_deref()).then(|| {
            let (message, file, name) = (message.clone(), about.id.clone(), name.clone());
            let id = self.id(&format!("pdf.{file}"));
            kit::button(colors, id, "Open", Kind::Quiet, true)
                .aria_label(format!("Open {name}"))
                .tab_stop(here)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(OpenPdf {
                        message: message.clone(),
                        file: file.clone(),
                        name: name.clone(),
                    });
                }))
        });
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .pt_1()
            .children(open.map(|open| self.preview(about, &name, open, here, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .max_w_full()
                    .child(kit::text(name).min_w_0().truncate())
                    .child(kit::muted(colors, size(about.size)).flex_none())
                    .children(pdf)
                    .child(save)
                    .children(status.map(|(words, problem)| {
                        let id = self.id(&format!("saving.{}", about.id));
                        kit::status(colors, id, words, problem)
                    })),
            )
            .children(player)
    }

    /// A picture, or the room for it, so that the row is as high before it is there.
    /// A press on it shows it in full size.
    fn preview(
        &self,
        about: &Attachment,
        name: &str,
        (message, files, at): (Id, Vec<Id>, usize),
        here: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let shape = about.dimensions.as_deref().and_then(shape);
        let (wide, high) = shape.map_or(UNKNOWN, |shape| fit(shape, ROOM.0, ROOM.1, ROOM.2));
        let shown = match self.people.read(cx).picture(self.number, &about.id) {
            Some(Picture::Here(picture)) => img(picture.clone())
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            Some(Picture::Failed) => {
                kit::muted(colors, "This picture can’t be shown.").into_any_element()
            }
            Some(Picture::Loading) | None => div().into_any_element(),
        };
        let id = self.id(&format!("picture.{}", about.id));
        kit::frame(colors, id, format!("Show {name}"))
            .tab_stop(here)
            .w(px(wide))
            .h(px(high))
            .max_w_full()
            .overflow_hidden()
            .bg(kit::color(colors.surface_2))
            .child(shown)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(OpenPicture {
                    message: message.clone(),
                    files: files.clone(),
                    at,
                });
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_says_how_far_it_is() {
        let words = |going: Going| {
            state(&Added {
                file: 1,
                name: "plan.pdf".into(),
                size: Some(2_000_000),
                going,
            })
        };
        let sending = |waits: bool| Going::Sending {
            done: 500_000,
            all: 2_000_000,
            waits,
        };
        assert_eq!(words(sending(false)).0, "Sending, 500 kB of 2 MB");
        assert_eq!(words(sending(true)).0, "Waiting, 500 kB of 2 MB");
        assert_eq!(words(Going::There), ("2 MB".into(), false));
        assert_eq!(words(Going::Failed("No.".into())), ("No.".into(), true));
    }
}
