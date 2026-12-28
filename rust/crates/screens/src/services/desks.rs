//! `aulora-connections` for every account that is signed in, and what is half done on its screens.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use aulora_account::{Account, Accounts, Now, Told};
use aulora_api::{
    Id,
    connections::Service,
    identity::Return,
    meetings::{MAX_DESCRIPTION, MAX_TITLE},
};
use aulora_client_chat::outbox::Posted;
use aulora_client_connections::{day::Offset, event::soon, meeting::Form};
use aulora_connections::{Back, Say, Services, Shown, Step, Subject, comment_draft};

use super::{
    Act, Pane, Text, action,
    github::is_asked,
    linked::offering,
    plan::{Command, DRAFT, Plan, Set},
    seen::Drawn,
};
use crate::{
    Errand,
    asking::Ask,
    input::Held,
    paper::{self, At, Paper, Typing},
    people::time,
    prose::{self, Line},
    sections::{Outcome, Part},
    stores::Work,
    view::{Action, Button},
};

fn is_comment(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Services(Pane::Comment(_)))
}

fn fields(text: &Text) -> usize {
    match text {
        Text::Meeting => 2,
        Text::Comment(_) => 1,
    }
}

/// How long after a change it is written down. Nobody waits for it.
const SOON: u64 = 400;
const MINUTE: i64 = 60_000;

fn is_plan(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Services(Pane::Plan))
}

pub(crate) struct Desk {
    me: Id,
    pub services: Services,
    /// The form for a meeting, while someone fills it in or its draft waits.
    pub plan: Option<Plan>,
    /// The screens that are open now, and the one that someone looks at.
    open: Vec<Pane>,
    front: Option<Pane>,
    /// What was typed to find a repository.
    pub find: String,
    /// Comments that the services don't have yet, by the names of their drafts.
    comments: BTreeMap<String, String>,
    /// They were asked whose account came back from the browser.
    pub asks: bool,
    drawn: RefCell<Drawn>,
    wake: Option<u64>,
    /// When the form is written down.
    keep_at: Option<u64>,
    /// Words such as "in 5 min" are others by then. Only while someone sees them.
    minute: Option<u64>,
    posted: Vec<Posted>,
    held: BTreeMap<(Text, usize), Held>,
    /// How much of its work the store hasn't done yet.
    running: usize,
    /// The system is about to stop the app.
    rests: bool,
}

impl Desk {
    fn new(me: Id, services: Services) -> Self {
        Self {
            me,
            services,
            plan: None,
            open: vec![],
            front: None,
            find: String::new(),
            comments: BTreeMap::new(),
            asks: false,
            drawn: RefCell::default(),
            wake: None,
            keep_at: None,
            minute: None,
            posted: vec![],
            held: BTreeMap::new(),
            running: 0,
            rests: false,
        }
    }

    /// Whether the form has something that the server doesn't.
    pub fn has_draft(&self) -> bool {
        let kept = self.services.draft(DRAFT);
        let is_touched = self.plan.as_ref().is_some_and(|plan| plan.is_touched);
        is_touched || kept.is_some_and(|text| !text.is_empty())
    }

    /// Passes on what a call wants.
    fn carried(&mut self, account: u64, step: Step, now: Now) -> Outcome {
        self.wake = step.wake.map(|after| now.ticks + after);
        let mut out = Outcome {
            dos: step.dos,
            ..Outcome::default()
        };
        self.running += step.jobs.len();
        out.errands.extend(step.jobs.into_iter().map(|job| {
            let me = self.me.clone();
            let work = Work::Services { me, job };
            Errand::Run { account, work }
        }));
        let orders = step.orders.into_iter();
        out.orders.extend(orders.map(|order| (account, order)));
        for say in step.says {
            match say {
                Say::Tell(words) => out.tells.push(words),
                Say::Enter(meeting) => out.enters.push((account, meeting)),
                // Whatever is open is drawn after every call.
                Say::Changed(_) => {}
                Say::Offer { question, .. } => {
                    let pane = crate::Pane::Ask(Box::new(offering(account, question)));
                    out.opens.push((account, pane));
                }
                Say::NotOffered { why, .. } => out.tells.push(why),
                // The system shows the reminders by itself, also while the app is stopped.
                Say::Remind(_) | Say::Forget(_) => {}
                // Transcripts have no screens on the phones.
                Say::Exported { .. } => {}
            }
        }
        self.settle(account, &mut out);
        out
    }

