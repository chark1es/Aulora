//! A workspace as one account sees it: whether it belongs there, and which channels and
//! conversations it has. Three streams keep it current. Whatever the server says about
//! rights replaces what was held before, so a channel that someone lost is gone at once.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Id,
    access::{
        Access, Category, Channel, ChannelKind, Cursor, MemberChange, Page, Preference,
        UserSnapshot, Workspace, WorkspaceSnapshot,
    },
    people::{MAX_LOOKUP, Person},
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::view::Row;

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
    Names(Vec<Id>),
    /// How someone who is outside can get in.
    Joining,
}

#[derive(Default)]
pub struct Lists {
    user: Option<Id>,
    standing: Standing,
    about: Option<Workspace>,
    categories: Vec<Category>,
    channels: BTreeMap<Id, Channel>,
    /// The conversations, newest first.
    recent: Vec<Id>,
    preferences: BTreeMap<Id, Preference>,
    /// `None` for someone who has no name any more.
    names: BTreeMap<Id, Option<String>>,
    /// Names that were asked for.
    asked: BTreeSet<Id>,
    channel_pages: Pages,
    direct_pages: Pages,
    /// Row ids by what the row is for.
    numbers: BTreeMap<String, i64>,
}

/// The pages of a list that arrived so far. A newer list starts another round, and pages
/// of an earlier one no longer count.
#[derive(Default)]
struct Pages {
    round: u32,
    found: Vec<Channel>,
}

