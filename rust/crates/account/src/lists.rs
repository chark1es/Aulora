//! A workspace as one account sees it: whether it belongs there, and which channels and
//! conversations it has. Three streams keep it current. Whatever the server says about
//! rights replaces what was held before, so a channel that someone lost is gone at once.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Id,
    access::{
        Access, Arrangement, Category, Channel, ChannelKind, Cursor, Me, MemberChange, Page,
        Permission, Preference, Role, UserSnapshot, Workspace, WorkspaceSnapshot,
    },
    bots::Author,
    people::{MAX_LOOKUP, Person},
};
use aulora_client_chat::authors::{self, Authors, Kind};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

/// The stream with what every member shares.
pub const WORKSPACE: &str = "workspace";
/// The stream with names.
pub const PEOPLE: &str = "people";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Standing {
    #[default]
    Unknown,
    Member,
    /// Signed in, and not in the workspace.
    Outside,
}

/// What the lists can't find out by themselves.
#[derive(Clone, Debug, PartialEq)]
pub enum Need {
    /// Follow [`WORKSPACE`] and [`PEOPLE`], or stop following them.
    Follow(bool),
    /// More channels, after this one. The number is the round that it belongs to.
    Channels(u32, Option<Id>),
    /// More conversations.
    Directs(u32, Option<Cursor>),
    /// More of what this person has hidden or pinned, after this channel.
    Preferences(u32, Option<Id>),
    /// What these bots or webhooks are called. Not all of them are members.
    Authors(Kind, Vec<Id>),
    Names(Vec<Id>),
    /// How someone who is outside can get in.
    Joining,
    /// How much is unread in these, and the number of the question.
    Counts(Vec<Id>, u64),
}

/// What a group of the list is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// Those without a category.
    Channels,
    Category(Id),
    Conversations,
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub kind: GroupKind,
    pub title: String,
    pub channels: Vec<Entry>,
}

/// A channel or conversation, as this person sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: Id,
    pub title: String,
    /// What kind of channel it is, and what it is about. Often empty.
    pub detail: String,
}

/// What a device keeps of the lists for a start without a connection. It says who is in the
/// workspace and what its channels are called, so it belongs into a sealed store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Remembered {
    workspace: Workspace,
    me: Option<Me>,
    categories: Vec<Category>,
    roles: Vec<Role>,
    channels: Vec<Channel>,
    recent: Vec<Id>,
    preferences: Vec<Preference>,
    names: BTreeMap<Id, String>,
}

/// So many names at most, besides those of people in conversations.
const MOST_NAMES: usize = 1_000;

#[derive(Default)]
pub struct Lists {
    user: Option<Id>,
    standing: Standing,
    /// They are from an earlier run, and the server hasn't said anything yet.
    is_old: bool,
    /// Grows with whatever may have changed something here.
    changes: u64,
    about: Option<Workspace>,
    /// Their own rights in the workspace.
    me: Option<Me>,
    categories: Vec<Category>,
    roles: Vec<Role>,
    channels: BTreeMap<Id, Channel>,
    /// The conversations, newest first.
    recent: Vec<Id>,
    preferences: BTreeMap<Id, Preference>,
    /// `None` for someone who has no name any more.
    names: BTreeMap<Id, Option<String>>,
    /// Webhooks and deleted bots, which are no members. Nobody can name them in a message.
    authors: Authors,
    /// Names that were asked for.
    asked: BTreeSet<Id>,
    /// Grows whenever someone's name is another one.
    renamed: u64,
    channel_pages: Pages<Channel>,
    direct_pages: Pages<Channel>,
    preference_pages: Pages<Preference>,
}

/// The pages of a list that arrived so far. A newer list starts another round, and pages
/// of an earlier one no longer count.
struct Pages<T> {
    round: u32,
    found: Vec<T>,
    /// The newest list is here with all of its pages.
    whole: bool,
    /// What an event was about since the round began. In the pages it can be missing, or older.
    heard: BTreeSet<Id>,
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self {
            round: 0,
            found: vec![],
            whole: false,
            heard: BTreeSet::new(),
        }
    }
}

impl<T> Pages<T> {
    fn restart(&mut self, found: Vec<T>) -> u32 {
        self.round += 1;
        self.found = found;
        self.whole = false;
        self.heard.clear();
        self.round
    }

    fn hear(&mut self, channel: &Id) {
        if !self.whole {
            self.heard.insert(channel.clone());
        }
    }

    /// The last page is here. What was heard of since the first one is newer than the list.
    fn finish(&mut self) -> BTreeSet<Id> {
        self.whole = true;
        std::mem::take(&mut self.heard)
    }
}

fn read<T: DeserializeOwned>(data: &Value) -> Option<T> {
    T::deserialize(data).ok()
}

impl Lists {
    pub fn new(user: Id) -> Self {
        Self {
            user: Some(user),
            ..Self::default()
        }
    }

    pub fn standing(&self) -> Standing {
        self.standing
    }

    /// The workspace's name, once it is known.
    pub fn name(&self) -> Option<&str> {
        self.about.as_ref().map(|about| about.name.as_str())
    }

    /// What every member may know about the workspace. Nothing until it has said so.
    pub fn workspace(&self) -> Option<&Workspace> {
        self.about.as_ref()
    }

    /// Whether [`Lists::channels`] has every channel and conversation of this person. Before the
    /// server has said so, and while a long list is on its way, some can be missing.
    pub fn has_all_channels(&self) -> bool {
        // Whoever is outside has none.
        let has_none = self.standing == Standing::Outside;
        has_none || self.channel_pages.whole && self.direct_pages.whole
    }

