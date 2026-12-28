//! The camera and the shared screen of this person. Both start with a click, and
//! the server hears about them once the browser has given them.
use super::{Desk, constraints};
use crate::line::{Line, Opening};
use aulora_api::calls::Media;
use aulora_client_calls::{
    Line as Number, Session,
    devices::{Devices, Kind},
};
use aulora_web_call::{Mine, Source, Trouble, cameras};
use aulora_web_shell::pause;
use js_sys::{JSON, Reflect};
use leptos::{prelude::*, task::spawn_local};
use std::{
    future::ready,
    task::{Context, Poll, Waker},
    time::Duration,
};
use wasm_bindgen::JsValue;

/// Pictures of a shared screen in a second. Text is worth more than movement.
const SHARE_RATE: u32 = 15;
/// How long a camera stays off before it is turned on again.
const REST: Duration = Duration::from_millis(500);

/// Begins at once: a browser only asks for a screen while a click is handled.
fn begun(mut opening: Opening) -> Opening {
    match opening
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(done) => Box::pin(ready(done)),
        Poll::Pending => opening,
    }
}

fn text(error: &JsValue, name: &str) -> String {
    Reflect::get(error, &name.into())
        .ok()
        .and_then(|value| value.as_string())
        .unwrap_or_default()
}

/// Browsers on phones can't share a screen.
pub fn can_share() -> bool {
    Reflect::get(&window().navigator(), &"mediaDevices".into())
        .and_then(|devices| Reflect::get(&devices, &"getDisplayMedia".into()))
        .is_ok_and(|asks| asks.is_function())
}

impl Desk {
    fn change_media(self, change: impl FnOnce(&mut Media)) {
        let media = self.session.with_value(|s| s.as_ref().map(Session::media));
        let Some(mut media) = media else { return };
        change(&mut media);
        self.act(|session, _| session.set_media(media));
    }

    /// Asks the present line for a picture. `None` if there is no line.
    fn ask_line(self, ask: impl FnOnce(&dyn Line) -> Opening) -> Option<(Number, Opening)> {
        let line = self
            .session
            .with_value(|session| session.as_ref().and_then(Session::line));
        let (number, ..) = line?;
        let mut opening = None;
        self.with_line(number, |one| opening = Some(begun(ask(&*one.line))));
        opening.map(|opening| (number, opening))
    }

    pub fn turn_camera(self, on: bool) {
        self.picture.set(None);
        if on {
            self.open_camera();
        } else {
            self.each(|line| line.stop(Source::Camera));
            self.change_media(|media| media.camera = false);
        }
    }

    /// The answer to the question about their room.
    pub fn show_room(self) {
        self.unveiling.set(false);
        self.arrange(Devices::show_room);
        self.turn_camera(true);
    }

    /// Also for a new line, while the camera is on. Every way to it goes through here.
    pub(super) fn open_camera(self) {
        // The most that it sends. The engine sends smaller sizes too.
        let chosen = self.devices.get_untracked();
        if chosen.asks_about_room() {
            self.unveiling.set(true);
            return;
        }
        let (_, (width, height, rate)) = chosen.size();
        let wanted = constraints(&chosen.camera());
        let asked = self.ask_line(|line| line.camera(wanted, width, height, rate));
        let Some((number, opening)) = asked else {
            return;
        };
        spawn_local(async move {
            let opened = opening.await;
            if !self.is_present(number) {
                return;
            }
            match opened {
                Ok(true) => self.change_media(|media| media.camera = true),
                // Something newer was wanted in the meantime.
                Ok(false) => {}
                Err(error) => {
                    self.change_media(|media| media.camera = false);
                    self.picture.set(Some(Trouble::of(&error)));
                }
            }
        });
    }

    /// What helps a camera that sends nothing, if anything does.
    pub fn restart_camera(self) {
        self.turn_camera(false);
        spawn_local(async move {
            pause(REST).await;
            self.turn_camera(true);
        });
    }

    /// Goes on with the next camera of the computer, and after the last one with
    /// the first.
    pub fn change_camera(self) {
        self.turn_camera(false);
        spawn_local(async move {
            let all = cameras().await;
            let now = self.devices.get_untracked();
            let now = now.device(Kind::Camera);
            let at = all.iter().position(|id| Some(id.as_str()) == now);
            let next = (at.unwrap_or_default() + 1) % all.len().max(1);
            let next = all.get(next).map(String::as_str);
            self.arrange(|devices| devices.choose(Kind::Camera, next));
            self.turn_camera(true);
        });
    }

    pub fn share(self, on: bool) {
        self.picture.set(None);
        if !on {
            self.end_share();
            return;
        }
        let wanted = JSON::parse(r#"{"video":true,"audio":true}"#).unwrap_or(JsValue::NULL);
        let Some((number, opening)) = self.ask_line(|line| line.share(wanted, SHARE_RATE)) else {
            return;
        };
        spawn_local(async move {
            let opened = opening.await;
            if !self.is_present(number) {
                return;
            }
            match opened {
                Ok(true) => {
                    self.change_media(|media| media.sharing = true);
                    self.shell.say("Your screen is shared.");
                }
                Ok(false) => {}
                Err(error) => match text(&error, "name").as_str() {
                    // Closing the browser's picker is no trouble. If the computer
                    // refuses, only the message tells.
                    "NotAllowedError" if !text(&error, "message").contains("system") => {}
                    "NotAllowedError" => self.picture.set(Some(Trouble::ShareRefused)),
                    _ => self.picture.set(Some(Trouble::ShareFailed)),
                },
            }
        });
    }

    fn end_share(self) {
        self.each(|line| line.stop(Source::Share));
        self.change_media(|media| media.sharing = false);
        self.shell.say("Your screen isn't shared any more.");
    }

    /// A new line begins with nothing. The camera is opened for it, but a browser
    /// asks for a screen only after a click.
    pub(super) fn carry_pictures(self) {
        let media = self.session.with_value(|s| s.as_ref().map(Session::media));
        let media = media.unwrap_or_default();
        if media.camera {
            self.open_camera();
        }
        if media.sharing {
            self.end_share();
            self.picture.set(Some(Trouble::ShareEnded));
        }
    }

    /// What the present line says about our own pictures.
    pub(super) fn picture_is(self, source: Source, state: Mine) {
        match (source, state) {
            (Source::Camera, Mine::Still) => self.picture.set(Some(Trouble::Still)),
            (Source::Camera, Mine::On) => {
                if self.picture.get_untracked() == Some(Trouble::Still) {
                    self.picture.set(None);
                }
            }
            (Source::Camera, Mine::Lost | Mine::Refused) => {
                self.change_media(|media| media.camera = false);
                let lost = state == Mine::Lost;
                self.picture.set(Some(if lost {
                    Trouble::Lost
                } else {
                    Trouble::Unknown
                }));
            }
            // Ended in the browser's own bar.
            (Source::Share, Mine::Lost) => self.end_share(),
            (Source::Share, Mine::Refused) => {
                self.end_share();
                self.picture.set(Some(Trouble::ShareFailed));
            }
            _ => {}
        }
    }
}
