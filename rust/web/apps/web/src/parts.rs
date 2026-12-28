//! What is loaded after the first screen. `build.sh` cuts the client apart at
//! these functions: whatever only they reach goes into the part, which has the
//! name of the attribute. Reach it from anywhere else, and it moves back.
use aulora_web_calls::{Engine, Kit, MakeWriter, Voices};
use aulora_web_shell::{Draw, Loading, Part, View};
use leptos::{
    prelude::*,
    task::spawn_local,
    wasm_split::{SplitLoaderError, wasm_split},
};

type Found = Result<Draw, SplitLoaderError>;

/// `part!(name of the part, its function, what it draws)`
macro_rules! part {
    ($part:ident, $name:ident, $constant:ident, $draw:expr) => {
        #[wasm_split($part, wasm_split_path = leptos::wasm_split, fallible)]
        fn $name() -> Found {
            let draw: Draw = $draw;
            Ok(draw)
        }
        pub const $constant: Part = || -> Loading { Box::pin(async { $name().await.ok() }) };
    };
}

macro_rules! feature {
    ($feature:expr) => {
        |shell, place| place.map_or_else(|| ().into_any(), |place| $feature.view(shell, place))
    };
}

part!(sign_in, draw_sign_in, SIGN_IN, |shell, _| {
    aulora_web_identity::sign_in(shell)
});
part!(
    sign_in,
    draw_recovery,
    RECOVERY,
    feature!(aulora_web_identity::Recovery)
);
part!(settings, draw_preferences, PREFERENCES, feature!(SETTINGS));
part!(settings, end_visit, VISIT, |shell, _| {
    aulora_web_identity::finish_visit(shell);
    ().into_any()
});
part!(
    people,
    draw_people,
    PEOPLE,
    feature!(aulora_web_workspace::People)
);
part!(
    people,
    draw_invitation,
    INVITATION,
    feature!(aulora_web_workspace::Invitation)
);
pub const MEETINGS_PAGE: aulora_web_meetings::Meetings = aulora_web_meetings::Meetings {
    library: TRANSCRIPTS,
    transcript: TRANSCRIPT,
};
part!(meetings, draw_meetings, MEETINGS, feature!(MEETINGS_PAGE));
part!(library, draw_library, TRANSCRIPTS, |shell, _| {
    aulora_web_meetings::library(shell, TRANSCRIPTION)
});
part!(
    transcription,
    draw_transcription,
    TRANSCRIPTION,
    |shell, _| { aulora_web_meetings::transcription(shell) }
);
part!(transcripts, draw_transcript, TRANSCRIPT, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_meetings::transcript(shell, place),
    )
});
part!(transcripts, draw_text, TEXT, |shell, _| {
    aulora_web_meetings::text(shell)
});
part!(doors, draw_doors, DOORS, |_, _| {
    aulora_web_meetings::everywhere(aulora_web_meetings::Dialogs {
        form: PLANNING,
        links: LINKS,
    })
});
part!(planning, draw_planning, PLANNING, |_, _| {
    aulora_web_meetings::form()
});
part!(links, draw_links, LINKS, |_, _| aulora_web_meetings::links(
));
part!(calls, draw_calls, CALLS, |shell, _| {
    aulora_web_calls::everywhere(shell, DEVICES, SMALL)
});
part!(calls, draw_call_rail, CALL_RAIL, |_, _| {
    aulora_web_calls::rail()
});
part!(small, draw_small, SMALL, |_, _| aulora_web_calls::small());
part!(devices, draw_devices, DEVICES, |_, _| {
    aulora_web_calls::devices()
});
pub const CALL_PAGE: aulora_web_calls::Calls = aulora_web_calls::Calls {
    stage: STAGE,
    moderate: MODERATE,
};
part!(calls, draw_call, CALL, feature!(CALL_PAGE));
part!(stage, draw_stage, STAGE, |_, _| aulora_web_calls::stage());
part!(moderate, draw_moderate, MODERATE, |_, _| {
    aulora_web_calls::moderate()
});

/// The way of a voice into a transcript, for the first call that has one.
#[wasm_split(voice, wasm_split_path = leptos::wasm_split, fallible)]
fn call_voice() -> Result<MakeWriter, SplitLoaderError> {
    Ok(aulora_web_calls::voice())
}
pub const CALL_VOICE: Voices = || Box::pin(async { call_voice().await.ok() });

/// Sound and pictures, for whoever joins a call. It draws nothing.
#[wasm_split(call, wasm_split_path = leptos::wasm_split, fallible)]
fn call_engine() -> Result<Kit, SplitLoaderError> {
    Ok(aulora_web_calls::engine())
}
/// The stage follows it, and is there when somebody opens the page of the call.
pub const CALL_ENGINE: Engine = || {
    Box::pin(async {
        let open = call_engine().await.ok();
        spawn_local(async {
            // If it fails, the page asks again and says so.
            let _ = STAGE().await;
        });
        open
    })
};
/// A feature with settings of its own adds a [`Group`](aulora_web_identity::Group).
pub const SETTINGS: aulora_web_identity::Preferences = aulora_web_identity::Preferences {
    groups: &[aulora_web_identity::Group {
        section: "sound",
        title: "Sound and camera",
        part: DEVICES,
    }],
};
pub const ADMINISTRATION: aulora_web_workspace::Admin = aulora_web_workspace::Admin {
    pages: ADMIN,
    server: SERVER,
    bots: BOTS,
    bot: BOT,
    comings: COMINGS,
};
part!(admin, draw_admin, ADMIN, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_workspace::pages(shell, place),
    )
});
part!(comings, draw_comings, COMINGS, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_workspace::comings(shell, place),
    )
});
part!(server, draw_server, SERVER, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_server::page(shell, place),
    )
});
part!(bots, draw_bots, BOTS, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_bots::page(shell, place),
    )
});
part!(bot, draw_bot, BOT, |shell, place| {
    place.map_or_else(|| ().into_any(), |place| aulora_web_bots::one(shell, place))
});
pub const BOARDS: aulora_web_board::Boards = aulora_web_board::Boards {
    card: CARD,
    settings: BOARD_SETTINGS,
};
part!(board, draw_board, BOARD, feature!(BOARDS));
part!(card, draw_card, CARD, |_, _| aulora_web_board::card());
part!(
    board_settings,
    draw_board_settings,
    BOARD_SETTINGS,
    |_, _| { aulora_web_board::settings() }
);
pub const LIBRARY: aulora_web_notes::Notes = aulora_web_notes::Notes { note: NOTE };
part!(notes, draw_notes, NOTES, feature!(LIBRARY));
part!(note, draw_note, NOTE, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_notes::one(shell, place),
    )
});
