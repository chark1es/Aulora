//! Reading transcripts: which ones there are, the lines of one as turns of a talk, and
//! what can be done about each. How a voice gets into one is in
//! [`scribe`](crate::scribe).
use aulora_api::{
    Id, read,
    transcripts::{
        Library, Line, LiveTranscript, MAX_ITEM, MAX_ITEMS, MAX_OVERVIEW, MAX_RETENTION_DAYS,
        ModelStatus, Service, Summary, SummaryStatus, Transcript, TranscriptChange,
        TranscriptDetail, TranscriptStatus,
    },
};
use serde_json::Value;
use std::collections::BTreeSet;

/// The stream with the newest ones.
pub const LIBRARY: &str = "transcripts";
/// Say this in every transcript. Who said nothing isn't told from who isn't in it.
pub const WHO_IS_MISSING: &str = "Whoever joined with a phone app, or kept their voice out, isn’t \
     written down here. A machine wrote this, so names and words can be wrong.";
/// The longest silence within one turn.
const GAP_MS: i64 = 8_000;
const MINUTE: i64 = 60_000;
/// Then nobody writes a summary any more.
const LOST_MS: i64 = 10 * MINUTE;

/// The stream with the newest lines of one.
#[must_use]
pub fn stream(transcript: &Id) -> String {
    format!("transcript:{transcript}")
}

/// The newest transcripts, and older ones that were asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shelf {
    transcripts: Vec<Transcript>,
    service: Option<Service>,
}

impl Shelf {
    /// Takes the snapshot of [`LIBRARY`]. False if this app is too old to read it.
    pub fn begin(&mut self, data: &Value) -> bool {
        let Some(library) = read::<Library>(data) else {
            return false;
        };
        self.transcripts = library.transcripts;
        self.service = Some(library.service);
        true
    }

    /// Takes one event of [`LIBRARY`]. False if it was about something else.
    pub fn hear(&mut self, kind: &str, data: &Value) -> bool {
        match kind {
            "transcript" => {
                let Some(TranscriptChange { id, transcript }) = read(data) else {
                    return false;
                };
                self.transcripts.retain(|one| one.id != id);
                self.extend(transcript.into_iter().collect());
            }
            "service" => match read(data) {
                Some(service) => self.service = Some(service),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// Takes older ones. What is known already is newer than an answer.
    pub fn extend(&mut self, more: Vec<Transcript>) {
        for one in more {
            if self.get(&one.id).is_none() {
                self.transcripts.push(one);
            }
        }
        let newest_first = |one: &Transcript| (-one.started_at, one.id.to_string());
        self.transcripts.sort_by_cached_key(newest_first);
    }

    /// The newest first.
    #[must_use]
    pub fn all(&self) -> &[Transcript] {
        &self.transcripts
    }

    #[must_use]
    pub fn get(&self, id: &Id) -> Option<&Transcript> {
        self.transcripts.iter().find(|one| one.id == *id)
    }

    #[must_use]
    pub fn service(&self) -> Option<&Service> {
        self.service.as_ref()
    }
}

/// Whether what a transcript is called has all of these words, whatever their case. The
/// title or the channel is enough, because people remember one of them.
#[must_use]
pub fn is_called(title: &str, channel: Option<&str>, wanted: &str) -> bool {
    let names = [title, channel.unwrap_or_default()].map(str::to_lowercase);
    let wanted = wanted.to_lowercase();
    let has = |word: &str| names.iter().any(|name| name.contains(word));
    wanted.split_whitespace().all(has)
}

/// What one speaker says without a long pause.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn<'a> {
    pub name: &'a str,
    pub is_guest: bool,
    pub start_ms: i64,
    /// The recognized parts. Each can be corrected.
    pub lines: Vec<&'a Line>,
}

/// One transcript that somebody reads, also while the call goes on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    transcript: Option<Transcript>,
    lines: Vec<Line>,
    /// What the stream has said since the last page was asked for. That page can have been read
    /// before.
    newer: BTreeSet<Id>,
}

impl Reading {
    /// Takes the snapshot of [`stream`]. It has only the newest lines, so those that are
    /// here already stay.
    pub fn begin(&mut self, data: &Value) -> bool {
        let Some(live) = read::<LiveTranscript>(data) else {
            return false;
        };
        self.transcript = Some(live.transcript);
        self.add_newer(live.lines);
        true
    }