    /// Whether the server has answered the form.
    fn settle(&mut self, account: u64, out: &mut Outcome) {
        let sent = self.plan.as_ref().and_then(|plan| plan.sent.clone());
        let Some(ended) = sent.and_then(|op| self.services.ended(&op)) else {
            return;
        };
        match ended {
            Ok(answer) => {
                let is_new = self.plan.take().is_some_and(|plan| plan.of.is_none());
                self.held.retain(|(text, _), _| *text != Text::Meeting);
                let words = if is_new {
                    "The meeting is planned."
                } else {
                    "The meeting is changed."
                };
                out.tells.push(words.to_owned());
                if self.open.contains(&Pane::Plan) {
                    out.closes.push((account, is_plan));
                    let made = serde_json::from_value::<Id>(answer).ok();
                    let made = made.filter(|_| is_new).map(Pane::Meeting);
                    let made = made.map(|pane| (account, crate::Pane::Services(pane)));
                    out.opens.extend(made);
                }
            }
            Err(failure) => {
                if let Some(plan) = &mut self.plan {
                    plan.sent = None;
                    plan.problem = Some(failure.message);
                }
            }
        }
    }

    /// A text with Markdown as it is drawn. It is only worked out once.
    pub fn prose(&self, text: &str) -> Rc<Vec<Line>> {
        let mut drawn = self.drawn.borrow_mut();
        if let Some(lines) = drawn.get(text) {
            return lines.clone();
        }
        let lines = Rc::new(prose::lines(text));
        drawn.insert(text.to_owned(), lines.clone());
        lines
    }

    /// The issue or pull request that a comment with this draft is about.
    fn commented(&self, draft: &str) -> Option<&Subject> {
        self.open.iter().find_map(|pane| match pane {
            Pane::Comment(subject) if comment_draft(subject) == draft => Some(subject),
            _ => None,
        })
    }

    /// What is written for it now.
    fn written(&self, draft: &str) -> &str {
        let newer = self.comments.get(draft).map(String::as_str);
        newer.or(self.services.draft(draft)).unwrap_or_default()
    }

    /// The field for a comment on GitHub.
    fn comment_page(&self, account: u64, draft: &str) -> Option<paper::Page> {
        let subject = self.commented(draft)?;
        let words = self.written(draft);
        let is_known = self.services.draft(draft).is_some();
        let over = super::github::over(words);
        let held = self.held.get(&(Text::Comment(draft.to_owned()), 0));
        let mut buttons = vec![];
        if over == 0 && !words.trim().is_empty() {
            let send = action(account, Act::SendComment(subject.clone()));
            buttons.push(Button::main(send, "Comment"));
        }
        let field = paper::Field {
            label: "Your comment",
            fill: match held {
                Some(held) => held.fill(words),
                None => Held::default().fill(words),
            },
            is_long: true,
            state: (over > 0).then(|| (format!("This is {over} characters too long."), true)),
            ..paper::Field::default()
        };
        Some(paper::Page {
            fields: vec![field],
            buttons,
            has_marks: true,
            // Not before the phone has said what was written there.
            starts_in: is_known.then_some(0),
        })
    }

    fn touched(&mut self, now: Now) {
        if let Some(plan) = &mut self.plan {
            plan.is_touched = true;
            plan.problem = None;
            self.keep_at.get_or_insert(now.ticks + SOON);
        }
    }

    /// Something other than a field of the form.
    pub fn set(&mut self, set: &Set, now: Now) {
        if let Some(plan) = self.plan.as_mut().filter(|plan| plan.sent.is_none()) {
            plan.set(set);
            self.touched(now);
        }
    }