    /// Another number once anything may be different.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// What to keep for a start without a connection. Nothing until all of it is here.
    pub fn remembered(&self) -> Option<Remembered> {
        let has_all = self.has_all_channels() && self.preference_pages.whole;
        if self.standing != Standing::Member || !has_all {
            return None;
        }
        let talks = self.channels.values().filter(|own| own.kind.is_direct());
        let close: BTreeSet<&Id> = talks.flat_map(|own| &own.people).collect();
        let (first, rest): (Vec<_>, Vec<_>) = self.people().partition(|(id, _)| close.contains(id));
        let names = first.into_iter().chain(rest.into_iter().take(MOST_NAMES));
        Some(Remembered {
            workspace: self.about.clone()?,
            me: self.me.clone(),
            categories: self.categories.clone(),
            roles: self.roles.clone(),
            channels: self.channels.values().cloned().collect(),
            recent: self.recent.clone(),
            preferences: self.preferences.values().cloned().collect(),
            names: names
                .map(|(id, name)| (id.clone(), name.to_owned()))
                .collect(),
        })
    }

    /// Shows what an earlier run has kept, until the server says something. What it has said
    /// already counts more. [`Self::has_all_channels`] stays false: a channel that is missing here
    /// can be a new one.
    pub fn remember(&mut self, kept: Remembered) {
        if self.standing != Standing::Unknown {
            return;
        }
        (self.standing, self.is_old) = (Standing::Member, true);
        (self.about, self.me) = (Some(kept.workspace), kept.me);
        (self.categories, self.roles) = (kept.categories, kept.roles);
        let channels = kept.channels.into_iter();
        self.channels = channels.map(|own| (own.id.clone(), own)).collect();
        self.recent = kept.recent;
        let preferences = kept.preferences.into_iter();
        self.preferences = preferences.map(|p| (p.channel.clone(), p)).collect();
        for (user, name) in kept.names {
            // Whoever has another name by now is asked for again once there is a connection.
            self.call(user, Some(name));
        }
    }

    /// Everything that is held for `stream` is replaced.
    pub fn snapshot(&mut self, stream: &str, data: &Value) -> Vec<Need> {
        self.changes += 1;
        match stream {
            WORKSPACE => {
                let Some(found) = read::<WorkspaceSnapshot>(data) else {
                    return vec![];
                };
                self.about = Some(found.workspace);
                self.categories = found.categories;
                self.roles = found.roles;
                self.set_access(found.access)
            }
            // Who changed before it is unknown, so ask for everyone again.
            PEOPLE => {
                self.asked.clear();
                self.authors.refresh();
                let known = self.names.keys().cloned().collect();
                self.ask(known)
            }
            _ => read(data).map_or(vec![], |found| self.set_own(found)),
        }
    }

    /// Events for this person alone were missed, and one of them can have said that they have other
    /// rights. No snapshot of their own stream says that, and the workspace has none if nothing else
    /// happened there. So ask.
    pub fn renew(&mut self) -> Vec<Need> {
        if self.standing != Standing::Member {
            return vec![];
        }
        vec![Need::Channels(self.channel_pages.restart(vec![]), None)]
    }

    pub fn event(&mut self, kind: &str, data: &Value) -> Vec<Need> {
        self.changes += 1;
        // Whatever was on its way when access ended.
        if self.standing != Standing::Member && !matches!(kind, "access" | "own") {
            return vec![];
        }
        match kind {
            "access" => read(data).map_or(vec![], |access| self.set_access(access)),
            // After joining, or leaving a conversation. The rights say nothing of those.
            "own" => read(data).map_or(vec![], |found| self.set_own(found)),
            "workspace" => {
                self.about = read(data).or(self.about.take());
                vec![]
            }
            "roles" => {
                self.roles = read(data).unwrap_or_default();
                vec![]
            }
            "categories" => {
                self.categories = read(data).unwrap_or_default();
                vec![]
            }
            "channel" | "direct" => read(data).map_or(vec![], |channel| self.set_channel(channel)),
            "preference" => {
                if let Some(found) = read::<Preference>(data) {
                    self.preference_pages.hear(&found.channel);
                    self.preferences.insert(found.channel.clone(), found);
                }
                vec![]
            }
            "member" => match read::<MemberChange>(data) {
                // A nickname may have changed. Only names on this screen matter.
                Some(change) if self.names.contains_key(&change.user) => {
                    self.asked.remove(&change.user);
                    self.ask(vec![change.user])
                }
                _ => vec![],
            },
            "profile" => {
                if let Some(person) = read::<Person>(data)
                    && self.names.contains_key(&person.user)
                {
                    self.meet(person);
                }
                vec![]
            }
            _ => vec![],
        }
    }

    /// The server took [`WORKSPACE`] away.
    pub fn lost(&mut self) -> Vec<Need> {
        self.changes += 1;
        self.outside()
    }

    pub fn more_channels(&mut self, round: u32, page: Access) -> Vec<Need> {
        self.changes += 1;
        if round != self.channel_pages.round {
            return vec![];
        }
        if page.me.is_some() {
            // Each page has the rights as they are now.
            self.me = page.me;
            self.set_direct_rights();
        }
        let more = page.more && !page.channels.is_empty();
        let found = &mut self.channel_pages.found;
        found.extend(page.channels);
        if more {
            let after = found.last().map(|channel| channel.id.clone());
            return vec![Need::Channels(round, after)];
        }
        let all = std::mem::take(found);
        self.settle(all, false)
    }

    pub fn more_directs(&mut self, round: u32, page: Page<Channel>) -> Vec<Need> {
        self.changes += 1;
        if round != self.direct_pages.round {
            return vec![];
        }
        self.direct_pages.found.extend(page.items);
        if page.next.is_some() {
            return vec![Need::Directs(round, page.next)];
        }
        let all = std::mem::take(&mut self.direct_pages.found);
        self.settle(all, true)
    }

