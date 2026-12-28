//! What went wrong in this page, for whoever wants to report it. It stays in memory until
//! somebody copies or saves it from the settings or the sign-in page.
//!
//! Never write message text, names or credentials into it. What it gives out isn't cleaned
//! yet: whoever shows it takes `aulora_client_log::redact`, which is too large for the first
//! screen.
use std::collections::VecDeque;

/// The page shows them all, so nobody gives away something that they didn't see.
const MOST: usize = 200;
/// Longer ones are cut, so that one error can't push out all others.
const LONGEST: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Seconds since the page was opened. The time of day would tell more than is needed.
    pub at: u64,
    pub level: Level,
    /// The part of the client, such as `request`.
    pub area: &'static str,
    pub text: String,
    /// How many times in a row it happened.
    pub count: u32,
}

impl Entry {
    pub fn line(&self) -> String {
        let (hours, minutes, seconds) = (self.at / 3600, self.at / 60 % 60, self.at % 60);
        let level = match self.level {
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        };
        let again = match self.count {
            0 | 1 => String::new(),
            count => format!(" (×{count})"),
        };
        let (area, text) = (self.area, &self.text);
        format!("+{hours:02}:{minutes:02}:{seconds:02} {level} {area}: {text}{again}")
    }
}

#[derive(Debug, Default)]
pub struct Log {
    entries: VecDeque<Entry>,
    /// Pushed out by newer ones.
    dropped: u32,
    /// Another one after each change.
    version: u32,
}

impl Log {
    pub const fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            dropped: 0,
            version: 0,
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    pub fn dropped(&self) -> u32 {
        self.dropped
    }

    fn record(&mut self, at: u64, level: Level, area: &'static str, text: &str) {
        self.version = self.version.wrapping_add(1);
        let text = cut(text);
        if let Some(last) = self.entries.back_mut()
            && (last.level, last.area, last.text.as_str()) == (level, area, text)
        {
            last.count = last.count.saturating_add(1);
            last.at = at;
            return;
        }
        if self.entries.len() == MOST {
            self.entries.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.entries.push_back(Entry {
            at,
            level,
            area,
            text: text.to_owned(),
            count: 1,
        });
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.dropped = 0;
        self.version = self.version.wrapping_add(1);
    }
}

/// Only between words, because half a token might not look like one.
fn cut(text: &str) -> &str {
    let Some((end, _)) = text.char_indices().nth(LONGEST) else {
        return text;
    };
    let start = &text[..end];
    let space = start.rfind(char::is_whitespace);
    space.map_or("(one long word removed)", |space| &start[..space])
}

/// What was asked of the server, if that is a word of ours. An address can have an ID or a
/// key in it.
fn subject(path: &str) -> &str {
    let plain = |name: &&str| {
        name.bytes()
            .all(|b| b.is_ascii_lowercase() || b"._-/".contains(&b))
    };
    path.strip_prefix("/v2/")
        .filter(plain)
        .unwrap_or("something at an address")
}

/// `status` is missing if nothing answered.
fn request(path: &str, status: Option<u16>) -> Option<(Level, String)> {
    let level = match status {
        Some(200..=399) => return None,
        // Nobody is signed in, which is no fault.
        Some(401) => Level::Info,
        Some(400..=499) => Level::Warning,
        _ => Level::Error,
    };
    let said = status.map_or_else(|| "no answer".into(), |status| status.to_string());
    Some((level, format!("{}: {said}", subject(path))))
}

#[cfg(target_family = "wasm")]
mod page {
    use super::{Level, Log, request};
    use std::cell::RefCell;
    use wasm_bindgen::{JsCast, closure::Closure};
    use web_sys::{ErrorEvent, Event, PromiseRejectionEvent, window};

    /// Where the client's code failed, for the page after a reload. It names a line of the
    /// source and nothing else.
    const STOPPED: &str = "aulora.stopped";

    thread_local! {
        static LOG: RefCell<Log> = const { RefCell::new(Log::new()) };
    }

    /// Say what failed and why in general terms.
    pub fn record(level: Level, area: &'static str, text: &str) {
        let clock = window().and_then(|window| window.performance());
        let at = clock.map_or(0., |clock| clock.now() / 1000.) as u64;
        LOG.with(|log| {
            // Nothing that is logged may stop the client.
            if let Ok(mut log) = log.try_borrow_mut() {
                log.record(at, level, area, text);
            }
        });
    }

    pub(crate) fn answered(path: &str, status: Option<u16>) {
        if let Some((level, text)) = request(path, status) {
            record(level, "request", &text);
        }
    }

    pub fn read<T>(look: impl FnOnce(&Log) -> T) -> T {
        LOG.with(|log| look(&log.borrow()))
    }

