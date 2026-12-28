//! This person's voice on its way into a transcript, as far as the server is asked
//! about it. The rules are in `aulora_client_calls::scribe`.
use super::Desk;
use aulora_api::{
    Code, Id,
    transcripts::{GetAudioTicket, OptOut},
};
use aulora_client_calls::scribe::{Refusal, Scribing};
use aulora_web_call::Clerk;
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
        spawn_local(async move {
            let command = OptOut {
                transcript: transcript.clone(),
                out,
            };
            // It goes on until there is an answer, also over a lost connection.
            let done = desk.shell.live().run(&command).await;
            if out {
                return;
            }
            if let Some(writer) = desk.writer.get_value() {
                writer.told(&transcript, done.is_ok());
            }
            match done {
                Err(failure) if failure.code != Code::SignInRequired => {
                    desk.shell.tell(failure.message);
                }
                _ => {}
            }
        });
    }

    fn changed(&self) {
        let state = self.0.writer.get_value().map(|writer| writer.state());
        self.0.scribing.set(state.unwrap_or_default());
    }
}

impl Desk {
    /// Says what is to be written now. There is nothing to say before the first call
    /// with a transcript.
    pub(super) fn fit_writer(self) {
        let state = self.session.with_value(|session| {
            let session = session.as_ref()?;
            Some((session.transcript().cloned(), session.is_heard()))
        });
        let (transcript, heard) = state.unwrap_or_default();
        let writer = self.writer.get_value().or_else(|| {
            transcript.as_ref()?;
            let kit = self.kit.get_value()?;
            let writer = (kit.writer)(Rc::new(AtDesk(self)));
            self.writer.set_value(Some(Rc::clone(&writer)));
            // It opened before the transcript began.
            writer.microphone(self.own_voice.get_value().as_ref());
            Some(writer)
        });
        if let Some(writer) = writer {
            writer.look(transcript.as_ref(), heard);
        }
    }

    pub(super) fn stop_writing(self) {
        if let Some(writer) = self.writer.get_value() {
            writer.look(None, false);
        }
        self.writer.set_value(None);
        self.own_voice.set_value(None);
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
        }
    }

    pub fn write_again(self) {
        if let Some(writer) = self.writer.get_value() {
            writer.again();
        }
    }
}