    pub fn more_preferences(&mut self, round: u32, page: Arrangement) -> Vec<Need> {
        self.changes += 1;
        if round != self.preference_pages.round {
            return vec![];
        }
        let more = page.more && !page.preferences.is_empty();
        let found = &mut self.preference_pages.found;
        found.extend(page.preferences);
        if more {
            let after = found.last().map(|preference| preference.channel.clone());
            return vec![Need::Preferences(round, after)];
        }
        let all = std::mem::take(found);
        self.arrange(all);
        vec![]
    }

    pub fn found(&mut self, wanted: &[Id], people: Vec<Person>) -> Vec<Need> {
        // Whoever isn't in the answer has no name here.
        for user in wanted {
            if !people.iter().any(|person| person.user == *user) {
                self.call(user.clone(), None);
                // Such as a bot that was deleted.
                self.authors.want(user);
            }
        }
        for person in people {
            self.meet(person);
        }
        self.ask_authors()
    }

    /// The names of the bots or webhooks that were asked for, also of those that are gone, or
    /// nothing if the server refused that.
    pub fn answered_authors(&mut self, kind: Kind, found: Option<Vec<Author>>) -> Vec<Need> {
        let is_answer = found.is_some();
        self.authors.answered(kind, found);
        if !is_answer {
            return vec![];
        }
        self.renamed += 1;
        self.ask_authors()
    }

    fn ask_authors(&mut self) -> Vec<Need> {
        let due = self.authors.due().into_iter();
        due.map(|(kind, users)| Need::Authors(kind, users))
            .collect()
    }

    fn meet(&mut self, person: Person) {
        let nickname = person.member.and_then(|member| member.nickname);
        self.call(person.user, nickname.or(person.name));
    }

    fn call(&mut self, user: Id, name: Option<String>) {
        if self.names.get(&user) != Some(&name) {
            self.names.insert(user, name);
            self.renamed += 1;
            self.changes += 1;
        }
    }

    fn member(&mut self) -> Vec<Need> {
        // Nobody follows the streams yet if these lists are from an earlier run.
        let was_old = std::mem::take(&mut self.is_old);
        if self.standing == Standing::Member && !was_old {
            return vec![];
        }
        self.standing = Standing::Member;
        vec![Need::Follow(true)]
    }

    fn outside(&mut self) -> Vec<Need> {
        let before = if self.is_old {
            Standing::Unknown
        } else {
            self.standing
        };
        // An answer that is on its way must not bring anything back.
        self.channel_pages.restart(vec![]);
        self.direct_pages.restart(vec![]);
        self.preference_pages.restart(vec![]);
        *self = Self {
            user: self.user.take(),
            standing: Standing::Outside,
            channel_pages: std::mem::take(&mut self.channel_pages),
            direct_pages: std::mem::take(&mut self.direct_pages),
            preference_pages: std::mem::take(&mut self.preference_pages),
            renamed: self.renamed + 1,
            changes: self.changes,
            ..Self::default()
        };
        match before {
            Standing::Member => vec![Need::Follow(false), Need::Joining],
            Standing::Unknown => vec![Need::Joining],
            Standing::Outside => vec![],
        }
    }

    fn set_access(&mut self, access: Access) -> Vec<Need> {
        if access.me.is_none() {
            return self.outside();
        }
        self.me = access.me;
        self.set_direct_rights();
        let mut needs = self.member();
        if access.more && !access.channels.is_empty() {
            let after = access.channels.last().map(|channel| channel.id.clone());
            let round = self.channel_pages.restart(access.channels);
            needs.push(Need::Channels(round, after));
        } else {
            // Pages of an older list that are on their way would bring it back.
            self.channel_pages.restart(vec![]);
            needs.extend(self.settle(access.channels, false));
        }
        needs
    }

    /// A conversation has no exceptions, so there everybody has their rights in the workspace. The
    /// server says those again when they change, and nothing of the conversations then.
    fn set_direct_rights(&mut self) {
        let Some(me) = &self.me else { return };
        let all = self.channels.values_mut();
        for direct in all.filter(|channel| channel.kind.is_direct()) {
            direct.permissions = me.permissions;
        }
    }

    /// Takes what is this person's own: their conversations, and how they arrange channels.
    fn set_own(&mut self, own: UserSnapshot) -> Vec<Need> {
        if !own.member {
            return self.outside();
        }
        let mut needs = self.member();
        if own.more {
            // These are only the newest.
            needs.push(Need::Directs(self.direct_pages.restart(vec![]), None));
        } else {
            self.direct_pages.restart(vec![]);
            needs.extend(self.settle(own.directs, true));
        }
        if own.more_preferences {
            let after = own.preferences.last().map(|last| last.channel.clone());
            let round = self.preference_pages.restart(own.preferences);
            needs.push(Need::Preferences(round, after));
        } else {
            self.preference_pages.restart(vec![]);
            self.arrange(own.preferences);
        }
        needs
    }

    /// Takes a complete list, of conversations or of the other channels. What isn't in
    /// it is gone for this person, unless it was heard of since the first page.
    fn settle(&mut self, list: Vec<Channel>, direct: bool) -> Vec<Need> {
        let heard = if direct {
            self.direct_pages.finish()
        } else {
            self.channel_pages.finish()
        };
        self.channels
            .retain(|id, channel| channel.kind.is_direct() != direct || heard.contains(id));
        if direct {
            let listed: BTreeSet<&Id> = list.iter().map(|channel| &channel.id).collect();
            // Those that are new since then are the newest.
            self.recent
                .retain(|id| heard.contains(id) && !listed.contains(id));
            self.recent
                .extend(list.iter().map(|channel| channel.id.clone()));
        }
        let people = list.iter().flat_map(|channel| channel.people.clone());
        let people = people.collect();
        for channel in list {
            self.channels.entry(channel.id.clone()).or_insert(channel);
        }
        if direct {
            // The list can be from before the last change of them.
            self.set_direct_rights();
        }
        self.ask(people)
    }

