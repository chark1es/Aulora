//! What someone can do with a row or a group of the list without opening it first: with a right
//! click, the menu key or Shift+F10.
use super::{Of, WorkspaceView, route_to};
use crate::acting::{self, choose};
use aulora_account::{Account, GroupKind};
use aulora_api::Id;
use aulora_client_notices::Scope;
use aulora_desktop_people::begin;
use aulora_people::{Offer, offers};
use aulora_ui_gpui::{ContextMenu, MenuEntry, asks_for_menu, features::Place};
use aulora_workspace::Route;
use gpui::{
    AnyElement, App, ClipboardItem, Context, DismissEvent, Div, Entity, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, SharedString, Stateful, Subscription, Window, div, prelude::*,
};

/// The menu that is open now.
pub(super) struct Shown {
    of: Of,
    menu: Entity<ContextMenu>,
    _closes: Subscription,
}

impl acting::Acts for WorkspaceView {
    fn acting(&mut self) -> &mut acting::Acting {
        &mut self.acting
    }
}

impl WorkspaceView {
    /// The same row, with its menu.
    pub(super) fn with_menu(&self, row: Stateful<Div>, of: Of, cx: &Context<Self>) -> AnyElement {
        let (clicked, pressed) = (of.clone(), of.clone());
        let row = row
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, w, cx| {
                    if this.open_menu(&clicked, Some(event.position), w, cx) {
                        // The row would take the keyboard from it.
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                if asks_for_menu(event) && this.open_menu(&pressed, None, w, cx) {
                    cx.stop_propagation();
                }
            }));
        let shown = self.menu.as_ref().filter(|shown| shown.of == of);
        match shown {
            // It is below the row, so that has to be a block of its own.
            Some(shown) => div()
                .flex_none()
                .w_full()
                .child(row)
                .child(shown.menu.clone())
                .into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// False if there is nothing to offer.
    fn open_menu(
        &mut self,
        of: &Of,
        at: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((name, entries)) = self.offered(of, cx).filter(|(_, all)| !all.is_empty()) else {
            return false;
        };
        self.acting.refused = None;
        let menu = ContextMenu::open(&self.host, name, entries, at, w, cx);
        let closes = cx.subscribe(&menu, |this, menu, _: &DismissEvent, cx| {
            if this.menu.as_ref().is_some_and(|shown| shown.menu == menu) {
                this.menu = None;
                cx.notify();
            }
        });
        self.menu = Some(Shown {
            of: of.clone(),
            menu,
            _closes: closes,
        });
        cx.notify();
        true
    }

    fn offered(&self, of: &Of, cx: &Context<Self>) -> Option<(SharedString, Vec<MenuEntry>)> {
        let account = self.account(cx)?;
        let server = self.host.server(cx)?;
        match of {
            Of::Channel(channel) => {
                let own = account.lists.channel(channel)?;
                let title = account.lists.title(own).into();
                Some((title, self.for_channel(account, &server, channel, cx)?))
            }
            Of::Group(GroupKind::Category(id)) => {
                let mut all = account.lists.categories().iter();
                let title = all.find(|one| one.id == *id)?.name.clone();
                let mut entries = vec![];
                let change = aulora_settings_desktop::category(&server, id, cx);
                entries.extend(change.map(|to| self.goes("Edit category…", to, Place::Here)));
                let make = aulora_settings_desktop::channels(&server, cx);
                entries.extend(make.map(|to| self.goes("New channel…", to, Place::Here)));
                let muted = self.muted(account, cx);
                let inside = account.lists.channels();
                let mut inside = inside.filter(|one| one.category.as_ref() == Some(id));
                let is_muted = inside.all(|one| muted.contains(&one.id));
                let scope = Scope::Category(id.clone());
                let words = if is_muted {
                    "Unmute category"
                } else {
                    "Mute category"
                };
                let mutes = Self::mutes(words, account.number, scope, !is_muted, cx);
                entries.extend(mutes.map(MenuEntry::apart));
                entries.extend(self.steps(account, of, cx));
                Some((title.into(), entries))
            }
            Of::Group(GroupKind::Channels) => {
                let make = aulora_settings_desktop::channels(&server, cx)?;
                let make = self.goes("New channel…", make, Place::Here);
                Some(("Channels".into(), vec![make]))
            }
            Of::Group(GroupKind::Conversations) => {
                let make = self.goes("New conversation", begin()?, Place::Here);
                Some(("Conversations".into(), vec![make]))
            }
            Of::Group(GroupKind::Hidden) => None,
        }
    }

    fn for_channel(
        &self,
        account: &Account,
        server: &str,
        channel: &Id,
        cx: &Context<Self>,
    ) -> Option<Vec<MenuEntry>> {
        let kind = account.lists.channel(channel)?.kind;
        let now = aulora_account::now();
        let now = account.server_time(now.ticks).unwrap_or(now.unix);
        let offers = offers(account, channel, now);
        let own = |offer: Offer| {
            let (view, channel) = (cx.weak_entity(), channel.clone());
            MenuEntry::new(offer.label(kind), move |w, cx| {
                let _ = view.update(cx, |this, cx| {
                    let host = this.host.clone();
                    choose(this, &host, &channel, offer, w, cx);
                });
            })
        };
        let route = route_to(channel)?;
        let mut entries = vec![self.goes("Open in new tab", route.clone(), Place::NewTab)];
        let change = aulora_settings_desktop::channel(server, channel, cx);
        entries.extend(change.map(|to| self.goes("Edit channel…", to, Place::Here)));
        let (first, rest): (Vec<_>, Vec<_>) =
            offers.into_iter().partition(|offer| *offer == Offer::Read);
        entries.extend(first.into_iter().map(own));
        let host = self.host.clone();
        entries.push(MenuEntry::new("Copy link", move |_, cx| {
            if let Some(link) = host.link(&route, None, cx) {
                cx.write_to_clipboard(ClipboardItem::new_string(link.to_string()));
                host.announce("Link copied", cx);
            }
        }));
        let is_muted = self.muted(account, cx).contains(channel);
        let words = if is_muted { "Unmute" } else { "Mute" };
        let scope = Scope::Channel(channel.clone());
        let mutes = Self::mutes(words, account.number, scope, !is_muted, cx);
        entries.extend(mutes.map(MenuEntry::apart));
        entries.extend(rest.into_iter().map(own));
        entries.extend(self.steps(account, &Of::Channel(channel.clone()), cx));
        Some(entries)
    }

    fn goes(&self, words: &'static str, to: Route, place: Place) -> MenuEntry {
        let host = self.host.clone();
        MenuEntry::new(words, move |w, cx| host.open(&to, place, w, cx))
    }

    /// Nothing while nobody knows what is muted.
    fn mutes(
        words: &'static str,
        account: u64,
        scope: Scope,
        on: bool,
        cx: &App,
    ) -> Option<MenuEntry> {
        let alerts = aulora_for_you::model(cx)?;
        alerts.read(cx).knows(account).then(|| {
            MenuEntry::new(words, move |_, cx| {
                alerts.update(cx, |alerts, cx| {
                    alerts.mute(account, scope.clone(), on, cx);
                });
            })
        })
    }
}
