use crate::{
    appearance::Appearance,
    elsewhere::OtherServers,
    error_log::ErrorLog,
    profile::{Address, ProfileForm},
    security::{LeaveForGood, PasswordForm, SecondFactor},
    sessions::SessionList,
    sign_in::{Providers, licences},
};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, piece};
use leptos::prelude::*;

/// Settings that another feature brings, at `/settings/<section>`. Its part draws
/// what is below the title.
#[derive(Clone, Copy)]
pub struct Group {
    pub section: &'static str,
    pub title: &'static str,
    pub part: Part,
}

/// The account's own settings, for members and everyone else with an account.
#[derive(Clone, Copy)]
pub struct Preferences {
    /// In their order, after those of this feature.
    pub groups: &'static [Group],
    /// Draws the section for the account's own picture.
    pub picture: Part,
}

/// The section and the title. The first one has no section.
const OWN: [(&str, &str); 4] = [
    ("", "Your account"),
    ("appearance", "Appearance"),
    ("servers", "Other servers"),
    ("log", "Error log"),
];

fn address(section: &str) -> String {
    if section.is_empty() {
        Route::Settings(None).to_string()
    } else {
        format!("/settings/{section}")
    }
}

impl Preferences {
    /// All sections with their titles, in the order of the list.
    fn all(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let brought = self.groups.iter().map(|group| (group.section, group.title));
        OWN.into_iter().chain(brought)
    }
}

fn section(route: &Route) -> String {
    match route {
        Route::Settings(Some(section)) => section.to_string(),
        _ => String::new(),
    }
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
    fn title(&self, route: &Route) -> &'static str {
        let section = section(route);
        if section.is_empty() {
            // The page is called Settings where it begins.
            return "Settings";
        }
        let found = self.all().find(|(own, _)| *own == section);
        found.map_or("Not here", |(_, title)| title)
    }

    /// Each section is a view of its own, which keeps what was typed there.
    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let section = place.route.with_untracked(section);
        let title = place.route.with_untracked(|route| self.title(route));
        let links = self.all().map(|(own, title)| {
            let current = (own == section).then_some("page");
            view! {
                <li>
                    <a href=address(own) aria-current=current>
                        {title}
                    </a>
                </li>
            }
        });
        let links = links.collect_view();
        let content = match section.as_str() {
            "" => account(shell, self.picture),
            "appearance" => view! { <Appearance /> }.into_any(),
            "servers" => view! { <OtherServers shell /> }.into_any(),
            "log" => view! { <ErrorLog shell /> }.into_any(),
            other => match self.groups.iter().find(|group| group.section == other) {
                Some(group) => piece(shell, group.part, "group"),
                None => view! { <p>"There are no such settings."</p> }.into_any(),
            },
        };
        view! {
            <div class="page settings">
                <h1>{title}</h1>
                <nav class="groups" aria-label="Settings">
                    <ul role="list">{links} <li>{licences()}</li></ul>
                </nav>
                <div class="group">{content}</div>
            </div>
        }
        .into_any()
    }
}

fn account(shell: Shell, picture: Part) -> AnyView {
    view! {
        <ProfileForm shell />
        {piece(shell, picture, "picture")}
        <Address shell />
        <PasswordForm shell />
        <SecondFactor shell />
        <Providers shell />
        <SessionList shell />
        <LeaveForGood shell />
    }
    .into_any()
}
