//! Google Drive, for whoever has connected it: what they picked, the documents that stay
//! there, how the link of a file stands, and what the sync had to say. Connecting, picking and
//! disconnecting are with the other connected accounts. Whatever needs a decision, the desktop
//! app has.
use crate::{
    Inside,
    paper::{Reads, Source},
    saving::{Changes, new_file, once},
};
use aulora_api::{
    Code, Failure, Id, Query,
    connections::Connections,
    files::{
        Action, AddGoogle, Decide, DriveHistory, DriveLink, FilePlace, GetDriveHistory,
        GetGoogleFiles, GetLink, GetNotices, GetPicked, GetTerms, GoogleFile, GoogleKind, Import,
        Link, Notice, Picked, PickedUse, RemoveGoogle, Terms,
    },
};
use aulora_client_files::{
    link::{self, END, HAS_ENDED, Standing, asks_holder, depth, ends, standing, turn},
    save::Work,
};
use aulora_web_client::{Link as Line, StreamUpdate, Subscription};
use aulora_web_identity::{moment, run};
use aulora_web_shell::{Route, Shell, failed, piece};
use aulora_web_ui::{Dialog, For, Show, once_drawn};
use aulora_web_workspace::workspace;
use leptos::{html, prelude::*, task::spawn_local};
use serde_json::Value;

/// Holds the place of [`Linked`] until the part is here.
pub const STATUS: &str = "stack";
const NAMELESS: &str = "A file that Google says nothing about now";

/// What the part draws as a page of its own. It is in the context.
#[derive(Clone, Copy)]
pub struct Shelf {
    /// Shows what a document holds.
    pub inside: Inside,
}

/// The links of an open file, which the part draws instead if this is in the context.
#[derive(Clone, Copy)]
pub struct Linked {
    pub file: StoredValue<Id>,
    pub links: Memo<Vec<Id>>,
    /// Changes when something happened to the file.
    pub news: RwSignal<u32>,
}

/// Calls `then` once there is a connection, each time that there is one again, and at each of
/// these events of the person's own stream.
fn follow(
    shell: Shell,
    kinds: &'static [&'static str],
    then: impl Fn(Option<&Value>) + Clone + 'static,
) {
    let subscription = StoredValue::new_local(None::<Subscription>);
    let user = Memo::new(move |_| shell.user().get());
    let online = Memo::new(move |_| shell.link().get() == Line::Online);
    let first = StoredValue::new_local(then.clone());
    Effect::new(move |_| {
        if online.get() && user.with(Option::is_some) {
            first.with_value(|then| then(None));
        }
    });
    let then = StoredValue::new_local(then);
    Effect::new(move |_| {
        let followed = user.get().map(|user| {
            shell
                .live()
                .subscribe(&format!("user:{user}"), move |update| {
                    if let StreamUpdate::Event { kind, data, .. } = update
                        && kinds.contains(&kind.as_str())
                    {
                        // It can be called once more after its view is gone.
                        then.try_with_value(|then| then(data.as_ref()));
                    }
                })
        });
        subscription.set_value(followed);
    });
    on_cleanup(move || {
        subscription.try_set_value(None);
    });
}

/// Whether this person has connected Google Drive.
pub fn is_connected(shell: Shell) -> RwSignal<bool> {
    let connected = RwSignal::new(false);
    follow(shell, &["connection"], move |_| {
        spawn_local(async move {
            // Read by hand, because everybody loads this and few people have an account there.
            let all = shell.http().ask_as(Connections::NAME, "{}".into()).await;
            if let Some(all) = all.ok().as_ref().and_then(Value::as_array) {
                let is_it =
                    |one: &Value| one["service"] == "googleDrive" && one["state"] == "active";
                connected.try_set(all.iter().any(is_it));
            }
        });
    });
    connected
}

/// Draws what is in the context.
pub fn google(shell: Shell) -> AnyView {
    if let Some(linked) = use_context::<Linked>() {
        return status(shell, linked);
    }
    match use_context::<Shelf>() {
        Some(Shelf { inside }) => shelf(shell, inside),
        None => ().into_any(),
    }
}

// How the link of an open file stands.

