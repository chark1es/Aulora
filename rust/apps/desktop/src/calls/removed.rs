//! Whoever was put out of the call, for those who may let them in again. The call itself
//! doesn't name them.
use super::page::CallsView;
use aulora_account::Account;
use aulora_api::{
    Id,
    calls::{Call, GetRemoved, RemoveFromCall},
};
use aulora_feature::HostAccount as _;
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{AnyElement, Context, Task, div, prelude::*};

#[derive(Default)]
pub struct Removed {
    /// The call, and the change of it, that this was asked about last.
    of: Option<(Id, i64)>,
    users: Vec<Id>,
    asks: Option<Task<()>>,
}

impl CallsView {
    /// Asks again after each change of the call. Someone else can have let them in.
    pub(super) fn follow_removed(&mut self, call: &Call, cx: &mut Context<Self>) {
        let now = (call.id.clone(), call.version);
        if self.removed.of.as_ref() == Some(&now) {
            return;
        }
        let is_same = |(before, _): &(Id, i64)| *before == call.id;
        if !self.removed.of.as_ref().is_some_and(is_same) {
            self.removed.users.clear();
        }
        self.removed.of = Some(now);
        let question = GetRemoved {
            call: call.id.clone(),
        };
        self.removed.asks = Some(cx.spawn(async move |this, cx| {
            // Not in the middle of a frame.
            let asked = this.update(cx, |this, cx| {
                Some(this.host.account(cx)?.ask(&question, cx))
            });
            let Some(asked) = asked.ok().flatten() else {
                return;
            };
            // Whoever may not know it sees nothing about it.
            let users = asked.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if let Some(number) = this.account(cx).map(|account| account.number) {
                    let meet = users.clone();
                    this.people
                        .update(cx, |people, cx| people.meet(number, meet, cx));
                }
                this.removed.users = users;
                cx.notify();
            });
        }));
    }

    /// Below those who are in the call. Nothing for most calls.
    pub(super) fn put_out(&self, account: &Account, cx: &Context<Self>) -> Option<AnyElement> {
        let (call, _) = self.removed.of.as_ref()?;
        if self.removed.users.is_empty() {
            return None;
        }
        let colors = self.host.colors(cx);
        let rows = self.removed.users.iter().map(|user| {
            let who = account.lists.called(user).to_owned();
            let command = RemoveFromCall {
                call: call.clone(),
                user: user.clone(),
                removed: false,
            };
            let number = account.number;
            let id = self.id(&format!("removed.{user}"));
            let button = kit::button(colors, id, "Let back in", Kind::Quiet, true)
                .aria_label(format!("Let {who} back into the call"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.calling
                        .update(cx, |calling, cx| calling.change(number, &command, cx));
                }));
            self.group(&format!("put.{user}"), who.clone())
                .w_full()
                .child(div().truncate().child(who))
                .child(button)
        });
        let rows: Vec<_> = rows.collect();
        let title = "Removed from the call";
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(kit::section(self.id("removed"), title))
                .children(rows)
                .into_any_element(),
        )
    }
}
