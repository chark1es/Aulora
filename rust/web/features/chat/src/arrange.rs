//! Changing the order in the list of channels: with a mouse, with Alt and the
//! arrow keys, and from the menu. A finger scrolls the list, so on a phone the
//! menu and the settings do it.
use aulora_api::{Id, access::Channel};
use aulora_client_chat::order::Move;
use aulora_web_ui::{Drag, Point, once_drawn, scroll_near_edge};
use aulora_web_workspace::workspace;
use leptos::{
    ev::{KeyboardEvent, PointerEvent},
    html::Nav,
    prelude::*,
};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

/// These name things in the list. The value of a group without a category is
/// empty.
const CHANNEL: &str = "data-channel";
const CATEGORY: &str = "data-category";

/// Something in the list that has a place.
#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    Channel(Id),
    Category(Id),
}

impl Thing {
    fn attribute(&self) -> &'static str {
        match self {
            Self::Channel(_) => CHANNEL,
            Self::Category(_) => CATEGORY,
        }
    }

    fn id(&self) -> &Id {
        let (Self::Channel(id) | Self::Category(id)) = self;
        id
    }

    fn key(&self) -> String {
        format!("{}={}", self.attribute(), self.id())
    }

    fn from_key(key: &str) -> Option<Self> {
        let (attribute, id) = key.split_once('=')?;
        let id = Id::new(id)?;
        Some(if attribute == CHANNEL {
            Self::Channel(id)
        } else {
            Self::Category(id)
        })
    }
}

/// Where something goes if it is let go now. Without `before`, to the end.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Channel {
        category: Option<Id>,
        before: Option<Id>,
    },
    Category {
        before: Option<Id>,
    },
}

#[derive(Clone, Copy)]
pub struct Arranging {
    list: NodeRef<Nav>,
    drag: Drag,
    to: RwSignal<Option<Target>>,
    /// Hears in which category a channel is now, to unfold it.
    arrived: Callback<Option<Id>>,
}

impl Arranging {
    pub fn new(list: NodeRef<Nav>, arrived: Callback<Option<Id>>) -> Self {
        let to = RwSignal::new(None::<Target>);
        let over = move |key: &str, at: Point| {
            let list = list.try_get_untracked().flatten();
            let (Some(thing), Some(list)) = (Thing::from_key(key), list) else {
                return;
            };
            to.set(match &thing {
                Thing::Channel(own) => channel_under(&list, own, at),
                Thing::Category(own) => Some(category_under(&list, own, at)),
            });
            if let Some(scroller) = list.parent_element() {
                scroll_near_edge(&scroller, at);
            }
        };
        let dropped = move |key: &str| {
            let to = to.try_update(Option::take).flatten();
            match (Thing::from_key(key), to) {
                (Some(Thing::Channel(channel)), Some(Target::Channel { category, before })) => {
                    let change = Move::Channel {
                        channel,
                        category: category.clone(),
                        before,
                    };
                    if workspace().arrange(change) {
                        arrived.run(category);
                    }
                }
                (Some(Thing::Category(own)), Some(Target::Category { before })) => {
                    workspace().place_category(&own, before.as_ref());
                }
                _ => {}
            }
        };
        Self {
            list,
            drag: Drag::new(over, dropped),
            to,
            arrived,
        }
    }

    pub fn press(&self, thing: &Thing, event: &PointerEvent) {
        if event.pointer_type() == "touch" {
            return;
        }
        let target = event.target().and_then(|t| t.dyn_into::<Element>().ok());
        if let Some(target) = target {
            self.to.set(None);
            self.drag.press(thing.key(), &target, event);
        }
    }

    /// The click that ends a drag opens nothing and folds nothing.
    pub fn just_dropped(&self) -> bool {
        self.drag.just_dropped()
    }

    /// Alt and an arrow key move what has the focus by one place.
    pub fn key(&self, thing: &Thing, event: &KeyboardEvent) {
        let down = match event.key().as_str() {
            "ArrowUp" => false,
            "ArrowDown" => true,
            _ => return,
        };
        if !event.alt_key() || event.ctrl_key() || event.meta_key() || event.shift_key() {
            return;
        }
        event.prevent_default();
        self.step(thing, down);
    }

