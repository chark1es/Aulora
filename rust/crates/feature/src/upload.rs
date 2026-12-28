//! A file on its way to the server. The rules are those of `aulora_client_files::upload`. This
//! does what they say, for as long as somebody holds it.

use std::{ops::Range, sync::Arc, time::Duration};

use aulora_account::Bytes;
use aulora_api::{
    Failure, Id,
    attachments::{Start, Started, Variant},
};
use aulora_client_files::{
    Trouble,
    trouble::again,
    upload::{Next, Part, Piece, Record, State, Upload},
};
use gpui::{App, Context, Subscription, Task};

use crate::Access;

/// How often an upload begins again from its start.
const TRIES: u32 = 4;
const UNREADABLE: &str = "This file can’t be read any more. Add it again.";
const NO_PLACE: &str = "You can’t add files here any more.";
const GIVEN_UP: &str = "The server doesn’t keep this file. Try again later.";

type Reads = Arc<dyn Fn(Variant, Range<u64>) -> Option<Bytes> + Send + Sync>;

/// How far a file is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadState {
    Going,
    /// Something failed or there is no connection, and it goes on by itself.
    Waiting,
    /// The server has all of it, under this ID. Use it within a day.
    There(Id),
    /// Why, for the person. It doesn't go on.
    Failed(String),
}

/// From [`Access::upload`]. Observe it for its progress. If it is dropped before the file is
/// there, the upload stops, and the server forgets it.
pub struct Sending {
    access: Access,
    start: Start,
    read: Reads,
    /// Nothing until the server knows of it.
    upload: Option<Upload>,
    /// Which upload it is. An answer to an earlier one must not count.
    round: u32,
    state: UploadState,
    online: bool,
    wait: Option<Task<()>>,
    _follows: [Subscription; 2],
}

impl Sending {
    pub(crate) fn new(access: Access, start: Start, read: Reads, cx: &mut Context<Self>) -> Self {
        let follows = [
            access.watch(cx, Self::connection),
            cx.on_release(|this, cx| this.stop(cx)),
        ];
        let mut this = Self {
            online: access.is_online(cx),
            access,
            start,
            read,
            upload: None,
            round: 0,
            state: UploadState::Going,
            wait: None,
            _follows: follows,
        };
        this.begin(cx);
        this.settle(0, cx);
        this
    }

    pub fn state(&self) -> &UploadState {
        &self.state
    }

    /// Bytes that the server has, and all of them.
    pub fn bytes(&self) -> (u64, u64) {
        let all = self.start.size + self.start.thumbnail_size.unwrap_or(0);
        match (&self.state, &self.upload) {
            (UploadState::There(_), _) => (all, all),
            (_, Some(upload)) => upload.bytes(),
            (_, None) => (0, all),
        }
    }

    fn is_over(&self) -> bool {
        matches!(self.state, UploadState::There(_) | UploadState::Failed(_))
    }

    fn connection(&mut self, cx: &mut Context<Self>) {
        let online = self.access.is_online(cx);
        if online == self.online {
            return;
        }
        self.online = online;
        if online && let Some(upload) = &mut self.upload {
            upload.go_on();
        }
        self.drive(cx);
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        self.round += 1;
        let started = self.access.change(&self.start, cx);
        self.after(started, cx, Self::started);
    }

    fn started(&mut self, started: Result<Started, Failure>, cx: &mut Context<Self>) {
        let failure = match started {
            Ok(started) => {
                let record = Record::new(&self.start, &started, None);
                self.upload = Some(Upload::new(record));
                return;
            }
            Err(failure) => failure,
        };
        match Trouble::of(Some(&failure)) {
            Trouble::Later(said) => self.begin_again(said, failure.message, cx),
            Trouble::Epoch | Trouble::SignIn => self.begin_again(None, failure.message, cx),
            Trouble::Gone => self.state = UploadState::Failed(NO_PLACE.into()),
            Trouble::Moved(why) | Trouble::Refused(why) => self.state = UploadState::Failed(why),
        }
    }

    /// From its start, after a pause that grows. `why` is for the person if it was the last try.
    fn begin_again(&mut self, said: Option<u64>, why: String, cx: &mut Context<Self>) {
        self.upload = None;
        if self.round > TRIES {
            self.state = UploadState::Failed(why);
            return;
        }
        self.state = UploadState::Waiting;
        let pause = again(self.round, said, 0);
        self.wait_for(pause, cx, Self::begin);
    }

