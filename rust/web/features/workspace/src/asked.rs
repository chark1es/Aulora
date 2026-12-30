//! What a page of the administration asks the server for, and the texts that
//! someone changes there. Every page needs the same: to say how an answer
//! stands, to ask again, and to leave alone what is being typed.
use crate::workspace;
use aulora_api::{
    Code, Command, Failure, Query,
    access::{Cursor, Page},
    read,
};
use aulora_web_client::{Link, StreamUpdate};
use aulora_web_identity::{moment, run};
use aulora_web_shell::{Shell, follow_stream, pause};
pub use aulora_web_ui::Text;
use aulora_web_ui::{Choice, Dialog, Show, set_back};
use leptos::{prelude::*, task::spawn_local};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{rc::Rc, time::Duration};

/// How long a server that couldn't answer is left alone, and how often work at
/// the server is looked at that no stream announces.
const AGAIN: Duration = Duration::from_secs(5);

const GONE: &str = "You can't see this any more.";

const UNREADABLE: &str = "The answer couldn't be read. Try again.";

/// Reads a new answer into its page, and says whether the server is still at
/// it, so that it has to be asked again. Nothing takes the old one away.
type Take = Rc<dyn Fn(Option<&Value>) -> Result<bool, Failure>>;

/// Which right a page needs, the server knows. This one says when something about it is new.
fn there() -> bool {
    workspace().me().with(Option::is_some)
}

/// Tells the newest question of a view from older ones, whose answers come too late, and an editor
/// from the same one that somebody has closed and opened again.
#[derive(Clone, Copy)]
pub struct Turn(StoredValue<u32>);

impl Default for Turn {
    fn default() -> Self {
        Self(StoredValue::new(0))
    }
}

impl Turn {
    /// For an editor in a dialog: each opening is another turn.
    pub fn of(open: RwSignal<bool>) -> Self {
        let own = Self::default();
        Effect::new(move |_| {
            if open.get() {
                own.begin();
            }
        });
        own
    }

    /// Whatever was before is old from here on.
    pub fn begin(self) -> u32 {
        self.0.try_update_value(|turn| *turn = turn.wrapping_add(1));
        self.now().unwrap_or_default()
    }

    /// Nothing once the view is gone.
    pub fn now(self) -> Option<u32> {
        self.0.try_get_value()
    }

    pub fn is(self, turn: u32) -> bool {
        self.now() == Some(turn)
    }
}

/// Call it with the click that saves, and what it returns once the server has taken that. It closes
/// the editor and returns true. The server can answer seconds later, and by then somebody can have
/// gone on, or have opened the editor again, also for something else. Then all of it stays.
pub fn closes<T: PartialEq + 'static>(
    open: RwSignal<bool>,
    turn: Turn,
    now: impl Fn() -> Option<T> + 'static,
) -> impl FnOnce() -> bool + 'static {
    let (sent, begun) = (now(), turn.now());
    move || {
        let same = begun.is_some() && turn.now() == begun && now() == sent;
        if same {
            open.try_set(false);
        }
        same
    }
}

/// Said when it doesn't close.
pub const GOES_ON: &str = "Saved. What you have changed since is still here.";

