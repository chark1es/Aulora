//! The workspace of a server: its categories, channels and conversations with what is unread
//! in them, and the way in for someone who isn't a member yet. A tab shows the list beside
//! one conversation.
pub mod closed;
mod invite;
mod menu;
mod moves;
#[cfg(test)]
mod tests;
mod there;

use self::{closed::Closed, there::There};
use crate::{
    acting::Acting,
    chat::{ChatView, FindView},
    past::{On, PastView, TITLE as PAST},
    people::{People, trouble},
};
use aulora_account::{Account, Entry, Group, GroupKind, Standing};
use aulora_api::{Id, access::ChannelKind, chat::Unread};
use aulora_client_chat::unread::label;
use aulora_desktop_people::{begin, home};
use aulora_feature::{Access, HostAccount as _};
use aulora_ui_gpui::{
    Field,
    features::{Feature, Host, Manifest, Place, Screen},
    kit::{self, Kind},
};
use aulora_workspace::{Restore, Route};
use gpui::{
    AnyElement, AnyView, App, AppContext, ClickEvent, Context, Div, Entity, FocusHandle, Focusable,
    KeyDownEvent, Modifiers, SharedString, Stateful, Subscription, Window, div, prelude::*,
};
use std::{collections::BTreeSet, rc::Rc};

const GONE: &str = "This conversation isn’t here. It may be gone, or you may not see it any more.";
const FOR_YOU: &str = "For you";
const SEARCH: &str = "Search messages";
const EMPTY: &str = "There is nothing here yet that you can see.";

pub struct WorkspaceFeature(pub Entity<People>);

/// The person of this account isn't in the workspace any more. It can have happened while the app
/// was closed, so this needs no tab.
pub fn left(account: u64, cx: &mut App) {
    if let Some(access) = aulora_feature::numbered(account, cx) {
        Closed::of(&access, cx).update(cx, Closed::forget);
    }
}

impl Feature for WorkspaceFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "chat",
            name: "Chat",
            glyph: "chat",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some("Chat".into()),
            Some("channel") => Some("Conversation".into()),
            Some("search") => Some(SEARCH.into()),
            Some("earlier") => Some(PAST.into()),
            Some(_) => None,
        }
    }
    /// The IDs are those of channels, or words that everybody has.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }
    fn destinations(&self, server: &str, cx: &App) -> Vec<(SharedString, Route)> {
        let account = self.0.read(cx).account(server);
        let account = account.filter(|account| account.lapse().is_none());
        let groups = account.map(|account| account.lists.groups());
        let entries = groups
            .into_iter()
            .flatten()
            .flat_map(|group| group.channels);
        let entries = entries.filter_map(|one| Some((one.title.into(), route_to(&one.id)?)));
        let search = self.results().map(|route| (SEARCH.into(), route));
        search.into_iter().chain(entries).collect()
    }
    fn results(&self) -> Option<Route> {
        Route::object("chat", "search", "messages").ok()
    }
    fn search(&self, server: &str, phrase: &str, cx: &mut App) {
        self.0.update(cx, |people, cx| {
            if let Some(number) = people.account(server).map(|account| account.number) {
                people.look_for(number, phrase, cx);
            }
        });
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let object = |kind: &str| route.id().filter(|_| route.kind() == Some(kind));
        let channel = object("channel").and_then(Id::new);
        let people = self.0.clone();
        let find = object("search").map(|_| {
            let (people, host) = (people.clone(), host.clone());
            cx.new(|cx| FindView::new(people, host, cx))
        });
        let past = object("earlier").map(|_| {
            let (people, on) = (people.clone(), On::Tab(host.clone()));
            cx.new(|cx| PastView::new(people, on, cx))
        });
        let view = cx.new(|cx| WorkspaceView::new(people, host, channel, (find, past), cx));
        Rc::new(WorkspaceScreen(view))
    }
}

/// The destination of a channel or conversation.
pub fn route_to(channel: &Id) -> Option<Route> {
    Route::object("chat", "channel", channel.as_str()).ok()
}

