//! What a client's log should leave out.

use log::{Level, Log, Metadata, Record};

/// Wraps a client's own logger and lets through only warnings and errors of
/// libwebrtc, which otherwise logs every packet problem and codec it considers.
///
/// A program has one logger, which it chooses itself, so a library can't filter
/// for it. Every client installs its logger inside this one.
pub struct Quiet<L>(pub L);

impl<L: Log> Log for Quiet<L> {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let native = metadata.target().starts_with("libwebrtc");
        (!native || metadata.level() <= Level::Warn) && self.0.enabled(metadata)
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            self.0.log(record);
        }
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
            let line = format!("{} {}", record.level(), record.target());
            self.0.lock().unwrap().push(line);
        }
        fn flush(&self) {}
    }

    #[test]
    fn libwebrtc_only_warns() {
        let logger = Quiet(Lines::default());
        for target in ["libwebrtc", "livekit::room"] {
            for level in [Level::Error, Level::Warn, Level::Info, Level::Debug] {
                logger.log(&Record::builder().level(level).target(target).build());
            }
        }
        let lines = logger.0.0.into_inner().unwrap();
        assert_eq!(
            lines,
            [
                "ERROR libwebrtc",
                "WARN libwebrtc",
                "ERROR livekit::room",
                "WARN livekit::room",
                "INFO livekit::room",
                "DEBUG livekit::room",
            ]
        );
    }
}
