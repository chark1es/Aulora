//! What someone chose for this device alone. The rest is on the server, see
//! [`Choices`](crate::Choices).

use aulora_api::notifications::{Dnd, Reason};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::short::{self, object, words};

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60;

/// How much a notice shows. Others may see the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Content {
    #[default]
    Full,
    /// Who and where, and nothing of what they wrote.
    Who,
    /// Only that there is something.
    Nothing,
}

/// What can be heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cue {
    Message,
    /// Someone is named, or it is meant for them.
    Mention,
    /// Goes on until the call is answered or over.
    Ring,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sounds {
    pub message: bool,
    pub mention: bool,
    pub ring: bool,
    /// Someone comes into the call that this person is in. Whoever plays the sounds of calls
    /// looks at these three, and at the volume. No notice brings them.
    pub joined: bool,
    pub left: bool,
    pub connected: bool,
    /// In percent.
    pub volume: u8,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            message: true,
            mention: true,
            ring: true,
            joined: true,
            left: true,
            connected: true,
            volume: 70,
        }
    }
}

impl Sounds {
    /// What someone chose in 1.x: `sounds` in its `migration/v1/choices.json`. Every value is
    /// looked at again, and one that is missing or makes no sense counts as the usual one.
    /// Nothing if nobody had changed anything there.
    ///
    /// 1.x had one switch for all sounds, which is every switch here. It could also play twice as
    /// loud as the sounds are, and here they are never louder than that.
    pub fn of_1x(sounds: &Value) -> Option<Self> {
        let sounds = sounds.as_object()?;
        let usual = Self::default();
        let volume = sounds.get("volume").and_then(Value::as_f64);
        let volume = volume.map_or(usual.volume, |volume| {
            (volume.clamp(0., 1.) * 100.).round() as u8
        });
        let is_on = sounds.get("enabled").and_then(Value::as_bool);
        let is_heard = is_on.unwrap_or(true) && volume > 0;
        let on = |event: &str| {
            let own = sounds.get("events").and_then(|events| events.get(event));
            is_heard && own.and_then(Value::as_bool).unwrap_or(true)
        };
        Some(Self {
            message: on("message"),
            mention: on("mention"),
            ring: on("call-ring"),
            joined: on("call-join"),
            left: on("call-leave"),
            connected: on("call-connect"),
            // Whoever turns one on again wants to hear it.
            volume: if volume == 0 { usual.volume } else { volume },
        })
    }

    pub fn has(&self, cue: Cue) -> bool {
        self.volume > 0
            && match cue {
                Cue::Message => self.message,
                Cue::Mention => self.mention,
                Cue::Ring => self.ring,
            }
    }
}

object!(Sounds default {
    message: "message",
    mention: "mention",
    ring: "ring",
    joined: "joined",
    left: "left",
    connected: "connected",
    volume: "volume",
});
object!(Hours default {
    on: "on",
    days: "days",
    from: "from",
    to: "to",
});
object!(Settings default {
    on: "on",
    content: "content",
    sounds: "sounds",
    badge: "badge",
    hours: "hours",
    paused_until: "pausedUntil",
    calls_ring: "callsRing",
});
words!(Content);

/// Hours in which this device says nothing. They can go past midnight, and then belong to
/// the day on which they begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hours {
    pub on: bool,
    /// One bit for each day. The lowest is Monday.
    pub days: u8,
    /// In minutes after midnight. If both are the same, it is the whole day.
    pub from: u16,
    pub to: u16,
}

impl Default for Hours {
    fn default() -> Self {
        Self {
            on: false,
            days: 0b111_1111,
            from: 22 * 60,
            to: 8 * 60,
        }
    }
}

impl Hours {
    fn on_day(&self, day: i64) -> bool {
        self.days >> day.rem_euclid(7) & 1 == 1
    }

    /// When the quiet hours that this local minute is in are over. `minute` counts from the
    /// Monday of some week.
    fn over(&self, minute: i64) -> Option<i64> {
        if !self.on {
            return None;
        }
        let (from, to) = (i64::from(self.from), i64::from(self.to));
        let length = if to > from {
            to - from
        } else {
            to + DAY - from
        };
        let today = minute.div_euclid(DAY);
        // Those of yesterday may still go on.
        [today - 1, today]
            .into_iter()
            .filter(|day| self.on_day(*day))
            .map(|day| day * DAY + from)
            .filter(|start| (*start..start + length).contains(&minute))
            .map(|start| start + length)
            .max()
    }

