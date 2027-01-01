//! Tells the rules what happened, and carries out what they decide.
use crate::{
    device, goal,
    page::{self, Page},
    rules::{Rules, Sound},
    sound,
    stage::{self, Stage},
    start::{CallSound, begun},
};
use aulora_account::{Now, Told};
use aulora_api::{Id, Query, board::GetCard, notifications::GetWake};
use aulora_client_chat::{ById, unread};
use aulora_client_notices::{
    Apart, Choices, Chosen, Edit, Inbox, Notices, Outcome, Scope, Settings, Step, View,
};
use aulora_web_client::{Link, News};
use aulora_web_shell::{Place, Route, Shared, Shell};
use aulora_web_ui::once_drawn;
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::Duration,
};
use wasm_bindgen::JsCast;
use web_sys::MessagePort;

type Work = Box<dyn FnOnce(&mut Notices, &mut Page, Now) -> Step>;

pub(crate) struct Engine {
    shell: Shell,
    rules: RefCell<Notices>,
    page: RefCell<Page>,
    /// What is still to be told, in order. The rules never run inside of themselves.
    work: RefCell<VecDeque<Work>>,
    busy: Cell<bool>,
    timer: Cell<Option<TimeoutHandle>>,
    stage: Stage,
    /// Grows when there is something else to draw.
    version: Shared<u32>,
}

thread_local! {
    static ENGINE: RefCell<Option<Rc<Engine>>> = const { RefCell::new(None) };
}

fn here() -> Option<Rc<Engine>> {
    ENGINE.with_borrow(Clone::clone)
}

/// The difference between local time and UTC in minutes.
pub(crate) fn zone() -> i32 {
    -(js_sys::Date::new_0().get_timezone_offset() as i32)
}

pub(crate) fn unix() -> i64 {
    js_sys::Date::now() as i64
}

/// An answer to a question of the rules.
pub(crate) fn tell(told: Told) {
    if let Some(engine) = here() {
        engine.tell(told);
    }
}

/// Whether the rules need this. The others are for views, and some of them are large.
fn matters(news: &News) -> bool {
    match news {
        News::Snapshot { stream, .. }
        | News::Event { stream, .. }
        | News::Ready { stream }
        | News::Delayed { stream, .. } => {
            stream == "calls"
                || stream == "meetings"
                || stream.starts_with("user:")
                || stream.starts_with("activity:")
                || stream.starts_with("for_you:")
        }
        News::Done { op, .. } | News::Failed { op, .. } => page::is_answered(op),
        News::Signal { .. } | News::Absent { .. } => false,
        _ => true,
    }
}

/// Starts it, once for the page. It draws nothing. A view can need it before the page has
/// started it, but everything in it lives as long as the page, and not as long as that view.
pub fn engine(shell: Shell, _: Option<Place>) -> AnyView {
    if here().is_none() {
        match begun().owner() {
            Some(owner) => owner.with(|| begin(shell)),
            None => begin(shell),
        }
    }
    ().into_any()
}

