//! The order of channels and categories, for whoever may change it: with the mouse, or with
//! "Move up" and "Move down" in the menu of a row.
use super::{Of, WorkspaceView, is_shared, key_of};
use aulora_account::{Account, Entry, Group, GroupKind};
use aulora_api::{
    Id,
    access::{ArrangeCategories, Channel, MoveChannel},
};
use aulora_client_chat::order::{self, Move, apply, place_category, step_category, step_channel};
use aulora_feature::HostAccount as _;
use aulora_tokens::Palette;
use aulora_ui_gpui::{MenuEntry, kit};
use gpui::{Context, SharedString, Stateful, Window, div, prelude::*};
use std::{collections::BTreeMap, time::Duration};

const OFFLINE: &str = "You’re offline, and the order can only be changed with a connection.";
/// The server's own order comes right after its answer. Until then the list stays as it is.
const SETTLE: Duration = Duration::from_secs(2);

/// What is on its way, in its order.
#[derive(Default)]
pub(super) struct Moves {
    all: Vec<(u64, Move)>,
    last: u64,
}

/// A row that somebody pulls.
struct Pulled {
    account: u64,
    of: Of,
}

/// It, under the pointer.
struct Ghost(SharedString, &'static Palette);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(kit::space(60))
            .px_2()
            .py_1()
            .rounded(kit::space(1))
            .bg(kit::color(self.1.surface_3))
            .border_1()
            .border_color(kit::color(self.1.accent))
            .text_color(kit::color(self.1.text))
            .truncate()
            .child(self.0.clone())
    }
}

/// Where something can be let go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Spot {
    /// The heading of a category, or of the channels that have none, with its first row.
    Head(Option<Id>, Option<Id>),
    /// The row of this channel, in this category.
    Row(Option<Id>, Id),
    /// Below the last row. True for the last one of the categories.
    End(Option<Id>, bool),
}

/// Nothing if it can't go there, or is there already.
fn change(groups: &[order::Group], of: &Of, spot: &Spot) -> Option<Move> {
    match (of, spot) {
        (Of::Channel(channel), spot) => {
            let (category, before) = match spot {
                Spot::Head(category, first) => (category, first.as_ref()),
                Spot::Row(category, before) => (category, Some(before)),
                Spot::End(category, _) => (category, None),
            };
            (before != Some(channel)).then(|| Move::Channel {
                channel: channel.clone(),
                category: category.clone(),
                before: before.cloned(),
            })
        }
        (Of::Group(GroupKind::Category(own)), Spot::Head(Some(before), _)) => {
            (before != own).then(|| place_category(groups, own, Some(before)))
        }
        (Of::Group(GroupKind::Category(own)), Spot::End(_, true)) => {
            Some(place_category(groups, own, None))
        }
        _ => None,
    }
}

/// All channels in their categories, also those that the list doesn't show.
fn arranged(account: &Account, moves: &Moves) -> Vec<order::Group> {
    let mut categories = account.lists.categories().to_vec();
    categories.sort_by_key(|one| (one.position, one.id.clone()));
    let mut channels: Vec<&Channel> = account.lists.channels().collect();
    channels.retain(|channel| !channel.kind.is_direct());
    channels.sort_by_key(|channel| (channel.position, &channel.id));
    let known = |id: &Id| categories.iter().any(|one| one.id == *id);
    let within = |category: Option<&Id>| -> Vec<Channel> {
        let own = channels.iter().filter(|channel| {
            let place = channel.category.as_ref().filter(|id| known(id));
            place == category
        });
        own.map(|channel| (*channel).clone()).collect()
    };
    let mut groups = vec![(None, within(None))];
    for category in &categories {
        groups.push((Some(category.clone()), within(Some(&category.id))));
    }
    for (_, change) in &moves.all {
        apply(&mut groups, change);
    }
    groups
}

/// The groups of the list in the order that they have now. Empty categories are there too,
/// because something can go into them.
fn in_order(order: Vec<order::Group>, groups: Vec<Group>) -> Vec<Group> {
    let (shared, rest): (Vec<_>, Vec<_>) =
        groups.into_iter().partition(|group| is_shared(&group.kind));
    let entries = shared.into_iter().flat_map(|group| group.channels);
    let mut entries: BTreeMap<Id, Entry> = entries.map(|entry| (entry.id.clone(), entry)).collect();
    let shared = order.into_iter().map(|(category, held)| {
        let channels = held.iter().filter_map(|one| entries.remove(&one.id));
        let channels = channels.collect();
        match category {
            Some(category) => Group {
                kind: GroupKind::Category(category.id),
                title: category.name,
                channels,
            },
            None => Group {
                kind: GroupKind::Channels,
                title: "Channels".into(),
                channels,
            },
        }
    });
    let shared: Vec<_> = shared.collect();
    shared.into_iter().chain(rest).collect()
}

