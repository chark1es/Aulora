//! Live-mode send and connection states. 01g has no equivalents, so these
//! reuse its muted status line, tiny type and danger token without new chrome.
use super::*;
use aulora_sync::PURGE_FAILED;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Link {
    Connecting,
    Online,
    Offline,
    Denied,
    PurgeFailed,
    SignInRequired,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Delivery {
    Sent,
    Sending,
    Stalled,
    Waiting,
    Failed,
    Checking,
}

impl Link {
    fn denied(self) -> bool {
        matches!(self, Self::Denied | Self::PurgeFailed)
    }
}

pub(super) const STORAGE_STALLED: &str =
    "Can’t save on this device. Queued messages will send when storage recovers.";
pub(super) const STORAGE_BLOCKED: &str =
    "Still can’t save on this device. Check storage; queued messages will send after.";
pub(super) const STORAGE_RECOVERED: &str = "Storage recovered. Sending queued messages.";
pub(super) const RETRYING_SAVE: &str = "Couldn’t confirm storage. Retrying save…";
const SIGN_IN: &str = "Sign in again to send queued messages";
const NO_ACCESS: &str = "You don’t have access to this channel";
const NOT_SENT: &str = "Message not sent. Use Try again on the message to resend it.";
const BUSY: &str = "Couldn’t save message. Check storage or clear pending messages.";

pub(super) enum Saving {
    Draft(Entity<input::TextInput>),
    Retry,
}

impl Connection {
    fn stall_message(&self) -> &'static str {
        if self.blocked {
            STORAGE_BLOCKED
        } else {
            STORAGE_STALLED
        }
    }

    pub(super) fn delivery(&self, index: usize) -> Delivery {
        let Some((author, id)) = self.keys.get(index) else {
            return Delivery::Sent;
        };
        if *author != self.client.author {
            return Delivery::Sent;
        }
        match self.draft(id, index) {
            None => Delivery::Sent,
            Some(State::Failed) => Delivery::Failed,
            Some(State::Queued | State::Checking) if self.stalled => Delivery::Stalled,
            Some(State::Checking) => Delivery::Checking,
            Some(State::Queued) if self.link == Link::Online => Delivery::Sending,
            Some(State::Queued) => Delivery::Waiting,
        }
    }
}

impl Shell {
    pub(crate) fn live_denied(&self) -> bool {
        self.live.as_ref().is_some_and(|l| l.link.denied())
    }

    pub(in crate::chat) fn send_design(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let field = self.editor(tab).clone();
        let input = field.read(cx);
        if input.marked_range.is_some() || input.content.trim().is_empty() {
            return;
        }
        let body = input.content.to_string();
        let Some(live) = self.live.as_ref() else {
            return;
        };
        if live.link.denied() {
            return self.announce(NO_ACCESS, cx);
        }
        if body.chars().count() > aulora_sync::MAX_BODY {
            return self.announce("Message is too long. Keep it to 4,000 characters.", cx);
        }
        if live.saving.is_some() {
            return;
        }
        if live.client.submit(body).is_none() {
            return self.announce(BUSY, cx);
        }
        self.live.as_mut().unwrap().saving = Some(Saving::Draft(field));
        cx.notify();
    }

    pub(super) fn save_failed(&mut self, cx: &mut Context<Self>) {
        if self.live.as_mut().unwrap().saving.take().is_some() {
            self.announce(BUSY, cx);
        }
    }

    pub(super) fn saved(
        &mut self,
        row: aulora_sync::Row,
        old: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let live = self.live.as_mut().unwrap();
        live.uncertain = false;
        if self.feedback.announcement == RETRYING_SAVE {
            self.feedback.announcement = "";
        }
        match (live.saving.take(), old) {
            (Some(Saving::Draft(field)), None) => {
                field.update(cx, |f, cx| {
                    if f.content.as_ref() == row.body {
                        f.restore("".into(), cx);
                    }
                });
                self.insert_live(row, cx);
            }
            (Some(Saving::Retry), Some(id)) => {
                self.move_retry(&id, row.id);
            }
            _ => return,
        }
        cx.notify();
    }

    // The journal appends a manual retry. Move the existing focus handle
    // with it, retaining the stable UI IDs of every intervening message.
    fn move_retry(&mut self, old: &str, id: String) {
        let live = self.live.as_mut().unwrap();
        let Some((index, _)) = live.pending.remove(old) else {
            return;
        };
        let tail = live.keys.len() - 1;
        for (position, _) in live.pending.values_mut() {
            if *position > index {
                *position -= 1;
            }
        }
        live.pending.insert(id.clone(), (tail, State::Queued));
        live.keys[index].1 = id;
        live.keys[index..].rotate_left(1);
        self.messages[index..].rotate_left(1);
        for view in self.views.timelines.values_mut() {
            view.rows[index..].rotate_left(1);
            view.list.splice(index..index + 1, 0);
            view.list
                .splice_focusable(tail..tail, [Some(view.rows[tail].focus.clone())]);
        }
        self.relabel(tail);
    }

    pub(super) fn status_live(&mut self, id: &str, state: Option<State>, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let Some(&(index, _)) = live.pending.get(id) else {
            return;
        };
        if let Some(value) = state {
            live.pending.insert(id.into(), (index, value));
        } else {
            live.pending.remove(id);
        }
        self.relabel(index);
        if state == Some(State::Failed) {
            self.announce(NOT_SENT, cx);
        }
        cx.notify();
    }

