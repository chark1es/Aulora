//! The desktop's screens for one's own account, the workspace and the server.
//! `aulora-settings` decides everything, and this draws it. See the README.

mod form;
mod model;
mod pages;
mod view;
mod when;

use std::rc::Rc;

use aulora_api::{Id, identity::DeleteAccount};
use aulora_feature::account;
use aulora_settings::{Area, Page};
use aulora_ui_gpui::features::{Feature, Host, Manifest, Screen, register as add};
use aulora_workspace::{Restore, Route};
use gpui::{App, AppContext as _, Global, SharedString};

use crate::{
    model::Model,
    view::{SettingsScreen, View},
};

const ACCOUNT: &str = "account";
const ADMINISTRATION: &str = "administration";

type Rescues = Rc<dyn Fn(Vec<String>, &mut App)>;

/// Offers words for copying whose place is gone.
struct Rescue(Rescues);
impl Global for Rescue {}

pub(crate) fn rescue(words: Vec<String>, cx: &mut App) {
    let rescue = cx.try_global::<Rescue>().map(|rescue| rescue.0.clone());
    if let Some(rescue) = rescue.filter(|_| !words.is_empty()) {
        rescue(words, cx);
    }
}

/// Adds both features. Call it once, before the first window opens. `rescue` gets words that
/// somebody has typed and nobody can save any more.
pub fn register(rescue: impl Fn(Vec<String>, &mut App) + 'static, cx: &mut App) {
    cx.set_global(Rescue(Rc::new(rescue)));
    add(Pages {
        id: ACCOUNT,
        name: "Account",
        glyph: "lock",
    });
    add(Pages {
        id: ADMINISTRATION,
        name: "Administration",
        glyph: "side",
    });
}

/// Where this account changes a channel, if it may.
pub fn channel(server: &str, channel: &Id, cx: &App) -> Option<Route> {
    allowed(server, &Page::Channel(channel.clone()), cx)
}

/// The same for a category.
pub fn category(server: &str, category: &Id, cx: &App) -> Option<Route> {
    allowed(server, &Page::Category(category.clone()), cx)
}

/// Where it makes new channels and categories.
pub fn channels(server: &str, cx: &App) -> Option<Route> {
    allowed(server, &Page::Channels, cx)
}

fn allowed(server: &str, page: &Page, cx: &App) -> Option<Route> {
    let access = account(server, cx)?;
    let now = access.server_time(cx);
    page.seen_by(access.workspace(cx)?, now).ok()?;
    route_to(page)
}

/// Deletes the account at this server of the shell. The app asks before, since only it knows
/// what isn't saved in all windows. The page with the button says what came of it, and asks for
/// a password if the server wants one.
///
/// The server can want to know first that it's really them. `again` is called once they have said so,
/// and nothing is deleted then unless it calls this once more: people go on writing meanwhile.
pub fn delete_account(server: &str, again: Rc<dyn Fn(&mut App)>, cx: &mut App) {
    let Some(access) = account(server, cx) else {
        return;
    };
    Model::of(&access, cx).update(cx, |model, cx| {
        model.again = Some(again);
        model.drive(cx, |settings, accounts, now| {
            settings.change(accounts, &Page::Security, DeleteAccount {}, now)
        });
    });
}

/// Pages that belong together, with a list of them at the side.
struct Pages {
    id: &'static str,
    name: &'static str,
    glyph: &'static str,
}

/// Those that the list of this feature can have.
pub(crate) fn listed(feature: &str) -> impl Iterator<Item = Page> {
    let own = feature == ACCOUNT;
    let all = Page::LISTED.into_iter();
    all.filter(move |page| (page.area() == Area::Account) == own)
}

