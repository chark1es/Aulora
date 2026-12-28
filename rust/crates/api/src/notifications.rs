//! What wakes someone's devices, and which devices there are.
//!
//! A wake carries no content. It says that something happened, and the client
//! asks its own server what it was, see [`GetWake`].
use crate::{Command, Id, Query};
use serde::{Deserialize, Serialize};

/// `POST` a [`RegisterDevice`] and get a [`Registered`]. Not a command, because
/// a push address is a secret and receipts keep a digest of their arguments.
pub const REGISTER_DEVICE: &str = "/v2/push/device";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    #[default]
    All,
    /// What is meant for this person: mentions, conversations, calls and the like. Not
    /// the other messages of a channel or thread, nor comments on a card that they follow.
    Mentions,
    Nothing,
}

/// Silences everything for a while. The level stays as it is, so nothing has
/// to be remembered for the time after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "at", rename_all = "camelCase")]
pub enum Mute {
    Forever,
    Until(i64),
}

impl Mute {
    pub const fn applies(self, now: i64) -> bool {
        match self {
            Self::Forever => true,
            Self::Until(at) => at > now,
        }
    }
}

/// What someone set for the workspace, a channel or a conversation. What is
/// `None` in a channel follows the workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preference {
    pub level: Option<Level>,
    pub mute: Option<Mute>,
    /// Whether `@everyone` and `@here` are left out.
    pub no_broadcasts: Option<bool>,
}

/// What Do Not Disturb silences on this person's devices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Dnd {
    /// Only `@everyone` and `@here`, as in 1.x, and [`Reason::Follow`].
    #[default]
    Broadcasts,
    AllButCalls,
    Everything,
}

/// Why something concerns a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reason {
    /// It was said in a channel that they are in, or in a thread that they follow.
    Message,
    /// It was said in a conversation with them, outside of its threads.
    Direct,
    /// They are named, or it is only for them.
    Mention,
    /// `@everyone` or `@here`, and nothing else names them.
    Broadcast,
    /// Something new on a card that they have or made. The quietest of all.
    Follow,
    Call,
}

impl Reason {
    /// Why a message concerns someone whom it doesn't name. `direct` is a conversation, with
    /// one person or with a group.
    pub fn unnamed(direct: bool, in_thread: bool) -> Self {
        if direct && !in_thread {
            Self::Direct
        } else {
            Self::Message
        }
    }

    /// Whether it is an ordinary message, which nobody is named in.
    pub fn is_unnamed(self) -> bool {
        matches!(self, Self::Message | Self::Direct)
    }
}

/// What applies in one place. The server decides about wakes with it. Clients
/// use the same for sounds, alerts and badges, so that all of them agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effective {
    pub level: Level,
    pub muted: bool,
    pub no_broadcasts: bool,
}

impl Effective {
    /// A muted workspace silences its channels too.
    pub fn of(workspace: &Preference, place: Option<&Preference>, now: i64) -> Self {
        let own = place.copied().unwrap_or_default();
        Self {
            level: own.level.or(workspace.level).unwrap_or_default(),
            muted: [own.mute, workspace.mute]
                .into_iter()
                .flatten()
                .any(|mute| mute.applies(now)),
            no_broadcasts: own
                .no_broadcasts
                .or(workspace.no_broadcasts)
                .unwrap_or_default(),
        }
    }

    pub fn wants(&self, reason: Reason) -> bool {
        if self.muted || (reason == Reason::Broadcast && self.no_broadcasts) {
            return false;
        }
        match self.level {
            Level::All => true,
            Level::Mentions => !matches!(reason, Reason::Message | Reason::Follow),
            Level::Nothing => false,
        }
    }
}

