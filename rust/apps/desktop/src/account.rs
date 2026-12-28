//! The screen for the account that someone has on a server: who they are there, their
//! devices, and signing out. The rest of the profile comes later.
use crate::people::{People, trouble};
use aulora_api::{Id, identity::Session};
use aulora_ui_gpui::{
    AccountRequest,
    features::{Feature, Host, Manifest, Screen},
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, Entity, FocusHandle, PromptButton, PromptLevel,
    SharedString, Subscription, Window, div, prelude::*,
};
use std::rc::Rc;

pub struct AccountFeature(pub Entity<People>);

impl Feature for AccountFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "account",
            name: "Account",
            glyph: "lock",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        route.is_home().then(|| "Account".into())
    }
    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let people = self.0.clone();
        Rc::new(AccountScreen(
            cx.new(|cx| AccountView::new(people, host, cx)),
        ))
    }
}

struct AccountScreen(Entity<AccountView>);
impl Screen for AccountScreen {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }
    fn revision(&self, _: &App) -> u64 {
        0
    }
}

struct AccountView {
    people: Entity<People>,
    host: Host,
    focus: FocusHandle,
    _follows: Subscription,
}

/// How long ago, in the largest whole unit.
fn ago(seen: i64, now: i64) -> String {
    let minutes = (now - seen).max(0) / 60_000;
    let (count, unit) = match minutes {
        0..5 => return "just now".into(),
        5..60 => (minutes, "minute"),
        60..1_440 => (minutes / 60, "hour"),
        _ => (minutes / 1_440, "day"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

fn name_of(session: &Session) -> SharedString {
    let device = &session.device;
    let name = [&device.name, &device.platform]
        .into_iter()
        .find(|it| !it.is_empty());
    name.map_or("Unknown device".into(), |name| name.clone().into())
}

impl AccountView {
    fn new(people: Entity<People>, host: Host, cx: &mut Context<Self>) -> Self {
        // The shell opens the screen, and can't be read until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| {
                if let Some(number) = this.number(cx) {
                    this.people
                        .update(cx, |people, cx| people.ask_sessions(number, cx));
                }
            });
        });
        Self {
            _follows: cx.observe(&people, |_, _, cx| cx.notify()),
            people,
            host,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// The account of the server that this tab is on, as long as it is there.
    fn number(&self, cx: &App) -> Option<u64> {
        let id = self.host.server(cx)?;
        Some(self.people.read(cx).account(&id)?.number)
    }

    fn ask_to_end(&self, session: Id, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        let answers = [
            PromptButton::cancel("Cancel"),
            PromptButton::new("End session"),
        ];
        let answer = w.prompt(
            PromptLevel::Warning,
            &format!("End the session on {name}?"),
            Some("Someone has to sign in again there. Messages that it hasn’t sent may be lost."),
            &answers,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(number) = this.number(cx) {
                        this.people
                            .update(cx, |people, cx| people.end_session(number, session, cx));
                    }
                });
            }
        })
        .detach();
    }

    fn sessions(&self, number: u64, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(name);
        let Some(account) = self.people.read(cx).accounts().account(number) else {
            return vec![];
        };
        let Some(sessions) = &account.sessions else {
            let words = "Your devices show here once the server answers.";
            return vec![kit::paragraph(id("account.waits"), words).into_any_element()];
        };
        let now = aulora_account::now();
        let now = account.server_time(now.ticks).unwrap_or(now.unix);
        let rows = sessions.iter().enumerate().map(|(at, session)| {
            let name = name_of(session);
            let seen = if session.current {
                "This device".to_owned()
            } else {
                format!("Last used {}", ago(session.seen_at, now))
            };
            let ends = account.is_ending(&session.id);
            let (session_id, named) = (session.id.clone(), name.clone());
            div()
                .flex()
                .items_center()
                .gap_3()
                .w_full()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(kit::paragraph(
                            id(&format!("account.device.{at}")),
                            name.clone(),
                        ))
                        .child(kit::note(colors, id(&format!("account.seen.{at}")), seen)),
                )
                .when(!session.current, |x| {
                    let words = format!("End session on {name}");
                    x.child(
                        kit::button(
                            colors,
                            id(&format!("account.session.{at}")),
                            "End session",
                            Kind::Other,
                            !ends,
                        )
                        .aria_label(words)
                        .when(!ends, |x| {
                            x.on_click(cx.listener(move |this, _, w, cx| {
                                this.ask_to_end(session_id.clone(), &named, w, cx)
                            }))
                        }),
                    )
                })
                .into_any_element()
        });
        rows.collect()
    }
}

impl Render for AccountView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(name);
        let page = kit::page(id("account"), "Account").track_focus(&self.focus);
        let Some(number) = self.number(cx) else {
            return page.child(kit::paragraph(
                id("account.nobody"),
                "Nobody is signed in here.",
            ));
        };
        let people = self.people.read(cx);
        let account = people.accounts().account(number);
        let me = people.me(number);
        let host = account.map(|account| account.host().to_owned());
        let name = me.map(|me| me.name.clone()).or(host.clone());
        let problem = account.and_then(|account| account.problem.clone());
        let trouble = account.and_then(trouble);
        let email = me.map(|me| me.email.clone());
        let sign_out = kit::button(
            colors,
            id("account.sign-out"),
            "Sign out",
            Kind::Other,
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| this.host.request(AccountRequest::SignOut, cx)));
        page.child(
            kit::column()
                .child(kit::title(
                    id("account.title"),
                    name.unwrap_or_else(|| "Account".into()),
                ))
                .children(email.map(|email| kit::paragraph(id("account.email"), email)))
                .children(host.map(|host| kit::note(colors, id("account.host"), host)))
                .children(
                    trouble.map(|words| kit::status(colors, id("account.link"), words, false)),
                )
                .children(
                    problem.map(|words| kit::status(colors, id("account.problem"), words, true)),
                )
                .child(kit::section(id("account.devices"), "Signed-in devices"))
                .children(self.sessions(number, cx))
                .child(sign_out),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_since_a_device_was_used_is_short() {
        const MINUTE: i64 = 60_000;
        for (minutes, words) in [
            (-3, "just now"),
            (4, "just now"),
            (5, "5 minutes ago"),
            (60, "1 hour ago"),
            (23 * 60 + 59, "23 hours ago"),
            (24 * 60, "1 day ago"),
            (40 * 24 * 60, "40 days ago"),
        ] {
            assert_eq!(ago(0, minutes * MINUTE), words);
        }
    }
}
