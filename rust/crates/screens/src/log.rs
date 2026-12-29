//! What went wrong on this phone, for someone who reports it. It lasts until the app ends, and
//! nothing sends it anywhere.
//!
//! Nothing private can get in, because there is no way to write a text of one's own: an entry
//! has words that stand in the app's code, the name of a question or command, and a number.
//! A server's explanation can name people, so only its code is kept. Accounts are numbered.

use std::collections::{BTreeMap, VecDeque};

use aulora_account::{Do, Event, Now};
use aulora_api::{Code, Server};
use aulora_api_client::Gate;
use serde::Deserialize;

/// As many as 1.x kept.
const MOST: usize = 200;
/// Requests without an answer yet. More than ever wait at once.
const WAITING: usize = 500;

/// One thing that went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Names it while it is there.
    pub id: i64,
    /// By this phone's clock, in Unix milliseconds.
    pub at: i64,
    pub what: &'static str,
    /// The name of a question or command, or the beginning of an address on the server.
    pub about: String,
    pub code: Option<i64>,
}

impl Entry {
    /// Everything but the time.
    pub fn detail(&self) -> String {
        let code = self.code.map(|code| format!("code {code}"));
        let parts = [Some(self.about.clone()), code].into_iter().flatten();
        let parts = parts.filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join(", ")
    }
}

#[derive(Default)]
pub(crate) struct Log {
    /// What the app runs on, and which version it is, once it has said so.
    platform: String,
    version: String,
    entries: VecDeque<Entry>,
    last: i64,
    /// How many there was no room for.
    dropped: usize,
    /// What each request is about, until it is answered.
    requests: BTreeMap<u64, String>,
    commands: BTreeMap<String, String>,
}

/// The part of an address that is the same for everybody.
fn place(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let is_plain = |part: &&str| {
        let plain = |c: char| c.is_ascii_lowercase() || c == '_' || c == '.' || c == '-';
        *part == "v2" || (part.len() < 32 && part.chars().all(plain))
    };
    let parts = path.split('/').filter(|part| !part.is_empty());
    let parts: Vec<&str> = parts.take_while(is_plain).collect();
    match parts[..] {
        // A question or a command is known by its name alone.
        ["v2", "query", name] => name.to_owned(),
        ["v2", "auth", ..] => parts.join("/"),
        // What follows elsewhere can be somebody's.
        _ => parts[..parts.len().min(2)].join("/"),
    }
}

/// Commands have names such as `people.set_bio`. Anything else isn't from this app.
fn name(name: &str) -> String {
    let plain = |c: char| c.is_ascii_alphabetic() || c == '_' || c == '.';
    if name.len() <= 64 && name.chars().all(plain) {
        name.to_owned()
    } else {
        "unknown".to_owned()
    }
}

fn why(code: Code) -> &'static str {
    match code {
        Code::Invalid => "The server found something wrong with it",
        Code::SignInRequired => "The session is over",
        Code::Denied => "Not allowed",
        Code::ConfirmRequired => "The server asked for a password or code",
        Code::NotFound => "Not there",
        Code::Conflict => "It lost to another change",
        Code::Expired => "It came too late",
        Code::RateLimited => "Too much at once",
        Code::Unavailable => "The server couldn’t answer",
    }
}

/// The two things that are read of a frame that leaves.
#[derive(Deserialize)]
struct Command {
    op: String,
    name: String,
}

/// The one thing that is read of a refusal.
#[derive(Deserialize)]
struct Refused {
    code: Code,
}

impl Log {
    pub fn new(platform: &str) -> Self {
        Self {
            platform: platform.to_owned(),
            ..Self::default()
        }
    }

    pub fn version(&mut self, version: &str) {
        version.clone_into(&mut self.version);
    }

    pub fn add(&mut self, what: &'static str, about: String, code: Option<i64>, now: Now) {
        self.last += 1;
        self.entries.push_back(Entry {
            id: self.last,
            at: now.unix,
            what,
            about,
            code,
        });
        if self.entries.len() > MOST {
            self.entries.pop_front();
            self.dropped += 1;
        }
    }

