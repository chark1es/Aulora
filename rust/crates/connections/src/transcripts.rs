//! What was said in calls, as text: which transcripts there are, a search through them, and
//! those that someone reads. Nothing of it stays on the device, because it can be deleted for
//! everyone at any time. Only what someone is correcting does, until that is saved or discarded.

use std::collections::BTreeMap;

use aulora_account::{Accounts, Now};
use aulora_api::{
    Failure, Id,
    transcripts::{
        DeleteTranscript, EditLine, EditSummary, Export, ExportTranscript, GetTranscript, Hit,
        Hits, LineCursor, Lines, ListLines, ListTranscripts, RenameTranscript, SearchCursor,
        SearchTranscripts, StopTranscript, Summarize, Summary, SummaryStatus, Transcript,
        TranscriptDetail,
    },
};
use aulora_api_client::{News, Reader};
use aulora_client_calls::transcript::{LIBRARY, Reading, Shelf, stream};
use serde_json::Value;

use crate::{
    Ctx, Part, Say, Services, Step,
    loaded::{Loaded, parse},
    services::{Then, correction_draft},
};

/// One answer covers a part of the library, also without a hit. After so many in a row the
/// person decides whether to go on.
const PATIENCE: u32 = 20;
const TOO_OLD: &str = "This version of Aulora can’t read transcripts from this server. Update it.";

/// Looking for something that was said.
#[derive(Default)]
pub struct Search {
    text: String,
    hits: Vec<Hit>,
    next: Option<SearchCursor>,
    asking: Option<u64>,
    left: u32,
    problem: Option<String>,
    done: bool,
}

impl Search {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    pub fn is_busy(&self) -> bool {
        self.asking.is_some()
    }

    /// Whether there are older ones that nobody has looked through yet.
    pub fn has_more(&self) -> bool {
        self.next.is_some()
    }

    /// How it stands, in words. Nothing before the first search.
    pub fn words(&self) -> Option<String> {
        if let Some(problem) = &self.problem {
            return Some(problem.clone());
        }
        if self.is_busy() {
            return Some("Searching…".into());
        }
        self.done.then(|| match (self.hits.len(), self.has_more()) {
            (0, false) => "Nobody said that.".into(),
            (0, true) => "Nothing yet. There are older ones to look through.".into(),
            (1, _) => "One line".into(),
            (count, _) => format!("{count} lines"),
        })
    }

    fn ask(&mut self, ctx: &mut Ctx<'_>) {
        self.asking = ctx.ask(&SearchTranscripts {
            text: self.text.clone(),
            after: self.next.take(),
        });
    }
}

/// A transcript that someone reads, also while the call goes on.
#[derive(Default)]
pub struct Sheet {
    /// How many tabs show it.
    views: usize,
    reader: Option<Reader>,
    reading: Reading,
    detail: Loaded<TranscriptDetail>,
    /// The older lines come page by page.
    lines: Option<u64>,
    problem: Option<Failure>,
    closed: Option<Failure>,
    /// Since when this device has seen a summary being written, by its steady clock.
    pending: Option<u64>,
    /// The file that is being put together, and what is on its way.
    export: Option<(String, u64)>,
}

impl Sheet {
    pub fn reading(&self) -> &Reading {
        &self.reading
    }

    /// The transcript with its summary.
    pub fn detail(&self) -> &Loaded<TranscriptDetail> {
        &self.detail
    }

    /// Whether older lines are still to come.
    pub fn is_loading(&self) -> bool {
        self.lines.is_some()
    }

    /// Why some lines are missing. [`Services::open_transcript`] tries again.
    pub fn problem(&self) -> Option<&Failure> {
        self.problem.as_ref()
    }

    /// Why there is nothing to read.
    pub fn closed(&self) -> Option<&Failure> {
        self.closed.as_ref()
    }

    pub fn is_exporting(&self) -> bool {
        self.export.is_some()
    }

    /// For how long the summary is being written, for
    /// [`summary`](aulora_client_calls::transcript::summary).
    pub fn pending_ms(&self, now: Now) -> i64 {
        let since = self.pending.unwrap_or(now.ticks);
        i64::try_from(now.ticks.saturating_sub(since)).unwrap_or(i64::MAX)
    }

