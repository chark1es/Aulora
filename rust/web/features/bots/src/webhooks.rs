//! Webhooks: addresses at which other programs post into a channel.
use crate::used;
use aulora_api::{
    Id,
    access::Permission,
    webhooks::{CreateWebhook, DeleteWebhook, SetWebhookToken, UpdateWebhook, Webhook, Webhooks},
};
use aulora_client_settings::{secret, words};
use aulora_web_identity::act;
use aulora_web_shell::{Place, Shell};
use aulora_web_ui::{Dialog, Show, Text, TextField, empties};
use aulora_web_workspace::{
    asked::{Asked, NO_CHANCE, Once, Pick, Sure, button, list, origin, random, row},
    places_with, workspace,
};
use leptos::{prelude::*, task::spawn_local};

#[derive(Clone, Copy)]
struct Page {
    shell: Shell,
    found: Asked<Vec<Webhook>>,
    once: Once,
    sure: Sure,
    /// The channels where this person may have webhooks.
    places: Signal<Vec<(String, String)>>,
    /// The one that is being changed.
    changing: RwSignal<Option<Webhook>>,
    open: RwSignal<bool>,
    name: Text,
    channel: Pick,
    /// The channel that it had when they changed it.
    seen: RwSignal<String>,
    /// Somebody else has moved it too.
    moved: RwSignal<bool>,
}

impl Page {
    /// Makes a secret, lets the server keep what recognizes it, and shows it.
    fn give(self, name: String, id: &Id, token: &str) {
        let address = secret::webhook_address(&origin(), id, token);
        self.once.show(
            format!("The address of {name}"),
            vec![("Whoever knows this address can post", address)],
        );
    }

    fn renew(self, webhook: Webhook) {
        let Some(random) = random() else {
            return self.shell.tell(NO_CHANCE);
        };
        let token = secret::webhook_token(&random);
        let Webhook { id, name, .. } = webhook;
        let command = SetWebhookToken {
            webhook: id.clone(),
            token: token.clone(),
        };
        self.found
            .then(command, move |()| self.give(name, &id, &token));
    }

    fn row(self, one: Webhook) -> AnyView {
        let places = self.places.get();
        let place = places.iter().find(|(id, _)| id == one.channel.as_str());
        let place = place.map_or("a channel that you can't see", |(_, name)| &**name);
        let by = workspace().name(&one.created_by);
        let mut detail = format!(
            "Posts in {place} · made by {by} · {}",
            used(one.last_used_at)
        );
        if one.lost {
            detail = format!("{}. {detail}", words::WEBHOOK_LOST);
        }
        let name = one.name.clone();
        let (renewed, changed, deleted) = (one.clone(), one.clone(), one);
        let renew = button("New address", name.clone(), move || {
            let webhook = renewed.clone();
            self.sure.ask(
                format!("Make a new address for {}?", webhook.name),
                "The old address stops working at once.",
                "Make a new address",
                move || self.renew(webhook.clone()),
            );
        });
        let change = button("Change", name.clone(), move || {
            self.name.reset(changed.name.clone());
            self.channel.set(changed.channel.to_string());
            self.seen.set(changed.channel.to_string());
            self.moved.set(false);
            self.changing.set(Some(changed.clone()));
            self.open.set(true);
        });
        let delete = button("Delete", name.clone(), move || {
            let webhook = deleted.id.clone();
            self.sure.ask(
                format!("Delete the webhook {}?", deleted.name),
                "Its address stops working. What it posted stays.",
                "Delete",
                move || {
                    let webhook = webhook.clone();
                    self.found.run(DeleteWebhook { webhook });
                },
            );
        });
        let buttons = view! { {renew} {change} {delete} };
        row(name, detail, buttons.into_any())
    }

    /// Somebody else can change the same one meanwhile.
    fn follow(self) {
        let own = self
            .changing
            .with(|own| own.as_ref().map(|own| own.id.clone()));
        let now = self.found.with(|all| {
            let now = all.iter().find(|one| Some(&one.id) == own.as_ref());
            now.map(|now| (now.name.clone(), now.channel.to_string()))
        });
        let Some((name, channel)) = now.flatten() else {
            return;
        };
        self.name.follow(name);
        let (seen, own) = (self.seen.get_untracked(), self.channel.now());
        if channel == seen {
            return;
        }
        if own == seen {
            self.channel.set(channel.clone());
        } else if own != channel {
            self.moved.set(true);
        }
        self.seen.set(channel);
    }