/// The part that is the same for every question. It knows no types, so that the
/// client has it once, however many pages there are.
#[derive(Clone, Copy)]
struct Core {
    shell: Shell,
    /// Its name and its arguments.
    question: StoredValue<(&'static str, String)>,
    take: StoredValue<Take, LocalStorage>,
    /// The last answer, and what [`Take`] said about it.
    last: StoredValue<Option<(Value, bool)>>,
    /// One question at a time. What happens meanwhile is asked for once more.
    asking: StoredValue<bool>,
    again: StoredValue<bool>,
    /// A command of this page has just worked, and the next answer knows of it.
    clicked: StoredValue<bool>,
    /// The question under way left before that, so its answer can be from before it too.
    is_late: StoredValue<bool>,
    /// Which one is the newest, so that only one of them goes on asking.
    turn: StoredValue<u32>,
    /// Whether anyone looks at the page. Nobody asks again while nobody does.
    seen: StoredValue<Option<Signal<bool>>>,
    problem: RwSignal<Option<String>>,
    /// When the last answer came, by this device's clock.
    at: RwSignal<Option<i64>>,
}

impl Core {
    fn new(shell: Shell, question: (&'static str, String), take: Take) -> Self {
        let core = Self {
            shell,
            question: StoredValue::new(question),
            take: StoredValue::new_local(take),
            last: StoredValue::new(None),
            asking: StoredValue::new(false),
            again: StoredValue::new(false),
            clicked: StoredValue::new(false),
            is_late: StoredValue::new(false),
            turn: StoredValue::new(0),
            seen: StoredValue::new(None),
            problem: RwSignal::new(None),
            at: RwSignal::new(None),
        };
        let online = core.online();
        Effect::new(move |_| {
            if online.get() {
                core.load();
            }
        });
        core
    }

    fn tell(self, answer: Option<&Value>) -> Result<bool, Failure> {
        let take = self.take.try_get_value();
        take.map_or(Ok(false), |take| take(answer))
    }

    /// An answer that says the same leaves the page as it is.
    fn found(self, answer: Value) -> Result<bool, Failure> {
        let known = self.last.try_with_value(|last| {
            let (last, goes_on) = last.as_ref()?;
            (*last == answer).then_some(*goes_on)
        });
        if let Some(goes_on) = known.flatten() {
            return Ok(goes_on);
        }
        let goes_on = self.tell(Some(&answer))?;
        self.last.try_set_value(Some((answer, goes_on)));
        Ok(goes_on)
    }

    /// This person can't see it any more.
    fn close(self) {
        self.last.try_set_value(None);
        self.at.try_set(None);
        self.problem.try_set(Some(GONE.to_owned()));
        let _ = self.tell(None);
    }

    fn follow(self, stream: &'static str, kinds: &'static [&'static str]) {
        follow_stream(self.shell, stream, there, move |update| match update {
            StreamUpdate::Snapshot { .. } => self.load(),
            StreamUpdate::Event { kind, .. } => {
                if kinds.is_empty() || kinds.contains(&&**kind) {
                    self.load();
                }
            }
            StreamUpdate::Closed(_) => self.close(),
            StreamUpdate::Ready | StreamUpdate::Signal { .. } | StreamUpdate::Delayed => {}
        });
    }

    fn load(self) {
        // A stream can say something once more after its view is gone.
        let Some(busy) = self.asking.try_get_value() else {
            return;
        };
        if busy {
            self.again.try_set_value(true);
        } else {
            self.asking.try_set_value(true);
            spawn_local(self.ask());
        }
    }

    fn is_hidden(self) -> bool {
        let seen = self.seen.try_get_value().flatten();
        seen.is_some_and(|seen| seen.try_get_untracked() == Some(false))
    }

    async fn ask(self) {
        let turn = self.turn.try_get_value().unwrap_or(0).wrapping_add(1);
        self.turn.try_set_value(turn);
        loop {
            let Some((name, args)) = self.question.try_get_value() else {
                return;
            };
            let answer = self.shell.http().ask_as(name, args).await;
            // Nobody looks at it any more.
            if self.asking.try_get_value().is_none() {
                return;
            }
            if self.is_late.try_get_value() == Some(true) {
                self.is_late.try_set_value(false);
                self.again.try_set_value(false);
                continue;
            }
            let answer = answer.and_then(|answer| self.found(answer));
            let fresh = answer.is_ok();
            let goes_on = match answer {
                Ok(goes_on) => {
                    self.problem.try_set(None);
                    self.at.try_set(Some(js_sys::Date::now() as i64));
                    goes_on
                }
                Err(failure) => {
                    let busy = matches!(failure.code, Code::Unavailable | Code::RateLimited);
                    self.problem.try_set(Some(failure.message));
                    busy
                }
            };
            if self.again.try_get_value() == Some(true) {
                self.again.try_set_value(false);
                continue;
            }
            // The browser has changed the box with the click. If somebody else has set it back
            // meanwhile, the answer is the same as before, and nothing else would draw it.
            if fresh && self.clicked.try_get_value() == Some(true) {
                self.clicked.try_set_value(false);
                set_back();
            }
            self.asking.try_set_value(false);
            if !goes_on {
                return;
            }
            pause(AGAIN).await;
            // Something else has asked meanwhile, and goes on with it.
            if self.turn.try_get_value() != Some(turn) || self.is_hidden() {
                return;
            }
            self.asking.try_set_value(true);
        }
    }

    fn online(self) -> Memo<bool> {
        let link = self.shell.link();
        Memo::new(move |_| link.get() == Link::Online)
    }

    /// Why there is no answer, or no newer one, with another try.
    fn trouble(self) -> AnyView {
        // Whoever has lost the right gets nothing by asking again.
        let again = move || {
            self.problem
                .with(|problem| problem.as_ref().is_some_and(|problem| problem != GONE))
        };
        trouble(self.problem, Signal::derive(again), move || self.load())
    }

    /// How the answer stands. Nothing while all is well.
    fn state(self) -> AnyView {
        let online = self.online();
        let words = move || match (online.get(), self.at.get()) {
            (true, Some(_)) => None,
            // It says itself why there is nothing.
            (true, None) if self.problem.with(Option::is_some) => None,
            (true, None) => Some("Loading…".to_owned()),
            (false, Some(at)) => Some(format!("You're offline. This is from {}.", moment(at))),
            (false, None) => Some("You're offline. This shows once you're connected.".to_owned()),
        };
        view! {
            {self.trouble()}
            <p class="hint" role="status">
                {words}
            </p>
        }
        .into_any()
    }
}

/// A problem with a question, and a button that asks again.
pub fn trouble(
    problem: RwSignal<Option<String>>,
    again: Signal<bool>,
    ask: impl Fn() + Copy + Send + Sync + 'static,
) -> AnyView {
    view! {
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
        <Show when=move || again.get()>
            <button class="button" type="button" on:click=move |_| ask()>
                "Try again"
            </button>
        </Show>
    }
    .into_any()
}

/// One question and its newest answer, for as long as its view.
pub struct Asked<T: 'static> {
    core: Core,
    found: RwSignal<Option<T>>,
}

impl<T> Clone for Asked<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Asked<T> {}

impl<T: Clone + DeserializeOwned + Send + Sync + 'static> Asked<T> {
    pub fn new<Q>(shell: Shell, question: Q) -> Self
    where
        Q: Query<Output = T>,
    {
        Self::watching(shell, question, |_| false)
    }