    /// When the next ones begin.
    fn next(&self, minute: i64) -> Option<i64> {
        if !self.on {
            return None;
        }
        let today = minute.div_euclid(DAY);
        (today..=today + 7)
            .filter(|day| self.on_day(*day))
            .map(|day| day * DAY + i64::from(self.from))
            .find(|start| *start > minute)
    }
}

/// The app keeps this for the device, not for an account. It holds nothing private.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Whether the system shows notices of Aulora on this device.
    pub on: bool,
    pub content: Content,
    pub sounds: Sounds,
    /// Whether the app's icon has a number.
    pub badge: bool,
    pub hours: Hours,
    /// Quiet until then, in Unix milliseconds.
    pub paused_until: Option<i64>,
    /// Whether a call still rings while this device is quiet.
    pub calls_ring: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            on: true,
            content: Content::default(),
            sounds: Sounds::default(),
            badge: true,
            hours: Hours::default(),
            paused_until: None,
            calls_ring: true,
        }
    }
}

/// The local minute, counted from a Monday.
fn minute(now: i64, zone: i32) -> i64 {
    // 1 January 1970 was a Thursday.
    now.div_euclid(MINUTE) + i64::from(zone) + 3 * DAY
}

fn time(minute: i64, zone: i32) -> i64 {
    (minute - 3 * DAY - i64::from(zone)) * MINUTE
}

impl Settings {
    /// Reads the JSON that serde writes. Nothing if this version can't read it. In a browser this
    /// is less code than serde's own reader.
    pub fn read(text: &str) -> Option<Self> {
        short::read(text)
    }

    /// Until when this device is quiet. `zone` is how many minutes the local time is ahead of
    /// UTC.
    pub fn quiet_until(&self, now: i64, zone: i32) -> Option<i64> {
        let paused = self.paused_until.filter(|until| *until > now);
        let hours = self.hours.over(minute(now, zone));
        paused.max(hours.map(|over| time(over, zone)))
    }

    /// When a new answer from [`Settings::quiet_until`] can be expected.
    pub fn next_change(&self, now: i64, zone: i32) -> Option<i64> {
        self.quiet_until(now, zone).or_else(|| {
            let next = self.hours.next(minute(now, zone))?;
            Some(time(next, zone))
        })
    }

