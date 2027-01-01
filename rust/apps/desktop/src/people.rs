//! Everyone who is signed in, as one model that all windows share. `aulora-account` decides
//! and does the work. This turns it into what the shell shows.
mod features;
mod plays;
mod transfers;

pub use self::{
    plays::Play,
    transfers::{NO_DIALOG, Picture, Saving},
};
use crate::{spare, trust::SystemTrust, unsaved};
use aulora_account::{
    Account, Accounts, Act, Desk, Do, Gone, Happened, Now, Setup, Standing, Status, Step, Told,
    Trouble, explain, read,
};
use aulora_api::{
    Id,
    identity::{Device, GetMe, Me},
};
use aulora_api_client::{NOT_A_PAGE, News};
use aulora_calls::{Calls, Unsent, concerns};
use aulora_client_chat::{Names, text::Unsendable, unread::Total};
use aulora_client_emoji::{Recent, Tone};
use aulora_conversation::{
    Back, Conversation, Drawer, Now as Clock, Out, Say, Search, Shelf, Slot, Talks,
};
use aulora_from_1x::{Part, Past, Places, Removal, Work};
use aulora_media::{control::JoinTarget, engine::Command, video::covers::Own};
use aulora_preferences::ThemeFile;
use aulora_storage::{
    Account as Owner, CLEAR_FAILED, KeyError, Risk, SecretVault, Store, SystemVault, VaultKeys, Why,
};
use aulora_ui_gpui::{
    diagnostics::{Level, record},
    features::open_external,
    profile::{self, Presence, Profile, Server},
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, Global, SharedString, Task, WeakEntity,
    WindowId,
};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    hash::{BuildHasher, DefaultHasher, Hash, Hasher, RandomState},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError, mpsc},
    task::Poll,
    time::Duration,
};
use zeroize::Zeroizing;

/// What a server's minimum is compared with. Packages name the version of their release when
/// they are built. With a fixed one, an updated app would be told to update for ever.
pub const VERSION: &str = match option_env!("AULORA_VERSION") {
    Some(version) => version,
    None => "2.0.0",
};

/// How long the windows have between two parts of what a server sends without an end.
pub const TURN: Duration = Duration::from_millis(5);

const LOST: &str = "This computer can’t open its saved sign-ins any more. Sign in again.";
const PAST_LOST: &str = "The earlier Aulora app may still have data of this account on this computer. This \
    app can’t read it now, so it can’t remove it.";
const UNSAVED: &str = "This computer couldn’t save your sign-in. You’ll have to sign in again after \
    you quit Aulora.";
const UNDELETED: &str = "This computer couldn’t delete the sign-in that you left yet. Aulora tries again \
    at its next start, and doesn’t sign you in with it.";
const UNSETTLED: &str = "This computer couldn’t delete your sign-in yet, or write down that you signed \
    out. Aulora goes on trying while it is open. If it closes before that, you may still be signed \
    in at the next start.";
const UNTOLD: &str = "You’re signed out on this computer, but the server couldn’t be told. End the \
    session from another device.";

/// The key store of this computer. Tests leave it alone, and see one that isn't there.
struct KeyStore {
    /// Only the app that has the files may use it. Two would each write their own list of who is
    /// signed in, and the later one would forget the accounts of the other.
    is_ours: bool,
}

impl KeyStore {
    fn beside(files: Option<&Path>) -> Self {
        Self {
            is_ours: files.is_some(),
        }
    }

    fn there(&self) -> Result<SystemVault, KeyError> {
        if cfg!(test) || !self.is_ours {
            Err(KeyError::Unavailable("it isn’t for this run".into()))
        } else {
            Ok(SystemVault)
        }
    }
}

impl SecretVault for KeyStore {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        self.there()?.read(name)
    }
    fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
        self.there()?.write(name, secret)
    }
    fn delete(&self, name: &str) -> Result<(), KeyError> {
        self.there()?.delete(name)
    }
}

/// Whether the store of an account has words that the server doesn't have. Nothing where nobody
/// knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unsaved {
    pub messages: Option<bool>,
    pub places: unsaved::Kept,
    /// What [`People::typed`] was at that moment.
    pub typed: Option<BTreeSet<u64>>,
}

const UNOPENED: &str = "What Aulora has kept of one of your servers on this computer can’t be \
    opened. It stays there, and until it can be opened again nothing new is kept.";

/// How long the app is left alone before it fills the index of the search. What someone
/// looks at comes first after a start.
const SETTLE: Duration = Duration::from_secs(10);
/// Between two looks for what is new in it, and at whether the computer can spare it.
const AGAIN: Duration = Duration::from_secs(60);

/// What goes with the app, by account, as each store has said it last, and what was typed there. See
/// [`unsaved::typed`].
type Risks = BTreeMap<u64, (Vec<Risk>, BTreeSet<u64>)>;

/// For whoever only has the app.
struct Everyone(WeakEntity<People>);
impl Global for Everyone {}

/// Stands for the messages of an account that only the memory has. See
/// [`Talks::unwritten_mark`].
pub fn unwritten_mark(account: u64, cx: &App) -> Option<u64> {
    let people = cx.try_global::<Everyone>()?.0.upgrade()?;
    let talking = people.read(cx).talking.get(&account)?;
    talking.talks.unwritten_mark()
}

/// Call it after everything that can write a draft, so that whoever wants to end the app hears of
/// it at once and only once.
fn note_risks(all: &Mutex<Risks>, number: u64, store: &Store) {
    let risks = (unsaved::risks(store), unsaved::typed(store));
    let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
    all.insert(number, risks);
}

pub struct People {
    desk: Desk<VaultKeys<KeyStore>>,
    /// Who the accounts are, once their servers said so.
    names: BTreeMap<u64, Me>,
    /// Questions for that, by ticket.
    asked: BTreeMap<u64, u64>,
    /// The window in which someone adds a server, while others are there.
    adding: Option<WindowId>,
    /// Windows that show Aulora although nobody is signed in, such as for Diagnostics.
    lifted: Vec<WindowId>,
    /// The window that someone has just signed in from, and that server's ID.
    arrived: Option<(WindowId, SharedString)>,
    /// To say once.
    said: Vec<String>,
    /// The same about accounts whose person has to sign in again, by their servers. The page of
    /// each says it too.
    lapsed: Vec<(SharedString, String)>,
    /// What the stores have only in memory. See [`Self::risks`].
    risks: Arc<Mutex<Risks>>,
    /// This computer has data and battery to spare. Not known at first.
    spare: bool,
    talking: BTreeMap<u64, Talking>,
    /// The calls of everyone here, and the engine for the one that someone is in.
    calls: Calls,
    /// The picture that the person has put behind themselves in calls.
    cover: Own,
    /// Where this app keeps what belongs to no account. Nothing is kept without it.
    folder: Option<PathBuf>,
    /// What the 1.x app has left. Nothing until it is read, and without a folder of our own.
    past: Option<Past>,
    /// Why nobody will know in this run what 1.x has left: its files or ours can't be read.
    past_failed: bool,
    /// Whose each account is, since nobody says so any more once it is gone.
    whose: BTreeMap<u64, (Id, String)>,
    /// Deleted before `past` was read.
    parted: Vec<(Id, String)>,
    /// What 1.x has of deleted accounts is being removed right now.
    clears: bool,
    /// Since the start it was looked for what is still there of earlier deletions.
    cleared: bool,
    /// What was said about each deletion, while the rest of the answer is still to come.
    farewells: Vec<String>,
    /// Whether 1.x is running. Nothing if nobody can say.
    pub(crate) earlier_runs: fn() -> Option<bool>,
    /// Those of its messages that are on their way into a draft.
    moving: BTreeSet<String>,
    /// The folder for copies that a player reads.
    copies: PathBuf,
    /// What waits in each account, from whoever knows more than its lists do.
    waiting: BTreeMap<u64, Total>,
    /// What came of work on a store, in its order.
    backs: async_channel::Sender<Came>,
    /// How many answers of the stores nobody has heard yet. See [`Self::is_answered`].
    unheard: Rc<Cell<usize>>,
    heard: async_channel::Sender<()>,
}

