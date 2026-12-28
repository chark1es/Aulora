//! Sound and video in a list of messages. A press on Play loads a copy, plays it as soon as
//! enough of it is here, and shows its controls in the row, until someone closes them or the tab.
use super::Lane;
use crate::people::Play;
use aulora_api::{Id, attachments::Attachment};
use aulora_client_files::words::{clean, size};
use aulora_conversation::About;
use aulora_player::{Source, View};
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{AnyElement, App, Context, Entity, FocusHandle, Window, div, prelude::*};

/// Something that is open here.
pub(super) struct Opened {
    message: Id,
    /// Nothing until enough of its copy is here.
    view: Option<Entity<View>>,
}

/// The type comes from whoever sent it. It only decides whether there is a button, and the
/// player looks at the bytes.
fn has_sound(mime: Option<&str>) -> bool {
    mime.is_some_and(|mime| mime.starts_with("audio/") || mime.starts_with("video/"))
}

impl Lane {
    fn open_play(&mut self, message: Id, file: Id, w: &mut Window, cx: &mut Context<Self>) {
        self.close_play(&file, cx);
        let focus = self.play_keys.entry(file.clone());
        let focus = focus.or_insert_with(|| cx.focus_handle()).clone();
        let opened = Opened {
            message,
            view: None,
        };
        self.plays.insert(file.clone(), opened);
        let number = self.number;
        self.people
            .update(cx, |people, cx| people.open_play(number, &file, cx));
        // The next button takes the place of this one.
        w.focus(&focus, cx);
        self.files_known(&[file], cx);
        cx.notify();
    }

    fn close_play(&mut self, file: &Id, cx: &mut Context<Self>) {
        if self.plays.remove(file).is_none() {
            return;
        }
        let number = self.number;
        self.people
            .update(cx, |people, cx| people.close_play(number, file, cx));
        self.files_known(std::slice::from_ref(file), cx);
        cx.notify();
    }

    pub(super) fn close_plays(&mut self, cx: &mut App) {
        let number = self.number;
        for file in std::mem::take(&mut self.plays).into_keys() {
            self.people
                .update(cx, |people, cx| people.close_play(number, &file, cx));
        }
    }

    /// Begins to play what has just arrived, and ends what nobody may see any more.
    pub(super) fn follow_plays(&mut self, cx: &mut Context<Self>) {
        if self.plays.is_empty() {
            return;
        }
        let Some(line) = self.line(cx) else {
            self.close_plays(cx);
            return cx.notify();
        };
        let people = self.people.read(cx);
        let is_gone = |file: &Id, message: &Id| {
            let row = line.position(message).and_then(|at| line.row(at));
            let taken = row.is_some_and(|row| {
                row.message.deleted_at.is_some() || !row.message.attachments.contains(file)
            });
            taken || matches!(people.file(self.number, file), About::Gone)
        };
        let (mut gone, mut here, mut known) = (vec![], vec![], vec![]);
        let (mut whole, mut cut) = (vec![], vec![]);
        for (file, opened) in &self.plays {
            if is_gone(file, &opened.message) {
                gone.push(file.clone());
                continue;
            }
            let (source, kind) = match people.playing(self.number, file) {
                Some(Play::Coming { coming, kind, .. }) => (Source::from(coming.clone()), kind),
                Some(Play::Here(copy, kind)) => {
                    let view = opened.view.as_ref();
                    if let Some(view) = view.filter(|view| view.read(cx).is_coming()) {
                        whole.push((view.clone(), copy.clone()));
                        known.push(file.clone());
                    }
                    (Source::from(copy.clone()), kind)
                }
                Some(Play::Failed(_)) => {
                    known.push(file.clone());
                    if opened.view.is_some() {
                        cut.push(file.clone());
                    }
                    continue;
                }
                Some(Play::Loading { .. }) | None => continue,
            };
            let About::Here(about) = people.file(self.number, file) else {
                continue;
            };
            if opened.view.is_none() {
                let name = clean(about.name.as_deref().unwrap_or_default());
                here.push((file.clone(), name, source, kind.clone()));
            }
        }
        for (view, copy) in whole {
            view.update(cx, |view, cx| view.arrived(copy, cx));
        }
        for file in cut {
            // The row says why, and offers another try.
            if let Some(opened) = self.plays.get_mut(&file) {
                opened.view = None;
            }
        }
        for file in gone {
            self.close_play(&file, cx);
        }
        for (file, name, source, kind) in here {
            let Some(focus) = self.play_keys.get(&file).cloned() else {
                continue;
            };
            let host = self.host.clone();
            let id = self.id(&format!("play.{file}"));
            let view = cx.new(|cx| View::new(host, focus, id, name, source, kind, cx));
            let mut room = view.read(cx).room();
            let own = file.clone();
            // It ends with the view.
            cx.observe(&view, move |this, view, cx| {
                let now = view.read(cx).room();
                if now != room {
                    room = now;
                    this.files_known(std::slice::from_ref(&own), cx);
                    cx.notify();
                }
            })
            .detach();
            view.update(cx, |view, cx| view.play(cx));
            if let Some(opened) = self.plays.get_mut(&file) {
                opened.view = Some(view);
            }
            known.push(file);
        }
        self.files_known(&known, cx);
    }