fn begin(shell: Shell) {
    let wanted = RwSignal::new(ById::new());
    let chosen = begun().chosen.get_untracked();
    let chosen = chosen.map_or_else(device::load, |text| device::parsed(&text));
    let engine = Rc::new(Engine {
        shell,
        rules: RefCell::new(Notices::new(chosen, zone())),
        page: RefCell::new(Page::new(shell, wanted)),
        work: RefCell::default(),
        busy: Cell::new(false),
        timer: Cell::new(None),
        stage: Stage::new(shell),
        version: Shared::new(0),
    });
    ENGINE.set(Some(engine.clone()));

    device::make();
    let account = shell.account();
    let account = Memo::new(move |_| account.get());
    let own = engine.clone();
    Effect::new(move |before: Option<Option<Id>>| {
        let now = account.get();
        own.page.borrow_mut().enter(now.clone());
        own.look();
        device::begin(shell, now.clone());
        if before.is_some_and(|before| before != now) {
            // What the last one chose here went with them.
            take(device::load());
        }
        now
    });

    // Whether the server can wake this browser is asked once. If nobody could say it, the next
    // connection is a good moment.
    let link = shell.link();
    Effect::new(move |_| {
        if link.get() == Link::Online {
            device::look_again(shell);
        }
    });

    // What nobody tells, but the rules look at.
    let workspace = workspace();
    let unread = begun().unread();
    let own = engine.clone();
    Effect::new(move |_| {
        link.track();
        workspace.standing().track();
        workspace.about().track();
        workspace.me().track();
        workspace.channels().track();
        workspace.preferences().track();
        if let Some(unread) = unread {
            unread.track();
        }
        own.page.borrow_mut().spoil();
        own.look();
    });
    let names = Memo::new(move |_| {
        let wanted = wanted.get().into_keys();
        let named = wanted.map(|person| {
            let name = workspace.name(&person);
            (person, name)
        });
        named.collect::<ById<String>>()
    });
    let own = engine.clone();
    Effect::new(move |_| {
        own.page.borrow_mut().learn_names(names.get());
        own.look();
    });

    let own = engine.clone();
    shell.live().watch(move |news| {
        let number = own.page.try_borrow().ok().and_then(|page| page.number());
        // While the rules run, the account can't change, and they know it themselves.
        if matters(news) {
            own.hear(number, news.clone());
        }
    });
    let own = engine.clone();
    shell.hear_worker(move |kind, event| {
        if kind == "wake" {
            let port = event.ports().get(0).dyn_into::<MessagePort>().ok();
            if let Some(port) = port.filter(|_| own.stage.leads()) {
                own.woken(port);
            }
        }
    });

    let route = shell.route();
    let own = engine.clone();
    Effect::new(move |_| {
        route.track();
        own.look_around();
    });
    for event in ["focus", "blur", "visibilitychange", "pageshow"] {
        let own = engine.clone();
        let _ = window_event_listener_untyped(event, move |_| own.look_around());
    }
    // Another tab can be the one that decides, so it has to hear of this before anything comes.
    for event in ["resize", "click", "popstate"] {
        let own = engine.clone();
        let _ = window_event_listener_untyped(event, move |_| {
            let own = own.clone();
            once_drawn(move || own.look_again());
        });
    }
    let own = engine.clone();
    let _ = window_event_listener_untyped("pagehide", move |_| own.stage.leave());

    let open = begun().open;
    let own = engine.clone();
    Effect::new(move |_| {
        if let Some(wanted) = open.get().filter(|_| account.with(Option::is_some)) {
            open.set(None);
            own.open(&wanted);
        }
    });
    engine.stage.begin();
    begun().above.set(Some(stage::above));
    begun().ringing.set_value(Some(end_ringing));
    let own: &'static dyn Rules = &Own;
    begun().rules.set(Some(own));
    device::tell_worker(engine.rules.borrow().settings());
}

impl Engine {
    fn now(&self) -> Now {
        Now {
            ticks: self.shell.live().clock(),
            unix: unix(),
        }
    }

    fn push(&self, work: Work) {
        self.work.borrow_mut().push_back(work);
        self.run();
    }

    fn run(&self) {
        if self.busy.replace(true) {
            return;
        }
        loop {
            let next = self.work.borrow_mut().pop_front();
            let Some(work) = next else { break };
            let now = self.now();
            let step = {
                let mut page = self.page.borrow_mut();
                page.refresh();
                work(&mut self.rules.borrow_mut(), &mut page, now)
            };
            self.carry_out(step);
        }
        self.busy.set(false);
    }

    fn carry_out(&self, step: Step) {
        for job in step.jobs {
            if Some(job.account) != self.page.borrow().number() {
                continue;
            }
            let back = match self.shell.local() {
                Some(local) => local.with(|store| job.run(store)),
                // Nothing can be stored here, so it begins anew with each page.
                None => match job.run_apart(&[]) {
                    Apart::Back(back) => Some(back),
                    Apart::Write(_) | Apart::Nothing => None,
                },
            };
            if let Some(back) = back {
                let back: Work = Box::new(move |rules, page, now| rules.back(page, back, now));
                self.work.borrow_mut().push_back(back);
            }
        }
        for id in &step.hides {
            self.stage.hide(id);
        }
        let volume = self.rules.borrow().settings().sounds.volume;
        for notice in &step.shows {
            self.stage.show(notice, volume);
        }
        let loud = {
            let (rules, page) = (self.rules.borrow(), self.page.borrow());
            let number = page.number();
            number.and_then(|number| rules.ringtone(number, self.now()))
        };
        sound::loud(loud);
        for (_, outcome) in &step.woken {
            self.stage.answer(match outcome {
                Outcome::Shown(_) => Some("shown"),
                Outcome::Nothing => Some("nothing"),
                Outcome::Unreachable => None,
            });
        }
        for words in step.says {
            self.shell.tell(words);
        }
        if step.changed {
            self.count();
            self.version
                .update(|version| *version = version.wrapping_add(1));
        }
        let timer = step.wake.map(|after| {
            let after = Duration::from_millis(after.min(i32::MAX as u64));
            let tick = || {
                if let Some(engine) = here() {
                    engine.push(Box::new(|rules, page, now| rules.tick(page, now)));
                }
            };
            set_timeout_with_handle(tick, after).ok()
        });
        if let Some(old) = self.timer.replace(timer.flatten()) {
            old.clear();
        }
    }