    fn wait_for(
        &mut self,
        pause: u64,
        cx: &mut Context<Self>,
        then: fn(&mut Self, &mut Context<Self>),
    ) {
        self.wait = Some(cx.spawn(async move |this, cx| {
            let pause = Duration::from_millis(pause);
            cx.background_executor().timer(pause).await;
            let _ = this.update(cx, |this, cx| {
                this.wait = None;
                then(this, cx);
            });
        }));
    }

    /// Passes on what comes of a task, unless another round has begun since.
    fn after<T: 'static>(
        &self,
        task: Task<T>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let round = self.round;
        cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.round == round && !this.is_over() {
                    then(this, found, cx);
                    this.drive(cx);
                }
            });
        })
        .detach();
    }

    /// Everything that can go on now, after every change.
    fn drive(&mut self, cx: &mut Context<Self>) {
        let now = self.access.now(cx).ticks;
        while let Some(next) = self.upload.as_mut().and_then(|upload| upload.next(now)) {
            match next {
                Next::Ask(question) => {
                    let found = self.access.ask(&question, cx);
                    self.after(found, cx, |this, found, cx| match found {
                        Ok(found) => {
                            if let Some(upload) = &mut this.upload {
                                upload.progress(&found);
                            }
                        }
                        Err(failure) => this.failed(None, &failure, cx),
                    });
                }
                Next::Send(part) => self.send(part, cx),
                Next::Finish(finish) => {
                    let done = self.access.change(&finish, cx);
                    self.after(done, cx, |this, done, cx| match done {
                        Ok(_) => {
                            if let Some(upload) = &mut this.upload {
                                upload.finished();
                            }
                        }
                        Err(failure) => this.failed(None, &failure, cx),
                    });
                }
            }
        }
        self.settle(now, cx);
        cx.notify();
    }

    fn send(&self, part: Part, cx: &mut Context<Self>) {
        let (read, piece, range) = (self.read.clone(), part.piece, part.bytes);
        let length = range.end - range.start;
        let executor = cx.background_executor();
        let bytes = executor.spawn(async move { read(piece.variant, range) });
        self.after(bytes, cx, move |this, bytes, cx| {
            let whole = |bytes: &Bytes| bytes.0.len() as u64 == length;
            // It is another file now, or none.
            let Some(bytes) = bytes.filter(whole) else {
                this.stop(cx);
                this.state = UploadState::Failed(UNREADABLE.into());
                return;
            };
            let sent = this.access.put(part.path, bytes, cx);
            this.after(sent, cx, move |this, sent, cx| match sent {
                Ok(()) => {
                    if let Some(upload) = &mut this.upload {
                        upload.arrived(piece);
                    }
                }
                Err(failure) => this.failed(Some(piece), &failure, cx),
            });
        });
    }

    fn failed(&mut self, piece: Option<Piece>, failure: &Failure, cx: &mut Context<Self>) {
        let now = self.access.now(cx).ticks;
        if let Some(upload) = &mut self.upload {
            upload.failed(piece, Trouble::of(Some(failure)), now);
        }
    }

    fn settle(&mut self, now: u64, cx: &mut Context<Self>) {
        let Some(upload) = &self.upload else {
            // The server hasn't answered to its start yet, or it begins again after a pause.
            if !self.is_over() {
                let goes = self.online && self.wait.is_none();
                self.state = if goes {
                    UploadState::Going
                } else {
                    UploadState::Waiting
                };
            }
            return;
        };
        match upload.state().clone() {
            State::Done => {
                self.state = UploadState::There(upload.record().id.clone());
                self.upload = None;
            }
            State::Gone => self.begin_again(None, GIVEN_UP.into(), cx),
            State::Refused(why) => {
                self.state = UploadState::Failed(why);
                self.upload = None;
            }
            State::Waiting(until) => {
                self.state = UploadState::Waiting;
                self.wait_for(until.saturating_sub(now), cx, Self::drive);
            }
            State::Running if self.online => self.state = UploadState::Going,
            State::Running | State::Paused | State::SignIn => self.state = UploadState::Waiting,
        }
    }

    fn stop(&mut self, cx: &mut App) {
        let discard = self.upload.take().and_then(|mut upload| upload.cancel());
        if let Some(discard) = discard {
            // Without an answer the server forgets it after a day.
            self.access.change(&discard, cx).detach();
        }
    }
}