    /// Takes all that this person has hidden or pinned, as [`Self::settle`] does.
    fn arrange(&mut self, list: Vec<Preference>) {
        let heard = self.preference_pages.finish();
        self.preferences.retain(|id, _| heard.contains(id));
        for preference in list {
            let channel = preference.channel.clone();
            self.preferences.entry(channel).or_insert(preference);
        }
    }

    fn set_channel(&mut self, channel: Channel) -> Vec<Need> {
        if channel.kind.is_direct() {
            self.direct_pages.hear(&channel.id);
        } else {
            self.channel_pages.hear(&channel.id);
        }
        if channel.kind.is_direct() && !self.recent.contains(&channel.id) {
            self.recent.insert(0, channel.id.clone());
        }
        let people = channel.people.clone();
        self.channels.insert(channel.id.clone(), channel);
        self.ask(people)
    }

    /// Asks for the names that nobody asked for yet.
    fn ask(&mut self, mut people: Vec<Id>) -> Vec<Need> {
        // The lists never show one's own.
        people.retain(|person| self.user.as_ref() != Some(person));
        self.ask_all(people)
    }

    /// The same, also for one's own, which others write in messages.
    pub(crate) fn ask_all(&mut self, mut people: Vec<Id>) -> Vec<Need> {
        people.retain(|person| self.asked.insert(person.clone()));
        let is_webhook = |id: &Id| authors::kind(id) == Some(Kind::Webhook);
        let (webhooks, people): (Vec<_>, Vec<_>) = people.into_iter().partition(is_webhook);
        for webhook in &webhooks {
            self.authors.want(webhook);
        }
        let names = people.chunks(MAX_LOOKUP);
        let mut needs: Vec<_> = names.map(|some| Need::Names(some.to_vec())).collect();
        needs.extend(self.ask_authors());
        needs
    }

    /// What to call someone. Dots stand in until the name is here, which
    /// [`Accounts::ask_names`](crate::Accounts::ask_names) asks for.
    pub fn called(&self, person: &Id) -> &str {
        if self.user.as_ref() == Some(person) {
            return "You";
        }
        let known = self.names.get(person).map(Option::as_deref);
        match (known, self.authors.name(person)) {
            (Some(Some(name)), _) | (_, Some(name)) => name,
            (Some(None), None) => "Former member",
            (None, None) => "…",
        }
    }

    /// What others write to name someone, also this person. Nothing until it is here, and
    /// for whoever has left.
    pub fn name_of(&self, person: &Id) -> Option<&str> {
        self.names.get(person)?.as_deref()
    }

    /// Another number once anyone is called something else.
    pub fn renamed(&self) -> u64 {
        self.renamed
    }

    /// Everyone whose name is here.
    pub fn people(&self) -> impl Iterator<Item = (&Id, &str)> {
        let all = self.names.iter();
        all.filter_map(|(id, name)| Some((id, name.as_deref()?)))
    }

    pub fn channel(&self, id: &Id) -> Option<&Channel> {
        self.channels.get(id)
    }

    pub fn channels(&self) -> impl Iterator<Item = &Channel> {
        self.channels.values()
    }

    pub fn categories(&self) -> &[Category] {
        &self.categories
    }

    pub fn roles(&self) -> &[Role] {
        &self.roles
    }

    /// Nothing until the workspace has said so.
    pub fn me(&self) -> Option<&Me> {
        self.me.as_ref()
    }

    /// What this person calls a channel: its name, or the others in it.
    pub fn title(&self, channel: &Channel) -> String {
        if let Some(name) = &channel.name {
            return name.clone();
        }
        let others = channel.people.iter();
        let others = others.filter(|person| Some(*person) != self.user.as_ref());
        let names: Vec<&str> = others.map(|person| self.called(person)).collect();
        if names.is_empty() {
            "Just you".into()
        } else {
            names.join(", ")
        }
    }

    /// Those whose messages this person can read, also from before they came. Whoever is in a
    /// private channel or a conversation needs no `ViewChannel` for that, and a public channel
    /// isn't in the lists without it.
    pub(crate) fn readable(&self) -> impl Iterator<Item = &Channel> {
        let all = self.channels.values();
        all.filter(|channel| channel.permissions.has(Permission::ReadHistory))
    }

    /// The channels whose messages count as unread for this person. The server asks for both here.
    pub(crate) fn counted(&self) -> BTreeSet<Id> {
        let counted = self.readable().filter(|channel| {
            !channel.archived && channel.permissions.has(Permission::ViewChannel)
        });
        counted.map(|channel| channel.id.clone()).collect()
    }

    /// Whether this person put the channel away.
    pub fn is_hidden(&self, channel: &Id) -> bool {
        let preference = self.preferences.get(channel);
        preference.is_some_and(|preference| preference.hidden)
    }

    /// Whether this person keeps the conversation at the top.
    pub fn is_pinned(&self, channel: &Id) -> bool {
        let preference = self.preferences.get(channel);
        preference.is_some_and(|preference| preference.pinned_at.is_some())
    }