struct WorkspaceScreen(Entity<WorkspaceView>);
impl Screen for WorkspaceScreen {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let view = self.0.read(cx);
        let chat = view.chat.as_ref().map(|chat| chat.focus_handle(cx));
        let find = || view.find.as_ref().map(|find| find.focus_handle(cx));
        let past = || view.past.as_ref().map(|past| past.focus_handle(cx));
        chat.or_else(find)
            .or_else(past)
            .unwrap_or_else(|| view.focus.clone())
    }
    fn within(&self, cx: &App) -> Option<Vec<String>> {
        match &self.0.read(cx).chat {
            Some(chat) => chat.read(cx).within(),
            None => Some(vec![]),
        }
    }
    /// The place in a conversation is one of its messages.
    fn show(&self, anchor: &str, cx: &mut App) {
        if let Some(message) = Id::new(anchor) {
            self.0.update(cx, |view, cx| view.go_to(message, cx));
        }
    }
    fn revision(&self, _: &App) -> u64 {
        0
    }
    fn part(&self, focus: Option<&FocusHandle>, cx: &App) -> Option<String> {
        let view = self.0.read(cx);
        let chat = view.chat.as_ref();
        let part = chat.and_then(|chat| chat.read(cx).part(focus, cx));
        if focus == Some(&view.filter.focus_handle(cx)) {
            return Some(format!("{FILTER} {}", part.unwrap_or_default()));
        }
        part
    }
    fn come_back(&self, part: &str, cx: &mut App) {
        self.0.update(cx, |view, cx| {
            let rest = part.strip_prefix(FILTER);
            view.enters_filter = rest.is_some();
            let part = rest.unwrap_or(part).trim();
            view.part = Some(part.to_owned()).filter(|part| !part.is_empty());
            view.go_back(cx);
        });
    }
    fn find(&self, w: &mut Window, cx: &mut App) -> bool {
        let chat = self.0.read(cx).chat.clone();
        chat.is_some_and(|chat| chat.update(cx, |chat, cx| chat.find(w, cx)))
    }
}

struct WorkspaceView {
    people: Entity<People>,
    host: Host,
    /// Nothing on the feature's home.
    channel: Option<Id>,
    /// Its messages, as long as this person may see it.
    chat: Option<Entity<ChatView>>,
    /// The message to show there, once it is open.
    wanted: Option<Id>,
    /// The page for searching, instead of a conversation.
    find: Option<Entity<FindView>>,
    /// The same for what the 1.x app has left.
    past: Option<Entity<PastView>>,
    /// The title that the tab has.
    named: SharedString,
    focus: FocusHandle,
    filter: Field,
    invite: Field,
    preview: invite::Preview,
    /// Groups that someone closed. Nothing until the account is here.
    closed: Option<(u64, Entity<Closed>, Subscription)>,
    /// Who is there, beside the names.
    there: Option<There>,
    menu: Option<menu::Shown>,
    /// Where someone was before the window closed, until that is there again.
    part: Option<String>,
    enters_filter: bool,
    moves: moves::Moves,
    acting: Acting,
    _follows: Vec<Subscription>,
}

/// What a menu in the list is about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Of {
    Channel(Id),
    Group(GroupKind),
}

/// The field over the list, for [`Screen::part`].
const FILTER: &str = "filter";

/// Where a click opens something.
pub fn place_of(event: &ClickEvent, cx: &App) -> Place {
    let modifiers = event.modifiers();
    if modifiers.secondary(cx) {
        Place::NewTab
    } else if modifiers.shift {
        Place::OtherPane
    } else {
        Place::Here
    }
}

/// How a row is read out, with what waits there and what else its signs say.
fn spoken(entry: &Entry, unread: Option<&Unread>, signs: &[String]) -> SharedString {
    let title = &entry.title;
    let detail = match entry.detail.as_str() {
        "" => String::new(),
        detail => format!(", {detail}"),
    };
    let waits = match unread.map(for_you) {
        Some(0) if unread.is_some_and(|unread| unread.unread > 0) => ", unread".to_owned(),
        None | Some(0) => String::new(),
        Some(1) => ", 1 mention".to_owned(),
        Some(many) => format!(", {many} mentions"),
    };
    let signs: String = signs.iter().map(|sign| format!(", {sign}")).collect();
    format!("{title}{waits}{detail}{signs}").into()
}

/// Mentions, and threads with one, as in the server's own badge.
fn for_you(unread: &Unread) -> u32 {
    unread.mentions + unread.threads
}

/// Whether it has channels, whose order is the same for everybody.
fn is_shared(kind: &GroupKind) -> bool {
    matches!(kind, GroupKind::Channels | GroupKind::Category(_))
}

