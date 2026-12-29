//! The signed-in web client: the shell with every feature.
#![cfg(target_family = "wasm")]
mod parts;

use aulora_api::{Id, access::ChannelKind};
use aulora_web_calls::{Facts, Powers, Room};
use aulora_web_shell::{Later, Options, Route, Shell, View, later, piece, run};
use aulora_web_workspace::workspace;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

/// Each package adds its lines, in the order of the rail.
fn features() -> Vec<Box<dyn View>> {
    vec![
        Box::new(parts::WAITING),
        Box::new(aulora_web_chat::Chat),
        Box::new(Later(parts::CALL_PAGE, parts::CALL)),
        Box::new(Later(parts::MEETINGS_PAGE, parts::MEETINGS)),
        Box::new(parts::BOARDS),
        Box::new(Later(parts::LIBRARY, parts::NOTES)),
        Box::new(Later(parts::DAYS, parts::CALENDAR)),
        Box::new(Later(parts::GITHUB_PAGES, parts::GITHUB)),
        Box::new(Later(parts::SHELVES, parts::FILES)),
        Box::new(Later(aulora_web_workspace::People, parts::PEOPLE)),
        Box::new(Later(aulora_web_workspace::Invitation, parts::INVITATION)),
        Box::new(Later(parts::SETTINGS, parts::PREFERENCES)),
        Box::new(Later(aulora_web_identity::Recovery, parts::RECOVERY)),
        Box::new(parts::ADMINISTRATION),
    ]
}

/// Each part finds the ones before it.
fn begin(shell: Shell) {
    aulora_web_ui::begin_faces(parts::PAINTER);
    aulora_web_identity::begin(shell, parts::VISIT, parts::PROOF);
    aulora_web_workspace::begin(shell, parts::DIALOGS, parts::JOIN, parts::EMOJIS);
    aulora_web_attachments::begin(shell, parts::ATTACHMENTS);
    aulora_web_connections::begin(shell);
    aulora_web_notices::begin(shell, parts::NOTICES);
    aulora_web_chat::begin(shell, parts::CHAT);
    aulora_web_chat::under_channels(aulora_web_calls::occupants);
    aulora_web_calls::begin(
        shell,
        parts::CALL_ENGINE,
        parts::CALL_VOICE,
        parts::CALL_COVER,
    );
    aulora_web_meetings::begin(shell);
}

/// What calls need to know of the workspace and of meetings. Only for their part.
fn facts() -> Facts {
    Facts {
        person: |id| workspace().name(id),
        channel: |id| {
            let channel = workspace().channel(id)?;
            Some(Room {
                title: workspace().title(&channel),
                voice: channel.kind == ChannelKind::Voice,
                direct: channel.kind.is_direct(),
            })
        },
        switched_on: || {
            let about = workspace().about();
            about.with(|about| about.as_ref().map(|about| about.voice_enabled))
        },
        owner: || workspace().is_owner(),
        meeting: aulora_web_meetings::title,
        invites: aulora_web_meetings::invites,
        invite: aulora_web_meetings::invite,
        powers,
        transcribes: aulora_web_meetings::transcribes,
        reads: aulora_web_meetings::reads,
        silence: aulora_web_notices::silence,
        declined: aulora_web_notices::declined,
        floats: || {
            let about = workspace().about();
            about.with(|about| about.as_ref().is_none_or(|about| about.pip_video_enabled))
        },
        lowers: || {
            let about = workspace().about();
            about.with(|about| {
                about
                    .as_ref()
                    .is_none_or(|about| about.video_reduction_enabled)
            })
        },
        text: |id| aulora_web_meetings::along(id, parts::TEXT),
    }
}

/// The rights in the channel count, and in the workspace for a room of its own.
fn powers(call: &Id, channel: Option<&Id>) -> Powers {
    let hosts = aulora_web_meetings::hosts(call);
    let Some(channel) = channel else {
        let me = workspace().me();
        let held = me.with(|me| me.as_ref().map(|me| me.permissions));
        return Powers::of(held.unwrap_or_default(), hosts, false);
    };
    let channel = workspace().channel(channel);
    channel.map_or_else(Powers::default, |channel| {
        Powers::of(channel.permissions, hosts, channel.kind.is_direct())
    })
}

fn sign_in(shell: Shell) -> AnyView {
    later(shell, "Sign in to Aulora", parts::SIGN_IN, None)
}

fn above(shell: Shell) -> AnyView {
    view! {
        {aulora_web_identity::above(shell)}
        {aulora_web_workspace::above(shell)}
        {aulora_web_notices::above(shell)}
        {aulora_web_chat::above(shell)}
        {aulora_web_calls::above(shell, parts::CALLS)}
        {aulora_web_meetings::above(shell, parts::DOORS)}
    }
    .into_any()
}

#[wasm_bindgen(start)]
pub fn start() {
    // Before anything else reads the address: it can hold a secret.
    aulora_web_identity::arrive();
    run(Options {
        begin,
        above,
        rail_end: |shell| aulora_web_calls::rail_end(shell, parts::CALL_RAIL),
        home_end: |shell| piece(shell, parts::THEME, "stack"),
        start: Some(Route::Chat),
        // The last one first. What few people ever open comes when they do: the
        // pages about the server, and those about bots.
        parts: vec![
            parts::ADMIN,
            parts::SIGN_IN,
            parts::CONNECTIONS,
            parts::PREFERENCES,
            parts::HERE,
            parts::EMOJI,
            parts::JUMP,
            parts::PEOPLE,
            parts::BOARD_SETTINGS,
            parts::GITHUB_CARDS,
            parts::GITHUB,
            parts::CALENDAR_DIALOGS,
            parts::CALENDAR,
            parts::BOARD_LIST,
            parts::BOARD_TOOLS,
            parts::CARD,
            parts::FOLDER,
            parts::PAGES,
            parts::SHEET,
            parts::PAPER,
            parts::HITS,
            parts::VERSIONS,
            parts::FILE_DIALOG,
            parts::FILE,
            parts::FILES,
            parts::NOTE,
            parts::NOTES,
            parts::LINKS,
            parts::PLANNING,
            parts::MEETINGS,
            parts::BOARD,
            parts::FOR_YOU,
            parts::TRAY,
            parts::ATTACHED,
            parts::DIALOGS,
            parts::THREADS,
            // On nearly every page.
            parts::FACES,
        ],
        log: Some(parts::ERROR_LOG),
        ..Options::new(features(), sign_in)
    });
}
