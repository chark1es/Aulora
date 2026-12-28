//! Who is there, in the list: beside each conversation the other one's picture with a mark, and
//! below a voice channel everybody who is in its call.
use super::WorkspaceView;
use aulora_account::{Account, GroupKind};
use aulora_api::{
    Id,
    access::{Channel, ChannelKind},
    calls::Call,
    people::Status,
};
use aulora_desktop_people::Model as Known;
use aulora_feature::Access;
use aulora_people::words;
use aulora_tokens::Palette;
use aulora_ui_gpui::{features::Host, kit, profile::Presence};
use gpui::{
    AnyElement, App, Context, Div, Entity, EntityId, Role, Stateful, Subscription, div, prelude::*,
};

/// Whoever is further down in the list keeps the picture that the app makes by itself, and has
/// no mark. Everybody else is asked about.
const MOST: usize = 100;

/// The people of this account.
pub(super) struct There {
    known: Entity<Known>,
    /// The tab, for whoever counts whom it shows.
    view: EntityId,
    _follows: Subscription,
}

impl There {
    pub fn new(access: &Access, cx: &mut Context<WorkspaceView>) -> Self {
        let known = Known::of(access, cx);
        Self {
            _follows: cx.observe(&known, |_, _, cx| cx.notify()),
            known,
            view: cx.entity_id(),
        }
    }
}

/// The other one in a conversation of two.
fn other<'a>(account: &Account, channel: &'a Channel) -> Option<&'a Id> {
    let mut people = channel.people.iter();
    let other = people.find(|person| **person != account.kept.user);
    other.filter(|_| channel.kind == ChannelKind::Dm)
}

impl WorkspaceView {
    /// Says whom the list shows, so that they get their pictures and marks.
    pub(super) fn look(&self, cx: &mut Context<Self>) {
        let Some((there, account)) = self.there.as_ref().zip(self.account(cx)) else {
            return;
        };
        let mut users = vec![];
        for (group, open) in self.groups(account, cx) {
            if !open || group.kind == GroupKind::Hidden {
                continue;
            }
            let own = group.channels.iter();
            let own = own.filter_map(|entry| account.lists.channel(&entry.id));
            users.extend(own.filter_map(|channel| other(account, channel)).cloned());
        }
        users.truncate(MOST);
        let calls = self.people.read(cx).calls().of(account.number);
        let voice = calls.into_iter().flat_map(|calls| calls.live());
        let voice = voice.filter(|call| {
            let channel = call.channel.as_ref();
            let channel = channel.and_then(|channel| account.lists.channel(channel));
            channel.is_some_and(|channel| channel.kind == ChannelKind::Voice)
        });
        let voice = voice.flat_map(|call| &call.participants);
        let members = voice.filter(|one| one.guest.is_none());
        users.extend(members.map(|one| one.user.clone()));
        users.sort();
        users.dedup();
        let (view, known) = (there.view, there.known.clone());
        let tab = cx.weak_entity();
        // The people can be what is speaking right now.
        cx.defer(move |cx| {
            // Otherwise a closed tab would count for ever.
            if tab.upgrade().is_some() {
                known.update(cx, |known, cx| known.look(view, users, cx));
            }
        });
    }

    pub(super) fn look_away(&mut self, cx: &mut App) {
        if let Some(There { known, view, .. }) = self.there.take() {
            known.update(cx, |known, cx| known.look_away(view, cx));
        }
    }
}

/// What stands before a row, and what it says in words.
pub(super) fn lead(
    there: Option<&There>,
    account: &Account,
    channel: Option<&Channel>,
    title: &str,
    colors: &'static Palette,
    cx: &App,
) -> (AnyElement, Option<String>) {
    let sign = |name: &str| kit::sign(colors, name, 4).into_any_element();
    let Some(channel) = channel else {
        return (sign("hash"), None);
    };
    match channel.kind {
        ChannelKind::Dm => {
            let known = there.zip(other(account, channel));
            let known = known.map(|(there, user)| (there.known.read(cx), user));
            let Some((known, user)) = known else {
                return (kit::face(colors, title, 6).into_any_element(), None);
            };
            let face = known.face(user, 6);
            let status = known.people().and_then(|people| people.presence(user));
            let Some(status) = status.map(|presence| presence.status) else {
                // Without a connection nobody knows it.
                return (face, None);
            };
            let mark = match status {
                Status::Online => Presence::Online,
                Status::Idle => Presence::Away,
                Status::Dnd => Presence::DoNotDisturb,
                Status::Offline => Presence::Offline,
            };
            let face = kit::presence(colors, face, 6, mark);
            (
                face.into_any_element(),
                Some(words::status(status).to_owned()),
            )
        }
        ChannelKind::GroupDm => (kit::face(colors, title, 6).into_any_element(), None),
        ChannelKind::Voice => (sign("headphones"), None),
        _ if channel.private => (sign("lock"), None),
        _ => (sign("hash"), None),
    }
}

/// How a call in a channel is read out.
pub(super) fn spoken(call: &Call) -> String {
    match call.participants.len() {
        0 => "call".to_owned(),
        1 => "1 person in the call".to_owned(),
        many => format!("{many} people in the call"),
    }
}

/// Everybody who is in the call of a voice channel.
pub(super) fn inside(
    there: Option<&There>,
    account: &Account,
    call: &Call,
    host: &Host,
    cx: &App,
) -> Stateful<Div> {
    let colors = host.colors(cx);
    let known = there.map(|there| there.known.read(cx));
    let each = call.participants.iter().map(|one| {
        let (name, face) = match &one.guest {
            Some(name) => (
                format!("{name} (guest)"),
                kit::face(colors, name, 5).into_any_element(),
            ),
            None => {
                let person = known.and_then(|known| known.people()?.person(&one.user));
                let name = match person {
                    Some(person) if one.user != account.kept.user => aulora_people::name(person),
                    _ => account.lists.called(&one.user),
                };
                let face = match known {
                    Some(known) => known.face(&one.user, 5),
                    None => kit::face(colors, name, 5).into_any_element(),
                };
                (name.to_owned(), face)
            }
        };
        let muted = one.media.muted || one.silenced;
        let spoken = if muted {
            format!("{name}, microphone off")
        } else {
            name.clone()
        };
        let id = host.control_id(&format!("workspace.{}.{}", call.id, one.identity));
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::ListItem)
            .aria_label(spoken)
            .flex()
            .items_center()
            .gap_2()
            .h(kit::space(7))
            .child(face)
            .child(kit::muted(colors, name).flex_1().min_w_0().truncate())
            .when(muted, |x| x.child(kit::sign(colors, "mic-off", 3)))
    });
    let id = host.control_id(&format!("workspace.{}.people", call.id));
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::List)
        .aria_label("In the call")
        .flex()
        .flex_col()
        .flex_none()
        .pl_8()
        .pr_2()
        .children(each)
}