impl Pages {
    fn restart(&mut self, found: Vec<Channel>) -> u32 {
        self.round += 1;
        self.found = found;
        self.round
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

    /// Everything that is held for `stream` is replaced.
    pub fn snapshot(&mut self, stream: &str, data: &Value) -> Vec<Need> {
        match stream {
            WORKSPACE => {
                let Some(found) = read::<WorkspaceSnapshot>(data) else {
                    return vec![];
                };
                self.about = Some(found.workspace);
                self.categories = found.categories;
                self.set_access(found.access)
            }
            // Who changed before it is unknown, so ask for everyone again.
            PEOPLE => {
                self.asked.clear();
                let known = self.names.keys().cloned().collect();
                self.ask(known)
            }
            _ => {
                let Some(found) = read::<UserSnapshot>(data) else {
                    return vec![];
                };
                let preferences = found.preferences.into_iter();
                self.preferences = preferences.map(|p| (p.channel.clone(), p)).collect();
                if !found.member {
                    return self.outside();
                }
                let mut needs = self.member();
                if found.more {
                    // These are only the newest.
                    needs.push(Need::Directs(self.direct_pages.restart(vec![]), None));
                } else {
                    self.direct_pages.restart(vec![]);
                    needs.extend(self.settle(found.directs, true));
                }
                needs
            }
        }
    }

    pub fn event(&mut self, kind: &str, data: &Value) -> Vec<Need> {
        // Whatever was on its way when access ended.
        if self.standing != Standing::Member && kind != "access" {
            return vec![];
        }
        match kind {
            "access" => read(data).map_or(vec![], |access| self.set_access(access)),
            "workspace" => {
                self.about = read(data).or(self.about.take());
                vec![]
            }
            "categories" => {
                self.categories = read(data).unwrap_or_default();
                vec![]
            }
            "channel" | "direct" => read(data).map_or(vec![], |channel| self.set_channel(channel)),
            "preference" => {
                if let Some(found) = read::<Preference>(data) {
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
        self.outside()
    }

    pub fn more_channels(&mut self, round: u32, page: Access) -> Vec<Need> {
        if round != self.channel_pages.round {
            return vec![];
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

    pub fn found(&mut self, wanted: &[Id], people: Vec<Person>) {
        // Whoever isn't in the answer has no name here.
        for user in wanted {
            self.names.insert(user.clone(), None);
        }
        for person in people {
            self.meet(person);
        }
    }

    fn meet(&mut self, person: Person) {
        let nickname = person.member.and_then(|member| member.nickname);
        self.names.insert(person.user, nickname.or(person.name));
    }

    fn member(&mut self) -> Vec<Need> {
        if self.standing == Standing::Member {
            return vec![];
        }
        self.standing = Standing::Member;
        vec![Need::Follow(true)]
    }

    fn outside(&mut self) -> Vec<Need> {
        let before = self.standing;
        // An answer that is on its way must not bring anything back.
        self.channel_pages.restart(vec![]);
        self.direct_pages.restart(vec![]);
        *self = Self {
            user: self.user.take(),
            standing: Standing::Outside,
            channel_pages: std::mem::take(&mut self.channel_pages),
            direct_pages: std::mem::take(&mut self.direct_pages),
            numbers: std::mem::take(&mut self.numbers),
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

    /// Takes a complete list, of conversations or of the other channels. What isn't in
    /// it is gone for this person.
    fn settle(&mut self, list: Vec<Channel>, direct: bool) -> Vec<Need> {
        self.channels
            .retain(|_, channel| channel.kind.is_direct() != direct);
        if direct {
            self.recent = list.iter().map(|channel| channel.id.clone()).collect();
        }
        let people = list.iter().flat_map(|channel| channel.people.clone());
        let people = people.collect();
        for channel in list {
            self.channels.insert(channel.id.clone(), channel);
        }
        self.ask(people)
    }

    fn set_channel(&mut self, channel: Channel) -> Vec<Need> {
        if channel.kind.is_direct() && !self.recent.contains(&channel.id) {
            self.recent.insert(0, channel.id.clone());
        }
        let people = channel.people.clone();
        self.channels.insert(channel.id.clone(), channel);
        self.ask(people)
    }

    /// Asks for the names that nobody asked for yet.
    fn ask(&mut self, people: Vec<Id>) -> Vec<Need> {
        let mut wanted = vec![];
        for person in people {
            if self.user.as_ref() != Some(&person) && self.asked.insert(person.clone()) {
                wanted.push(person);
            }
        }
        wanted
            .chunks(MAX_LOOKUP)
            .map(|some| Need::Names(some.to_vec()))
            .collect()
    }

    /// What this person calls a channel: its name, or the others in it.
    pub fn title(&self, channel: &Channel) -> String {
        if let Some(name) = &channel.name {
            return name.clone();
        }
        let others = channel.people.iter();
        let others = others.filter(|person| Some(*person) != self.user.as_ref());
        let names: Vec<&str> = others
            .map(|person| match self.names.get(person) {
                Some(Some(name)) => name,
                Some(None) => "Former member",
                None => "…",
            })
            .collect();
        if names.is_empty() {
            "Just you".into()
        } else {
            names.join(", ")
        }
    }

    /// The list as it is on screen: channels without a category, each category,
    /// conversations, and what is hidden or archived at the end.
    pub fn rows(&mut self) -> Vec<Row> {
        let hidden = |channel: &&Channel| {
            channel.archived
                || self
                    .preferences
                    .get(&channel.id)
                    .is_some_and(|preference| preference.hidden)
        };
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
        let mut groups = vec![("channels".to_owned(), "Channels", within(None))];
        let mut categories: Vec<&Category> = self.categories.iter().collect();
        categories.sort_by_key(|category| (category.position, &category.id));
        for category in categories {
            let key = format!("category {}", category.id);
            groups.push((key, category.name.as_str(), within(Some(&category.id))));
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
        groups.push(("conversations".into(), "Conversations", directs));
        let rest = self.channels.values().filter(hidden).collect();
        groups.push(("hidden".into(), "Hidden and archived", rest));

        let mut found = vec![];
        for (key, title, channels) in groups {
            if channels.is_empty() {
                continue;
            }
            found.push((key, title.to_owned(), String::new(), true));
            for channel in channels {
                let key = format!("channel {}", channel.id);
                found.push((key, self.title(channel), describe(channel), false));
            }
        }
        found
            .into_iter()
            .map(|(key, title, detail, is_heading)| Row {
                id: self.number(key),
                title,
                detail,
                is_heading,
                tap: None,
            })
            .collect()
    }

    fn number(&mut self, key: String) -> i64 {
        let next = self.numbers.len() as i64;
        *self.numbers.entry(key).or_insert(next)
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
pub mod tests {
    use serde_json::json;

    use super::*;

    pub fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    pub fn channel(name: &str, kind: &str, position: i32) -> Value {
        json!({
            "id": name, "kind": kind, "category": null, "name": name, "topic": null,
            "position": position, "private": false, "archived": false, "joined": true,
            "permissions": "0", "people": [],
        })
    }

    pub fn direct(name: &str, people: &[&str]) -> Value {
        let mut direct = channel(name, "dm", 0);
        direct["name"] = Value::Null;
        direct["people"] = json!(people);
        direct
    }

    pub fn access(channels: &[Value], more: bool) -> Value {
        json!({
            "me": {"user": "mira", "owner": false, "nickname": null, "roles": [],
                "timeoutUntil": null, "permissions": "0", "sections": []},
            "channels": channels, "more": more,
        })
    }

    pub fn workspace(categories: &[Value], channels: &[Value]) -> Value {
        json!({
            "workspace": {"id": "w", "name": "Ridgeline", "description": "", "iconSeed": "s",
                "logo": null, "owners": [], "inviteOnly": true, "voiceEnabled": true,
                "videoEnabled": true, "screenShareEnabled": true, "maxCallParticipants": 10,
                "addons": []},
            "roles": [], "categories": categories, "access": access(channels, false),
        })
    }

    pub fn user(member: bool, directs: &[Value], more: bool) -> Value {
        json!({"member": member, "directs": directs, "more": more, "preferences": []})
    }

    pub fn person(user: &str, name: &str, nickname: Option<&str>) -> Value {
        json!({
            "user": user, "name": name, "avatar": null,
            "member": {"user": user, "owner": false, "bot": false, "nickname": nickname,
                "roles": [], "joinedAt": 0, "timeoutUntil": null},
            "presence": {"user": user, "status": "online", "text": null, "version": 1},
        })
    }

    fn shown(lists: &mut Lists) -> Vec<String> {
        let rows = lists.rows();
        rows.iter()
            .map(|row| {
                let mark = if row.is_heading { "# " } else { "" };
                format!("{mark}{}", row.spoken())
            })
            .collect()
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
            shown(&mut lists),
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
        let before = lists.rows();
        lists.event("access", &access(&both[..1], false));
        assert_eq!(
            shown(&mut lists),
            ["# Channels", "general", "# Conversations", "…"]
        );
        // The rows that stay are the same rows.
        assert_eq!(lists.rows()[1].id, before[1].id);

        // Out of the workspace, and nothing is left to read.
        let mut nobody = access(&[], false);
        nobody["me"] = Value::Null;
        let needs = lists.event("access", &nobody);
        assert_eq!(needs, [Need::Follow(false), Need::Joining]);
        assert_eq!(lists.standing(), Standing::Outside);
        assert!(lists.rows().is_empty() && lists.name().is_none());
        // Back in.
        let again = lists.event("access", &access(&both, false));
        assert_eq!(again, [Need::Follow(true)]);
        assert_eq!(lists.rows().len(), 3);
    }

    #[test]
    fn a_long_list_is_read_in_pages_and_a_newer_one_wins() {
        let mut lists = joined();
        let page = |name: &str, more| access(&[channel(name, "text", 0)], more);
        let needs = lists.event("access", &page("a", true));
        let [Need::Channels(first, after)] = &needs[..] else {
            panic!("{needs:?}")
        };
        assert_eq!(*after, Some(id("a")));
        // Nothing half-read is shown.
        assert!(lists.rows().is_empty());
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
        assert!(lists.rows().is_empty());
        let more = lists.more_channels(*second, answer(page("c", true)));
        assert_eq!(more, [Need::Channels(*second, Some(id("c")))]);
        lists.more_channels(*second, answer(page("d", false)));
        assert_eq!(shown(&mut lists), ["# Channels", "b", "c", "d"]);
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
        assert_eq!(shown(&mut lists)[1..], ["…, …", "Just you"]);
        let theo = read(&person("theo", "Theo Park", Some("Theo"))).unwrap();
        lists.found(&wanted, vec![theo]);
        assert_eq!(shown(&mut lists)[1], "Theo, Former member");
        lists.event("profile", &person("ana", "Ana", None));
        assert_eq!(shown(&mut lists)[1], "Theo, Ana");
        // Someone who isn't on this screen isn't remembered.
        lists.event("profile", &person("sam", "Sam", None));
        assert!(!lists.names.contains_key(&id("sam")));

        // A pinned one goes first, and a hidden one last.
        let preference = |channel: &str, pinned: Option<i64>, hidden: bool| json!({"channel": channel, "pinnedAt": pinned, "hidden": hidden});
        lists.event("preference", &preference("d2", Some(5), false));
        assert_eq!(shown(&mut lists)[1..], ["Just you", "Theo, Ana"]);
        lists.event("preference", &preference("d2", None, true));
        assert_eq!(
            shown(&mut lists)[1..],
            ["Theo, Ana", "# Hidden and archived", "Just you"]
        );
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
