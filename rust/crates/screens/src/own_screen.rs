//! Sharing one's own screen in a call, as far as both phones do the same: the button, the
//! system's question, and what others and the person themselves are told. The engine records the
//! screen, through what the app has built, and stops when the call ends, whichever way that
//! happens.
//!
//! It goes on behind other apps, because showing those is what it is for. That is the opposite of
//! the camera, so [`Call::line`](crate::calling::Call::line) says it on every screen of the app
//! for as long as it lasts.
//!
//! [`sharing`](crate::sharing) is something else: what another app hands to this one.

use aulora_account::{Do, Now};
use aulora_calls::words;
use aulora_media::{
    engine::{CallView, Command, Phase},
    share::{ShareError, SourceId},
};

use crate::{
    Client,
    calling::{Act, Place},
    chat::Hint,
};

#[derive(Default)]
pub(crate) struct OwnScreen {
    /// This app has a button for it.
    is_there: bool,
    /// Why this phone can't do it all the same.
    why_not: Option<&'static str>,
    /// They want to share, and the system asks them.
    wants: Option<Wish>,
}

/// What a yes of the system is for.
struct Wish {
    place: Place,
    /// Whoever shared when it was asked.
    sharer: Option<String>,
}

impl OwnScreen {
    /// Whether it is shared now. Nothing if there is no button for it, because the server doesn't
    /// let this person share.
    pub fn describe(&self, view: &CallView) -> Option<bool> {
        (self.is_there && may_share(view)).then_some(view.media.sharing)
    }

    /// Nobody waits for an answer any more.
    pub fn forget(&mut self) {
        self.wants = None;
    }

    /// They are in this call now.
    pub fn moved(&mut self, now: &Place) {
        self.wants.take_if(|wish| !wish.place.is_still(now));
    }
}

fn may_share(view: &CallView) -> bool {
    let own = view.participants.iter().find(|one| one.is_self);
    own.and_then(|own| own.row.rights)
        .is_some_and(|rights| rights.share)
}

/// Whoever shares a screen now, by their account.
fn sharer(view: &CallView) -> Option<String> {
    let sharer = view.call.as_ref()?.sharer.as_ref()?;
    Some(sharer.0.to_string())
}

pub(crate) fn button(is_on: bool) -> (Act, &'static str) {
    let words = if is_on {
        "Stop sharing"
    } else {
        "Share screen"
    };
    (Act::Share(!is_on), words)
}

impl Client {
    /// This app has a button for sharing the screen of the phone. `why_not` is a sentence for
    /// phones that can't, and a press on the button says it. Without this there is no button.
    pub fn with_share(&mut self, why_not: Option<&'static str>) {
        let own = &mut self.calling.screen;
        (own.is_there, own.why_not) = (true, why_not);
    }

    pub(crate) fn share_screen(&mut self, account: u64, on: bool) {
        self.calling.screen.forget();
        if !on {
            self.order(account, Command::StopSharing);
            return;
        }
        let view = self.calling.calls.as_ref().and_then(|calls| calls.view());
        let Some((_, view)) = view.filter(|_| self.is_in_call()) else {
            return;
        };
        let Some(place) = self.calling.place() else {
            return;
        };
        if let Some(why) = self.calling.screen.why_not {
            self.tell(why);
            return;
        }
        let sharer = sharer(&view);
        self.calling.screen.wants = Some(Wish { place, sharer });
        self.hints.push(Hint::Screen);
    }

    /// The system's answer to [`Hint::Screen`]. It also counts while another app is in front,
    /// because someone may have chosen that one. A no says nothing: they have just said it
    /// themselves.
    ///
    /// Only with `true` the app may record the screen. Otherwise nobody wants it any more, and it
    /// gives back what the system has allowed: the call can have ended, they can be in another one
    /// by now, or somebody else shares.
    pub fn screen(&mut self, allowed: bool, now: Now) -> (Vec<Do>, bool) {
        self.follow_place();
        let wanted = self.calling.screen.wants.take().filter(|_| allowed);
        let view = self.calling.calls.as_ref().and_then(|calls| calls.view());
        let view = view.filter(|(_, view)| self.is_in_call() && may_share(view));
        let mut counts = false;
        if let Some(wish) = wanted
            && let Some((_, view)) = view
        {
            let present = sharer(&view);
            let is_there = matches!(view.phase, Phase::Connected | Phase::Resuming);
            // Whoever shared already is replaced, as on a desktop. Somebody who began while the
            // question stood there would be cut off without anyone wanting that.
            if present.is_some() && present != wish.sharer {
                self.tell(words::share(&ShareError::Replaced));
            } else if !is_there {
                let why = ShareError::Failed("no connection".into());
                self.tell(words::share(&why));
            } else {
                let share = Command::Share(SourceId::SystemPicker);
                counts = self.order_in(&wish.place, share);
            }
        }
        (self.calls_work(now), counts)
    }
}
