//! One issue or pull request: what it says, what people said about it, and its changes.
use crate::{
    going::Going,
    hub::hub,
    list::{List, foot, get},
    make::MakeCard,
    repository,
};
use aulora_api::{
    Id,
    access::{Addon, Permission},
    connections::Service,
    github::{
        Comment, Comments, Detail, File, Files, GetItem, Kind, Review, ReviewComment,
        ReviewComments, Reviews, SendComment, Sent,
    },
};
use aulora_client_connections::{
    day::read_moment,
    github::{
        OTHER_AUTHOR, Said, UNKNOWN_AUTHOR, change, check, mergeable, no_lines, size, state, talk,
        threads, verdict,
    },
    patch::{self, lines},
    words::ago,
};
use aulora_web_client::{Name, page_of};
use aulora_web_connections::{hides, links, offset};
use aulora_web_identity::Once;
use aulora_web_shell::{Draft, Place, Shell, UNSETTLED, UNSTORED};
use aulora_web_ui::{Confirm, For, Show, TextArea, icon, icons};
use aulora_web_workspace::{copy, document, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::hash::Hash;

/// So many lines of a file are drawn at first.
const FEW: usize = 400;

#[derive(Clone, Copy)]
struct Thread {
    shell: Shell,
    repository: StoredValue<String>,
    kind: Kind,
    number: u64,
    detail: RwSignal<Option<Detail>>,
    problem: RwSignal<Option<String>>,
    busy: RwSignal<bool>,
    comments: List<Comment>,
    reviews: List<Review>,
    lines: List<ReviewComment>,
    files: List<File>,
    /// Whether the changes are on screen, and not the conversation.
    changed: RwSignal<bool>,
    /// The paths of the files whose lines somebody reads.
    opened: StoredValue<Vec<String>>,
}

impl Thread {
    fn load(self) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        let fetch = GetItem {
            repository: self.repository.get_value(),
            kind: self.kind,
            number: self.number,
        };
        spawn_local(async move {
            let found = get(self.shell, &fetch).await;
            if self.busy.try_set(false).is_some() {
                return;
            }
            match found {
                Ok(found) => {
                    self.problem.set(None);
                    self.detail.set(Some(found));
                }
                Err(failure) => {
                    if hides(&failure) {
                        self.detail.set(None);
                    }
                    self.problem.set(Some(failure.message));
                }
            }
        });
        self.load_comments(1);
        if self.kind == Kind::Pull {
            self.load_reviews(1);
            self.load_lines(1);
        }
    }

    /// Reads everything again. The files belong to the commits of before, so they never stand
    /// beside what is new.
    fn refresh(self) {
        self.load();
        if self.kind != Kind::Pull {
            return;
        }
        if self.changed.get_untracked() {
            self.load_files(1);
        } else {
            // They are read when somebody looks at them.
            self.files.clear();
        }
    }

    fn load_comments(self, page: u32) {
        let (repository, number) = (self.repository.get_value(), self.number);
        let fetch = Comments {
            repository,
            number,
            page,
        };
        self.comments.load(self.shell, page, fetch);
    }

    fn load_reviews(self, page: u32) {
        let (repository, number) = (self.repository.get_value(), self.number);
        let fetch = Reviews {
            repository,
            number,
            page,
        };
        self.reviews.load(self.shell, page, fetch);
    }

    fn load_lines(self, page: u32) {
        let (repository, number) = (self.repository.get_value(), self.number);
        let fetch = ReviewComments {
            repository,
            number,
            page,
        };
        self.lines.load(self.shell, page, fetch);
    }

    fn load_files(self, page: u32) {
        let (repository, number) = (self.repository.get_value(), self.number);
        let fetch = Files {
            repository,
            number,
            page,
        };
        self.files.load_anew(self.shell, page, fetch);
    }

    fn next_talk(self) {
        fn next<T: aulora_client_connections::github::Named + Clone + Send + Sync + 'static>(
            list: List<T>,
        ) -> Option<u32> {
            list.next()
        }
        if let Some(page) = next(self.comments) {
            self.load_comments(page);
        }
        if self.kind == Kind::Pull {
            if let Some(page) = next(self.reviews) {
                self.load_reviews(page);
            }
            if let Some(page) = next(self.lines) {
                self.load_lines(page);
            }
        }
    }

    /// The end of the conversation is another one now.
    fn commented(self) {
        let (repository, number) = (self.repository.get_value(), self.number);
        self.comments.load_again(self.shell, move |page| Comments {
            repository: repository.clone(),
            number,
            page,
        });
    }

    fn when(self, text: &str) -> String {
        let now = self.shell.live().server_time();
        let at = read_moment(text);
        at.map(|at| ago(at, now, &offset)).unwrap_or_default()
    }
}

