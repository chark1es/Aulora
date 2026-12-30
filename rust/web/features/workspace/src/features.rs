//! Switching the optional parts of Aulora on and off, and the settings for calls.
use crate::{
    asked::{Asked, Text},
    workspace,
};
use aulora_api::{
    access::{Addon, GetSettings, Permission, SetAddon, Settings, UpdateSettings},
    connections::{GetSetup, Setup},
    transcripts::{GetTranscriptionSettings, TranscriptionSettings},
};
use aulora_client_settings::{
    features::{Equipment, PEOPLE_IN_A_CALL, UNCHANGED, about, people_in_a_call},
    words::{ADDONS, addon as name},
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Show, Toggle};
use leptos::prelude::*;

#[derive(Clone, Copy)]
struct Page {
    shell: Shell,
    found: Asked<Settings>,
    /// Only for those who may ask.
    setups: Option<Asked<Vec<Setup>>>,
    transcripts: Option<Asked<TranscriptionSettings>>,
}

impl Page {
    /// Tracks everything that the server has said about itself.
    fn equipment<R>(self, read: impl FnOnce(Equipment<'_>) -> R) -> R {
        let config = self.shell.config();
        let calls = config.with(|config| {
            let capabilities = &config.as_ref()?.capabilities;
            Some(capabilities.iter().any(|one| one == "calls"))
        });
        let transcripts = self.transcripts;
        let transcriber = transcripts.and_then(|one| one.with(|one| one.service.installed));
        let setups = self.setups.and_then(Asked::get);
        read(Equipment {
            calls,
            transcriber,
            setups: setups.as_deref(),
        })
    }

    fn part(self, addon: Addon) -> AnyView {
        let on = Signal::derive(move || {
            let found = self.found;
            found.with(|found| found.addons.contains(&addon)) == Some(true)
        });
        let lacks = Memo::new(move |_| self.equipment(|server| server.lacks(addon)));
        // One that is on can always be switched off.
        let disabled = Signal::derive(move || !on.get() && lacks.with(Option::is_some));
        let change = Callback::new(move |enabled| self.found.run(SetAddon { addon, enabled }));
        view! {
            <li>
                <Toggle label=name(addon) checked=on disabled on_change=change />
                <p class="hint">{about(addon)}</p>
                <p class="problem" role="status">
                    {move || lacks.get()}
                </p>
            </li>
        }
        .into_any()
    }

    fn switch(
        self,
        label: &'static str,
        read: fn(&Settings) -> bool,
        write: fn(bool) -> UpdateSettings,
    ) -> AnyView {
        let on = Signal::derive(move || self.found.with(read) == Some(true));
        let change = Callback::new(move |on| self.found.run(write(on)));
        view! { <Toggle label checked=on on_change=change /> }.into_any()
    }

    fn calls(self) -> AnyView {
        let most = Text::new("");
        Effect::new(move |_| {
            if let Some(count) = self.found.with(|found| found.max_call_participants) {
                most.follow(count.to_string());
            }
        });
        self.shell
            .protect(Signal::derive(move || most.is_changed()));
        let problem = RwSignal::new(None::<&'static str>);
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            let Some(typed) = most.ready() else {
                return problem.set(Some("Choose first which number to keep."));
            };
            let Some(count) = people_in_a_call(&typed) else {
                return problem.set(Some(PEOPLE_IN_A_CALL));
            };
            problem.set(None);
            let command = UpdateSettings {
                max_call_participants: Some(count),
                ..UNCHANGED
            };
            self.found.then(command, move |()| {
                most.saved(typed);
                self.shell.say("Saved");
            });
        };
        let lacks = move || self.equipment(|server| server.no_calls());
        view! {
            <section aria-label="Calls">
                <h2>"Calls"</h2>
                <p class="problem" role="status">
                    {lacks}
                </p>
                {self
                    .switch(
                        "People can call each other",
                        |now| now.voice_enabled,
                        |on| UpdateSettings { voice_enabled: Some(on), ..UNCHANGED },
                    )}
                {self
                    .switch(
                        "With their cameras",
                        |now| now.video_enabled,
                        |on| UpdateSettings { video_enabled: Some(on), ..UNCHANGED },
                    )}
                {self
                    .switch(
                        "With their screens",
                        |now| now.screen_share_enabled,
                        |on| UpdateSettings { screen_share_enabled: Some(on), ..UNCHANGED },
                    )}
                <p class="hint">
                    "Turn these two off only if they have a fault. The apps follow at once."
                </p>
                {self
                    .switch(
                        "Pictures in the small call window",
                        |now| now.pip_video_enabled,
                        |on| UpdateSettings { pip_video_enabled: Some(on), ..UNCHANGED },
                    )}
                {self
                    .switch(
                        "Lower video on a poor connection",
                        |now| now.video_reduction_enabled,
                        |on| UpdateSettings { video_reduction_enabled: Some(on), ..UNCHANGED },
                    )}
                <form on:submit=save>
                    {most.field("Most people in one call", "From 2 to 50.")}
                    <p class="problem" role="alert">
                        {move || problem.get()}
                    </p>
                    <button class="button" type="submit">
                        "Save"
                    </button>
                </form>
            </section>
        }
        .into_any()
    }
}

#[component]
pub(crate) fn FeaturesPage(shell: Shell) -> impl IntoView {
    let (owns, transcribes) = untrack(|| {
        let transcribes = Permission::ManageTranscription;
        (workspace().is_owner(), workspace().can(transcribes))
    });
    let page = Page {
        shell,
        found: Asked::new(shell, GetSettings {}).follow("workspace", &["workspace"]),
        setups: owns.then(|| Asked::new(shell, GetSetup {})),
        transcripts: transcribes.then(|| Asked::new(shell, GetTranscriptionSettings {})),
    };
    view! {
        <p>
            "Everybody whose roles allow it finds these in the list of sections. "
            <a href="/admin/roles">"Change the roles"</a>
        </p>
        <p class="hint">"Nothing is deleted when you switch one off. It is there again later."</p>
        {page.found.state()}
        // Without them nothing says that the server lacks something.
        {page.setups.map(Asked::trouble)}
        {page.transcripts.map(Asked::trouble)}
        <Show when=move || page.found.with(|_| ()).is_some()>
            <ul role="list" class="rows" aria-label="Features">
                {ADDONS.map(|addon| page.part(addon)).into_iter().collect_view()}
            </ul>
            {page.calls()}
        </Show>
    }
}
