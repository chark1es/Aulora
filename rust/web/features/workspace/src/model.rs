//! The workspace as this account sees it, kept current by two streams.
//!
//! What the server says about rights replaces what was held before. Whatever a
//! channel left behind here goes at the same moment: see [`Workspace::settle`].
use crate::order::Pending;
use aulora_api::{
    Code, Id, Query,
    access::{
        self, Access, Category, Channel, Channels, Directs, MemberChange, MemberView, Permission,
        Permissions, Preference, Preferences, Role, UserSnapshot, WorkspaceSnapshot,
    },
    bots::BotNames,
    people::{MAX_LOOKUP, PeopleById, Person, Presence},
    read,
    webhooks::WebhookNames,
};
use aulora_client_chat::{
    ById, Coming, List,
    authors::{Authors, Kind, kind},
    order::Group,
};
use aulora_web_client::{Link, StreamUpdate, Subscription};
use aulora_web_identity::{account, moment};
use aulora_web_shell::{Part, Shared, Shell, pause};
use leptos::{prelude::*, task::spawn_local};
use serde_json::Value;
use std::{cell::Cell, collections::BTreeSet, rc::Rc, time::Duration};

/// Names that are asked for within this time share one question.
const GATHER: Duration = Duration::from_millis(20);
const AGAIN: Duration = Duration::from_secs(5);

