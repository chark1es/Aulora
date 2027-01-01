//! Guests of a meeting or of a channel's call: who waits, who is there, and the links that
//! bring them. The page of a meeting shows it, and so can the screen of a call.

use std::collections::BTreeSet;

use aulora_api::{
    Id,
    access::{Addon, Permission},
    guests::{DEFAULT_USES, GuestLink, LobbyGuest},
    meetings::Meeting,
};
use aulora_client_calls::invite::{Stand, is_too_short, lifetimes, made_by, stand, uses, waiting};
use aulora_client_connections::day::{Offset, clock as show_clock, local};
use aulora_connections::{Hosted, NewLink, Services};
use aulora_feature::HostAccount as _;
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, Subscription, Window, prelude::*,
};

use crate::{
    github::clock,
    model::{Model, press},
    parts::{Age, Look, line, stack},
};

const ABOUT: &str = "Whoever has a link can ask to join without an account. Someone in the call lets \
    them in.";
const UNCHECKED: &str = "Guests type these names themselves. Nobody has checked them.";

pub struct GuestsView {
    model: Entity<Model>,
    host: Host,
    hosted: Hosted,
    uses: Field,
    label: Field,
    /// How long the next link works, by its place among the choices.
    life: usize,
    problem: Option<&'static str>,
    /// Whose names were asked for.
    met: BTreeSet<Id>,
    _follows: Subscription,
}

impl GuestsView {
    /// Nothing without the account of the tab.
    pub fn open(host: &Host, hosted: Hosted, cx: &mut App) -> Option<Entity<Self>> {
        let access = host.account(cx)?;
        let (model, host) = (Model::open(&access, cx), host.clone());
        Some(cx.new(|cx| Self::new(model, host, hosted, cx)))
    }