    /// The list in its order: channels without a category, each category, conversations,
    /// and what is hidden or archived at the end. Without the groups that are empty.
    pub fn groups(&self) -> Vec<Group> {
        let hidden = |channel: &&Channel| channel.archived || self.is_hidden(&channel.id);
        let known: BTreeSet<&Id> = self.categories.iter().map(|c| &c.id).collect();
        let mut shared: Vec<&Channel> = self
            .channels
            .values()
            .filter(|channel| !channel.kind.is_direct() && !hidden(channel))
            .collect();
        shared.sort_by_key(|channel| (channel.position, &channel.id));
        let within = |category: Option<&Id>| -> Vec<&Channel> {
            let own = shared.iter().filter(|channel| {
                // One whose category isn't here stands with those that have none.
                let place = channel.category.as_ref().filter(|id| known.contains(id));
                place == category
            });
            own.copied().collect()
        };
        let mut groups = vec![(GroupKind::Channels, "Channels", within(None))];
        let mut categories: Vec<&Category> = self.categories.iter().collect();
        categories.sort_by_key(|category| (category.position, &category.id));
        for category in categories {
            let kind = GroupKind::Category(category.id.clone());
            groups.push((kind, category.name.as_str(), within(Some(&category.id))));
        }
        let mut directs: Vec<&Channel> = self
            .recent
            .iter()
            .filter_map(|id| self.channels.get(id))
            .filter(|channel| !hidden(channel))
            .collect();
        // Pinned ones first, in the order of pinning. The others keep theirs.
        directs.sort_by_key(|channel| {
            let preference = self.preferences.get(&channel.id);
            let pinned = preference.and_then(|preference| preference.pinned_at);
            (pinned.is_none(), pinned)
        });
        groups.push((GroupKind::Conversations, "Conversations", directs));
        let rest = self.channels.values().filter(hidden).collect();
        groups.push((GroupKind::Hidden, "Hidden and archived", rest));

        groups.retain(|(_, _, channels)| !channels.is_empty());
        let entry = |channel: &Channel| Entry {
            id: channel.id.clone(),
            title: self.title(channel),
            detail: describe(channel),
        };
        groups
            .into_iter()
            .map(|(kind, title, channels)| Group {
                kind,
                title: title.to_owned(),
                channels: channels.into_iter().map(entry).collect(),
            })
            .collect()
    }
}