fn entry(head: String, body: &str) -> AnyView {
    let body = body.trim();
    let body = (!body.is_empty()).then(|| document(body, 3, None));
    view! {
        <article class="theirs">
            <p class="hint">{head}</p>
            <div class="document-text">{body}</div>
        </article>
    }
    .into_any()
}

fn said(thread: Thread, one: Said<'_>) -> AnyView {
    let (when, what, body) = match one {
        Said::Comment(comment) => (&*comment.created_at, "commented", &comment.body),
        Said::Review(review) => (
            review.submitted_at.as_deref().unwrap_or_default(),
            verdict(review),
            &review.body,
        ),
    };
    let head = format!("{} · {what} {}", one.author(), thread.when(when));
    entry(head, body)
}

fn conversation(thread: Thread) -> AnyView {
    let all = move || {
        let (comments, reviews) = (thread.comments.items(), thread.reviews.items());
        let all = talk(&comments, &reviews);
        all.into_iter().map(|one| said(thread, one)).collect_view()
    };
    let on_lines = move || {
        let comments = thread.lines.items();
        let all = threads(&comments);
        if all.is_empty() {
            return None;
        }
        let group = |own: Vec<&ReviewComment>| {
            let first = own[0];
            let place = match first.line {
                Some(line) => format!("{}, line {line}", first.path),
                None => format!("{}, on a line that has changed since", first.path),
            };
            let entries = own.into_iter().map(|one| {
                let author = one.author.as_deref().unwrap_or("ghost");
                entry(
                    format!("{author} · {}", thread.when(&one.created_at)),
                    &one.body,
                )
            });
            view! {
                <section class="stack">
                    <h3>{place}</h3>
                    {entries.collect_view()}
                </section>
            }
        };
        let groups = all.into_iter().map(group).collect_view();
        Some(view! {
            <h2>"On lines of the changes"</h2>
            {groups}
        })
    };
    let busy = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        let some = [thread.comments.busy, thread.reviews.busy, thread.lines.busy];
        busy.set(some.iter().any(|busy| busy.get()));
        let why = [
            thread.comments.problem,
            thread.reviews.problem,
            thread.lines.problem,
        ];
        problem.set(why.iter().find_map(|why| why.get()));
    });
    let more = Signal::derive(move || {
        let pull = thread.kind == Kind::Pull;
        thread.comments.has_more() || pull && (thread.reviews.has_more() || thread.lines.has_more())
    });
    view! {
        <div class="stack">{all} {on_lines}</div>
        {foot(busy, problem, more, move || thread.next_talk())}
    }
    .into_any()
}