    /// The newest first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().rev()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.dropped = 0;
    }

    /// Remembers what leaves by its name, so that a failure can say what it was about.
    pub fn sent(&mut self, out: &[Do]) {
        for one in out {
            match one {
                Do::Send { ticket, ask, .. } => {
                    self.requests.insert(*ticket, place(&ask.path));
                }
                Do::Put { ticket, path, .. } | Do::Fetch { ticket, path, .. } => {
                    self.requests.insert(*ticket, place(path));
                }
                Do::Frame { text, .. } => {
                    if let Ok(command) = serde_json::from_str::<Command>(text) {
                        self.commands.insert(command.op, name(&command.name));
                    }
                }
                _ => {}
            }
        }
        while self.requests.len() > WAITING {
            self.requests.pop_first();
        }
        while self.commands.len() > WAITING {
            self.commands.pop_first();
        }
    }

    /// Something happened. Only what went wrong is kept.
    pub fn heard(&mut self, event: &Event, now: Now) {
        match event {
            Event::Replied {
                ticket,
                reply,
                refused,
            } => {
                let about = self.requests.remove(ticket).unwrap_or_default();
                let Some(reply) = reply else {
                    let what = if refused.is_some() {
                        "The server’s certificate was refused"
                    } else {
                        "Nobody answered"
                    };
                    self.add(what, about, None, now);
                    return;
                };
                if reply.status >= 400 {
                    let refused = serde_json::from_str::<Refused>(&reply.body);
                    let what = refused.map_or("An answer that isn’t from Aulora", |refused| {
                        why(refused.code)
                    });
                    self.add(what, about, Some(reply.status.into()), now);
                }
            }
            Event::Fetched { ticket, status, .. } => {
                let about = self.requests.remove(ticket).unwrap_or_default();
                if !(200..300).contains(status) {
                    self.add("A file didn’t load", about, Some((*status).into()), now);
                }
            }
            Event::Received { frame, .. } => match frame {
                Server::Done { op, .. } => {
                    self.commands.remove(op.as_str());
                }
                Server::Failed { op, error } => {
                    let about = self.commands.remove(op.as_str()).unwrap_or_default();
                    self.add(why(error.code), about, None, now);
                }
                Server::Invalid => {
                    self.add(
                        "The server couldn’t read a message",
                        String::new(),
                        None,
                        now,
                    );
                }
                _ => {}
            },
            Event::Checked { gate, refused, .. } => {
                let what = match gate {
                    Gate::Open(_) => return,
                    Gate::OldServer => "The server has an older version",
                    Gate::OldClient { .. } => "This app is too old for the server",
                    Gate::Offline if refused.is_some() => "The server’s certificate was refused",
                    Gate::Offline => "Can’t reach the server",
                    Gate::Unknown => "No Aulora server at this address",
                };
                self.add(what, String::new(), None, now);
            }
            Event::Closed { refused, .. } => {
                let what = if refused.is_some() {
                    "The server’s certificate was refused"
                } else {
                    "The connection ended"
                };
                self.add(what, String::new(), None, now);
            }
            Event::Unauthorized { .. } => {
                self.add("The server ended a session", String::new(), None, now);
            }
            Event::Saved { kept: false, .. } => {
                self.add("A sign-in couldn’t be saved", String::new(), None, now);
            }
            Event::Recalled(Err(_)) => {
                self.add(
                    "The saved sign-ins can’t be opened",
                    String::new(),
                    None,
                    now,
                );
            }
            Event::Saved { .. } | Event::Recalled(Ok(_)) | Event::Woke(_) => {}
        }
    }

    /// All of it as a text to send to someone.
    pub fn report(&self, now: i64) -> String {
        let mut lines = vec![
            format!("Error log of Aulora {} on {}", self.version, self.platform),
            format!("Copied {}", utc(now)),
            "What I did, and what happened: ".to_owned(),
            String::new(),
        ];
        if self.dropped > 0 {
            lines.push(format!("{} older entries are gone.", self.dropped));
        }
        lines.extend(self.entries.iter().map(|entry| {
            let detail = entry.detail();
            let detail = if detail.is_empty() {
                detail
            } else {
                format!(" ({detail})")
            };
            format!("{} {}{detail}", utc(entry.at), entry.what)
        }));
        lines.join("\n")
    }
}

