//! A bounded log of what went wrong on this device, for troubleshooting also
//! before signing in. It stays in memory until someone copies or exports it.
//! Never record message text, names or credentials. As a second line of
//! defence, [`redact`] runs on every entry and again on every report.
use super::*;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

mod redact;
mod view;
pub use redact::redact;
pub(super) use view::DiagnosticsFeature;

const MAX_ENTRIES: usize = 500;
/// Longer entries are cut, so one error can't push out all the others.
const MAX_LENGTH: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warning,
    Error,
}
impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    /// Since the app started. The wall clock would tell more than is needed.
    at: Duration,
    level: Level,
    /// The part of the app, such as `sync`.
    area: &'static str,
    message: String,
    /// How many times in a row it happened.
    count: u32,
}

impl Entry {
    fn line(&self) -> String {
        let seconds = self.at.as_secs();
        let repeated = if self.count > 1 {
            format!(" (×{})", self.count)
        } else {
            String::new()
        };
        format!(
            "+{:02}:{:02}:{:02} {} {}: {}{repeated}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60,
            self.level.name(),
            self.area,
            self.message
        )
    }
}

#[derive(Default)]
struct Log {
    entries: VecDeque<Entry>,
    /// Entries pushed out by newer ones.
    dropped: u64,
    /// Changes with every entry, so a view knows when to redraw.
    version: u64,
}

impl Log {
    const fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            dropped: 0,
            version: 0,
        }
    }

    fn record(&mut self, at: Duration, level: Level, area: &'static str, message: &str) {
        self.version += 1;
        // Cut first, so a huge message costs little, but only between words:
        // half a token might not look like one.
        let mut message = message;
        if let Some((end, _)) = message.char_indices().nth(MAX_LENGTH) {
            let cut = &message[..end];
            message = cut
                .rfind(char::is_whitespace)
                .map_or("(one long word removed)", |space| &cut[..space]);
        }
        let message = redact(message).replace(['\n', '\r'], " ");
        if let Some(last) = self.entries.back_mut()
            && (last.level, last.area, &last.message) == (level, area, &message)
        {
            last.count = last.count.saturating_add(1);
            last.at = at;
            return;
        }
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_front();
            self.dropped += 1;
        }
        self.entries.push_back(Entry {
            at,
            level,
            area,
            message,
            count: 1,
        });
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.dropped = 0;
        self.version += 1;
    }

    /// What Copy and Export give out. `state` describes the windows.
    fn report(&self, state: &str) -> String {
        let mut report = format!(
            "Aulora diagnostics\nVersion {} on {} {}\n\
             Removed: message text, names, addresses, links, file paths, IDs and keys\n\n{state}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
        );
        if self.dropped > 0 {
            report.push_str(&format!("{} older entries dropped\n", self.dropped));
        }
        for entry in &self.entries {
            report.push_str(&entry.line());
            report.push('\n');
        }
        redact(&report)
    }
}

/// Errors can come from any thread.
static LOG: Mutex<Log> = Mutex::new(Log::new());

fn log<R>(f: impl FnOnce(&mut Log) -> R) -> R {
    // A panic while logging leaves an entry short at worst.
    f(&mut LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

fn uptime() -> Duration {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

/// Adds an entry. Say what failed and why in general terms.
pub fn record(level: Level, area: &'static str, message: impl AsRef<str>) {
    let at = uptime();
    log(|log| log.record(at, level, area, message.as_ref()));
}

/// The report for a crash file, without any window's state.
pub fn crash_report() -> String {
    log(|log| log.report("Windows: unknown, written while crashing"))
}

impl Shell {
    /// Panes and sync, without a title, an ID or a server's name.
    fn diagnostic_state(&self, w: &Window, cx: &App) -> String {
        let size = w.viewport_size();
        let width = self.width(w);
        let columns = self.columns(width);
        let mut state = format!(
            "Window {:.0}×{:.0}, scale {}, text {:.0}%, full screen {}\n\
             Renderer {}\nServer {} of {}\nPanes {}{}\n",
            size.width.as_f32(),
            size.height.as_f32(),
            w.scale_factor(),
            zoom() * 100.,
            w.is_fullscreen(),
            w.gpu_specs()
                .map_or("unknown".into(), |gpu| gpu.device_name),
            self.server + 1,
            self.profile.read(cx).servers.len(),
            columns.count,
            if columns.collapsed(width) {
                ", folded"
            } else {
                ""
            },
        );
        for (index, (pane, width)) in columns.iter().enumerate() {
            let leaf = self.workspace.root().leaf(pane).unwrap();
            let kind = |tab: &Tab| {
                features::route_of(self.views.routes[tab]).map_or("unknown".into(), |route| {
                    let kind = route.kind().unwrap_or("home");
                    format!("{}/{kind}", route.feature())
                })
            };
            state.push_str(&format!(
                "  {}{}: {width:.0} wide, {} tabs, showing {}\n",
                index + 1,
                if pane == self.workspace.focused() {
                    ", focused"
                } else {
                    ""
                },
                leaf.tabs().len(),
                kind(&leaf.active()),
            ));
        }
        state.push_str("Sync ");
        state.push_str(&self.sync_state());
        state.push('\n');
        state
    }

    /// What Copy and Export hand over, for this window.
    pub(super) fn diagnostic_report(&self, w: &Window, cx: &App) -> String {
        let state = self.diagnostic_state(w, cx);
        log(|log| log.report(&state))
    }
}

#[cfg(test)]
mod tests;
