//! Everything around the features: which server this is, who is signed in,
//! what address is open, which views stay alive, and what is wrong right now.
//!
//! A feature implements [`Feature`] and [`View`] in a crate of its own. The
//! client registers it with one line: see `apps/web/src/lib.rs`.
mod kept;
pub mod servers;
pub use kept::{KEPT_VIEWS, Kept};
#[cfg(target_family = "wasm")]
pub use servers::Servers;
pub use servers::{Server, host, initials};

#[cfg(target_family = "wasm")]
mod again;
#[cfg(target_family = "wasm")]
mod draft;
#[cfg(target_family = "wasm")]
mod frame;
#[cfg(target_family = "wasm")]
mod own;
#[cfg(target_family = "wasm")]
mod part;
#[cfg(target_family = "wasm")]
pub mod push;
#[cfg(target_family = "wasm")]
mod rescue;
#[cfg(any(test, target_family = "wasm"))]
mod rewrites;
#[cfg(target_family = "wasm")]
mod session;
#[cfg(target_family = "wasm")]
mod shared;
#[cfg(target_family = "wasm")]
mod shell;
#[cfg(target_family = "wasm")]
mod theme;
#[cfg(target_family = "wasm")]
mod tips;
#[cfg(target_family = "wasm")]
mod worker;
#[cfg(target_family = "wasm")]
pub use {
    again::{again, follow_stream},
    draft::{Draft, Rewrite, Storing, UNSETTLED, UNSTORED},
    frame::{Options, Section, run},
    part::{
        Draw, Later, Loading, Part, later, later_in, on_first_use, overhead, overhead_when, piece,
    },
    rescue::clear_draft,
    session::pause,
    shared::Shared,
    shell::{Phase, Shell, Storage},
    theme::ThemePicker,
};

#[cfg(target_family = "wasm")]
pub use again::failed;
pub use aulora_web_client::{Badge, Feature, Owner, Route, mistakes};

#[cfg(target_family = "wasm")]
mod view {
    use super::{Badge, Feature, Route, Shell};
    use leptos::prelude::*;

    /// Where a view is and whether anyone sees it.
    #[derive(Clone, Copy)]
    pub struct Place {
        /// Changes when a link leads to another place in the same view: see
        /// [`Route::view`].
        pub route: Signal<Route>,
        /// A view stays mounted while another one is shown, so that scrolling
        /// and drafts survive. Stop live work that nobody sees after a while.
        pub visible: Signal<bool>,
    }

    /// The half of a feature that draws it.
    pub trait View: Feature {
        fn badge(&self, _shell: Shell) -> Signal<Badge> {
            Signal::derive(Badge::default)
        }

        /// Whether the rail names it for this person now. This only hides it.
        fn shown(&self, _shell: Shell) -> Signal<bool> {
            Signal::derive(|| true)
        }

        /// A list beside the feature's views, such as its channels. It is
        /// drawn once and shown with every view of the feature. A narrow page
        /// has no room for it, so draw the same list in the home view too.
        fn pane(&self, _shell: Shell) -> Option<AnyView> {
            None
        }

        /// The heading of the view at this address while its part is on its way. The focus goes
        /// there at once, so it should be the one that the view has then, if that is known.
        fn title(&self, _route: &Route) -> &'static str {
            self.label().unwrap_or("Aulora")
        }

        /// Draws one view, with exactly one `<h1>`. The shell moves focus there
        /// and uses its text as the page's title.
        fn view(&self, shell: Shell, place: Place) -> AnyView;
    }
}
#[cfg(target_family = "wasm")]
pub use view::{Place, View};