    /// Fills the form with what this meeting has. True if there is another draft, which stays.
    pub fn change(&mut self, meeting: &Id, offset: Offset) -> bool {
        if self.has_draft() {
            let of = match &self.plan {
                Some(plan) => plan.of.clone(),
                None => self.kept().and_then(|plan| plan.of),
            };
            return of.as_ref() != Some(meeting);
        }
        if let Some(one) = self.services.meetings().get(meeting) {
            self.held.clear();
            self.plan = Some(Plan::new(Form::of(one, offset), Some(one.id.clone())));
        }
        false
    }

    /// What the store had of the form.
    fn kept(&self) -> Option<Plan> {
        Plan::read(self.services.draft(DRAFT)?)
    }

    /// Everyone whose name is on the open screens.
    pub fn shown(&self) -> Vec<Id> {
        let people = self.open.iter().flat_map(|pane| self.people_on(pane));
        people.collect()
    }

    pub fn people_on(&self, pane: &Pane) -> Vec<Id> {
        let form = self.plan.iter().flat_map(|plan| &plan.form.people);
        match pane {
            Pane::Meeting(id) => {
                let meetings = self.services.meetings();
                let Some(one) = meetings.get(id) else {
                    return vec![];
                };
                let waits = meetings.planned().waiting(id, i64::MIN);
                let people = one.people.iter().chain([&one.created_by]);
                people.chain(waits.map(|one| &one.user)).cloned().collect()
            }
            Pane::Plan | Pane::Invite => form.cloned().collect(),
            _ => vec![],
        }
    }

    fn page(&self, account: u64) -> Option<paper::Page> {
        let plan = self.plan.as_ref()?;
        let is_sent = plan.sent.is_some();
        let texts = [
            ("Title", &plan.form.title, MAX_TITLE),
            (
                "Description, optional",
                &plan.form.description,
                MAX_DESCRIPTION,
            ),
        ];
        let mut is_over = false;
        let fields = texts
            .into_iter()
            .enumerate()
            .map(|(at, (label, text, most))| {
                let over = text.trim().chars().count().saturating_sub(most);
                is_over |= over > 0;
                let held = self.held.get(&(Text::Meeting, at));
                paper::Field {
                    label,
                    fill: match held {
                        Some(held) => held.fill(text),
                        None => Held::default().fill(text),
                    },
                    is_long: at == 1,
                    is_locked: is_sent,
                    state: (over > 0)
                        .then(|| (format!("This is {over} characters too long."), true)),
                    ..paper::Field::default()
                }
            });
        let fields = fields.collect();
        let mut buttons = vec![];
        if !is_sent {
            if !is_over && !plan.form.title.trim().is_empty() {
                let words = if plan.of.is_none() { "Plan it" } else { "Save" };
                buttons.push(Button::main(action(account, Act::Save), words));
            }
            let discard = action(account, Act::Discard);
            let discard = if plan.is_touched {
                let ask = Ask {
                    title: "Discard this draft?".into(),
                    text: "What you filled in is gone then.".into(),
                    word: "Discard".into(),
                    is_danger: true,
                    then: discard,
                };
                Action::Ask(account, Box::new(ask))
            } else {
                discard
            };
            buttons.push(Button::other(discard, "Discard"));
        }
        Some(paper::Page {
            fields,
            buttons,
            has_marks: false,
            starts_in: (!is_sent && plan.form.title.is_empty()).then_some(0),
        })
    }
}

#[derive(Default)]
pub(crate) struct Desks(BTreeMap<u64, Desk>);

impl Desks {
    pub fn of(&self, account: u64) -> Option<&Desk> {
        self.0.get(&account)
    }

    pub fn of_mut(&mut self, account: u64) -> Option<&mut Desk> {
        self.0.get_mut(&account)
    }

    pub fn accounts(&self) -> Vec<u64> {
        self.0.keys().copied().collect()
    }

    /// Whether something is written here and not sent, also before this start. It goes with the
    /// account. Nothing as long as nobody knows.
    pub fn has_words(&self, account: u64) -> Option<bool> {
        let desk = self.of(account)?;
        if desk.has_draft() || !desk.comments.is_empty() {
            return Some(true);
        }
        desk.services.has_drafts()
    }

