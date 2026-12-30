//! Meetings, guest links and transcripts, read through the new server.
use crate::{
    content::{guest_code, workspace},
    export::FROZEN,
    world::{Server, World, real},
};
use aulora_api::{
    Id, Query,
    guests::{Preview, path},
    meetings::{GetMeeting, MeetingStatus},
    transcripts::{
        GetTranscript, GetTranscriptionSettings, ListLines, ModelStatus, SummaryStatus,
        TranscriptStatus,
    },
};
use aulora_backend::query;
use serde_json::json;

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

async fn ask<Q: Query>(server: &Server, user: &str, question: &Q) -> Q::Output {
    let caller = server.caller(user).await;
    let args = serde_json::to_value(question).unwrap();
    let answer = query(&server.state, &caller, Q::NAME, args).await.unwrap();
    serde_json::from_value(answer).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_planned_and_said_in_1x_is_still_there() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    for row in ["sc3", "seg3"] {
        assert!(report.of_kind("left").any(|note| note.id == row), "{row}");
    }
    assert!(report.of_kind("unresolved").any(|note| note.id == "sc1"));
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    // The switches of these features are part of the old settings.
    world
        .sql(
            "UPDATE workspace SET settings = jsonb_set(settings, '{addons}',
                '[\"scheduledCalls\", \"guestCalls\", \"transcription\"]');
             -- A link works while whoever made it may join: here nobody could, and mira was in a
             -- timeout.
             UPDATE roles SET permissions = permissions | (1 << 23) WHERE id = 'everyone';
             UPDATE members SET timeout_until = NULL WHERE user_id = 'mira';",
        )
        .await;
    let server = world.serve().await.unwrap();

    let next = GetMeeting { meeting: id("sc1") };
    let next = ask(&server, "owner", &next).await;
    assert_eq!(
        (next.title.as_str(), next.description.as_str()),
        ("Budget", "Bring notes")
    );
    assert_eq!(
        (next.status, next.invite_only),
        (MeetingStatus::Scheduled, true)
    );
    assert_eq!(
        (next.starts_at, next.duration_minutes),
        (FROZEN + 3_600_000, Some(45))
    );
    assert_eq!(
        (next.people, next.roles),
        (vec![id("sam")], vec![id("everyone"), id("r1")])
    );

    // The link in someone's mailbox still opens the door.
    let code = json!({"code": guest_code()});
    let preview = server.post(path::PREVIEW, &code).await;
    let preview: Preview = serde_json::from_value(preview).unwrap();
    assert_eq!(
        (preview.title.as_deref(), preview.open),
        (Some("Budget"), false)
    );
    assert_eq!(world.count("guest_blocks WHERE link_id = 'gl1'").await, 1);

    let old = GetTranscript {
        transcript: id("ts1"),
    };
    let old = ask(&server, "owner", &old).await;
    assert_eq!(old.transcript.title.as_deref(), Some("Old review"));
    assert_eq!(
        (old.transcript.meeting, old.transcript.lines),
        (Some(id("sc2")), 2)
    );
    assert_eq!(old.transcript.expires_at, Some(FROZEN + 90_000_000));
    assert_eq!(old.summary.unwrap().overview, "We met.");
    let lines = ListLines {
        transcript: id("ts1"),
        after: None,
    };
    let lines = ask(&server, "owner", &lines).await.lines;
    let lines: Vec<_> = lines
        .iter()
        .map(|l| (l.name.as_str(), l.text.as_str()))
        .collect();
    assert_eq!(lines, [("Mira", "Hello."), ("Mira", "Goodbye.")]);
    let cut = GetTranscript {
        transcript: id("ts2"),
    };
    let cut = ask(&server, "owner", &cut).await.transcript;
    assert_eq!(
        (cut.status, cut.ended_at),
        (TranscriptStatus::Ended, Some(FROZEN))
    );
    assert_eq!(cut.expires_at, Some(FROZEN + 10 * 86_400_000));
    assert_eq!(cut.summary, SummaryStatus::None);

    let settings = ask(&server, "owner", &GetTranscriptionSettings {}).await;
    assert!(settings.has_key);
    assert_eq!(
        (settings.language.as_deref(), settings.retention_days),
        (Some("German"), 10)
    );
    // The new transcriber has to say what it has.
    assert_eq!(settings.service.model_status, ModelStatus::NotInstalled);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_without_a_digest_is_not_guessed_at() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut export = workspace();
    export.change("callGuestLinks", "gl1", |row| {
        row["tokenHash"] = "short".into()
    });
    let digest = export.write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    assert!(report.of_kind("rejected").any(|note| note.id == "gl1"));
    assert_eq!(world.count("guest_links").await, 0);
    assert!(!world.verify(0).await.unwrap().verified);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn verification_finds_a_changed_meeting_and_a_changed_line() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    world
        .sql(
            "DELETE FROM meeting_people WHERE meeting_id = 'sc1';
             UPDATE guest_links SET uses = 0;
             UPDATE transcript_lines SET text = name WHERE id = 'seg1';
             UPDATE transcripts SET expires_at = NULL WHERE id = 'ts1';
             UPDATE transcription SET api_key = NULL;",
        )
        .await;
    let report = world.verify(0).await.unwrap();
    for row in ["sc1", "gl1", "seg1", "ts1", "tc1"] {
        let found = report.of_kind("difference").any(|note| note.id == row);
        assert!(found, "{row}: {report}");
    }
    assert!(!report.verified);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summary_service_at_home_is_reported_until_the_operator_lists_it() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let at = |url: &str| {
        let mut export = workspace();
        export.change("transcriptionConfig", "tc1", |row| {
            row["baseUrl"] = url.into();
            row["allowPrivateEndpoint"] = true.into();
        });
        export
    };
    let digest = at("http://ollama:11434/v1").write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    let noted = |report: &aulora_backend::import::Report| {
        let mut notes = report.of_kind("noted").filter(|note| note.id == "tc1");
        notes.next().map(|note| note.message.clone())
    };
    let note = noted(&report).unwrap();
    assert!(
        note.contains("SUMMARY_ALLOWED_HOSTS") && note.contains("ollama"),
        "{note}"
    );
    // It stops nothing: everything else works, and the address is kept.
    assert!(world.verify(0).await.unwrap().verified);
    world.close().await;

    world = World::new().await.unwrap();
    world.set("SUMMARY_ALLOWED_HOSTS", "ollama:11434");
    let digest = at("http://ollama:11434/v1").write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    assert_eq!(noted(&report), None);
    world.close().await;

    // A name that looks public can still lead inside. 1.x allowed that here.
    let world = World::new().await.unwrap();
    let digest = at("https://llm.example/v1").write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    assert!(noted(&report).unwrap().contains("SUMMARY_ALLOWED_HOSTS"));
    world.close().await;
}

