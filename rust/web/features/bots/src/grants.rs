//! What a bot may do, and where.
use crate::{bot::Page, may, overview};
use aulora_api::{
    Id,
    access::{Permission, Permissions},
    bots::{BLOCKED, GetGrants, Granted, SetGrants},
};
use aulora_client_settings::{Grants, bot::caution, words::RIGHTS};
use aulora_web_ui::{Show, Toggle};
use aulora_web_workspace::{asked::Asked, workspace};
use leptos::prelude::*;
use std::collections::BTreeSet;

/// Nothing means every channel that the rights reach.
type Places = Option<BTreeSet<Id>>;

#[derive(Clone, Copy)]
struct Scope {
    page: Page,
    /// What the server has.
    rights: RwSignal<Permissions>,
    places: RwSignal<Places>,
    my_rights: RwSignal<Permissions>,
    my_places: RwSignal<Places>,
    /// Somebody else has changed the channels, and this person has too.
    meanwhile: RwSignal<bool>,
}

impl Scope {
    /// The server has this now. Two people can change different rights at the
    /// same time, and both keep theirs.
    fn follow(self, rights: Permissions, places: Places) {
        let (before, mine) = (self.rights.get_untracked(), self.my_rights.get_untracked());
        let merged = Grants::only(mine).onto(Grants::only(before), Grants::only(rights));
        self.rights.set(rights);
        self.my_rights.set(merged.allow);

        let (before, mine) = (self.places.get_untracked(), self.my_places.get_untracked());
        if mine == before || mine == places {
            self.my_places.set(places.clone());
            self.meanwhile.set(false);
        } else if before != places {
            self.meanwhile.set(true);
        }
        self.places.set(places);
    }

    fn is_changed(self) -> bool {
        self.rights.get() != self.my_rights.get()
            || self
                .places
                .with(|places| self.my_places.with(|mine| places != mine))
    }

    fn right(self, permission: Permission, words: &'static str) -> AnyView {
        let checked = Signal::derive(move || self.my_rights.get().contains(permission));
        // What this person doesn't have themselves, they can't give.
        let disabled = Signal::derive(move || {
            !self.page.can() || may(|rights| rights.give_bot(permission)).is_err()
        });
        let change = Callback::new(move |on| {
            let one = Permissions::of(&[permission]);
            self.my_rights.update(|rights| {
                *rights = if on {
                    rights.with(one)
                } else {
                    rights.without(one)
                };
            });
        });
        let caution = caution(permission).map(|words| view! { <p class="hint">{words}</p> });
        view! {
            <Toggle label=words checked disabled on_change=change />
            {caution}
        }
        .into_any()
    }

    fn channel(self, id: Id, name: String) -> AnyView {
        let own = id.clone();
        let checked = Signal::derive(move || {
            self.my_places
                .with(|places| places.as_ref().is_some_and(|places| places.contains(&own)))
        });
        let change = Callback::new(move |on| {
            self.my_places.update(|places| {
                let Some(places) = places else { return };
                if on {
                    places.insert(id.clone());
                } else {
                    places.remove(&id);
                }
            });
        });
        let disabled = Signal::derive(move || !self.page.can());
        view! { <Toggle label=name checked disabled on_change=change /> }.into_any()
    }

    fn channels(self) -> AnyView {
        let all = Memo::new(|_| {
            let channels = workspace().channels().get().into_values();
            let own = channels.filter(|one| !one.kind.is_direct());
            own.map(|one| (one.id.clone(), workspace().title(&one)))
                .collect::<Vec<_>>()
        });
        let unseen = move || {
            let places = self.my_places.get()?;
            let hidden = all.with(|all| {
                let seen: BTreeSet<&Id> = all.iter().map(|(id, _)| id).collect();
                places.iter().filter(|id| !seen.contains(id)).count()
            });
            (hidden > 0).then(|| format!("And {hidden} that you can't see. They stay."))
        };
        let rows = move || {
            let all = all.get().into_iter();
            all.map(|(id, name)| self.channel(id, name)).collect_view()
        };
        view! {
            {rows}
            <p class="hint">{unseen}</p>
        }
        .into_any()
    }

    fn save(self) {
        let (grants, places) = (
            self.my_rights.get_untracked(),
            self.my_places.get_untracked(),
        );
        let list = |places: Places| places.map(|places| places.into_iter().collect());
        let command = SetGrants {
            bot: self.page.id(),
            grants,
            channels: list(places.clone()),
            before: Some(Granted {
                grants: self.rights.get_untracked(),
                channels: list(self.places.get_untracked()),
            }),
        };
        self.page.all.then(command, move |()| {
            self.rights.try_set(grants);
            self.places.try_set(places);
            self.meanwhile.try_set(false);
            self.page.shell.say("Saved. It counts at once.");
        });
    }
}

pub fn part(page: Page) -> AnyView {
    let scope = Scope {
        page,
        rights: RwSignal::new(Permissions::NONE),
        places: RwSignal::new(None),
        my_rights: RwSignal::new(Permissions::NONE),
        my_places: RwSignal::new(None),
        meanwhile: RwSignal::new(false),
    };
    // The list of bots only says how many channels each has.
    let question = GetGrants { bot: page.id() };
    let granted = Asked::new(page.shell, question).follow(overview::STREAM, &["bot"]);
    Effect::new(move |_| {
        if let Some(Granted { grants, channels }) = granted.get() {
            let places = channels.map(|places| places.into_iter().collect());
            scope.follow(grants, places);
        }
    });
    page.shell
        .protect(Signal::derive(move || scope.is_changed()));
    let everywhere = Signal::derive(move || scope.my_places.with(Option::is_none));
    let switch = Callback::new(move |on: bool| {
        scope.my_places.set((!on).then(BTreeSet::new));
    });
    let groups = move || {
        let groups = RIGHTS.into_iter().filter_map(|(title, rights)| {
            let own = rights.iter().filter(|(one, _)| !BLOCKED.contains(*one));
            let own: Vec<AnyView> = own.map(|(one, words)| scope.right(*one, words)).collect();
            (!own.is_empty()).then(|| {
                view! {
                    <fieldset class="rights">
                        <legend>{title}</legend>
                        {own}
                    </fieldset>
                }
                .into_any()
            })
        });
        groups.collect::<Vec<AnyView>>()
    };
    let content = view! {
        <p class="hint">
            "You can give only what you have yourself. No bot can manage the workspace, its roles, invites, bots or webhooks, read the audit log, or let guests into calls."
        </p>
        {granted.state()}
        // Until it is known, it would look as if the bot had no rights and were everywhere.
        <Show when=move || granted.with(|_| ()).is_some()>
            {groups()}
            <fieldset class="rights">
                <legend>"Where"</legend>
                <Toggle
                    label="In every channel that these rights reach"
                    checked=everywhere
                    disabled=Signal::derive(move || !page.can())
                    on_change=switch
                />
                <Show when=move || !everywhere.get()>{scope.channels()}</Show>
            </fieldset>
            <Show when=move || scope.meanwhile.get()>
                <p class="problem" role="alert">
                    "Somebody else has changed the channels meanwhile. Yours take their place when you save."
                </p>
            </Show>
            <button
                class="button primary"
                type="button"
                disabled=move || !page.can() || !scope.is_changed()
                on:click=move |_| scope.save()
            >
                "Save the rights"
            </button>
        </Show>
    };
    Page::part("What it may do", content.into_any())
}