    /// Lets the services of an account decide something.
    pub fn call(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        now: Now,
        act: impl FnOnce(&mut Services, &mut Accounts, Now) -> Step,
    ) -> Outcome {
        let Some(desk) = self.0.get_mut(&account) else {
            return Outcome::default();
        };
        let step = act(&mut desk.services, accounts, now);
        desk.carried(account, step, now)
    }

    /// The store of an account has done something.
    pub fn back(&mut self, accounts: &mut Accounts, account: u64, back: Back, now: Now) -> Outcome {
        if let Some(desk) = self.0.get_mut(&account) {
            desk.running = desk.running.saturating_sub(1);
        }
        self.call(accounts, account, now, |services, accounts, now| {
            services.back(accounts, vec![back], now)
        })
    }

    /// The outbox of an account has these now.
    pub fn outbox(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        posted: &[Posted],
        now: Now,
    ) -> Outcome {
        let Some(desk) = self.0.get_mut(&account).filter(|own| own.posted != posted) else {
            return Outcome::default();
        };
        desk.posted = posted.to_vec();
        self.call(accounts, account, now, |services, accounts, now| {
            services.outbox(accounts, posted, now)
        })
    }

    /// Reads what these screens need. The second is the one on top, if someone looks at it.
    pub fn follow(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        (open, front): (Vec<Pane>, Option<Pane>),
        offset: Offset,
        now: Now,
    ) -> Outcome {
        let own = accounts.account(account).map(|own| time(own, now));
        let (Some(desk), Some(server)) = (self.0.get_mut(&account), own) else {
            return Outcome::default();
        };
        let left = (MINUTE - server.rem_euclid(MINUTE)).unsigned_abs();
        desk.minute = front.as_ref().map(|_| now.ticks + left + 50);

        // The form is only there while someone needs it, or while it has something.
        let has_plan = open.contains(&Pane::Plan);
        if !has_plan {
            desk.plan
                .take_if(|plan| !plan.is_touched && plan.sent.is_none());
        } else if desk.plan.is_none() && desk.services.draft(DRAFT).is_some() {
            desk.held.clear();
            desk.plan = Some(desk.kept().unwrap_or_else(|| {
                let (first, from) = soon(server, offset);
                Plan::new(Form::new(first, from), None)
            }));
        }
        let meetings = desk.services.meetings();
        let wants_past = open.contains(&Pane::Past) && !desk.open.contains(&Pane::Past);
        let reads = wants_past && meetings.past().is_empty() && !meetings.is_loading_past();
        // Whoever comes to a screen, also from another one on top of it, sees what is new.
        let is_new = |pane: &Pane| desk.front.as_ref() != Some(pane) || !desk.open.contains(pane);
        let mut wants = match &front {
            Some(pane) if is_new(pane) => desk.news(pane),
            _ => vec![],
        };
        for pane in &open {
            wants.extend(desk.misses(pane));
        }
        if desk.open != open {
            desk.drawn.borrow_mut().clear();
        }
        (desk.open, desk.front) = (open, front);
        let gone: Vec<Text> = desk
            .held
            .keys()
            .map(|(text, _)| text)
            .filter(|text| matches!(text, Text::Comment(draft) if desk.commented(draft).is_none()))
            .cloned()
            .collect();
        desk.held.retain(|(text, _), _| !gone.contains(text));
        let mut out = Outcome::default();
        if reads {
            out.join(
                self.call(accounts, account, now, |services, accounts, now| {
                    services.open_past(accounts, false, now)
                }),
            );
        }
        out.join(self.read(accounts, account, wants, false, now));
        out
    }

    fn read(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        reads: Vec<Read>,
        again: bool,
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        for read in reads {
            out.join(
                self.call(accounts, account, now, |services, accounts, now| {
                    read.run(services, accounts, again, now)
                }),
            );
        }
        out
    }