impl Dnd {
    /// Whether this is silent while the person has chosen Do Not Disturb.
    pub fn silences(self, reason: Reason) -> bool {
        match self {
            Self::Broadcasts => matches!(reason, Reason::Broadcast | Reason::Follow),
            Self::AllButCalls => reason != Reason::Call,
            Self::Everything => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPreference {
    pub channel: Id,
    pub preference: Preference,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub workspace: Preference,
    pub dnd: Dnd,
    /// Whether [`NoticeKind::Review`] is left out.
    pub no_reviews: bool,
    /// Whether [`NoticeKind::Connection`] is left out.
    pub no_connections: bool,
    /// Only channels and conversations with a setting of their own, by ID.
    pub channels: Vec<ChannelPreference>,
    pub next: Option<Id>,
}

/// How a device can be woken.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PushTarget {
    /// What a browser's `PushSubscription` holds.
    Web {
        endpoint: String,
        #[serde(default)]
        keys: Option<PushKeys>,
    },
    Ios {
        token: String,
    },
    Android {
        token: String,
    },
    /// With keys, whoever passes the push on can't read it. Without them it is plain JSON.
    UnifiedPush {
        endpoint: String,
        #[serde(default)]
        keys: Option<PushKeys>,
    },
}

/// What seals a push for one receiver, both in base64url: RFC 8291.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PushKeys {
    pub p256dh: String,
    pub auth: String,
}

/// For the session that sends it, which has one device. Send it at every start:
/// it also says that the device is still in use.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterDevice {
    /// Such as `web`, `ios` or `linux`.
    pub platform: String,
    pub target: PushTarget,
    /// The devices of the other accounts that are signed in on the same phone at this server, as
    /// [`Registered`] named them. They keep the address too. Everybody else who had it loses it,
    /// so whoever has left this phone gets nothing there any more. A browser has only one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<Id>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Registered {
    pub device: Id,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushDevice {
    pub id: Id,
    pub platform: String,
    /// The name that the device gave when it signed in.
    pub name: Option<String>,
    pub created_at: i64,
    pub seen_at: i64,
    /// Registered by the session that asks.
    pub current: bool,
    /// Whether anything can wake it.
    pub push: bool,
}

/// When a phone wants no silent push. Its app decides about everything that can be seen or
/// heard, and the server only knows this to leave the phone alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Quiet {
    /// A pause, in Unix milliseconds.
    pub until: Option<i64>,
    /// Those that come back.
    pub hours: Option<QuietHours>,
    /// How many minutes the phone's time is ahead of UTC.
    pub zone: i32,
}

/// They can go past midnight, and then belong to the day on which they begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuietHours {
    /// One bit for each day. The lowest is Monday.
    pub days: u8,
    /// In minutes after midnight. If both are the same, it is the whole day.
    pub from: u16,
    pub to: u16,
}

impl Quiet {
    pub fn is_valid(&self) -> bool {
        let hours = |hours: QuietHours| hours.from < 24 * 60 && hours.to < 24 * 60;
        self.hours.is_none_or(hours) && self.zone.abs() <= 26 * 60
    }

    /// Until when it is quiet at this moment. Nothing if it isn't.
    pub fn over(&self, now: i64) -> Option<i64> {
        const MINUTE: i64 = 60_000;
        const DAY: i64 = 24 * 60;
        // 1 January 1970 was a Thursday, and this counts from a Monday.
        let ahead = i64::from(self.zone) + 3 * DAY;
        let hours = self.hours.and_then(|hours| {
            let minute = now.div_euclid(MINUTE) + ahead;
            let (from, to) = (i64::from(hours.from), i64::from(hours.to));
            let length = if to > from {
                to - from
            } else {
                to + DAY - from
            };
            let today = minute.div_euclid(DAY);
            // Those of yesterday may still go on.
            let days = [today - 1, today].into_iter();
            let days = days.filter(|day| hours.days >> day.rem_euclid(7) & 1 == 1);
            let starts = days.map(|day| day * DAY + from);
            let ends = starts.filter(|start| (*start..start + length).contains(&minute));
            ends.map(|start| (start + length - ahead) * MINUTE).max()
        });
        self.until.filter(|until| *until > now).max(hours)
    }
}

/// Something that a phone may still show, and that is over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GoneNotice {
    pub kind: NoticeKind,
    /// As in [`Woken`].
    pub subject: Id,
}

/// What a push for a phone says about itself, beside IDs. The relay and the apps know these names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PushKind {
    Message,
    Call,
    /// Something that the phone still shows was read on another device, or taken back.
    Seen,
    /// A call stopped ringing.
    Ended,
}

impl PushKind {
    pub const ALL: [Self; 4] = [Self::Message, Self::Call, Self::Seen, Self::Ended];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Call => "call",
            Self::Seen => "seen",
            Self::Ended => "ended",
        }
    }

    /// One that nobody knows, such as a newer server's, is like none.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// Nobody may see or hear it. The app asks [`SeenNotices`] and takes away what is over.
    pub const fn is_silent(self) -> bool {
        matches!(self, Self::Seen | Self::Ended)
    }
}