    /// The numbers on the rail, in the title and on the icon of an installed page.
    fn count(&self) {
        let (rules, page) = (self.rules.borrow(), self.page.borrow());
        let now = self.now();
        let known = page.number().filter(|number| {
            let choices = rules.choices(*number);
            choices.is_some_and(Choices::is_known)
        });
        let chat = known.map(|number| rules.in_chat(&*page, number, now));
        let start = begun();
        if start.chat.get_untracked() != chat {
            start.chat.set(chat);
        }
        let waiting = known.map_or(0, |number| rules.waiting(&*page, number, now).for_you);
        if start.waiting.get_untracked() != waiting {
            start.waiting.set(waiting);
        }
        let count = rules.badge(&*page, now).count;
        self.shell.mark((count > 0).then(|| unread::label(count)));
        device::badge(count);
    }

    fn tell(&self, told: Told) {
        self.push(Box::new(move |rules, page, now| {
            rules.told(page, &[told], now)
        }));
    }

    /// `number` is nothing if the rules are at work, which then have an account.
    fn hear(&self, number: Option<u64>, news: News) {
        self.look_again();
        self.push(Box::new(move |rules, page, now| {
            match number.or(page.number()) {
                Some(number) => rules.told(page, &[Told::News { number, news }], now),
                None => Step::default(),
            }
        }));
    }

    fn look(&self) {
        self.look_again();
        self.push(Box::new(|rules, page, now| rules.told(page, &[], now)));
    }

    /// The page can show something else without another address: a list beside the messages, or
    /// less room. So this looks before the rules decide about anything.
    fn look_again(&self) {
        let route = self.shell.route().get_untracked();
        if self.stage.is_front(route.as_ref()) {
            self.tell_front();
        }
    }

    /// Something else is in front of someone, here or in another tab.
    pub fn look_around(&self) {
        let route = self.shell.route().get_untracked();
        self.stage.is_front(route.as_ref());
        self.tell_front();
    }

    fn tell_front(&self) {
        let front = self.stage.front();
        self.push(Box::new(move |rules, page, now| {
            let account = page.number().unwrap_or_default();
            let views = front.into_iter().map(|place| View { account, place });
            rules.front(page, views.collect(), now)
        }));
    }

    fn woken(&self, port: MessagePort) {
        self.stage.asked(port);
        self.push(Box::new(|rules, page, now| match page.number() {
            Some(number) => rules.woken(page, number, None, now),
            None => Step {
                woken: vec![(None, Outcome::Unreachable)],
                ..Step::default()
            },
        }));
    }

    /// Someone clicked on what the system shows.
    fn open(&self, wanted: &str) {
        if let Some(id) = wanted.strip_prefix("notice=") {
            self.touch(id.to_owned(), true);
        } else if let Some(wake) = wanted.strip_prefix("wake=").and_then(Id::new) {
            let shell = self.shell;
            spawn_local(async move {
                if let Some(route) = place_of(shell, wake).await {
                    shell.go(&route);
                }
            });
        }
    }

    /// Someone clicked on a notice, or put it away.
    pub fn touch(&self, id: String, opens: bool) {
        self.stage.dismiss(&id);
        let shell = self.shell;
        self.push(Box::new(move |rules, page, now| {
            let (found, step) = rules.touched(page, &id, now);
            let route = found.and_then(|(_, place)| goal::route(&place));
            if let Some(route) = route.filter(|_| opens) {
                shell.go(&route);
            }
            step
        }));
    }
}

/// What a wake was about, if this person may still see it. The browser that shows it has the
/// session, and the page asks for the place only now.
async fn place_of(shell: Shell, wake: Id) -> Option<Route> {
    let http = shell.http();
    let woken = http.ask(&GetWake { wake: Some(wake) }).await.ok()??;
    if let Some(route) = goal::woken(&woken) {
        return Some(route);
    }
    let card = woken.subject;
    // Only its board counts here, and the type of a whole card is a lot to load for that.
    let args = json!({"card": card});
    let found = http.ask_by_name(GetCard::NAME, &args).await.ok()?;
    let board = found["board"].as_str().and_then(Id::new)?;
    Some(Route::Card { board, card })
}

// For what is drawn. Each of these tracks, so read them inside a view.

/// Reads the rules, again whenever something is another.
fn read<T>(ask: impl FnOnce(&Notices, &Page) -> Option<T>) -> Option<T> {
    let engine = here()?;
    engine.version.track();
    let (rules, page) = (
        engine.rules.try_borrow().ok()?,
        engine.page.try_borrow().ok()?,
    );
    ask(&rules, &page)
}

fn settings() -> Settings {
    read(|rules, _| Some(rules.settings().clone())).unwrap_or_else(device::load)
}