/// One changed file. Its lines are drawn when someone opens it. It is drawn anew with each other
/// patch, and stays open then.
fn file(one: File, opened: StoredValue<Vec<String>>) -> AnyView {
    let open = RwSignal::new(opened.with_value(|all| all.contains(&one.path)));
    let whole = RwSignal::new(false);
    let mut name = match &one.previous_path {
        Some(old) => format!("{old} → {}", one.path),
        None => one.path.clone(),
    };
    name.push_str(&format!(
        " · {} · +{} −{}",
        change(&one),
        one.additions,
        one.deletions
    ));
    let one = StoredValue::new(one);
    let shown = move || {
        if !open.get() {
            return None;
        }
        one.with_value(|one| {
            if let Some(why) = no_lines(one) {
                return Some(view! { <p class="hint">{why}</p> }.into_any());
            }
            let all = lines(one.patch.as_deref().unwrap_or_default());
            let count = if whole.get() {
                all.len()
            } else {
                all.len().min(FEW)
            };
            let rest = all.len() - count;
            let rows = all[..count].iter().map(|line| {
                let class = match line.kind {
                    patch::Kind::Added => "added",
                    patch::Kind::Removed => "removed",
                    _ => "",
                };
                let number = line.new.or(line.old).map(|line| line.to_string());
                view! {
                    <li class=class>
                        <span class="spoken">{line.kind.name()} ": "</span>
                        <span class="line-number" aria-hidden="true">
                            {number}
                        </span>
                        {line.text.to_owned()}
                    </li>
                }
            });
            let more = (rest > 0).then(|| {
                view! {
                    <button class="button" type="button" on:click=move |_| whole.set(true)>
                        {format!("Show {rest} more lines")}
                    </button>
                }
            });
            // It scrolls sideways, so the keyboard has to reach it.
            Some(
                view! {
                    <ol class="changes" role="list" tabindex="0" aria-label=one.path.clone()>
                        {rows.collect_view()}
                    </ol>
                    {more}
                }
                .into_any(),
            )
        })
    };
    let toggle = move |_| {
        let is_open = !open.get_untracked();
        let path = one.with_value(|one| one.path.clone());
        opened.update_value(|all| {
            all.retain(|own| *own != path);
            if is_open {
                all.push(path);
            }
        });
        open.set(is_open);
    };
    view! {
        <li class="stack">
            <button
                class="place"
                type="button"
                aria-expanded=move || open.get().to_string()
                on:click=toggle
            >
                {name}
            </button>
            {shown}
        </li>
    }
    .into_any()
}

/// Everything that is drawn of it. The same file is another one after the next commit.
fn shown_as(one: &File) -> impl Hash + use<> {
    let (path, previous) = (one.path.clone(), one.previous_path.clone());
    let about = (one.status.clone(), one.additions, one.deletions);
    (path, previous, about, one.patch.clone())
}

fn changes(thread: Thread) -> AnyView {
    let files = thread.files;
    let is_coming = files.busy.get_untracked();
    if !is_coming && !files.pages.with_untracked(|pages| pages.is_begun()) {
        thread.load_files(1);
    }
    let next = move || files.next().unwrap_or(1);
    let more = Signal::derive(move || {
        files.has_more()
            && (files.problem.with(Option::is_some) || files.pages.with(|pages| pages.is_begun()))
    });
    view! {
        <p class="hint" role="status">
            {move || files.busy.get().then_some("Loading…")}
        </p>
        <ul role="list" class="stack" aria-label="Changed files">
            <For each=move || files.items() key=shown_as let(one)>
                {file(one, thread.opened)}
            </For>
        </ul>
        {foot(files.busy, files.problem, more, move || thread.load_files(next()))}
    }
    .into_any()
}

/// What is stored beside words that came back. It is a form and not a text, so nobody ever gets it
/// to read, as they do with words that found no place.
fn signed(account: &str) -> String {
    match account {
        "" => String::new(),
        account => {
            let signed = serde_json::json!({ "account": account });
            serde_json::to_string(&signed).unwrap_or_default()
        }
    }
}