    /// Another number after each change.
    pub fn version() -> u32 {
        read(|log| log.version)
    }

    pub fn clear() {
        LOG.with(|log| log.borrow_mut().clear());
    }

    pub(crate) fn stopped(place: &str) {
        if let Some(Ok(Some(storage))) = window().map(|window| window.session_storage()) {
            let _ = storage.set_item(STOPPED, place);
        }
    }

    /// Hears what nobody caught, for as long as the page is open.
    pub(crate) fn listen() {
        let Some(window) = window() else { return };
        if let Ok(Some(storage)) = window.session_storage()
            && let Ok(Some(place)) = storage.get_item(STOPPED)
        {
            let _ = storage.remove_item(STOPPED);
            let text = format!("Aulora stopped on the page before this one, at {place}");
            record(Level::Error, "client", &text);
        }
        let hear = Closure::<dyn FnMut(Event)>::new(|event: Event| {
            let text = if let Some(error) = event.dyn_ref::<ErrorEvent>() {
                error.message()
            } else if let Some(refused) = event.dyn_ref::<PromiseRejectionEvent>() {
                let reason = refused.reason();
                let error = reason.dyn_ref::<js_sys::Error>();
                let said = error.map(|error| format!("{}: {}", error.name(), error.message()));
                // Anything else can hold whatever somebody wrote.
                said.unwrap_or_else(|| "a promise failed without an error".into())
            } else {
                return;
            };
            record(Level::Error, "page", &text);
        });
        for name in ["error", "unhandledrejection"] {
            let hear = hear.as_ref().unchecked_ref();
            let _ = window.add_event_listener_with_callback(name, hear);
        }
        hear.forget();
    }
}
#[cfg(target_family = "wasm")]
pub(crate) use page::{answered, listen, stopped};
#[cfg(target_family = "wasm")]
pub use page::{clear, read, record, version};

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_client_log::redact;

    fn lines(log: &Log) -> Vec<String> {
        log.entries().map(Entry::line).collect()
    }

    #[test]
    fn what_happens_again_is_one_line_and_old_ones_go() {
        let mut log = Log::new();
        log.record(1, Level::Info, "connection", "offline");
        log.record(3_725, Level::Info, "connection", "offline");
        log.record(3_726, Level::Error, "connection", "offline");
        assert_eq!(
            lines(&log),
            [
                "+01:02:05 info connection: offline (×2)",
                "+01:02:06 error connection: offline"
            ]
        );
        let before = log.version;
        for n in 0..MOST {
            log.record(9_000, Level::Warning, "page", &format!("Fault {n}"));
        }
        assert_ne!(log.version, before);
        assert_eq!((log.entries().count(), log.dropped()), (MOST, 2));
        assert!(lines(&log)[0].ends_with("Fault 0"));
        log.clear();
        assert_eq!((log.entries().count(), log.dropped()), (0, 0));
    }

    #[test]
    fn a_long_text_is_cut_between_words() {
        let long = format!("{} secret", "wörd ".repeat(100));
        assert!(cut(&long).chars().count() < LONGEST);
        assert!(cut(&long).ends_with("wörd"));
        assert_eq!(cut(&"x".repeat(LONGEST + 1)), "(one long word removed)");
        assert_eq!(cut("short"), "short");
    }

    #[test]
    fn a_request_is_named_only_in_words_of_ours() {
        let said = |path, status| request(path, status).map(|(_, text)| text);
        assert_eq!(said("/v2/query/chat.unread", Some(200)), None);
        assert_eq!(
            said("/v2/query/chat.unread", Some(503)).unwrap(),
            "query/chat.unread: 503"
        );
        assert_eq!(
            said("/v2/query/chat.unread", None).unwrap(),
            "query/chat.unread: no answer"
        );
        for path in ["/v2/files/01a2bcd58c9b", "https://a.example/key", "/v2/x?y"] {
            assert_eq!(
                said(path, Some(404)).unwrap(),
                "something at an address: 404"
            );
        }
        let level = |status| request("/v2/query/x", status).unwrap().0;
        assert_eq!(level(Some(401)), Level::Info);
        assert_eq!(level(Some(403)), Level::Warning);
        assert_eq!(level(None), Level::Error);
    }

    /// What is taken out later must leave these readable.
    #[test]
    fn cleaning_leaves_our_own_words() {
        for text in [
            "+00:00:07 error request: query/chat.unread: no answer",
            "+00:00:07 warning command: command/notes.update: Conflict (×3)",
            "+00:00:07 error client: Aulora stopped on the page before this one, at \
             features/chat/src/room.rs:42:7",
        ] {
            assert_eq!(redact(text), text);
        }
    }
}