/// Names a group for as long as it is there, also after it got another name.
fn key_of(group: &GroupKind) -> String {
    match group {
        GroupKind::Channels => "channels".into(),
        GroupKind::Category(id) => format!("category.{id}"),
        GroupKind::Conversations => "conversations".into(),
        GroupKind::Hidden => "hidden".into(),
    }
}

/// The groups with only what has the phrase in its name.
fn matching(groups: Vec<Group>, phrase: &str) -> Vec<Group> {
    let phrase = phrase.trim().to_lowercase();
    if phrase.is_empty() {
        return groups;
    }
    let groups = groups.into_iter().map(|mut group| {
        let has = |entry: &Entry| entry.title.to_lowercase().contains(&phrase);
        group.channels.retain(has);
        group
    });
    groups.filter(|group| !group.channels.is_empty()).collect()
}

/// What someone outside reads about getting in.
fn way_in(account: &Account) -> String {
    let found = account.joining.as_ref();
    if found.is_some_and(|found| found.banned) {
        return "This account can’t join. Ask an owner of the workspace.".into();
    }
    let mut text = "You’re signed in, but not in this workspace yet. Paste the invite that you \
                    got, as a link or a code."
        .to_owned();
    if let Some(found) = found.filter(|found| found.allowlisted && !found.email_verified) {
        let address = found.email_hint.as_deref().unwrap_or("your address");
        text += &format!(
            " Without an invite, {address} may join once it is confirmed. You can do that in a \
             browser."
        );
    }
    text
}

/// Whether the workspace takes this account without an invite.
fn is_open(account: &Account) -> bool {
    let found = account.joining.as_ref().filter(|found| !found.banned);
    found.is_some_and(|found| !found.invite_only || found.allowlisted && found.email_verified)
}

