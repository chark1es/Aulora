//! A film or a sound, which plays where the content of other files stands. It begins when somebody
//! presses Play, and ends with the screen, with another version, or when they close the player.

use aulora_client_files::words::size;
use aulora_player::{Source, View, taking::Play};
use gpui::Entity;

use super::*;

pub(super) struct Playing {
    revision: i64,
    /// Its number in the model.
    view: u64,
    /// Nothing until enough of its copy is here.
    player: Option<Entity<View>>,
}

impl FileView {
    /// The version that is shown, and how large it is as soon as that is known.
    fn playable(&self, sheet: &Sheet) -> Option<(i64, Option<u64>)> {
        let (file, shown) = (sheet.file()?, sheet.shown()?);
        if !shown.bytes || !is_media(shown.viewer) {
            return None;
        }
        let revision = self.looking.unwrap_or(file.revision);
        let size = if revision == file.revision {
            Some(file.size)
        } else {
            let own = sheet.versions().and_then(|all| all.get(revision));
            own.map(|version| version.size)
        };
        Some((revision, size.and_then(|size| u64::try_from(size).ok())))
    }

    fn begin_play(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.end_play(cx);
        let found = self.sheet(cx).and_then(|sheet| self.playable(sheet));
        let Some((revision, Some(size))) = found else {
            return;
        };
        let id = self.id.clone();
        let view = self
            .files
            .update(cx, |files, cx| files.open_play(&id, revision, size, cx));
        self.play = Some(Playing {
            revision,
            view,
            player: None,
        });
        // The next button takes the place of this one.
        w.focus(&self.play_focus, cx);
        cx.notify();
    }

    /// Nothing of it stays.
    pub(super) fn end_play(&mut self, cx: &mut App) {
        if let Some(own) = self.play.take() {
            self.files
                .update(cx, |files, cx| files.close_play(own.view, cx));
        }
    }

    /// Begins to play what has just arrived. A newer version of the file doesn't end it.
    pub(super) fn follow_play(&mut self, cx: &mut Context<Self>) {
        let Some(own) = &self.play else { return };
        let (source, kind) = match self.files.read(cx).play(own.view) {
            Some(Play::Coming { coming, kind, .. }) => (Source::from(coming.clone()), kind.clone()),
            Some(Play::Here(copy, kind)) => (Source::from(copy.clone()), kind.clone()),
            Some(Play::Failed(_)) => {
                // The screen says why, and offers another try.
                if let Some(own) = &mut self.play {
                    own.player = None;
                }
                return;
            }
            Some(Play::Loading { .. }) | None => return,
        };
        if let Some(player) = own.player.clone() {
            if let Source::Here(copy) = source
                && player.read(cx).is_coming()
            {
                player.update(cx, |player, cx| player.arrived(copy, cx));
            }
            return;
        }
        let (host, focus) = (self.host.clone(), self.play_focus.clone());
        let id = self.id(&format!("play.{}", own.revision));
        let name = self.name(cx);
        let player = cx.new(|cx| View::new(host, focus, id, name, source, kind, cx));
        player.update(cx, |player, cx| player.play(cx));
        if let Some(own) = &mut self.play {
            own.player = Some(player);
        }
    }

    pub(super) fn drawn_play(&self, sheet: &Sheet, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let name = self.name(cx);
        let room = div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .p_6()
            .size_full();
        let is_known = matches!(self.playable(sheet), Some((_, Some(_))));
        let begins = |words: &'static str| {
            self.press("play", words, is_known, cx, |this, w, cx| {
                this.begin_play(w, cx);
            })
            .aria_label(format!("{words} {name}"))
            .track_focus(&self.play_focus.clone().tab_stop(is_known))
        };
        let ends = |id: &str, words: &'static str| {
            self.press(id, words, true, cx, |this, w, cx| {
                this.end_play(cx);
                w.focus(&this.play_focus, cx);
                cx.notify();
            })
            .aria_label(format!("{words} {name}"))
        };
        let Some(own) = &self.play else {
            return room.child(begins("Play")).into_any_element();
        };
        let play = self.files.read(cx).play(own.view);
        let words = match play {
            Some(Play::Loading { done, all } | Play::Coming { done, all, .. }) if *all > 0 => {
                format!("Loading, {} of {}", size(*done), size(*all))
            }
            _ => "Loading…".to_owned(),
        };
        let id = self.id("play.loading");
        match (&own.player, play) {
            (Some(player), play) => {
                let comes = matches!(play, Some(Play::Coming { .. }));
                room.child(player.clone())
                    // Without announcing it, since that would talk over what plays.
                    .children(comes.then(|| kit::note(colors, id, words)))
                    .child(ends("play.close", "Close the player"))
            }
            (None, Some(Play::Failed(why))) => room
                .child(kit::status(
                    colors,
                    self.id("play.failed"),
                    why.clone(),
                    true,
                ))
                .child(begins("Try again")),
            (None, _) => room.child(kit::status(colors, id, words, false)).child(
                ends("play.stop", "Stop loading")
                    .track_focus(&self.play_focus.clone().tab_stop(true)),
            ),
        }
        .into_any_element()
    }
}

/// Whether the app's own player is for it.
pub(super) fn is_media(viewer: Viewer) -> bool {
    matches!(viewer, Viewer::Film | Viewer::Sound)
}