    fn new(model: Entity<Model>, host: Host, hosted: Hosted, cx: &mut Context<Self>) -> Self {
        let field = |name: &str, label: &'static str, cx: &mut Context<Self>| {
            Field::line(host.control_id(&format!("guests.{name}")), label, cx)
        };
        let uses = field("uses", "How many guests it lets in", cx);
        uses.set_value(DEFAULT_USES.to_string(), cx);
        let label = field("label", "Name of the link, which only members see", cx);
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.open_guests(accounts, &hosted, now)
            });
            if let Hosted::Channel { call, .. } = &hosted {
                model.drive(cx, |services, accounts, now| {
                    services.open_lobby(accounts, call, now)
                });
            }
        });
        let mut this = Self {
            _follows: cx.observe(&model, |this, _, cx| {
                this.meet(cx);
                cx.notify();
            }),
            model,
            host,
            hosted,
            uses,
            label,
            life: 0,
            problem: None,
            met: BTreeSet::new(),
        };
        this.meet(cx);
        this
    }

    /// Finds out what those are called who made the links of whoever waits, once.
    fn meet(&mut self, cx: &mut Context<Self>) {
        let (_, now) = clock(&self.model, cx);
        let read = self.model.read(cx);
        let access = read.access().clone();
        let Some(services) = read.services(cx) else {
            return;
        };
        let Some(call) = self.call(services) else {
            return;
        };
        let waits = services.guests().lobbies().pending(&call, now);
        let makers = waits.filter_map(|guest| guest.link_by.clone());
        let new: Vec<Id> = makers.filter(|id| !self.met.contains(id)).collect();
        if new.is_empty() {
            return;
        }
        self.met.extend(new.iter().cloned());
        // The accounts can be what is speaking right now.
        cx.defer(move |cx| access.meet(new, cx));
    }

    fn meeting<'a>(&self, services: &'a Services) -> Option<&'a Meeting> {
        match &self.hosted {
            Hosted::Meeting(id) => services.meetings().get(id),
            Hosted::Channel { .. } => None,
        }
    }

    fn call(&self, services: &Services) -> Option<Id> {
        match &self.hosted {
            Hosted::Meeting(_) => self.meeting(services)?.call.clone(),
            Hosted::Channel { call, .. } => Some(call.clone()),
        }
    }

    fn make(&mut self, cx: &mut Context<Self>) {
        // The last one was for somebody else, and must not be copied for this one if this fails.
        self.model.update(cx, |model, cx| {
            model.drive(cx, Services::put_link_away);
        });
        let (_, now) = clock(&self.model, cx);
        let life = self.model.read(cx).services(cx).map(|services| {
            let choices = lifetimes(self.meeting(services), now);
            choices.get(self.life).unwrap_or(&choices[0]).0
        });
        let Some(life_ms) = life else { return };
        let max_uses = match uses(&self.uses.value(cx)) {
            Ok(max_uses) => max_uses,
            Err(problem) => {
                self.problem = Some(problem);
                cx.notify();
                return;
            }
        };
        self.problem = None;
        let new = NewLink {
            hosted: self.hosted.clone(),
            label: self.label.value(cx).to_string(),
            life_ms,
            max_uses,
        };
        self.model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.make_link(accounts, new, now)
            });
        });
        cx.notify();
    }

    /// Who waits, with the answers.
    fn lobby(
        &self,
        look: &Look,
        services: &Services,
        now: i64,
        called: impl Fn(&Id) -> String,
    ) -> Option<Div> {
        let call = self.call(services)?;
        let waits: Vec<_> = services.guests().lobbies().pending(&call, now).collect();
        if waits.is_empty() {
            return None;
        }
        let count = waits.len();
        let rows = waits.into_iter().map(|guest| {
            let name = who(guest);
            let answer = |welcome: bool| {
                let guest = guest.guest.clone();
                press(&self.model, move |services, accounts, now| {
                    services.answer_guest(accounts, guest.clone(), welcome, now)
                })
            };
            let id = format!("waits.{}", guest.guest);
            // Whoever lets them in vouches for them, and may want to ask this person first.
            let link = guest.link_by.as_ref();
            let link = link.map(|by| look.note(&format!("{id}.link"), made_by(&called(by))));
            let answers = line()
                .child(look.text(&id, name.clone()).flex_1())
                .child(
                    look.button(&format!("{id}.admit"), "Let in", Kind::Other, answer(true))
                        .aria_label(format!("Let in {name}")),
                )
                .child(
                    look.button(
                        &format!("{id}.deny"),
                        "Turn away",
                        Kind::Quiet,
                        answer(false),
                    )
                    .aria_label(format!("Turn away {name}")),
                );
            stack().child(answers).children(link)
        });
        let rows: Vec<_> = rows.collect();
        Some(
            stack()
                .child(look.problem("waiting", waiting(count)))
                .children(rows)
                .child(look.note("unchecked", UNCHECKED)),
        )
    }

    fn present(&self, look: &Look, services: &Services, now: i64) -> Option<Div> {
        let call = self.call(services)?;
        let there = services.guests().lobbies().admitted(&call, now);
        let rows = there.map(|guest| {
            let (name, own) = (who(guest), guest.guest.clone());
            let remove = press(&self.model, move |services, accounts, now| {
                services.remove_guest(accounts, own.clone(), now)
            });
            let id = format!("there.{}", guest.guest);
            line().child(look.text(&id, name.clone()).flex_1()).child(
                look.button(&format!("{id}.remove"), "Remove", Kind::Other, remove)
                    .aria_label(format!("Remove {name}")),
            )
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| {
            stack()
                .child(kit::section(look.id("there"), "Guests in the call"))
                .children(rows)
        })
    }

    fn links(&self, look: &Look, services: &Services, now: i64, offset: Offset) -> Option<Div> {
        let links = services.guests().links(&self.hosted)?;
        let rows = links.get().into_iter().flatten().map(|link| {
            let stands = stand(link, now);
            let label = link.label.clone();
            let label = label.unwrap_or_else(|| "Without a name".into());
            let id = format!("link.{}", link.id);
            let own = link.id.clone();
            let revoke = press(&self.model, move |services, accounts, now| {
                services.revoke_link(accounts, own.clone(), now)
            });
            let words = format!("{label}: {}", about(link, stands, now, offset));
            line()
                .child(look.text(&id, words).flex_1())
                .when(stands.can_be_revoked(), |x| {
                    x.child(
                        look.button(&format!("{id}.revoke"), "Revoke", Kind::Quiet, revoke)
                            .aria_label(format!("Revoke the link: {label}")),
                    )
                })
        });
        let rows: Vec<_> = rows.collect();
        // Whoever doesn't answer for the guests of a call may still make a link, so a refusal
        // here is no problem.
        let age = Age::of(links);
        let old = links.get().is_some() && (age.problem.is_some() || !services.is_online());
        let age = old.then(|| {
            let words = age.words(services.is_online(), now, offset);
            look.status("links.age", words)
        });
        (!rows.is_empty()).then(|| {
            stack()
                .child(kit::section(look.id("links"), "Links for guests"))
                .children(age)
                .children(rows)
                .child(look.note(
                    "links.about",
                    "Guests who are in the call stay when their link is revoked.",
                ))
        })
    }

    /// Makes a link, and shows it once.
    fn new_link(
        &self,
        look: &Look,
        services: &Services,
        now: i64,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let guests = services.guests();
        let meeting = self.meeting(services);
        let choices = lifetimes(meeting, now);
        let life = self.life.min(choices.len() - 1);
        let short = meeting.is_some_and(|one| is_too_short(one, now, choices[life].0));
        let lives = choices.iter().enumerate().map(|(at, (_, words))| {
            let choose = cx.listener(move |this: &mut Self, _, _, cx| {
                this.life = at;
                cx.notify();
            });
            look.choice(&format!("life.{at}"), words, at == life, choose)
        });
        let lives: Vec<_> = lives.collect();
        let make = if guests.is_making() {
            look.waiting("make", "Make a link")
        } else {
            let make = cx.listener(|this: &mut Self, _, _, cx| this.make(cx));
            look.button("make", "Make a link", Kind::Other, make)
        };
        let problem = self.problem.or(guests.problem());
        let made = guests.made(&self.hosted).map(|link| {
            let own = link.clone();
            let copy = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                cx.write_to_clipboard(ClipboardItem::new_string(own.expose().to_owned()));
            };
            let away = press(&self.model, Services::put_link_away);
            stack()
                .child(look.status(
                    "made",
                    "The link works. Copy it now, because it can’t be shown again.",
                ))
                .child(look.text("made.link", link.expose().to_owned()))
                .child(
                    line()
                        .child(look.button("made.copy", "Copy the link", Kind::Main, copy))
                        .child(look.button("made.away", "I have it", Kind::Other, away)),
                )
        });
        stack()
            .child(kit::section(look.id("new"), "Invite guests"))
            .child(look.note("about", ABOUT))
            .child(look.note("life", "The link works for"))
            .child(line().children(lives))
            .when(short, |x| {
                x.child(look.status("short", "It stops working before the meeting opens."))
            })
            .child(self.uses.show(look.colors, w, cx))
            .child(self.label.show(look.colors, w, cx))
            .children(problem.map(|words| look.problem("problem", words.to_owned())))
            .child(line().child(make))
            .children(made)
    }
}

