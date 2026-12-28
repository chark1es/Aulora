use crate::{
    profile::{Address, ProfileForm},
    security::{LeaveForGood, PasswordForm, SecondFactor},
    sessions::SessionList,
    sign_in::Providers,
    visits::connections,
};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, ThemePicker, View, later};
use leptos::prelude::*;

/// The account's own settings, for members and everyone else with an account.
/// Accounts at other services have a page and a part of their own.
pub struct Preferences {
    pub connections: Part,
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
    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let other = connections();
        if place.route.with_untracked(|route| *route == other) {
            return later(shell, "Connected accounts", self.connections, Some(place));
        }
        view! {
            <div class="page settings">
                <h1>"Settings"</h1>
                <ProfileForm shell />
                <ThemePicker />
                <Address shell />
                <PasswordForm shell />
                <SecondFactor shell />
                <Providers shell />
                <section aria-labelledby="connections-title">
                    <h2 id="connections-title">"Connected accounts"</h2>
                    <p>"GitHub, Google Calendar and Google Drive, with your own accounts there."</p>
                    <p>
                        <a class="button" href=other.to_string()>
                            "Manage connected accounts"
                        </a>
                    </p>
                </section>
                <SessionList shell />
                <LeaveForGood shell />
            </div>
        }
        .into_any()
    }
}