fn status(shell: Shell, linked: Linked) -> AnyView {
    let Linked { file, links, news } = linked;
    let found = RwSignal::new(Vec::<(Id, DriveLink)>::new());
    let problem = RwSignal::new(None::<String>);
    let round = StoredValue::new(0_u32);
    let look = move || {
        round.update_value(|round| *round += 1);
        let own = round.get_value();
        let ids = links.get_untracked();
        spawn_local(async move {
            let mut all = vec![];
            let mut why = None;
            for link in ids {
                let question = GetLink { link };
                let answer = shell.http().call(GetLink::PATH, &question).await;
                if round.try_get_value() != Some(own) {
                    return;
                }
                match answer {
                    Ok(link) => all.push((question.link, link)),
                    Err(failure) => {
                        // What is known stays on screen, and so does a question about it.
                        if failure.code != Code::NotFound {
                            let link = &question.link;
                            let old = found.with_untracked(|all| {
                                all.iter().find(|(own, _)| own == link).cloned()
                            });
                            all.extend(old);
                        }
                        why = Some(failure.message);
                    }
                }
            }
            found.set(all);
            problem.set(why);
        });
    };
    Effect::new(move |_| {
        links.with(|_| ());
        news.track();
        look();
    });
    follow(shell, &["file_notice"], move |data| {
        let about = data.and_then(|data| data["file"].as_str());
        let is_it = |about| file.try_with_value(|id| id.as_str() == about) == Some(true);
        if about.is_some_and(is_it) {
            look();
        }
    });
    let said = |link: DriveLink| {
        let stands = standing(&link);
        // Only the person whose Google account it uses can go on in some cases. Their name can
        // come later than the link.
        let (asks, holder) = (asks_holder(&link), link.holder.clone());
        let settles = move || match (asks, &holder) {
            (None, _) => "You can settle this in the desktop app.".to_owned(),
            (Some(why), Some(holder)) => format!("{why} Ask {}.", workspace().name(holder)),
            (Some(why), None) => why.to_owned(),
        };
        // The copy that Drive has during a conflict has a link of its own, and says so.
        let (words, _) = link::stands(&link);
        // An ended link says nothing true about Google Drive any more.
        let history = (stands != Standing::Stopped).then(|| depth(&link.history));
        let waiting = link.waiting_since.map(|since| turn(&moment(since)));
        let copy = link.copy.map(|copy| {
            format!(
                "Your version is in Google Drive as “{}”, beside the other one.",
                copy.name
            )
        });
        let gaps = link.gaps.into_iter().filter(|gap| !gap.reviewed);
        let more = link.reasons.into_iter().chain(link.notices);
        let more = more
            .chain(waiting)
            .chain(gaps.map(|gap| gap.detail))
            .chain(copy)
            .chain(history);
        let more = more.filter(|line| !line.is_empty());
        let more = more.map(|line| view! { <li>{line}</li> }).collect_view();
        let decides = matches!(stands, Standing::Gaps | Standing::Waiting)
            .then(|| view! { <p class="hint">{settles}</p> });
        view! {
            <p>{words}</p>
            <ul>{more}</ul>
            {decides}
        }
    };
    let find = move |id: &Id| {
        let own = |all: &Vec<(Id, DriveLink)>| {
            let own = all.iter().find(|(own, _)| own == id);
            own.map(|(_, link)| link.clone())
        };
        found.with(own)
    };

    // Which link somebody wants to end, and whether they are asked now.
    let ending = RwSignal::new(None::<Id>);
    let asks = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let refused = RwSignal::new(None::<String>);
    // From the newest answer, also while the question is open.
    let asked = move || ends(&find(&ending.get()?)?);
    Effect::new(move |_| {
        // Somebody else has ended it, or this person may not any more.
        if asked().is_none() {
            asks.set(false);
        }
    });
    let end = move |_| {
        let (link, question) = untrack(|| (ending.get(), asked()));
        let (Some(link), Some(question)) = (link, question) else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        refused.set(None);
        let (step, gone) = (question.step(), link.clone());
        spawn_local(async move {
            let http = shell.http();
            let ended = http.call::<()>(Decide::PATH, &Decide { link, step }).await;
            // The link can have gone from the page before the answer is here.
            let there = busy.try_set(false).is_none();
            match ended {
                Ok(()) => {
                    if there {
                        // Its button goes first, or the dialog would give the focus back to it.
                        found.update(|all| all.retain(|(own, _)| *own != gone));
                        asks.set(false);
                    }
                    shell.tell(HAS_ENDED);
                    shell.arrive();
                }
                Err(failure) if there => {
                    refused.set(Some(failure.message));
                    look();
                }
                Err(failure) => shell.tell(failure.message),
            }
        });
    };

    // Each is drawn once, and its text follows. So a button keeps the focus when something
    // about the link changes.
    let ids = Memo::new(move |_| {
        found.with(|all| {
            let ids = all.iter().map(|(id, _)| id.clone());
            ids.collect::<Vec<Id>>()
        })
    });
    let one = move |id: Id| {
        let id = StoredValue::new(id);
        let link = move || id.with_value(find);
        let may = Memo::new(move |_| link().is_some_and(|link| ends(&link).is_some()));
        let ask = move |_| {
            ending.set(Some(id.get_value()));
            refused.set(None);
            asks.set(true);
            look();
        };
        view! {
            {move || link().map(said)}
            <Show when=move || may.get()>
                <div class="actions">
                    <button class="button" type="button" aria-haspopup="dialog" on:click=ask>
                        {END}
                    </button>
                </div>
            </Show>
        }
    };
    let text = move || {
        let lines = asked()?.text.into_iter();
        Some(lines.map(|line| view! { <p>{line}</p> }).collect_view())
    };
    view! {
        <section class="stack" aria-label="Google Drive">
            <For each=move || ids.get() key=Clone::clone children=one />
            {failed(shell, move || problem.get(), look)}
            <Dialog open=asks title="End the link to Google Drive?">
                {text}
                <p class="problem" role="alert">
                    {move || refused.get()}
                </p>
                <div class="actions">
                    <button
                        class="button danger"
                        type="button"
                        aria-disabled=move || busy.get().to_string()
                        on:click=end
                    >
                        {move || asked().map(|asked| asked.end)}
                    </button>
                    <button class="button" type="button" on:click=move |_| asks.set(false)>
                        {move || asked().map(|asked| asked.keep)}
                    </button>
                </div>
            </Dialog>
        </section>
    }
    .into_any()
}