/// Who waits at one call, for what stands over every page during it. It says when that is
/// different, and nothing else.
pub struct Waiting {
    account: u64,
    call: Id,
    model: Option<Entity<Model>>,
    /// What it said last.
    said: (bool, Option<String>),
    follows: Option<Subscription>,
}

impl Waiting {
    /// It finds the account once nobody is speaking.
    pub fn new(account: u64, call: Id, cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, Self::attach);
        });
        Self {
            account,
            call,
            model: None,
            said: (false, None),
            follows: None,
        }
    }

    fn attach(&mut self, cx: &mut Context<Self>) {
        let Some(access) = aulora_feature::numbered(self.account, cx) else {
            return;
        };
        let model = Model::open(&access, cx);
        self.follows = Some(cx.observe(&model, |this, _, cx| this.look(cx)));
        let call = self.call.clone();
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.open_lobby(accounts, &call, now)
            });
        });
        self.model = Some(model);
        self.look(cx);
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let now = self.find(cx).unwrap_or_default();
        if self.said != now {
            self.said = now;
            cx.notify();
        }
    }

    fn find(&self, cx: &App) -> Option<(bool, Option<String>)> {
        let model = self.model.as_ref()?;
        let read = model.read(cx);
        let services = read.services(cx).filter(|_| are_on(read, cx))?;
        let lobbies = services.guests().lobbies();
        let count = lobbies.pending(&self.call, clock(model, cx).1).count();
        let words = (count > 0).then(|| waiting(count));
        Some((may_invite(read, cx) || lobbies.answers(&self.call), words))
    }

    /// Whether [`GuestsView`] has anything for this person.
    pub fn concerns(&self) -> bool {
        self.said.0
    }

    /// Such as "1 guest is waiting to be let in". Nothing while nobody is.
    pub fn words(&self) -> Option<&str> {
        self.said.1.as_deref()
    }
}

