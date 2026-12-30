//! What is loaded after the first screen. `build.sh` cuts the client apart at
//! these functions: whatever only they reach goes into the part, which has the
//! name of the attribute. Reach it from anywhere else, and it moves back.
use aulora_web_calls::{Covers, Engine, Kit, MakeCover, MakeWriter, Voices};
use aulora_web_shell::{Draw, Loading, Part, ThemePicker, View};
use aulora_web_ui::{Paint, Painter};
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
// For the start page. The settings have it too.
part!(settings, draw_theme, THEME, |_, _| {
    view! { <ThemePicker /> }.into_any()
});
part!(settings, draw_error_log, ERROR_LOG, |shell, _| {
    aulora_web_identity::error_log(shell)
});
part!(connections, draw_connections, CONNECTIONS, |shell, _| {
    aulora_web_connections::page(shell)
});
part!(settings, end_visit, VISIT, |shell, _| {
    aulora_web_identity::finish_visit(shell);
    ().into_any()
});
part!(settings, ask_proof, PROOF, |shell, _| {
    aulora_web_identity::proof(shell)
});
part!(
    people,
    draw_people,
    PEOPLE,
    feature!(aulora_web_workspace::People)
);
part!(
    join,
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
part!(join, draw_join, JOIN, |shell, _| {
    aulora_web_workspace::join(shell)
});
part!(threads, draw_threads, THREADS, |shell, _| {
    aulora_web_chat::threads(shell)
});
part!(threads, fill_index, INDEX, |_, _| {
    aulora_web_chat::fill();
    ().into_any()
});
part!(jump, draw_jump, JUMP, |shell, _| {
    aulora_web_chat::jump(shell)
});
part!(here, draw_here, HERE, |shell, _| {
    aulora_web_chat::here(shell)
});
part!(emoji, draw_emoji, EMOJI, |shell, _| {
    aulora_web_workspace::emoji_picker(shell)
});
part!(emoji, begin_emoji, EMOJI_LIST, |shell, _| {
    aulora_web_workspace::emoji_list(shell)
});
part!(dialogs, draw_message_dialog, MESSAGE_DIALOGS, |_, _| {
    aulora_web_chat::dialog()
});
pub const EMOJIS: aulora_web_workspace::EmojiParts = aulora_web_workspace::EmojiParts {
    picker: EMOJI,
    list: EMOJI_LIST,
};
pub const CHAT: aulora_web_chat::Parts = aulora_web_chat::Parts {
    threads: THREADS,
    fill: INDEX,
    jump: JUMP,
    here: HERE,
    dialogs: MESSAGE_DIALOGS,
    cards: GITHUB_CARDS,
    waiting: WAITING_MESSAGES,
};
/// A feature with settings of its own adds a [`Group`](aulora_web_identity::Group).
pub const SETTINGS: aulora_web_identity::Preferences = aulora_web_identity::Preferences {
    groups: &[
        aulora_web_identity::Group {
            section: "connections",
            title: "Connected accounts",
            part: CONNECTIONS,
        },
        aulora_web_identity::Group {
            section: "notifications",
            title: "Notifications",
            part: NOTICE_SETTINGS,
        },
        aulora_web_identity::Group {
            section: "sound",
            title: "Sound and camera",
            part: DEVICES,
        },
    ],
    picture: PORTRAIT,
};
part!(settings, draw_portrait, PORTRAIT, |shell, _| {
    aulora_web_workspace::portrait(shell)
});
part!(dialogs, draw_dialog, DIALOGS, |_, _| {
    aulora_web_workspace::dialog()
});
part!(calls, draw_calls, CALLS, |shell, _| {
    aulora_web_calls::know(crate::facts());
    aulora_web_calls::everywhere(shell, DEVICES, SMALL)
});
part!(calls, draw_call_rail, CALL_RAIL, |_, _| {
    aulora_web_calls::know(crate::facts());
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
part!(calls, draw_call, CALL, |shell, place| {
    aulora_web_calls::know(crate::facts());
    place.map_or_else(|| ().into_any(), |place| CALL_PAGE.view(shell, place))
});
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

/// What covers the room behind a person, for whoever chose that.
#[wasm_split(cover, wasm_split_path = leptos::wasm_split, fallible)]
fn call_cover() -> Result<MakeCover, SplitLoaderError> {
    Ok(aulora_web_calls::cover())
}
pub const CALL_COVER: Covers = || Box::pin(async { call_cover().await.ok() });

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
/// The pictures of people and of the workspace. All that they take is here: finding
/// the uploaded ones, and drawing one for whoever has none.
#[wasm_split(faces, wasm_split_path = leptos::wasm_split, fallible)]
fn paint_faces() -> Result<Paint, SplitLoaderError> {
    let paint: Paint = aulora_web_workspace::paint;
    Ok(paint)
}
pub const PAINTER: Painter = || Box::pin(async { paint_faces().await.ok() });
/// The same, to load it before anybody needs it.
pub const FACES: Part = || {
    Box::pin(async {
        let nothing: Draw = |_, _| ().into_any();
        paint_faces().await.ok().map(|_| nothing)
    })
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
    list: BOARD_LIST,
    board: BOARD,
};
const IN_BOARD: aulora_web_board::Inside = aulora_web_board::Inside {
    card: CARD,
    tools: BOARD_TOOLS,
    settings: BOARD_SETTINGS,
};
part!(boards, draw_board_list, BOARD_LIST, |shell, _| {
    aulora_web_board::list(shell)
});
part!(board, draw_board, BOARD, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_board::board(shell, place, IN_BOARD),
    )
});
part!(board_tools, draw_board_tools, BOARD_TOOLS, |_, _| {
    aulora_web_board::tools(GITHUB_PICK)
});
part!(card, draw_card, CARD, |_, _| aulora_web_board::card());
part!(github, draw_github_pick, GITHUB_PICK, |shell, _| {
    aulora_web_github::pick(shell)
});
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
pub const WAITING: aulora_web_notices::ForYou = aulora_web_notices::ForYou(FOR_YOU);
part!(for_you, draw_for_you, FOR_YOU, |shell, place| {
    aulora_web_notices::for_you(shell, place)
});
part!(attached, draw_attached, ATTACHED, |shell, _| {
    aulora_web_attachments::draw_shown(shell)
});
part!(attach, draw_tray, TRAY, |shell, _| {
    aulora_web_attachments::draw_tray(shell)
});
// With the tray, because each of these messages has one.
part!(attach, draw_waiting, WAITING_MESSAGES, |_, _| {
    aulora_web_chat::waiting()
});
part!(folder, draw_folder, FOLDER, |shell, _| {
    aulora_web_attachments::draw_folder(shell)
});
part!(pages, draw_pages, PAGES, |shell, _| {
    aulora_web_attachments::draw_pages(shell)
});
pub const ATTACHMENTS: aulora_web_attachments::Parts = aulora_web_attachments::Parts {
    shown: ATTACHED,
    tray: TRAY,
    folder: FOLDER,
    pages: PAGES,
};
part!(note, draw_note, NOTE, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_notes::one(shell, place),
    )
});
const IN_FILES: aulora_web_files::Inside = aulora_web_files::Inside {
    paper: PAPER,
    sheet: SHEET,
    versions: VERSIONS,
    dialog: FILE_DIALOG,
    hits: HITS,
    google: GOOGLE,
};
pub const SHELVES: aulora_web_files::Files = aulora_web_files::Files {
    file: FILE,
    inside: IN_FILES,
};
part!(files, draw_files, FILES, feature!(SHELVES));
part!(file, draw_file, FILE, |shell, place| {
    place.map_or_else(
        || ().into_any(),
        |place| aulora_web_files::one(shell, place, IN_FILES),
    )
});
pub const GITHUB_PAGES: aulora_web_github::GitHub = aulora_web_github::GitHub { list: GITHUB_LIST };
part!(github, draw_github, GITHUB, feature!(GITHUB_PAGES));
part!(github, draw_github_list, GITHUB_LIST, |shell, _| {
    aulora_web_github::list(shell)
});
part!(github_cards, draw_github_cards, GITHUB_CARDS, |shell, _| {
    aulora_web_github::cards(shell)
});
pub const DAYS: aulora_web_calendar::Calendar = aulora_web_calendar::Calendar {
    dialogs: CALENDAR_DIALOGS,
};
part!(calendar, draw_calendar, CALENDAR, feature!(DAYS));
part!(
    calendar_dialogs,
    draw_calendar_dialogs,
    CALENDAR_DIALOGS,
    |_, _| { aulora_web_calendar::dialogs() }
);
part!(paper, draw_paper, PAPER, |shell, _| {
    aulora_web_files::paper(shell)
});
part!(sheet, draw_sheet, SHEET, |shell, _| {
    aulora_web_files::sheet(shell)
});
part!(versions, draw_versions, VERSIONS, |shell, _| {
    aulora_web_files::versions(shell)
});
part!(file_dialog, draw_file_dialog, FILE_DIALOG, |shell, _| {
    aulora_web_files::dialog(shell)
});
part!(hits, draw_hits, HITS, |shell, _| {
    aulora_web_files::hits(shell)
});
part!(google, draw_google, GOOGLE, |shell, _| {
    aulora_web_files::google(shell)
});
