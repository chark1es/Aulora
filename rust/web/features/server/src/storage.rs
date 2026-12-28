//! How much room there is, and how large one file can be.
use aulora_api::administration::{GetOverview, STREAM, SetStorage};
use aulora_client_settings::amount::{bytes, parse_bytes, size};
use aulora_web_shell::Shell;
use aulora_web_ui::Show;
use aulora_web_workspace::asked::{Asked, Text, fact, list};
use leptos::prelude::*;

const AMOUNT: &str = "Enter a size such as 25 MB or 2 GiB. 0 means no limit.";
const WAITS: &str = "Choose first which text to keep.";

pub fn page(shell: Shell) -> AnyView {
    let found = Asked::new(shell, GetOverview {}).follow(STREAM, &["storage", "overview"]);
    let (quota, largest) = (Text::new(""), Text::new(""));
    Effect::new(move |_| {
        if let Some(storage) = found.with(|found| found.storage) {
            quota.follow(bytes(storage.quota_bytes));
            largest.follow(bytes(storage.largest_upload()));
        }
    });
    shell.protect(Signal::derive(move || {
        quota.is_changed() || largest.is_changed()
    }));
    let problem = RwSignal::new(None::<&'static str>);
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let (Some(all), Some(one)) = (quota.ready(), largest.ready()) else {
            return problem.set(Some(WAITS));
        };
        let (Some(quota_bytes), Some(max_upload_bytes)) = (parse_bytes(&all), parse_bytes(&one))
        else {
            return problem.set(Some(AMOUNT));
        };
        problem.set(None);
        let command = SetStorage {
            quota_bytes,
            max_upload_bytes,
        };
        found.then(command, move |()| {
            quota.saved(all);
            largest.saved(one);
            shell.say("Saved");
        });
    };
    let used = move || {
        let storage = found.with(|found| found.storage)?;
        let used = storage.used_bytes.map(|used| size(used.value));
        let used = used.unwrap_or_else(|| "Not counted yet".into());
        Some(list("Room", vec![fact("Used by files", used)]))
    };
    view! {
        {found.state()}
        {used}
        <Show when=move || found.with(|_| ()).is_some()>
            <form on:submit=save>
                <h2>"Limits"</h2>
                <p class="hint">"These win over what the deployment says."</p>
                {quota.field("All files together", "Such as 50 GiB. 0 means no limit.")}
                {largest.field("Largest upload", "At most 16 GiB.")}
                <p class="problem" role="alert">
                    {move || problem.get()}
                </p>
                <button class="button primary" type="submit">
                    "Save"
                </button>
            </form>
        </Show>
    }
    .into_any()
}
