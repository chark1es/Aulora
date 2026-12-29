//! Choosing one's own picture, and the logo of the workspace.
use crate::{
    Standing,
    asked::{NO_CHANCE, random},
    face::{emblem, face},
    workspace,
};
use aulora_api::{
    access::UpdateWorkspace,
    attachments::{Place, SetAvatar, SetLogo},
    people::RemoveAvatar,
};
use aulora_client_settings::secret::invite_code;
use aulora_web_attachments::{Arrived, Care, PICTURES, Pick, Tray};
use aulora_web_identity::run;
use aulora_web_shell::Shell;
use aulora_web_ui::Show;
use leptos::prelude::*;

/// Shown beside the picture as it is now. `set` gets what was uploaded.
fn choose(
    place: Place,
    now: AnyView,
    set: Callback<Arrived>,
    has: Signal<bool>,
    remove: Callback<()>,
) -> AnyView {
    let tray = Tray::new(place, 1, Some(set));
    // Everybody can save it, so nothing goes up that says where it was taken.
    tray.care.set_value(Care::Picture);
    view! {
        <div class="portrait">
            {now}
            <div class="stack">
                <div class="actions">
                    <Pick tray label="Choose a picture" many=false accept=PICTURES />
                    <Show when=move || has.get()>
                        <button class="button" type="button" on:click=move |_| remove.run(())>
                            "Remove it"
                        </button>
                    </Show>
                </div>
                <p class="hint">"PNG, JPEG, GIF, WebP or AVIF, at most 4 MB."</p>
                {tray.draw()}
            </div>
        </div>
    }
    .into_any()
}

/// For the settings of an account. Only members have a picture.
pub fn portrait(shell: Shell) -> AnyView {
    let user = shell.user();
    let user = Memo::new(move |_| user.get());
    let standing = workspace().standing();
    let set = Callback::new(move |arrived: Arrived| {
        let attachment = arrived.id;
        run(shell, SetAvatar { attachment }, move |()| {
            shell.say("Others see this picture now");
        });
    });
    let has = Signal::derive(move || {
        let picture = user.with(|user| workspace().picture(user.as_ref()?));
        picture.flatten().is_some()
    });
    let remove = Callback::new(move |()| {
        run(shell, RemoveAvatar {}, move |()| shell.say("Removed"));
    });
    let member = move || standing.get() == Standing::Member;
    view! {
        <Show when=member>
            <section aria-labelledby="portrait-title">
                <h2 id="portrait-title">"Your picture"</h2>
                {move || {
                    let now = face(user.get().as_ref()?, 64);
                    Some(choose(Place::Profile, now, set, has, remove))
                }}
            </section>
        </Show>
    }
    .into_any()
}

/// For the page about the workspace.
pub(crate) fn logo(shell: Shell) -> AnyView {
    let about = workspace().about();
    let set = Callback::new(move |arrived: Arrived| {
        let attachment = Some(arrived.id);
        run(shell, SetLogo { attachment }, move |()| {
            shell.say("This is the logo now");
        });
    });
    let has = Signal::derive(move || {
        let logo = about.with(|about| about.as_ref()?.logo.clone());
        logo.is_some()
    });
    let remove = Callback::new(move |()| {
        let attachment = None;
        run(shell, SetLogo { attachment }, move |()| {
            shell.say("Removed")
        });
    });
    let another = move |_| {
        // Any text gives an icon of its own.
        let Some(random) = random() else {
            return shell.tell(NO_CHANCE);
        };
        let command = UpdateWorkspace {
            name: None,
            description: None,
            icon_seed: Some(invite_code(&random)),
            before_name: None,
            before_description: None,
        };
        run(shell, command, |()| {});
    };
    view! {
        <section aria-labelledby="logo-title">
            <h2 id="logo-title">"Logo"</h2>
            <p class="hint">"Everybody sees it, also before they sign in."</p>
            {choose(Place::Workspace, emblem(64), set, has, remove)}
            <Show when=move || !has.get()>
                <button class="button" type="button" on:click=another>
                    "Draw another icon"
                </button>
            </Show>
        </section>
    }
    .into_any()
}