    pub(crate) fn silences(&self, reason: Reason, now: i64, zone: i32) -> bool {
        let quiet = if self.calls_ring {
            Dnd::AllButCalls
        } else {
            Dnd::Everything
        };
        !self.on || self.quiet_until(now, zone).is_some() && quiet.silences(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 60 * MINUTE;
    /// Monday, 4 January 2027, at midnight in UTC.
    const MONDAY: i64 = 1_799_020_800_000;

    fn at_night() -> Settings {
        Settings {
            hours: Hours {
                on: true,
                ..Hours::default()
            },
            ..Settings::default()
        }
    }

    #[test]
    fn they_are_read_as_serde_reads_them() {
        use crate::short::tests::agree;
        let own = Settings {
            content: Content::Who,
            paused_until: Some(5),
            ..at_night()
        };
        let whole = serde_json::to_value(&own).unwrap();
        for part in ["sounds", "hours"] {
            assert!(whole[part].is_object());
        }
        assert!(agree::<Sounds>(&[whole["sounds"].clone()]) > 7);
        assert!(agree::<Hours>(&[whole["hours"].clone()]) > 4);
        assert!(agree::<Settings>(&[whole.clone(), serde_json::json!({})]) > 9);
        assert_eq!(Settings::read(&whole.to_string()), Some(own));
        assert_eq!(Settings::read("{"), None);
    }

    #[test]
    fn sounds_of_1x_become_the_same_here_and_nonsense_the_usual_ones() {
        let of = |text: &str| Sounds::of_1x(&serde_json::from_str(text).unwrap());
        // As in the full example of 1.9.2.
        let some = r#"{"enabled": true, "volume": 0.3, "events": {"message": true,
            "mention": true, "call-ring": false, "call-connect": true, "call-join": false,
            "call-leave": true}}"#;
        let some = of(some).unwrap();
        let expected = Sounds {
            ring: false,
            joined: false,
            volume: 30,
            ..Sounds::default()
        };
        assert_eq!(some, expected);
        for usual in [
            "{}",
            r#"{"volume": "loud", "enabled": 1, "events": []}"#,
            r#"{"events": {"message": null, "call-ring": "no"}}"#,
        ] {
            assert_eq!(of(usual), Some(Sounds::default()), "{usual}");
        }
        assert_eq!(of("null"), None);
        assert_eq!(of(r#"{"volume": 1.8}"#).unwrap().volume, 100);
        let silent = Sounds {
            message: false,
            mention: false,
            ring: false,
            joined: false,
            left: false,
            connected: false,
            volume: 40,
        };
        let off = r#"{"enabled": false, "volume": 0.4, "events": {"message": true}}"#;
        assert_eq!(of(off), Some(silent));
        // It was silent, and isn't without a volume once a switch is on again.
        let usual = Sounds {
            volume: Sounds::default().volume,
            ..silent
        };
        assert_eq!(of(r#"{"volume": 0}"#), Some(usual));
    }

    #[test]
    fn the_test_begins_on_a_monday() {
        assert_eq!(minute(MONDAY, 0).rem_euclid(7 * DAY), 0);
    }

    #[test]
    fn quiet_hours_go_past_midnight() {
        let settings = at_night();
        let until = |at| settings.quiet_until(at, 0);
        assert_eq!(until(MONDAY + 21 * HOUR), None);
        assert_eq!(until(MONDAY + 22 * HOUR), Some(MONDAY + 32 * HOUR));
        assert_eq!(until(MONDAY + 31 * HOUR), Some(MONDAY + 32 * HOUR));
        assert_eq!(until(MONDAY + 32 * HOUR), None);
        let next = settings.next_change(MONDAY + 9 * HOUR, 0);
        assert_eq!(next, Some(MONDAY + 22 * HOUR));
    }

    #[test]
    fn they_follow_the_local_time() {
        let settings = at_night();
        // 21:00 in UTC is 23:00 two hours further east.
        assert!(settings.quiet_until(MONDAY + 21 * HOUR, 120).is_some());
        assert!(settings.quiet_until(MONDAY + 23 * HOUR, -120).is_none());
    }

    #[test]
    fn a_night_belongs_to_the_day_on_which_it_begins() {
        let mut settings = at_night();
        // Only Monday.
        settings.hours.days = 1;
        assert!(settings.quiet_until(MONDAY + 23 * HOUR, 0).is_some());
        assert!(settings.quiet_until(MONDAY + 30 * HOUR, 0).is_some());
        assert!(settings.quiet_until(MONDAY + 47 * HOUR, 0).is_none());
        // The night before was Sunday's.
        assert!(settings.quiet_until(MONDAY + HOUR, 0).is_none());
        let next = settings.next_change(MONDAY + 47 * HOUR, 0);
        assert_eq!(next, Some(MONDAY + (7 * 24 + 22) * HOUR));
        settings.hours.days = 0;
        assert_eq!(settings.next_change(MONDAY, 0), None);
    }

    #[test]
    fn the_same_time_twice_is_the_whole_day() {
        let mut settings = at_night();
        (settings.hours.from, settings.hours.to) = (0, 0);
        assert!(settings.quiet_until(MONDAY, 0).is_some());
        assert!(settings.quiet_until(MONDAY + 23 * HOUR, 0).is_some());
    }

    #[test]
    fn a_pause_ends_by_itself_and_calls_can_come_through() {
        let mut settings = Settings {
            paused_until: Some(MONDAY),
            ..Settings::default()
        };
        assert!(settings.silences(Reason::Mention, MONDAY - 1, 0));
        assert!(!settings.silences(Reason::Call, MONDAY - 1, 0));
        assert!(!settings.silences(Reason::Mention, MONDAY, 0));
        settings.calls_ring = false;
        assert!(settings.silences(Reason::Call, MONDAY - 1, 0));
        settings.on = false;
        assert!(settings.silences(Reason::Call, MONDAY, 0));
    }

    #[test]
    fn settings_of_an_older_version_keep_what_they_have() {
        let old = Settings::read(r#"{"content":"who"}"#).unwrap();
        assert_eq!(old.content, Content::Who);
        assert!(old.on && old.badge && old.sounds.has(Cue::Ring));
    }

    #[test]
    fn no_volume_is_no_sound() {
        let mut sounds = Sounds::default();
        assert!(sounds.has(Cue::Message));
        sounds.volume = 0;
        assert!(!sounds.has(Cue::Ring));
    }
}