    /// The same for something that no stream announces. It is asked for again
    /// for as long as `goes_on` says so.
    pub fn watching<Q>(shell: Shell, question: Q, goes_on: fn(&T) -> bool) -> Self
    where
        Q: Query<Output = T>,
    {
        let args = serde_json::to_string(&question).unwrap_or_default();
        Self::asking(shell, (Q::NAME, args), goes_on)
    }

    fn asking(shell: Shell, question: (&'static str, String), goes_on: fn(&T) -> bool) -> Self {
        let found = RwSignal::new(None::<T>);
        let take: Take = Rc::new(move |answer: Option<&Value>| {
            let new = answer.map(read::<T>);
            if let Some(None) = new {
                return Err(Failure {
                    code: Code::Unavailable,
                    message: UNREADABLE.into(),
                    retry_after_ms: None,
                });
            }
            let new = new.flatten();
            let more = new.as_ref().is_some_and(goes_on);
            found.try_set(new);
            Ok(more)
        });
        let core = Core::new(shell, question, take);
        Self { core, found }
    }

    /// Asks again whenever something of this kind happens on the stream. No
    /// kinds are all of them.
    pub fn follow(self, stream: &'static str, kinds: &'static [&'static str]) -> Self {
        self.core.follow(stream, kinds);
        self
    }

    /// Asks again whenever somebody comes back to the page, and stops while
    /// nobody looks at it. For what no stream announces.
    pub fn seen(self, visible: Signal<bool>) -> Self {
        let core = self.core;
        core.seen.set_value(Some(visible));
        Effect::new(move |before: Option<bool>| {
            let now = visible.get();
            if now && before == Some(false) {
                core.load();
            }
            now
        });
        self
    }

    pub fn load(self) {
        self.core.load();
    }

    pub fn get(self) -> Option<T> {
        self.found.get()
    }

    pub fn with<R>(self, read: impl FnOnce(&T) -> R) -> Option<R> {
        self.found.with(|found| found.as_ref().map(read))
    }

    /// Without tracking, for a click.
    pub fn now<R>(self, read: impl FnOnce(&T) -> R) -> Option<R> {
        self.found.with_untracked(|found| found.as_ref().map(read))
    }

    pub fn state(self) -> AnyView {
        self.core.state()
    }

    /// Only what is wrong, for a question beside the one that the page is about. Without it the
    /// page would look as if there were nothing.
    pub fn trouble(self) -> AnyView {
        self.core.trouble()
    }

    /// Runs a command, and then asks again.
    pub fn run<C: Command>(self, command: C) {
        self.then(command, |_| {});
    }

    /// The same, with something to do once it has worked.
    pub fn then<C: Command>(self, command: C, done: impl FnOnce(C::Output) + 'static) {
        let core = self.core;
        run(core.shell, command, move |output| {
            done(output);
            core.clicked.try_set_value(true);
            core.is_late
                .try_set_value(core.asking.try_get_value() == Some(true));
            core.load();
        });
    }
}

/// The name and the arguments of the question for what comes before a cursor.
type AskFrom = Rc<dyn Fn(Option<Cursor>) -> (&'static str, String)>;

/// A list that the server gives a page at a time, the newest first.
pub struct Paged<T: 'static> {
    shell: Shell,
    pub items: RwSignal<Vec<T>>,
    next: RwSignal<Option<Cursor>>,
    problem: RwSignal<Option<String>>,
    /// Whether the server has said yet what is in it.
    known: RwSignal<bool>,
    /// An answer to an older question comes too late.
    round: Turn,
    /// What the last question was about.
    before: StoredValue<Option<Cursor>>,
    ask: StoredValue<AskFrom, LocalStorage>,
}

impl<T> Clone for Paged<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Paged<T> {}

impl<T: Clone + DeserializeOwned + Send + Sync + 'static> Paged<T> {
    /// `ask` makes the question for the entries before a cursor.
    pub fn new<Q>(shell: Shell, ask: impl Fn(Option<Cursor>) -> Q + 'static) -> Self
    where
        Q: Query<Output = Page<T>>,
    {
        let ask: AskFrom = Rc::new(move |before| {
            let args = serde_json::to_string(&ask(before)).unwrap_or_default();
            (Q::NAME, args)
        });
        let list = Self {
            shell,
            items: RwSignal::new(vec![]),
            next: RwSignal::new(None),
            problem: RwSignal::new(None),
            known: RwSignal::new(false),
            round: Turn::default(),
            before: StoredValue::new(None),
            ask: StoredValue::new_local(ask),
        };
        list.load();
        // Whatever happened without a connection, nobody has said it.
        let link = shell.link();
        let online = Memo::new(move |_| link.get() == Link::Online);
        Effect::new(move |before: Option<bool>| {
            let now = online.get();
            if now && before == Some(false) {
                list.load();
            }
            now
        });
        list
    }

    /// From the beginning, as far as it was shown before.
    pub fn load(self) {
        self.fetch(None);
    }

    /// The question is another one. What was found for the old one is no answer to it.
    pub fn restart(self) {
        self.known.set(false);
        self.next.set(None);
        self.items.set(vec![]);
        self.load();
    }

    /// Asks again whenever somebody comes back to the page.
    pub fn seen(self, visible: Signal<bool>) -> Self {
        Effect::new(move |before: Option<bool>| {
            let now = visible.get();
            if now && before == Some(false) {
                self.load();
            }
            now
        });
        self
    }

    /// Asks again whenever something of this kind happens on the stream.
    pub fn follow(self, stream: &'static str, wanted: &'static str) -> Self {
        follow_stream(self.shell, stream, there, move |update| match update {
            StreamUpdate::Event { kind, .. } if **kind == *wanted => self.load(),
            // It comes in place of events. The first one says nothing new.
            StreamUpdate::Snapshot { .. } if self.known.try_get_untracked() == Some(true) => {
                self.load();
            }
            _ => {}
        });
        self
    }

    fn fetch(self, before: Option<Cursor>) {
        // A stream can say something once more after its view is gone.
        if self.round.now().is_none() {
            return;
        }
        let round = self.round.begin();
        self.before.set_value(before.clone());
        let first = before.is_none();
        // Whoever has asked for more doesn't lose their place when the list is read again.
        let wanted = match first {
            true => self.items.with_untracked(Vec::len),
            false => 0,
        };
        spawn_local(async move {
            let (mut found, mut from) = (vec![], before);
            let answer = loop {
                let Some((name, args)) = self.ask.try_with_value(|ask| ask(from.take())) else {
                    return;
                };
                let answer = self.shell.http().ask_as(name, args).await;
                if !self.round.is(round) {
                    return;
                }
                let page = answer.and_then(|answer| {
                    read::<Page<T>>(&answer).ok_or_else(|| Failure {
                        code: Code::Unavailable,
                        message: UNREADABLE.into(),
                        retry_after_ms: None,
                    })
                });
                match page {
                    Ok(page) => {
                        found.extend(page.items);
                        from = page.next;
                        if from.is_none() || found.len() >= wanted {
                            break Ok(from);
                        }
                    }
                    Err(failure) => break Err(failure),
                }
            };
            match answer {
                Ok(next) => {
                    self.problem.set(None);
                    self.known.set(true);
                    self.next.set(next);
                    self.items.update(|items| {
                        if first {
                            items.clear();
                        }
                        items.extend(found);
                    });
                }
                Err(failure) => self.problem.set(Some(failure.message)),
            }
        });
    }

    /// The entries, what stands there without any, and a button for more.
    pub fn draw(self, none: &'static str, row: fn(Self, T) -> AnyView) -> AnyView {
        self.draw_only(none, Signal::stored(|_| true), row)
    }

    /// The same for those that somebody wants to see. Older ones can be among those that
    /// aren't loaded yet.
    pub fn draw_only(
        self,
        none: &'static str,
        wanted: Signal<fn(&T) -> bool>,
        row: fn(Self, T) -> AnyView,
    ) -> AnyView {
        self.lines(none, wanted, move |one| row(self, one))
    }

    /// For rows that need more of the page than the list.
    pub fn draw_with(
        self,
        none: &'static str,
        row: impl Fn(T) -> AnyView + Send + 'static,
    ) -> AnyView {
        self.lines(none, Signal::stored(|_| true), row)
    }

    fn lines(
        self,
        none: &'static str,
        wanted: Signal<fn(&T) -> bool>,
        row: impl Fn(T) -> AnyView + Send + 'static,
    ) -> AnyView {
        let rows = move || {
            let wanted = wanted.get();
            let items = self.items.get().into_iter().filter(wanted);
            items.map(&row).collect_view()
        };
        let empty = move || {
            let wanted = wanted.get();
            let any = self.items.with(|items| items.iter().any(wanted));
            !any && self.known.get() && self.problem.with(Option::is_none)
        };
        let failed = Signal::derive(move || self.problem.with(Option::is_some));
        let waits = move || !self.known.get() && !failed.get();
        // The page that didn't come, and not the whole list instead of it.
        let again = move || self.fetch(self.before.get_value());
        view! {
            {trouble(self.problem, failed, again)}
            <Show when=waits>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </Show>
            <Show when=empty>
                <p>{none}</p>
            </Show>
            <ul role="list" class="rows">
                {rows}
            </ul>
            <Show when=move || self.next.with(Option::is_some)>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| self.fetch(self.next.get_untracked())
                >
                    "Show more"
                </button>
            </Show>
        }
        .into_any()
    }

    /// Runs a command, and then reads the list again.
    pub fn run<C: Command>(self, command: C) {
        self.then(command, |_| {});
    }

    /// The same, with something to do once it has worked.
    pub fn then<C: Command>(self, command: C, done: impl FnOnce(C::Output) + 'static) {
        run(self.shell, command, move |output| {
            done(output);
            self.load();
        });
    }
}

/// From the browser's source for secrets. Nothing without one.
pub fn random() -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    let crypto = window().crypto().ok()?;
    crypto.get_random_values_with_u8_array(&mut bytes).ok()?;
    Some(bytes)
}

/// What to say without one.
pub const NO_CHANCE: &str = "This browser can't make a secret. Use another one.";

/// The address of this server.
pub fn origin() -> String {
    window().location().origin().unwrap_or_default()
}

/// Secrets that are shown only once. They leave the page with the dialog.
#[derive(Clone, Copy)]
pub struct Once {
    open: RwSignal<bool>,
    title: RwSignal<String>,
    texts: RwSignal<Vec<(&'static str, String)>>,
}

impl Once {
    /// One for the page is enough.
    pub fn for_page() -> Self {
        let once = Self {
            open: RwSignal::new(false),
            title: RwSignal::new(String::new()),
            texts: RwSignal::new(vec![]),
        };
        Effect::new(move |_| {
            if !once.open.get() {
                once.texts.set(vec![]);
            }
        });
        once
    }