    /// Takes one event of [`stream`]. False if it was about something else.
    pub fn hear(&mut self, kind: &str, data: &Value) -> bool {
        match kind {
            "line" => match read(data) {
                Some(line) => self.add_newer(vec![line]),
                None => return false,
            },
            "transcript" => match read(data) {
                Some(transcript) => self.transcript = Some(transcript),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// Say this whenever a page is asked for, right before it. [`Reading::add_page`] takes the
    /// answer.
    pub fn asks(&mut self) {
        self.newer.clear();
    }

    /// Takes a page with everything that was said, or a part of it. What the stream has said about
    /// a line meanwhile, such as a correction, stays.
    pub fn add_page(&mut self, mut lines: Vec<Line>) {
        lines.retain(|line| !self.newer.contains(&line.id));
        self.add(lines);
    }

    fn add_newer(&mut self, lines: Vec<Line>) {
        self.newer.extend(lines.iter().map(|line| line.id.clone()));
        self.add(lines);
    }

    /// Adds or replaces lines. The words of two people can arrive in another order than
    /// they were said.
    fn add(&mut self, lines: Vec<Line>) {
        for line in lines {
            match self.lines.iter_mut().find(|one| one.id == line.id) {
                Some(known) => *known = line,
                None => self.lines.push(line),
            }
        }
        // Those that began at the same moment stay as they came.
        self.lines.sort_by_key(|line| line.start_ms);
    }

    #[must_use]
    pub fn transcript(&self) -> Option<&Transcript> {
        self.transcript.as_ref()
    }

    #[must_use]
    pub fn turns(&self) -> Vec<Turn<'_>> {
        let mut turns: Vec<Turn> = vec![];
        let mut last: Option<&Line> = None;
        for line in self
            .lines
            .iter()
            .filter(|line| !line.text.trim().is_empty())
        {
            let goes_on = last.is_some_and(|last| {
                last.speaker == line.speaker && line.start_ms - last.end_ms <= GAP_MS
            });
            last = Some(line);
            match turns.last_mut().filter(|_| goes_on) {
                Some(turn) => turn.lines.push(line),
                None => turns.push(Turn {
                    name: &line.name,
                    is_guest: line.speaker.starts_with("guest:"),
                    start_ms: line.start_ms,
                    lines: vec![line],
                }),
            }
        }
        turns
    }
}

/// Such as "12 min". A running one has no length yet.
#[must_use]
pub fn length(transcript: &Transcript) -> String {
    let Some(ended_at) = transcript.ended_at else {
        return "Running now".into();
    };
    let minutes = (ended_at - transcript.started_at).max(0) / MINUTE;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "Under a minute".into(),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// When something was said, from the start, as `1:02:03` or `2:03`.
#[must_use]
pub fn at(start_ms: i64) -> String {
    let seconds = start_ms.max(0) / 1_000;
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Where the summary would be, if there is none to read, and the name of the button that
/// asks for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub text: Option<&'static str>,
    pub button: Option<&'static str>,
}

/// `pending_ms` is for how long this client has seen the summary being written. The
/// server takes no second wish before it gives the first one up.
#[must_use]
pub fn summary(detail: &TranscriptDetail, pending_ms: i64) -> Offer {
    let has_one = detail.summary.is_some();
    let set_up = detail.summaries_go_to.is_some();
    let over = detail.transcript.status == TranscriptStatus::Ended;
    let button = |name| (over && set_up).then_some(name);
    let (text, button) = match detail.transcript.summary {
        SummaryStatus::Pending if pending_ms >= LOST_MS => (
            Some("The summary takes longer than it should."),
            button("Ask again"),
        ),
        SummaryStatus::Pending => (Some("The summary is being written."), None),
        SummaryStatus::Failed if has_one => (
            Some("The new summary couldn’t be written. This is still the old one."),
            button("Try again"),
        ),
        _ if has_one => (None, button("Write a new summary")),
        SummaryStatus::Failed => (
            Some("The summary couldn’t be written."),
            button("Try again"),
        ),
        _ if !over => (
            Some("A summary can be written once the transcript is finished."),
            None,
        ),
        _ if !set_up => (Some("Summaries aren’t set up on this server."), None),
        _ => (Some("There is no summary yet."), button("Write a summary")),
    };
    Offer { text, button }
}

/// Say this too before somebody asks for another summary, if there is something to lose.
#[must_use]
pub fn loses(detail: &TranscriptDetail) -> Option<&'static str> {
    let corrected = detail.summary.is_some() && detail.summary_edited_at.is_some();
    corrected.then_some(
        "Somebody has corrected the summary that is there. The new one takes its place, and the \
         corrections are lost.",
    )
}

/// Say this before somebody asks for a summary: it sends what was said elsewhere.
#[must_use]
pub fn goes_to(host: &str) -> String {
    format!("This sends the whole transcript to {host}, which writes the summary.")
}

/// Why no transcript can be started now. `None` if one can.
#[must_use]
pub fn obstacle(service: &Service) -> Option<&'static str> {
    if !service.installed {
        return Some("The transcriber isn’t running on this server.");
    }
    (!service.ready).then_some("The transcriber has no speech model yet.")
}

/// How the program that listens stands, for whoever sets it up, and the name of the
/// button that asks it to download its speech model.
#[must_use]
pub fn speech(service: &Service) -> (String, Option<&'static str>) {
    if !service.installed {
        let text =
            "The transcriber isn’t running on this server. Whoever runs the server can add it.";
        return (text.into(), None);
    }
    match service.model_status {
        ModelStatus::NotInstalled => (
            "The transcriber needs a speech model. It is a download of about 650 MB.".into(),
            Some("Download the speech model"),
        ),
        ModelStatus::Downloading => {
            let progress = service.progress.map(|percent| format!(" {percent} %"));
            let text = format!(
                "The speech model is being downloaded.{}",
                progress.unwrap_or_default()
            );
            (text, None)
        }
        ModelStatus::Failed => {
            let why = service
                .error
                .as_deref()
                .unwrap_or("The reason isn’t known.");
            let text = format!("The speech model couldn’t be downloaded. {why}");
            (text, Some("Try again"))
        }
        ModelStatus::Ready if service.ready => ("Transcripts can be made.".into(), None),
        ModelStatus::Ready => (
            "The speech model is there, and the transcriber hasn’t loaded it yet.".into(),
            Some("Download it again"),
        ),
    }
}

/// Reads for how many days a transcript is kept. Zero keeps it for good.
pub fn retention(text: &str) -> Result<i64, &'static str> {
    let days = text.trim().parse().ok();
    days.filter(|days| (0..=MAX_RETENTION_DAYS).contains(days))
        .ok_or("Enter a number of days from 0 to 3650. With 0, transcripts are kept for good.")
}

fn tidy(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// A summary that somebody has changed, as it is sent: without empty rows. Or what is
/// wrong with it.
pub fn corrected(summary: &Summary) -> Result<Summary, String> {
    let mut new = summary.clone();
    let list = |items: &[String]| items.iter().filter_map(|item| tidy(item)).collect();
    new.overview = summary.overview.trim().into();
    new.key_points = list(&summary.key_points);
    new.decisions = list(&summary.decisions);
    for item in &mut new.action_items {
        item.text = item.text.trim().into();
        item.owner = item.owner.as_deref().and_then(tidy);
    }
    new.action_items.retain(|item| !item.text.is_empty());
    for one in &mut new.speaker_highlights {
        one.speaker = one.speaker.trim().into();
        one.text = one.text.trim().into();
    }
    let highlights = &mut new.speaker_highlights;
    highlights.retain(|one| !one.text.is_empty() || !one.speaker.is_empty());
    if highlights
        .iter()
        .any(|one| one.text.is_empty() || one.speaker.is_empty())
    {
        return Err("Each highlight needs a speaker and a text.".into());
    }
    if new.overview.chars().count() > MAX_OVERVIEW {
        return Err("The overview can have at most 2,400 characters.".into());
    }
    for (name, count) in [
        ("key points", new.key_points.len()),
        ("decisions", new.decisions.len()),
        ("tasks", new.action_items.len()),
        ("highlights", new.speaker_highlights.len()),
    ] {
        if count > MAX_ITEMS {
            return Err(format!("There can be at most {MAX_ITEMS} {name}."));
        }
    }
    let texts = new.key_points.iter().chain(&new.decisions);
    let texts = texts.chain(new.action_items.iter().map(|item| &item.text));
    let mut texts = texts.chain(new.speaker_highlights.iter().map(|one| &one.text));
    if texts.any(|text| text.chars().count() > MAX_ITEM) {
        return Err("Each point can have at most 600 characters.".into());
    }
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::transcripts::{ActionItem, Highlight};
    use serde_json::json;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn transcript(name: &str, started_at: i64) -> Transcript {
        Transcript {
            id: id(name),
            call: id("c"),
            channel: None,
            meeting: None,
            started_by: id("eli"),
            started_at,
            ended_at: None,
            status: TranscriptStatus::Active,
            title: None,
            lines: 0,
            summary: SummaryStatus::None,
            expires_at: None,
            can_edit: true,
        }
    }

    fn line(name: &str, speaker: &str, start_ms: i64, text: &str) -> Line {
        Line {
            id: id(name),
            speaker: speaker.into(),
            name: speaker.split(':').nth(1).unwrap().into(),
            text: text.into(),
            start_ms,
            end_ms: start_ms + 1_000,
            confidence: None,
            language: None,
            edited: false,
        }
    }

    fn service() -> Service {
        Service {
            installed: true,
            ready: true,
            model: "m".into(),
            model_status: ModelStatus::Ready,
            progress: None,
            error: None,
        }
    }

    #[test]
    fn the_shelf_follows_the_stream_and_keeps_older_ones() {
        let mut shelf = Shelf::default();
        let snapshot = json!({"transcripts": [transcript("b", 20)], "service": service()});
        assert!(shelf.begin(&snapshot));
        assert!(!shelf.begin(&json!(null)));
        shelf.extend(vec![transcript("a", 10), transcript("b", 5)]);
        let names = |shelf: &Shelf| -> Vec<String> {
            shelf.all().iter().map(|one| one.id.to_string()).collect()
        };
        assert_eq!(names(&shelf), ["b", "a"]);
        assert_eq!(shelf.get(&id("b")).unwrap().started_at, 20);
        let new = json!({"id": "c", "transcript": transcript("c", 30)});
        assert!(shelf.hear("transcript", &new));
        assert!(shelf.hear("transcript", &json!({"id": "b", "transcript": null})));
        assert_eq!(names(&shelf), ["c", "a"]);
        let gone = Service {
            installed: false,
            ..service()
        };
        assert!(shelf.hear("service", &json!(gone)));
        assert!(
            obstacle(shelf.service().unwrap())
                .unwrap()
                .contains("running")
        );
        assert!(!shelf.hear("other", &json!({})));
    }

    #[test]
    fn lines_become_turns_in_the_order_in_which_they_were_said() {
        let mut reading = Reading::default();
        let lines = [
            line("3", "guest:ada", 9_000, "Hello."),
            line("1", "user:eli", 0, "Good"),
            line("2", "user:eli", 1_500, "morning."),
        ];
        let live = json!({"transcript": transcript("t", 0), "lines": lines});
        assert!(reading.begin(&live));
        // A long pause begins another turn, and what is empty isn't shown.
        reading.add(vec![
            line("4", "user:eli", 11_000, " "),
            line("5", "guest:ada", 18_001, "Anybody?"),
        ]);
        let turns = reading.turns();
        let short: Vec<(&str, bool, i64, usize)> = turns
            .iter()
            .map(|turn| (turn.name, turn.is_guest, turn.start_ms, turn.lines.len()))
            .collect();
        assert_eq!(
            short,
            [
                ("eli", false, 0, 2),
                ("ada", true, 9_000, 1),
                ("ada", true, 18_001, 1)
            ]
        );
        // Corrected, and after a reconnect with the newest lines only.
        assert!(reading.hear("line", &json!(line("2", "user:eli", 1_500, "evening."))));
        let live = json!({"transcript": transcript("t", 0), "lines": [lines[0]]});
        assert!(reading.begin(&live));
        assert_eq!(reading.turns()[0].lines[1].text, "evening.");
        assert_eq!(reading.turns().len(), 3);
    }

    #[test]
    fn a_page_that_was_read_before_a_correction_does_not_undo_it() {
        let mut reading = Reading::default();
        let words = |reading: &Reading| -> Vec<String> {
            let turns = reading.turns();
            let lines = turns.iter().flat_map(|turn| &turn.lines);
            lines.map(|line| line.text.clone()).collect()
        };
        let old = [
            line("1", "user:a", 0, "tyles"),
            line("2", "user:a", 1_000, "rof"),
        ];
        reading.asks();
        // Also a line that isn't here yet.
        assert!(reading.hear("line", &json!(line("1", "user:a", 0, "tiles"))));
        reading.add_page(old.to_vec());
        assert_eq!(words(&reading), ["tiles", "rof"]);
        // What was asked for afterwards is newer than that.
        reading.asks();
        reading.add_page(vec![line("1", "user:a", 0, "new tiles")]);
        assert_eq!(words(&reading), ["new tiles", "rof"]);
        // The newest lines come again after a break, while an older page is on its way.
        let live = json!({"transcript": transcript("t", 0), "lines": [line("2", "user:a", 1_000, "roof")]});
        assert!(reading.begin(&live));
        reading.add_page(old.to_vec());
        assert_eq!(words(&reading), ["tyles", "roof"]);
    }

    #[test]
    fn a_length_is_told_in_minutes() {
        let mut one = transcript("t", 0);
        assert_eq!(length(&one), "Running now");
        for (ended_at, words) in [
            (59_999, "Under a minute"),
            (12 * MINUTE, "12 min"),
            (60 * MINUTE, "1 h"),
            (65 * MINUTE, "1 h 5 min"),
        ] {
            one.ended_at = Some(ended_at);
            assert_eq!(length(&one), words);
        }
        assert_eq!((at(0), at(3_723_000)), ("0:00".into(), "1:02:03".into()));
    }

    #[test]
    fn a_summary_is_offered_only_when_the_server_takes_the_wish() {
        let mut detail = TranscriptDetail {
            transcript: transcript("t", 0),
            summary: None,
            summary_model: None,
            summary_at: None,
            summary_edited_at: None,
            summary_error: None,
            summaries_go_to: Some("ai.example".into()),
        };
        let button = |detail: &TranscriptDetail| summary(detail, 0).button;
        assert_eq!(button(&detail), None);
        detail.transcript.status = TranscriptStatus::Ended;
        assert_eq!(button(&detail), Some("Write a summary"));
        detail.transcript.summary = SummaryStatus::Pending;
        assert_eq!(button(&detail), None);
        assert_eq!(summary(&detail, LOST_MS).button, Some("Ask again"));
        detail.transcript.summary = SummaryStatus::Failed;
        assert_eq!(button(&detail), Some("Try again"));
        detail.summary = Some(Summary::default());
        assert!(summary(&detail, 0).text.unwrap().contains("the old one"));
        assert_eq!(button(&detail), Some("Try again"));
        detail.transcript.summary = SummaryStatus::Ready;
        assert_eq!(summary(&detail, 0).text, None);
        assert_eq!(button(&detail), Some("Write a new summary"));
        assert_eq!(loses(&detail), None);
        detail.summary_edited_at = Some(1);
        assert!(loses(&detail).unwrap().contains("corrections are lost"));
        detail.summaries_go_to = None;
        assert_eq!(button(&detail), None);
        detail.summary = None;
        detail.transcript.summary = SummaryStatus::None;
        assert!(summary(&detail, 0).text.unwrap().contains("set up"));
        assert!(goes_to("ai.example").contains("ai.example"));
    }

    #[test]
    fn whoever_sets_it_up_reads_what_is_missing() {
        let mut one = service();
        let button = |service: &Service| speech(service).1;
        assert_eq!(speech(&one), ("Transcripts can be made.".into(), None));
        one.ready = false;
        assert!(button(&one).is_some());
        one.model_status = ModelStatus::Downloading;
        one.progress = Some(40);
        assert!(speech(&one).0.ends_with("downloaded. 40 %"));
        assert_eq!(button(&one), None);
        one.model_status = ModelStatus::Failed;
        one.error = Some("The disk is full.".into());
        assert!(speech(&one).0.ends_with("The disk is full."));
        assert_eq!(button(&one), Some("Try again"));
        one.installed = false;
        assert_eq!(button(&one), None);
        assert_eq!((retention(" 30 "), retention("0")), (Ok(30), Ok(0)));
        for text in ["", "-1", "3651", "soon"] {
            assert!(retention(text).is_err(), "{text}");
        }
    }

    #[test]
    fn it_is_found_by_its_title_or_its_channel() {
        let found = |wanted| is_called("Trail review", Some("Porch"), wanted);
        for wanted in ["", "  ", "trail", "REVIEW tr", "porch", "review porch"] {
            assert!(found(wanted), "{wanted}");
        }
        assert!(!found("trail shed"));
        assert!(!is_called("Trail review", None, "porch"));
    }

    #[test]
    fn a_changed_summary_is_cleaned_and_checked() {
        let mut changed = Summary {
            overview: " We met. ".into(),
            key_points: vec![" a ".into(), " ".into()],
            action_items: vec![
                ActionItem {
                    text: "write".into(),
                    owner: Some(" ".into()),
                },
                ActionItem {
                    text: " ".into(),
                    owner: Some("Eli".into()),
                },
            ],
            ..Summary::default()
        };
        let clean = corrected(&changed).unwrap();
        assert_eq!(clean.overview, "We met.");
        assert_eq!(clean.key_points, ["a"]);
        assert_eq!(clean.action_items.len(), 1);
        assert_eq!(clean.action_items[0].owner, None);
        changed.speaker_highlights = vec![Highlight {
            speaker: "Eli".into(),
            text: String::new(),
        }];
        assert!(corrected(&changed).unwrap_err().contains("speaker"));
        changed.speaker_highlights.clear();
        changed.decisions = vec!["x".into(); MAX_ITEMS + 1];
        assert!(corrected(&changed).unwrap_err().contains("30 decisions"));
        changed.decisions = vec!["x".repeat(MAX_ITEM + 1)];
        assert!(corrected(&changed).unwrap_err().contains("600"));
    }
}