// The page.

#[derive(Clone, Copy)]
struct Desk {
    shell: Shell,
    /// `None` until the server has said it. The same for the documents.
    picks: RwSignal<Option<Vec<Picked>>>,
    files: RwSignal<Option<Vec<GoogleFile>>>,
    notices: RwSignal<Vec<Notice>>,
    /// Why each of the two couldn't be read.
    no_picks: RwSignal<Option<String>>,
    no_files: RwSignal<Option<String>>,
    /// An answer to an older question comes too late.
    round: StoredValue<u32>,
    /// Something is on its way, so that nobody asks for it twice.
    busy: RwSignal<bool>,
    changes: Changes,
    /// What somebody wants to link, and what they have to read before that.
    linking: RwSignal<Option<Picked>>,
    terms: RwSignal<Option<Terms>>,
    /// How many versions of it Google has, or why nobody can say it. They have to read that too.
    history: RwSignal<Option<Result<DriveHistory, String>>>,
    asks: RwSignal<bool>,
    /// The document that is open.
    open: RwSignal<Option<GoogleFile>>,
}

/// Shows what an answer holds, or why there is none.
fn take<T: Send + Sync + 'static>(
    to: RwSignal<Option<T>>,
    problem: RwSignal<Option<String>>,
    answer: Result<T, Failure>,
) {
    match answer {
        Ok(found) => {
            problem.set(None);
            to.set(Some(found));
        }
        Err(failure) => problem.set(Some(failure.message)),
    }
}

impl Desk {
    fn problem(self) -> Option<String> {
        self.no_picks.get().or_else(|| self.no_files.get())
    }

    /// All of it is small, so everything is asked for again whatever has happened.
    fn load(self) {
        let next = |round: &mut u32| {
            *round += 1;
            *round
        };
        // A command can have its answer after this view is gone.
        let Some(own) = self.round.try_update_value(next) else {
            return;
        };
        let http = self.shell.http();
        let is_last = move || self.round.try_get_value() == Some(own);
        spawn_local(async move {
            let picks = http.call(GetPicked::PATH, &GetPicked {}).await;
            if is_last() {
                take(self.picks, self.no_picks, picks);
            }
        });
        spawn_local(async move {
            let files = http.ask(&GetGoogleFiles {}).await;
            if is_last() {
                take(self.files, self.no_files, files);
            }
        });
        spawn_local(async move {
            if let Ok(notices) = http.ask(&GetNotices {}).await
                && is_last()
            {
                self.notices.set(notices);
            }
        });
    }

    fn began(self) -> bool {
        !self.busy.get_untracked() && {
            self.busy.set(true);
            true
        }
    }

