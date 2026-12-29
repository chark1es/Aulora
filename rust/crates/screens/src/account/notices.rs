//! What someone is told about, and how that sounds. `aulora-client-notices` has the rules. A
//! part of the choices is for this phone alone, and the other one for all of someone's devices.

use aulora_account::{Do, Now};
use aulora_api::notifications::{Dnd, Level};
use aulora_client_notices::{Choices, Content, Cue, Edit, Hours, Same, Scope, Settings, Sounds};

use super::{Act, Seen, listed};
use crate::{
    Client, Numbers,
    alerts::Allowed,
    asking::{Choice, Pick},
    rows::List,
    unified::Waking,
    view::{Action, Sign, Spot, View},
};

const MINUTE: i64 = 60_000;
const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// One of the sounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Message,
    Mention,
    Ring,
    Connected,
    Joined,
    Left,
}

impl Sound {
    /// In the order and with the words of 1.x.
    const ALL: [(Self, &'static str); 6] = [
        (Self::Message, "Messages"),
        (Self::Mention, "Mentions"),
        (Self::Ring, "Incoming call"),
        (Self::Connected, "Call connects"),
        (Self::Joined, "Someone joins"),
        (Self::Left, "Someone leaves"),
    ];

    fn of(self, sounds: &mut Sounds) -> &mut bool {
        match self {
            Self::Message => &mut sounds.message,
            Self::Mention => &mut sounds.mention,
            Self::Ring => &mut sounds.ring,
            Self::Connected => &mut sounds.connected,
            Self::Joined => &mut sounds.joined,
            Self::Left => &mut sounds.left,
        }
    }
}

/// A choice for this phone. Each changes one thing, so that nothing old comes back with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    On(bool),
    Content(Content),
    Badge(bool),
    Sound(Sound, bool),
    /// In percent, from 10 on. The switches are there for silence, and without any volume the
    /// notices would lose their sounds too.
    Volume(u8),
    CallsRing(bool),
    /// Quiet for so many minutes from now on, or not any more.
    Pause(Option<u16>),
    Hours(bool),
    /// In minutes after midnight.
    From(u16),
    To(u16),
    /// Whether the quiet hours begin on this day, from Monday on.
    Day(u8, bool),
}

impl Turn {
    fn apply(self, settings: &mut Settings, now: i64) {
        match self {
            Self::On(on) => settings.on = on,
            Self::Content(content) => settings.content = content,
            Self::Badge(on) => settings.badge = on,
            Self::Sound(sound, on) => *sound.of(&mut settings.sounds) = on,
            Self::Volume(percent) => settings.sounds.volume = percent.clamp(10, 100),
            Self::CallsRing(on) => settings.calls_ring = on,
            Self::Pause(minutes) => {
                settings.paused_until = minutes.map(|minutes| now + i64::from(minutes) * MINUTE);
            }
            Self::Hours(on) => settings.hours.on = on,
            Self::From(at) => settings.hours.from = at,
            Self::To(at) => settings.hours.to = at,
            Self::Day(day, on) => {
                let bit = 1 << day.min(6);
                if on {
                    settings.hours.days |= bit;
                } else {
                    settings.hours.days &= !bit;
                }
            }
        }
    }
}

/// A choice for all of someone's devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Level(Level),
    /// Whether `@everyone` and `@here` are left out.
    NoBroadcasts(bool),
    Dnd(Dnd),
    NoReviews(bool),
    NoConnections(bool),
}

impl From<Wish> for Edit {
    fn from(wish: Wish) -> Self {
        match wish {
            Wish::Level(level) => Self::Level(Scope::Workspace, Some(level)),
            Wish::NoBroadcasts(out) => Self::NoBroadcasts(Scope::Workspace, Some(out)),
            Wish::Dnd(dnd) => Self::Dnd(dnd),
            Wish::NoReviews(out) => Self::NoReviews(out),
            Wish::NoConnections(out) => Self::NoConnections(out),
        }
    }
}

const CONTENTS: [(Content, &str, &str); 3] = [
    (Content::Full, "Everything", "Who wrote, where, and what"),
    (Content::Who, "Who and where", "Nothing of what they wrote"),
    (Content::Nothing, "Nothing", "Only that there is something"),
];

const LEVELS: [(Level, &str, &str); 3] = [
    (Level::All, "Every message", ""),
    (
        Level::Mentions,
        "What is meant for you",
        "Mentions, conversations and calls",
    ),
    (Level::Nothing, "Nothing", ""),
];

