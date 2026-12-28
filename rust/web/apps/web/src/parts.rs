//! What is loaded after the first screen. `build.sh` cuts the client apart at
//! these functions: whatever only they reach goes into the part, which has the
//! name of the attribute. Reach it from anywhere else, and it moves back.
use aulora_web_shell::{Draw, Loading, Part, View};
use leptos::{
    prelude::*,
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
part!(
    admin,
    draw_admin,
    ADMIN,
    feature!(aulora_web_workspace::Admin)
);
/// A feature with settings of its own adds a [`Group`](aulora_web_identity::Group).
pub const SETTINGS: aulora_web_identity::Preferences = aulora_web_identity::Preferences {
    groups: &[aulora_web_identity::Group {
        section: "notifications",
        title: "Notifications",
        part: NOTICE_SETTINGS,
    }],
};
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
pub const NOTICES: aulora_web_notices::Parts = aulora_web_notices::Parts {
    engine: NOTICE_ENGINE,
    channel: NOTICE_CHANNEL,
};
part!(notices, run_notices, NOTICE_ENGINE, |shell, place| {
    aulora_web_notices::engine(shell, place)
});
part!(
    notice_settings,
    draw_channel,
    NOTICE_CHANNEL,
    |shell, place| { aulora_web_notices::channel(shell, place) }
);
part!(
    notice_settings,
    draw_notices,
    NOTICE_SETTINGS,
    |shell, place| { aulora_web_notices::settings(shell, place) }
);
part!(note, draw_note, NOTE, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_notes::one(shell, place),
    )
});