    fn ask(&mut self, ctx: &mut Ctx<'_>, id: &Id) {
        let ticket = ctx.ask(&GetTranscript {
            transcript: id.clone(),
        });
        self.detail.asks(ticket);
    }

    fn ask_lines(&mut self, ctx: &mut Ctx<'_>, id: &Id, after: Option<LineCursor>) {
        self.reading.asks();
        self.lines = ctx.ask(&ListLines {
            transcript: id.clone(),
            after,
        });
    }

    fn look_at_summary(&mut self, now: Now) {
        let pending = self.detail.get().is_some_and(|detail| {
            let summary = detail.transcript.summary;
            summary == SummaryStatus::Pending
        });
        self.pending = match self.pending {
            _ if !pending => None,
            None => Some(now.ticks),
            since => since,
        };
    }
}

#[derive(Default)]
pub struct Transcripts {
    reader: Option<Reader>,
    shelf: Option<Shelf>,
    at: Option<i64>,
    live: bool,
    closed: Option<Failure>,
    page: Loaded<Vec<Transcript>>,
    /// Nobody has asked for older ones yet, or there are some.
    older: Option<bool>,
    search: Search,
    sheets: BTreeMap<Id, Sheet>,
}

impl Transcripts {
    /// The newest first, after [`Services::open_library`]. Nothing until the server has said
    /// what there is.
    pub fn shelf(&self) -> Option<&Shelf> {
        self.shelf.as_ref()
    }