/// The stream with the content of a channel.
pub fn chat_stream(channel: &Id) -> String {
    format!("chat:{channel}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Not known yet.
    Unknown,
    Member,
    /// Signed in, and not in the workspace.
    Outside,
}

type Listener = Rc<dyn Fn(&str, &Value)>;

/// What [`Workspace::hear`] says instead of events that nobody heard. After a long time without a
/// connection a snapshot takes their place, and it has nothing of other features. So whatever only
/// they would have said has to be asked for.
pub const MISSED: &str = "missed";

#[derive(Clone, Copy)]
pub struct Workspace {
    shell: Shell,
    standing: Shared<Standing>,
    about: Shared<Option<access::Workspace>>,
    me: Shared<Option<access::Me>>,
    roles: Shared<Vec<Role>>,
    categories: Shared<Vec<Category>>,
    channels: Shared<ById<Channel>>,
    preferences: Shared<ById<Preference>>,
    /// `None` for someone who isn't a member any more.
    members: Shared<ById<Option<MemberView>>>,
    /// Names, pictures and presence. Whoever was asked for in vain is here
    /// with `None`.
    people: RwSignal<ById<Option<Person>>>,
    wanted: StoredValue<BTreeSet<Id>>,
    asking: StoredValue<bool>,
    /// Bots and webhooks, and a signal that changes with them.
    authors: StoredValue<Authors>,
    authored: RwSignal<u32>,
    /// Changes with the account, so that a late answer isn't used for another.
    round: StoredValue<u32>,
    personal: StoredValue<Option<Subscription>, LocalStorage>,
    /// The last event of that stream that was heard, or that a snapshot knew of.
    own_at: StoredValue<Option<i64>>,
    shared: StoredValue<Option<Subscription>, LocalStorage>,
    profiles: StoredValue<Option<Subscription>, LocalStorage>,
    coming: StoredValue<Coming>,
    listeners: StoredValue<Vec<Listener>, LocalStorage>,
    /// What this person moves in the list: see `order.rs`.
    pub(crate) moves: Shared<Vec<Pending>>,
    pub(crate) next_move: StoredValue<u32>,
    pub(crate) sending_moves: StoredValue<bool>,
    /// See `dialogs.rs`.
    pub(crate) dialogs: Part,
    pub(crate) join: Part,
}

thread_local! {
    static WORKSPACE: Cell<Option<Workspace>> = const { Cell::new(None) };
}

/// The page has one. It is empty while nobody is signed in.
pub fn workspace() -> Workspace {
    WORKSPACE.get().expect("begin ran first")
}

pub(crate) fn begin(shell: Shell, dialogs: Part, join: Part) {
    let workspace = Workspace {
        shell,
        standing: Shared::new(Standing::Unknown),
        about: Shared::new(None),
        me: Shared::new(None),
        roles: Shared::new(vec![]),
        categories: Shared::new(vec![]),
        channels: Shared::new(ById::new()),
        preferences: Shared::new(ById::new()),
        members: Shared::new(ById::new()),
        people: RwSignal::new(ById::new()),
        wanted: StoredValue::new(BTreeSet::new()),
        asking: StoredValue::new(false),
        authors: StoredValue::new(Authors::default()),
        authored: RwSignal::new(0),
        round: StoredValue::new(0),
        personal: StoredValue::new_local(None),
        own_at: StoredValue::new(None),
        shared: StoredValue::new_local(None),
        profiles: StoredValue::new_local(None),
        coming: StoredValue::new(Coming::default()),
        listeners: StoredValue::new_local(vec![]),
        moves: Shared::new(vec![]),
        next_move: StoredValue::new(0),
        sending_moves: StoredValue::new(false),
        dialogs,
        join,
    };
    WORKSPACE.set(Some(workspace));
    let user = shell.account();
    let user = Memo::new(move |_| user.get());
    Effect::new(move |_| {
        workspace.clear();
        if let Some(user) = user.get() {
            workspace.start(&user);
        }
    });
    Effect::new(move |_| {
        let name = workspace
            .about
            .with(|about| about.as_ref().map(|about| about.name.clone()));
        if let Some(name) = name {
            shell.servers().call_own(&name);
        }
    });
}

/// By place, and in a fixed order where two have the same.
fn in_order(channels: &mut [Channel]) {
    channels.sort_by(|a, b| (a.position, &a.id).cmp(&(b.position, &b.id)));
}

fn list_of(direct: bool) -> List {
    if direct {
        List::Conversations
    } else {
        List::Channels
    }
}

impl Workspace {
    // What views read. Everything here tracks.

    pub fn shell(&self) -> Shell {
        self.shell
    }

    pub fn standing(&self) -> Signal<Standing> {
        self.standing.signal()
    }

    pub fn about(&self) -> Signal<Option<access::Workspace>> {
        self.about.signal()
    }

    pub fn me(&self) -> Signal<Option<access::Me>> {
        self.me.signal()
    }

    /// Highest first.
    pub fn roles(&self) -> Signal<Vec<Role>> {
        self.roles.signal()
    }

    pub fn categories(&self) -> Signal<Vec<Category>> {
        self.categories.signal()
    }

    pub fn channels(&self) -> Signal<ById<Channel>> {
        self.channels.signal()
    }

    /// Whether every channel and conversation is here. Before that, one can only be missing
    /// because it hasn't come yet. Tracks it.
    pub fn has_all_channels(&self) -> bool {
        // The end of each list changes them.
        self.channels.with(|_| ());
        self.coming.with_value(Coming::has_all_channels)
    }

    pub fn preferences(&self) -> Signal<ById<Preference>> {
        self.preferences.signal()
    }

    pub fn members(&self) -> Signal<ById<Option<MemberView>>> {
        self.members.signal()
    }

    /// In the workspace, before any override. A channel has rights of its own.
    pub fn can(&self, permission: Permission) -> bool {
        self.me
            .with(|me| me.as_ref().is_some_and(|me| me.permissions.has(permission)))
    }

    pub fn is_owner(&self) -> bool {
        self.me.with(|me| me.as_ref().is_some_and(|me| me.owner))
    }

    pub fn channel(&self, id: &Id) -> Option<Channel> {
        self.channels.with(|channels| channels.get(id).cloned())
    }

    /// The order as the server has told it. Views want `arranged`.
    pub(crate) fn known_order(&self) -> Vec<Group> {
        let mut rest: Vec<Channel> = self.channels.with(|channels| {
            let listed = channels.values().filter(|c| !c.kind.is_direct());
            listed.cloned().collect()
        });
        let mut arranged: Vec<Group> = vec![];
        for category in self.categories.get() {
            let (own, others) = rest
                .into_iter()
                .partition(|channel| channel.category.as_ref() == Some(&category.id));
            rest = others;
            arranged.push((Some(category), own));
        }
        // Those without a category, and those whose category is being deleted or is on its
        // way.
        arranged.insert(0, (None, rest));
        for (_, channels) in &mut arranged {
            in_order(channels);
        }
        arranged
    }

    /// What this person calls a channel: its name, or the others in it.
    pub fn title(&self, channel: &Channel) -> String {
        if let Some(name) = &channel.name {
            return name.clone();
        }
        let user = self.shell.user().get();
        let others: Vec<String> = channel
            .people
            .iter()
            .filter(|id| Some(*id) != user.as_ref())
            .map(|id| self.name(id))
            .collect();
        if others.is_empty() {
            "Just you".into()
        } else {
            others.join(", ")
        }
    }

    /// The nickname, or else the account's own name.
    pub fn name(&self, user: &Id) -> String {
        let nickname = self
            .members
            .with(|members| members.get(user)?.as_ref()?.nickname.clone());
        let person = self.people.with(|people| {
            people
                .get(user)
                .map(|person| person.as_ref().and_then(|person| person.name.clone()))
        });
        // Webhooks are in no list of people.
        if person.is_none() && kind(user) != Some(Kind::Webhook) {
            self.want(user);
        }
        if kind(user).is_some() && person.clone().flatten().is_none() {
            let own = || self.author(user, person.is_some());
            return nickname.or_else(own).unwrap_or_else(|| "…".into());
        }
        let own = || {
            account().me().with(|me| {
                let me = me.as_ref().filter(|me| me.user == *user)?;
                Some(me.name.clone())
            })
        };
        let known = person.is_some();
        nickname
            .or(person.flatten())
            .or_else(own)
            .unwrap_or_else(|| if known { "Former member" } else { "…" }.to_owned())
    }

    /// A bot or webhook that isn't among the people. `missing` says that a bot
    /// was looked for there.
    fn author(&self, user: &Id, missing: bool) -> Option<String> {
        self.authored.track();
        let wanted = missing || kind(user) == Some(Kind::Webhook);
        let new = wanted && self.authors.try_update_value(|a| a.want(user)) == Some(true);
        if new {
            let workspace = *self;
            set_timeout(
                move || spawn_local(async move { workspace.ask_authors().await }),
                GATHER,
            );
        }
        self.authors
            .with_value(|authors| authors.name(user).map(str::to_owned))
    }

    /// The picture that someone has uploaded, or none. Nothing while nobody knows.
    /// Tracks it, and asks for whoever isn't known yet.
    pub fn picture(&self, user: &Id) -> Option<Option<Id>> {
        let known = self.people.with(|people| {
            let person = people.get(user)?.as_ref();
            Some(person.and_then(|person| person.avatar.clone()))
        });
        // Webhooks are in no list of people.
        if known.is_none() && kind(user) != Some(Kind::Webhook) {
            self.want(user);
            return None;
        }
        Some(known.flatten())
    }

    /// Those of these people's names that more than one of them has. Tracks them.
    pub fn shared_names(&self, people: &[Id]) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let names = people.iter().map(|id| self.name(id));
        names.filter(|name| !seen.insert(name.clone())).collect()
    }

    /// The name where one person is chosen. For a shared one, it says since when
    /// they are here: nothing else that everyone may see tells them apart.
    pub fn told_apart(&self, user: &Id, shared: &BTreeSet<String>) -> String {
        let name = self.name(user);
        let joined = self
            .members
            .with(|members| Some(members.get(user)?.as_ref()?.joined_at));
        match joined.filter(|_| shared.contains(&name)) {
            Some(at) => format!("{name} (here since {})", moment(at)),
            None => name,
        }
    }

    /// The name for something that is said once and can't be corrected. It
    /// waits a moment if the server has to be asked.
    pub async fn name_soon(&self, user: &Id) -> String {
        for _ in 0..20 {
            let name = self.name(user);
            // For a bot that isn't there, the other list has the last word.
            let person = self.people.with_untracked(|people| {
                let found = people.get(user);
                found.is_some_and(|found| found.is_some() || kind(user).is_none())
            });
            let author = self.authors.with_value(|a| a.name(user).is_some());
            if author || person {
                return name;
            }
            pause(Duration::from_millis(100)).await;
        }
        self.name(user)
    }

    /// Whether someone is here now. Tracks it.
    pub fn presence(&self, user: &Id) -> Option<Presence> {
        self.people
            .with(|people| Some(people.get(user)?.as_ref()?.presence.clone()))
    }

    /// The color of their highest role that has one.
    pub fn color(&self, user: &Id) -> Option<String> {
        let held = self.members.with(|members| {
            let member = members.get(user)?.as_ref()?;
            Some(member.roles.clone())
        })?;
        self.roles.with(|roles| {
            roles
                .iter()
                .filter(|role| held.contains(&role.id))
                .find_map(|role| role.color.clone())
        })
    }

    /// Hears what other features send to this account on `user:<id>`, and [`MISSED`].
    pub fn hear(&self, listener: impl Fn(&str, &Value) + 'static) {
        self.listeners.update_value(|l| l.push(Rc::new(listener)));
    }

    // Keeping it current.

    fn clear(&self) {
        self.round.update_value(|round| *round += 1);
        self.personal.set_value(None);
        self.own_at.set_value(None);
        self.shared.set_value(None);
        self.profiles.set_value(None);
        self.coming.update_value(Coming::leave);
        self.wanted.update_value(BTreeSet::clear);
        self.authors.set_value(Authors::default());
        self.standing.set(Standing::Unknown);
        self.about.set(None);
        self.me.set(None);
        self.roles.set(vec![]);
        self.categories.set(vec![]);
        self.channels.set(ById::new());
        self.preferences.set(ById::new());
        self.members.set(ById::new());
        self.people.set(ById::new());
        self.moves.set(vec![]);
    }

    fn start(&self, user: &Id) {
        let workspace = *self;
        let stream = format!("user:{user}");
        let subscription = self
            .shell
            .live()
            .subscribe(&stream, move |update| workspace.personal(update));
        self.personal.set_value(Some(subscription));
    }

    fn follow_workspace(&self) {
        if self.shared.with_value(Option::is_some) {
            return;
        }
        let workspace = *self;
        let subscription = self
            .shell
            .live()
            .subscribe("workspace", move |update| workspace.shared(update));
        self.shared.set_value(Some(subscription));
        // Before anyone is asked for, so that no change falls in between.
        let subscription = self
            .shell
            .live()
            .subscribe("people", move |update| workspace.profiles(update));
        self.profiles.set_value(Some(subscription));
    }

    fn personal(&self, update: &StreamUpdate) {
        if let StreamUpdate::Event { seq, .. } = update {
            self.own_at.update_value(|at| *at = (*at).max(Some(*seq)));
        }
        match update {
            StreamUpdate::Snapshot { head, data } => {
                let before = self.own_at.get_value();
                self.own_at.set_value(Some(*head));
                let Some(found) = read::<UserSnapshot>(data) else {
                    return;
                };
                self.set_own(found);
                // One that another view asked for has nothing new.
                if before.is_some_and(|before| before != *head) {
                    self.renew();
                }
            }
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } => match kind.as_str() {
                "access" => {
                    if let Some(access) = read::<Access>(data) {
                        if access.me.is_some() {
                            self.follow_workspace();
                        }
                        self.set_access(access);
                    }
                }
                // After joining, or leaving a conversation. The rights say nothing of those.
                "own" => {
                    if let Some(found) = read::<UserSnapshot>(data) {
                        self.set_own(found);
                    }
                }
                "direct" => {
                    if let Some(channel) = read::<Channel>(data) {
                        self.set_channel(channel);
                    }
                }
                "preference" => {
                    if let Some(found) = read::<Preference>(data) {
                        self.hear_of(List::Preferences, &found.channel);
                        self.preferences.update(|p| {
                            p.insert(found.channel.clone(), found);
                        });
                    }
                }
                other => self.tell(other, data),
            },
            _ => {}
        }
    }

    fn tell(&self, kind: &str, data: &Value) {
        self.shell.happened((kind != MISSED).then_some(kind), data);
        for listener in self.listeners.with_value(Clone::clone) {
            listener(kind, data);
        }
    }

    /// Events for this person alone were missed, and one of them can have said that they have other
    /// rights. No snapshot of their own stream says that, and the workspace has none if nothing else
    /// happened there. So ask.
    fn renew(&self) {
        if self.standing.get_untracked() != Standing::Member {
            return;
        }
        let (workspace, round) = (*self, self.round.get_value());
        let turn = self.expect(List::Channels);
        spawn_local(async move {
            let question = Channels { after: None };
            if let Some(access) = workspace.patiently(round, &question).await {
                workspace.take_access(access, turn);
            }
        });
        self.tell(MISSED, &Value::Null);
    }

    fn shared(&self, update: &StreamUpdate) {
        match update {
            StreamUpdate::Snapshot { data, .. } => {
                let Some(found) = read::<WorkspaceSnapshot>(data) else {
                    return;
                };
                self.about.set(Some(found.workspace));
                self.roles.set(found.roles);
                self.categories.set(found.categories);
                self.set_access(found.access);
                // Who changed meanwhile is unknown.
                self.members.set(ById::new());
                self.ask_everyone_again();
            }
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } => match kind.as_str() {
                "workspace" => self.about.set(read(data)),
                "roles" => self.roles.set(read(data).unwrap_or_default()),
                "categories" => self.categories.set(read(data).unwrap_or_default()),
                "access" => {
                    if let Some(access) = read::<Access>(data) {
                        self.set_access(access);
                    }
                }
                "channel" => {
                    if let Some(channel) = read::<Channel>(data) {
                        self.set_channel(channel);
                    }
                }
                "member" => {
                    if let Some(MemberChange { user, member }) = read(data) {
                        // Someone who is back has a name again.
                        let back = member.is_some()
                            && self.people.with_untracked(|p| p.get(&user) == Some(&None));
                        if back {
                            self.people.update(|people| {
                                people.remove(&user);
                            });
                        }
                        self.members.update(|members| {
                            members.insert(user, member);
                        });
                    }
                }
                _ => {}
            },
            // Not a member any more. `user:<id>` says so too.
            StreamUpdate::Closed(_) => self.outside(),
            _ => {}
        }
    }

    fn profiles(&self, update: &StreamUpdate) {
        match update {
            // What changed before it is unknown, so ask for everyone again.
            StreamUpdate::Snapshot { .. } => self.ask_everyone_again(),
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } => match kind.as_str() {
                "profile" => {
                    if let Some(person) = read::<Person>(data) {
                        self.meet(vec![person]);
                    }
                }
                "presence" => {
                    let changed = read::<Vec<Presence>>(data).unwrap_or_default();
                    self.people.update(|people| {
                        for presence in changed {
                            if let Some(Some(person)) = people.get_mut(&presence.user)
                                && person.presence.version < presence.version
                            {
                                person.presence = presence;
                            }
                        }
                    });
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn ask_everyone_again(&self) {
        let known: Vec<Id> = self
            .people
            .with_untracked(|people| people.keys().cloned().collect());
        if !known.is_empty() {
            self.wanted.update_value(|wanted| wanted.extend(known));
            self.ask_soon(GATHER);
        }
        self.authors.update_value(Authors::refresh);
        let workspace = *self;
        spawn_local(async move { workspace.ask_authors().await });
    }

    /// Takes people from an answer or an event.
    pub fn meet(&self, found: Vec<Person>) {
        self.members.update(|members| {
            for person in &found {
                // An answer can be older than an event about the membership.
                members.add(&person.user, || person.member.clone());
            }
        });
        self.people.update(|people| {
            for mut person in found {
                if let Some(Some(known)) = people.get(&person.user)
                    && known.presence.version > person.presence.version
                {
                    person.presence = known.presence.clone();
                }
                people.insert(person.user.clone(), Some(person));
            }
        });
    }

    fn outside(&self) {
        // Dropped later, because this can run inside its listener.
        let old =
            [self.shared, self.profiles].map(|held| held.try_update_value(Option::take).flatten());
        spawn_local(async move { drop(old) });
        self.standing.set(Standing::Outside);
        self.me.set(None);
        self.about.set(None);
        self.members.set(ById::new());
        self.people.set(ById::new());
        self.preferences.set(ById::new());
        self.coming.update_value(Coming::leave);
        let gone: Vec<Id> = self
            .channels
            .try_update(|channels| std::mem::take(channels).into_keys().collect())
            .unwrap_or_default();
        self.forget(gone);
        // This can have happened while the browser was closed. Then nothing of the workspace is
        // here to be missed, and only the store still has it: chats, boards and notes.
        let own = self.shell.user().get_untracked();
        let own = own.map(|user| format!("user:{user}"));
        self.shell.retain("", &own.as_deref().into_iter().collect());
    }

    fn set_channel(&self, channel: Channel) {
        let lost = !channel.permissions.has(Permission::ReadHistory);
        let id = channel.id.clone();
        self.hear_of(list_of(channel.kind.is_direct()), &id);
        self.channels.update(|channels| {
            channels.insert(id.clone(), channel);
        });
        if lost {
            self.forget(vec![id]);
        }
    }

    fn set_access(&self, access: Access) {
        if access.me.is_none() {
            self.outside();
            return;
        }
        self.take_access(access, self.expect(List::Channels));
    }

    /// `turn` is from before it was asked for. If the server has said it by itself since, that is
    /// newer.
    fn take_access(&self, access: Access, turn: u32) {
        let awaited = self
            .coming
            .try_update_value(|coming| coming.is_awaited(List::Channels, turn));
        let Some(me) = access.me.filter(|_| awaited == Some(true)) else {
            return;
        };
        let rights = me.permissions;
        self.me.set(Some(me));
        self.set_direct_rights(rights);
        self.standing.set(Standing::Member);
        if !access.more {
            self.settle(access.channels, false, turn);
            return;
        }
        let (workspace, round) = (*self, self.round.get_value());
        let mut channels = access.channels;
        spawn_local(async move {
            loop {
                let after = channels.last().map(|c| c.id.clone());
                let Some(page) = workspace.patiently(round, &Channels { after }).await else {
                    return;
                };
                let more = page.more && !page.channels.is_empty();
                channels.extend(page.channels);
                if !more {
                    break;
                }
            }
            workspace.settle(channels, false, turn);
        });
    }

    /// A conversation has no exceptions, so there everybody has their rights in the workspace. The
    /// server says those again when they change, and nothing of the conversations then.
    fn set_direct_rights(&self, rights: Permissions) {
        let differs = |c: &Channel| c.kind.is_direct() && c.permissions != rights;
        let others: Vec<Id> = self.channels.with_untracked(|channels| {
            let others = channels.values().filter(|c| differs(c));
            others.map(|c| c.id.clone()).collect()
        });
        if others.is_empty() {
            return;
        }
        self.channels.update(|channels| {
            for id in &others {
                if let Some(direct) = channels.get_mut(id) {
                    direct.permissions = rights;
                }
            }
        });
        if !rights.has(Permission::ReadHistory) {
            self.forget(others);
        }
    }

    /// Takes what is this person's own: their conversations, and how they arrange channels.
    fn set_own(&self, own: UserSnapshot) {
        if !own.member {
            self.outside();
            return;
        }
        self.follow_workspace();
        if own.more {
            // These are only the newest.
            self.load_directs();
        } else {
            self.settle(own.directs, true, self.expect(List::Conversations));
        }
        let turn = self.expect(List::Preferences);
        if own.more_preferences {
            self.load_preferences(own.preferences, turn);
        } else {
            self.set_preferences(own.preferences, turn);
        }
    }

    /// A list of all begins to come.
    fn expect(&self, list: List) -> u32 {
        let turn = self.coming.try_update_value(|coming| coming.begin(list));
        turn.unwrap_or_default()
    }

    fn hear_of(&self, list: List, channel: &Id) {
        self.coming
            .update_value(|coming| coming.hear(list, channel));
    }

    fn load_preferences(&self, mut found: Vec<Preference>, turn: u32) {
        let (workspace, round) = (*self, self.round.get_value());
        spawn_local(async move {
            loop {
                let after = found.last().map(|p| p.channel.clone());
                let question = Preferences { after };
                let Some(page) = workspace.patiently(round, &question).await else {
                    return;
                };
                let more = page.more && !page.preferences.is_empty();
                found.extend(page.preferences);
                if !more {
                    break;
                }
            }
            workspace.set_preferences(found, turn);
        });
    }

    /// Takes all that this person has hidden or pinned. What was heard of since the list
    /// began to come is newer.
    fn set_preferences(&self, list: Vec<Preference>, turn: u32) {
        let heard = self
            .coming
            .try_update_value(|coming| coming.end(List::Preferences, turn));
        let Some(heard) = heard.flatten() else {
            return;
        };
        self.preferences.update(|held| {
            held.retain(|channel, _| heard.contains(channel));
            for preference in list {
                let channel = preference.channel.clone();
                held.add(&channel, || preference);
            }
        });
    }

    fn load_directs(&self) {
        let (workspace, round) = (*self, self.round.get_value());
        let turn = self.expect(List::Conversations);
        spawn_local(async move {
            let mut directs = vec![];
            let mut before = None;
            loop {
                let Some(page) = workspace.patiently(round, &Directs { before }).await else {
                    return;
                };
                directs.extend(page.items);
                before = page.next;
                if before.is_none() {
                    break;
                }
            }
            workspace.settle(directs, true, turn);
        });
    }

    /// Asks until there is an answer. `None` once someone else is signed in,
    /// or if the server refuses.
    async fn patiently<Q: Query>(&self, round: u32, question: &Q) -> Option<Q::Output> {
        loop {
            let answer = self.shell.http().ask(question).await;
            if self.round.get_value() != round {
                return None;
            }
            match answer {
                Ok(found) => return Some(found),
                Err(failure) if failure.code == Code::Unavailable => {
                    pause(AGAIN).await;
                }
                Err(_) => return None,
            }
        }
    }

    /// Takes a complete list, of conversations or of the other channels. What
    /// is missing from it is gone for this person: from the page, and from
    /// what this browser stored. What was heard of since it began to come is newer.
    fn settle(&self, mut list: Vec<Channel>, direct: bool, turn: u32) {
        let heard = self
            .coming
            .try_update_value(|coming| coming.end(list_of(direct), turn));
        let Some(heard) = heard.flatten() else {
            return;
        };
        let rights = self.me.with_untracked(|me| Some(me.as_ref()?.permissions));
        if let Some(rights) = rights.filter(|_| direct) {
            // The list can be from before the last change of them.
            for channel in &mut list {
                channel.permissions = rights;
            }
        }
        let mut gone = vec![];
        self.channels.update(|channels| {
            let kept: BTreeSet<Id> = list.iter().map(|c| c.id.clone()).collect();
            channels.retain(|id, channel| {
                let other = channel.kind.is_direct() != direct;
                let stays = other || kept.contains(id) || heard.contains(id);
                if !stays {
                    gone.push(id.clone());
                }
                stays
            });
            for channel in list {
                if heard.contains(&channel.id) && channels.contains_key(&channel.id) {
                    continue;
                }
                if !channel.permissions.has(Permission::ReadHistory) {
                    gone.push(channel.id.clone());
                }
                channels.insert(channel.id.clone(), channel);
            }
        });
        self.forget(gone);
        if self.coming.with_value(Coming::has_all_channels) {
            // Finds what was lost while this browser was closed.
            let streams: Vec<String> = self.channels.with_untracked(|channels| {
                channels
                    .values()
                    .filter(|c| c.permissions.has(Permission::ReadHistory))
                    .map(|c| chat_stream(&c.id))
                    .collect()
            });
            self.shell
                .retain("chat:", &streams.iter().map(String::as_str).collect());
        }
    }

    fn forget(&self, channels: Vec<Id>) {
        if channels.is_empty() {
            return;
        }
        let streams: Vec<String> = channels.iter().map(chat_stream).collect();
        let streams: Vec<&str> = streams.iter().map(String::as_str).collect();
        self.shell.purge(&streams);
    }

    // Names.

    fn want(&self, user: &Id) {
        self.wanted.update_value(|wanted| {
            wanted.insert(user.clone());
        });
        self.ask_soon(GATHER);
    }

    fn ask_soon(&self, wait: Duration) {
        if self.asking.get_value() {
            return;
        }
        self.asking.set_value(true);
        let workspace = *self;
        set_timeout(
            move || spawn_local(async move { workspace.ask_names().await }),
            wait,
        );
    }

    async fn ask_names(&self) {
        let round = self.round.get_value();
        let users: Vec<Id> = self
            .wanted
            .with_value(|wanted| wanted.iter().take(MAX_LOOKUP).cloned().collect());
        // Nobody may look someone up before being a member.
        let ready = !users.is_empty() && self.standing.get_untracked() == Standing::Member;
        let question = PeopleById {
            users: users.clone(),
        };
        let answer = if ready {
            self.shell.http().ask(&question).await.ok()
        } else {
            None
        };
        self.asking.set_value(false);
        if self.round.get_value() != round {
            return;
        }
        let Some(found) = answer else {
            if !users.is_empty() && self.standing.get_untracked() != Standing::Outside {
                self.ask_soon(if ready { AGAIN } else { GATHER * 5 });
            }
            return;
        };
        self.wanted
            .update_value(|wanted| wanted.retain(|user| !users.contains(user)));
        let missing: Vec<Id> = users
            .into_iter()
            .filter(|user| found.iter().all(|person| person.user != *user))
            .collect();
        self.meet(found);
        self.members.update(|members| {
            for user in &missing {
                members.add(user, || None);
            }
        });
        self.people.update(|people| {
            for user in missing {
                people.insert(user, None);
            }
        });
        if self.wanted.with_value(|wanted| !wanted.is_empty()) {
            self.ask_soon(GATHER);
        }
    }

    /// Asks for the names of bots and webhooks until nothing is left to ask.
    async fn ask_authors(&self) {
        let round = self.round.get_value();
        loop {
            let due = self.authors.try_update_value(Authors::due);
            let due = due.filter(|_| self.round.get_value() == round);
            let Some(due) = due.filter(|due| !due.is_empty()) else {
                return;
            };
            let mut failed = false;
            for (kind, users) in due {
                let http = self.shell.http();
                let found = match kind {
                    Kind::Bot => http.ask(&BotNames { users }).await,
                    Kind::Webhook => http.ask(&WebhookNames { users }).await,
                };
                if self.round.get_value() != round {
                    return;
                }
                failed |= found.is_err();
                self.authors
                    .update_value(|authors| authors.answered(kind, found.ok()));
                self.authored.update(|n| *n = n.wrapping_add(1));
            }
            if failed {
                pause(AGAIN).await;
            }
        }
    }

    /// Whether the page can send now.
    pub fn online(&self) -> bool {
        self.shell.link().get() == Link::Online
    }
}
