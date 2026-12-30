//! This person's voice on its way into a transcript, as far as the server is asked
//! about it. The rules are in `aulora_client_calls::scribe`.
use super::Desk;
use aulora_api::{
    Code, Id,
    transcripts::{GetAudioTicket, GetService, OptOut, StartTranscript, StopTranscript},
};
use aulora_client_calls::{
    Session,
    newest::Newest,
    scribe::{Refusal, Scribing, Stopped},
    transcript::obstacle,
};
use aulora_web_call::{Clerk, notice_is_seen};
use leptos::{prelude::*, task::spawn_local};
use std::rc::Rc;
use web_sys::MediaStream;

struct AtDesk(Desk);

impl Clerk for AtDesk {
    fn ticket(&self, line: u32, transcript: Id) {
        let desk = self.0;
        spawn_local(async move {
            let http = desk.shell.http();
            let answer = http.ask(&GetAudioTicket { transcript }).await;
            let answer = answer.map(|ticket| ticket.token);
            if let Some(writer) = desk.writer.get_value() {
                writer.ticket(line, answer.map_err(|failure| Refusal::of(failure.code)));
            }
        });
    }

    fn tell(&self, transcript: Id, out: bool) {
        let desk = self.0;
        let say = |all: &mut Newest<_, _>| all.say(transcript.clone(), out);
        if let Some(out) = desk.choices.try_update_value(say).flatten() {
            desk.say_choice(transcript, out);
        }
    }

    fn changed(&self) {
        let state = self.0.writer.get_value().map(|writer| writer.state());
        self.0.scribing.set(state.unwrap_or_default());
    }
}

impl Desk {
    /// Tells the server, and after its answer whatever this person has chosen since.
    fn say_choice(self, transcript: Id, out: bool) {
        let round = self.round.get_value();
        spawn_local(async move {
            let command = OptOut {
                transcript: transcript.clone(),
                out,
            };
            // It goes on until there is an answer, also over a lost connection.
            let done = self.shell.live().run(&command).await;
            let next = self.choices.try_update_value(|all| all.told(&transcript));
            if self.round.get_value() != round {
                return;
            }
            if !out {
                if let Some(writer) = self.writer.get_value() {
                    writer.told(&transcript, done.is_ok());
                }
                match done {
                    Err(failure) if failure.code != Code::SignInRequired => {
                        self.shell.tell(failure.message);
                    }
                    _ => {}
                }
            }
            if let Some(out) = next.flatten() {
                self.say_choice(transcript, out);
            }
        });
    }

    pub(super) fn fit_writer(self) {
        self.inside(|inside| (inside.writer)(self));
    }

    pub(super) fn watch_notice(self) {
        self.inside(|inside| (inside.notice)(self));
    }

    /// Nothing of a voice leaves before this person has had the notice in front of them for a
    /// while. Only the page knows whether it is drawn and seen.
    pub(super) fn watch_notice_now(self) {
        let runs = self.session.with_value(|session| {
            let session = session.as_ref();
            session.and_then(Session::transcript).is_some()
        });
        if !runs {
            return;
        }
        let (seen, now) = (notice_is_seen(), self.shell.live().clock());
        let effects = self
            .session
            .try_update_value(|session| session.as_mut().map(|session| session.sees(seen, now)));
        let effects = effects.flatten().unwrap_or_default();
        if !effects.is_empty() {
            self.act(|_, _| effects);
        }
        if let Some(writer) = self.writer.get_value() {
            writer.sees(seen);
        }
    }

    /// Says what is to be written now. There is nothing to say before the first call
    /// with a transcript.
    pub(super) fn fit_writer_now(self) {
        let state = self.session.with_value(|session| {
            let session = session.as_ref()?;
            Some((session.transcript().cloned(), session.is_heard()))
        });
        let (transcript, heard) = state.unwrap_or_default();
        let writer = self.writer.get_value().or_else(|| {
            transcript.as_ref()?;
            let Some(make) = self.maker.get_value() else {
                self.fetch_writer();
                return None;
            };
            let writer = make(Rc::new(AtDesk(self)));
            self.writer.set_value(Some(Rc::clone(&writer)));
            // It opened before the transcript began.
            writer.microphone(self.own_voice.get_value().as_ref());
            Some(writer)
        });
        if let Some(writer) = writer {
            writer.look(transcript.as_ref(), heard);
            if self.kept_out.try_update_value(std::mem::take) == Some(true) {
                writer.keep_out(true);
            }
            if transcript.is_some() {
                // It is drawn by then, and its time begins.
                request_animation_frame(move || self.watch_notice());
            }
        } else if transcript.is_none() {
            // It ended before anything of a voice was here.
            self.fetched.set_value(false);
            self.kept_out.set_value(false);
            if self.scribing.get_untracked() != Scribing::Off {
                self.scribing.set(Scribing::Off);
            }
        }
    }

    /// Loads the way into transcripts. Nothing of a voice leaves before it is here and its
    /// own notice has stood, but the person is told at once and can keep out already.
    fn fetch_writer(self) {
        if self.fetched.get_value() {
            return;
        }
        self.fetched.set_value(true);
        if self.scribing.get_untracked() != Scribing::KeptOut {
            self.scribing.set(Scribing::Notice);
        }
        spawn_local(async move {
            let found = (self.voice)().await;
            if found.is_some() {
                self.maker.set_value(found);
                self.fit_writer();
            } else if self.scribing.get_untracked() == Scribing::Notice {
                self.scribing.set(Scribing::Stopped(Stopped::Unreachable));
            }
        });
    }

    pub(super) fn stop_writing(self) {
        if let Some(writer) = self.writer.get_value() {
            writer.look(None, false);
        }
        self.writer.set_value(None);
        self.own_voice.set_value(None);
        self.fetched.set_value(false);
        self.kept_out.set_value(false);
        self.scribing.set(Scribing::Off);
    }

    /// The microphone as the call sends it now.
    pub(super) fn write_from(self, stream: Option<&MediaStream>) {
        self.own_voice.set_value(stream.cloned());
        if let Some(writer) = self.writer.get_value() {
            writer.microphone(stream);
        }
        self.fit_writer();
    }

    // What a reader does.

    pub fn keep_out(self, out: bool) {
        if let Some(writer) = self.writer.get_value() {
            writer.keep_out(out);
            return;
        }
        self.kept_out.set_value(out);
        let state = if out {
            Scribing::KeptOut
        } else {
            Scribing::Notice
        };
        self.scribing.set(state);
        if !out {
            self.write_again();
        }
    }

    /// Starts a transcript of this call, or ends the one that runs. Everybody in the
    /// call is told by the server.
    pub fn transcribe(self) {
        let (running, call) = self.session.with_value(|session| {
            let session = session.as_ref();
            let call = session.and_then(Session::call).map(|call| call.id.clone());
            (session.and_then(Session::transcript).cloned(), call)
        });
        if let Some(transcript) = running {
            self.run(&StopTranscript { transcript }, |_| {});
            return;
        }
        let Some(call) = call else { return };
        spawn_local(async move {
            // It says why not in better words than a refusal does.
            let service = self.shell.http().ask(&GetService {}).await;
            match service.as_ref().ok().and_then(obstacle) {
                Some(why) => self.shell.tell(why),
                None => self.run(&StartTranscript { call }, |_| {}),
            }
        });
    }

    pub fn write_again(self) {
        if let Some(writer) = self.writer.get_value() {
            writer.again();
        } else {
            self.fetched.set_value(false);
            self.fit_writer();
        }
    }
}