    /// When the server said so last. Up to date while [`Transcripts::is_live`].
    pub fn at(&self) -> Option<i64> {
        self.at
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Why there are none to see.
    pub fn closed(&self) -> Option<&Failure> {
        self.closed.as_ref()
    }

    pub fn has_older(&self) -> bool {
        self.older.unwrap_or(true)
    }

    pub fn is_loading_older(&self) -> bool {
        self.page.is_loading()
    }

    pub fn older_problem(&self) -> Option<&Failure> {
        self.page.problem()
    }

    pub fn search(&self) -> &Search {
        &self.search
    }

    /// One that a tab shows, after [`Services::open_transcript`].
    pub fn sheet(&self, id: &Id) -> Option<&Sheet> {
        self.sheets.get(id)
    }

    pub(crate) fn offline(&mut self, ctx: &mut Ctx<'_>) {
        if std::mem::take(&mut self.live) {
            self.at = Some(ctx.server);
            ctx.changed(Part::Transcripts);
        }
    }

    /// The connection is there again: what broke off begins once more.
    pub(crate) fn online(&mut self, ctx: &mut Ctx<'_>) {
        for (id, sheet) in &mut self.sheets {
            if sheet.closed.is_none() {
                sheet.ask(ctx, id);
                sheet.ask_lines(ctx, id, None);
            }
        }
    }

    pub(crate) fn hears(name: &str) -> bool {
        name == LIBRARY || name.starts_with("transcript:")
    }

    pub(crate) fn hear(&mut self, ctx: &mut Ctx<'_>, news: &News) {
        let name = match news {
            News::Snapshot { stream, .. }
            | News::Event { stream, .. }
            | News::Ready { stream }
            | News::Delayed { stream, .. }
            | News::Closed { stream, .. } => stream,
            _ => return,
        };
        if name == LIBRARY {
            self.hear_library(ctx, news);
        } else if let Some(id) = name.strip_prefix("transcript:").and_then(Id::new)
            && let Some(sheet) = self.sheets.get_mut(&id)
        {
            hear_sheet(ctx, &id, sheet, news);
        } else {
            return;
        }
        ctx.changed(Part::Transcripts);
    }

    fn hear_library(&mut self, ctx: &mut Ctx<'_>, news: &News) {
        match news {
            News::Snapshot { data, .. } => {
                let mut shelf = Shelf::default();
                if !shelf.begin(data) {
                    self.closed = Some(old());
                    return;
                }
                // The snapshot has only the newest ones again.
                (self.shelf, self.closed, self.older) = (Some(shelf), None, None);
                (self.at, self.live) = (Some(ctx.server), true);
            }
            News::Event { kind, data, .. } => {
                let data = data.as_ref().unwrap_or(&Value::Null);
                if let Some(shelf) = &mut self.shelf
                    && shelf.hear(kind, data)
                {
                    self.at = Some(ctx.server);
                    // What was deleted is no longer found either.
                    if let (Some(id), true) = (data["id"].as_str(), data["transcript"].is_null()) {
                        let hits = &mut self.search.hits;
                        hits.retain(|hit| hit.transcript.id.as_str() != id);
                    }
                }
            }
            News::Ready { .. } => self.live = self.shelf.is_some(),
            News::Delayed { .. } => self.offline(ctx),
            News::Closed { error, .. } => {
                if let Some(reader) = self.reader.take() {
                    ctx.unfollow(reader);
                }
                (self.shelf, self.at, self.live) = (None, None, false);
                self.search = Search::default();
                self.closed = Some(error.clone());
            }
            _ => {}
        }
    }

    /// The person may no longer see any of it.
    pub(crate) fn close(&mut self, ctx: &mut Ctx<'_>) {
        let sheets = std::mem::take(&mut self.sheets);
        let readers = sheets.into_values().filter_map(|sheet| sheet.reader);
        for reader in readers.chain(self.reader.take()) {
            ctx.unfollow(reader);
        }
        *self = Self::default();
        ctx.changed(Part::Transcripts);
    }

    fn open_library(&mut self, ctx: &mut Ctx<'_>) {
        if self.reader.is_none() {
            let followed = ctx.accounts.follow(ctx.number, LIBRARY, None, ctx.now);
            self.reader = ctx.sent(followed);
            self.closed = None;
            ctx.changed(Part::Transcripts);
        }
    }

    fn open_older(&mut self, ctx: &mut Ctx<'_>) {
        if self.page.is_loading() || !self.has_older() {
            return;
        }
        let last = self.shelf.as_ref().and_then(|shelf| shelf.all().last());
        let before = last.map(|last| SearchCursor {
            started_at: last.started_at,
            transcript: last.id.clone(),
            after: None,
        });
        let ticket = ctx.ask(&ListTranscripts { before });
        self.page.asks(ticket);
        ctx.changed(Part::Transcripts);
    }

    fn look_for(&mut self, ctx: &mut Ctx<'_>, text: &str) {
        self.search = Search {
            text: text.trim().to_owned(),
            left: PATIENCE,
            ..Search::default()
        };
        if !self.search.text.is_empty() {
            self.search.ask(ctx);
        }
        ctx.changed(Part::Transcripts);
    }

    fn look_further(&mut self, ctx: &mut Ctx<'_>) {
        if self.search.has_more() && !self.search.is_busy() {
            self.search.left = PATIENCE;
            self.search.ask(ctx);
            ctx.changed(Part::Transcripts);
        }
    }

    fn found(&mut self, ctx: &mut Ctx<'_>, answer: &Result<String, Failure>) {
        let search = &mut self.search;
        search.asking = None;
        match parse::<Hits>(answer) {
            Err(failure) => search.problem = Some(failure.message),
            Ok(found) => {
                let some = !found.hits.is_empty();
                search.hits.extend(found.hits);
                search.next = found.next;
                search.left = search.left.saturating_sub(1);
                if some || search.next.is_none() || search.left == 0 {
                    search.done = true;
                } else {
                    search.ask(ctx);
                }
            }
        }
    }

    fn open(&mut self, ctx: &mut Ctx<'_>, id: &Id, first: bool) {
        let sheet = self.sheets.entry(id.clone()).or_default();
        sheet.views += usize::from(first);
        if sheet.reader.is_none() {
            let followed = ctx.accounts.follow(ctx.number, &stream(id), None, ctx.now);
            sheet.reader = ctx.sent(followed);
            sheet.closed = None;
        } else if !first && sheet.lines.is_none() {
            sheet.problem = None;
            sheet.ask(ctx, id);
            sheet.ask_lines(ctx, id, None);
        }
        ctx.changed(Part::Transcripts);
    }

    fn leave(&mut self, ctx: &mut Ctx<'_>, id: &Id) {
        let Some(sheet) = self.sheets.get_mut(id) else {
            return;
        };
        sheet.views = sheet.views.saturating_sub(1);
        if sheet.views == 0
            && let Some(sheet) = self.sheets.remove(id)
            && let Some(reader) = sheet.reader
        {
            ctx.unfollow(reader);
        }
    }

    fn export(&mut self, ctx: &mut Ctx<'_>, id: &Id) {
        let Some(sheet) = self.sheets.get_mut(id) else {
            return;
        };
        if sheet.export.is_none() {
            let transcript = id.clone();
            let after = None;
            let ticket = ctx.ask(&ExportTranscript { transcript, after });
            sheet.export = ticket.map(|ticket| (String::new(), ticket));
            ctx.changed(Part::Transcripts);
        }
    }

    pub(crate) fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> bool {
        let mine = if self.search.asking == Some(ticket) {
            self.found(ctx, answer);
            true
        } else if self.page.answered(ticket, answer, ctx.server) {
            if self.page.problem().is_none() {
                let page = self.page.get().cloned().unwrap_or_default();
                self.older = Some(!page.is_empty());
                if let Some(shelf) = &mut self.shelf {
                    shelf.extend(page);
                }
            }
            true
        } else {
            let mut sheets = self.sheets.iter_mut();
            sheets.any(|(id, sheet)| answer_sheet(ctx, id, sheet, ticket, answer))
        };
        if mine {
            ctx.changed(Part::Transcripts);
        }
        mine
    }

    /// Reads a transcript again, after a change that its stream doesn't tell of.
    pub(crate) fn refresh(&mut self, ctx: &mut Ctx<'_>) {
        for (id, sheet) in &mut self.sheets {
            if sheet.closed.is_none() {
                sheet.ask(ctx, id);
            }
        }
    }

    /// While a summary is being written, what can be done about it changes with the time.
    pub(crate) fn wake(&self, server: i64) -> Option<i64> {
        let mut sheets = self.sheets.values();
        let pending = sheets.any(|sheet| sheet.pending.is_some());
        pending.then_some(server + 60_000)
    }

    pub(crate) fn tick(&self, ctx: &mut Ctx<'_>) {
        if self.wake(ctx.server).is_some() {
            ctx.changed(Part::Transcripts);
        }
    }
}

fn old() -> Failure {
    Failure {
        code: aulora_api::Code::Invalid,
        message: TOO_OLD.into(),
        retry_after_ms: None,
    }
}

fn hear_sheet(ctx: &mut Ctx<'_>, id: &Id, sheet: &mut Sheet, news: &News) {
    match news {
        News::Snapshot { data, .. } => {
            if !sheet.reading.begin(data) {
                sheet.closed = Some(old());
                return;
            }
            (sheet.closed, sheet.problem) = (None, None);
            sheet.ask(ctx, id);
            sheet.ask_lines(ctx, id, None);
        }
        News::Event { kind, data, .. } => {
            let data = data.as_ref().unwrap_or(&Value::Null);
            // The summary comes with the rest, and not in the event.
            if sheet.reading.hear(kind, data) && kind == "transcript" {
                sheet.ask(ctx, id);
            }
        }
        News::Closed { error, .. } => {
            if let Some(reader) = sheet.reader.take() {
                ctx.unfollow(reader);
            }
            *sheet = Sheet {
                views: sheet.views,
                closed: Some(error.clone()),
                ..Sheet::default()
            };
        }
        _ => {}
    }
}

fn answer_sheet(
    ctx: &mut Ctx<'_>,
    id: &Id,
    sheet: &mut Sheet,
    ticket: u64,
    answer: &Result<String, Failure>,
) -> bool {
    if sheet.detail.answered(ticket, answer, ctx.server) {
        sheet.look_at_summary(ctx.now);
        return true;
    }
    if sheet.lines == Some(ticket) {
        sheet.lines = None;
        match parse::<Lines>(answer) {
            Ok(page) => {
                sheet.reading.add_page(page.lines);
                if page.next.is_some() {
                    sheet.ask_lines(ctx, id, page.next);
                }
            }
            Err(failure) => sheet.problem = Some(failure),
        }
        return true;
    }
    let Some((mut text, _)) = sheet.export.take_if(|(_, own)| *own == ticket) else {
        return false;
    };
    match parse::<Export>(answer) {
        Ok(part) => {
            text.push_str(&part.text);
            if part.next.is_some() {
                let asked = ctx.ask(&ExportTranscript {
                    transcript: id.clone(),
                    after: part.next,
                });
                sheet.export = asked.map(|ticket| (text, ticket));
            } else {
                ctx.step.says.push(Say::Exported {
                    transcript: id.clone(),
                    text,
                });
            }
        }
        // Half a file would look like a whole one.
        Err(failure) => ctx.tell(failure.message),
    }
    true
}

impl Services {
    pub fn transcripts(&self) -> &Transcripts {
        &self.transcripts
    }