    /// Play, or what has come of that. Nothing for a file without sound.
    pub(super) fn player(
        &self,
        about: &Attachment,
        name: &str,
        message: &Id,
        here: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !has_sound(about.mime.as_deref()) {
            return None;
        }
        let colors = self.host.colors(cx);
        let file = about.id.clone();
        let focus = self.play_keys.get(&file);
        let button = |word: &'static str| {
            let id = self.id(&format!("{}.{file}", word.replace(' ', "").to_lowercase()));
            kit::button(colors, id, word, Kind::Other, true).aria_label(format!("{word} {name}"))
        };
        let begins = |word: &'static str, stops: bool| {
            let (message, file) = (message.clone(), file.clone());
            button(word)
                .tab_stop(stops)
                // A given handle says by itself whether Tab stops there.
                .when_some(focus, |x, focus: &FocusHandle| {
                    x.track_focus(&focus.clone().tab_stop(stops))
                })
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.open_play(message.clone(), file.clone(), w, cx);
                }))
        };
        let ends = |word: &'static str| {
            let file = file.clone();
            button(word).on_click(cx.listener(move |this, _, w, cx| {
                this.close_play(&file, cx);
                if let Some(focus) = this.play_keys.get(&file) {
                    w.focus(focus, cx);
                }
            }))
        };
        let Some(opened) = self.plays.get(&file) else {
            return Some(begins("Play", here).into_any_element());
        };
        let row = div().flex().flex_col().items_start().gap_2().w_full();
        let play = self.people.read(cx).playing(self.number, &file);
        let words = match play {
            Some(Play::Loading { done, all } | Play::Coming { done, all, .. }) if *all > 0 => {
                format!("Loading, {} of {}", size(*done), size(*all))
            }
            _ => "Loading…".into(),
        };
        let id = self.id(&format!("play.loading.{file}"));
        let row = match (&opened.view, play) {
            (Some(view), play) => {
                let comes = matches!(play, Some(Play::Coming { .. }));
                row.child(view.clone())
                    // Without announcing it, since that would talk over what plays.
                    .children(comes.then(|| kit::note(colors, id, words)))
                    .child(ends("Close the player"))
            }
            (None, Some(Play::Failed(why))) => {
                let id = self.id(&format!("play.failed.{file}"));
                row.child(kit::status(colors, id, why.clone(), true))
                    .child(begins("Try again", true))
            }
            (None, _) => {
                let stop = ends("Stop loading");
                let loading = kit::status(colors, id, words, false);
                row.child(loading)
                    .child(stop.when_some(focus, |x, focus: &FocusHandle| {
                        x.track_focus(&focus.clone().tab_stop(true))
                    }))
            }
        };
        Some(row.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::has_sound;

    #[test]
    fn sound_and_video_have_a_button_to_play() {
        assert!(has_sound(Some("audio/ogg")) && has_sound(Some("video/mp4")));
        assert!(!has_sound(Some("application/pdf")) && !has_sound(None));
    }
}
