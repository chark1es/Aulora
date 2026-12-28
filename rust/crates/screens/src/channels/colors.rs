//! The colours of roles.

use aulora_account::{Account, Now};
use aulora_api::Id;
use aulora_people::colors::{PRESETS, hex, parse, shade};
use aulora_settings::{Field, Page, Settings};
use aulora_tokens::{Color, Scheme};

use super::{Act, Pane, action, gone, listing, open, problem, writing};
use crate::{
    Numbers,
    paper::Paper,
    rows::List,
    view::{Sign, View},
};

/// Everything that a name can stand on: a page, a conversation, and a message in it that names
/// the reader.
pub(crate) fn backgrounds(scheme: Scheme) -> [[u8; 3]; 3] {
    let palette = scheme.palette();
    [palette.bg, palette.chat, palette.accent_soft].map(|Color(all)| {
        let [_, red, green, blue] = all.to_be_bytes();
        [red, green, blue]
    })
}

/// What names look like in this color, which can need another shade in light or in dark.
fn says(color: [u8; 3]) -> &'static str {
    let stays = |scheme| shade(color, &backgrounds(scheme)) == Some(color);
    match (stays(Scheme::Light), stays(Scheme::Dark)) {
        (true, true) => "Easy to read in light and dark.",
        (false, true) => "In light, names get a darker shade of it.",
        (true, false) => "In dark, names get a lighter shade of it.",
        (false, false) => "Names get a darker shade of it in light, and a lighter one in dark.",
    }
}

pub(super) fn list(
    account: &Account,
    numbers: &mut Numbers,
    settings: &Settings,
    now: Now,
) -> View {
    let number = account.number;
    let Ok(rights) = settings.rights(account, now) else {
        return gone();
    };
    let mut list = List::new(account, numbers, "colors".into());
    let mut roles: Vec<_> = account.lists.roles().iter().collect();
    roles.sort_by_key(|role| (std::cmp::Reverse(role.position), &role.id));
    for role in roles.into_iter().filter(|role| rights.role(role).is_ok()) {
        let detail = role.color.as_deref().unwrap_or("No color");
        let to = open(number, Pane::Color(role.id.clone()));
        let row = list.tap(
            &format!("role {}", role.id),
            role.name.as_str(),
            detail,
            to,
            "Open",
        );
        row.color.clone_from(&role.color);
    }
    let is_empty = list.rows.is_empty();
    let mut view = listing("Role colors", list);
    view.status = is_empty.then(|| "There is no role below yours.".to_owned());
    view
}

pub(super) fn one(
    account: &Account,
    numbers: &mut Numbers,
    settings: &Settings,
    id: &Id,
    now: Now,
) -> View {
    let (number, page) = (account.number, Page::Role(id.clone()));
    let role = account.lists.roles().iter().find(|role| role.id == *id);
    let Some(role) = role.filter(|_| settings.sees(account, &page, now).is_ok()) else {
        return gone();
    };
    let text = settings.field(account, &page, &Field::Color).text;
    let color = parse(&text);
    let mut list = List::new(account, numbers, format!("color {id}"));
    let says = match color {
        Some(color) => says(color),
        None if text.trim().is_empty() => "Names have the color of other text.",
        None => "This isn’t a color. Write it like #0e9f8e.",
    };
    let row = list.row("preview", role.name.as_str(), says);
    row.color = color.map(hex);
    list.heading("Colors");
    for (preset, name) in PRESETS {
        let act = action(number, Act::Color(id.clone(), preset.to_owned()));
        let row = list.tap(preset, name, preset, act, "Choose");
        row.color = Some(preset.to_owned());
        row.check = Some(color.map(hex).as_deref() == Some(preset));
        row.sign = Sign::One;
    }
    let none = action(number, Act::Color(id.clone(), String::new()));
    let row = list.tap("none", "No color", "", none, "Choose");
    row.check = Some(text.trim().is_empty());
    row.sign = Sign::One;
    let paper = Paper::Setting(page.clone(), vec![Field::Color]);
    let mut view = writing(number, format!("Color for {}", role.name), paper, list);
    view.busy = settings.is_busy(&page);
    view.status = problem(settings, &page);
    view
}