/// Where someone writes. The words stay here until the server has them, and come back if
/// GitHub doesn't take them.
fn composer(thread: Thread) -> AnyView {
    let shell = thread.shell;
    let hub = hub();
    let user = shell.user().get_untracked();
    let stream = format!("user:{}", user.as_ref().map(Id::as_str).unwrap_or_default());
    let place = thread.repository.with_value(|name| name.to_lowercase());
    let slot = format!("comment.{place}#{}", thread.number);
    let draft = Draft::new(shell, stream.clone(), slot.clone());
    let text = draft.text;
    // The GitHub account that the words were begun with. Everybody sees who has written a comment, so
    // they don't go out under another one by themselves.
    let author = Draft::new(shell, stream, format!("{slot}.author"));
    // Whether what stands here was begun in this view. It is stored apart from its account, so words
    // from before can be there without one. Then nobody knows whose they are, and somebody is asked.
    let is_begun_here = StoredValue::new(false);
    Effect::new(move |_| {
        let is_empty = text.with(|text| text.trim().is_empty());
        let has_author = author.text.with(|author| !author.is_empty());
        if is_empty {
            // Not before this browser has said what it has.
            is_begun_here.set_value(untrack(|| draft.keep()));
            if has_author {
                author.text.set(String::new());
            }
        } else if !has_author && is_begun_here.get_value() {
            let account = links().active(Service::Github).and_then(|one| one.account);
            if let Some(account) = account.filter(|account| !account.id.is_empty()) {
                author.text.set(signed(&account.id));
            }
        }
    });
    let asks = RwSignal::new(false);
    // The ID and the name of the account that the question is about, and why somebody is asked.
    let other = RwSignal::new((String::new(), String::new(), OTHER_AUTHOR));
    // What is on its way to GitHub.
    let going = RwSignal::new(None::<Id>);
    // First this browser stores it.
    let storing = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        let Some((id, sent)) = hub.sent.get() else {
            return;
        };
        if going.with_untracked(|going| *going != Some(id)) {
            return;
        }
        going.set(None);
        match sent {
            Sent::Failed { .. } => return,
            // They see here whether it is there.
            Sent::Unsure => {}
            Sent::Sending | Sent::Sent { .. } => shell.say("Your comment is on GitHub"),
        }
        thread.commented();
    });
    // Words that GitHub refused come back here, also after the page was closed.
    Effect::new(move |_| {
        let found = hub.going.with(|all| {
            let here = |one: &&Going| {
                let repository = thread.repository;
                repository.with_value(|name| one.is_about(name, thread.number))
            };
            let mut all = all.iter().filter(|one| one.refused.is_some());
            all.find(here).cloned()
        });
        let Some(one) = found else { return };
        let mut why = one.refused.unwrap_or_default();
        let is_same = text.with_untracked(|text| text.is_empty() || text.trim() == one.body);
        if is_same {
            text.set(one.body);
            is_begun_here.set_value(false);
            author.text.set(signed(&one.account));
            // They are a draft before they go from there, or a page that closes now loses them.
            if author.keep() && draft.keep() {
                hub.forget(&one.id);
            }
        } else {
            // Something newer is in the field.
            why.push_str(" Your words are on the first page of GitHub.");
        }
        problem.set(Some(why));
    });
    // `agreed` is the account that they have read about, for words of another one.
    let send = move |agreed: Option<String>| {
        if storing.get_untracked() {
            return;
        }
        let words = text.get_untracked();
        let body = match check(&words) {
            None => return,
            Some(Err(why)) => return problem.set(Some(why.into())),
            Some(Ok(body)) => body.to_owned(),
        };
        let account = untrack(|| links().active(Service::Github));
        let Some(account) = account.and_then(|one| one.account) else {
            return problem.set(Some("Connect your GitHub account first.".into()));
        };
        // There are two if somebody wrote before this browser could read what it had.
        let own = signed(&account.id);
        let begun = author.text.get_untracked();
        let is_own = begun.split("\n\n").all(|one| one == own);
        if !is_own && agreed.as_ref() != Some(&account.id) {
            let why = if begun.is_empty() {
                UNKNOWN_AUTHOR
            } else {
                OTHER_AUTHOR
            };
            other.set((account.id, account.name, why));
            return asks.set(true);
        }
        let command = SendComment {
            account: account.id.clone(),
            repository: thread.repository.get_value(),
            number: thread.number,
            body: body.clone(),
        };
        problem.set(None);
        let once = Once::new(shell, &command);
        let id = once.op.clone();
        // The words are kept there until GitHub has them, and come back from there.
        let one = Going {
            id: id.clone(),
            once: Some(once),
            sent: None,
            repository: thread.repository.get_value(),
            kind: thread.kind,
            number: thread.number,
            account: account.id,
            body,
            refused: None,
        };
        let (forgets, forgets_author) = (draft.forgets(), author.forgets());
        let Some(stored) = hub.take(&one, draft) else {
            return problem.set(Some(UNSTORED.into()));
        };
        storing.set(true);
        spawn_local(async move {
            hub.send(one, stored).await;
            // The page can be closed by now.
            if storing.is_disposed() {
                forgets();
                forgets_author();
                return;
            }
            storing.set(false);
            going.set(Some(id));
            author.text.set(String::new());
            // Whatever was typed meanwhile stays.
            if text.with_untracked(|now| *now == words) {
                text.set(String::new());
            }
        });
    };
    let empty = move || text.with(|text| text.trim().is_empty());
    // Also if another view has sent it.
    let is_stuck = move |one: &Going| {
        let repository = thread.repository;
        hub.is_stuck(&one.id) && repository.with_value(|name| one.is_about(name, thread.number))
    };
    // They are no draft any more, so the field of a later view doesn't have them. Nobody could read
    // or copy them then, and they aren't stored yet either.
    let elsewhere = Memo::new(move |_| {
        hub.going.with(|all| {
            let all = all.iter().filter(|one| is_stuck(one));
            let all = all.filter(|one| text.with(|text| text.trim() != one.body));
            all.map(|one| one.body.clone()).collect::<Vec<_>>()
        })
    });
    let waiting = move || {
        let all = elsewhere.get();
        if all.is_empty() {
            return None;
        }
        let rows = all.into_iter().map(|body| {
            let words = body.clone();
            view! {
                <li class="stack">
                    <p class="bio">{words}</p>
                    <div class="actions">
                        <button
                            class="button"
                            type="button"
                            aria-label="Copy the comment that hasn’t left yet"
                            on:click=move |_| copy(shell, body.clone())
                        >
                            "Copy"
                        </button>
                    </div>
                </li>
            }
        });
        let rows = rows.collect_view();
        Some(view! {
            <ul role="list" aria-label="Comments that haven’t left yet">
                {rows}
            </ul>
        })
    };
    let way = move || {
        if hub.going.with(|all| all.iter().any(is_stuck)) {
            return Some(UNSETTLED);
        }
        let going = going.with(Option::is_some);
        going.then_some("Your comment is on its way to GitHub.")
    };
    view! {
        <form
            class="stack"
            on:submit=move |event: leptos::ev::SubmitEvent| {
                event.prevent_default();
                send(None);
            }
        >
            <TextArea label="Write a comment" value=text />
            <p class="hint">"Everyone who can see this on GitHub sees your comment."</p>
            <p role="status">{way}</p>
            {waiting}
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <button
                class="button primary"
                type="submit"
                disabled=move || empty() || storing.get()
            >
                "Comment"
            </button>
        </form>
        <Confirm
            open=asks
            title=Signal::derive(move || other.with(|(_, name, _)| format!("Send it as {name}?")))
            text=Signal::derive(move || other.with(|(_, _, why)| (*why).to_owned()))
            action=Signal::derive(move || other.with(|(_, name, _)| format!("Send as {name}")))
            on_yes=Callback::new(move |()| {
                let (id, _, _) = other.get_untracked();
                send(Some(id));
            })
        />
    }
    .into_any()
}