fn quiet_until() -> Option<i64> {
    let ticks = 0;
    let now = Now {
        ticks,
        unix: unix(),
    };
    read(|rules, _| rules.quiet_until(now))
}

fn chosen(scope: &Scope) -> Option<Chosen> {
    let now = workspace().shell().live().server_time();
    read(|rules, page| rules.choices(page.number()?)?.of(page.lists(), scope, now))
}

fn choices() -> Option<Choices> {
    read(|rules, page| rules.choices(page.number()?).cloned())
}

fn channels() -> Vec<(Id, String)> {
    let all = read(|_, page| {
        let lists = page.lists();
        let open = lists.channels().filter(|channel| !channel.archived);
        Some(
            open.map(|channel| (channel.id.clone(), lists.title(channel)))
                .collect::<Vec<_>>(),
        )
    });
    all.unwrap_or_default()
}

fn inbox() -> Option<Inbox> {
    let engine = here()?;
    let now = engine.now();
    read(|rules, page| rules.inbox(page, page.number()?, now))
}

// What someone does.

/// For the account that is signed in. Nothing happens without one.
fn act(what: impl FnOnce(&mut Notices, &mut Page, u64, Now) -> Step + 'static) {
    if let Some(engine) = here() {
        engine.push(Box::new(move |rules, page, now| match page.number() {
            Some(number) => what(rules, page, number, now),
            None => Step::default(),
        }));
    }
}

/// Another tab has changed them, or this one.
pub(crate) fn take(settings: Settings) {
    let Some(engine) = here() else { return };
    device::tell_worker(&settings);
    engine.push(Box::new(move |rules, page, now| {
        rules.set(page, settings, now)
    }));
}

pub(crate) fn touch(id: String, opens: bool) {
    if let Some(engine) = here() {
        engine.touch(id, opens);
    }
}

fn end_ringing(call: &Id, declined: bool) {
    let Some(engine) = here() else { return };
    engine.stage.silence(call);
    if declined {
        let call = call.clone();
        engine.push(Box::new(move |rules, page, now| match page.number() {
            Some(number) => rules.declined(page, number, &call, now),
            None => Step::default(),
        }));
    }
}

/// Another tab has something else in front.
pub(crate) fn look_around() {
    if let Some(engine) = here() {
        engine.look_around();
    }
}

pub(crate) fn with_stage(call: impl FnOnce(&Stage)) {
    if let Some(engine) = here() {
        call(&engine.stage);
    }
}

struct Own;

impl Rules for Own {
    fn settings(&self) -> Settings {
        settings()
    }

    fn set(&self, settings: Settings) {
        device::save(&settings);
        take(settings);
    }

    fn quiet_until(&self) -> Option<i64> {
        quiet_until()
    }

    fn choices(&self) -> Option<Choices> {
        choices()
    }

    fn chosen(&self, scope: &Scope) -> Option<Chosen> {
        chosen(scope)
    }

    fn choose(&self, edit: Edit) {
        act(move |rules, page, number, now| rules.choose(page, number, &edit, now));
    }

    fn channels(&self) -> Vec<(Id, String)> {
        channels()
    }

    fn play(&self, sound: Sound) {
        let volume = untrack(settings).sounds.volume;
        match sound {
            Sound::Notice(cue) => sound::play(cue, volume),
            Sound::Call(sound) => sound::call(sound, volume),
        }
    }

    fn call_sound(&self, sound: CallSound) {
        let own = untrack(settings);
        let is_on = match sound {
            CallSound::Joined => own.sounds.joined,
            CallSound::Left => own.sounds.left,
            CallSound::Connected => own.sounds.connected,
        };
        if own.on && is_on {
            sound::call(sound, own.sounds.volume);
        }
    }

    fn inbox(&self) -> Option<Inbox> {
        inbox()
    }

    fn list(&self, open: bool) {
        act(move |rules, page, number, now| rules.list(page, number, open, now));
    }

    fn see(&self, entry: Option<String>) {
        act(move |rules, page, number, now| match entry {
            Some(entry) => rules.see(page, number, &entry, now),
            None => rules.see_all(page, number, now),
        });
    }

    fn older(&self) {
        act(|rules, page, number, now| rules.older(page, number, now));
    }

    fn state(&self) -> device::State {
        device::state()
    }

    fn problem(&self) -> Option<String> {
        device::problem()
    }

    fn changed(&self) -> u32 {
        device::changed()
    }

    fn look_again(&self, shell: Shell) {
        device::look_again(shell);
    }

    fn turn_on(&self, shell: Shell) {
        device::turn_on(shell);
    }

    fn turn_off(&self, shell: Shell) {
        device::turn_off(shell);
    }
}