/// What a guest wrote about themselves.
fn who(guest: &LobbyGuest) -> String {
    match &guest.affiliation {
        Some(affiliation) => format!("{} ({affiliation})", guest.name),
        None => guest.name.clone(),
    }
}

/// Such as "2 of 5 let in, works until Today, 15:00".
fn about(link: &GuestLink, stands: Stand, now: i64, offset: Offset) -> String {
    let used = format!("{} of {} let in", link.uses, link.max_uses);
    if stands != Stand::Works {
        return format!("{}, {used}", stands.word());
    }
    let ((day, minutes), today) = (local(link.expires_at, offset), local(now, offset).0);
    format!(
        "{used}, works until {}, {}",
        day.near(today),
        show_clock(minutes)
    )
}

/// Whether the workspace lets guests in at all.
pub fn are_on(model: &Model, cx: &App) -> bool {
    let account = model.access().workspace(cx);
    let about = account.and_then(|account| account.lists.workspace());
    about.is_some_and(|about| about.addons.contains(&Addon::GuestCalls))
}

pub fn may_invite(model: &Model, cx: &App) -> bool {
    let account = model.access().workspace(cx);
    let me = account.and_then(|account| account.lists.me());
    me.is_some_and(|me| me.owner || me.permissions.has(Permission::CreateGuestLinks))
}

impl Render for GuestsView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::new(&self.host, "guests", cx);
        let read = self.model.read(cx);
        let Some(services) = read.services(cx).filter(|_| are_on(read, cx)) else {
            return stack();
        };
        let (offset, now) = clock(&self.model, cx);
        let invites = may_invite(read, cx);
        let account = read.access().workspace(cx);
        let called = |id: &Id| {
            let name = account.map_or("…", |account| account.lists.called(id));
            name.to_owned()
        };
        stack()
            .gap_4()
            .children(self.lobby(&look, services, now, called))
            .children(self.present(&look, services, now))
            .when(invites, |x| {
                x.child(self.new_link(&look, services, now, w, cx))
            })
            .children(self.links(&look, services, now, &offset))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_says_how_it_stands() {
        let mut link = GuestLink {
            id: Id::new("l1").unwrap(),
            label: None,
            created_by: Id::new("mira").unwrap(),
            created_at: 0,
            expires_at: 90 * 60_000,
            max_uses: 5,
            uses: 2,
            revoked: false,
            paused: false,
        };
        let words = |link: &GuestLink, now| about(link, stand(link, now), now, &|_| 0);
        assert_eq!(words(&link, 0), "2 of 5 let in, works until Today, 01:30");
        assert_eq!(words(&link, 91 * 60_000), "Expired, 2 of 5 let in");
        link.paused = true;
        let paused = "Paused while whoever made it can’t join, 2 of 5 let in";
        assert_eq!(words(&link, 0), paused);
        link.revoked = true;
        assert_eq!(words(&link, 0), "Revoked, 2 of 5 let in");
    }
}