fn top(thread: Thread, detail: &Detail) -> AnyView {
    let one = &detail.item;
    let mut about = vec![state(one.state, one.draft).to_owned()];
    if let Some(author) = &one.author {
        about.push(format!(
            "opened by {author} {}",
            thread.when(&detail.created_at)
        ));
    }
    about.push(format!("changed {}", thread.when(&one.updated_at)));
    let mut facts = vec![];
    if let Some(pull) = &detail.pull {
        facts.push(format!("{} into {}. {}.", pull.head, pull.base, size(pull)));
        facts.extend(mergeable(one, pull).map(str::to_owned));
        if !pull.reviewers.is_empty() {
            facts.push(format!("Reviewers: {}", pull.reviewers.join(", ")));
        }
    }
    if !detail.assignees.is_empty() {
        facts.push(format!("Assigned to: {}", detail.assignees.join(", ")));
    }
    if !one.labels.is_empty() {
        facts.push(format!("Labels: {}", one.labels.join(", ")));
    }
    let facts = facts
        .into_iter()
        .map(|fact| view! { <li>{fact}</li> })
        .collect_view();
    view! {
        <p>{about.join(" · ")}</p>
        <ul role="list" class="hint">
            {facts}
        </ul>
    }
    .into_any()
}

pub fn thread(
    shell: Shell,
    place: Place,
    owner: &Name,
    name: &Name,
    kind: Kind,
    number: u32,
) -> AnyView {
    let whole = format!("{owner}/{name}");
    let thread = Thread {
        shell,
        repository: StoredValue::new(whole.clone()),
        kind,
        number: number.into(),
        detail: RwSignal::new(None),
        problem: RwSignal::new(None),
        busy: RwSignal::new(false),
        comments: List::new(),
        reviews: List::new(),
        lines: List::new(),
        files: List::new(),
        changed: RwSignal::new(false),
        opened: StoredValue::new(vec![]),
    };
    thread.load();
    let title = {
        let fallback = format!("{whole}#{number}");
        Memo::new(move |_| {
            thread.detail.with(|detail| {
                let title = detail
                    .as_ref()
                    .map(|one| format!("{} #{number}", one.item.title));
                title.unwrap_or_else(|| fallback.clone())
            })
        })
    };
    Effect::new(move |_| {
        title.track();
        if place.visible.get() {
            shell.retitle();
        }
    });
    let changed = thread.changed;
    let making = RwSignal::new(false);
    let here = Memo::new(move |_| thread.detail.with(Option::is_some));
    let boards = Memo::new(move |_| {
        let about = workspace().about();
        let on = about.with(|about| {
            let about = about.as_ref();
            about.is_some_and(|about| about.addons.contains(&Addon::Kanban))
        });
        on && workspace().can(Permission::EditKanban)
    });
    let back = repository(&whole).map(|to| {
        view! {
            <p>
                <a href=to.to_string()>{whole.clone()}</a>
            </p>
        }
    });
    let url = move || {
        thread
            .detail
            .with(|one| page_of(one.as_ref()?.item.url.clone()))
    };
    let body = move || {
        thread.detail.with(|detail| {
            let detail = detail.as_ref()?;
            let text = detail.body.trim();
            Some(if text.is_empty() {
                view! { <p class="hint">"No description."</p> }.into_any()
            } else {
                view! { <div class="document-text">{document(text, 2, None)}</div> }.into_any()
            })
        })
    };
    let tab = move |words: &'static str, on: bool| {
        view! {
            <button
                class="button"
                type="button"
                aria-pressed=move || (changed.get() == on).to_string()
                on:click=move |_| changed.set(on)
            >
                {words}
            </button>
        }
    };
    let shown = move || {
        if changed.get() {
            return untrack(|| changes(thread));
        }
        untrack(|| {
            view! {
                {body}
                {conversation(thread)}
                {composer(thread)}
            }
            .into_any()
        })
    };
    view! {
        <article class="library">
            {back}
            <header>
                <h1>{move || title.get()}</h1>
                {move || {
                    url()
                        .map(|url| {
                            view! {
                                <a class="button" href=url target="_blank" rel="noreferrer">
                                    "Open on GitHub"
                                </a>
                            }
                        })
                }}
                <Show when=move || here.get() && boards.get()>
                    <button class="button" type="button" on:click=move |_| making.set(true)>
                        "Make a card"
                    </button>
                </Show>
                <button
                    class="button"
                    type="button"
                    disabled=move || thread.busy.get()
                    on:click=move |_| thread.refresh()
                >
                    {icon(icons::REFRESH)} "Refresh"
                </button>
            </header>
            <p class="hint" role="status">
                {move || thread.busy.get().then_some("Loading…")}
            </p>
            <p class="problem" role="alert">
                {move || thread.problem.get()}
            </p>
            {move || thread.detail.with(|detail| detail.as_ref().map(|detail| top(thread, detail)))}
            <Show when=move || here.get()>
                {(kind == Kind::Pull)
                    .then(|| {
                        view! {
                            <div class="actions">
                                {tab("Conversation", false)} {tab("Changes", true)}
                            </div>
                        }
                    })}
                {shown}
            </Show>
            <MakeCard shell open=making url=Signal::derive(move || url().unwrap_or_default()) />
        </article>
    }
    .into_any()
}