const SILENCED: [(Dnd, &str); 3] = [
    (Dnd::Broadcasts, "Only @everyone and @here"),
    (Dnd::AllButCalls, "Everything but calls"),
    (Dnd::Everything, "Everything"),
];

const PAUSES: [(u16, &str); 4] = [
    (30, "For 30 minutes"),
    (60, "For an hour"),
    (4 * 60, "For 4 hours"),
    (24 * 60, "For a day"),
];

/// Such as `22:00`.
fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// The words of the one that is chosen.
fn named<T: PartialEq>(all: &[(T, &'static str, &'static str)], chosen: &T) -> &'static str {
    let found = all.iter().find(|(own, ..)| own == chosen);
    found.map_or("", |(_, words, _)| words)
}

/// What the app says about notices.
pub(super) struct Told<'a> {
    /// Nothing before notices were switched on in this app.
    pub settings: Option<&'a Settings>,
    /// They couldn't be written down.
    pub is_unkept: bool,
    /// They couldn't be read.
    pub is_lost: bool,
    pub choices: Option<&'a Choices>,
    pub allowed: Allowed,
    pub quiet_until: Option<i64>,
    /// Nothing where only the system can wake the app.
    pub waking: Option<Waking>,
}

impl Seen<'_> {
    fn turn(&self, turn: Turn) -> Action {
        self.act(Act::Turn(turn))
    }

    fn wish(&self, wish: Wish) -> Action {
        self.act(Act::Wish(wish))
    }

    fn switch(
        &self,
        list: &mut List<'_>,
        (key, title, detail): (&str, &str, &str),
        on: bool,
        action: Action,
    ) {
        let spoken = if on { "Turn off" } else { "Turn on" };
        let row = list.tap(key, title, detail, action, spoken);
        row.check = Some(on);
        row.sign = Sign::Switch;
    }

    /// A row that opens a list to choose from.
    fn choice(
        &self,
        list: &mut List<'_>,
        (key, title, detail): (&str, &str, &str),
        options: Vec<Choice>,
    ) {
        let pick = Pick {
            title: title.into(),
            text: None,
            options,
        };
        let open = Action::Pick(self.account.number, Box::new(pick));
        list.tap(key, title, detail, open, "Choose");
    }

    pub(super) fn notices(&self, numbers: &mut Numbers, told: &Told<'_>) -> View {
        let mut list = self.list(numbers, "notices");
        if let Some(settings) = told.settings {
            self.system(&mut list, settings, told);
            self.quiet(&mut list, settings, told);
            self.sounds(&mut list, settings, told);
        }
        let known = told.choices.filter(|choices| choices.is_known());
        if let Some(choices) = known {
            self.everywhere(&mut list, choices);
        }
        let mut view = listed("Notifications", vec![], list.rows);
        view.shape.spot = Some(Spot::Notices(self.account.number));
        view.status = if known.is_none() && !self.settings.is_online() {
            let words =
                "You’re offline. What you chose for all your devices shows once you’re back.";
            Some(words.into())
        } else {
            known.is_none().then(|| "Loading…".into())
        };
        view
    }

    /// Whether anything comes at all, and what others can read of it on a locked phone.
    fn system(&self, list: &mut List<'_>, settings: &Settings, told: &Told<'_>) {
        list.heading("This phone");
        if told.is_unkept {
            let title = "What you chose isn’t saved yet";
            let detail = "This phone may have no room for it. Aulora tries again. Until then, \
                          notifications may show only that there is something.";
            list.row("unkept", title, detail);
        } else if told.is_lost {
            let title = "What you chose can’t be read any more";
            let detail = "Notifications show only that there is something, until you choose again.";
            list.row("lost", title, detail);
        }
        let allow = match told.allowed {
            Allowed::NotAsked => Some("This phone asks you once"),
            Allowed::No => Some("They’re off in the phone’s settings. Tap to open those."),
            Allowed::Yes | Allowed::Unknown => None,
        };
        if let Some(detail) = allow {
            let title = "Allow notifications";
            list.tap("allow", title, detail, Action::AllowNotices, "Allow");
        }
        let words = ("on", "Notifications", "From every workspace in this app");
        self.switch(list, words, settings.on, self.turn(Turn::On(!settings.on)));
        let waking = told.waking.as_ref().filter(|_| settings.on);
        if let Some(waking) = waking.filter(|waking| waking.is_worth_a_row()) {
            let detail = waking.detail();
            if waking.is_missing() {
                list.row("waking", Waking::TITLE, detail);
            } else {
                let open = Action::Pick(self.account.number, Box::new(waking.pick()));
                list.tap("waking", Waking::TITLE, detail, open, "Choose");
            }
        }
        let options = CONTENTS.iter().map(|(content, label, detail)| Choice {
            detail: (*detail).into(),
            ..Choice::new(
                *label,
                settings.content == *content,
                self.turn(Turn::Content(*content)),
            )
        });
        let shown = named(&CONTENTS, &settings.content);
        self.choice(
            list,
            ("content", "What they show", shown),
            options.collect(),
        );
        let words = (
            "badge",
            "Number on the app’s icon",
            "How much is meant for you",
        );
        let badge = self.turn(Turn::Badge(!settings.badge));
        self.switch(list, words, settings.badge, badge);
    }

    fn quiet(&self, list: &mut List<'_>, settings: &Settings, told: &Told<'_>) {
        list.heading("Quiet");
        if let Some(until) = told.quiet_until {
            list.row("until", "It’s quiet now", "Until").at = Some(until);
        }
        let mut options: Vec<Choice> = PAUSES
            .iter()
            .map(|(minutes, label)| {
                Choice::new(*label, false, self.turn(Turn::Pause(Some(*minutes))))
            })
            .collect();
        let now = self.now.unix;
        let is_paused = settings.paused_until.is_some_and(|until| until > now);
        if is_paused {
            let over = Choice::new("Not any more", false, self.turn(Turn::Pause(None)));
            options.insert(0, over);
        }
        let detail = if is_paused { "On" } else { "Off" };
        self.choice(list, ("pause", "Pause notifications", detail), options);

        let Hours { on, days, from, to } = settings.hours;
        let detail = format!("From {} to {}", clock(from), clock(to));
        let words = ("hours", "Quiet hours", detail.as_str());
        self.switch(list, words, on, self.turn(Turn::Hours(!on)));
        if on {
            let hours = |chosen: u16, turn: fn(u16) -> Turn| -> Vec<Choice> {
                let all = (0..24).map(|hour| hour * 60);
                let all = all.map(|at| Choice::new(clock(at), at == chosen, self.turn(turn(at))));
                all.collect()
            };
            let (begin, end) = (clock(from), clock(to));
            self.choice(
                list,
                ("from", "They begin", &begin),
                hours(from, Turn::From),
            );
            self.choice(list, ("to", "They end", &end), hours(to, Turn::To));
            for (day, name) in (0_u8..).zip(DAYS) {
                let is_on = days >> day & 1 == 1;
                let turn = self.turn(Turn::Day(day, !is_on));
                let row = list.tap(name, name, "", turn, "Choose");
                // Several can be ticked, below the switch that they belong to.
                row.check = Some(is_on);
                row.depth = 1;
            }
        }
        let words = ("calls", "Calls still ring", "While it is quiet");
        let ring = settings.calls_ring;
        self.switch(list, words, ring, self.turn(Turn::CallsRing(!ring)));
    }

    fn sounds(&self, list: &mut List<'_>, settings: &Settings, told: &Told<'_>) {
        let mut sounds = settings.sounds;
        let all = Sound::ALL;
        let (of_notices, of_calls) = all.split_at(3);
        list.heading("Sounds of notifications");
        // The system plays these.
        list.row(
            "loud",
            "",
            "They’re as loud as the phone’s other notifications.",
        );
        for (sound, name) in of_notices {
            self.sound(list, &mut sounds, *sound, name);
        }
        if told.allowed == Allowed::Yes {
            let options = [
                (Cue::Message, "A message"),
                (Cue::Mention, "A mention"),
                (Cue::Ring, "A call"),
            ];
            let options = options.map(|(cue, name)| {
                // It is no choice that stays, so none of them is chosen.
                Choice::new(name, false, Action::TryNotice(cue))
            });
            let detail = "Shows one of them, with its sound";
            self.choice(list, ("try", "Try it", detail), options.into());
        }
        let detail = "It can have a sound of its own for each of them";
        let open = Action::OpenNoticeSettings;
        list.tap("system", "The phone’s settings", detail, open, "Open");

        list.heading("Sounds in calls");
        let volume = sounds.volume;
        let percent = |volume: u8| format!("{volume}%");
        let options = (1..=10_u8).map(|tenth| tenth * 10);
        let options = options.map(|at| {
            let turn = self.turn(Turn::Volume(at));
            Choice::new(percent(at), at == volume, turn)
        });
        let shown = percent(volume);
        self.choice(list, ("volume", "Volume", &shown), options.collect());
        for (sound, name) in of_calls {
            self.sound(list, &mut sounds, *sound, name);
        }
    }

    fn sound(&self, list: &mut List<'_>, sounds: &mut Sounds, sound: Sound, name: &str) {
        let on = *sound.of(sounds);
        let turn = self.turn(Turn::Sound(sound, !on));
        self.switch(list, (name, name, ""), on, turn);
    }

    /// What the server keeps, for every device of this person.
    fn everywhere(&self, list: &mut List<'_>, choices: &Choices) {
        let scope = Scope::Workspace;
        let chosen = choices.of(&self.account.lists, &scope, self.now.unix);
        let Some(chosen) = chosen else { return };
        list.heading(format!("All your devices, in {}", self.account.name()));
        if chosen.saving || choices.is_saving() {
            list.row("saving", "", "Saving…");
        }
        let level = match chosen.level {
            Same::Yes(level) => level.unwrap_or_default(),
            Same::Mixed => Level::default(),
        };
        let options = LEVELS.iter().map(|(own, label, detail)| Choice {
            detail: (*detail).into(),
            ..Choice::new(*label, level == *own, self.wish(Wish::Level(*own)))
        });
        let shown = named(&LEVELS, &level);
        self.choice(list, ("level", "Tell me about", shown), options.collect());
        // 1.x said it in the same way round.
        let out = chosen.no_broadcasts == Same::Yes(Some(true));
        let title = "Leave out @everyone and @here";
        let wish = self.wish(Wish::NoBroadcasts(!out));
        self.switch(list, ("broadcasts", title, ""), out, wish);
        let dnd = choices.dnd();
        let options = SILENCED
            .iter()
            .map(|(own, label)| Choice::new(*label, dnd == *own, self.wish(Wish::Dnd(*own))));
        let shown = SILENCED.iter().find(|(own, _)| *own == dnd);
        let shown = shown.map_or("", |(_, words)| words);
        let words = ("dnd", "Do not disturb silences", shown);
        self.choice(list, words, options.collect());
        let out = choices.no_reviews();
        let words = ("reviews", "Leave out reviews on GitHub", "");
        self.switch(list, words, out, self.wish(Wish::NoReviews(!out)));
        let out = choices.no_connections();
        let words = (
            "connections",
            "Leave out lost connections",
            "Such as to Google Drive",
        );
        self.switch(list, words, out, self.wish(Wish::NoConnections(!out)));
    }

    /// The row that leads here, from the first screen.
    pub(super) fn notices_detail(told: &Told<'_>) -> &'static str {
        let is_on = told.settings.is_some_and(|settings| settings.on);
        match told.allowed {
            Allowed::No => "Off in the phone’s settings",
            Allowed::NotAsked => "Not allowed yet",
            _ if !is_on => "Off on this phone",
            _ if told.quiet_until.is_some() => "On, and quiet now",
            _ => "On",
        }
    }
}