    /// True if the view is still there.
    fn ended(self) -> bool {
        self.busy.try_set(false).is_none()
    }

    fn add(self, pick: Picked) {
        if !self.began() {
            return;
        }
        let order = AddGoogle {
            connection: pick.connection,
            drive_file: pick.drive_file,
        };
        spawn_local(async move {
            let http = self.shell.http();
            let added = http.call::<GoogleFile>(AddGoogle::PATH, &order).await;
            match added {
                Ok(_) => self.shell.say("It is on your list now"),
                Err(failure) => self.shell.tell(failure.message),
            }
            if self.ended() {
                self.load();
            }
        });
    }

    /// It goes to one's own files, because nobody has looked at it yet.
    fn import(self, pick: Picked) {
        let Some(file) = new_file() else { return };
        let work = Work::Import(Import {
            connection: pick.connection,
            drive_file: pick.drive_file,
            file: file.clone(),
            once: once(),
            place: FilePlace::Private,
            people: vec![],
        });
        self.changes.send(work, move |_| {
            self.shell.go(&Route::File(file));
        });
    }

    fn ask_terms(self, pick: Picked) {
        self.linking.set(Some(pick));
        self.asks.set(true);
        self.terms.set(None);
        self.ask_history();
        spawn_local(async move {
            match self.shell.http().ask(&GetTerms {}).await {
                Ok(terms) => {
                    self.terms.try_set(Some(terms));
                }
                Err(failure) => {
                    self.asks.try_set(false);
                    self.shell.tell(failure.message);
                }
            }
        });
    }

    fn ask_history(self) {
        self.history.set(None);
        let Some(pick) = self.linking.get_untracked() else {
            return;
        };
        let question = GetDriveHistory {
            connection: pick.connection,
            drive_file: pick.drive_file,
        };
        spawn_local(async move {
            let http = self.shell.http();
            let found = http.call(GetDriveHistory::PATH, &question).await;
            // Somebody can want to link another file by now.
            let is_it = |now: &Option<Picked>| {
                now.as_ref()
                    .is_some_and(|now| now.drive_file == question.drive_file)
            };
            if self.linking.try_with_untracked(is_it) == Some(true) {
                self.history
                    .set(Some(found.map_err(|failure| failure.message)));
            }
        });
    }

    /// Whether everything is there that somebody agrees to.
    fn is_ready(self) -> bool {
        let has_history = |history: &Option<Result<_, _>>| matches!(history, Some(Ok(_)));
        self.terms.with(Option::is_some) && self.history.with(has_history)
    }

    /// The person has read what is in the dialog.
    fn link(self) {
        if !untrack(|| self.is_ready()) {
            return;
        }
        let (pick, terms) = (self.linking.get_untracked(), self.terms.get_untracked());
        let (Some(pick), Some(terms), Some(file)) = (pick, terms, new_file()) else {
            return;
        };
        if !self.began() {
            return;
        }
        let order = Link {
            connection: pick.connection,
            drive_file: pick.drive_file,
            file,
            place: FilePlace::Private,
            people: vec![],
            agreed: terms.id,
        };
        spawn_local(async move {
            let file = self.shell.http().call::<Id>(Link::PATH, &order).await;
            // This page stays alive behind the file, and somebody can come back to it.
            if self.ended() {
                self.asks.set(false);
                self.load();
            }
            match file {
                Ok(file) => self.shell.go(&Route::File(file)),
                Err(failure) => self.shell.tell(failure.message),
            }
        });
    }
}

fn kind(of: GoogleKind) -> &'static str {
    match of {
        GoogleKind::Document => "Google Doc",
        GoogleKind::Spreadsheet => "Google Sheet",
        GoogleKind::Presentation => "Google Slides",
    }
}

fn title(file: &GoogleFile) -> String {
    file.name.clone().unwrap_or_else(|| NAMELESS.into())
}

fn shelf(shell: Shell, inside: Inside) -> AnyView {
    let desk = Desk {
        shell,
        picks: RwSignal::new(None),
        files: RwSignal::new(None),
        notices: RwSignal::new(vec![]),
        no_picks: RwSignal::new(None),
        no_files: RwSignal::new(None),
        round: StoredValue::new(0),
        busy: RwSignal::new(false),
        changes: Changes::new(shell),
        linking: RwSignal::new(None),
        terms: RwSignal::new(None),
        history: RwSignal::new(None),
        asks: RwSignal::new(false),
        open: RwSignal::new(None),
    };
    let news = &["connection", "google_file", "file_notice"];
    follow(shell, news, move |_| desk.load());
    let is_open = Memo::new(move |_| desk.open.with(Option::is_some));
    view! {
        <section class="stack" aria-label="Google Drive">
            {failed(shell, move || desk.problem(), move || desk.load())}
            <Show
                when=move || is_open.get()
                fallback=move || view! { <Lists desk /> }
            >
                <Reader desk inside />
            </Show>
        </section>
    }
    .into_any()
}