/// Goes along with work on a store and what comes back of it. Once it is dropped, the answer has
/// arrived, or none comes.
struct Answer(async_channel::Sender<()>);

impl Answer {
    fn to(unheard: &Cell<usize>, heard: &async_channel::Sender<()>) -> Self {
        unheard.set(unheard.get() + 1);
        Self(heard.clone())
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

/// What came of work on an account's store.
type Came = (u64, Vec<Back>, Answer);

/// Arrives after everything that came of earlier work, with nothing in it. Also if there is no store
/// any more, and nobody does the work that this goes along with.
struct Last(Option<(u64, Answer)>, async_channel::Sender<Came>);

impl Drop for Last {
    fn drop(&mut self) {
        if let Some((number, answer)) = self.0.take() {
            let _ = self.1.try_send((number, vec![], answer));
        }
    }
}

/// The session of these conversations is over. See [`People::let_go`].
struct Parting {
    /// Its ID in the shell. Another sign-in has another number, and the same one of these.
    server: Option<SharedString>,
    /// So much work the store had been given then, and how often it was asked since.
    jobs: u64,
    rounds: u32,
}

/// Lets whatever waits for its turn go first.
pub(crate) async fn turn() {
    let mut waited = false;
    std::future::poll_fn(|cx| {
        if std::mem::replace(&mut waited, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// The open conversations of one account.
struct Talking {
    talks: Talks,
    /// Counts the work that the store was given.
    jobs: u64,
    parting: Option<Parting>,
    /// Lives beside the store, and only the store's thread uses it.
    drawer: Arc<Mutex<Drawer>>,
    /// How many tabs show each.
    views: BTreeMap<Id, usize>,
    /// The same for threads, by channel and first message.
    threads: BTreeMap<(Id, Id), usize>,
    wake: Option<Task<()>>,
    /// What someone looks for. Every tab with the results shows the same ones.
    phrase: SharedString,
    /// How many tabs show the results.
    searches: usize,
    /// Nothing while the index rests.
    ahead: Option<Ahead>,
    /// Those of messages that are open.
    pictures: BTreeMap<Id, Picture>,
    /// Those in full size, and how many tabs show each.
    large: BTreeMap<Id, (usize, Picture)>,
    /// Where each download goes.
    loads: BTreeMap<u64, transfers::Sink>,
    /// What someone saves, or has saved, by its file.
    saving: BTreeMap<Id, Saving>,
    /// Sound and video, and how many tabs have each open.
    plays: BTreeMap<Id, (usize, Play)>,
}

/// How the index of the search is being filled.
#[derive(PartialEq)]
struct Ahead {
    slow: bool,
    /// Those that it was given, each with the time of its last message.
    channels: Vec<(Id, Option<i64>)>,
}

/// Something for the tabs that show a conversation of this account.
pub struct Heard {
    pub number: u64,
    pub say: Say,
}
impl EventEmitter<Heard> for People {}

/// Something about calls may have changed. Read [`People::calls`].
pub struct CallsMoved;
impl EventEmitter<CallsMoved> for People {}

/// Names the account in links, layouts and the column. It says nothing about whose it is.
pub fn id_of(account: &Account) -> Option<SharedString> {
    let owner = Owner::new(account.kept.origin.as_str(), account.kept.user.as_str()).ok()?;
    Some(owner.storage_name().into())
}

/// The first letters of the first two words, or else the first two letters.
fn monogram(name: &str) -> SharedString {
    let words = name.split(|c: char| !c.is_alphanumeric());
    let mut words = words.filter(|word| !word.is_empty());
    let letters: String = match (words.next(), words.next()) {
        (Some(first), Some(second)) => first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .collect(),
        (Some(only), None) => only.chars().take(2).collect(),
        _ => String::new(),
    };
    letters.to_uppercase().into()
}

fn device() -> Device {
    let (platform, model) = if cfg!(target_os = "macos") {
        ("macos", "Mac")
    } else if cfg!(target_os = "windows") {
        ("windows", "Windows computer")
    } else {
        ("linux", "Linux computer")
    };
    // Only this person sees it, in the list of their own devices.
    let name = if cfg!(target_os = "windows") {
        std::env::var("COMPUTERNAME").ok()
    } else {
        std::fs::read_to_string("/etc/hostname").ok()
    };
    let name = name.map(|name| name.trim().chars().take(64).collect::<String>());
    Device {
        name: name.filter(|name| !name.is_empty()).unwrap_or(model.into()),
        platform: platform.into(),
    }
}

/// Names this installation to a server, which knows by it whose seat in a call is this
/// app's. It stays the same between starts, and is new each time if it can't be kept.
fn client(folder: Option<&Path>) -> Id {
    let file = folder.map(|folder| folder.join("installation"));
    let kept = file
        .as_ref()
        .and_then(|file| std::fs::read_to_string(file).ok());
    if let Some(id) = kept.and_then(|text| Id::new(text.trim())) {
        return id;
    }
    // Chance, without another package for it. Nobody has to be unable to guess it.
    let part = || RandomState::new().build_hasher().finish();
    let text = format!("{:016x}{:016x}", part(), part());
    if let Some((folder, file)) = folder.zip(file) {
        let written = std::fs::create_dir_all(folder).and_then(|()| std::fs::write(file, &text));
        if let Err(error) = written {
            record(Level::Warning, "calls", format!("installation: {error}"));
        }
    }
    Id::new(text).expect("letters and digits")
}

impl People {
    /// Nothing is kept without a `folder`.
    pub fn start(folder: Option<PathBuf>, cx: &mut App) -> std::io::Result<Entity<Self>> {
        let (sender, happened) = async_channel::unbounded();
        let device = device();
        let client = client(folder.as_deref());
        let own = folder.clone();
        let copies = match &folder {
            Some(folder) => folder.join("play"),
            None => std::env::temp_dir(),
        };
        let left = copies.clone();
        cx.background_executor()
            .spawn(async move { aulora_player::clear(&left) })
            .detach();
        // Fails only once the app is ending.
        let tell = move |it| drop(sender.try_send(it));
        let setup = Setup {
            agent: format!("Aulora/{VERSION} ({})", device.platform),
            device,
            version: VERSION,
            trust: SystemTrust::new,
            vault: KeyStore::beside(folder.as_deref()),
            folder: folder.map(|folder| folder.join("accounts")),
            // Nobody asks for them without a folder.
            keys: || VaultKeys(KeyStore { is_ours: true }),
        };
        let cover = Own::default();
        let people = Self::with_desk(
            Desk::new(setup, tell)?,
            happened,
            (client, crate::calls::engine(cover.clone()), cover),
            (own.clone(), copies),
            crate::earlier::runs,
            cx,
        );
        if let Some(own) = own {
            let executor = cx.background_executor();
            let opens = executor.spawn(async move {
                let mut past = Past::open(&own, &Places::of_this_person())?;
                if ThemeFile::for_this_run().is_some_and(|theme| theme.is_saved()) {
                    past.chosen(Part::Theme)?;
                }
                Ok::<_, std::io::Error>(past)
            });
            people.update(cx, |_, cx| {
                cx.spawn(async move |this, cx| match opens.await {
                    Ok(past) => {
                        let _ = this.update(cx, |this, cx| this.found_past(past, cx));
                    }
                    Err(error) => {
                        record(Level::Warning, "from 1.x", error.kind().to_string());
                        let _ = this.update(cx, Self::lost_past);
                    }
                })
                .detach();
            });
        }
        Ok(people)
    }

    /// A test plays the network, the key store and the server.
    #[cfg(test)]
    pub fn played(cx: &mut App) -> Entity<Self> {
        Self::played_with(crate::calls::engine(Own::default()), cx)
    }

    /// The same with these devices for calls.
    #[cfg(test)]
    pub fn played_with(hosts: Option<aulora_calls::MakeHosts>, cx: &mut App) -> Entity<Self> {
        let (sender, happened) = async_channel::unbounded();
        let desk = Desk::played(move |it| drop(sender.try_send(it)));
        let places = (None, std::env::temp_dir());
        let calls = (client(None), hosts, Own::default());
        // No test looks for an app on the computer that it runs on.
        Self::with_desk(desk, happened, calls, places, || Some(false), cx)
    }

    /// What would have gone to the network and the key store.
    #[cfg(test)]
    pub fn orders(&self) -> Vec<Do> {
        self.desk.orders()
    }

    /// A server sends these without waiting for anybody.
    #[cfg(test)]
    pub fn bring(&self, events: Vec<aulora_account::Event>) {
        self.desk.bring(events);
    }

    #[cfg(test)]
    pub fn hear_of(&mut self, event: aulora_account::Event, cx: &mut Context<Self>) {
        let step = self.desk.hear_of(event);
        self.follow(step, cx);
        cx.notify();
    }

    fn with_desk(
        desk: Desk<VaultKeys<KeyStore>>,
        happened: async_channel::Receiver<Happened>,
        (client, hosts, cover): (Id, Option<aulora_calls::MakeHosts>, Own),
        (folder, copies): (Option<PathBuf>, PathBuf),
        earlier_runs: fn() -> Option<bool>,
        cx: &mut App,
    ) -> Entity<Self> {
        // Films and sounds of Drive go there too, and what is left is cleared with the others.
        aulora_player::keep_in(copies.clone(), cx);
        let (backs, came) = async_channel::unbounded();
        let (heard, hears) = async_channel::unbounded();
        let unheard = Rc::new(Cell::new(0));
        // One is enough, however often the engine calls.
        let (wake, woken) = async_channel::bounded(1);
        let calls = Calls::new(client, hosts, move || {
            let _ = wake.try_send(());
        });
        let people = cx.new(|_| Self {
            desk,
            names: BTreeMap::new(),
            asked: BTreeMap::new(),
            risks: Arc::default(),
            adding: None,
            lifted: vec![],
            arrived: None,
            said: vec![],
            lapsed: vec![],
            spare: false,
            talking: BTreeMap::new(),
            calls,
            cover,
            folder,
            past: None,
            past_failed: false,
            whose: BTreeMap::new(),
            parted: vec![],
            clears: false,
            cleared: false,
            farewells: vec![],
            earlier_runs,
            moving: BTreeSet::new(),
            copies,
            waiting: BTreeMap::new(),
            backs,
            unheard: unheard.clone(),
            heard,
        });
        aulora_feature::install(features::Behind(people.downgrade()), cx);
        cx.set_global(Everyone(people.downgrade()));
        cx.observe(&people, |_, cx| aulora_feature::touch(cx))
            .detach();
        // GPUI gives this only a moment. The app waits longer before it quits by itself, so
        // this is for what someone wrote since then, and for a system that ends the app.
        people.update(cx, |_, cx| {
            cx.on_app_quit(|this: &mut Self, _| this.saved()).detach();
        });
        // From the tray it still tells about new messages and calls.
        people.update(cx, |people, _| {
            people.desk.act(|accounts, _| {
                accounts.keep_hearing(true);
                vec![]
            });
        });
        let this = people.downgrade();
        cx.spawn(async move |cx| {
            while woken.recv().await.is_ok() {
                let worked = this.update(cx, |this, cx| this.follow_calls(cx, Calls::work));
                if worked.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |_| {
            while hears.recv().await.is_ok() {
                let mut count = 1;
                while hears.try_recv().is_ok() {
                    count += 1;
                }
                // The store tells a feature's task, and that one tells whoever has asked. Both are
                // in line before this.
                for _ in 0..3 {
                    turn().await;
                }
                unheard.set(unheard.get() - count);
            }
        })
        .detach();
        let this = people.downgrade();
        cx.spawn(async move |cx| {
            while let Ok((number, backs, _answer)) = came.recv().await {
                let taken = this.update(cx, |this, cx| {
                    if backs.is_empty() {
                        return this.has_heard_all(number, cx);
                    }
                    this.talk(number, cx, |talks, accounts, now| {
                        talks.back(accounts, backs, now)
                    });
                    cx.notify();
                });
                if taken.is_err() {
                    return;
                }
            }
        })
        .detach();
        let this = people.downgrade();
        cx.spawn(async move |cx| {
            let mut pause = SETTLE;
            loop {
                cx.background_executor().timer(pause).await;
                pause = AGAIN;
                let asks = cx.background_executor().spawn(async { spare::is_spare() });
                let spare = asks.await;
                let looked = this.update(cx, |this, cx| {
                    this.spare = spare;
                    let numbers: Vec<_> = this.talking.keys().copied().collect();
                    for number in numbers {
                        this.look_ahead(number, cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        })
        .detach();
        let this = people.downgrade();
        cx.spawn(async move |cx| {
            while let Ok(happened) = happened.recv().await {
                match this.update(cx, |this, cx| this.handle(happened, cx)) {
                    // One server that never stops must not take the windows of all.
                    Ok(true) => cx.background_executor().timer(TURN).await,
                    Ok(false) => {}
                    Err(_) => return,
                }
            }
        })
        .detach();
        people
    }

    pub fn accounts(&self) -> &Accounts {
        self.desk.accounts()
    }

    /// The account that a server of the shell stands for.
    pub fn account(&self, id: &str) -> Option<&Account> {
        let mut all = self.accounts().all().iter();
        all.find(|account| id_of(account).is_some_and(|own| own == id))
    }

    pub fn me(&self, number: u64) -> Option<&Me> {
        self.names.get(&number)
    }

    /// What the shell's frame shows.
    pub fn profile(&self) -> Profile {
        let server = |account: &Account| {
            let me = self.names.get(&account.number);
            let presence = if account.is_online() {
                Presence::Online
            } else {
                Presence::Offline
            };
            let waiting = self.waiting(account);
            Some(Server {
                id: id_of(account)?,
                name: self.name_of(account).into(),
                monogram: monogram(account.name()),
                for_you: waiting.for_you,
                unread: waiting.activity,
                live: true,
                member: account.lists.standing() != Standing::Outside,
                account: Some(profile::Account {
                    name: me
                        .map_or(account.host(), |me| me.name.as_str())
                        .to_owned()
                        .into(),
                    presence,
                }),
            })
        };
        let mut profile = Profile::nobody();
        profile.servers = self.accounts().all().iter().filter_map(server).collect();
        profile
    }

    /// What to call the workspace of this account. Two people can be signed in to one server, and two
    /// servers can have the same name. Then this says which one it is.
    pub fn name_of(&self, account: &Account) -> String {
        let name = account.name();
        let others = self.accounts().all().iter();
        let others = others.filter(|it| it.number != account.number && it.name() == name);
        let (here, elsewhere): (Vec<_>, Vec<_>) =
            others.partition(|it| it.kept.origin == account.kept.origin);
        let mut more = vec![];
        if !here.is_empty() {
            // Until the server has said it, there is only the ID.
            let called = |it: &Account| self.names.get(&it.number).map(|me| me.name.clone());
            let own = called(account);
            let is_clear = own.is_some() && here.iter().all(|it| called(it) != own);
            more.extend(own);
            if !is_clear {
                more.push(account.kept.user.to_string());
            }
        }
        if !elsewhere.is_empty() {
            more.push(account.host().to_owned());
        }
        if more.is_empty() {
            return name.to_owned();
        }
        format!("{name} ({})", more.join(", "))
    }

    /// What waits for the person in this account. The same numbers wherever they are shown.
    pub fn waiting(&self, account: &Account) -> Total {
        let waiting = self.waiting.get(&account.number).copied();
        waiting.unwrap_or_else(|| account.waiting())
    }

    /// What waits for the person in this account, from now on instead of what its lists say:
    /// with their levels and mutes, and also what isn't a message.
    pub fn set_waiting(&mut self, number: u64, total: Total, cx: &mut Context<Self>) {
        let is_here = self.accounts().account(number).is_some();
        if is_here && self.waiting.insert(number, total) != Some(total) {
            cx.notify();
        }
    }

    /// True if so much came at once that the windows need their turn first.
    fn handle(&mut self, happened: Happened, cx: &mut Context<Self>) -> bool {
        let step = self.desk.handle(happened);
        let more = step.more;
        self.follow(step, cx);
        cx.notify();
        more
    }

    /// Lets the accounts decide something, and follows what comes of it.
    pub fn run(
        &mut self,
        decide: impl FnOnce(&mut Accounts, Now) -> Vec<Do>,
        cx: &mut Context<Self>,
    ) {
        let step = self.desk.act(decide);
        self.follow(step, cx);
        cx.notify();
    }

    /// The same for a feature. Its models look at everything that is told, and mostly there is
    /// nothing to do. Then nobody hears of it: a model that follows the accounts and decides
    /// something each time would go on for ever, and every window would be drawn again.
    pub fn decide(
        &mut self,
        decide: impl FnOnce(&mut Accounts, Now) -> Vec<Do>,
        cx: &mut Context<Self>,
    ) {
        let mut does = false;
        let step = self.desk.act(|accounts, now| {
            let dos = decide(accounts, now);
            does = !dos.is_empty();
            dos
        });
        does |= !step.told.is_empty();
        self.follow(step, cx);
        if does {
            cx.notify();
        }
    }

    pub fn act(&mut self, act: Act<'_>, cx: &mut Context<Self>) {
        self.run(|accounts, now| accounts.act(act, now), cx);
    }

    /// Lets the conversations of an account do something, and does what comes of it.
    fn talk(
        &mut self,
        number: u64,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Talks, &mut Accounts, Now) -> aulora_conversation::Step,
    ) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let (did, dos) = self.desk.ask(|accounts, now| {
            let mut step = call(&mut talking.talks, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            (step, dos)
        });
        // This app copies nothing, so it has nothing to delete for `frees`.
        let aulora_conversation::Step {
            jobs,
            says,
            wake,
            reads,
            parts,
            ..
        } = did;
        // A view tells what it shows after each frame. Most often that changes nothing, and
        // then nothing may draw again.
        if !jobs.is_empty() || !says.is_empty() {
            cx.notify();
        }
        if !jobs.is_empty() {
            talking.jobs += 1;
            let (drawer, backs) = (talking.drawer.clone(), self.backs.clone());
            let risks = self.risks.clone();
            let answer = Answer::to(&self.unheard, &self.heard);
            self.desk.store(
                number,
                move |store| {
                    // If one job broke off, the others are still good.
                    let mut drawer = drawer.lock().unwrap_or_else(PoisonError::into_inner);
                    let jobs = jobs.into_iter();
                    let came = jobs.flat_map(|job| drawer.run(store, job));
                    let came = came.collect::<Vec<_>>();
                    note_risks(&risks, number, store);
                    came
                },
                move |came| {
                    if !came.is_empty() {
                        let _ = backs.try_send((number, came, answer));
                    }
                },
            );
        }
        talking.wake = wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let pause = Duration::from_millis(after);
                cx.background_executor().timer(pause).await;
                let _ = this.update(cx, |this, cx| {
                    this.talk(number, cx, Talks::tick);
                    cx.notify();
                });
            })
        });
        for say in says {
            if let Say::Written { id, result } = say {
                aulora_feature::written(id, result, cx);
            } else {
                cx.emit(Heard { number, say });
            }
        }
        self.read_files(number, reads, cx);
        self.take_parts(number, parts, cx);
        self.follow(dos, cx);
    }

    /// The session of this account is over, and nobody may see its conversations any more. But they go
    /// only once the store has said what came of everything that it was given: words that it refuses
    /// are nowhere else, and that can take as long as a disk does.
    fn let_go(&mut self, number: u64) {
        let server = self.accounts().account(number).and_then(id_of);
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let jobs = talking.jobs;
        let parting = talking.parting.get_or_insert(Parting {
            server,
            jobs,
            rounds: 0,
        });
        parting.jobs = jobs;
        parting.rounds += 1;
        let answer = Answer::to(&self.unheard, &self.heard);
        let last = Last(Some((number, answer)), self.backs.clone());
        self.desk.store(number, |_| (), move |()| drop(last));
    }

    /// Nothing comes any more of what the store was given before [`Self::let_go`]. An answer can have
    /// led to more, such as a message that goes back to its draft.
    fn has_heard_all(&mut self, number: u64, cx: &mut Context<Self>) {
        const ROUNDS: u32 = 10;
        let Some(talking) = self.talking.get(&number) else {
            return;
        };
        let Some(parting) = &talking.parting else {
            return;
        };
        if talking.jobs != parting.jobs && parting.rounds < ROUNDS {
            return self.let_go(number);
        }
        // They can have signed in again meanwhile.
        let account = parting.server.as_ref().and_then(|id| self.account(id));
        let account = account.map_or(number, |account| account.number);
        let words = talking.talks.unwritten_words();
        self.talking.remove(&number);
        aulora_feature::rescue(account, words, cx);
        cx.notify();
    }

    /// Everyone who is signed in can talk.
    fn begin_talking(&mut self, cx: &mut Context<Self>) {
        let all = self.accounts().all().iter();
        let all = all.filter(|it| it.lapse().is_none());
        let all: Vec<_> = all.map(|it| (it.number, it.kept.user.clone())).collect();
        self.talking.retain(|number, talking| {
            talking.parting.is_some() || all.iter().any(|(here, _)| here == number)
        });
        for (number, me) in all {
            if self.talking.contains_key(&number) {
                continue;
            }
            let (talks, first) = Talks::new(number, me);
            let talking = Talking {
                talks,
                jobs: 0,
                parting: None,
                drawer: Arc::default(),
                views: BTreeMap::new(),
                threads: BTreeMap::new(),
                wake: None,
                phrase: SharedString::default(),
                searches: 0,
                ahead: None,
                pictures: BTreeMap::new(),
                large: BTreeMap::new(),
                loads: BTreeMap::new(),
                saving: BTreeMap::new(),
                plays: BTreeMap::new(),
            };
            self.talking.insert(number, talking);
            self.talk(number, cx, |_, _, _| first);
        }
        self.follow_calls(cx, Calls::follow_accounts);
    }

    pub fn calls(&self) -> &Calls {
        &self.calls
    }

    /// The picture behind the person in calls. All copies are the same one.
    pub fn cover(&self) -> Own {
        self.cover.clone()
    }

    /// For what changes only the calls themselves, such as their settings.
    pub fn calls_mut(&mut self) -> &mut Calls {
        &mut self.calls
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Joins a call, and leaves one with another account first. Ask before that.
    pub fn switch_call(&mut self, number: u64, target: JoinTarget) -> Result<(), Unsent> {
        self.calls.switch(number, target, self.desk.accounts())
    }

    /// Lets the calls do something, and does what comes of it.
    pub fn follow_calls(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Calls, &mut Accounts, Now) -> Vec<Do>,
    ) {
        let calls = &mut self.calls;
        let step = self.desk.act(|accounts, now| call(calls, accounts, now));
        self.follow(step, cx);
        cx.emit(CallsMoved);
    }

    /// What someone does about calls with this account. What comes of it is in
    /// [`Self::calls`] soon.
    pub fn call(&mut self, number: u64, command: Command) -> Result<(), Unsent> {
        self.calls.send(number, command, self.desk.accounts())
    }

    pub fn conversation(&self, number: u64, channel: &Id) -> Option<&Conversation> {
        self.talking.get(&number)?.talks.get(channel)
    }

    /// Stands for the messages and changes of an account that the server doesn't have, and for
    /// what is written in open conversations. Nothing if there is none.
    pub fn unsent_mark(&self, number: u64) -> Option<u64> {
        let talks = &self.talking.get(&number)?.talks;
        let (unsent, posted) = (talks.unsent(), talks.posted());
        let mut mark = DefaultHasher::new();
        let ids = unsent.iter().map(|one| &one.id);
        for id in ids.chain(posted.iter().map(|one| &one.id)) {
            id.hash(&mut mark);
        }
        let mut writes = false;
        for text in talks.written() {
            text.hash(&mut mark);
            writes = true;
        }
        (writes || !unsent.is_empty() || !posted.is_empty()).then(|| mark.finish())
    }

    /// What goes with the app, without any sign-out. Usually nothing: the disk has it, and it is
    /// there again after the start. The store says it, whoever wrote it, and whether or not it is on
    /// screen anywhere.
    pub fn risks(&self, number: u64) -> Vec<Risk> {
        let all = self.risks.lock().unwrap_or_else(PoisonError::into_inner);
        let own = all.get(&number).into_iter().flat_map(|(risks, _)| risks);
        // In a test every store is in memory. See `Self::forgets`.
        let is_lasting = self.desk.is_lasting(number);
        let own = own.filter(|risk| risk.why == Why::Refused || !is_lasting);
        own.cloned().collect()
    }

    /// What was written in this account since the start and its store has. Whoever has agreed to lose
    /// an account's words hasn't agreed to any that weren't in here then.
    pub fn typed(&self, number: u64) -> BTreeSet<u64> {
        let all = self.risks.lock().unwrap_or_else(PoisonError::into_inner);
        let own = all.get(&number);
        own.map(|(_, typed)| typed.clone()).unwrap_or_default()
    }

    /// Tries once more what the stores couldn't take or read before, such as before the app ends.
    pub fn write_again(&mut self, cx: &mut Context<Self>) {
        for number in self.talking.keys().copied().collect::<Vec<_>>() {
            self.talk(number, cx, |talks, _, now| talks.write_again(now));
        }
    }

    /// See [`Desk::forgets`].
    #[cfg(test)]
    pub fn forgets(&mut self, number: u64) {
        self.desk.forgets(number);
    }

    /// What the store has of that, also in conversations and notes that nobody has open. The
    /// answer comes from the store's thread, and none comes without a store.
    pub fn unsaved(&self, number: u64) -> async_channel::Receiver<Unsaved> {
        let (sender, answer) = async_channel::bounded(1);
        if let Some(account) = self.accounts().account(number) {
            // Only the server names the channels, and one of those that are missing can have some.
            let whole = account.lists.has_all_channels();
            let me = account.kept.user.clone();
            let channels = account.lists.channels().map(|channel| channel.id.clone());
            let channels: Vec<Id> = channels.collect();
            let look = move |store: &mut Store| {
                let own = format!("user:{me}");
                let messages = aulora_conversation::has_unsent_words(store, &own, &channels);
                Unsaved {
                    messages: messages.ok().filter(|has| *has || whole),
                    places: unsaved::kept(store, &me),
                    typed: Some(unsaved::typed(store)),
                }
            };
            self.desk.store(number, look, move |found| {
                let _ = sender.try_send(found);
            });
        }
        answer
    }

    /// Which of these words the store has where they belong, once it is done with all that it was given
    /// before. Two that are the same count twice. No answer comes without a store.
    pub fn stored(
        &self,
        number: u64,
        words: Vec<unsaved::Unkept>,
    ) -> async_channel::Receiver<Vec<String>> {
        let (sender, answer) = async_channel::bounded(1);
        let look = move |store: &mut Store| {
            let has = words.into_iter().filter(|own| unsaved::holds(store, own));
            has.map(|own| own.text).collect::<Vec<_>>()
        };
        self.desk.store(number, look, move |found| {
            let _ = sender.try_send(found);
        });
        answer
    }

    /// Puts text below what is written in a slot, also of a conversation that no tab shows.
    pub fn add_text(
        &mut self,
        number: u64,
        channel: &Id,
        slot: Slot,
        text: String,
        cx: &mut Context<Self>,
    ) {
        self.open(number, channel, cx);
        self.with(number, channel, cx, |talk, now| {
            talk.add_text(slot, text, now)
        });
        self.close(number, channel, cx);
    }

    // What 1.x has left.

    pub fn found_past(&mut self, past: Past, cx: &mut Context<Self>) {
        self.past = Some(past);
        for (user, address) in std::mem::take(&mut self.parted) {
            self.leave_past(&user, &address);
        }
        self.meet_past(cx);
        cx.notify();
    }

    /// Nothing that 1.x has left can be read, so nothing of it can go either.
    fn lost_past(&mut self, cx: &mut Context<Self>) {
        self.past_failed = true;
        if !std::mem::take(&mut self.parted).is_empty() {
            self.say_of_past(Some(PAST_LOST), cx);
        }
    }

    fn leave_past(&mut self, user: &Id, address: &str) {
        let left = self.past.as_mut().map(|past| past.leave(user, address));
        if let Some(Err(error)) = left {
            record(Level::Warning, "from 1.x", error.kind().to_string());
        }
    }

    /// An account is gone from here. If somebody deleted it, what 1.x has of it goes too.
    /// Signing out and a session that ends change nothing of that, because people come back.
    fn part_with_past(&mut self, number: u64, name: &str, why: Gone, cx: &mut Context<Self>) {
        let Some((user, address)) = self.whose.remove(&number) else {
            return;
        };
        match why {
            Gone::SignedOut | Gone::ByServer => return,
            Gone::Deleted | Gone::PerhapsDeleted => {}
        }
        self.farewells.extend(why.farewell(name));
        if self.past.is_some() {
            self.leave_past(&user, &address);
            self.clear_past(cx);
        } else if self.past_failed {
            self.say_of_past(Some(PAST_LOST), cx);
        } else {
            self.parted.push((user, address));
        }
    }

    /// Removes what 1.x has of deleted accounts, one time after the other. Its store can be
    /// large, so this is away from the interface.
    fn clear_past(&mut self, cx: &mut Context<Self>) {
        if self.clears {
            // Whatever is new is looked for right after that.
            return;
        }
        let Some(leftovers) = self.past.as_ref().and_then(Past::leftovers) else {
            return self.say_of_past(None, cx);
        };
        self.clears = true;
        let runs = self.earlier_runs;
        let removes = cx.background_executor().spawn(async move {
            let (how, words) = match runs() {
                Some(runs) => {
                    let how = leftovers.remove(runs);
                    (how, leftovers.words(how))
                }
                None => (Removal::Later, leftovers.where_they_are()),
            };
            (leftovers, how, words)
        });
        cx.spawn(async move |this, cx| {
            let (leftovers, how, words) = removes.await;
            let _ = this.update(cx, |this, cx| {
                this.clears = false;
                let Some(past) = &mut this.past else { return };
                if let Err(error) = past.removed(&leftovers, how) {
                    record(Level::Warning, "from 1.x", error.kind().to_string());
                }
                if past.leftovers().is_some_and(|now| now != leftovers) {
                    // Somebody has deleted another account meanwhile.
                    return this.clear_past(cx);
                }
                this.say_of_past(words.as_deref(), cx);
            });
        })
        .detach();
    }

    /// What is still there after somebody has deleted an account. Later tries say nothing.
    fn say_of_past(&mut self, words: Option<&str>, cx: &mut Context<Self>) {
        let farewells = std::mem::take(&mut self.farewells);
        let (Some(words), Some(last)) = (words, farewells.last()) else {
            return;
        };
        if self.accounts().all().is_empty() {
            // The page has room for one thing, and this one belongs to it.
            self.say(&format!("{last} {words}"), cx);
        } else {
            self.say(words, cx);
        }
    }

    /// This part is saved in 2.0, or somebody has a choice of 2.0 already. Until then
    /// [`Self::past`] offers it again after each start, so save it first.
    pub fn past_chosen(&mut self, part: Part) {
        let chosen = self.past.as_mut().map(|past| past.chosen(part));
        if let Some(Err(error)) = chosen {
            record(Level::Warning, "from 1.x", error.kind().to_string());
        }
    }

    /// How 1.x looked, if nobody has chosen anything here yet.
    pub fn take_past_theme(&mut self) -> Option<aulora_tokens::Theme> {
        let theme = self.past.as_ref()?.theme()?;
        // Before it is saved. Whoever loses that sees it at once, and has it back in a moment.
        self.past_chosen(Part::Theme);
        Some(match theme {
            aulora_from_1x::Theme::System => aulora_tokens::Theme::System,
            aulora_from_1x::Theme::Dark => aulora_tokens::Theme::Dark,
            aulora_from_1x::Theme::Light => aulora_tokens::Theme::Light,
        })
    }

    /// Nothing before it is read, and nothing for good if that fails.
    pub fn past(&self) -> Option<&Past> {
        self.past.as_ref()
    }

    /// Whoever is signed in somewhere needs no way there, and their account isn't deleted.
    fn meet_past(&mut self, cx: &mut Context<Self>) {
        for account in self.desk.accounts().all() {
            let kept = &account.kept;
            let person = (kept.user.clone(), kept.origin.as_str().to_owned());
            self.whose.insert(account.number, person);
        }
        let Some(past) = &mut self.past else { return };
        for account in self.desk.accounts().all() {
            // Both, since the second one counts also if the first can't be written down.
            let arrived = past.arrived(account.kept.origin.as_str()).map(drop);
            for met in [arrived, past.returned(&account.kept.user)] {
                if let Err(error) = met {
                    record(Level::Warning, "from 1.x", error.kind().to_string());
                }
            }
        }
        // Only now is it known who still has an account.
        if self.desk.accounts().is_ready() && !std::mem::replace(&mut self.cleared, true) {
            self.clear_past(cx);
        }
    }

    /// Ends once the disk has everything that was written until now, such as drafts and unsent
    /// messages, and whoever signs out is gone: each store has a thread of its own, which can be
    /// behind. Wait for it before something replaces the app. After it,
    /// [`Self::risks`] says what the disk still doesn't have.
    pub fn saved(&self) -> impl Future<Output = ()> + use<> {
        let (sender, waits) = async_channel::unbounded::<()>();
        self.desk.finish(sender);
        async move {
            // Nobody sends anything. It fails once all of them are done.
            let _ = waits.recv().await;
        }
    }

    /// Whether everybody has heard what the stores answered. Until then a model can hold words back
    /// that belong to what it has just asked for.
    pub fn is_answered(&self) -> bool {
        self.unheard.get() == 0
    }

    /// Whether the disk has everything that was written until now. **It keeps the interface waiting
    /// for that**, but not for longer than this, so it is only for a system that ends the app.
    pub fn is_saved(&self, within: Duration) -> bool {
        if self.is_leaving() {
            // That can take as long as a server does.
            return false;
        }
        let (sender, waits) = mpsc::channel::<()>();
        self.desk.finish(sender);
        // Nobody sends anything. It ends once all of them are done.
        waits.recv_timeout(within) == Err(mpsc::RecvTimeoutError::Disconnected)
    }

    /// Whether somebody is still being signed out: their data goes, and the server hears of it.
    pub fn is_leaving(&self) -> bool {
        self.desk.is_leaving()
    }

    /// What is unsent and belongs to this account, and then what has no owner. Without an
    /// account, all of it.
    pub fn past_work(&self, number: Option<u64>) -> Vec<Work> {
        let Some(past) = &self.past else {
            return vec![];
        };
        let Some(number) = number else {
            return past.work().cloned().collect();
        };
        let account = self.accounts().account(number);
        let Some(account) = account else {
            return vec![];
        };
        let own = past.work_of(&account.kept.user);
        let all = own.chain(past.unowned());
        all.filter(|work| !self.moving.contains(&work.key))
            .cloned()
            .collect()
    }

    /// Puts a message of 1.x below what is written in a conversation. It leaves the list only
    /// once this computer's store has the text: if the app ends before that, it is still there.
    pub fn move_past(
        &mut self,
        number: u64,
        channel: &Id,
        slot: Slot,
        work: Work,
        cx: &mut Context<Self>,
    ) {
        /// How often to look, and how long in between. A draft is written soon after it changes.
        const TRIES: usize = 20;
        const PAUSE: Duration = Duration::from_millis(250);
        if !self.moving.insert(work.key.clone()) {
            // The second of two quick clicks.
            return;
        }
        self.add_text(number, channel, slot.clone(), work.text.clone(), cx);
        let channel = channel.clone();
        cx.spawn(async move |this, cx| {
            let mut is_there = false;
            for _ in 0..TRIES {
                let (sender, answer) = async_channel::bounded(1);
                let (channel, slot) = (channel.clone(), slot.clone());
                let text = work.text.clone();
                let look = move |store: &mut Store| {
                    let draft = Shelf::default().draft(store, &channel, &slot);
                    // If nobody can tell, it isn't there yet, and stays in the list.
                    draft.is_ok_and(|draft| draft.contains(&text))
                };
                let asks = this.update(cx, |this, _| {
                    this.desk.store(number, look, move |found| {
                        let _ = sender.try_send(found);
                    });
                });
                // Without a store nobody answers.
                is_there = asks.is_ok() && answer.recv().await.unwrap_or(false);
                if is_there {
                    break;
                }
                cx.background_executor().timer(PAUSE).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.moving.remove(&work.key);
                if is_there {
                    this.past_done(&work.key, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn past_done(&mut self, key: &str, cx: &mut Context<Self>) {
        let done = self.past.as_mut().map(|past| past.done(key));
        if let Some(Err(error)) = done {
            record(Level::Warning, "from 1.x", error.kind().to_string());
        }
        cx.notify();
    }

    pub fn open(&mut self, number: u64, channel: &Id, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let views = talking.views.entry(channel.clone()).or_default();
        *views += 1;
        if *views == 1 {
            self.talk(number, cx, |talks, accounts, now| {
                talks.open(accounts, channel, now)
            });
        }
    }

    pub fn close(&mut self, number: u64, channel: &Id, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let Some(views) = talking.views.get_mut(channel) else {
            return;
        };
        *views -= 1;
        if *views == 0 {
            talking.views.remove(channel);
            let files = talking.shown_files(channel);
            self.forget_pictures(number, &files, cx);
            self.talk(number, cx, |talks, accounts, now| {
                talks.close(accounts, channel, now)
            });
        }
    }

    /// A tab shows this thread of an open conversation.
    pub fn open_thread(&mut self, number: u64, channel: &Id, root: &Id, cx: &mut Context<Self>) {
        if let Some(talking) = self.talking.get_mut(&number) {
            let key = (channel.clone(), root.clone());
            *talking.threads.entry(key).or_default() += 1;
            // It also loads one again that another tab has open, which costs one question.
            self.with(number, channel, cx, |talk, now| {
                talk.open_thread(root.clone(), now)
            });
        }
    }

    pub fn close_thread(&mut self, number: u64, channel: &Id, root: &Id, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let key = (channel.clone(), root.clone());
        let Some(tabs) = talking.threads.get_mut(&key) else {
            return;
        };
        *tabs -= 1;
        if *tabs == 0 {
            talking.threads.remove(&key);
            self.with(number, channel, cx, |talk, now| {
                talk.close_thread(root);
                // An empty answer would also stop what is timed.
                talk.tick(now)
            });
        }
    }

    /// Lets a tab use its conversation.
    pub fn with(
        &mut self,
        number: u64,
        channel: &Id,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Conversation, Clock) -> Out,
    ) {
        self.talk(number, cx, |talks, accounts, now| {
            talks.with(accounts, channel, now, call)
        });
    }

    /// Sends what is written in a slot, and a reply `also` to the channel if someone wants
    /// that. `names` are whom and what it can name.
    pub fn send(
        &mut self,
        number: u64,
        channel: &Id,
        slot: &Slot,
        also: bool,
        names: &Names,
        cx: &mut Context<Self>,
    ) -> Result<(), Unsendable> {
        let id = self.accounts().new_id().ok_or(Unsendable::Empty)?;
        let copy = also.then(|| self.accounts().new_id()).flatten();
        let mut sent = Ok(());
        self.with(number, channel, cx, |conversation, now| match conversation
            .send(slot, id, copy, names, now)
        {
            Ok(out) => out,
            Err(why) => {
                sent = Err(why);
                conversation.tick(now)
            }
        });
        sent
    }

    /// Tries a message again that the server refused.
    pub fn retry(&mut self, number: u64, failed: Id, cx: &mut Context<Self>) {
        if let Some(id) = self.accounts().new_id() {
            self.talk(number, cx, |talks, accounts, now| {
                talks.retry(accounts, failed, id, now)
            });
        }
    }

    /// Gives up a message that the server refused.
    pub fn discard(&mut self, number: u64, failed: Id, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, accounts, now| {
            talks.discard(accounts, failed, now)
        });
    }

    /// Fills the index of the search. While someone searches that is quick, whatever it costs.
    /// Otherwise it is slow, and only if this computer has data and battery to spare.
    fn look_ahead(&mut self, number: u64, cx: &mut Context<Self>) {
        let account = self.accounts().account(number);
        let online = account.filter(|account| account.is_online());
        let channels = online.map(Account::readable).unwrap_or_default();
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let slow = talking.searches == 0 || talking.phrase.is_empty();
        if channels.is_empty() || slow && !self.spare {
            if talking.ahead.take().is_some() {
                self.talk(number, cx, |talks, accounts, now| talks.rest(accounts, now));
            }
            return;
        }
        let next = Some(Ahead {
            slow,
            channels: channels.clone(),
        });
        if talking.ahead != next {
            talking.ahead = next;
            self.talk(number, cx, |talks, accounts, now| {
                talks.read_ahead(accounts, channels, slow, now)
            });
        }
    }

    /// A tab shows what came of the search. Call [`Self::close_search`] when it is gone.
    pub fn open_search(&mut self, number: u64, cx: &mut Context<Self>) {
        if let Some(talking) = self.talking.get_mut(&number) {
            talking.searches += 1;
            self.look_ahead(number, cx);
        }
    }

    /// What was found stays, for whoever comes back from a result.
    pub fn close_search(&mut self, number: u64, cx: &mut Context<Self>) {
        if let Some(talking) = self.talking.get_mut(&number) {
            talking.searches = talking.searches.saturating_sub(1);
            self.look_ahead(number, cx);
        }
    }

    /// Looks for messages with all of these words, in everything that this person may read.
    pub fn look_for(&mut self, number: u64, words: &str, cx: &mut Context<Self>) {
        let account = self.accounts().account(number);
        let channels = account.map(Account::readable).unwrap_or_default();
        let channels = channels.into_iter().map(|(id, _)| id).collect();
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        talking.phrase = words.trim().to_owned().into();
        self.talk(number, cx, |talks, _, now| {
            talks.look_for(words, channels, now)
        });
        self.look_ahead(number, cx);
    }

    pub fn more_results(&mut self, number: u64, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, _, now| talks.more_results(now));
    }

    /// What someone looks for in this account, and what came of it.
    pub fn found(&self, number: u64) -> Option<(&SharedString, &Search)> {
        let talking = self.talking.get(&number)?;
        Some((&talking.phrase, talking.talks.search()))
    }

    /// How many conversations the search knows in full, and how many there are.
    pub fn searched(&self, number: u64) -> (usize, usize) {
        let talking = self.talking.get(&number);
        talking.map_or((0, 0), |talking| talking.talks.searched())
    }

    /// The emojis that someone used last, and their skin tone.
    pub fn recent(&self, number: u64) -> Option<&Recent> {
        Some(self.talking.get(&number)?.talks.recent())
    }

    /// Someone has chosen this emoji. `name` is what a screen reader says for it.
    pub fn used(&mut self, number: u64, emoji: &str, name: &str, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, _, now| talks.used(emoji, name, now));
    }

    pub fn set_tone(&mut self, number: u64, tone: Option<Tone>, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, _, now| talks.set_tone(tone, now));
    }

    /// Finds out what these people are called.
    pub fn meet(&mut self, number: u64, people: Vec<Id>, cx: &mut Context<Self>) {
        self.run(|accounts, _| accounts.ask_names(number, people), cx);
    }

    fn follow(&mut self, step: Step, cx: &mut Context<Self>) {
        let all: Rc<[Told]> = step.told.into();
        aulora_feature::tell(all.clone(), cx);
        for told in all.iter() {
            if let Told::News { number, .. }
            | Told::Answer { number, .. }
            | Told::Fetched { number, .. } = told
            {
                self.talk(*number, cx, |talks, accounts, now| {
                    talks.told(accounts, told, now)
                });
            }
            if concerns(told) {
                self.follow_calls(cx, |calls, accounts, now| calls.told(told, accounts, now));
            }
            self.take(told, cx);
        }
        for trouble in step.trouble {
            match trouble {
                // It names no account and no file.
                Trouble::Unopened { error, .. } => {
                    record(Level::Error, "storage", format!("open: {error}"));
                    self.say(UNOPENED, cx);
                }
                Trouble::Uncleared => self.say(CLEAR_FAILED, cx),
            }
        }
        if let Some(page) = step.browse {
            // It was checked where it came from. This is the last gate.
            if !open_external(&page, cx) {
                self.say(NOT_A_PAGE, cx);
            }
        }
    }

    fn take(&mut self, told: &Told, cx: &mut Context<Self>) {
        match told {
            Told::Ready { lost } => {
                self.begin_talking(cx);
                self.meet_past(cx);
                if self.accounts().all().is_empty() && self.accounts().enter().is_none() {
                    self.begin(cx);
                }
                if *lost {
                    self.say(LOST, cx);
                }
            }
            Told::SignedIn { number, removed } => {
                self.begin_talking(cx);
                let account = self.accounts().account(*number);
                let id = account.and_then(id_of);
                self.arrived = self.adding.take().zip(id);
                self.lifted.clear();
                self.meet_past(cx);
                if let Some(removed) = removed.as_ref().and_then(explain) {
                    self.say(&removed, cx);
                }
            }
            Told::Left { number, name, why } => {
                self.names.remove(number);
                self.waiting.remove(number);
                self.talking.remove(number);
                self.follow_calls(cx, Calls::follow_accounts);
                self.forget_plays(cx);
                if self.accounts().all().is_empty() && self.accounts().enter().is_none() {
                    self.begin(cx);
                }
                let ended = (*why == Gone::ByServer)
                    .then(|| format!("You were signed out of {name}. Sign in again to go on."));
                if let Some(words) = why.farewell(name).or(ended) {
                    self.say(&words, cx);
                }
                self.part_with_past(*number, name, *why, cx);
            }
            // Its drafts stay for the next sign-in, and it answers nothing until then.
            Told::Lapsed { number, name, why } => {
                self.waiting.remove(number);
                let talking = self.talking.get(number);
                let is_new = talking.is_some_and(|talking| talking.parting.is_none());
                if is_new {
                    self.let_go(*number);
                }
                self.follow_calls(cx, Calls::follow_accounts);
                self.forget_plays(cx);
                // It can come again with a better reason, which stands on the page.
                let id = self.accounts().account(*number).and_then(id_of);
                if let Some(id) = id.filter(|_| is_new) {
                    let words = format!("{name}: {}", why.message());
                    self.lapsed.push((id, words));
                }
            }
            // The server takes the account, so it can also say who that is.
            Told::News {
                number,
                news: News::Welcome { .. },
            } => {
                let number = *number;
                let asks = |accounts: &mut Accounts, _| match accounts.ask(number, &GetMe {}) {
                    Some((ticket, out)) => (Some(ticket), out),
                    None => (None, vec![]),
                };
                // The index stops with the connection.
                if let Some(talking) = self.talking.get_mut(&number) {
                    talking.ahead = None;
                }
                let (ticket, step) = self.desk.ask(asks);
                self.asked.extend(ticket.map(|ticket| (ticket, number)));
                self.follow(step, cx);
            }
            Told::Answer { ticket, answer, .. } => {
                // It is asked again with the next connection.
                if let Some(number) = self.asked.remove(ticket)
                    && let Ok(answer) = answer
                    && let Some(me) = read::<GetMe>(answer)
                    && self.accounts().account(number).is_some()
                {
                    self.names.insert(number, me);
                }
            }
            Told::Unsaved => self.say(UNSAVED, cx),
            Told::Untold => self.say(UNTOLD, cx),
            Told::Undeleted { noted: true } => self.say(UNDELETED, cx),
            Told::Undeleted { noted: false } => self.say(UNSETTLED, cx),
            // Features hear of these themselves.
            Told::News { .. }
            | Told::Fetched { .. }
            | Told::Returned { .. }
            | Told::Version { .. } => {}
        }
    }

    /// On the page for signing in if that is open, and otherwise in a notice.
    pub fn say(&mut self, text: &str, cx: &mut Context<Self>) {
        let alone = self.accounts().all().is_empty();
        if !alone || !self.say_there(text) {
            self.said.push(text.to_owned());
        }
        cx.notify();
    }

    fn say_there(&mut self, text: &str) -> bool {
        let mut there = false;
        // It sends nothing.
        self.desk.act(|accounts, _| {
            there = accounts.say(text);
            vec![]
        });
        there
    }

    /// What to say in a notice, once. Nothing about the account of the server that is `shown`: its
    /// own page is there already.
    pub fn take_said(&mut self, shown: Option<&SharedString>) -> Vec<String> {
        let mut said = std::mem::take(&mut self.said);
        let lapsed = std::mem::take(&mut self.lapsed).into_iter();
        let elsewhere = lapsed.filter(|(server, _)| Some(server) != shown);
        said.extend(elsewhere.map(|(_, words)| words));
        said
    }

    /// The window that has to show this server now, because someone signed in there.
    pub fn take_arrived(&mut self) -> Option<(WindowId, SharedString)> {
        self.arrived.take()
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        self.run(|accounts, _| accounts.begin(), cx);
    }

    /// Someone wants to add a server, in this window.
    pub fn add(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.lifted.retain(|lifted| *lifted != window);
        if !self.accounts().all().is_empty() {
            // One at a time, so the latest window takes it over.
            self.adding = Some(window);
            self.begin(cx);
        } else if self.accounts().enter().is_none() && self.accounts().is_ready() {
            self.begin(cx);
        }
        cx.notify();
    }

    /// Someone signs in again to an account whose session is over, in this window.
    pub fn sign_in_again(&mut self, window: WindowId, number: u64, cx: &mut Context<Self>) {
        self.lifted.retain(|lifted| *lifted != window);
        self.adding = Some(window);
        self.run(|accounts, now| accounts.begin_again(number, now), cx);
        cx.notify();
    }

    /// One step back. From the first one, back to the servers that are there.
    pub fn back(&mut self, cx: &mut Context<Self>) {
        let mut went = false;
        self.run(
            |accounts, _| {
                let out = accounts.back();
                went = out.is_some();
                out.unwrap_or_default()
            },
            cx,
        );
        if !went && !self.accounts().all().is_empty() {
            self.adding = None;
            self.run(|accounts, _| accounts.cancel(), cx);
        }
    }

    /// Whether there is anything behind the first step.
    pub fn has_others(&self) -> bool {
        !self.accounts().all().is_empty()
    }

    /// Shows this window without anyone signed in.
    pub fn lift(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.lifted.push(window);
        cx.notify();
    }

    /// Whether this window shows the page for signing in.
    pub fn covers(&self, window: WindowId) -> bool {
        self.adding == Some(window) || !self.has_others() && !self.lifted.contains(&window)
    }

    /// The system opened this address, so it can be anything.
    pub fn returned(&mut self, address: &str, cx: &mut Context<Self>) {
        self.run(|accounts, now| accounts.returned(address, now), cx);
    }

    /// Whether any window is there.
    pub fn shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.run(|accounts, now| accounts.shown(shown, now), cx);
    }

    /// Someone came back to the app, perhaps with another network.
    pub fn nudge(&mut self, cx: &mut Context<Self>) {
        self.run(|accounts, now| accounts.network(true, now), cx);
    }

    /// Joins the workspace, with an invite or without one.
    pub fn join(&mut self, number: u64, invite: Option<&str>, cx: &mut Context<Self>) {
        self.run(|accounts, now| accounts.join(number, invite, now), cx);
    }

    /// Somebody has agreed to sign out, or to delete the account. While the app looks what would be lost,
    /// nothing leaves and nobody can write there. Then either [`Self::sign_out`] or
    /// [`Self::release`].
    pub fn hold(&mut self, number: u64, cx: &mut Context<Self>) {
        self.desk.hold(number);
        cx.notify();
    }

    pub fn is_held(&self, number: u64) -> bool {
        self.desk.is_held(number)
    }

    /// The account goes on where it was, or whoever has signed in to it again meanwhile does.
    pub fn release(&mut self, number: u64, cx: &mut Context<Self>) {
        let step = self.desk.release(number);
        self.follow(step, cx);
        cx.notify();
    }

    /// Ask first if anything there isn't saved or sent.
    pub fn sign_out(&mut self, number: u64, cx: &mut Context<Self>) {
        let step = self.desk.sign_out(number);
        self.follow(step, cx);
        self.follow_calls(cx, Calls::follow_accounts);
        cx.notify();
    }
}

/// How an account is, in words. Nothing while all is well, and none of the lists matter
/// for that yet.
pub fn trouble(account: &Account) -> Option<SharedString> {
    let status = account.status()?;
    (status != Status::Loading).then(|| status.message().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_beside_another_one_leaves_the_key_store_alone() {
        assert!(!KeyStore::beside(None).is_ours);
        assert!(KeyStore::beside(Some(Path::new("ours"))).is_ours);
        let other = KeyStore::beside(None);
        for done in [other.write("accounts", b"x"), other.delete("accounts")] {
            assert!(matches!(done, Err(KeyError::Unavailable(_))));
        }
    }

    #[test]
    fn a_server_without_a_logo_has_two_letters() {
        for (name, letters) in [
            ("Ridgeline Studio", "RS"),
            ("harbor", "HA"),
            ("chat.example.org", "CE"),
            ("Österlen — trädgård", "ÖT"),
            ("", ""),
        ] {
            assert_eq!(monogram(name), letters, "{name}");
        }
    }
}