impl WorkspaceView {
    fn new(
        people: Entity<People>,
        host: Host,
        channel: Option<Id>,
        (find, past): (Option<Entity<FindView>>, Option<Entity<PastView>>),
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = Field::line(
            host.control_id("workspace.filter"),
            "Filter conversations",
            cx,
        )
        .placeholder("Filter conversations", cx);
        let invite = Field::line(host.control_id("workspace.invite"), "Invite", cx);
        // The shell opens the screen, and can't be asked until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.settle(cx));
        });
        let mut follows = vec![
            cx.observe(&people, |this, _, cx| {
                this.settle(cx);
                cx.notify();
            }),
            filter.observe(cx, |this: &mut Self, cx| {
                this.look(cx);
                cx.notify();
            }),
        ];
        follows.push(invite.observe(cx, |this: &mut Self, cx| this.look_at_invite(cx)));
        // What is muted can change.
        let alerts = aulora_for_you::model(cx);
        follows.extend(alerts.map(|alerts| cx.observe(&alerts, |_, _, cx| cx.notify())));
        cx.on_release(|this, cx| this.look_away(cx)).detach();
        Self {
            _follows: follows,
            people,
            host,
            channel,
            chat: None,
            wanted: None,
            find,
            past,
            named: SharedString::default(),
            focus: cx.focus_handle().tab_stop(true),
            filter,
            invite,
            preview: invite::Preview::default(),
            closed: None,
            there: None,
            menu: None,
            part: None,
            enters_filter: false,
            moves: moves::Moves::default(),
            acting: Acting::default(),
        }
    }

    fn account<'a>(&self, cx: &'a App) -> Option<&'a Account> {
        let id = self.host.server(cx)?;
        self.people.read(cx).account(&id)
    }

    fn entry(&self, cx: &App) -> Option<Entry> {
        let channel = self.channel.as_ref()?;
        let groups = self.account(cx)?.lists.groups();
        let mut entries = groups.into_iter().flat_map(|group| group.channels);
        entries.find(|entry| entry.id == *channel)
    }

    /// Follows what the account has now.
    fn settle(&mut self, cx: &mut Context<Self>) {
        self.name_tab(cx);
        self.attach(cx);
        self.look(cx);
        let there = self.channel.clone().filter(|channel| {
            let account = self.account(cx);
            account.is_some_and(|account| account.lists.channel(channel).is_some())
        });
        let number = self.account(cx).map(|account| account.number);
        let wanted = there.zip(number);
        // Someone who signed in again has another account number.
        let shown = self.chat.as_ref().map(|chat| {
            let chat = chat.read(cx);
            (chat.channel.clone(), chat.number)
        });
        if shown == wanted {
            return;
        }
        self.chat = wanted.map(|(channel, number)| {
            let (people, host) = (self.people.clone(), self.host.clone());
            cx.new(|cx| ChatView::new(people, host, number, channel, cx))
        });
        if self.chat.is_some()
            && let Some(message) = self.wanted.take()
        {
            self.go_to(message, cx);
        }
        self.go_back(cx);
    }

    /// The next frame does the rest for the field over the list.
    fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = &self.chat
            && let Some(part) = self.part.take()
        {
            chat.update(cx, |chat, cx| chat.come_back(&part, cx));
        }
        cx.notify();
    }

    /// What all tabs of the account share.
    fn attach(&mut self, cx: &mut Context<Self>) {
        let access = self.host.account(cx);
        let now = access.as_ref().map(Access::number);
        if self.closed.as_ref().map(|(number, ..)| *number) == now {
            return;
        }
        self.look_away(cx);
        self.menu = None;
        self.moves = moves::Moves::default();
        self.closed = access.map(|access| {
            self.there = Some(There::new(&access, cx));
            let closed = Closed::of(&access, cx);
            let follows = cx.observe(&closed, |this, _, cx| {
                this.look(cx);
                cx.notify();
            });
            (access.number(), closed, follows)
        });
    }

    /// The groups in the order of the list, and whether each is open. Whoever looks for
    /// something finds it in closed ones, too.
    fn groups(&self, account: &Account, cx: &App) -> Vec<(Group, bool)> {
        let phrase = self.filter.value(cx);
        let searches = !phrase.trim().is_empty();
        let closed = self.closed.as_ref().map(|(_, closed, _)| closed.read(cx));
        let is_closed = |group: &Group| {
            let key = key_of(&group.kind);
            closed.map_or_else(
                || closed::at_first().contains(&key),
                |closed| closed.has(&key),
            )
        };
        let mut groups = matching(account.lists.groups(), &phrase);
        if self.orders(cx) {
            groups = self.ordered(account, groups);
        }
        groups
            .into_iter()
            .map(|group| {
                let open = searches || !is_closed(&group);
                (group, open)
            })
            .collect()
    }

    /// The channels that are muted now.
    fn muted(&self, account: &Account, cx: &App) -> BTreeSet<Id> {
        let alerts = aulora_for_you::model(cx);
        let muted = alerts.map(|alerts| alerts.read(cx).muted(account.number, cx));
        muted.unwrap_or_default()
    }

    fn turn(&mut self, group: &GroupKind, cx: &mut Context<Self>) {
        let Some((_, closed, _)) = &self.closed else {
            return;
        };
        let categories = self.account(cx).map(|account| account.lists.categories());
        let categories = categories.unwrap_or_default().iter();
        let there: Vec<String> = categories
            .map(|one| key_of(&GroupKind::Category(one.id.clone())))
            .collect();
        let is_there = |key: &str| {
            !key.starts_with("category.") || there.iter().any(|category| category == key)
        };
        let key = key_of(group);
        closed.update(cx, |closed, cx| closed.turn(&key, is_there, cx));
    }

    /// For a link to a message, or a result of the search.
    fn go_to(&mut self, message: Id, cx: &mut Context<Self>) {
        match &self.chat {
            Some(chat) => chat.update(cx, |chat, cx| chat.go_to(message, cx)),
            None => self.wanted = Some(message),
        }
    }

    /// The tab has the name of what it shows, also after that changed.
    fn name_tab(&mut self, cx: &mut Context<Self>) {
        let title = match (&self.channel, self.entry(cx)) {
            (Some(_), Some(entry)) => entry.title.into(),
            // Its name is no longer this person's to see.
            (Some(_), None) => "Conversation".into(),
            (None, _) if self.find.is_some() => SEARCH.into(),
            (None, _) if self.past.is_some() => PAST.into(),
            (None, _) => "Chat".into(),
        };
        if title != self.named {
            self.named = title;
            let (host, title) = (self.host.clone(), self.named.clone());
            // The shell can be what is changing.
            cx.defer(move |cx| host.set_title(title, cx));
        }
    }

    fn go(&self, channel: &Id, event: &ClickEvent, w: &mut Window, cx: &mut App) {
        let place = place_of(event, cx);
        if let Some(route) = route_to(channel) {
            self.host.open(&route, place, w, cx);
        }
    }

    fn join(&mut self, with_invite: bool, cx: &mut Context<Self>) {
        let Some(number) = self.account(cx).map(|account| account.number) else {
            return;
        };
        let invite = self.invite.value(cx);
        self.people.update(cx, |people, cx| {
            people.join(number, with_invite.then_some(&*invite), cx);
        });
    }

    fn row(
        &self,
        account: &Account,
        entry: Entry,
        muted: &BTreeSet<Id>,
        moves: Option<moves::Spot>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let id = self.host.control_id(&format!("workspace.{}", entry.id));
        let unread = account.unread(&entry.id);
        let is_muted = muted.contains(&entry.id);
        let own = account.lists.channel(&entry.id);
        let look = kit::Row {
            chosen: self.channel.as_ref() == Some(&entry.id),
            // Whoever muted it doesn't want to be drawn there by anything but a mention.
            strong: !is_muted && unread.is_some_and(|unread| unread.unread > 0),
            count: unread.map_or(0, for_you),
        };
        let people = self.people.read(cx);
        let call = people.calls().of(account.number).and_then(|calls| {
            let mut live = calls.live();
            live.find(|call| call.channel.as_ref() == Some(&entry.id))
        });
        let mut signs = vec![];
        let there = self.there.as_ref();
        let (lead, state) = there::lead(there, account, own, &entry.title, colors, cx);
        signs.extend(state);
        signs.extend(call.map(there::spoken));
        if is_muted {
            signs.push("muted".to_owned());
        }
        let spoken = spoken(&entry, unread, &signs);
        let is_voice = own.is_some_and(|own| own.kind == ChannelKind::Voice);
        let inside = call.filter(|_| is_voice);
        let inside = inside.map(|call| there::inside(there, account, call, &self.host, cx));
        let channel = entry.id.clone();
        let title: SharedString = entry.title.into();
        let row = kit::led(colors, id, lead, title.clone(), spoken, look)
            // Whoever is in a voice channel is below it.
            .when(call.is_some() && !is_voice, |x| {
                x.child(kit::sign(colors, "headphones", 4))
            })
            .when(is_muted, |x| x.child(kit::sign(colors, "bell-off", 4)))
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                this.go(&channel, event, w, cx);
            }));
        let of = Of::Channel(entry.id);
        let row = match moves {
            Some(spot) => self.movable(row, account.number, of.clone(), title, spot, cx),
            None => row,
        };
        let row = self.with_menu(row, of, cx);
        match inside {
            Some(inside) => div()
                .flex()
                .flex_col()
                .flex_none()
                .child(row)
                .child(inside)
                .into_any_element(),
            None => row,
        }
    }

    /// A button to one of the pages about people.
    fn way(
        &self,
        name: &str,
        words: &'static str,
        route: fn() -> Option<Route>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = self.host.control_id(&format!("workspace.{name}"));
        kit::button(self.host.colors(cx), id, words, Kind::Other, true)
            .px_2()
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                if let Some(route) = route() {
                    this.host.open(&route, place_of(event, cx), w, cx);
                }
            }))
    }

    /// The way to everything that waits. It is always there, so that the list doesn't jump.
    fn for_you(&self, account: &Account, cx: &Context<Self>) -> Stateful<Div> {
        let count = self.people.read(cx).waiting(account).for_you;
        let spoken = match count {
            0 => FOR_YOU.to_owned(),
            count => format!("{FOR_YOU}, {} waiting", label(count)),
        };
        let look = kit::Row {
            count,
            ..kit::Row::default()
        };
        let id = self.host.control_id("workspace.page.for-you");
        kit::row(self.host.colors(cx), id, FOR_YOU, spoken, look).on_click(cx.listener(
            |this, event: &ClickEvent, w, cx| {
                if let Some(route) = aulora_for_you::route() {
                    this.host.open(&route, place_of(event, cx), w, cx);
                }
            },
        ))
    }

    fn list(&self, account: &Account, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(&format!("workspace.{name}"));
        let phrase = self.filter.value(cx);
        let groups = self.groups(account, cx);
        let muted = self.muted(account, cx);
        let nothing = groups.is_empty().then(|| {
            let words = if phrase.trim().is_empty() {
                EMPTY
            } else {
                "Nothing here has that in its name."
            };
            // It appears while someone types in the field above it.
            kit::status(colors, id("nothing"), words, false).text_size(kit::small())
        });
        let named = FOR_YOU
            .to_lowercase()
            .contains(&phrase.trim().to_lowercase());
        let for_you = named.then(|| self.for_you(account, cx));
        let orders = self.orders(cx);
        let last = groups.iter().rposition(|(group, _)| is_shared(&group.kind));
        let groups = groups.into_iter().enumerate().map(|(at, (group, open))| {
            let orders = orders && is_shared(&group.kind);
            let category = match &group.kind {
                GroupKind::Category(id) => Some(id.clone()),
                _ => None,
            };
            let first = group.channels.first().map(|entry| entry.id.clone());
            let rows = group.channels.into_iter().filter(|_| open);
            let rows: Vec<_> = rows
                .map(|entry| {
                    let spot = moves::Spot::Row(category.clone(), entry.id.clone());
                    self.row(account, entry, &muted, orders.then_some(spot), cx)
                })
                .collect();
            let kind = group.kind.clone();
            let title: SharedString = group.title.into();
            let head = kit::fold(colors, id(&key_of(&kind)), title.clone(), open)
                .on_click(cx.listener(move |this, _, _, cx| this.turn(&kind, cx)));
            let of = Of::Group(group.kind);
            let head = if orders {
                let spot = moves::Spot::Head(category.clone(), first);
                self.movable(head, account.number, of.clone(), title, spot, cx)
            } else {
                head
            };
            let head = self.with_menu(head, of, cx);
            let end = orders.then(|| self.end_of(account.number, category, Some(at) == last, cx));
            div()
                .flex()
                .flex_col()
                .child(head)
                .children(rows)
                .children(end)
        });
        let groups: Vec<_> = groups.collect();
        let past = self.people.read(cx).past_work(Some(account.number)).len();
        let past = (past > 0).then(|| {
            let words = format!("{PAST} ({past})");
            kit::button(colors, id("earlier"), words, Kind::Other, true)
                .whitespace_normal()
                .on_click(cx.listener(|this, event: &ClickEvent, w, cx| {
                    if let Ok(route) = Route::object("chat", "earlier", "unsent") {
                        this.host.open(&route, place_of(event, cx), w, cx);
                    }
                }))
        });
        let refused = self.acting.refused.clone();
        let refused = refused.map(|words| {
            kit::status(colors, id("refused"), words, true)
                .mt_2()
                .text_size(kit::small())
        });
        kit::side_list(colors, id("list"), "Conversations")
            .child(
                div()
                    .flex()
                    .gap_2()
                    .mb_2()
                    .child(self.way("new", "New conversation", begin, cx))
                    .child(self.way("people", "People", home, cx)),
            )
            .child(self.filter.show_bare(colors, w, cx))
            .children(refused)
            .children(for_you)
            .children(past)
            .children(nothing)
            .children(groups)
    }

    /// For someone who is signed in, and not in the workspace.
    fn outside(&self, account: &Account, w: &Window, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(&format!("workspace.{name}"));
        let found = account.joining.as_ref();
        let banned = found.is_some_and(|found| found.banned);
        let title = found.map_or("Join the workspace".to_owned(), |found| {
            format!("Join {}", found.workspace)
        });
        let busy = account.is_joining();
        let status = if busy {
            Some(kit::status(colors, id("status"), "Joining…", false))
        } else {
            let problem = account.problem.clone();
            problem.map(|words| kit::status(colors, id("status"), words, true))
        };
        let button = |name: &str, words: &'static str, kind: Kind, with_invite: bool| {
            kit::button(colors, id(name), words, kind, !busy).when(!busy, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.join(with_invite, cx)))
            })
        };
        let preview = self.preview.words.clone();
        let preview = preview.map(|(bad, words)| kit::status(colors, id("preview"), words, bad));
        let column = kit::column()
            .child(kit::title(id("title"), title))
            .child(kit::paragraph(id("way"), way_in(account)))
            .children(status)
            .when(!banned, |x| {
                x.child(self.invite.show(colors, w, cx))
                    .children(preview)
                    .child(button("join", "Join with an invite", Kind::Main, true))
            })
            .when(is_open(account), |x| {
                x.child(button("enter", "Join without one", Kind::Other, false))
            });
        kit::page(id("outside"), "Join the workspace")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(column)
            .into_any_element()
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let plain = stroke.modifiers == Modifiers::default() && !event.is_held;
        let busy = self.account(cx).is_some_and(Account::is_joining);
        if plain && !busy && stroke.key == "enter" && self.invite.focus_handle(cx).is_focused(w) {
            self.join(true, cx);
            cx.stop_propagation();
        }
    }

    /// Beside the list.
    fn conversation(&self, account: &Account, cx: &Context<Self>) -> AnyElement {
        if let Some(chat) = &self.chat {
            return chat.clone().into_any_element();
        }
        if let Some(find) = &self.find {
            return find.clone().into_any_element();
        }
        if let Some(past) = &self.past {
            return past.clone().into_any_element();
        }
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(&format!("workspace.{name}"));
        let page = kit::page(id("conversation"), self.named.clone()).track_focus(&self.focus);
        let trouble = trouble(account);
        let trouble = trouble.map(|words| kit::status(colors, id("link"), words, false));
        let column = if self.channel.is_some() {
            kit::column().child(kit::paragraph(id("gone"), GONE))
        } else {
            kit::column()
                .child(kit::title(
                    id("title"),
                    self.people.read(cx).name_of(account),
                ))
                .child(kit::paragraph(
                    id("choose"),
                    "Choose a conversation from the list.",
                ))
        };
        page.child(column.children(trouble)).into_any_element()
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_member = |account: &Account| account.lists.standing() == Standing::Member;
        if self.enters_filter && self.account(cx).is_some_and(is_member) {
            self.enters_filter = false;
            w.focus(&self.filter.focus_handle(cx), cx);
        }
        // The tab was chosen before its conversation was here.
        if self.focus.is_focused(w)
            && let Some(chat) = &self.chat
        {
            w.focus(&chat.focus_handle(cx), cx);
        }
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(&format!("workspace.{name}"));
        let waits = |words: SharedString| {
            kit::page(id("waits"), "Workspace")
                .track_focus(&self.focus)
                .child(kit::column().child(kit::status(colors, id("status"), words, false)))
                .into_any_element()
        };
        let Some(account) = self.account(cx) else {
            return waits("Nobody is signed in here.".into());
        };
        match account.lists.standing() {
            Standing::Unknown => {
                let status = account.status().map(|status| status.message());
                waits(status.unwrap_or("Loading…").into())
            }
            Standing::Outside => self.outside(account, w, cx),
            Standing::Member => div()
                .flex()
                .size_full()
                .child(self.list(account, w, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.conversation(account, cx)),
                )
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod rows {
    use super::*;

    fn entry(title: &str, detail: &str) -> Entry {
        Entry {
            id: Id::new(title).unwrap(),
            title: title.into(),
            detail: detail.into(),
        }
    }
    fn unread(unread: u32, mentions: u32, threads: u32) -> Unread {
        Unread {
            channel: Id::new("c").unwrap(),
            read: 0,
            unread,
            mentions,
            mass_mentions: 0,
            threads,
            last_at: None,
            last_seq: None,
            last_author: None,
            cursor: 0,
        }
    }

    #[test]
    fn a_row_says_what_waits_there() {
        let general = entry("general", "");
        for (counts, words) in [
            (None, "general"),
            (Some(unread(0, 0, 0)), "general"),
            (Some(unread(3, 0, 0)), "general, unread"),
            (Some(unread(3, 1, 0)), "general, 1 mention"),
            (Some(unread(3, 1, 2)), "general, 3 mentions"),
        ] {
            assert_eq!(spoken(&general, counts.as_ref(), &[]), words);
        }
        let leads = entry("leads", "Private");
        assert_eq!(
            spoken(&leads, Some(&unread(1, 0, 0)), &["muted".into()]),
            "leads, unread, Private, muted"
        );
    }

    #[test]
    fn the_filter_leaves_no_empty_group() {
        let group = |kind, names: &[&str]| Group {
            kind,
            title: "Group".into(),
            channels: names.iter().map(|name| entry(name, "")).collect(),
        };
        let groups = vec![
            group(GroupKind::Channels, &["general", "maps"]),
            group(GroupKind::Conversations, &["Theo"]),
        ];
        assert_eq!(matching(groups.clone(), " "), groups);
        let found = matching(groups, " MAP");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].channels, [entry("maps", "")]);
    }

    #[test]
    fn a_channel_has_a_link_of_its_own() {
        let route = route_to(&Id::new("0198-a_b").unwrap()).unwrap();
        assert_eq!(route.to_string(), "chat/channel/0198-a_b");
    }
}
