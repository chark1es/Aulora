//! The audit log: who did what, with what changed.
use crate::{
    asked::{Asked, Paged, Pick, Text},
    picker::find,
    workspace,
};
use aulora_api::{
    Id,
    access::{Audit, AuditEntry, Cursor, GetSettings, UpdateSettings},
};
use aulora_client_settings::{
    audit::{GROUPS, Kind, Speaker, about, details},
    features::UNCHANGED,
    words::action,
};
use aulora_web_identity::moment;
use aulora_web_shell::Shell;
use aulora_web_ui::{Show, TextField};
use leptos::prelude::*;

/// Says the names as they are now.
struct Names;

impl Speaker for Names {
    fn name(&self, kind: Kind, id: &Id) -> Option<String> {
        let workspace = workspace();
        match kind {
            Kind::Person => Some(workspace.name(id)),
            Kind::Role => workspace.roles().with(|roles| {
                let role = roles.iter().find(|role| role.id == *id)?;
                Some(role.name.clone())
            }),
            Kind::Channel => workspace.channel(id).map(|one| workspace.title(&one)),
            Kind::Category => workspace.categories().with(|all| {
                let category = all.iter().find(|category| category.id == *id)?;
                Some(category.name.clone())
            }),
        }
    }

    fn time(&self, at: i64) -> String {
        moment(at)
    }
}

fn line(_: Paged<AuditEntry>, entry: AuditEntry) -> AnyView {
    let entry = StoredValue::new(entry);
    let (at, words) = entry.with_value(|one| (one.at, action(&one.action).to_owned()));
    let who = move || {
        entry.with_value(|one| {
            let actor = one.actor.as_ref();
            actor.map_or_else(|| "The server".to_owned(), |id| workspace().name(id))
        })
    };
    let what = move || {
        entry
            .with_value(|one| about(one, &Names))
            .map(|name| format!(": {name}"))
    };
    let more = move || {
        let lines = entry.with_value(|one| details(one, &Names));
        let lines = lines
            .into_iter()
            .map(|line| view! { <li class="hint">{line}</li> });
        lines.collect_view()
    };
    view! {
        <li>
            <p>
                <strong>{who}</strong>
                " · "
                {words}
                {what}
            </p>
            <ul role="list">{more}</ul>
            <p class="hint">{moment(at)}</p>
        </li>
    }
    .into_any()
}

#[derive(Clone, Copy)]
struct Filter {
    group: Pick,
    by: RwSignal<Option<Id>>,
    from: RwSignal<String>,
    until: RwSignal<String>,
}

impl Filter {
    fn question(self, before: Option<Cursor>) -> Audit {
        let group = self.group.now();
        Audit {
            actor: self.by.get_untracked(),
            action: (!group.is_empty()).then_some(group),
            from: crate::day_begin(&self.from.get_untracked()),
            until: crate::day_end(&self.until.get_untracked()),
            before,
        }
    }

    /// Whoever did it, found by name.
    fn person(self) -> AnyView {
        let chosen = move || {
            self.by
                .with(|by| by.as_ref().map(|id| workspace().name(id)))
        };
        let choose = Callback::new(move |id| self.by.set(Some(id)));
        view! {
            {find("Done by", "Type a name.", choose)}
            <Show when=move || self.by.with(Option::is_some)>
                <p>
                    "Only what "
                    {chosen}
                    " did. "
                    <button class="link" type="button" on:click=move |_| self.by.set(None)>
                        "Everybody"
                    </button>
                </p>
            </Show>
        }
        .into_any()
    }
}

/// How long the log is kept, which only owners decide.
fn keeping(shell: Shell) -> AnyView {
    let found = Asked::new(shell, GetSettings {}).follow("workspace", &["workspace"]);
    let days = Text::new("");
    Effect::new(move |_| {
        if let Some(now) = found.with(|found| found.audit_days) {
            days.follow(now.map(|days| days.to_string()).unwrap_or_default());
        }
    });
    shell.protect(Signal::derive(move || days.is_changed()));
    let problem = RwSignal::new(None::<&'static str>);
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(typed) = days.ready() else {
            return problem.set(Some("Choose first which number to keep."));
        };
        let Ok(count) = typed.trim().parse::<u32>() else {
            return problem.set(Some("Enter a number of days, or 0 to keep it for ever."));
        };
        problem.set(None);
        let command = UpdateSettings {
            audit_days: Some(count),
            ..UNCHANGED
        };
        found.then(command, move |()| {
            days.saved(typed);
            shell.say("Saved");
        });
    };
    // Empty says something here, so nobody may see it before it is known.
    view! {
        <section aria-label="How long it is kept">
            <h2>"How long it is kept"</h2>
            {found.state()}
            <Show when=move || found.with(|_| ()).is_some()>
                <form on:submit=save>
                    {days
                        .field(
                            "Days",
                            "0 keeps it for ever. Empty means that nobody has decided, and nothing is deleted.",
                        )}
                    <p class="problem" role="alert">
                        {move || problem.get()}
                    </p>
                    <button class="button" type="submit">
                        "Save"
                    </button>
                </form>
            </Show>
        </section>
    }
    .into_any()
}

pub(crate) fn page(shell: Shell) -> AnyView {
    let day = || RwSignal::new(String::new());
    let filter = Filter {
        group: Pick::new(Signal::derive(|| {
            let groups = GROUPS.map(|(words, group)| (group.to_owned(), words.to_owned()));
            groups.to_vec()
        })),
        by: RwSignal::new(None),
        from: day(),
        until: day(),
    };
    let list = Paged::new(shell, move |before| filter.question(before));
    // Every other choice is another list.
    Effect::new(move |before: Option<()>| {
        let _ = filter.group.get();
        filter.by.track();
        filter.from.track();
        filter.until.track();
        if before.is_some() {
            list.restart();
        }
    });
    view! {
        <form on:submit=move |event| event.prevent_default()>
            {filter.group.field("About")}
            {filter.person()}
            <TextField label="From" kind="date" value=filter.from required=false />
            <TextField label="Until" kind="date" value=filter.until required=false />
        </form>
        {list.draw("Nothing like that is in the log.", line)}
        <Show when=move || workspace().is_owner()>{keeping(shell)}</Show>
    }
    .into_any()
}