/// How this server wakes devices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushSettings {
    /// The `applicationServerKey` for browsers. `None` if Web Push is off.
    pub web_key: Option<String>,
    /// Whether phones can be woken through Apple and Google.
    pub relay: bool,
    /// Whether phones can be woken through UnifiedPush, which needs no relay.
    #[serde(default)]
    pub unified_push: bool,
    /// The `serverId` in the wakes of this server.
    pub server: String,
}

/// What a wake was about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoticeKind {
    Message,
    /// A call that rings now.
    Ring,
    MissedCall,
    Meeting,
    /// A card on the board.
    Card,
    /// Someone on GitHub waits for this person's review. Ask `github.waiting`.
    Review,
    /// A connected account that has to be connected again.
    Connection,
    /// Something about a file, such as two versions of it. Only on the list "For you": it wakes
    /// nobody. Ask `files.notices`.
    File,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Woken {
    /// To ask for the same one again, for example after signing in.
    pub wake: Id,
    pub kind: NoticeKind,
    /// The message, call, meeting, card, connection or entry of the GitHub queue.
    /// Its own feature has the content.
    pub subject: Id,
    pub channel: Option<Id>,
    pub at: i64,
}

/// How many entries "For you" has at most, and how long they stay. Nobody is told when one goes
/// for that, so a client leaves them out by itself.
pub const MAX_FOR_YOU: usize = 200;
pub const FOR_YOU_MS: i64 = 90 * 24 * 60 * 60 * 1000;

/// What happened last to something that waits for someone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Deed {
    /// They were put on a card.
    Assigned,
    /// They were named on a card.
    Mentioned,
    /// Someone commented on a card that they have or made.
    Commented,
    /// They are invited to a meeting.
    Planned,
    /// The meeting has another time or place.
    Moved,
    Cancelled,
    /// People can join the meeting now.
    Opened,
    /// They were called and didn't answer.
    Missed,
    /// GitHub waits for their review.
    Requested,
    /// A connected account has to be connected again.
    Lost,
    /// Something has happened to a file that they should look at.
    Told,
}

/// An entry of "For you". Its own feature has the content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Waits {
    /// Stays the same when something new happens to the same thing.
    pub id: Id,
    /// Never [`NoticeKind::Message`] or [`NoticeKind::Ring`].
    pub kind: NoticeKind,
    /// As in [`Woken::subject`].
    pub subject: Id,
    pub channel: Option<Id>,
    pub deed: Deed,
    pub by: Option<Id>,
    pub at: i64,
    pub seen: bool,
    /// How often since they last looked. Only missed calls have more than one: those of one
    /// person in one place are one entry, whose `subject` is the last call.
    #[serde(default = "once")]
    pub count: u32,
}

fn once() -> u32 {
    1
}

/// What waits for the caller beside the messages, newest first, and only what they may see
/// now. It is the snapshot of `for_you:<user>`, whose events are `entry` ([`WaitsChange`]),
/// `seen` ([`SeenForYou`]) and `list`, which replaces everything, after rights have changed.
///
/// A review that is done and an account that is connected again are left out from then on,
/// without an event here. `user:<id>` tells about both with `github.queue` and `connection`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForYou {
    pub entries: Vec<Waits>,
}

/// Without an entry, forget the one with this ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitsChange {
    pub id: Id,
    pub entry: Option<Waits>,
}

/// These entries, or all of them, were seen as far as they are not newer than `until`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeenForYou {
    pub entries: Option<Vec<Id>>,
    pub until: i64,
}

