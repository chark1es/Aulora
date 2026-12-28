//! What a client's log should leave out.

use log::{Level, Log, Metadata, Record};

/// Cuts out every token, and the password of a TURN server.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Every token is a JWT, and the header of each starts with `{"`.
    while let Some(at) = rest.find("eyJ") {
        out.push_str(&rest[..at]);
        out.push_str("[token]");
        let token = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        rest = rest[at..].trim_start_matches(token);
    }
    out.push_str(rest);
    for name in ["credential: \"", "password: \""] {
        let mut from = 0;
        while let Some(at) = out[from..].find(name) {
            let start = from + at + name.len();
            let end = out[start..].find('"').map_or(out.len(), |end| start + end);
            out.replace_range(start..end, "[secret]");
            from = start;
        }
    }
    out
}

/// The most that a crate below us may log, and `None` for everything else.
fn limit(target: &str) -> Option<Level> {
    // It names every packet problem and codec that it considers.
    if target.starts_with("libwebrtc") {
        return Some(Level::Warn);
    }
    // At debug it prints whole messages, with the relay's password in them.
    ["livekit", "tungstenite", "tokio_tungstenite"]
        .iter()
        .any(|name| target.starts_with(name))
        .then_some(Level::Info)
}

/// Wraps a client's own logger. It passes only warnings and errors from
/// libwebrtc and nothing below info from LiveKit's SDK, and cuts tokens and
/// passwords out of what both say.
///
/// A program has one logger, which it chooses itself, so a library can't filter
/// for it. Every client installs its logger inside this one.
pub struct Quiet<L>(pub L);

impl<L: Log> Log for Quiet<L> {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        limit(metadata.target()).is_none_or(|most| metadata.level() <= most)
            && self.0.enabled(metadata)
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if limit(record.target()).is_none() {
            self.0.log(record);
            return;
        }
        let text = redact(&record.args().to_string());
        self.0.log(
            &Record::builder()
                .metadata(record.metadata().clone())
                .args(format_args!("{text}"))
                .module_path(record.module_path())
                .file(record.file())
                .line(record.line())
                .build(),
        );
    }

    fn flush(&self) {
        self.0.flush();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Lines(Mutex<Vec<String>>);
    impl Log for Lines {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &Record<'_>) {
            let line = format!("{} {} {}", record.level(), record.target(), record.args());
            self.0.lock().unwrap().push(line);
        }
        fn flush(&self) {}
    }

    /// Assembled here, so that nothing in the source looks like a token.
    fn token() -> String {
        ["eyJhbGciOiJub25lIn0", "eyJzdWIiOiJhIn0", "c2ln-_"].join(".")
    }

    #[test]
    fn the_crates_below_say_less_and_nothing_secret() {
        let logger = Quiet(Lines::default());
        let token = token();
        for target in ["libwebrtc", "livekit::room", "aulora_app"] {
            for level in [Level::Warn, Level::Info, Level::Debug] {
                logger.log(
                    &Record::builder()
                        .level(level)
                        .target(target)
                        .args(format_args!("{token}"))
                        .build(),
                );
            }
        }
        let lines = logger.0.0.into_inner().unwrap();
        assert_eq!(
            lines,
            [
                "WARN libwebrtc [token]".to_owned(),
                "WARN livekit::room [token]".to_owned(),
                "INFO livekit::room [token]".to_owned(),
                // The app's own lines are its own business.
                format!("WARN aulora_app {token}"),
                format!("INFO aulora_app {token}"),
                format!("DEBUG aulora_app {token}"),
            ]
        );
    }

    #[test]
    fn tokens_and_passwords_are_cut_out() {
        let token = token();
        assert_eq!(
            redact(&format!("a ws://x/rtc?access_token={token}&b=1 {token}")),
            "a ws://x/rtc?access_token=[token]&b=1 [token]"
        );
        assert_eq!(
            redact("IceServer { username: \"u\", credential: \"p\" }, password: \"q\""),
            "IceServer { username: \"u\", credential: \"[secret]\" }, password: \"[secret]\""
        );
        assert_eq!(redact("nothing to hide"), "nothing to hide");
    }
}