    /// Follows the list of transcripts from now on.
    pub fn open_library(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.transcripts.open_library(ctx)
        })
    }

    pub fn open_older(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.transcripts.open_older(ctx))
    }

    /// Looks for something that was said. Empty text ends the search.
    pub fn look_for(&mut self, accounts: &mut Accounts, text: &str, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.transcripts.look_for(ctx, text)
        })
    }

    /// Goes on with older transcripts.
    pub fn look_further(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.transcripts.look_further(ctx)
        })
    }

    /// A tab shows this transcript. It says so with [`Services::leave_transcript`] once it no
    /// longer does.
    pub fn open_transcript(&mut self, accounts: &mut Accounts, id: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.transcripts.open(ctx, id, true)
        })
    }

    pub fn leave_transcript(&mut self, accounts: &mut Accounts, id: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.transcripts.leave(ctx, id))
    }

    /// Reads what is missing once more.
    pub fn reread_transcript(&mut self, accounts: &mut Accounts, id: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.transcripts.open(ctx, id, false)
        })
    }

    /// Puts all of it into one text. [`Say::Exported`] has it, as Markdown.
    pub fn export(&mut self, accounts: &mut Accounts, id: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.transcripts.export(ctx, id))
    }

    pub fn stop_transcript(&mut self, accounts: &mut Accounts, transcript: Id, now: Now) -> Step {
        let command = StopTranscript { transcript };
        self.simple(accounts, now, &command, Part::Transcripts, Then::Nothing)
    }

    /// Sends the text to another service. Say to which one and what is lost, and ask before this.
    /// `edited_at` is when the summary had been corrected last, as the question said it. The server
    /// refuses this if somebody has corrected it since.
    pub fn summarize(
        &mut self,
        accounts: &mut Accounts,
        transcript: Id,
        edited_at: Option<i64>,
        now: Now,
    ) -> Step {
        let command = Summarize {
            transcript,
            edited_at,
        };
        self.simple(accounts, now, &command, Part::Transcripts, Then::Transcript)
    }

    // The next four have an ID for [`Services::ended`], so that a form or a question stays
    // until the server has answered. The last three take [`correction_draft`] with them: it goes
    // once the server has all of it.

    pub fn delete_transcript(
        &mut self,
        accounts: &mut Accounts,
        transcript: Id,
        now: Now,
    ) -> (Option<Id>, Step) {
        let command = DeleteTranscript { transcript };
        self.fill_in(accounts, now, &command, Part::Transcripts, "")
    }

    /// Without a title, the next summary chooses one. `before` is the title that they changed, or
    /// nothing. As in the next two, the server refuses this if there is another one by now.
    pub fn rename_transcript(
        &mut self,
        accounts: &mut Accounts,
        transcript: Id,
        before: &str,
        title: &str,
        now: Now,
    ) -> (Option<Id>, Step) {
        let draft = correction_draft(&transcript);
        let command = RenameTranscript {
            transcript,
            title: title.trim().to_owned(),
            before: Some(before.to_owned()),
        };
        self.fill_in(accounts, now, &command, Part::Transcripts, &draft)
    }

    /// `before` is the text that they corrected. The server refuses this if somebody else has
    /// made another one of it since.
    pub fn correct_line(
        &mut self,
        accounts: &mut Accounts,
        transcript: &Id,
        line: Id,
        before: &str,
        text: &str,
        now: Now,
    ) -> (Option<Id>, Step) {
        let draft = correction_draft(transcript);
        let command = EditLine {
            line,
            text: text.trim().to_owned(),
            before: Some(before.to_owned()),
        };
        self.fill_in(accounts, now, &command, Part::Transcripts, &draft)
    }

    /// `summary` is what [`corrected`](aulora_client_calls::transcript::corrected) returned.
    pub fn correct_summary(
        &mut self,
        accounts: &mut Accounts,
        transcript: Id,
        before: &Summary,
        summary: Summary,
        now: Now,
    ) -> (Option<Id>, Step) {
        let draft = correction_draft(&transcript);
        let command = EditSummary {
            transcript,
            summary,
            before: Some(before.clone()),
        };
        self.fill_in(accounts, now, &command, Part::Transcripts, &draft)
    }
}
