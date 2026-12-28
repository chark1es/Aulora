//! What the SDK and the engine log, for a run that failed.
//!
//! Warnings go to standard error. With `M0E_LOG_FILE` set, everything down to
//! debug also goes to that file. That includes libwebrtc's, which clients leave out
//! but which says why a connection failed. Tokens are cut out of both.

use std::{
    fs::{File, OpenOptions},
    io::Write,
    sync::Mutex,
};

use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::control::now_ms;

struct Logger {
    file: Option<Mutex<File>>,
}

/// Cuts out every token, and the password of a TURN server.
fn redact(text: &str) -> String {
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

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Warn || self.file.is_some()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let day = now_ms() % 86_400_000;
        let line = format!(
            "{:02}:{:02}:{:02}.{:03} {:5} {} {}",
            day / 3_600_000,
            day / 60_000 % 60,
            day / 1_000 % 60,
            day % 1_000,
            record.level(),
            record.target(),
            redact(&record.args().to_string())
        );
        if record.level() <= Level::Warn {
            eprintln!("{line}");
        }
        if let Some(file) = &self.file {
            let mut file = file.lock().unwrap_or_else(|broken| broken.into_inner());
            let _ = writeln!(file, "{line}");
        }
    }

    fn flush(&self) {}
}

pub fn start() -> Result<(), String> {
    let file = match std::env::var_os("M0E_LOG_FILE") {
        Some(path) => Some(Mutex::new(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?,
        )),
        None => None,
    };
    log::set_max_level(match file {
        Some(_) => LevelFilter::Debug,
        None => LevelFilter::Warn,
    });
    log::set_boxed_logger(Box::new(Logger { file })).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn tokens_never_reach_a_log() {
        // Assembled here, so that nothing in the source looks like a token.
        let token = ["eyJhbGciOiJub25lIn0", "eyJzdWIiOiJhIn0", "c2ln-_"].join(".");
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
