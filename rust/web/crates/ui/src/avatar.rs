//! The place where the picture of a person or of a workspace stands. The first screen has only
//! this. What stands in it comes with a part of the client, which loads right after that.
use leptos::{prelude::*, task::spawn_local};
use std::{
    cell::{Cell, RefCell},
    pin::Pin,
    time::Duration,
};

/// Whose picture it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Face {
    /// Somebody, by the ID of their account.
    Person(String),
    /// The workspace that is open.
    Workspace,
    /// One that nobody has signed in to yet, by the seed of its icon.
    Icon(String),
}

/// Draws a picture that fills its place.
pub type Paint = fn(Face) -> AnyView;
/// Loads that. Nothing if it can't be loaded now.
pub type Painter = fn() -> Pin<Box<dyn Future<Output = Option<Paint>>>>;

const AGAIN: Duration = Duration::from_secs(5);

/// The page has one.
#[derive(Clone, Copy)]
struct Easel {
    painter: Painter,
    paint: RwSignal<Option<Paint>>,
    asking: StoredValue<bool>,
}

thread_local! {
    static EASEL: Cell<Option<Easel>> = const { Cell::new(None) };
    static PAGE: RefCell<Option<Owner>> = const { RefCell::new(None) };
}

/// Once, before anything is drawn.
pub fn begin(painter: Painter) {
    PAGE.set(Owner::current());
    EASEL.set(Some(Easel {
        painter,
        paint: RwSignal::new(None),
        asking: StoredValue::new(false),
    }));
}

/// Makes something that stays for as long as the page, and not only for the view that needs
/// it first.
pub fn for_good<T>(make: impl FnOnce() -> T) -> T {
    match PAGE.with_borrow(Clone::clone) {
        Some(page) => page.with(make),
        None => make(),
    }
}

impl Easel {
    fn load(self) {
        if self.asking.get_value() || self.paint.with_untracked(Option::is_some) {
            return;
        }
        self.asking.set_value(true);
        spawn_local(async move {
            let found = (self.painter)().await;
            self.asking.set_value(false);
            if found.is_some() {
                self.paint.set(found);
            } else {
                set_timeout(move || self.load(), AGAIN);
            }
        });
    }
}

/// `size` is in pixels, and the place has it from the first moment, so nothing moves when the
/// picture arrives. The name stands beside it, so a screen reader hears nothing of it.
pub fn avatar(face: Face, size: u32) -> AnyView {
    let easel = EASEL.get();
    if let Some(easel) = easel {
        easel.load();
    }
    let square = !matches!(face, Face::Person(_));
    let side = format!("{size}px");
    let inside = move || {
        let paint = easel?.paint.get()?;
        Some(paint(face.clone()))
    };
    view! {
        <span
            class="avatar"
            class:square=square
            style:width=side.clone()
            style:height=side
            aria-hidden="true"
        >
            {inside}
        </span>
    }
    .into_any()
}