/// What kind of channel it is, and what it is about.
fn describe(channel: &Channel) -> String {
    let kind = match channel.kind {
        ChannelKind::Voice => Some("Voice"),
        ChannelKind::Announcement => Some("Announcements"),
        ChannelKind::GroupDm => Some("Group"),
        ChannelKind::Text if channel.private => Some("Private"),
        ChannelKind::Text | ChannelKind::Dm => None,
    };
    let topic = channel.topic.as_deref().map(str::trim);
    let topic = topic.filter(|topic| !topic.is_empty());
    let parts: Vec<&str> = kind.into_iter().chain(topic).collect();
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use aulora_api::access::Permissions;
    use serde_json::json;

    use super::*;
    use crate::fixtures::{access, channel, direct, id, person, user, workspace};

    fn shown(lists: &Lists) -> Vec<String> {
        let mut shown = vec![];
        for group in lists.groups() {
            shown.push(format!("# {}", group.title));
            shown.extend(group.channels.into_iter().map(|entry| {
                let parts = [entry.title, entry.detail];
                parts.join(", ").trim_end_matches(", ").to_owned()
            }));
        }
        shown
    }

    fn joined() -> Lists {
        let mut lists = Lists::new(id("mira"));
        let needs = lists.snapshot("user:mira", &user(true, &[], false));
        assert_eq!(needs, [Need::Follow(true)]);
        lists
    }

    #[test]
    fn channels_stand_in_their_categories_and_in_order() {
        let mut lists = joined();
        let category =
            |id: &str, position: i32| json!({"id": id, "name": id, "position": position});
        let mut trail = channel("trail", "text", 1);
        trail["category"] = json!("Work");
        trail["topic"] = json!("  Maps and huts ");
        trail["private"] = json!(true);
        let mut lost = channel("lost", "voice", 3);
        lost["category"] = json!("Gone");
        let mut old = channel("old", "text", 0);
        old["archived"] = json!(true);
        let channels = [
            channel("news", "announcement", 2),
            trail,
            lost,
            channel("general", "text", 1),
            old,
        ];
        lists.snapshot(
            WORKSPACE,
            &workspace(&[category("Work", 1), category("Empty", 0)], &channels),
        );
        assert_eq!(lists.name(), Some("Ridgeline"));
        assert_eq!(
            shown(&lists),
            [
                "# Channels",
                "general",
                "news, Announcements",
                "lost, Voice",
                "# Work",
                "trail, Private · Maps and huts",
                "# Hidden and archived",
                "old",
            ]
        );
    }

    #[test]
    fn a_channel_that_someone_lost_is_gone_at_once() {
        let mut lists = joined();
        let both = [channel("general", "text", 1), channel("secret", "text", 2)];
        lists.snapshot(WORKSPACE, &workspace(&[], &both));
        lists.event("direct", &direct("d1", &["mira", "theo"]));
        lists.event("access", &access(&both[..1], false));
        assert_eq!(
            shown(&lists),
            ["# Channels", "general", "# Conversations", "…"]
        );

        // Out of the workspace, and nothing is left to read.
        let mut nobody = access(&[], false);
        nobody["me"] = Value::Null;
        let needs = lists.event("access", &nobody);
        assert_eq!(needs, [Need::Follow(false), Need::Joining]);
        assert_eq!(lists.standing(), Standing::Outside);
        assert!(lists.groups().is_empty() && lists.name().is_none());
        // Back in.
        let again = lists.event("access", &access(&both, false));
        assert_eq!(again, [Need::Follow(true)]);
        assert_eq!(shown(&lists), ["# Channels", "general", "secret"]);
    }

    #[test]
    fn whoever_comes_back_has_their_conversations_and_is_kept_again() {
        let mut lists = joined();
        let own = |member: bool| {
            let mut own = user(member, &[direct("d1", &["mira", "theo"])], false);
            own["preferences"] = json!([{"channel": "general", "pinnedAt": null, "hidden": true}]);
            own
        };
        let all = [channel("general", "text", 1)];
        for leaves in [false, true] {
            if leaves {
                lists.lost();
                assert_eq!(lists.standing(), Standing::Outside);
            }
            lists.event("access", &access(&all, false));
            lists.snapshot(WORKSPACE, &workspace(&[], &all));
            if leaves {
                // The rights say nothing of conversations, so some are missing here.
                assert!(!lists.has_all_channels() && lists.remembered().is_none());
            }
            assert!(!lists.event("own", &own(true)).contains(&Need::Follow(true)));
            assert_eq!(
                shown(&lists),
                ["# Conversations", "…", "# Hidden and archived", "general"]
            );
            assert!(lists.has_all_channels() && lists.remembered().is_some());
        }
        // Without the conversation that they have left.
        lists.event("own", &user(true, &[], false));
        assert_eq!(shown(&lists), ["# Channels", "general"]);
        // It can also be the first to say that someone is in, or out.
        assert_eq!(lists.event("own", &own(false))[0], Need::Follow(false));
        assert_eq!(lists.event("own", &own(true))[0], Need::Follow(true));
    }

    #[test]
    fn a_change_of_ones_rights_reaches_conversations_too() {
        const READS: &[Permission] = &[Permission::ReadHistory];
        const WRITES: &[Permission] = &[Permission::ReadHistory, Permission::SendMessages];
        let mut lists = joined();
        let with = |rights: &[Permission], mut data: Value| {
            data["me"]["permissions"] = json!(Permissions::of(rights));
            data
        };
        let old = |name: &str| {
            let mut direct = direct(name, &["mira", "theo"]);
            direct["permissions"] = json!(Permissions::of(READS));
            direct
        };
        let may = |lists: &Lists, name: &str| {
            let direct = lists.channel(&id(name)).unwrap();
            direct.permissions.has(Permission::SendMessages)
        };
        let mut general = channel("general", "text", 0);
        general["permissions"] = json!(Permissions::of(READS));
        let channels = [general];
        lists.event("access", &with(READS, access(&channels, false)));
        let needs = lists.event("own", &user(true, &[], true));
        let [Need::Directs(round, None)] = needs[..] else {
            panic!("{needs:?}")
        };
        lists.event("direct", &old("d1"));
        // They get a role while the older conversations are on their way.
        lists.event("access", &with(WRITES, access(&channels, false)));
        assert!(may(&lists, "d1"));
        let page = json!({"items": [old("d2"), old("d1")], "next": null});
        lists.more_directs(round, read(&page).unwrap());
        assert!(may(&lists, "d1") && may(&lists, "d2"));
        // A channel can have exceptions, so it has what the server says of it.
        assert!(!may(&lists, "general"));
        // And they lose it again.
        lists.event("access", &with(READS, access(&channels, false)));
        assert!(!may(&lists, "d1") && !may(&lists, "d2"));
    }

    #[test]
    fn rights_are_asked_for_when_nobody_heard_of_them() {
        let with = |rights: &[Permission], channels: &[Value], more: bool| {
            let mut data = access(channels, more);
            data["me"]["permissions"] = json!(Permissions::of(rights));
            data
        };
        let mut lists = joined();
        let all = [channel("a", "text", 0), channel("b", "text", 0)];
        let needs = lists.snapshot(WORKSPACE, &workspace(&[], &all));
        assert!(needs.is_empty(), "{needs:?}");
        lists.event("direct", &direct("d1", &["mira"]));
        let needs = lists.renew();
        let [Need::Channels(round, None)] = needs[..] else {
            panic!("{needs:?}")
        };
        assert!(!lists.has_all_channels(), "nobody knows yet");
        // Said after the question, so the answer can be older.
        let mut renamed = channel("a", "text", 0);
        renamed["name"] = json!("renamed");
        lists.event("channel", &renamed);
        let page = with(&[Permission::SendMessages], &all[..1], true);
        let needs = lists.more_channels(round, read(&page).unwrap());
        assert_eq!(needs, [Need::Channels(round, Some(id("a")))]);
        let may = |lists: &Lists| {
            let me = lists.me().unwrap().permissions;
            let direct = lists.channel(&id("d1")).unwrap().permissions;
            assert_eq!(me, direct);
            me.has(Permission::SendMessages)
        };
        assert!(may(&lists));
        let last = with(&[Permission::SendMessages], &all[1..], false);
        lists.more_channels(round, read(&last).unwrap());
        assert!(lists.has_all_channels());
        assert_eq!(shown(&lists)[1..3], ["renamed", "b"]);

        // What the server says by itself meanwhile is newer than the answer.
        let needs = lists.renew();
        let [Need::Channels(late, None)] = needs[..] else {
            panic!("{needs:?}")
        };
        lists.event("access", &with(&[], &all, false));
        let page = with(&[Permission::SendMessages], &all, false);
        let needs = lists.more_channels(late, read(&page).unwrap());
        assert!(needs.is_empty(), "{needs:?}");
        assert!(!may(&lists));
        lists.lost();
        assert!(lists.renew().is_empty(), "whoever is outside has none");
    }

    #[test]
    fn whoever_is_in_a_private_channel_reads_it_without_seeing_channels() {
        let mut lists = joined();
        let named = |name: &str, rights: &[Permission]| {
            let mut channel = channel(name, "text", 0);
            channel["private"] = json!(true);
            channel["permissions"] = json!(Permissions::of(rights));
            channel
        };
        let channels = [
            named("both", &[Permission::ViewChannel, Permission::ReadHistory]),
            named("history", &[Permission::ReadHistory]),
            named("nothing", &[Permission::ViewChannel]),
        ];
        lists.event("access", &access(&channels, false));
        let readable: Vec<&Id> = lists.readable().map(|channel| &channel.id).collect();
        assert_eq!(readable, [&id("both"), &id("history")]);
        // The server counts nothing in the second one.
        assert_eq!(lists.counted(), BTreeSet::from([id("both")]));
    }

    #[test]
    fn what_changes_while_a_long_list_loads_stays() {
        let mut lists = joined();
        let named = |id: &str, name: &str| {
            let mut channel = channel(id, "text", 0);
            channel["name"] = json!(name);
            channel
        };
        let first = [named("a", "a"), named("b", "b")];
        let needs = lists.event("access", &access(&first, true));
        let [Need::Channels(channels, _)] = needs[..] else {
            panic!("{needs:?}")
        };
        let mut own = user(true, &[], true);
        own["morePreferences"] = json!(true);
        let hidden = |channel: &str, hidden: bool| json!({"channel": channel, "pinnedAt": null, "hidden": hidden});
        own["preferences"] = json!([hidden("a", true)]);
        let needs = lists.event("own", &own);
        let [
            Need::Directs(directs, None),
            Need::Preferences(preferences, Some(after)),
        ] = &needs[..]
        else {
            panic!("{needs:?}")
        };
        assert_eq!(*after, id("a"));

        lists.event("channel", &named("b", "renamed"));
        lists.event("channel", &named("new", "new"));
        let people = ["mira"];
        lists.event("direct", &direct("d3", &people));
        let mut old = direct("d1", &people);
        old["archived"] = json!(true);
        lists.event("direct", &old);
        lists.event("preference", &hidden("a", false));
        lists.event("preference", &hidden("new", true));

        // All of these were read before that.
        let page = access(&[named("c", "c")], false);
        lists.more_channels(channels, read(&page).unwrap());
        let page = json!({"items": [direct("d2", &people), direct("d1", &people)], "next": null});
        lists.more_directs(*directs, read(&page).unwrap());
        assert!(lists.has_all_channels() && lists.remembered().is_none());
        let page = json!({"preferences": [hidden("c", true)], "more": false});
        assert!(
            lists
                .more_preferences(*preferences, read(&page).unwrap())
                .is_empty()
        );
        assert!(lists.remembered().is_none(), "the workspace isn't here yet");
        let names = ["a", "b", "new"].map(|one| lists.title(lists.channel(&id(one)).unwrap()));
        assert_eq!(names, ["a", "renamed", "new"]);
        assert_eq!(lists.recent, [id("d3"), id("d2"), id("d1")]);
        assert!(lists.channel(&id("d1")).unwrap().archived);
        let is_hidden = ["a", "new", "c"].map(|one| lists.is_hidden(&id(one)));
        assert_eq!(is_hidden, [false, true, true]);

        // The next list is newer than all of that, and what is missing in it is gone.
        lists.event("access", &access(&first, false));
        lists.event("own", &user(true, &[], false));
        assert_eq!(shown(&lists), ["# Channels", "a", "b"]);
    }

    #[test]
    fn what_was_kept_is_shown_until_the_server_says_something() {
        let mut lists = Lists::new(id("mira"));
        lists.snapshot(
            "user:mira",
            &user(true, &[direct("d1", &["mira", "theo"])], false),
        );
        assert_eq!(lists.remembered(), None, "the channels aren't here yet");
        let both = [channel("general", "text", 1), channel("secret", "text", 2)];
        lists.snapshot(WORKSPACE, &workspace(&[], &both));
        let theo = read(&person("theo", "Theo Park", None)).unwrap();
        lists.found(&[id("theo")], vec![theo]);
        let text = serde_json::to_string(&lists.remembered().unwrap()).unwrap();
        let kept = || serde_json::from_str::<Remembered>(&text).unwrap();

        let mut next = Lists::new(id("mira"));
        next.remember(kept());
        assert_eq!(shown(&next), shown(&lists));
        assert_eq!(
            (next.name(), next.standing()),
            (Some("Ridgeline"), Standing::Member)
        );
        // A channel can be missing because it is a new one, so nobody may tidy up by this.
        assert!(!next.has_all_channels());
        assert_eq!(next.remembered(), None);
        // The streams are followed all the same, and what someone lost meanwhile goes.
        let needs = next.snapshot("user:mira", &user(true, &[], false));
        assert_eq!(needs[0], Need::Follow(true));
        next.snapshot(WORKSPACE, &workspace(&[], &both[..1]));
        assert_eq!(shown(&next), ["# Channels", "general"]);
        // What the server has said counts more.
        next.remember(kept());
        assert_eq!(shown(&next), ["# Channels", "general"]);

        // Someone who isn't in the workspace any more keeps nothing of it.
        let mut next = Lists::new(id("mira"));
        next.remember(kept());
        let needs = next.snapshot("user:mira", &user(false, &[], false));
        assert_eq!(needs, [Need::Joining]);
        assert!(next.groups().is_empty() && next.name().is_none());
    }

    #[test]
    fn a_long_list_is_read_in_pages_and_a_newer_one_wins() {
        assert!(!Lists::new(id("mira")).has_all_channels());
        let mut lists = joined();
        assert!(!lists.has_all_channels(), "only the conversations are here");
        lists.snapshot(WORKSPACE, &workspace(&[], &[]));
        assert!(lists.has_all_channels());
        let page = |name: &str, more| access(&[channel(name, "text", 0)], more);
        let needs = lists.event("access", &page("a", true));
        let [Need::Channels(first, after)] = &needs[..] else {
            panic!("{needs:?}")
        };
        assert_eq!(*after, Some(id("a")));
        // Nothing half-read is shown.
        assert!(lists.groups().is_empty());
        let needs = lists.event("access", &page("b", true));
        let [Need::Channels(second, _)] = &needs[..] else {
            panic!("{needs:?}")
        };
        let answer = |value| read::<Access>(&value).unwrap();
        assert!(
            lists
                .more_channels(*first, answer(page("old", false)))
                .is_empty()
        );
        assert!(lists.groups().is_empty());
        let more = lists.more_channels(*second, answer(page("c", true)));
        assert_eq!(more, [Need::Channels(*second, Some(id("c")))]);
        assert!(!lists.has_all_channels());
        lists.more_channels(*second, answer(page("d", false)));
        assert!(lists.has_all_channels());
        assert_eq!(shown(&lists), ["# Channels", "b", "c", "d"]);
    }

    #[test]
    fn conversations_are_named_after_the_others_in_them() {
        let mut lists = Lists::new(id("mira"));
        let directs = [
            direct("d1", &["mira", "theo", "ana"]),
            direct("d2", &["mira"]),
        ];
        let needs = lists.snapshot("user:mira", &user(true, &directs, false));
        let wanted = vec![id("theo"), id("ana")];
        assert_eq!(needs, [Need::Follow(true), Need::Names(wanted.clone())]);
        assert_eq!(shown(&lists)[1..], ["…, …", "Just you"]);
        let theo = read(&person("theo", "Theo Park", Some("Theo"))).unwrap();
        lists.found(&wanted, vec![theo]);
        assert_eq!(shown(&lists)[1], "Theo, Former member");
        lists.event("profile", &person("ana", "Ana", None));
        assert_eq!(shown(&lists)[1], "Theo, Ana");
        // Someone who isn't on this screen isn't remembered.
        lists.event("profile", &person("sam", "Sam", None));
        assert!(!lists.names.contains_key(&id("sam")));

        // A pinned one goes first, and a hidden one last.
        let preference = |channel: &str, pinned: Option<i64>, hidden: bool| json!({"channel": channel, "pinnedAt": pinned, "hidden": hidden});
        lists.event("preference", &preference("d2", Some(5), false));
        assert_eq!(shown(&lists)[1..], ["Just you", "Theo, Ana"]);
        assert!(lists.is_pinned(&id("d2")) && !lists.is_pinned(&id("d1")));
        lists.event("preference", &preference("d2", None, true));
        assert_eq!(
            shown(&lists)[1..],
            ["Theo, Ana", "# Hidden and archived", "Just you"]
        );
    }

    #[test]
    fn bots_and_webhooks_keep_their_names_when_they_are_no_members() {
        let mut lists = joined();
        let author = |user: &str, name: &str| Author {
            user: id(user),
            name: name.into(),
        };
        let (bot, gone, hook) = (id("bot_b1"), id("bot_b2"), id("webhook_w1"));
        let all = vec![id("theo"), bot.clone(), gone.clone(), hook.clone()];
        let people = vec![id("theo"), bot.clone(), gone.clone()];
        // A webhook is nobody that the members could have.
        assert_eq!(
            lists.ask_all(all),
            [
                Need::Names(people.clone()),
                Need::Authors(Kind::Webhook, vec![hook.clone()])
            ]
        );
        assert_eq!(lists.called(&hook), "…");
        let helper = read(&person("bot_b1", "Helper", None)).unwrap();
        let needs = lists.found(&people, vec![helper]);
        assert_eq!(needs, [Need::Authors(Kind::Bot, vec![gone.clone()])]);
        let bots = vec![author("bot_b1", "Helper"), author("bot_b2", "Old helper")];
        assert!(lists.answered_authors(Kind::Bot, Some(bots)).is_empty());
        let before = lists.renamed();
        lists.answered_authors(Kind::Webhook, Some(vec![author("webhook_w1", "Deploys")]));
        assert!(lists.renamed() > before);
        let names = [&bot, &gone, &hook].map(|one| lists.called(one).to_owned());
        assert_eq!(names, ["Helper", "Old helper", "Deploys"]);
        assert_eq!(lists.called(&id("theo")), "Former member");
        // Nobody can name one that is no member.
        assert_eq!(lists.people().map(|(id, _)| id).collect::<Vec<_>>(), [&bot]);
        // It can have another name after the connection was away.
        let again = lists.snapshot(PEOPLE, &json!({}));
        let hooks = Need::Authors(Kind::Webhook, vec![hook.clone()]);
        assert!(again.contains(&hooks), "{again:?}");
        assert_eq!(lists.called(&hook), "Deploys", "until the answer is here");
        // Without one, the next message asks again.
        lists.answered_authors(Kind::Webhook, None);
        let next = lists.ask_all(vec![id("webhook_w2")]);
        let both = vec![hook.clone(), id("webhook_w2")];
        assert_eq!(next, [Need::Authors(Kind::Webhook, both)]);
        lists.answered_authors(Kind::Webhook, Some(vec![author("webhook_w1", "Releases")]));
        assert_eq!(lists.called(&hook), "Releases");
        assert_eq!(lists.called(&id("webhook_w2")), "Deleted webhook");
    }

    #[test]
    fn every_name_is_asked_for_once_until_the_connection_starts_over() {
        let mut lists = joined();
        let first = lists.event("direct", &direct("d1", &["mira", "theo"]));
        assert_eq!(first, [Need::Names(vec![id("theo")])]);
        assert!(
            lists
                .event("direct", &direct("d2", &["mira", "theo"]))
                .is_empty()
        );
        lists.found(&[id("theo")], vec![]);
        let again = lists.snapshot(PEOPLE, &json!({}));
        assert_eq!(again, [Need::Names(vec![id("theo")])]);
    }
}
