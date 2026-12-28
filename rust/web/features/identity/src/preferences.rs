use crate::{
    profile::{Address, ProfileForm},
    security::{LeaveForGood, PasswordForm, SecondFactor},
    sessions::SessionList,
    sign_in::Providers,
};
use aulora_web_shell::{Feature, Place, Route, Shell, ThemePicker, View};
use leptos::prelude::*;

/// The account's own settings, for members and everyone else with an account.
pub struct Preferences {
    /// The section for the account's picture. It uploads, which this package can't.
    pub picture: fn(Shell) -> AnyView,
}

impl Preferences {
    /// Only its name, for the list of sections. Uploading comes with its part.
    pub const OUTLINE: Self = Self {
        picture: |_| ().into_any(),
    };
}

impl Feature for Preferences {
    fn name(&self) -> &'static str {
        "settings"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Settings")
    }
    fn home(&self) -> Route {
        Route::Settings(None)
    }
}

impl View for Preferences {
    fn view(&self, shell: Shell, _: Place) -> AnyView {
        view! {
            <div class="page settings">
                <h1>"Settings"</h1>
                <ProfileForm shell />
                {(self.picture)(shell)}
                <ThemePicker />
                <Address shell />
                <PasswordForm shell />
                <SecondFactor shell />
                <Providers shell />
                <SessionList shell />
                <LeaveForGood shell />
            </div>
        }
        .into_any()
    }
}
