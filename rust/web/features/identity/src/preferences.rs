use crate::{
    profile::{Address, ProfileForm},
    security::{LeaveForGood, PasswordForm, SecondFactor},
    sessions::SessionList,
    sign_in::Providers,
};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, ThemePicker, View, piece};
use leptos::prelude::*;

/// The account's own settings, for members and everyone else with an account.
pub struct Preferences {
    /// What this person is told about. It is a feature of its own.
    pub notices: Part,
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
                <ThemePicker />
                {piece(shell, self.notices, "stack")}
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