fn name(page: &Page) -> Option<&'static str> {
    Some(match page {
        Page::Profile => "profile",
        Page::Security => "security",
        Page::Devices => "devices",
        Page::Workspace => "workspace",
        Page::Channels => "channels",
        Page::Roles => "roles",
        Page::People => "members",
        Page::Invites => "invites",
        Page::Bans => "bans",
        Page::Audit => "audit",
        Page::Webhooks => "webhooks",
        Page::Bots => "bots",
        Page::BotTokens => "bot-tokens",
        Page::Transcripts => "transcripts",
        Page::Overview => "server",
        Page::Storage => "storage",
        Page::Variables => "variables",
        Page::SignIn => "sign-in",
        Page::Mail => "mail",
        Page::Backups => "backups",
        Page::Updates => "updates",
        Page::License => "license",
        Page::Channel(_)
        | Page::Category(_)
        | Page::Role(_)
        | Page::Person(_)
        | Page::Bot(_)
        | Page::Revision(..) => return None,
    })
}

/// The address of a page, such as `administration/role/7`.
pub(crate) fn route_to(page: &Page) -> Option<Route> {
    let feature = if page.area() == Area::Account {
        ACCOUNT
    } else {
        ADMINISTRATION
    };
    let (kind, id) = match page {
        Page::Channel(id) => ("channel", id.as_str()),
        Page::Category(id) => ("category", id.as_str()),
        Page::Role(id) => ("role", id.as_str()),
        Page::Person(id) => ("member", id.as_str()),
        Page::Bot(id) => ("bot", id.as_str()),
        Page::Revision(bot, revision) => {
            let id = format!("{bot}.{revision}");
            return Route::object(feature, "revision", &id).ok();
        }
        other => ("page", name(other)?),
    };
    Route::object(feature, kind, id).ok()
}

/// The page at this address. Nothing for the home of a feature, and for a kind that there
/// isn't.
pub(crate) fn page_at(route: &Route) -> Option<Page> {
    let id = route.id()?;
    if route.kind() == Some("page") {
        return listed(route.feature()).find(|page| name(page) == Some(id));
    }
    if route.feature() != ADMINISTRATION {
        return None;
    }
    if route.kind() == Some("revision") {
        let (bot, revision) = id.split_once('.')?;
        return Some(Page::Revision(Id::new(bot)?, revision.parse().ok()?));
    }
    let id = Id::new(id)?;
    match route.kind()? {
        "channel" => Some(Page::Channel(id)),
        "category" => Some(Page::Category(id)),
        "role" => Some(Page::Role(id)),
        "member" => Some(Page::Person(id)),
        "bot" => Some(Page::Bot(id)),
        _ => None,
    }
}

impl Feature for Pages {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: self.id,
            name: self.name,
            glyph: self.glyph,
        }
    }

    fn title(&self, route: &Route) -> Option<SharedString> {
        if route.is_home() {
            return Some(self.name.into());
        }
        page_at(route).map(|page| page.title().into())
    }

    /// The IDs are the server's, or names of pages. They tell nothing by themselves.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }

    fn destinations(&self, server: &str, cx: &App) -> Vec<(SharedString, Route)> {
        let Some(access) = account(server, cx) else {
            return vec![];
        };
        let Some(account) = access.workspace(cx) else {
            return vec![];
        };
        let now = access.server_time(cx);
        let seen = listed(self.id).filter(|page| page.seen_by(account, now).is_ok());
        seen.filter_map(|page| Some((page.title().into(), route_to(&page)?)))
            .collect()
    }

    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let (feature, page) = (self.id, page_at(route));
        let view = cx.new(|cx| View::new(feature, page, host, cx));
        Rc::new(SettingsScreen(view))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_an_address_of_its_own() {
        let id = || Id::new("x7").unwrap();
        let mut all = Page::LISTED.to_vec();
        all.extend([
            Page::Channel(id()),
            Page::Category(id()),
            Page::Role(id()),
            Page::Person(id()),
            Page::Bot(id()),
            Page::Revision(id(), 12),
        ]);
        let mut routes = vec![];
        for page in all {
            let route = route_to(&page).unwrap();
            assert_eq!(page_at(&route), Some(page));
            assert!(!routes.contains(&route), "{route}");
            routes.push(route);
        }
        for bad in [
            "account",
            "account/page/roles",
            "account/role/x7",
            "administration/page/nothing",
            "administration/planet/x7",
            "administration/revision/x7",
            "administration/revision/x7.new",
        ] {
            assert_eq!(page_at(&bad.parse().unwrap()), None, "{bad}");
        }
    }
}
