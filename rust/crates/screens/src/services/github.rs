//! What GitHub has for the person: what waits for them, repositories, issues and pull requests,
//! what people said about them, and the changes. `aulora-connections` reads all of it with their
//! own account, and nobody else sees it.

use aulora_api::{
    connections::Service,
    github::{File, Filter, Item, Kind as Sort, Repository},
};
use aulora_client_connections::{
    day::read_moment,
    github::{
        FILTERS, MAX_COMMENT, Named, Said, change, filter, matches, mergeable, no_lines, parts,
        queue, reason, size, state, talk, threads, verdict,
    },
    patch,
};
use aulora_connections::{
    GitHub, Letter, List as Pages, Shown, Standing, Subject, Thread, Wish, comment_draft,
};

use super::{
    Act, Pane, Text, open,
    seen::{Seen, listed, unread},
};
use crate::{
    Numbers,
    asking::{Ask, Choice, Pick},
    paper::Paper,
    prose::{self, Prose},
    rows::List,
    view::{Action, Button, Kind, Shape, Spot, View},
};

const ABOUT: &str =
    "Connect your GitHub account to see your repositories, issues and pull requests here.";
const PUBLIC: &str = "Everyone who can see this on GitHub sees your comment.";
/// More lines of one file are only shown when someone wants them.
const FEW: usize = 400;

/// How much waits for the person, for the badge.
pub(super) fn waiting(github: &GitHub) -> usize {
    let kept = github.queue().get();
    let groups = kept.map(|kept| queue(&kept.items)).unwrap_or_default();
    groups.iter().map(|(_, items)| items.len()).sum()
}

/// Whether someone has asked for a list, also if that failed. Then the person decides about
/// another try.
pub(super) fn is_asked<T: Named>(list: &Pages<T>) -> bool {
    list.at().is_some() || list.is_loading() || list.problem().is_some()
}

/// What stands above an issue or a pull request, such as "maps#7".
fn short(subject: &Subject) -> String {
    let name = parts(&subject.repository).map_or(subject.repository.as_str(), |(_, name)| name);
    format!("{name}#{}", subject.number)
}

fn of(item: &Item) -> Subject {
    Subject {
        repository: item.repository.clone(),
        kind: item.kind,
        number: item.number,
    }
}

/// Such as "Open pull requests".
fn named(kind: Sort, one: Filter) -> String {
    let kinds = match kind {
        Sort::Issue => "issues",
        Sort::Pull => "pull requests",
    };
    format!("{} {kinds}", filter(one))
}

/// All that one repository can show.
fn choices(account: u64, shown: &Shown) -> Pick {
    let kinds = [Sort::Pull, Sort::Issue].into_iter();
    let all = kinds.flat_map(|kind| FILTERS.into_iter().map(move |one| (kind, one)));
    let options = all.map(|(kind, filter)| {
        let next = Shown {
            repository: shown.repository.clone(),
            kind,
            filter,
        };
        let is_chosen = next == *shown;
        Choice::new(
            named(kind, filter),
            is_chosen,
            super::action(account, Act::Show(next)),
        )
    });
    Pick {
        title: "Show".into(),
        text: None,
        options: options.collect(),
    }
}

