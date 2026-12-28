//! What a role may do in one channel or category: as elsewhere, always or never.

use aulora_account::{Account, Do, Now};
use aulora_api::{
    Id,
    access::{Permission, Permissions, Role},
};
use aulora_settings::{Field, Grants, Page, Settings, words};

use super::{Act, Pane, Place, action, gone, listing, open, problem, unsaved};
use crate::{
    Client, Numbers,
    asking::{Choice, Pick},
    rows::List,
    view::{Action, View},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Inherit,
    Allow,
    Refuse,
}

impl Level {
    const ALL: [Self; 3] = [Self::Inherit, Self::Allow, Self::Refuse];

    fn of(grants: Grants, permission: Permission) -> Self {
        if grants.allow.contains(permission) {
            Self::Allow
        } else if grants.deny.contains(permission) {
            Self::Refuse
        } else {
            Self::Inherit
        }
    }

    fn put(self, grants: Grants, permission: Permission) -> Grants {
        let one = Permissions::of(&[permission]);
        let (allow, deny) = (grants.allow.without(one), grants.deny.without(one));
        match self {
            Self::Inherit => Grants { allow, deny },
            Self::Allow => Grants {
                allow: allow.with(one),
                deny,
            },
            Self::Refuse => Grants {
                allow,
                deny: deny.with(one),
            },
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Inherit => "As elsewhere",
            Self::Allow => "Allowed",
            Self::Refuse => "Not allowed",
        }
    }
}

fn grants(account: &Account, settings: &Settings, page: &Page, role: &Id) -> Grants {
    let text = settings
        .field(account, page, &Field::ForRole(role.clone()))
        .text;
    Grants::parse(&text).unwrap_or_default()
}

fn by_rank(account: &Account) -> Vec<&Role> {
    let mut roles: Vec<&Role> = account.lists.roles().iter().collect();
    roles.sort_by_key(|role| (std::cmp::Reverse(role.position), &role.id));
    roles
}

/// All of them, with how much each changes here.
pub(super) fn roles(
    account: &Account,
    numbers: &mut Numbers,
    settings: &Settings,
    place: &Place,
    now: Now,
) -> View {
    let page = place.page();
    if settings.sees(account, &page, now).is_err() {
        return gone();
    }
    let mut list = List::new(account, numbers, format!("rights {place:?}"));
    let is_here = settings.overrides(&page).is_some();
    for role in by_rank(account).into_iter().filter(|_| is_here) {
        let own = grants(account, settings, &page, &role.id);
        let differs = words::PLACE_RIGHTS
            .iter()
            .filter(|one| Level::of(own, **one) != Level::Inherit)
            .count();
        let detail = match differs {
            0 => "As elsewhere".to_owned(),
            1 => "1 right is different here".to_owned(),
            more => format!("{more} rights are different here"),
        };
        let to = open(account.number, Pane::Role(place.clone(), role.id.clone()));
        let row = list.tap(
            &format!("role {}", role.id),
            role.name.as_str(),
            detail,
            to,
            "Open",
        );
        row.color.clone_from(&role.color);
    }
    let mut view = listing("Rights of roles", list);
    view.status = if is_here {
        problem(settings, &page)
    } else {
        Some("Loading…".to_owned())
    };
    view
}

pub(super) fn role(
    account: &Account,
    numbers: &mut Numbers,
    settings: &Settings,
    place: &Place,
    id: &Id,
    now: Now,
) -> View {
    let (page, number) = (place.page(), account.number);
    let role = account.lists.roles().iter().find(|role| role.id == *id);
    let role = role.filter(|_| settings.sees(account, &page, now).is_ok());
    let (Some(role), Ok(rights)) = (role, settings.rights(account, now)) else {
        return gone();
    };
    let field = Field::ForRole(id.clone());
    let own = grants(account, settings, &page, id);
    let mut list = List::new(account, numbers, format!("rights {place:?} {id}"));
    for permission in words::PLACE_RIGHTS {
        let level = Level::of(own, permission);
        let label = words::right(permission);
        let row = list.row(&format!("{permission:?}"), label, level.label());
        // Whoever hasn't got a right can't give or take it.
        if rights.give(Permissions::of(&[permission])).is_ok() {
            let options = Level::ALL.iter().map(|one| {
                let then = Act::Grant(place.clone(), id.clone(), permission, *one);
                Choice::new(one.label(), *one == level, action(number, then))
            });
            let pick = Pick {
                title: label.to_owned(),
                text: Some(format!("For {} here.", role.name)),
                options: options.collect(),
            };
            row.tap = Some((Action::Pick(number, Box::new(pick)), "Choose"));
        }
    }
    let mut view = listing(role.name.as_str(), list);
    let is_saving = settings.is_saving(&page, &field);
    if settings.field(account, &page, &field).changed && !is_saving {
        view.shape.buttons = unsaved(
            number,
            Act::SaveRights(place.clone(), id.clone()),
            Act::UndoRights(place.clone(), id.clone()),
        );
    }
    view.busy = is_saving;
    let hint = || "Nothing changes before you save.".to_owned();
    view.status = if is_saving {
        Some("Saving…".to_owned())
    } else {
        problem(settings, &page).or_else(|| Some(hint()))
    };
    view
}

impl Client {
    pub(super) fn grant(
        &mut self,
        account: u64,
        place: &Place,
        role: &Id,
        permission: Permission,
        level: Level,
        now: Now,
    ) -> Vec<Do> {
        let page = place.page();
        let own = self.accounts.account(account);
        let settings = self.sections.setting.of(account);
        let (Some(own), Some(settings)) = (own, settings) else {
            return vec![];
        };
        let next = level.put(grants(own, settings, &page, role), permission);
        let field = Field::ForRole(role.clone());
        self.write_setting(account, &page, field, next.text(), now)
    }
}