#[component]
fn Lists(desk: Desk) -> impl IntoView {
    let busy = move || (desk.busy.get() || desk.changes.any()).to_string();
    let pick = move |pick: Picked| {
        let seen = pick.seen.clone();
        let can = seen.as_ref().map_or(PickedUse::Nothing, |seen| seen.can);
        let why = seen.as_ref().and_then(|seen| seen.why.clone());
        let name = seen.and_then(|seen| seen.name);
        let name = name.unwrap_or_else(|| NAMELESS.into());
        let linked = pick.linked.clone();
        let until = moment(pick.until);
        let own = StoredValue::new(pick);
        let button = |words: &'static str, act: Callback<Picked>| {
            view! {
                <button
                    class="button"
                    type="button"
                    aria-label=format!("{words}: {name}")
                    aria-disabled=busy
                    on:click=move |_| act.run(own.get_value())
                >
                    {words}
                </button>
            }
            .into_any()
        };
        let copy = || button("Copy it here", Callback::new(move |pick| desk.import(pick)));
        let buttons = match (linked, can) {
            (Some(file), _) => {
                let to = Route::File(file).to_string();
                vec![view! { <a class="button" href=to>"Open it here"</a> }.into_any()]
            }
            (None, PickedUse::Google) => {
                let add = Callback::new(move |pick| desk.add(pick));
                vec![button("Put it on your list", add)]
            }
            (None, PickedUse::Link) => {
                let link = Callback::new(move |pick| desk.ask_terms(pick));
                vec![button("Keep both the same", link), copy()]
            }
            (None, PickedUse::Copy) => vec![copy()],
            (None, PickedUse::Nothing) => vec![],
        };
        view! {
            <li class="note-row">
                <strong>{name.clone()}</strong>
                {why.map(|why| view! { <p class="hint">{why}</p> })}
                <p class="hint">{format!("Picked in Google Drive, until {until}")}</p>
                <div class="actions">{buttons}</div>
            </li>
        }
    };
    let file = move |file: GoogleFile| {
        let name = title(&file);
        let line = format!("{} · Changed {}", kind(file.kind), moment(file.modified_at));
        let connected = file.connected;
        let (own, id) = (StoredValue::new(file.clone()), file.id);
        let removal = format!("Take {name} off your list");
        view! {
            <li class="note-row">
                <strong>{name.clone()}</strong>
                <p class="hint">{line}</p>
                {(!connected)
                    .then(|| {
                        view! { <p class="hint">"Pick it again to open it. The connection ended."</p> }
                    })}
                <div class="actions">
                    {connected
                        .then(|| {
                            view! {
                                <button
                                    class="button"
                                    type="button"
                                    aria-label=format!("Read {name}")
                                    on:click=move |_| desk.open.set(Some(own.get_value()))
                                >
                                    "Read"
                                </button>
                            }
                        })}
                    <button
                        class="button"
                        type="button"
                        aria-label=removal
                        on:click=move |_| {
                            let google = id.clone();
                            run(desk.shell, RemoveGoogle { google }, move |()| desk.load());
                        }
                    >
                        "Take off the list"
                    </button>
                </div>
            </li>
        }
    };
    let notice = |notice: Notice| {
        let lines = notice.lines.into_iter();
        let lines = lines.map(|line| view! { <p>{line}</p> }).collect_view();
        view! {
            <li class="note-row">
                {lines} <p class="hint">{moment(notice.at)}</p>
                <a href=Route::File(notice.file).to_string()>"Open the file"</a>
            </li>
        }
    };
    let picks = move || desk.picks.get().unwrap_or_default();
    let files = move || desk.files.get().unwrap_or_default();
    let waits = move || {
        let lacks = desk.picks.with(Option::is_none) || desk.files.with(Option::is_none);
        lacks && desk.problem().is_none()
    };
    let no_picks = move || {
        desk.picks
            .with(|all| all.as_ref().is_some_and(Vec::is_empty))
    };
    let no_files = move || {
        desk.files
            .with(|all| all.as_ref().is_some_and(Vec::is_empty))
    };
    let terms = move || {
        let terms = desk.terms.get()?;
        let text = terms.text.into_iter();
        Some(text.map(|line| view! { <p>{line}</p> }).collect_view())
    };
    let history = move || match desk.history.get()? {
        Ok(history) => Some(view! { <p>{depth(&history)}</p> }.into_any()),
        Err(why) => Some(
            view! {
                <p class="problem" role="alert">
                    {format!("Google Drive didn't say how many versions it has. {why}")}
                </p>
                <div class="actions">
                    <button class="button" type="button" on:click=move |_| desk.ask_history()>
                        "Try again"
                    </button>
                </div>
            }
            .into_any(),
        ),
    };
    let loads = move || desk.terms.with(Option::is_none) || desk.history.with(Option::is_none);
    view! {
        <Show when=waits>
            <p class="hint" role="status">
                "Loading…"
            </p>
        </Show>
        <h2>"Picked files"</h2>
        <Show when=no_picks>
            <p class="hint">
                "Nothing is picked now. You can pick files where your accounts are connected."
            </p>
        </Show>
        <ul role="list" class="note-list" aria-label="Picked files">
            <For
                each=picks
                key=|pick| {
                    let seen = pick.seen.as_ref();
                    (
                        (pick.connection.clone(), pick.drive_file.clone(), pick.linked.clone()),
                        seen.map(|seen| (seen.name.clone(), seen.why.clone(), seen.can as u8)),
                    )
                }
                children=pick
            />
        </ul>
        <h2>"Google Docs, Sheets and Slides"</h2>
        <p class="hint">"They stay in Google Drive. Nobody else sees that they are on your list."</p>
        <Show when=no_files>
            <p class="hint">"There is none on your list."</p>
        </Show>
        <ul role="list" class="note-list" aria-label="Google Docs, Sheets and Slides">
            <For
                each=files
                key=|file| (file.id.clone(), file.name.clone(), file.modified_at, file.connected)
                children=file
            />
        </ul>
        <Show when=move || desk.notices.with(|all| !all.is_empty())>
            <h2>"What happened between here and Google Drive"</h2>
            <ul role="list" class="note-list" aria-label="Notices">
                <For
                    each=move || desk.notices.get()
                    key=|notice| (notice.id.clone(), notice.at)
                    children=notice
                />
            </ul>
        </Show>
        <Dialog open=desk.asks title="Keep this file the same here and in Google Drive">
            <Show when=loads>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </Show>
            {terms}
            {history}
            <div class="actions">
                <button
                    class="button primary"
                    type="button"
                    aria-disabled=move || {
                        (!desk.is_ready() || desk.busy.get()).to_string()
                    }
                    on:click=move |_| desk.link()
                >
                    "Link this file"
                </button>
            </div>
        </Dialog>
    }
}