/// Such as `2026-12-28 14:05:09 UTC`.
fn utc(at: i64) -> String {
    let seconds = at.div_euclid(1000);
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Howard Hinnant's `civil_from_days`, whose years begin in March.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (
        day - (153 * month + 2) / 5 + 1,
        if month < 10 { month + 3 } else { month - 9 },
    );
    let year = year + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

#[cfg(test)]
mod tests {
    use aulora_account::Ask;
    use aulora_api::{Failure, Id};
    use aulora_api_client::{Origin, Reply, Secret, sign_in::Method};

    use super::*;

    const NOW: Now = Now {
        ticks: 0,
        unix: 1_800_000_000_000,
    };

    fn send(ticket: u64, path: &str) -> Do {
        Do::Send {
            ticket,
            origin: Origin::parse("https://chat.example.org").unwrap(),
            token: Some(Secret::new("t0ken")),
            ask: Ask {
                method: Method::Post,
                path: path.into(),
                body: Some(Secret::new(r#"{"password":"hunter2"}"#)),
            },
        }
    }

    fn refused(ticket: u64) -> Event {
        Event::Replied {
            ticket,
            reply: Some(Reply {
                status: 403,
                body: r#"{"code":"denied","message":"Mira may not see secret-plans."}"#.into(),
            }),
            refused: None,
        }
    }

    #[test]
    fn a_failure_says_what_it_was_about_and_nothing_private() {
        let mut log = Log::new("android");
        log.version("2.0.0");
        log.sent(&[
            send(1, "/v2/query/people.profile"),
            send(2, "/v2/attachments/mira/original/0"),
            Do::Frame {
                socket: 1,
                text: r#"{"type":"command","op":"o1","name":"chat.send","args":{"body":"hello Theo"}}"#
                    .into(),
            },
        ]);
        log.heard(&refused(1), NOW);
        log.heard(&refused(2), NOW);
        let error = Failure {
            code: Code::Conflict,
            message: "Theo was faster.".into(),
            retry_after_ms: None,
        };
        let frame = Server::Failed {
            op: Id::new("o1").unwrap(),
            error,
        };
        log.heard(&Event::Received { socket: 1, frame }, NOW);
        let report = log.report(NOW.unix);
        for there in [
            "Error log of Aulora 2.0.0 on android",
            "2027-01-15 08:00:00 UTC Not allowed (people.profile, code 403)",
            "Not allowed (v2/attachments, code 403)",
            "It lost to another change (chat.send)",
        ] {
            assert!(report.contains(there), "{there} isn’t in {report}");
        }
        let lower = report.to_lowercase();
        for secret in [
            "mira",
            "theo",
            "plans",
            "hello",
            "t0ken",
            "hunter2",
            "example.org",
        ] {
            assert!(!lower.contains(secret), "{secret}");
        }
    }

    #[test]
    fn it_stays_small_and_says_what_is_gone() {
        let mut log = Log::default();
        for _ in 0..MOST + 3 {
            let over = Event::Unauthorized {
                socket: 1,
                reason: None,
            };
            log.heard(&over, NOW);
        }
        assert_eq!(log.len(), MOST);
        // The newest is what someone looks for.
        assert_eq!(log.entries().next().unwrap().id, MOST as i64 + 3);
        assert!(log.report(0).contains("3 older entries are gone."));
        log.clear();
        assert_eq!(log.len(), 0);
        assert!(!log.report(0).contains("gone"));
    }

    #[test]
    fn a_good_answer_leaves_no_trace() {
        let mut log = Log::default();
        log.sent(&[send(1, "/v2/query/identity.me")]);
        let reply = Some(Reply {
            status: 200,
            body: "{}".into(),
        });
        log.heard(
            &Event::Replied {
                ticket: 1,
                reply,
                refused: None,
            },
            NOW,
        );
        assert_eq!(log.len(), 0);
        assert!(log.requests.is_empty());
    }

    #[test]
    fn the_time_is_written_in_one_way_for_everybody() {
        for (at, text) in [
            (0, "1970-01-01 00:00:00 UTC"),
            (951_782_400_000, "2000-02-29 00:00:00 UTC"),
            (1_798_466_709_999, "2026-12-28 14:05:09 UTC"),
        ] {
            assert_eq!(utc(at), text);
        }
    }
}