    /// Reads what this screen shows once more, however new it is.
    pub fn refresh(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        pane: &Pane,
        now: Now,
    ) -> Outcome {
        let mut reads = self.of(account).map(|desk| desk.news(pane));
        if *pane == Pane::GitHub {
            reads = Some(vec![Read::Queue]);
        }
        self.read(accounts, account, reads.unwrap_or_default(), true, now)
    }

    /// Gives a connection back, with the files that the person has seen.
    pub fn disconnect(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        service: Service,
        now: Now,
    ) -> Outcome {
        self.call(accounts, account, now, |services, accounts, now| {
            let is_drive = service == Service::GoogleDrive;
            let links = services.links().affected().get().filter(|_| is_drive);
            let links = links.into_iter().flatten();
            let reviewed: Vec<String> = links.map(|one| one.link.to_string()).collect();
            services.disconnect(accounts, service, reviewed, now)
        })
    }

    /// Sends what is written for this issue or pull request, and closes the field. The page
    /// below shows the comment until GitHub has it.
    pub fn comment(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        subject: &Subject,
        now: Now,
    ) -> Outcome {
        let mut out = self.write_down(accounts, account, now);
        out.join(
            self.call(accounts, account, now, |services, accounts, now| {
                services.comment(accounts, subject, now)
            }),
        );
        out.closes.push((account, is_comment));
        out
    }

    /// Sends the form. It stays until the server has answered.
    pub fn save(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        offset: Offset,
        now: Now,
    ) -> Outcome {
        let mut out = self.write_down(accounts, account, now);
        let Some(server) = accounts.account(account).map(|own| time(own, now)) else {
            return out;
        };
        let Some(desk) = self.0.get_mut(&account) else {
            return out;
        };
        let Some(plan) = desk.plan.as_mut().filter(|plan| plan.sent.is_none()) else {
            return out;
        };
        let (sent, step) = match plan.command(desk.services.meetings(), server, offset) {
            Err(why) => {
                plan.problem = Some(why.to_owned());
                return out;
            }
            // It has nothing new, so there is nothing to do.
            Ok(None) => {
                out.join(self.discard(accounts, account, now));
                return out;
            }
            Ok(Some(Command::New(new))) => desk.services.plan(accounts, &new, DRAFT, now),
            Ok(Some(Command::Change(change))) => {
                desk.services.replan(accounts, &change, DRAFT, now)
            }
        };
        plan.problem = sent.is_none().then(|| super::NO_CHANCE.to_owned());
        plan.sent = sent;
        out.join(desk.carried(account, step, now));
        out
    }

    /// Gives the form up, and closes it.
    pub fn discard(&mut self, accounts: &mut Accounts, account: u64, now: Now) -> Outcome {
        if let Some(desk) = self.0.get_mut(&account) {
            desk.plan = None;
            desk.held.retain(|(text, _), _| *text != Text::Meeting);
        }
        let mut out = self.call(accounts, account, now, |services, accounts, now| {
            services.typed(accounts, DRAFT, String::new(), now)
        });
        out.closes.push((account, is_plan));
        out
    }

    /// Gives what someone writes to the store, if it doesn't have it yet.
    fn write_down(&mut self, accounts: &mut Accounts, account: u64, now: Now) -> Outcome {
        let mut out = Outcome::default();
        let Some(desk) = self.0.get_mut(&account) else {
            return out;
        };
        if desk.keep_at.take().is_none() {
            return out;
        }
        let comments = std::mem::take(&mut desk.comments);
        let mut drafts: Vec<(String, String)> = comments.into_iter().collect();
        let plan = desk.plan.as_ref().filter(|plan| plan.is_touched);
        drafts.extend(plan.map(|plan| (DRAFT.to_owned(), plan.text())));
        for (draft, text) in drafts {
            out.join(
                self.call(accounts, account, now, |services, accounts, now| {
                    services.typed(accounts, &draft, text, now)
                }),
            );
        }
        out
    }
}

/// Something to read from the server for a screen.
enum Read {
    Links,
    /// The files whose link ends with the connection to Google Drive.
    Affected,
    /// Has the server ask GitHub what waits.
    Queue,
    /// One that no list here has.
    Meeting(Id),
    Owners,
    Repositories(u64),
    Items(Shown),
    Thread(Subject),
    Files(Subject),
    Draft(String),
}