impl WorkspaceView {
    /// Whether this person may, and sees the whole list and not only what they look for.
    pub(super) fn orders(&self, cx: &gpui::App) -> bool {
        let server = self.host.server(cx);
        let may = server.and_then(|server| aulora_settings_desktop::channels(&server, cx));
        may.is_some() && self.filter.value(cx).trim().is_empty()
    }

    pub(super) fn ordered(&self, account: &Account, groups: Vec<Group>) -> Vec<Group> {
        in_order(arranged(account, &self.moves), groups)
    }

    /// Shows it at once, and tells the server.
    fn go_to_place(&mut self, change: Move, cx: &mut Context<Self>) {
        self.acting.refused = None;
        cx.notify();
        let access = self.host.account(cx);
        let Some(access) = access.filter(|access| access.is_online(cx)) else {
            self.acting.refused = Some(OFFLINE.into());
            return;
        };
        let sent = match &change {
            Move::Channel {
                channel,
                category,
                before,
            } => access.change(
                &MoveChannel {
                    channel: channel.clone(),
                    category: category.clone(),
                    before: before.clone(),
                },
                cx,
            ),
            Move::Categories(order) => {
                let categories = order.clone();
                access.change(&ArrangeCategories { categories }, cx)
            }
        };
        self.moves.last += 1;
        let own = self.moves.last;
        self.moves.all.push((own, change));
        self.host.announce("Moved", cx);
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            if result.is_ok() {
                cx.background_executor().timer(SETTLE).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.moves.all.retain(|(id, _)| *id != own);
                if let Err(failure) = result {
                    this.acting.refused = Some(failure.message.into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One place up and down, as far as there is one.
    pub(super) fn steps(&self, account: &Account, of: &Of, cx: &Context<Self>) -> Vec<MenuEntry> {
        if !self.orders(cx) {
            return vec![];
        }
        let groups = arranged(account, &self.moves);
        let lists = &account.lists;
        let listed = |one: &Channel| !one.archived && !lists.is_hidden(&one.id);
        let each = [("Move up", false), ("Move down", true)];
        let steps = each.into_iter().filter_map(|(words, down)| {
            let change = match of {
                Of::Channel(channel) => step_channel(&groups, channel, down, listed)?,
                Of::Group(GroupKind::Category(id)) => step_category(&groups, id, down)?,
                Of::Group(_) => return None,
            };
            let view = cx.weak_entity();
            Some(MenuEntry::new(words, move |_, cx| {
                let change = change.clone();
                let _ = view.update(cx, |this, cx| this.go_to_place(change, cx));
            }))
        });
        steps.collect()
    }

    /// Lets somebody pull this row, and let go of another one here.
    pub(super) fn movable(
        &self,
        row: Stateful<gpui::Div>,
        account: u64,
        of: Of,
        title: SharedString,
        spot: Spot,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let colors = self.host.colors(cx);
        let name = match &of {
            Of::Channel(channel) => format!("moves.{channel}"),
            Of::Group(kind) => format!("moves.{}", key_of(kind)),
        };
        let row = row.debug_selector(move || name.clone());
        let row = self.takes(row, account, spot, cx);
        // Those without a category have no place of their own.
        if of == Of::Group(GroupKind::Channels) {
            return row;
        }
        row.on_drag(Pulled { account, of }, move |_, _, _, cx| {
            let title = title.clone();
            cx.new(|_| Ghost(title, colors))
        })
    }

    /// Lets somebody let go of a row here. A line above says where it would go.
    fn takes(
        &self,
        place: Stateful<gpui::Div>,
        account: u64,
        spot: Spot,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let accent = kit::color(self.host.colors(cx).accent);
        let (own, dropped) = (spot.clone(), spot);
        place
            .can_drop(move |pulled, _, _| {
                let pulled = pulled.downcast_ref::<Pulled>();
                pulled.is_some_and(|pulled| {
                    pulled.account == account && change(&[], &pulled.of, &own).is_some()
                })
            })
            .drag_over::<Pulled>(move |x, _, _, _| x.border_t_2().border_color(accent))
            .on_drop(cx.listener(move |this, pulled: &Pulled, _, cx| {
                let account = this.account(cx).filter(|own| own.number == pulled.account);
                let groups = account.map(|account| arranged(account, &this.moves));
                let change = groups.and_then(|groups| change(&groups, &pulled.of, &dropped));
                if let Some(change) = change {
                    this.go_to_place(change, cx);
                }
            }))
    }

    /// The place below the last row of a group.
    pub(super) fn end_of(
        &self,
        account: u64,
        category: Option<Id>,
        last: bool,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let name = category.as_ref().map_or("channels", Id::as_str);
        let id = self.host.control_id(&format!("workspace.end.{name}"));
        let place = div().id(id).flex_none().w_full().h(kit::space(2));
        self.takes(place, account, Spot::End(category, last), cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::access::Category;
    use serde_json::json;

    fn id(name: &str) -> Id {
        Id::new(name).unwrap()
    }

    /// `a b | trails: c | huts:`
    fn order() -> Vec<order::Group> {
        let channel = |name: &str, category: Option<&str>| -> Channel {
            let mut one = aulora_account::fixtures::channel(name, "text", 0);
            one["category"] = json!(category);
            serde_json::from_value(one).unwrap()
        };
        let category = |name: &str| Category {
            id: id(name),
            name: name.into(),
            position: 0,
        };
        vec![
            (None, vec![channel("a", None), channel("b", None)]),
            (Some(category("trails")), vec![channel("c", Some("trails"))]),
            (Some(category("huts")), vec![]),
        ]
    }

    #[test]
    fn a_row_goes_where_somebody_lets_go_of_it() {
        let channel = |name: &str| Of::Channel(id(name));
        let category = |name: &str| Of::Group(GroupKind::Category(id(name)));
        let to = |of: &Of, spot: &Spot| change(&order(), of, spot);
        let goes = |name: &str, into: Option<&str>, before: Option<&str>| {
            Some(Move::Channel {
                channel: id(name),
                category: into.map(id),
                before: before.map(id),
            })
        };
        let row = |into: Option<&str>, name: &str| Spot::Row(into.map(id), id(name));
        assert_eq!(
            to(&channel("b"), &row(None, "a")),
            goes("b", None, Some("a"))
        );
        assert_eq!(to(&channel("a"), &row(None, "a")), None, "it is there");
        let trails = Spot::Head(Some(id("trails")), Some(id("c")));
        assert_eq!(
            to(&channel("a"), &trails),
            goes("a", Some("trails"), Some("c"))
        );
        let huts = Spot::End(Some(id("huts")), true);
        assert_eq!(to(&channel("a"), &huts), goes("a", Some("huts"), None));
        // A category goes in front of others, or to the end, and into nothing.
        let turned = Some(Move::Categories(vec![id("huts"), id("trails")]));
        assert_eq!(to(&category("huts"), &trails), turned);
        assert_eq!(to(&category("trails"), &huts), turned);
        assert_eq!(to(&category("trails"), &trails), None);
        assert_eq!(to(&category("trails"), &row(None, "a")), None);
        assert_eq!(to(&category("huts"), &Spot::Head(None, None)), None);
    }

    #[test]
    fn the_list_follows_a_move_and_keeps_empty_categories() {
        let entry = |name: &str| Entry {
            id: id(name),
            title: name.into(),
            detail: String::new(),
        };
        let group = |kind, names: &[&str]| Group {
            kind,
            title: String::new(),
            channels: names.iter().map(|name| entry(name)).collect(),
        };
        // Somebody hid `b`.
        let shown = vec![
            group(GroupKind::Channels, &["a"]),
            group(GroupKind::Category(id("trails")), &["c"]),
            group(GroupKind::Conversations, &["d1"]),
            group(GroupKind::Hidden, &["b"]),
        ];
        let mut order = order();
        let trails = Spot::Head(Some(id("trails")), Some(id("c")));
        let moved = change(&order, &Of::Channel(id("a")), &trails).unwrap();
        apply(&mut order, &moved);
        let all = in_order(order, shown).into_iter().map(|group| {
            let names: Vec<String> = group.channels.into_iter().map(|one| one.title).collect();
            format!("{}: {}", group.title, names.join(" "))
        });
        let all: Vec<_> = all.collect();
        assert_eq!(all, ["Channels: ", "trails: a c", "huts: ", ": d1", ": b"]);
    }
}
