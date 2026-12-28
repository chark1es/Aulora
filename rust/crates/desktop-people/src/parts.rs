//! What the pages here have in common.

use aulora_account::Account;
use aulora_api::{Id, access::Role, people::Person};
use aulora_feature::HostAccount as _;
use aulora_people::{colors, name, words};
use aulora_tokens::Palette;
use aulora_ui_gpui::features::{Host, Place};
use gpui::{App, ClickEvent, Context, Entity, Rgba, SharedString, rgb};

use crate::model::Model;

pub const NOBODY: &str = "Nobody is signed in here.";

/// A page that shows something of the account that its tab belongs to.
pub trait OfAccount: Sized + 'static {
    fn host(&self) -> &Host;
    fn model(&self) -> Option<&Entity<Model>>;
    /// The account is there now, or it is there again under another number.
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>);
}

/// Finds the account of a page, whenever it is drawn. Nothing of the window can be asked while
/// the shell opens a screen, and nothing can be changed while it draws, so the page follows its
/// account right after that. True as soon as it has one.
pub fn is_attached<V: OfAccount>(page: &V, cx: &mut Context<V>) -> bool {
    let there = page.host().account(cx).map(|access| access.number());
    let own = page.model().map(|model| model.read(cx).access.number());
    if there.is_none() {
        return false;
    }
    if there == own {
        return true;
    }
    let this = cx.weak_entity();
    cx.defer(move |cx| {
        // The tab may be gone.
        let _ = this.update(cx, |this, cx| {
            if let Some(access) = this.host().account(cx) {
                let model = Model::of(&access, cx);
                this.attach(model, cx);
                cx.notify();
            }
        });
    });
    false
}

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

/// The server's time.
pub fn now(account: &Account) -> i64 {
    let now = aulora_account::now();
    account.server_time(now.ticks).unwrap_or(now.unix)
}

/// Someone, as a list shows them.
pub struct Line {
    pub user: Id,
    pub name: SharedString,
    /// What they are here, whether they are there, and what they say about themselves.
    pub about: String,
    pub color: Option<Rgba>,
}

pub fn line(model: &Model, account: &Account, person: &Person, page: &'static Palette) -> Line {
    let roles = account.lists.roles();
    let now = now(account);
    let standing = words::standing(person, roles, now);
    // Without a connection nobody knows whether they are there.
    let there = model.people().and_then(|it| it.presence(&person.user));
    let there = there.map(|there| words::presence(there, now));
    let about = [Some(standing).filter(|it| !it.is_empty()), there];
    let about: Vec<_> = about.into_iter().flatten().collect();
    Line {
        user: person.user.clone(),
        name: name(person).to_owned().into(),
        about: about.join(" · "),
        color: color_of(person, roles, page),
    }
}

/// The colour of someone's highest role that has one, unless it is hard to read here.
pub fn color_of(person: &Person, roles: &[Role], page: &Palette) -> Option<Rgba> {
    let held = &person.member.as_ref()?.roles;
    let held = roles.iter().filter(|role| held.contains(&role.id));
    let colored =
        held.filter_map(|role| Some((role.position, colors::parse(role.color.as_ref()?)?)));
    let (_, color) = colored.max_by_key(|(position, _)| *position)?;
    let [_, red, green, blue] = page.surface_1.0.to_be_bytes();
    let [r, g, b] = color.map(u32::from);
    colors::is_readable(color, [red, green, blue]).then(|| rgb(r << 16 | g << 8 | b))
}
