//! What a page of the administration asks the server for, and the texts that
//! someone changes there. Every page needs the same: to say how an answer
//! stands, to ask again, and to leave alone what is being typed.
use aulora_api::{
    Code, Command, Failure, Query,
    access::{Cursor, Page},
};
use aulora_web_client::{Link, StreamUpdate, Subscription};
use aulora_web_identity::{moment, run};
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::{Choice, Dialog, Show, TextField, set_back};
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, de::DeserializeOwned};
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
        let live = self.shell.live();
        hold(live.subscribe(stream, move |update| match update {
            StreamUpdate::Snapshot { .. } => self.load(),
            StreamUpdate::Event { kind, .. } => {
                if kinds.is_empty() || kinds.contains(&&**kind) {
                    self.load();
                }
            }
            StreamUpdate::Closed(_) => self.close(),
            StreamUpdate::Ready | StreamUpdate::Signal { .. } | StreamUpdate::Delayed => {}
        }));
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
            <p class="problem" role="alert">
                {move || self.problem.get()}
            </p>
            <p class="hint" role="status">
                {words}
            </p>
        }
        .into_any()
    }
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
            let new = answer.map(<T as Deserialize>::deserialize).transpose();
            let new = new.map_err(|_| Failure {
                code: Code::Unavailable,
                message: UNREADABLE.into(),
                retry_after_ms: None,
            })?;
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
    /// An answer to an older question comes too late.
    round: StoredValue<u32>,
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
            round: StoredValue::new(0),
            ask: StoredValue::new_local(ask),
        };
        list.load();
        list
    }

    /// From the beginning.
    pub fn load(self) {
        self.fetch(None);
    }

    /// Asks again whenever something of this kind happens on the stream.
    pub fn follow(self, stream: &'static str, wanted: &'static str) -> Self {
        let live = self.shell.live();
        hold(live.subscribe(stream, move |update| {
            if matches!(update, StreamUpdate::Event { kind, .. } if **kind == *wanted) {
                self.load();
            }
        }));
        self
    }

    fn fetch(self, before: Option<Cursor>) {
        let Some(round) = self.round.try_get_value().map(|round| round + 1) else {
            return;
        };
        self.round.set_value(round);
        let first = before.is_none();
        let (name, args) = self.ask.with_value(|ask| ask(before));
        spawn_local(async move {
            let answer = self.shell.http().ask_as(name, args).await;
            if self.round.try_get_value() != Some(round) {
                return;
            }
            let page = answer.and_then(|answer| {
                Page::<T>::deserialize(&answer).map_err(|_| Failure {
                    code: Code::Unavailable,
                    message: UNREADABLE.into(),
                    retry_after_ms: None,
                })
            });
            match page {
                Ok(page) => {
                    self.problem.set(None);
                    self.next.set(page.next);
                    self.items.update(|items| {
                        if first {
                            items.clear();
                        }
                        items.extend(page.items);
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
        let rows = move || {
            let wanted = wanted.get();
            let items = self.items.get().into_iter().filter(wanted);
            items.map(|one| row(self, one)).collect_view()
        };
        let empty = move || {
            let wanted = wanted.get();
            let any = self.items.with(|items| items.iter().any(wanted));
            !any && self.problem.with(Option::is_none)
        };
        view! {
            <p class="problem" role="alert">
                {move || self.problem.get()}
            </p>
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
        run(self.shell, command, move |_| self.load());
    }
}

/// Keeps a stream for as long as the view that calls this.
pub fn hold(subscription: Subscription) {
    let held = StoredValue::new_local(Some(subscription));
    on_cleanup(move || {
        held.try_set_value(None);
    });
}

/// A text that follows the server until someone types into it. If somebody else
/// changes it then, both stand there, and the person chooses.
#[derive(Clone, Copy)]
pub struct Text {
    pub value: RwSignal<String>,
    /// What the server had when they began.
    base: RwSignal<String>,
    theirs: RwSignal<Option<String>>,
}

impl Text {
    pub fn new(now: impl Into<String>) -> Self {
        let now = now.into();
        Self {
            value: RwSignal::new(now.clone()),
            base: RwSignal::new(now),
            theirs: RwSignal::new(None),
        }
    }

    /// The server has this now.
    pub fn follow(self, now: String) {
        let Some(base) = self.base.try_get_untracked() else {
            return;
        };
        let typed = self.value.get_untracked();
        if typed == base || typed == now {
            self.base.set(now.clone());
            self.theirs.set(None);
            self.value.set(now);
        } else if base != now {
            self.theirs.set(Some(now));
        }
    }

    pub fn is_changed(self) -> bool {
        self.value
            .with(|value| self.base.with(|base| value != base))
    }

    /// What to save, or nothing while somebody else's text waits for a choice.
    pub fn ready(self) -> Option<String> {
        let waits = self.theirs.with_untracked(Option::is_some);
        (!waits).then(|| self.value.get_untracked())
    }

    /// The server took this.
    pub fn saved(self, text: String) {
        self.base.try_set(text);
    }

    /// It is about something else now.
    pub fn reset(self, now: String) {
        self.theirs.try_set(None);
        self.base.try_set(now.clone());
        self.value.try_set(now);
    }

    /// Said below a field, with the choice.
    pub fn meanwhile(self) -> AnyView {
        let theirs = self.theirs;
        view! {
            <Show when=move || theirs.with(Option::is_some)>
                <div class="stack">
                    <p class="problem" role="alert">
                        "Somebody else has changed this meanwhile."
                    </p>
                    <pre class="code">{move || theirs.get()}</pre>
                    <div class="actions">
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                if let Some(now) = theirs.get_untracked() {
                                    theirs.set(None);
                                    self.base.set(now);
                                }
                            }
                        >
                            "Keep mine"
                        </button>
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                if let Some(now) = theirs.get_untracked() {
                                    theirs.set(None);
                                    self.base.set(now.clone());
                                    self.value.set(now);
                                }
                            }
                        >
                            "Take theirs"
                        </button>
                    </div>
                </div>
            </Show>
        }
        .into_any()
    }

    pub fn field(self, label: impl Into<String>, hint: &'static str) -> AnyView {
        let label = label.into();
        view! {
            <TextField label value=self.value required=false hint />
            {self.meanwhile()}
        }
        .into_any()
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
