//! How much someone hears of one place: the whole workspace, or one channel or conversation.
use crate::{rules, start::Which};
use aulora_api::notifications::{Level, Mute};
use aulora_client_notices::{Chosen, Edit, Joins, Same, Scope};
use aulora_web_identity::moment;
use aulora_web_shell::{Place, Shell};
use aulora_web_ui::{Choice, Show, Toggle};
use leptos::prelude::*;

const HOUR: i64 = 60 * 60 * 1000;
/// The other apps have the same words.
const MEANT: &str = "What is meant for you";
const MEANT_IS: &str = "What is meant for you: Mentions, conversations and calls.";

fn word(level: Option<Level>) -> &'static str {
    match level {
        Some(Level::All) => "all",
        Some(Level::Mentions) => "mentions",
        Some(Level::Nothing) => "nothing",
        None => "same",
    }
}

fn level(word: &str) -> Option<Level> {
    match word {
        "all" => Some(Level::All),
        "mentions" => Some(Level::Mentions),
        "nothing" => Some(Level::Nothing),
        _ => None,
    }
}

/// What is chosen, in few words for a list.
pub(crate) fn summary(chosen: &Chosen, now: i64) -> Option<String> {
    let level = match chosen.level {
        Same::Yes(Some(Level::All)) => Some("All messages"),
        Same::Yes(Some(Level::Mentions)) => Some(MEANT),
        Same::Yes(Some(Level::Nothing)) => Some("Nothing"),
        Same::Yes(None) | Same::Mixed => None,
    };
    let muted = matches!(chosen.mute, Same::Yes(Some(mute)) if mute.applies(now));
    let everyone = matches!(chosen.no_broadcasts, Same::Yes(Some(true)));
    let all = [
        level,
        muted.then_some("Muted"),
        everyone.then_some("Without @everyone"),
    ];
    let all: Vec<_> = all.into_iter().flatten().collect();
    (!all.is_empty()).then(|| all.join(" · "))
}

/// The questions about one place.
pub(crate) fn place(shell: Shell, scope: Scope) -> AnyView {
    let whole = scope == Scope::Workspace;
    let scope = StoredValue::new(scope);
    let chosen = Memo::new(move |_| rules::chosen(&scope.get_value()));
    let level_now = Signal::derive(move || {
        chosen.with(|chosen| match chosen.as_ref().map(|chosen| chosen.level) {
            Some(Same::Yes(None)) if whole => "all".to_owned(),
            Some(Same::Yes(level)) => word(level).to_owned(),
            _ => String::new(),
        })
    });
    let mute = Memo::new(move |_| {
        let now = shell.live().server_time();
        chosen.with(|chosen| match chosen.as_ref().map(|chosen| chosen.mute) {
            Some(Same::Yes(mute)) => mute.filter(|mute| mute.applies(now)),
            _ => None,
        })
    });
    let mute_now = Signal::derive(move || {
        let word = match mute.get() {
            None => "no",
            Some(Mute::Forever) => "forever",
            Some(Mute::Until(_)) => "until",
        };
        word.to_owned()
    });
    let mutes = Signal::derive(move || {
        let fixed = [
            ("no", "Not muted"),
            ("1", "For an hour"),
            ("8", "For 8 hours"),
            ("forever", "Until I change it"),
        ];
        let mut all: Vec<_> = fixed
            .map(|(id, name)| (id.to_owned(), name.to_owned()))
            .into();
        if let Some(Mute::Until(at)) = mute.get() {
            all.push(("until".into(), format!("Until {}", moment(at))));
        }
        all
    });
    let levels = Signal::derive(move || {
        let same = (!whole).then_some(("same", "As the workspace"));
        let rest = [
            ("all", "All messages"),
            ("mentions", MEANT),
            ("nothing", "Nothing"),
        ];
        let all = same.into_iter().chain(rest);
        all.map(|(id, name)| (id.to_owned(), name.to_owned()))
            .collect::<Vec<(String, String)>>()
    });
    // Everything of a channel is only for those who are in it.
    let joins = Memo::new(move |_| chosen.with(|chosen| chosen.as_ref().map(|own| own.joins)));
    let hint = Signal::derive(move || {
        let words = [joins.get().and_then(Joins::words), Some(MEANT_IS)];
        Some(words.into_iter().flatten().collect::<Vec<_>>().join(" "))
    });
    let off = Signal::derive(move || (joins.get() == Some(Joins::Refused)).then_some("all"));
    let everyone = Signal::derive(move || {
        chosen.with(|chosen| {
            let no = chosen.as_ref().map(|chosen| chosen.no_broadcasts);
            !matches!(no, Some(Same::Yes(Some(true))))
        })
    });
    let set_level = move |word: String| {
        rules::choose(Edit::Level(scope.get_value(), level(&word)));
    };
    let set_mute = move |word: String| {
        // From the moment of the click, by the server's clock.
        let after = |hours: i64| Mute::Until(shell.live().server_time() + hours * HOUR);
        let mute = match word.as_str() {
            "1" => Some(after(1)),
            "8" => Some(after(8)),
            "forever" => Some(Mute::Forever),
            "until" => return,
            _ => None,
        };
        rules::choose(Edit::Mute(scope.get_value(), mute));
    };
    let set_everyone = move |on: bool| {
        rules::choose(Edit::NoBroadcasts(scope.get_value(), Some(!on)));
    };
    view! {
        <Show
            when=move || chosen.with(Option::is_some)
            fallback=|| view! { <p class="hint">"Your choices aren't here yet."</p> }
        >
            <Choice
                label="Notify me about"
                options=levels
                value=level_now
                on_change=set_level
                off
                hint
            />
            <Choice label="Mute" options=mutes value=mute_now on_change=set_mute />
            <Toggle
                label="Also @everyone and @here"
                checked=everyone
                on_change=set_everyone
            />
            <Show when=move || chosen.with(|own| own.as_ref().is_some_and(|own| own.saving))>
                <p class="hint" role="status">
                    "Not saved yet. This is sent as soon as there is a connection."
                </p>
            </Show>
        </Show>
    }
    .into_any()
}

/// The part behind [`crate::ChannelNotices`].
pub fn channel(shell: Shell, _: Option<Place>) -> AnyView {
    let Some(Which(channel)) = use_context::<Which>() else {
        return ().into_any();
    };
    rules::once(shell, move || place(shell, Scope::Channel(channel.clone())))
}
