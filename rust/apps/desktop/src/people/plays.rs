//! Sound and video in messages. A player needs a copy on this computer, which is here as long
//! as a tab has it open.
use super::{People, id_of, transfers::Sink};
use aulora_api::{Id, attachments::Variant};
use aulora_conversation::{About, Part};
use aulora_player::{Kind, LocalCopy, look_at};
use gpui::Context;
use std::{
    collections::btree_map::Entry,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

const NO_ROOM: &str = "This computer has no room for a copy to play.";

/// A sound or a film that a tab has open.
pub enum Play {
    Loading { done: u64, all: u64 },
    Here(LocalCopy, Kind),
    Failed(String),
}

/// Writes a part, and says what there is to play after the last one.
fn write(
    copy: &Mutex<Option<LocalCopy>>,
    bytes: &[u8],
    is_last: bool,
) -> Result<Option<(LocalCopy, Kind)>, String> {
    let mut place = copy.lock().unwrap_or_else(PoisonError::into_inner);
    let own = place.take().ok_or(NO_ROOM)?;
    own.add(bytes).map_err(|_| NO_ROOM)?;
    if !is_last {
        *place = Some(own);
        return Ok(None);
    }
    let kind = look_at(own.path()).map_err(|problem| problem.to_string())?;
    let own = own.finish(kind.ending).map_err(|_| NO_ROOM)?;
    Ok(Some((own, kind)))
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
        let begins = executor.spawn(async move { LocalCopy::begin(&place) });
        let file = file.clone();
        cx.spawn(async move |this, cx| {
            let begun = begins.await;
            let _ = this.update(cx, |this, cx| {
                if this.playing(number, &file).is_none() {
                    return;
                }
                match begun {
                    Ok(copy) => {
                        let sink = Sink::Play {
                            file: file.clone(),
                            copy: Arc::new(Mutex::new(Some(copy))),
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

    pub(super) fn copy_part(
        &mut self,
        number: u64,
        file: Id,
        copy: Arc<Mutex<Option<LocalCopy>>>,
        part: Part,
        cx: &mut Context<Self>,
    ) {
        let Part {
            load,
            from,
            bytes,
            is_last,
        } = part;
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(why) => {
                self.forget_load(number, load);
                return self.now_plays(number, &file, Play::Failed(why), cx);
            }
        };
        let done = from + bytes.0.len() as u64;
        let executor = cx.background_executor();
        let writes = executor.spawn(async move { write(&copy, &bytes.0, is_last) });
        cx.spawn(async move |this, cx| {
            let written = writes.await;
            let _ = this.update(cx, |this, cx| {
                let now = match written {
                    Ok(None) => {
                        if let Some(Play::Loading { all, .. }) = this.playing(number, &file) {
                            let all = *all;
                            this.now_plays(number, &file, Play::Loading { done, all }, cx);
                        }
                        return this.talk(number, cx, |talks, accounts, now| {
                            talks.wrote(accounts, load, now)
                        });
                    }
                    Ok(Some((copy, kind))) => Play::Here(copy, kind),
                    Err(why) => Play::Failed(why),
                };
                this.forget_load(number, load);
                this.now_plays(number, &file, now, cx);
            });
        })
        .detach();
    }
}
