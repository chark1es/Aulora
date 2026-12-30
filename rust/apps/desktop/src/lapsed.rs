//! The page of an account whose session is over: with another password, after a long time, or if
//! the server doesn't know it any more. What this computer has kept stays sealed until somebody
//! signs in again, or removes it. It is also there from the yes to signing out until that is done, so
//! that nobody writes anything that goes with it.

use aulora_ui_gpui::{
    AccountRequest, Shell,
    kit::{self, Kind},
};
use gpui::{
    Context, Entity, FocusHandle, IntoElement, SharedString, Subscription, WeakEntity, Window,
    WindowId, div, prelude::*,
};

use crate::people::People;

const KEPT: &str = "What you haven’t sent is still on this computer. It is there again once you \
                    sign in, and nobody can read it until then.";

const LEAVING: &str = "Signing out… Until this is gone, don’t end Aulora or turn this computer off, or \
                       you could be signed in again.";

const LOOKS: &str = "One moment. Aulora looks whether anything would be lost.";

pub struct Lapsed {
    people: Entity<People>,
    shell: WeakEntity<Shell>,
    window: WindowId,
    /// Its ID in the shell.
    server: SharedString,
    focus: FocusHandle,
    _follows: Subscription,
}

impl Lapsed {
    pub fn new(
        people: Entity<People>,
        shell: WeakEntity<Shell>,
        window: WindowId,
        server: SharedString,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            _follows: cx.observe(&people, |_, _, cx| cx.notify()),
            people,
            shell,
            window,
            server,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Where the keyboard goes first.
    pub fn first(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn again(&mut self, cx: &mut Context<Self>) {
        let (window, server) = (self.window, self.server.clone());
        self.people.update(cx, |people, cx| {
            if let Some(number) = people.account(&server).map(|account| account.number) {
                people.sign_in_again(window, number, cx);
            }
        });
    }

    /// The app asks first, because it knows what isn't sent or saved.
    fn remove(&mut self, cx: &mut Context<Self>) {
        let _ = self
            .shell
            .update(cx, |_, cx| cx.emit(AccountRequest::SignOut));
    }
}

impl Render for Lapsed {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.shell.read_with(cx, |shell, _| shell.cover_colors());
        let colors = colors.unwrap_or(aulora_tokens::Scheme::Dark.palette());
        let people = self.people.read(cx);
        let account = people.account(&self.server);
        let is_held = account.is_some_and(|own| people.is_held(own.number));
        let leaving = account.filter(|own| own.is_leaving() || is_held);
        let leaving = leaving.map(|own| {
            let words = if own.is_leaving() { LEAVING } else { LOOKS };
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(kit::title("lapsed.title", people.name_of(own)))
                .child(kit::status(colors, "lapsed.why", words, false))
        });
        let known = account.filter(|own| !own.is_leaving() && !is_held);
        let known = known.and_then(|own| Some((people.name_of(own), own.lapse()?)));
        let title = if is_held {
            "One moment"
        } else if leaving.is_some() {
            "Signing out"
        } else {
            "Signed out"
        };
        // The next frame has something else here if it isn't so any more.
        let column = kit::column()
            .children(leaving)
            .children(known.map(|(name, why)| {
                let again = kit::button(colors, "lapsed.again", "Sign in again", Kind::Main, true)
                    .on_click(cx.listener(|this, _, _, cx| this.again(cx)));
                let words = "Remove from this computer";
                let remove = kit::button(colors, "lapsed.remove", words, Kind::Other, true)
                    .on_click(cx.listener(|this, _, _, cx| this.remove(cx)));
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(kit::title("lapsed.title", name))
                    .child(kit::status(colors, "lapsed.why", why.message(), false))
                    .child(kit::paragraph("lapsed.kept", KEPT))
                    .child(div().flex().flex_wrap().gap_2().child(again).child(remove))
            }));
        kit::page("lapsed", title)
            .track_focus(&self.focus)
            .child(column)
    }
}