/// What a document of Google holds, to read.
#[component]
fn Reader(desk: Desk, inside: Inside) -> impl IntoView {
    let back = NodeRef::<html::Button>::new();
    once_drawn(move || {
        if let Some(back) = back.try_get_untracked().flatten() {
            let _ = back.focus();
        }
    });
    let file = desk.open.get_untracked();
    let id = file.as_ref().map(|file| file.id.clone());
    // It can change while it is open, and then it is read again.
    let changed = {
        let (id, first) = (id.clone(), file.as_ref().map(|file| file.modified_at));
        Memo::new(move |_| {
            let find = |all: &Vec<GoogleFile>| {
                let own = all.iter().find(|file| Some(&file.id) == id.as_ref());
                own.map(|file| file.modified_at)
            };
            desk.files.with(|all| all.as_ref().and_then(find)).or(first)
        })
    };
    let content = id.map(|id| {
        provide_context(Reads {
            of: Source::Google(StoredValue::new(id)),
            revision: changed,
            seen: RwSignal::new(None),
            sheet: inside.sheet,
        });
        piece(desk.shell, inside.paper, "stack")
    });
    view! {
        <div class="actions">
            <button class="button" type="button" node_ref=back on:click=move |_| desk.open.set(None)>
                "Back to the list"
            </button>
        </div>
        <h2>{file.as_ref().map(title)}</h2>
        <p class="hint">
            "Google wrote this for reading, so it can look different there. You can change it in \
             Google Drive or in the desktop app."
        </p>
        {content}
    }
}