impl Read {
    /// What is younger than a minute isn't read again, unless `again` says so.
    fn run(self, services: &mut Services, accounts: &mut Accounts, again: bool, now: Now) -> Step {
        match self {
            Self::Links => services.refresh_links(accounts, now),
            Self::Affected => services.open_affected(accounts, now),
            Self::Queue => services.sync_queue(accounts, now),
            Self::Meeting(id) => services.open_meeting(accounts, &id, again, now),
            Self::Owners => services.open_owners(accounts, again, now),
            Self::Repositories(owner) => services.open_repositories(accounts, owner, again, now),
            Self::Items(shown) => services.open_items(accounts, &shown, again, now),
            Self::Thread(subject) => services.open_thread(accounts, &subject, again, now),
            Self::Files(subject) => services.open_files(accounts, &subject, now),
            Self::Draft(draft) => services.open_draft(accounts, &draft, now),
        }
    }
}

impl Desk {
    /// The repositories of everyone who hasn't been paused by GitHub.
    fn repositories(&self, wants: impl Fn(u64) -> bool) -> Vec<Read> {
        let owners = self.services.github().owners().items().iter();
        let owners = owners.filter(|owner| !owner.suspended && wants(owner.id));
        owners.map(|owner| Read::Repositories(owner.id)).collect()
    }

    /// What to read when someone comes to this screen, or wants to see it anew.
    fn news(&self, pane: &Pane) -> Vec<Read> {
        match pane {
            Pane::Connections => vec![Read::Links],
            Pane::Meeting(id) => vec![Read::Meeting(id.clone())],
            Pane::Leave(Service::GoogleDrive) => vec![Read::Affected],
            Pane::Repositories => {
                let mut reads = vec![Read::Owners];
                reads.extend(self.repositories(|_| true));
                reads
            }
            Pane::Repository(shown) => vec![Read::Items(shown.clone())],
            Pane::Thread(subject) => vec![Read::Thread(subject.clone())],
            Pane::Comment(subject) => vec![Read::Draft(comment_draft(subject))],
            _ => vec![],
        }
    }

    /// What this screen needs and nobody has asked for yet, such as because the connection
    /// wasn't known before.
    fn misses(&self, pane: &Pane) -> Vec<Read> {
        if let Pane::Meeting(id) = pane {
            // Nobody says that one is missing before all others are here.
            let meetings = self.services.meetings();
            let is_missing = meetings.is_live() && meetings.get(id).is_none();
            let asks = is_missing && meetings.search(id).is_none();
            let one = asks.then(|| Read::Meeting(id.clone()));
            return one.into_iter().collect();
        }
        if self.services.links().active(Service::Github).is_none() {
            return vec![];
        }
        let github = self.services.github();
        match pane {
            Pane::Repositories if !is_asked(github.owners()) => vec![Read::Owners],
            Pane::Repositories => {
                self.repositories(|owner| !github.repositories(owner).is_some_and(is_asked))
            }
            Pane::Repository(shown) if !github.items(shown).is_some_and(is_asked) => {
                vec![Read::Items(shown.clone())]
            }
            Pane::Thread(subject) if github.thread(subject).is_none() => {
                vec![Read::Thread(subject.clone())]
            }
            Pane::Files(subject) => {
                let thread = github.thread(subject);
                let is_there = thread.is_some_and(|thread| is_asked(&thread.files));
                let files = (!is_there).then(|| Read::Files(subject.clone()));
                files.into_iter().collect()
            }
            _ => vec![],
        }
    }
}