macro_rules! requests {
    ($kind:ident: $($(#[$note:meta])* $name:ident($wire:literal) -> $output:ty {
        $($(#[$field_note:meta])* $field:ident: $type:ty,)*
    })*) => {$(
        $(#[$note])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            $($(#[$field_note])* pub $field: $type,)*
        }
        impl $kind for $name {
            const NAME: &'static str = $wire;
            type Output = $output;
        }
    )*};
}

// `channel` is a channel or a conversation, and without one it is the whole
// workspace. After each but the last two the caller's other devices get the
// event `notifications` on `user:<id>`, with the channel's ID.
requests! { Command:
    /// Without a level, a channel follows the workspace and the workspace is
    /// at [`Level::All`]. If a channel is set to that itself, every reply in its threads
    /// is announced as well, and not only those in threads that the person follows. With that
    /// they join a channel that they aren't in yet, because nothing of it is announced to anybody
    /// else, and a timeout refuses it. Whoever leaves the channel follows the workspace again.
    SetLevel("notifications.set_level") -> () {
        channel: Option<Id>,
        level: Option<Level>,
    }
    SetMute("notifications.set_mute") -> () {
        channel: Option<Id>,
        mute: Option<Mute>,
    }
    SetBroadcasts("notifications.set_broadcasts") -> () {
        channel: Option<Id>,
        no_broadcasts: Option<bool>,
    }
    SetDnd("notifications.set_dnd") -> () {
        silences: Dnd,
    }
    /// Reviews that GitHub waits for. They are wanted unless someone says no, and
    /// then still follow the level, the mute and Do Not Disturb.
    SetReviews("notifications.set_reviews") -> () {
        no_reviews: bool,
    }
    /// Connected accounts that have to be connected again. The same rules.
    SetConnections("notifications.set_connections") -> () {
        no_connections: bool,
    }
    /// The caller has seen these entries of "For you", or all of them without a list. Nothing
    /// that is newer than `until`, so send the newest [`Waits::at`] that was on the screen.
    SeeForYou("notifications.see_for_you") -> () {
        entries: Option<Vec<Id>>,
        until: i64,
    }
    /// Stops the wakes of one device. It stays signed in.
    RevokeDevice("notifications.revoke_device") -> () {
        device: Id,
    }
    /// When the device of this session wants no silent push. Send it after registering, and
    /// when it changes, also with the phone's time zone.
    DeviceQuiet("notifications.device_quiet") -> () {
        quiet: Option<Quiet>,
    }
}

requests! { Query:
    GetPreferences("notifications.preferences") -> Preferences {
        after: Option<Id>,
    }
    /// The same as the snapshot of `for_you:<user>`.
    GetForYou("notifications.for_you") -> ForYou {}
    /// The caller's own, last used first.
    Devices("notifications.devices") -> Vec<PushDevice> {}
    GetPushSettings("notifications.push") -> PushSettings {}
    /// What the device of this session was woken for and is over: read on another device, or
    /// taken back. For a week, the newest first, and at most 200. Ask after a silent push.
    SeenNotices("notifications.seen") -> Vec<GoneNotice> {}
    /// What a wake was about, for as long as a push service may keep it. A
    /// phone sends the `messageId` of the wake, from any session of the same
    /// person. A browser gets an empty push and asks with `None` for the newest
    /// one of its device that isn't over. It keeps [`Woken::wake`] in the
    /// notification, to open the right place later. `None` comes back if there
    /// is nothing that the caller can still see.
    GetWake("notifications.wake") -> Option<Woken> {
        wake: Option<Id>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000;

    /// The relay is a program of its own, and lets nothing through that it doesn't know.
    #[test]
    fn the_relay_and_the_apps_know_the_same_pushes() {
        let relay = include_str!("../../../../infra/push-relay/src/providers.mjs");
        let named = |list: &str| -> Vec<&str> {
            let (_, rest) = relay.split_once(&format!("const {list} = [")).unwrap();
            let (names, _) = rest.split_once(']').unwrap();
            names.split('"').skip(1).step_by(2).collect()
        };
        for (list, is_silent) in [("SHOWN_KINDS", false), ("SILENT_KINDS", true)] {
            let own = PushKind::ALL.into_iter();
            let own = own.filter(|kind| kind.is_silent() == is_silent);
            let own: Vec<_> = own.map(PushKind::name).collect();
            assert_eq!(named(list), own, "{list}");
        }
        for kind in PushKind::ALL {
            assert_eq!(PushKind::named(kind.name()), Some(kind));
        }
        assert_eq!(PushKind::named("later"), None);
    }

    fn level(level: Level) -> Preference {
        Preference {
            level: Some(level),
            ..Preference::default()
        }
    }

    #[test]
    fn what_someone_only_follows_is_the_first_to_go() {
        let wants = |level: Level| Effective::of(&self::level(level), None, NOW);
        assert!(Effective::of(&Preference::default(), None, NOW).wants(Reason::Follow));
        assert!(wants(Level::All).wants(Reason::Follow));
        assert!(!wants(Level::Mentions).wants(Reason::Follow));
        assert!(wants(Level::Mentions).wants(Reason::Mention));
        // Do Not Disturb silences it without any setting, and not a mention.
        assert!(Dnd::default().silences(Reason::Follow));
        assert!(!Dnd::default().silences(Reason::Mention));
    }

    #[test]
    fn a_phone_is_quiet_in_its_own_night() {
        const HOUR: i64 = 60 * 60_000;
        /// Monday, 4 January 2027, at midnight in UTC.
        const MONDAY: i64 = 1_799_020_800_000;
        let night = Quiet {
            hours: Some(QuietHours {
                days: 0b000_0001,
                from: 22 * 60,
                to: 8 * 60,
            }),
            ..Quiet::default()
        };
        let morning = MONDAY + 32 * HOUR;
        assert_eq!(night.over(MONDAY + 21 * HOUR), None);
        assert_eq!(night.over(MONDAY + 23 * HOUR), Some(morning));
        // It goes past midnight, and Tuesday has none of its own.
        assert_eq!(night.over(morning - 1), Some(morning));
        assert_eq!(night.over(morning), None);
        assert_eq!(night.over(MONDAY + 47 * HOUR), None);
        // An hour ahead of UTC it begins and ends an hour earlier.
        let there = Quiet {
            zone: 60,
            until: Some(MONDAY + 40 * HOUR),
            ..night
        };
        assert_eq!(there.over(MONDAY + 21 * HOUR), Some(MONDAY + 40 * HOUR));
        assert_eq!(there.over(MONDAY + 40 * HOUR), None);
        assert!(there.is_valid());
    }

    #[test]
    fn a_channel_goes_before_the_workspace() {
        let everywhere = level(Level::Nothing);
        assert_eq!(Effective::of(&everywhere, None, NOW).level, Level::Nothing);
        let here = Effective::of(&everywhere, Some(&level(Level::Mentions)), NOW);
        assert_eq!(here.level, Level::Mentions);
        let follows = Effective::of(&everywhere, Some(&Preference::default()), NOW);
        assert_eq!(follows.level, Level::Nothing);
        let unset = Effective::of(&Preference::default(), None, NOW);
        assert!(unset.wants(Reason::Message) && unset.wants(Reason::Broadcast));
        let quiet = Preference {
            no_broadcasts: Some(true),
            ..Preference::default()
        };
        let loud = Preference {
            no_broadcasts: Some(false),
            ..Preference::default()
        };
        assert!(!Effective::of(&quiet, None, NOW).wants(Reason::Broadcast));
        assert!(Effective::of(&quiet, None, NOW).wants(Reason::Message));
        assert!(Effective::of(&quiet, Some(&loud), NOW).wants(Reason::Broadcast));
    }

    #[test]
    fn a_mute_ends_and_the_level_was_never_gone() {
        let muted = |mute| Preference {
            mute: Some(mute),
            ..level(Level::Mentions)
        };
        let until = muted(Mute::Until(NOW + 1));
        assert!(!Effective::of(&until, None, NOW).wants(Reason::Call));
        let after = Effective::of(&until, None, NOW + 1);
        assert!(after.wants(Reason::Mention) && !after.wants(Reason::Message));
        let forever = muted(Mute::Forever);
        assert!(!Effective::of(&forever, None, i64::MAX).wants(Reason::Mention));
        // Muting the workspace is for all of it.
        let channel = Effective::of(&until, Some(&level(Level::All)), NOW);
        assert!(!channel.wants(Reason::Mention));
    }

    #[test]
    fn each_level_and_do_not_disturb_have_their_reasons() {
        use Reason::{Broadcast, Call, Direct, Mention, Message};
        const ALL: [Reason; 5] = [Message, Direct, Mention, Broadcast, Call];
        let wanted = |chosen| {
            let place = Effective::of(&level(chosen), None, NOW);
            ALL.map(|reason| place.wants(reason))
        };
        assert_eq!(wanted(Level::All), [true; 5]);
        assert_eq!(wanted(Level::Mentions), [false, true, true, true, true]);
        assert_eq!(wanted(Level::Nothing), [false; 5]);
        let silent = |dnd: Dnd| ALL.map(|reason| dnd.silences(reason));
        assert_eq!(silent(Dnd::Broadcasts), [false, false, false, true, false]);
        assert_eq!(silent(Dnd::AllButCalls), [true, true, true, true, false]);
        assert_eq!(silent(Dnd::Everything), [true; 5]);
    }

    #[test]
    fn a_target_is_what_a_browser_makes_of_it() {
        let json = serde_json::json!({
            "platform": "web",
            "target": {
                "type": "web",
                "endpoint": "https://push.example.com/1",
                "expirationTime": null,
                "keys": {"p256dh": "a", "auth": "b"},
            },
        });
        let wire: RegisterDevice = serde_json::from_value(json).unwrap();
        assert!(matches!(wire.target, PushTarget::Web { keys: Some(_), .. }));
        let bare = serde_json::json!({"type": "unifiedPush", "endpoint": "https://a.example"});
        assert!(serde_json::from_value::<PushTarget>(bare).is_ok());
    }
}
