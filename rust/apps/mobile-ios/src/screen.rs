//! What a form and a list have in common: when one is still the same screen, and the bar
//! above it.
use aulora_screens::channels;
use aulora_screens::view::{Action, Button, Shape, Typed, View};
use aulora_ui_uikit::callback::action;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::NSArray;
use objc2_ui_kit::{UIBarButtonItem, UINavigationItem, UIViewController};

use crate::app;
use crate::call::CallScreen;
use crate::day::Day;
use crate::emojis::Emojis;
use crate::form::Form;
use crate::list::List;
use crate::look::Look;
use crate::paper::PageScreen;
use crate::talk::Talk;
use crate::wall::Wall;

/// Where a screen is, which decides how someone leaves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// On everything. The step before isn't below it, so it has a button of its own.
    Cover,
    /// The first of a stack. The list of workspaces is another stack.
    First,
    /// UIKit has the button and the swipe.
    Above,
}

pub fn new(view: &View, place: Place, mtm: MainThreadMarker) -> Retained<UIViewController> {
    if let Some(room) = &view.shape.room {
        Retained::into_super(Talk::new(view, room, mtm))
    } else if let Some((account, what)) = &view.shape.picture {
        Retained::into_super(Look::new(view, place, *account, what, mtm))
    } else if let Some((account, board)) = &view.shape.wall {
        Retained::into_super(Wall::new(view, *account, board, mtm))
    } else if let Some(first) = &view.shape.day {
        Retained::into_super(Day::new(view, first, mtm))
    } else if view.shape.call {
        Retained::into_super(CallScreen::new(view, place, mtm))
    } else if view.shape.emojis {
        Retained::into_super(Emojis::new(view, place, mtm))
    } else if let Some((account, paper)) = &view.shape.paper {
        let page = PageScreen::new(view, place, (*account, paper), mtm);
        Retained::into_super(Retained::into_super(page))
    } else if view.shape.is_list {
        Retained::into_super(Retained::into_super(List::new(view, place, mtm)))
    } else {
        Retained::into_super(Form::new(view, place, mtm))
    }
}

/// Lets a screen show `view`. False if that is another screen, which has to be built.
pub fn show(screen: &UIViewController, view: &View) -> bool {
    if let Some(form) = screen.downcast_ref::<Form>() {
        form.show(view)
    } else if let Some(list) = screen.downcast_ref::<List>() {
        list.show(view)
    } else if let Some(talk) = screen.downcast_ref::<Talk>() {
        talk.show(view)
    } else if let Some(look) = screen.downcast_ref::<Look>() {
        look.show(view)
    } else if let Some(wall) = screen.downcast_ref::<Wall>() {
        wall.show(view)
    } else if let Some(day) = screen.downcast_ref::<Day>() {
        day.show(view)
    } else if let Some(call) = screen.downcast_ref::<CallScreen>() {
        call.show(view)
    } else if let Some(page) = screen.downcast_ref::<PageScreen>() {
        page.show(view)
    } else if let Some(emojis) = screen.downcast_ref::<Emojis>() {
        emojis.show(view)
    } else {
        false
    }
}

/// Whether someone is still at the same screen, perhaps with other words. What they typed
/// stays then, and nothing is read out again.
pub fn is_same(old: &Shape, new: &Shape, place: Place) -> bool {
    // Someone can be writing the title of a text.
    let is_question = !new.is_list && new.fields.is_empty() && new.paper.is_none();
    let title_counts = place == Place::Cover || is_question;
    old.is_list == new.is_list
        && old.spot == new.spot
        && old.room == new.room
        && old.picture == new.picture
        && old.plays == new.plays
        && old.wall == new.wall
        && old.day == new.day
        && old.paper == new.paper
        && old.call == new.call
        && old.emojis == new.emojis
        && old.fields == new.fields
        && old.filled == new.filled
        && (!title_counts || old.title == new.title)
}

/// What stands in the bar for this button, so that a long title keeps its room. VoiceOver says
/// the button's own words, and iOS shows them large to whoever needs that.
fn sign(action: &Action) -> Option<&'static str> {
    let is_menu = matches!(
        action,
        Action::Channels(_, channels::Act::Open(channels::Pane::Menu(_)))
    );
    is_menu.then_some("ellipsis.circle")
}

/// The buttons in the bar. A list, a picture and a call have their own there, and a form below
/// its fields.
pub fn dress(item: &UINavigationItem, shape: &Shape, place: Place, mtm: MainThreadMarker) {
    let tap = |action: Action| move || app::act(&action, &Typed::default());
    let button = |title: &str, symbol: Option<&str>, run: Action| {
        let action = action(title, symbol, tap(run), mtm);
        UIBarButtonItem::initWithPrimaryAction(mtm.alloc(), Some(&action))
    };
    // The arrow turns around by itself in Arabic and Hebrew.
    let arrow = Some("chevron.backward");
    let back = match place {
        _ if !shape.goes_back => None,
        Place::Cover => Some(button("Back", arrow, Action::Back)),
        Place::First => Some(button("Workspaces", arrow, Action::Switch)),
        Place::Above => None,
    };
    item.setLeftBarButtonItem(back.as_deref());
    if !shape.is_list && shape.picture.is_none() && !shape.call {
        return;
    }
    // The first screen has the way to the workspaces on its other side.
    let twice = |own: &&Button| place == Place::First && own.action == Action::Switch;
    let buttons = shape.buttons.iter().filter(|own| !twice(own));
    let items: Vec<_> = buttons
        .map(|own| button(&own.label, sign(&own.action), own.action.clone()))
        .collect();
    item.setRightBarButtonItems(Some(&NSArray::from_retained_slice(&items)));
}
