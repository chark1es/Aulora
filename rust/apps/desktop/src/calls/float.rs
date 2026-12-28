//! What can't wait for someone to open the calls: whoever rings, that nobody hears them because a
//! notice isn't on the screen, and that nobody sees them because the connection is poor. It takes
//! no focus, and is said once.
use super::{Calling, Ring, home, route_to};
use crate::people::{People, id_of};
use aulora_calls::words;
use aulora_media::{control::JoinTarget, engine::Command};
use aulora_ui_gpui::{
    Shell,
    kit::{self, Kind},
};
use aulora_workspace::{Link, Route};
use gpui::{
    AnyElement, Context, Entity, SharedString, Subscription, WeakEntity, Window, div, prelude::*,
};

/// One for each window.
pub struct Float {
    people: Entity<People>,
    calling: Entity<Calling>,
    shell: WeakEntity<Shell>,
    _follows: Subscription,
}

impl Float {
    pub fn new(
        people: Entity<People>,
        calling: Entity<Calling>,
        shell: WeakEntity<Shell>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            _follows: cx.observe(&calling, |_, _, cx| cx.notify()),
            people,
            calling,
            shell,
        }
    }

    /// Brings up a page of the calls of this account.
    fn open(&self, number: u64, route: Option<Route>, w: &mut Window, cx: &mut Context<Self>) {
        let account = self.people.read(cx).accounts().account(number);
        let server = account.and_then(id_of);
        let link = server
            .zip(route)
            .and_then(|(server, route)| Link::new(&server, route, None).ok());
        if let Some(link) = link {
            let _ = self.shell.update(cx, |shell, cx| {
                // It says itself why it can't.
                let _ = shell.follow_link(&link, w, cx);
            });
        }
    }

    fn answer(&self, ring: &Ring, w: &mut Window, cx: &mut Context<Self>) {
        let target = JoinTarget::Call(ring.call.as_str().into());
        let joined = self
            .calling
            .update(cx, |calling, cx| calling.join(ring.number, target, cx));
        // The page of the call says what became of it, or why this app can't join.
        let route = match joined {
            Ok(()) => home(),
            Err(_) => ring.channel.as_ref().and_then(route_to).or_else(home),
        };
        self.open(ring.number, route, w, cx);
    }

    fn card(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let colors = self.shell.upgrade()?.read(cx).cover_colors();
        let card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .mb_2()
            .occlude()
            .rounded(kit::space(2))
            .bg(kit::color(colors.surface_2))
            .border_1()
            .border_color(kit::color(colors.control))
            .text_color(kit::color(colors.text));
        Some(card)
    }

    fn ring(&self, ring: &Ring, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = self.shell.upgrade()?.read(cx).cover_colors();
        let id = |name: &str| SharedString::from(format!("ring.{name}.{}", ring.call));
        let busy = self.calling.read(cx).is_busy();
        let answer = if busy { "Leave and answer" } else { "Answer" };
        let (answered, declined) = (ring.clone(), ring.clone());
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                kit::button(colors, id("answer"), answer, Kind::Main, true)
                    .on_click(cx.listener(move |this, _, w, cx| this.answer(&answered, w, cx))),
            )
            .child(
                kit::button(colors, id("decline"), "Decline", Kind::Other, true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.calling
                            .update(cx, |calling, cx| calling.decline(&declined, cx));
                    }),
                ),
            );
        let card = self
            .card(cx)?
            .child(kit::status(colors, id("words"), ring.words.clone(), true))
            .children(busy.then(|| kit::note(colors, id("switch"), words::SWITCH)))
            .child(buttons);
        Some(card.into_any_element())
    }

    /// A meeting is open for them, and they are in another call.
    fn asks(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = self.shell.upgrade()?.read(cx).cover_colors();
        let asks = self.calling.read(cx).asks.as_ref()?;
        let (number, title) = (asks.number, asks.title.clone());
        let yes = kit::button(colors, "asks.yes", "Leave and join", Kind::Main, true).on_click(
            cx.listener(move |this, _, w, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.answer(true, cx));
                this.open(number, home(), w, cx);
            }),
        );
        let no = kit::button(colors, "asks.no", "Stay here", Kind::Other, true).on_click(
            cx.listener(|this, _, _, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.answer(false, cx));
            }),
        );
        let words = format!("{title}: you can join now. {}", words::SWITCH);
        let card = self
            .card(cx)?
            .child(kit::status(colors, "asks.words", words, true))
            .child(div().flex().flex_wrap().gap_2().child(yes).child(no));
        Some(card.into_any_element())
    }

    /// Guests wait at the door of the call, and its page isn't in front, which says it too.
    fn guests(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let colors = shell.cover_colors();
        let calling = self.calling.read(cx);
        let words = calling.guests_wait(cx)?;
        let (number, _) = calling.now.as_ref()?;
        let number = *number;
        let calls = home()?;
        let mut seen = shell.in_front(w, cx).into_iter();
        if seen.any(|seen| seen.route.feature() == calls.feature()) {
            return None;
        }
        let show = kit::button(colors, "guests.show", "Show the call", Kind::Main, true)
            .aria_label("Show the call, where guests are waiting")
            .on_click(cx.listener(move |this, _, w, cx| this.open(number, home(), w, cx)));
        let card = self
            .card(cx)?
            .child(kit::status(colors, "guests.words", words, true))
            .child(div().flex().child(show));
        Some(card.into_any_element())
    }

    /// Their camera is smaller or off, and the page of the call isn't in front, which says it too.
    fn reduced(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let colors = shell.cover_colors();
        let words = self.calling.read(cx).reduced()?;
        let calls = home()?;
        let mut seen = shell.in_front(w, cx).into_iter();
        if seen.any(|seen| seen.route.feature() == calls.feature()) {
            return None;
        }
        let undo = kit::button(colors, "reduced.undo", "Undo", Kind::Main, true).on_click(
            cx.listener(|this, _, _, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.tell(Command::UndoReduction, cx));
            }),
        );
        let read = kit::button(colors, "reduced.read", "Dismiss", Kind::Other, true).on_click(
            cx.listener(|this, _, _, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.accept_reduction(cx));
            }),
        );
        let card = self
            .card(cx)?
            .child(kit::status(colors, "reduced.words", words, true))
            .child(div().flex().flex_wrap().gap_2().child(undo).child(read));
        Some(card.into_any_element())
    }

    fn unheard(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = self.shell.upgrade()?.read(cx).cover_colors();
        let calling = self.calling.read(cx);
        calling.unheard()?;
        let (number, _) = calling.now.as_ref()?;
        let number = *number;
        let said = "This call is being transcribed, and nobody hears you before you’ve seen what \
            that means.";
        let show = kit::button(colors, "unheard.show", "Show the call", Kind::Main, true)
            .on_click(cx.listener(move |this, _, w, cx| this.open(number, home(), w, cx)));
        let card = self
            .card(cx)?
            .child(kit::status(colors, "unheard.words", said, true))
            .child(div().flex().child(show));
        Some(card.into_any_element())
    }
}

impl Render for Float {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rings = self.calling.read(cx).rings().to_vec();
        div()
            .flex()
            .flex_col()
            .children(rings.iter().filter_map(|ring| self.ring(ring, cx)))
            .children(self.asks(cx))
            .children(self.unheard(cx))
            .children(self.reduced(w, cx))
            .children(self.guests(w, cx))
    }
}
