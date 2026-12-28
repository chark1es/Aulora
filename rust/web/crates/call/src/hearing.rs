//! Whether what arrives is really played. A browser can refuse before a click,
//! and on a computer without a sound output it may never answer at all. Nobody
//! may sit in a silent call without being told. It knows no browser.

/// How long a browser may take to begin.
const PATIENCE: f64 = 5_000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sound {
    #[default]
    Plays,
    /// The browser wants a click first.
    Blocked,
    /// The browser doesn't begin, and doesn't say why. Usually there is no
    /// output.
    Nothing,
}

#[derive(Default)]
pub struct Hearing {
    told: Sound,
    /// The tracks that were asked for, and when.
    waiting: Vec<(String, f64)>,
    refused: Vec<String>,
}

impl Hearing {
    /// The browser was asked to play a track.
    pub fn asked(&mut self, sid: &str, now: f64) {
        self.forget(sid);
        self.waiting.push((sid.to_owned(), now));
    }

    fn forget(&mut self, sid: &str) {
        self.waiting.retain(|(other, _)| other != sid);
        self.refused.retain(|other| other != sid);
    }

    /// It plays.
    pub fn plays(&mut self, sid: &str) {
        self.forget(sid);
    }

    pub fn refused(&mut self, sid: &str) {
        self.forget(sid);
        self.refused.push(sid.to_owned());
    }

    /// Tracks that are gone don't count any more.
    pub fn keep(&mut self, is_there: impl Fn(&str) -> bool) {
        self.waiting.retain(|(sid, _)| is_there(sid));
        self.refused.retain(|sid| is_there(sid));
    }

    /// What to tell the page, if it changed.
    pub fn news(&mut self, now: f64) -> Option<Sound> {
        let state = if !self.refused.is_empty() {
            Sound::Blocked
        } else if self
            .waiting
            .iter()
            .any(|(_, since)| now - since >= PATIENCE)
        {
            Sound::Nothing
        } else if self.waiting.is_empty() {
            Sound::Plays
        } else {
            // Not decided yet.
            self.told
        };
        (core::mem::replace(&mut self.told, state) != state).then_some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_that_begins_is_no_news() {
        let mut hearing = Hearing::default();
        hearing.asked("a", 0.0);
        assert_eq!(hearing.news(4_999.0), None);
        hearing.plays("a");
        assert_eq!(hearing.news(60_000.0), None);
    }

    #[test]
    fn a_browser_that_never_answers_is_noticed_once() {
        let mut hearing = Hearing::default();
        hearing.asked("a", 0.0);
        hearing.asked("b", 4_000.0);
        assert_eq!(hearing.news(5_000.0), Some(Sound::Nothing));
        assert_eq!(hearing.news(6_000.0), None);
        // Somebody plugs in a headset. One of them alone isn't enough.
        hearing.plays("a");
        assert_eq!(hearing.news(6_500.0), None);
        hearing.plays("b");
        assert_eq!(hearing.news(7_000.0), Some(Sound::Plays));
    }

    #[test]
    fn a_click_is_asked_for_until_everything_plays() {
        let mut hearing = Hearing::default();
        hearing.asked("a", 0.0);
        hearing.asked("b", 0.0);
        hearing.refused("a");
        assert_eq!(hearing.news(1.0), Some(Sound::Blocked));
        hearing.plays("b");
        hearing.asked("a", 2.0);
        assert_eq!(hearing.news(2.0), None);
        hearing.plays("a");
        assert_eq!(hearing.news(3.0), Some(Sound::Plays));
    }

    #[test]
    fn nobody_waits_for_a_track_that_is_gone() {
        let mut hearing = Hearing::default();
        hearing.asked("a", 0.0);
        assert_eq!(hearing.news(5_000.0), Some(Sound::Nothing));
        hearing.keep(|_| false);
        assert_eq!(hearing.news(5_001.0), Some(Sound::Plays));
    }
}