    fn editor(self) -> AnyView {
        Effect::new(move |_| self.follow());
        let changed = move || self.open.get() && self.name.is_changed();
        self.shell.protect(Signal::derive(changed));
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            // Both names stand there while somebody has to choose.
            let (Some(own), Some(_)) = (self.changing.get_untracked(), self.name.ready()) else {
                return;
            };
            // Only what is different, and what it was, so that nobody else's change is lost.
            let (name, seen) = (self.name.change(), Id::new(self.seen.get_untracked()));
            let channel = Id::new(self.channel.now()).filter(|id| Some(id) != seen.as_ref());
            let command = UpdateWebhook {
                webhook: own.id,
                before_name: name.as_ref().map(|_| self.name.seen()),
                name,
                before_channel: seen.filter(|_| channel.is_some()),
                channel,
            };
            self.moved.set(false);
            spawn_local(async move {
                if act(self.shell, &command).await.is_some() {
                    self.open.try_set(false);
                }
                // No stream announces them. After a refusal it shows what the other one did.
                self.found.load();
            });
        };
        let places = self.places;
        let elsewhere = move || {
            let place = self.moved.get().then(|| self.seen.get())?;
            let name = places.with(|places| {
                let place = places.iter().find(|(id, _)| *id == place);
                place.map_or("another channel".to_owned(), |(_, name)| name.clone())
            });
            Some(format!(
                "Somebody else has moved it to {name} meanwhile. Save again to put yours in its place."
            ))
        };
        view! {
            <Dialog open=self.open title="Change the webhook">
                <form on:submit=save>
                    <TextField label="Name" value=self.name.value />
                    {self.name.meanwhile()}
                    {self.channel.field("Posts in")}
                    <p class="problem" role="alert">
                        {elsewhere}
                    </p>
                    <button class="button primary" type="submit">
                        "Save"
                    </button>
                </form>
            </Dialog>
        }
        .into_any()
    }
}

pub fn page(shell: Shell, place: Place) -> AnyView {
    let places = Memo::new(|_| {
        let own = places_with(Permission::ManageWebhooks).into_iter();
        own.map(|(id, name)| (id.to_string(), name))
            .collect::<Vec<_>>()
    });
    let places: Signal<Vec<(String, String)>> = places.into();
    let page = Page {
        shell,
        found: Asked::new(shell, Webhooks {}).seen(place.visible),
        once: Once::for_page(),
        sure: Sure::for_page(),
        places,
        changing: RwSignal::new(None),
        open: RwSignal::new(false),
        name: Text::new(""),
        channel: Pick::new(places),
        seen: RwSignal::new(String::new()),
        moved: RwSignal::new(false),
    };
    let (name, channel) = (RwSignal::new(String::new()), Pick::new(places));
    let make = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(channel) = Id::new(channel.now()) else {
            return;
        };
        let Some(random) = random() else {
            return shell.tell(NO_CHANCE);
        };
        let (token, called) = (secret::webhook_token(&random), name.get_untracked());
        let command = CreateWebhook {
            channel,
            name: called.clone(),
            token: token.clone(),
        };
        let empty = empties(name);
        page.found.then(command, move |id| {
            empty();
            page.give(called, &id, &token);
        });
    };
    let shown = move || {
        let all = page.found.get()?;
        if all.is_empty() {
            return Some(view! { <p>"There are none yet."</p> }.into_any());
        }
        let rows = all.into_iter().map(|one| page.row(one)).collect();
        Some(list("Those that you can change", rows))
    };
    view! {
        <p>"A webhook is an address. What another program sends there is posted in a channel."</p>
        {page.found.state()}
        <Show
            when=move || places.with(|places| !places.is_empty())
            fallback=|| view! { <p>"You can't have webhooks in any channel."</p> }
        >
            <form on:submit=make>
                <h2>"New webhook"</h2>
                <TextField label="Name" value=name />
                {channel.field("Channel")}
                <button class="button primary" type="submit">
                    "Make the webhook"
                </button>
            </form>
        </Show>
        {shown}
        {page.editor()}
        {page.once.dialog()}
        {page.sure.dialog()}
    }
    .into_any()
}
