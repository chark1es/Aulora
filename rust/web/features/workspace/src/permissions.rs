//! Rights in words, and editors for them.
use aulora_api::access::{Permission, Permissions};
use aulora_web_ui::{Choice, Toggle};
use leptos::prelude::*;

/// What each right allows, in the order in which people look for them. The
/// retired ones aren't here, because nobody can grant them any more.
pub const RIGHTS: [(Permission, &str); 47] = {
    use Permission as P;
    [
        (P::Administrator, "Do everything (administrator)"),
        (P::ManageWorkspace, "Change the workspace and its settings"),
        (P::ManageRoles, "Manage roles"),
        (P::ManageChannels, "Manage channels and categories"),
        (P::ViewAuditLog, "Read the audit log"),
        (P::CreateInvites, "Invite people"),
        (P::DeleteInvites, "Revoke and delete invites"),
        (P::Kick, "Remove people"),
        (P::Ban, "Ban people"),
        (P::Timeout, "Give people a timeout"),
        (P::ChangeOwnNickname, "Change their own nickname"),
        (P::ManageNicknames, "Change other people's nicknames"),
        (P::ViewChannel, "See channels"),
        (P::ReadHistory, "Read messages"),
        (P::SendMessages, "Send messages"),
        (P::SendInThreads, "Reply in threads"),
        (P::CreateThreads, "Start threads"),
        (P::AttachFiles, "Attach files"),
        (P::AddReactions, "Add reactions"),
        (P::MentionEveryone, "Mention @everyone and @here"),
        (P::ManageMessages, "Edit and delete other people's messages"),
        (P::PinMessages, "Pin messages"),
        (P::Connect, "Join calls"),
        (P::Speak, "Speak in calls"),
        (P::UseVideo, "Use a camera in calls"),
        (P::Stream, "Share a screen in calls"),
        (P::MuteMembers, "End calls"),
        (P::ModerateAudio, "Mute people in calls"),
        (P::ViewScheduledCalls, "See scheduled calls"),
        (P::ScheduleCalls, "Schedule calls"),
        (P::ManageScheduledCalls, "Manage all scheduled calls"),
        (P::CreateGuestLinks, "Invite guests to calls"),
        (P::ManageGuestAccess, "Manage guests"),
        (P::StartTranscription, "Start transcripts"),
        (P::ViewTranscripts, "Read transcripts"),
        (P::ManageTranscription, "Manage transcripts"),
        (P::ViewKanban, "See boards"),
        (P::EditKanban, "Edit cards"),
        (P::CommentKanban, "Comment on cards"),
        (P::ManageKanban, "Manage boards"),
        (P::ViewNotes, "Read notes"),
        (P::CreateNotes, "Create notes"),
        (P::EditNotes, "Edit notes"),
        (P::DeleteNotes, "Delete notes"),
        (P::ManageNotes, "Manage notes"),
        (P::ManageBots, "Manage bots"),
        (P::ManageWebhooks, "Manage webhooks"),
    ]
};

/// Those that an override of a channel or category can change.
pub const PLACE_RIGHTS: [Permission; 16] = [
    Permission::ViewChannel,
    Permission::ReadHistory,
    Permission::SendMessages,
    Permission::SendInThreads,
    Permission::CreateThreads,
    Permission::AttachFiles,
    Permission::AddReactions,
    Permission::MentionEveryone,
    Permission::ManageMessages,
    Permission::PinMessages,
    Permission::ManageChannels,
    Permission::Connect,
    Permission::Speak,
    Permission::UseVideo,
    Permission::Stream,
    Permission::MuteMembers,
];

pub fn describe(permission: Permission) -> &'static str {
    RIGHTS
        .iter()
        .find(|(right, _)| *right == permission)
        .map_or("A retired right", |(_, text)| text)
}

fn with(set: Permissions, permission: Permission, on: bool) -> Permissions {
    let one = Permissions::of(&[permission]);
    if on { set.with(one) } else { set.without(one) }
}

/// A checkbox for each right.
#[component]
pub fn RightsEditor(rights: RwSignal<Permissions>) -> impl IntoView {
    view! {
        <fieldset class="rights">
            <legend>"Rights"</legend>
            {RIGHTS
                .into_iter()
                .map(|(permission, text)| {
                    let checked = Signal::derive(move || rights.get().contains(permission));
                    let change = Callback::new(move |on| {
                        rights.update(|rights| *rights = with(*rights, permission, on));
                    });
                    view! { <Toggle label=text checked on_change=change /> }
                })
                .collect_view()}
        </fieldset>
    }
}

/// For each right: as elsewhere, always, or never.
#[component]
pub fn OverrideEditor(allow: RwSignal<Permissions>, deny: RwSignal<Permissions>) -> impl IntoView {
    let options = Signal::derive(|| {
        [
            ("", "As elsewhere"),
            ("allow", "Allowed"),
            ("deny", "Refused"),
        ]
        .map(|(id, text)| (id.to_owned(), text.to_owned()))
        .to_vec()
    });
    view! {
        <div class="rights">
            {PLACE_RIGHTS
                .into_iter()
                .map(|permission| {
                    let value = Signal::derive(move || {
                        let choice = if deny.get().contains(permission) {
                            "deny"
                        } else if allow.get().contains(permission) {
                            "allow"
                        } else {
                            ""
                        };
                        choice.to_owned()
                    });
                    let change = Callback::new(move |choice: String| {
                        allow.update(|a| *a = with(*a, permission, choice == "allow"));
                        deny.update(|d| *d = with(*d, permission, choice == "deny"));
                    });
                    view! {
                        <Choice label=describe(permission) options value on_change=change />
                    }
                })
                .collect_view()}
        </div>
    }
}