impl Seen<'_> {
    /// Stands there instead of everything else until an account is connected.
    fn unconnected(&self, title: &str, numbers: &mut Numbers) -> Option<View> {
        if self.is_connected(Service::Github) {
            return None;
        }
        let all = self.desk.services.links().all();
        let mut list = self.list(numbers, "unconnected");
        let is_known = all.get().is_some();
        if is_known {
            list.row("about", "", ABOUT);
        }
        let mut view = listed(title, None, list);
        if is_known {
            let connect = self.connect_button(Service::Github);
            view.shape.buttons.extend(connect);
            let all = self.act(Act::Open(Pane::Connections));
            let all = Button::other(all, "Connected accounts");
            view.shape.buttons.push(all);
            view.status = self.stage().map(str::to_owned);
        } else {
            view.status = self.old(all.at(), all.is_loading(), all.problem());
        }
        Some(view)
    }

    fn item(&self, key: &str, one: &Item, list: &mut List<'_>) {
        let mut about = vec![
            format!("{}#{}", one.repository, one.number),
            state(one.state, one.draft).to_owned(),
        ];
        about.extend(one.author.iter().map(|author| format!("by {author}")));
        if !one.labels.is_empty() {
            about.push(one.labels.join(", "));
        }
        let to = self.act(Act::Open(Pane::Thread(of(one))));
        let row = list.tap(key, one.title.clone(), about.join(" · "), to, "Open");
        row.at = read_moment(&one.updated_at);
    }

    /// Reviews and work that wait for the person, and the way to everything else.
    pub fn github(&self, numbers: &mut Numbers) -> View {
        let number = self.account.number;
        if let Some(view) = self.unconnected("GitHub", numbers) {
            return view;
        }
        let github = self.desk.services.github();
        let mut list = self.list(numbers, "github");
        let to = open(number, Pane::Repositories);
        list.tap(
            "repositories",
            "Repositories",
            "Issues and pull requests",
            to,
            "Open",
        );
        let kept = github.queue();
        let groups = kept.get().map(|kept| queue(&kept.items));
        let is_empty = groups.as_ref().is_some_and(Vec::is_empty);
        for (why, items) in groups.into_iter().flatten() {
            list.heading(reason(why));
            for one in items {
                let key = format!("waiting {}#{}", one.repository, one.number);
                self.item(&key, one, &mut list);
            }
        }
        if is_empty {
            let words = "Nothing waits for you. Reviews, changes and issues that need you show up \
                here.";
            list.row("nothing", "", words);
        }
        let mut view = listed("GitHub", Some(Spot::GitHub(number)), list);
        let sync = Button::other(self.act(Act::Refresh), "Refresh");
        view.shape.buttons.push(sync);
        view.status = self.old(kept.at(), kept.is_loading(), kept.problem());
        view
    }

    fn repository(&self, one: &Repository, list: &mut List<'_>) {
        let (_, short) = parts(&one.name).unwrap_or(("", one.name.as_str()));
        let mut about = vec![];
        about.extend(one.private.then_some("Private"));
        about.extend(one.archived.then_some("Archived"));
        about.extend(one.description.as_deref());
        let shown = Shown {
            repository: one.name.clone(),
            kind: Sort::Pull,
            filter: Filter::Open,
        };
        let to = self.act(Act::Open(Pane::Repository(shown)));
        let key = format!("repository {}", one.name);
        list.tap(&key, short, about.join(" · "), to, "Open");
    }

    /// The person's repositories, by whom they belong to.
    pub fn repositories(&self, numbers: &mut Numbers) -> View {
        let number = self.account.number;
        if let Some(view) = self.unconnected("Repositories", numbers) {
            return view;
        }
        let github = self.desk.services.github();
        let owners = github.owners();
        let words = self.desk.find.as_str();
        let mut list = self.list(numbers, "repositories");
        let mut found = 0;
        for owner in owners.items() {
            let (id, name) = (owner.id, &owner.account);
            let pages = github.repositories(id);
            let rows = pages.iter().flat_map(|pages| pages.items());
            let rows: Vec<&Repository> = rows.filter(|one| matches(one, words)).collect();
            let has_more = pages.is_some_and(|pages| {
                pages.pages().next().is_some() && pages.pages().is_begun() && !pages.is_loading()
            });
            found += rows.len();
            let note = if owner.suspended {
                Some("GitHub has paused Aulora’s access here.".to_owned())
            } else {
                let problem = pages.and_then(|pages| pages.problem());
                problem.map(|problem| problem.message.clone())
            };
            // Nothing here has these words, and nothing is left to load.
            if rows.is_empty() && note.is_none() && !has_more && !words.trim().is_empty() {
                continue;
            }
            list.row(&format!("owner {id}"), name.clone(), "")
                .is_heading = true;
            if let Some(note) = note {
                list.row(&format!("note {id}"), "", note);
            }
            for one in rows {
                self.repository(one, &mut list);
            }
            if has_more {
                let more = self.act(Act::MoreRepositories(id));
                let words = format!("Show more of {name}");
                list.tap(&format!("more {id}"), words, "", more, "Show");
            }
        }
        if owners.pages().next().is_some() && owners.pages().is_begun() && !owners.is_loading() {
            let more = self.act(Act::MoreOwners);
            list.tap("more owners", "Show more", "", more, "Show");
        }
        if owners.pages().is_empty() {
            let words = "Aulora can’t see any repository yet. Install its GitHub App where yours \
                are.";
            list.row("none", "", words);
        }
        if let Some(url) = github.install_url() {
            let to = self.act(Act::Browse(url.to_owned()));
            list.tap("install", "Choose repositories at GitHub", "", to, "Open");
        }
        let mut view = listed("Repositories", Some(Spot::Repositories(number)), list);
        view.shape.fields = vec![Kind::Find];
        let refresh = Button::other(self.act(Act::Refresh), "Refresh");
        view.shape.buttons.push(refresh);
        let nothing = found == 0 && !words.trim().is_empty();
        let nothing = nothing.then(|| "No repository has these words.".to_owned());
        view.status = self
            .old(owners.at(), owners.is_loading(), owners.problem())
            .or(nothing);
        view
    }

    /// The issues or pull requests of one repository.
    pub fn items(&self, numbers: &mut Numbers, shown: &Shown) -> View {
        if let Some(view) = self.unconnected(&shown.repository, numbers) {
            return view;
        }
        let number = self.account.number;
        let pages = self.desk.services.github().items(shown);
        let mut list = self.list(numbers, format!("items {}", shown.repository));
        let pick = Action::Pick(number, Box::new(choices(number, shown)));
        let title = named(shown.kind, shown.filter);
        list.tap("shown", title, "Choose what you see", pick, "Change");
        for one in pages.into_iter().flat_map(|pages| pages.items()) {
            let key = format!("item {:?} {}", one.kind, one.number);
            self.item(&key, one, &mut list);
        }
        if let Some(pages) = pages {
            let is_begun = pages.pages().is_begun();
            // A page can be empty with more after it.
            if pages.pages().next().is_some() && is_begun && !pages.is_loading() {
                let more = self.act(Act::MoreItems(shown.clone()));
                list.tap("more", "Show more", "", more, "Show");
            }
            if pages.pages().is_empty() {
                list.row("nothing", "", "There is nothing like that here.");
            }
        }
        let mut view = listed(shown.repository.clone(), None, list);
        let refresh = Button::other(self.act(Act::Refresh), "Refresh");
        view.shape.buttons.push(refresh);
        view.status = match pages {
            Some(pages) => self.old(pages.at(), pages.is_loading(), pages.problem()),
            None => Some("Loading…".into()),
        };
        view
    }

    /// One issue or pull request: what it says, and what people said about it.
    pub fn thread(&self, numbers: &mut Numbers, subject: &Subject) -> View {
        let title = short(subject);
        if let Some(view) = self.unconnected(&title, numbers) {
            return view;
        }
        let nothing = Thread::default();
        let thread = self.desk.services.github().thread(subject);
        let thread = thread.unwrap_or(&nothing);
        let screen = format!("thread {}#{}", subject.repository, subject.number);
        let mut list = self.list(numbers, screen);
        let mut buttons = vec![];
        if let Some(detail) = thread.detail.get() {
            self.top(subject, thread, &mut list);
            self.talk(subject, thread, &mut list);
            // Without the page nobody knows what a comment would be about.
            let write = self.act(Act::Open(Pane::Comment(subject.clone())));
            buttons.push(Button::main(write, "Comment"));
            let to = self.act(Act::Browse(detail.item.url.clone()));
            buttons.push(Button::other(to, "Open on GitHub"));
        }
        buttons.push(Button::other(self.act(Act::Refresh), "Refresh"));
        let mut view = listed(title, None, list);
        view.shape.buttons = buttons;
        let detail = &thread.detail;
        view.status = self.old(detail.at(), detail.is_loading(), detail.problem());
        view
    }

    /// What it is, and how it stands.
    fn top(&self, subject: &Subject, thread: &Thread, list: &mut List<'_>) {
        let Some(detail) = thread.detail.get() else {
            return;
        };
        let one = &detail.item;
        let mut about = vec![state(one.state, one.draft).to_owned()];
        about.extend(
            one.author
                .iter()
                .map(|author| format!("opened by {author}")),
        );
        let row = list.row("title", one.title.clone(), about.join(" · "));
        row.at = read_moment(&detail.created_at);
        let to = Shown {
            repository: subject.repository.clone(),
            kind: subject.kind,
            filter: Filter::Open,
        };
        let to = self.act(Act::Open(Pane::Repository(to)));
        let name = subject.repository.clone();
        list.tap("repository", "Repository", name, to, "Open");
        let mut people = |key: &str, title: &str, names: &[String]| {
            if !names.is_empty() {
                list.row(key, title, names.join(", "));
            }
        };
        if let Some(pull) = &detail.pull {
            people("reviewers", "Reviewers", &pull.reviewers);
        }
        people("assigned", "Assigned to", &detail.assignees);
        people("labels", "Labels", &one.labels);
        if let Some(pull) = &detail.pull {
            let mut about = vec![format!("{} into {}", pull.head, pull.base)];
            about.extend(mergeable(one, pull).map(str::to_owned));
            list.row("branches", "Branches", about.join(". "));
            let to = self.act(Act::Open(Pane::Files(subject.clone())));
            list.tap("changes", "Changes", size(pull), to, "Open");
        }
        match detail.body.trim() {
            "" => {
                list.row("body", "", "No description.");
            }
            body => self.text("body", body, list),
        }
    }

    /// Everything that was said, in the order of time, and what waits to be sent.
    fn talk(&self, subject: &Subject, thread: &Thread, list: &mut List<'_>) {
        let said = talk(thread.comments.items(), thread.reviews.items());
        if !said.is_empty() {
            list.heading("Conversation");
        }
        for one in said {
            let (key, what, body) = match one {
                Said::Comment(one) => (format!("comment {}", one.id), "Commented", &one.body),
                Said::Review(one) => (format!("review {}", one.id), verdict(one), &one.body),
            };
            let row = list.row(&key, one.author(), what);
            row.at = one.at();
            self.text(&key, body.trim(), list);
        }
        let lines = threads(thread.lines.items());
        if !lines.is_empty() {
            list.heading("On lines of the changes");
        }
        for thread in lines {
            let first = thread[0];
            let place = match first.line {
                Some(line) => format!("{}, line {line}", first.path),
                None => format!("{}, on a line that has changed since", first.path),
            };
            list.row(&format!("place {}", first.id), "", place);
            for one in thread {
                let key = format!("line {}", one.id);
                let author = one.author.as_deref().unwrap_or("ghost");
                list.row(&key, author, "").at = read_moment(&one.created_at);
                self.text(&key, one.body.trim(), list);
            }
        }
        let (comments, reviews) = (&thread.comments, &thread.reviews);
        let problems = [
            comments.problem(),
            reviews.problem(),
            thread.lines.problem(),
        ];
        if let Some(problem) = problems.into_iter().flatten().next() {
            list.row("problem", "", problem.message.clone());
        }
        // The others are only asked for with a pull request.
        let is_pull = subject.kind == Sort::Pull;
        let rest = reviews.pages().next().or(thread.lines.pages().next());
        let has_more = comments.pages().next().is_some() || (is_pull && rest.is_some());
        let is_loading = comments.is_loading() || reviews.is_loading();
        if comments.pages().is_begun() && has_more && !is_loading {
            let more = self.act(Act::MoreTalk(subject.clone()));
            list.tap("more", "Show more comments", "", more, "Show");
        }
        self.letters(subject, list);
    }

    /// Comments that GitHub doesn't have yet, or that were refused. Nobody may think that they
    /// are there.
    fn letters(&self, subject: &Subject, list: &mut List<'_>) {
        let own = self.desk.services.letters().iter().filter(|letter| {
            let Wish::Comment {
                repository, number, ..
            } = &letter.wish
            else {
                return false;
            };
            *number == subject.number && repository.eq_ignore_ascii_case(&subject.repository)
        });
        for letter in own {
            let op = &letter.op;
            let Wish::Comment { body, .. } = &letter.wish else {
                continue;
            };
            let words = letter.standing.words();
            list.row(&format!("letter {op}"), "Your comment", words);
            self.text(&format!("letter {op}"), body, list);
            if matches!(letter.standing, Standing::Refused(_)) {
                self.refused(letter, list);
            }
        }
    }

    /// What someone can do with something that GitHub or Google didn't take.
    pub(super) fn refused(&self, letter: &Letter, list: &mut List<'_>) {
        let op = &letter.op;
        // Nobody else has the words any more.
        if let Some(text) = letter.wish.text(self.today(), self.offset) {
            let copy = self.act(Act::CopyText(text));
            list.tap(
                &format!("copy {op}"),
                "Copy what you wrote",
                "",
                copy,
                "Copy",
            );
        }
        let (again, words) = match self.desk.services.other_author(letter) {
            None => (self.act(Act::TryAgain(op.clone())), "Try again".to_owned()),
            // Everybody sees who has written it, so nobody becomes that by itself.
            Some(name) => {
                let ask = Ask {
                    title: format!("Send it as {name}?"),
                    text: "You wrote this with another GitHub account.".into(),
                    word: format!("Send as {name}"),
                    is_danger: false,
                    then: self.act(Act::SendAs(op.clone(), name.to_owned())),
                };
                let ask = Action::Ask(self.account.number, Box::new(ask));
                (ask, format!("Send as {name}"))
            }
        };
        list.tap(&format!("again {op}"), words, "", again, "Send");
        let gone = self.act(Act::GiveUp(op.clone()));
        let row = list.tap(&format!("gone {op}"), "Discard", "", gone, "Discard");
        row.is_danger = true;
    }

    /// The changed files of a pull request.
    pub fn files(&self, numbers: &mut Numbers, subject: &Subject) -> View {
        let title = format!("Changes in {}", short(subject));
        if let Some(view) = self.unconnected(&title, numbers) {
            return view;
        }
        let screen = format!("files {}#{}", subject.repository, subject.number);
        let mut list = self.list(numbers, screen);
        let thread = self.desk.services.github().thread(subject);
        let Some(files) = thread.map(|thread| &thread.files) else {
            return unread(&title);
        };
        for file in files.items() {
            let mut about = vec![change(file).to_owned()];
            about.extend(file.previous_path.iter().map(|old| format!("was {old}")));
            about.push(format!("+{} −{}", file.additions, file.deletions));
            let to = Pane::File(subject.clone(), file.path.clone(), false);
            let to = self.act(Act::Open(to));
            let key = format!("file {}", file.path);
            list.tap(&key, file.path.clone(), about.join(" · "), to, "Open");
        }
        let has_more = files.pages().next().is_some() && files.pages().is_begun();
        if (has_more || files.problem().is_some()) && !files.is_loading() {
            let words = if has_more {
                "Show more files"
            } else {
                "Try again"
            };
            let more = self.act(Act::MoreFiles(subject.clone()));
            list.tap("more", words, "", more, "Load");
        }
        let mut view = listed(title, None, list);
        view.status = self.old(files.at(), files.is_loading(), files.problem());
        view
    }

    /// The changed lines of one file.
    pub fn file(
        &self,
        numbers: &mut Numbers,
        subject: &Subject,
        path: &str,
        is_whole: bool,
    ) -> View {
        let title = path.rsplit('/').next().unwrap_or(path);
        let thread = self.desk.services.github().thread(subject);
        let files = thread
            .map(|thread| thread.files.items())
            .unwrap_or_default();
        let screen = format!("file {}#{} {path}", subject.repository, subject.number);
        let mut list = self.list(numbers, screen);
        let Some(file) = files.iter().find(|file| file.path == path) else {
            let mut view = listed(title, None, list);
            view.status = Some("This file isn’t here any more.".into());
            return view;
        };
        list.row("path", path, change(file));
        match no_lines(file) {
            Some(why) => {
                list.row("why", "", why);
            }
            None => self.patch(subject, file, is_whole, &mut list),
        }
        listed(title, None, list)
    }

    fn patch(&self, subject: &Subject, file: &File, is_whole: bool, list: &mut List<'_>) {
        let all = patch::lines(file.patch.as_deref().unwrap_or_default());
        let count = if is_whole {
            all.len()
        } else {
            all.len().min(FEW)
        };
        for (at, one) in all[..count].iter().enumerate() {
            let kind = match one.kind {
                patch::Kind::Added => prose::Kind::Added,
                patch::Kind::Removed => prose::Kind::Removed,
                patch::Kind::Same => prose::Kind::Code,
                patch::Kind::Place | patch::Kind::Note => prose::Kind::Paragraph,
            };
            let text = one.text.replace('\t', "    ");
            let words = match one.new.or(one.old) {
                Some(number) => format!("{number}  {text}"),
                None => text,
            };
            let row = list.row(&format!("line {at}"), "", words);
            row.prose = Some(Prose {
                // They stand below each other without a space, and nobody hears "Code" each time.
                goes_on: at > 0,
                ..Prose::plain(kind)
            });
        }
        let rest = all.len() - count;
        if rest > 0 {
            let whole = Pane::File(subject.clone(), file.path.clone(), true);
            let words = format!("Show {rest} more lines");
            list.tap("whole", words, "", self.act(Act::Whole(whole)), "Show");
        }
    }

    /// Where someone writes a comment.
    pub fn comment(&self, subject: &Subject) -> View {
        let paper = Paper::Services(Text::Comment(comment_draft(subject)));
        let is_online = self.desk.services.is_online();
        let offline = "You’re offline. Your comment is sent once you’re connected.";
        View {
            shape: Shape {
                title: format!("Comment on {}", short(subject)),
                text: Some(PUBLIC.into()),
                goes_back: true,
                paper: Some((self.account.number, paper)),
                ..Shape::default()
            },
            status: (!is_online).then(|| offline.to_owned()),
            busy: false,
            rows: vec![],
        }
    }
}

/// How many characters of a comment are too many.
pub(super) fn over(comment: &str) -> usize {
    comment.trim().chars().count().saturating_sub(MAX_COMMENT)
}