impl Client {
    pub(super) fn turn_notices(&mut self, turn: Turn, now: Now) -> Vec<Do> {
        let Some(mut settings) = self.notice_settings().cloned() else {
            return vec![];
        };
        turn.apply(&mut settings, now.unix);
        self.settle_notices(settings, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_choice_changes_one_thing() {
        let mut settings = Settings::default();
        let before = settings.clone();
        for (sound, _) in Sound::ALL {
            Turn::Sound(sound, false).apply(&mut settings, 0);
        }
        let Sounds {
            message,
            mention,
            ring,
            joined,
            left,
            connected,
            volume,
        } = settings.sounds;
        assert_eq!(
            [message, mention, ring, joined, left, connected],
            [false; 6]
        );
        assert_eq!(volume, before.sounds.volume);
        settings.sounds = before.sounds;
        assert_eq!(settings, before);

        // Only Sunday is another one.
        Turn::Day(6, false).apply(&mut settings, 0);
        assert_eq!(settings.hours.days, 0b011_1111);
        Turn::Day(6, true).apply(&mut settings, 0);
        assert_eq!(settings, before);
        Turn::Pause(Some(30)).apply(&mut settings, 1_000);
        assert_eq!(settings.paused_until, Some(1_801_000));
        Turn::Pause(None).apply(&mut settings, 1_000);
        assert_eq!(settings, before);
    }

    #[test]
    fn a_time_of_the_day_is_written_with_four_digits() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(8 * 60 + 5), "08:05");
        assert_eq!(clock(22 * 60), "22:00");
    }
}