/// The settings of transcripts have their row from the start. That alone is no use of
/// the database, and everything that someone wrote there is.
#[tokio::test(flavor = "multi_thread")]
async fn an_import_never_replaces_settings_that_someone_made() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    // Makes the tables, and uses some of them.
    drop(world.serve().await.unwrap());
    let refusal = async || {
        let refused = world.import(&real(&digest)).await.unwrap_err();
        refused.to_string()
    };
    let before = refusal().await;
    assert!(
        before.contains("isn't empty") && !before.contains("transcription"),
        "{before}"
    );
    for (change, back) in [
        (
            "base_url = 'https://llm.example'",
            "base_url = 'https://openrouter.ai/api/v1'",
        ),
        ("retention_days = 7", "retention_days = 30"),
        ("api_key = 'sealed'", "api_key = NULL"),
        ("language = 'German'", "language = NULL"),
        ("seen_at = 1", "seen_at = NULL"),
        ("id = 'tc1'", "id = 'transcription'"),
    ] {
        world
            .sql(&format!("UPDATE transcription SET {change}"))
            .await;
        assert!(refusal().await.contains("transcription"), "{change}");
        world.sql(&format!("UPDATE transcription SET {back}")).await;
    }
    assert_eq!(refusal().await, before);
    world.close().await;
}
