//! Before someone joins the call of a voice channel: who is in it, and how they come in. So
//! nobody stands in front of others because of one tap in a list.

use aulora_account::Account;
use aulora_api::{
    Id,
    access::{ChannelKind, Permission},
    calls::Call,
};
use aulora_calls::{Service, words};

use crate::{
    Client,
    calling::{Act, doing},
    chat::GONE,
    rows::List,
    tuning, unread,
    view::{Action, Button, Face, Shape, View},
};

const NOT_ALLOWED: &str = "You’re not allowed to join calls here.";

/// What the button beside the title of a conversation does. Whoever calls one person or a group
/// means it. On a server without calls, the same button says why.
pub(crate) fn way_in(kind: ChannelKind, service: Service, channel: &Id) -> Act {
    if kind.is_direct() || matches!(service, Service::Off(_)) {
        Act::Join(channel.clone())
    } else {
        Act::Look(channel.clone())
    }
}

/// Says that a call is being transcribed, if it is.
pub(crate) fn transcribed(call: Option<&Call>, list: &mut List<'_>) {
    if call.is_some_and(|call| call.transcript.is_some()) {
        // No phone sends a voice to the transcriber: see `aulora_media::phone`.
        let words = format!("{} {}", words::TRANSCRIBED, words::NEVER_WRITTEN);
        list.row("transcribed", "", words);
    }
}

/// Everyone in the call, in the order in which they came.
fn seats(account: &Account, call: &Call, face: impl Fn(&Id) -> Option<Face>, list: &mut List<'_>) {
    list.heading(format!(
        "In the call, {}",
        words::people_in(call.participants.len())
    ));
    for row in &call.participants {
        let called = account.lists.called(&row.user);
        let name = row.guest.as_deref().unwrap_or(called);
        let does = doing([
            call.sharer.as_ref() == Some(&row.user),
            row.media.camera,
            row.silenced,
            row.media.muted,
            row.media.deafened,
        ]);
        // They typed that name themselves, and nobody knows them here.
        let guest = row.guest.as_ref().map(|_| "guest");
        let detail = guest.into_iter().chain(Some(&*does));
        let detail: Vec<&str> = detail.filter(|words| !words.is_empty()).collect();
        let seat = list.row(&format!("seat {}", row.identity), name, detail.join(", "));
        let known = row.guest.is_none().then(|| face(&row.user)).flatten();
        seat.face = Some(known.unwrap_or_else(|| Face::new(&row.user, name)));
    }
}

impl Client {
    /// The call of this channel, if there is one.
    pub(crate) fn call_in(&self, account: u64, channel: &Id) -> Option<&Call> {
        let calls = self.calling.calls.as_ref()?.of(account)?;
        calls
            .live()
            .find(|call| call.channel.as_ref() == Some(channel))
    }

    pub(crate) fn before_view(
        &mut self,
        account: u64,
        channel: &Id,
        notice: Option<String>,
    ) -> Option<View> {
        let own = self.accounts.account(account)?;
        let known = own.lists.channel(channel);
        let call = self.call_in(account, channel);
        let is_here = self.is_calling_from(account, channel);
        let is_elsewhere = self.is_in_call() && !is_here;
        let off = match self.call_service(account) {
            Some(Service::Off(off)) => Some(off.sentence()),
            _ => None,
        };
        let may = known.is_some_and(|known| known.permissions.has(Permission::Connect));
        // Asked first, because the list needs all of the numbers.
        let people = call.iter().flat_map(|call| &call.participants);
        let faces: Vec<_> = people
            .map(|row| (row.user.clone(), self.face(account, &row.user)))
            .collect();
        let face = |user: &Id| {
            let found = faces.iter().find(|(own, _)| own == user);
            found.and_then(|(_, face)| face.clone())
        };
        let (joins_muted, microphone) = (
            self.calling.tuning.settings.join_muted,
            self.calling.microphone,
        );
        // The same as `call`, with a borrow of its own.
        let calls = self.calling.calls.as_ref();
        let calls = calls.and_then(|calls| calls.of(account));
        let call = calls.and_then(|calls| {
            let mut live = calls.live();
            live.find(|call| call.channel.as_ref() == Some(channel))
        });

        let mut list = List::new(own, &mut self.numbers, format!("before {channel}"));
        if let Some(known) = known {
            transcribed(call, &mut list);
            let topic = known.topic.as_deref().map(str::trim);
            let topic = topic.filter(|topic| !topic.is_empty());
            let topic = topic.unwrap_or("Join to talk with everyone here.");
            list.row("topic", "", topic);
            match call.filter(|call| !call.participants.is_empty()) {
                Some(call) => seats(own, call, face, &mut list),
                None => {
                    list.row("nobody", "Nobody is in the call yet", "Join to start one");
                }
            }
            let open = Action::OpenChannel(account, channel.clone());
            let detail = "What was written in this channel";
            let row = list.tap("conversation", "Conversation", detail, open, "Open");
            row.badge = own.unread(channel).and_then(unread);
            if may && !is_here {
                tuning::joining(account, joins_muted, microphone, &mut list);
                if is_elsewhere {
                    list.row("other", "", "Joining ends the call that you’re in.");
                }
            }
        }
        let problem = if known.is_none() {
            Some(GONE)
        } else if !may {
            Some(NOT_ALLOWED)
        } else {
            off
        };
        let button = if is_here {
            Some(Button::main(Action::OpenCall(account), "Back to the call"))
        } else {
            let join = Action::Call(account, Act::Join(channel.clone()));
            problem.is_none().then(|| Button::main(join, "Join"))
        };
        Some(View {
            shape: Shape {
                title: known.map_or_else(|| "Call".into(), |known| own.lists.title(known)),
                buttons: button.into_iter().collect(),
                goes_back: true,
                is_list: true,
                ..Shape::default()
            },
            status: notice.or(problem.map(str::to_owned)),
            busy: false,
            rows: list.rows,
        })
    }
}