    /// Each text has a name and a button that copies it.
    pub fn show(self, title: impl Into<String>, texts: Vec<(&'static str, String)>) {
        self.title.try_set(title.into());
        self.texts.try_set(texts);
        self.open.try_set(true);
    }

    pub fn dialog(self) -> AnyView {
        view! {
            <Dialog open=self.open title=self.title>
                <p>"Copy it now. Nobody can see it again, and you can always make a new one."</p>
                <ul role="list" class="rows">
                    {move || {
                        let texts = self.texts.get().into_iter();
                        texts.map(|(name, text)| secret(name, text)).collect_view()
                    }}
                </ul>
            </Dialog>
        }
        .into_any()
    }
}

/// The page behind the dialog can say nothing, so the button does.
fn secret(name: &'static str, text: String) -> AnyView {
    let copied = RwSignal::new(None::<bool>);
    let own = text.clone();
    let copy = move |_| {
        let text = own.clone();
        spawn_local(async move {
            let done = crate::copied(&text).await;
            copied.try_set(Some(done));
        });
    };
    view! {
        <li>
            <p>{name}</p>
            <pre class="code">{text}</pre>
            <button class="button" type="button" aria-label=format!("Copy: {name}") on:click=copy>
                "Copy"
            </button>
            <p class="hint" role="status">
                {move || match copied.get() {
                    None => "",
                    Some(true) => "Copied",
                    Some(false) => "This browser didn't allow copying. Select the text yourself.",
                }}
            </p>
        </li>
    }
    .into_any()
}

/// A choice from a list that begins with its first option, also when the chosen
/// one is gone.
#[derive(Clone, Copy)]
pub struct Pick {
    chosen: RwSignal<String>,
    options: Signal<Vec<(String, String)>>,
}

impl Pick {
    pub fn new(options: Signal<Vec<(String, String)>>) -> Self {
        Self {
            chosen: RwSignal::new(String::new()),
            options,
        }
    }