    pub fn step(&self, thing: &Thing, down: bool) {
        let moved = match thing {
            Thing::Channel(id) => workspace().step_channel(id, down).is_some(),
            Thing::Category(id) => workspace().step_category(id, down),
        };
        if moved {
            self.follow(thing);
        }
    }

    /// Something has moved. A moved element loses the focus, so it gets it back.
    pub fn follow(&self, thing: &Thing) {
        if let Thing::Channel(id) = thing {
            let groups = untrack(|| workspace().arranged());
            let holds = |held: &[Channel]| held.iter().any(|channel| channel.id == *id);
            if let Some((category, _)) = groups.iter().find(|(_, held)| holds(held)) {
                let category = category.as_ref().map(|own| own.id.clone());
                self.arrived.run(category);
            }
        }
        let list = self.list;
        let control = match thing {
            Thing::Channel(_) => "a",
            Thing::Category(_) => "h2 button",
        };
        // An ID has only letters, digits, dashes and underscores.
        let place = format!("[{}=\"{}\"] {control}", thing.attribute(), thing.id());
        once_drawn(move || {
            let list = list.try_get_untracked().flatten();
            let found = list.and_then(|list| list.query_selector(&place).ok().flatten());
            if let Some(found) = found.and_then(|own| own.dyn_into::<HtmlElement>().ok()) {
                let _ = found.focus();
            }
        });
    }

    pub fn holds(&self, thing: &Thing) -> bool {
        self.drag.holds(&thing.key())
    }

    fn goes(&self, there: impl FnOnce(&Target) -> bool) -> bool {
        self.drag.is_on() && self.to.with(|to| to.as_ref().is_some_and(there))
    }

    /// Whether what is held goes in front of this one.
    pub fn is_before(&self, thing: &Thing) -> bool {
        self.goes(|to| match (to, thing) {
            (Target::Channel { before, .. }, Thing::Channel(own))
            | (Target::Category { before }, Thing::Category(own)) => before.as_ref() == Some(own),
            _ => false,
        })
    }

    /// Whether a channel that is held goes to the end of this category.
    pub fn is_at_end(&self, of: Option<&Id>) -> bool {
        self.goes(|to| match to {
            Target::Channel { category, before } => before.is_none() && category.as_ref() == of,
            Target::Category { .. } => false,
        })
    }

    /// Whether a category that is held goes behind all others.
    pub fn is_last(&self) -> bool {
        self.goes(|to| *to == Target::Category { before: None })
    }
}

fn named(element: &Element, attribute: &str) -> Option<Id> {
    Id::new(element.get_attribute(attribute)?)
}

/// The first of these in `within` that has its middle below the pointer. What is
/// folded has no height, so it is never one.
fn first_below(within: &Element, attribute: &str, own: &Id, y: f64) -> Option<Id> {
    let all = within.query_selector_all(&format!("[{attribute}]")).ok()?;
    (0..all.length())
        .filter_map(|at| all.get(at)?.dyn_into::<Element>().ok())
        .find_map(|one| {
            let id = named(&one, attribute).filter(|id| id != own)?;
            let place = one.get_bounding_client_rect();
            let is_below = place.height() > 0. && y < place.top() + place.height() / 2.;
            is_below.then_some(id)
        })
}

/// The group that the pointer is over takes the channel.
fn channel_under(list: &Element, own: &Id, (x, y): Point) -> Option<Target> {
    let group = document()
        .element_from_point(x as f32, y as f32)?
        .closest(&format!("[{CATEGORY}]"))
        .ok()??;
    list.contains(Some(&group)).then(|| Target::Channel {
        category: named(&group, CATEGORY),
        before: first_below(&group, CHANNEL, own, y),
    })
}

fn category_under(list: &Element, own: &Id, (_, y): Point) -> Target {
    Target::Category {
        before: first_below(list, CATEGORY, own, y),
    }
}
