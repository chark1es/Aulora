//! Sound and video in messages. A player needs a copy on this computer, which is here as long
//! as a tab has it open. It begins as soon as the parts are here that it needs for that.
use super::{People, id_of, transfers::Sink};
use aulora_api::{
    Id,
    attachments::{PART, Variant},
};
use aulora_conversation::{About, Part};
use aulora_player::{Coming, Kind, LocalCopy, Problem};
use gpui::Context;
use std::{collections::btree_map::Entry, time::Duration};

const NO_ROOM: &str = "This computer has no room for a copy to play.";

/// A sound or a film that a tab has open.
pub enum Play {
    Loading {
        done: u64,
        all: u64,
    },
    /// Enough is here to begin, and the rest is on its way.
    Coming {
        coming: Coming,
        kind: Kind,
        done: u64,
        all: u64,
    },
    Here(LocalCopy, Kind),
    Failed(String),
}

enum Written {
    /// More has to come. It says what is in the file once that is known.
    Part(Option<Kind>),
    All(LocalCopy, Kind),
}

/// Writes a part, and says what there is to play. `kind` is what is known already.
fn write(coming: &Coming, from: u64, bytes: &[u8], kind: Option<Kind>) -> Result<Written, String> {
    coming.put(from, bytes).map_err(|_| NO_ROOM)?;
    let kind = match kind {
        Some(kind) => Some(kind),
        None => {
            let refused = |refused| Problem::from(refused).to_string();
            coming.look_at().map_err(refused)?
        }
    };
    if !coming.is_whole() {
        return Ok(Written::Part(kind));
    }
    let kind = kind.ok_or_else(|| Problem::Unread.to_string())?;
    let copy = coming.finish(kind.ending).map_err(|_| NO_ROOM)?;
    Ok(Written::All(copy, kind))
}

impl People {
    pub fn playing(&self, number: u64, file: &Id) -> Option<&Play> {
        let (_, play) = self.talking.get(&number)?.plays.get(file)?;
        Some(play)
    }

    /// A tab wants to play this. Call [`Self::close_play`] when it no longer does.
    pub fn open_play(&mut self, number: u64, file: &Id, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let About::Here(about) = talking.talks.file(file) else {
            return;
        };
        let all = about.size;
        match talking.plays.entry(file.clone()) {
            Entry::Occupied(mut open) => {
                open.get_mut().0 += 1;
                return;
            }
            Entry::Vacant(free) => {
                free.insert((1, Play::Loading { done: 0, all }));
            }
        }
        cx.notify();
        let place = self.copies.clone();
        let executor = cx.background_executor();
        let begins = executor.spawn(async move {
            let copy = LocalCopy::begin(&place)?;
            Coming::new(copy, all, PART)
        });
        let file = file.clone();
        cx.spawn(async move |this, cx| {
            let begun = begins.await;
            let _ = this.update(cx, |this, cx| {
                if this.playing(number, &file).is_none() {
                    return;
                }
                match begun {
                    Ok(coming) => {
                        let sink = Sink::Play {
                            file: file.clone(),
                            coming,
                        };
                        this.load(number, &file, Variant::Original, sink, cx);
                    }
                    Err(_) => this.now_plays(number, &file, Play::Failed(NO_ROOM.into()), cx),
                }
            });
        })
        .detach();
    }

    pub fn close_play(&mut self, number: u64, file: &Id, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let Some((tabs, _)) = talking.plays.get_mut(file) else {
            return;
        };
        *tabs -= 1;
        if *tabs > 0 {
            return;
        }
        talking.plays.remove(file);
        let ours = |sink: &Sink| matches!(sink, Sink::Play { file: own, .. } if own == file);
        let loads = talking.loads.iter().filter(|(_, sink)| ours(sink));
        let loads: Vec<u64> = loads.map(|(load, _)| *load).collect();
        for load in loads {
            self.forget_load(number, load);
        }
        cx.notify();
    }

    /// An account is gone. Its players end with their tabs, and their copies with them. What
    /// another program shows goes now, and what the system still held goes a moment later.
    pub(super) fn forget_plays(&mut self, cx: &mut Context<Self>) {
        /// By then every player has let go.
        const SOON: Duration = Duration::from_secs(5);
        let servers: Vec<_> = self.accounts().all().iter().filter_map(id_of).collect();
        let place = self.copies.clone();
        cx.defer(move |cx| aulora_player::keep_lent(&servers, cx));
        let executor = cx.background_executor().clone();
        let waits = executor.clone();
        let clears = async move {
            waits.timer(SOON).await;
            aulora_player::clear(&place);
        };
        executor.spawn(clears).detach();
    }

    fn now_plays(&mut self, number: u64, file: &Id, now: Play, cx: &mut Context<Self>) {
        let talking = self.talking.get_mut(&number);
        if let Some((_, play)) = talking.and_then(|talking| talking.plays.get_mut(file)) {
            *play = now;
            cx.notify();
        }
    }

    /// The rest of this file never comes, or nothing plays it.
    fn breaks_off(
        &mut self,
        number: u64,
        (load, file): (u64, &Id),
        coming: &Coming,
        why: String,
        cx: &mut Context<Self>,
    ) {
        coming.cut();
        self.forget_load(number, load);
        self.now_plays(number, file, Play::Failed(why), cx);
    }

    pub(super) fn copy_part(
        &mut self,
        number: u64,
        file: Id,
        coming: Coming,
        part: Part,
        cx: &mut Context<Self>,
    ) {
        let Part {
            load, from, bytes, ..
        } = part;
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(why) => return self.breaks_off(number, (load, &file), &coming, why, cx),
        };
        let kind = match self.playing(number, &file) {
            Some(Play::Coming { kind, .. }) => Some(kind.clone()),
            _ => None,
        };
        let executor = cx.background_executor();
        let own = coming.clone();
        let writes = executor.spawn(async move { write(&own, from, &bytes.0, kind) });
        cx.spawn(async move |this, cx| {
            let written = writes.await;
            let _ = this.update(cx, |this, cx| {
                let kind = match written {
                    Ok(Written::Part(kind)) => kind,
                    Ok(Written::All(copy, kind)) => {
                        this.forget_load(number, load);
                        return this.now_plays(number, &file, Play::Here(copy, kind), cx);
                    }
                    Err(why) => return this.breaks_off(number, (load, &file), &coming, why, cx),
                };
                let done = coming.done();
                // Whoever waits for a part decides which one is next.
                let next = coming.next();
                if let Some(Play::Loading { all, .. } | Play::Coming { all, .. }) =
                    this.playing(number, &file)
                {
                    let all = *all;
                    let now = match kind {
                        Some(kind) => Play::Coming {
                            coming,
                            kind,
                            done,
                            all,
                        },
                        None => Play::Loading { done, all },
                    };
                    this.now_plays(number, &file, now, cx);
                }
                let Some(next) = next else { return };
                this.talk(number, cx, |talks, accounts, now| {
                    talks.wrote_and_wants(accounts, load, next, now)
                });
            });
        })
        .detach();
    }
}
