//! Live-mode send and connection states. 01g has no equivalents, so these
//! reuse its muted status line, tiny type and danger token without new chrome.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Link {
    Connecting,
    Online,
    Offline,
    Denied,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Delivery {
    Sent,
    Sending,
    Waiting,
    Failed,
}

const NO_ACCESS: &str = "You don’t have access to this channel";
const NOT_SENT: &str = "Message not sent. Use Try again on the message to resend it.";
const BUSY: &str = "Message not sent. Too many messages are waiting to send.";

impl Connection {
    pub(super) fn delivery(&self, index: usize) -> Delivery {
        let Some((_, id)) = self.keys.get(index) else {
            return Delivery::Sent;
        };
        if self.failed.contains(id) {
            Delivery::Failed
        } else if !self.pending.contains(id) {
            Delivery::Sent
        } else if self.link == Link::Online {
            Delivery::Sending
        } else {
            Delivery::Waiting
        }
    }
}

impl Shell {
    pub(in crate::chat) fn live_denied(&self) -> bool {
        self.live.as_ref().is_some_and(|l| l.link == Link::Denied)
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
        if live.link == Link::Denied {
            return self.announce(NO_ACCESS, cx);
        }
        if body.chars().count() > aulora_sync::MAX_BODY {
            return self.announce("Message is too long. Keep it to 4,000 characters.", cx);
        }
        let Some(id) = live.client.submit(body.clone()) else {
            return self.announce(BUSY, cx);
        };
        let author = live.client.author.clone();
        field.update(cx, |f, cx| f.restore("".into(), cx));
        // Show the message at once, even before the worker has a session.
        self.insert_live(
            aulora_sync::Row {
                seq: 0,
                author,
                id,
                body,
            },
            cx,
        );
    }

    pub(super) fn fail_live(&mut self, id: &str, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        live.pending.remove(id);
        if let Some(index) = live.index(id) {
            live.failed.insert(id.into());
            self.relabel(index);
        }
        self.announce(NOT_SENT, cx);
    }

    pub(super) fn retry(&mut self, id: &str, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let Some(index) = live.index(id) else {
            return;
        };
        // A rejected ID is final, so resend the same text as a new operation.
        let Some(next) = live.client.submit(self.messages[index].body.to_string()) else {
            return self.announce(BUSY, cx);
        };
        live.failed.remove(id);
        live.pending.insert(next.clone());
        live.keys[index].1 = next;
        self.relabel(index);
        // The button leaves with the failed state, so keep focus on its message.
        w.focus(&self.views.timelines[&tab].rows[index].focus, cx);
        cx.notify();
    }

    pub(super) fn set_link(&mut self, link: Link, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let before = std::mem::replace(&mut live.link, link);
        if before == link || before == Link::Denied {
            live.link = before;
            return;
        }
        let waiting: Vec<_> = live
            .pending
            .iter()
            .filter_map(|id| live.index(id))
            .collect();
        for index in waiting {
            self.relabel(index);
        }
        match (before, link) {
            (_, Link::Denied) => self.announce(NO_ACCESS, cx),
            (Link::Online, Link::Offline) => self.announce(
                "Connection lost. Messages will send when you reconnect.",
                cx,
            ),
            (Link::Offline, Link::Online) => self.announce("Back online", cx),
            _ => cx.notify(),
        }
    }

    pub(super) fn pending_rows(&self) -> Vec<aulora_sync::Row> {
        let live = self.live.as_ref().unwrap();
        live.keys
            .iter()
            .zip(&self.messages)
            .filter(|((_, id), _)| live.pending.contains(id))
            .map(|((author, id), msg)| aulora_sync::Row {
                seq: 0,
                author: author.clone(),
                id: id.clone(),
                body: msg.body.to_string(),
            })
            .collect()
    }

    /// Names carry the send state so list navigation reads it with the text.
    pub(super) fn relabel(&mut self, index: usize) {
        let live = self.live.as_ref().unwrap();
        let msg = &self.messages[index];
        let state = match live.delivery(index) {
            Delivery::Sent => "",
            Delivery::Sending => ", sending",
            Delivery::Waiting => ", waiting to send",
            Delivery::Failed => ", not sent",
        };
        let label: SharedString = format!("{}{state}. {}", PEOPLE[msg.author].1, msg.body).into();
        for view in self.views.timelines.values_mut() {
            view.rows[index].label = label.clone();
        }
    }

    /// Shown beside the author name, where 01g keeps per-message metadata.
    pub(in crate::chat) fn live_status(&self, tab: Tab, msg: &Message) -> Option<Div> {
        let live = self.live.as_ref()?;
        let index = msg.id.checked_sub(2000)?;
        let muted = |text| Some(tiny(text).text_color(c(t::TEXT_MUTED)));
        match live.delivery(index) {
            Delivery::Sent => None,
            Delivery::Sending => muted("Sending…"),
            Delivery::Waiting => muted("Waiting to send"),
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
        let link = self.live.as_ref()?.link;
        let text = match link {
            Link::Online => "",
            Link::Connecting => "Connecting…",
            Link::Offline => "Offline. Trying to reconnect…",
            Link::Denied => NO_ACCESS,
        };
        Some(
            row()
                .h(s(8))
                .px_6()
                .flex_none()
                .gap_2()
                .text_color(c(t::TEXT_MUTED))
                .when(link == Link::Denied, |x| x.child(icon("lock")))
                .child(tiny(text)),
        )
    }
}
