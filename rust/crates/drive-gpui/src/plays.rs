//! Films and sounds that somebody plays, from the server into a copy on this computer. The player
//! begins as soon as enough of it is here, and says which part it waits for.

use aulora_api::{Id, attachments::PART};
use aulora_drive::{Drive, Part, To};
use aulora_player::{
    Coming, LocalCopy,
    taking::{NO_ROOM, Play, Written, write},
};
use gpui::Context;

use crate::model::{CLOSED, Files};

/// One that a view has open.
pub(crate) struct Open {
    play: Play,
    /// Nothing until there is a copy to write into.
    coming: Option<Coming>,
    /// In bytes.
    all: u64,
}

impl Files {
    /// Loads this version for a view that plays it, and gives it a number to ask for it. `all` is
    /// how large it is. Call [`close_play`](Self::close_play) when nobody plays it any more.
    pub fn open_play(&mut self, file: &Id, revision: i64, all: u64, cx: &mut Context<Self>) -> u64 {
        let view = self.new_view();
        let open = Open {
            play: Play::Loading { done: 0, all },
            coming: None,
            all,
        };
        self.plays.insert(view, open);
        let place = aulora_player::place(cx);
        let begins = cx
            .background_executor()
            .spawn(async move { Coming::new(LocalCopy::begin(&place)?, all, PART) });
        let file = [file.clone()];
        cx.spawn(async move |this, cx| {
            let begun = begins.await;
            let _ = this.update(cx, |this, cx| {
                // Nobody wants it any more.
                let Some(open) = this.plays.get_mut(&view) else {
                    return;
                };
                let Ok(coming) = begun else {
                    return this.break_off(view, NO_ROOM.to_owned(), cx);
                };
                open.coming = Some(coming);
                let begun = this.with(cx, |drive, now| {
                    drive.load(&file, Some(revision), &To::View(view), now)
                });
                match begun {
                    Some(Ok(_)) => {}
                    Some(Err(why)) => this.break_off(view, why, cx),
                    None => this.break_off(view, CLOSED.to_owned(), cx),
                }
            });
        })
        .detach();
        view
    }

    pub fn play(&self, view: u64) -> Option<&Play> {
        self.plays.get(&view).map(|open| &open.play)
    }

    /// Its copy goes with the last player.
    pub fn close_play(&mut self, view: u64, cx: &mut Context<Self>) {
        if let Some(open) = self.plays.remove(&view) {
            if let Some(coming) = &open.coming {
                coming.cut();
            }
            self.stop_load(view, cx);
        }
    }

    /// The rest never comes, or nothing plays it.
    fn break_off(&mut self, view: u64, why: String, cx: &mut Context<Self>) {
        self.fail_play(view, why);
        self.stop_load(view, cx);
        cx.notify();
    }

    /// A player that waits for a part is let go.
    pub(crate) fn fail_play(&mut self, view: u64, why: String) {
        if let Some(open) = self.plays.get_mut(&view) {
            if let Some(coming) = &open.coming {
                coming.cut();
            }
            open.play = Play::Failed(why);
        }
    }

    fn stop_load(&mut self, view: u64, cx: &mut Context<Self>) {
        let loads = self.drive(cx).map(Drive::loads).unwrap_or_default();
        if let Some(load) = loads.into_iter().find(|load| load.to == To::View(view)) {
            self.call(cx, |drive, now| drive.cancel(load.number, now));
        }
    }

    /// Whether this part was for a player. Then it is written into its copy.
    pub(crate) fn takes_part(&mut self, view: u64, part: &Part, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.plays.get(&view) else {
            return false;
        };
        let Some(coming) = open.coming.clone() else {
            return true;
        };
        let kind = match &open.play {
            Play::Coming { kind, .. } => Some(kind.clone()),
            _ => None,
        };
        let (load, from, bytes) = (part.load, part.from, part.bytes.clone());
        let executor = cx.background_executor();
        let writes = executor.spawn(async move { write(&coming, from, &bytes.0, kind) });
        cx.spawn(async move |this, cx| {
            let written = writes.await;
            let _ = this.update(cx, |this, cx| this.wrote_part(view, load, written, cx));
        })
        .detach();
        true
    }

    fn wrote_part(
        &mut self,
        view: u64,
        load: u64,
        written: Result<Written, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.plays.get_mut(&view) else {
            return;
        };
        let Some(coming) = open.coming.clone() else {
            return;
        };
        // It can have broken off meanwhile.
        if matches!(open.play, Play::Failed(_)) {
            return;
        }
        let (done, all) = (coming.done(), open.all);
        // Whoever waits for a part decides which one is next.
        let next = coming.next();
        open.play = match written {
            Ok(Written::All(copy, kind)) => Play::Here(copy, kind),
            Ok(Written::Part(Some(kind))) => Play::Coming {
                coming,
                kind,
                done,
                all,
            },
            Ok(Written::Part(None)) => Play::Loading { done, all },
            Err(why) => return self.break_off(view, why, cx),
        };
        match next {
            Some(next) => self.call(cx, |drive, now| drive.wrote_and_wants(load, next, now)),
            None => self.stop_load(view, cx),
        }
        cx.notify();
    }
}