    pub fn set(self, id: String) {
        self.chosen.set(id);
    }

    fn of(chosen: &str, options: &[(String, String)]) -> String {
        let own = options.iter().find(|(id, _)| id == chosen);
        let one = own.or(options.first());
        one.map(|(id, _)| id.clone()).unwrap_or_default()
    }

    pub fn get(self) -> String {
        let chosen = self.chosen.get();
        self.options.with(|options| Self::of(&chosen, options))
    }

    /// Without tracking, for a click.
    pub fn now(self) -> String {
        let chosen = self.chosen.get_untracked();
        self.options
            .with_untracked(|options| Self::of(&chosen, options))
    }

    pub fn field(self, label: impl Into<String>) -> AnyView {
        let label = label.into();
        let value = Signal::derive(move || self.get());
        view! {
            <Choice
                label
                options=self.options
                value
                on_change=Callback::new(move |id| self.chosen.set(id))
            />
        }
        .into_any()
    }
}

/// Asks once more before something that can't be undone.
#[derive(Clone, Copy)]
pub struct Sure {
    open: RwSignal<bool>,
    title: RwSignal<String>,
    text: RwSignal<&'static str>,
    action: RwSignal<&'static str>,
    act: StoredValue<Option<Rc<dyn Fn()>>, LocalStorage>,
}

impl Sure {
    /// One for the page is enough.
    pub fn for_page() -> Self {
        Self {
            open: RwSignal::new(false),
            title: RwSignal::new(String::new()),
            text: RwSignal::new(""),
            action: RwSignal::new(""),
            act: StoredValue::new_local(None),
        }
    }