impl Part for Desks {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        let mut out = Outcome::default();
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => {
                let there = accounts.all().iter();
                let there: Vec<(u64, Id)> = there
                    .map(|own: &Account| (own.number, own.kept.user.clone()))
                    .collect();
                self.0
                    .retain(|number, _| there.iter().any(|(own, _)| own == number));
                for (number, me) in there {
                    if self.0.contains_key(&number) {
                        continue;
                    }
                    let own = me.clone();
                    let (services, step) = Services::new(accounts, number, me, Return::App, now);
                    self.0.insert(number, Desk::new(own, services));
                    out.join(self.call(accounts, number, now, |_, _, _| step));
                    // So that the button and the question before signing out know of it.
                    out.join(self.call(accounts, number, now, |services, accounts, now| {
                        services.open_draft(accounts, DRAFT, now)
                    }));
                }
            }
            Told::Left { number, .. } => {
                self.0.remove(number);
            }
            _ => {
                for number in self.accounts() {
                    if self.0[&number].services.concerns(told) {
                        out.join(self.call(accounts, number, now, |services, accounts, now| {
                            services.told(accounts, told, now)
                        }));
                    }
                }
            }
        }
        out
    }

    fn wake(&self) -> Option<u64> {
        let desks = self.0.values();
        let wakes = desks.flat_map(|desk| [desk.wake, desk.keep_at, desk.minute]);
        wakes.flatten().min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for account in self.accounts() {
            let desk = &self.0[&account];
            let is_due = |at: Option<u64>| at.is_some_and(|at| at <= now.ticks);
            let (keeps, wakes) = (is_due(desk.keep_at), is_due(desk.wake));
            if keeps {
                out.join(self.write_down(accounts, account, now));
            }
            if wakes {
                out.join(self.call(accounts, account, now, Services::tick));
            }
        }
        out
    }

    fn is_busy(&self) -> bool {
        let mut desks = self.0.values();
        desks.any(|desk| desk.plan.as_ref().is_some_and(|plan| plan.sent.is_some()))
    }

    fn pause(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for account in self.accounts() {
            out.join(self.write_down(accounts, account, now));
        }
        for desk in self.0.values_mut() {
            desk.rests = true;
        }
        out
    }

    fn is_resting(&self) -> bool {
        let mut desks = self.0.values();
        desks.any(|desk| desk.rests && desk.running > 0)
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        for desk in self.0.values_mut() {
            desk.rests = false;
        }
        Outcome::default()
    }

    fn page(&self, _: &Accounts, (account, paper): (u64, &Paper), _: Now) -> Option<paper::Page> {
        match paper {
            Paper::Services(Text::Meeting) => self.of(account)?.page(account),
            Paper::Services(Text::Comment(draft)) => self.of(account)?.comment_page(account, draft),
            Paper::Board(_)
            | Paper::Note(_)
            | Paper::NoteName(_)
            | Paper::Setting(..)
            | Paper::People(_) => None,
        }
    }

    fn held(&mut self, (account, paper, field): At<'_>) -> Option<&mut Held> {
        let Paper::Services(text) = paper else {
            return None;
        };
        let desk = self.0.get_mut(&account).filter(|_| field < fields(text))?;
        Some(desk.held.entry((text.clone(), field)).or_default())
    }

    fn wrote(
        &mut self,
        _: &mut Accounts,
        (account, paper, field): At<'_>,
        typing: Typing,
        now: Now,
    ) -> Outcome {
        let desk = self.0.get_mut(&account);
        let (Paper::Services(text), Some(desk)) = (paper, desk) else {
            return Outcome::default();
        };
        let form = desk.plan.as_ref().map(|plan| &plan.form);
        let known = match (text, field, form) {
            (Text::Comment(draft), 0, _) => desk.written(draft).to_owned(),
            (Text::Meeting, 0, Some(form)) => form.title.clone(),
            (Text::Meeting, 1, Some(form)) => form.description.clone(),
            _ => return Outcome::default(),
        };
        let held = desk.held.entry((text.clone(), field)).or_default();
        let both = held.wrote(typing.text, typing.chosen, typing.is_composing, &known);
        if both == known {
            return Outcome::default();
        }
        if let Text::Comment(draft) = text {
            desk.comments.insert(draft.clone(), both);
            desk.keep_at.get_or_insert(now.ticks + SOON);
        } else if let Some(plan) = &mut desk.plan {
            if field == 0 {
                plan.form.title = both;
            } else {
                plan.form.description = both;
            }
            desk.touched(now);
        }
        Outcome::default()
    }
}