    pub(super) fn retry(&mut self, id: &str, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let Some(&(index, state)) = live.pending.get(id) else {
            return;
        };
        if live.saving.is_some() {
            return;
        }
        if live
            .client
            .retry(self.messages[index].body.to_string(), id, state)
            .is_none()
        {
            return self.announce(BUSY, cx);
        }
        live.saving = Some(Saving::Retry);
        // The button leaves with the failed state, so keep focus on its message.
        w.focus(&self.views.timelines[&tab].rows[index].focus, cx);
        cx.notify();
    }

    pub(super) fn set_link(&mut self, link: Link, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let before = std::mem::replace(&mut live.link, link);
        if before == link || before.denied() {
            live.link = before;
            return;
        }
        live.stalled = false;
        live.blocked = false;
        live.stall_epoch += 1;
        let waiting: Vec<_> = live.pending.values().map(|&(index, _)| index).collect();
        for index in waiting {
            self.relabel(index);
        }
        match (before, link) {
            (_, Link::SignInRequired) => self.announce(SIGN_IN, cx),
            (_, Link::PurgeFailed) => self.announce(PURGE_FAILED, cx),
            (_, Link::Denied) => self.announce(NO_ACCESS, cx),
            (Link::Online, Link::Offline) => self.announce(
                "Connection lost. Messages will send when you reconnect.",
                cx,
            ),
            (Link::Offline, Link::Online) => self.announce("Back online", cx),
            _ => cx.notify(),
        }
    }

    pub(super) fn pending_rows(&self) -> Vec<(aulora_sync::Row, State)> {
        let live = self.live.as_ref().unwrap();
        live.keys
            .iter()
            .zip(&self.messages)
            .enumerate()
            .filter_map(|(index, ((author, id), msg))| {
                Some((
                    aulora_sync::Row {
                        seq: 0,
                        author: author.clone(),
                        id: id.clone(),
                        body: msg.body.to_string(),
                    },
                    live.draft(id, index)?,
                ))
            })
            .collect()
    }

    /// Names carry the send state so list navigation reads it with the text.
    pub(super) fn relabel(&mut self, index: usize) {
        let live = self.live.as_ref().unwrap();
        let msg = &self.messages[index];
        let state = match live.delivery(index) {
            Delivery::Sent => "",
            Delivery::Stalled => ", waiting for storage",
            Delivery::Sending => ", sending",
            Delivery::Waiting => ", waiting to send",
            Delivery::Checking => ", couldn’t confirm, checking history",
            Delivery::Failed => ", not sent",
        };
        let label: SharedString = format!("{}{state}. {}", PEOPLE[msg.author].1, msg.body).into();
        for view in self.views.timelines.values_mut() {
            view.rows[index].label = label.clone();
        }
    }

    /// Shown beside the author name, where 01g keeps per-message metadata.
    pub(in crate::chat) fn live_status(&self, tab: Tab, index: usize) -> Option<Div> {
        let live = self.live.as_ref()?;
        let muted = |text| Some(tiny(text).text_color(c(t::TEXT_MUTED)));
        match live.delivery(index) {
            Delivery::Sent => None,
            Delivery::Stalled => muted("Waiting for storage…"),
            Delivery::Sending => muted("Sending…"),
            Delivery::Waiting => muted("Waiting to send"),
            Delivery::Checking => muted("Couldn’t confirm · Checking history…"),
            Delivery::Failed => Some(
                row()
                    .gap_2()
                    .child(tiny("Not sent").text_color(c(t::DANGER)))
                    .child(self.retry_button(tab, index)),
            ),
        }
    }

    fn retry_button(&self, tab: Tab, index: usize) -> Control {
        let view = &self.views.timelines[&tab];
        let shell = view.shell.clone();
        let id = self.live.as_ref().unwrap().keys[index].1.clone();
        control("retry", "Try again")
            .stable(format!("{}.Try again", view.rows[index].base))
            // 24 px target inside the 20 px name line (WCAG 2.5.8).
            .h(s(6))
            .my(-px(2.))
            .px_1()
            .text_color(c(t::ACCENT_TEXT))
            .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
            .child(tiny("Try again").font_weight(weight(Weight::Semibold)))
            .on_click(move |_, w, cx| {
                let _ = shell.update(cx, |shell, cx| shell.retry(&id, tab, w, cx));
            })
    }

    /// Takes the fixture typing line's place: live mode has no typing signal.
    pub(in crate::chat) fn link_status(&self) -> Option<Div> {
        let live = self.live.as_ref()?;
        let link = live.link;
        let text = match link {
            Link::PurgeFailed => PURGE_FAILED,
            Link::Online if live.stalled => live.stall_message(),
            _ if live.saving.is_some() && live.uncertain => RETRYING_SAVE,
            _ if live.saving.is_some() => "Saving…",
            Link::Online => "",
            Link::Connecting => "Connecting…",
            Link::Offline => "Offline. Trying to reconnect…",
            Link::Denied => NO_ACCESS,
            Link::SignInRequired => SIGN_IN,
        };
        Some(
            row()
                .h(s(8))
                .px_6()
                .flex_none()
                .gap_2()
                .text_color(c(t::TEXT_MUTED))
                .when(text == STORAGE_BLOCKED, |x| x.text_color(c(t::DANGER)))
                .when(link.denied(), |x| x.child(icon("lock")))
                .child(tiny(text)),
        )
    }
}