    pub fn ask(
        self,
        title: impl Into<String>,
        text: &'static str,
        action: &'static str,
        act: impl Fn() + 'static,
    ) {
        self.title.set(title.into());
        self.text.set(text);
        self.action.set(action);
        self.act.set_value(Some(Rc::new(act)));
        self.open.set(true);
    }

    pub fn dialog(self) -> AnyView {
        let act = self.act;
        view! {
            <aulora_web_ui::Confirm
                open=self.open
                title=self.title
                text=Signal::derive(move || self.text.get().to_owned())
                action=Signal::derive(move || self.action.get().to_owned())
                on_yes=Callback::new(move |()| {
                    if let Some(act) = act.try_get_value().flatten() {
                        act();
                    }
                })
            />
        }
        .into_any()
    }
}

/// Options of a choice that never change.
pub fn options(list: &'static [(&'static str, &'static str)]) -> Signal<Vec<(String, String)>> {
    Signal::derive(move || {
        let list = list.iter();
        list.map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
            .collect()
    })
}

/// One line of a list, and what there is to say about it.
pub fn fact(name: impl Into<String>, detail: impl Into<String>) -> AnyView {
    row(name, detail, ().into_any())
}

/// The same with buttons beside it.
pub fn row(name: impl Into<String>, detail: impl Into<String>, buttons: AnyView) -> AnyView {
    let (name, detail) = (name.into(), detail.into());
    view! {
        <li class="row">
            <div>
                <p>{name}</p>
                <p class="hint">{detail}</p>
            </div>
            <div class="actions">{buttons}</div>
        </li>
    }
    .into_any()
}

/// A button of a [`row`]. `spoken` says what it is about.
pub fn button(words: &'static str, spoken: impl Into<String>, act: impl Fn() + 'static) -> AnyView {
    let spoken = format!("{words}: {}", spoken.into());
    view! {
        <button class="button" type="button" aria-label=spoken on:click=move |_| act()>
            {words}
        </button>
    }
    .into_any()
}

/// A part of the page with its list.
pub fn list(title: &'static str, all: Vec<AnyView>) -> AnyView {
    view! {
        <section aria-label=title>
            <h2>{title}</h2>
            <ul role="list" class="rows">
                {all}
            </ul>
        </section>
    }
    .into_any()
}
