//! Reading, searching, correcting, exporting and deleting.
use crate::{
    hall::{Hall, event, open},
    world::{MINUTE, code},
};
use aulora_api::{Code, Id, calls::EndCall, transcripts::*};

const DAY: i64 = 24 * 60 * MINUTE;
const MIRA: &str = "user:mira";

/// A finished transcript, started by `mira`, with these lines.
async fn finished(hall: &Hall, texts: &[&str]) -> Id {
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    hall.sql(&format!(
        "UPDATE transcription SET seen_at = {}",
        hall.now()
    ))
    .await;
    let transcript = hall.transcribe(&mira, &call).await;
    for (n, text) in texts.iter().enumerate() {
        let n = n as i64;
        let line = [(n + 1, n * 1000, n * 1000 + 900, *text)];
        assert_eq!(hall.hear(&transcript, MIRA, &line).await.0, 200);
    }
    hall.run(&mira, &EndCall { call }).await.unwrap();
    hall.server.advance(MINUTE);
    hall.jobs().await;
    transcript
}

fn page(transcript: &Id, after: Option<LineCursor>) -> ListLines {
    ListLines {
        transcript: transcript.clone(),
        after,
    }
}

fn get(transcript: &Id) -> GetTranscript {
    GetTranscript {
        transcript: transcript.clone(),
    }
}

fn rename(transcript: &Id, title: &str) -> RenameTranscript {
    RenameTranscript {
        transcript: transcript.clone(),
        title: title.into(),
        before: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_may_not_read_transcripts_learns_nothing() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let transcript = finished(&hall, &["Hello."]).await;
    let sam = hall.person("sam").await;
    let list = ListTranscripts { before: None };
    let search = SearchTranscripts {
        text: "hello".into(),
        after: None,
    };
    let export = ExportTranscript {
        transcript: transcript.clone(),
        after: None,
    };
    let line = hall.text("SELECT id FROM transcript_lines").await.unwrap();
    let edit = EditLine {
        line: Id::new(line).unwrap(),
        text: "x".into(),
        before: None,
    };
    let summarize = Summarize {
        transcript: transcript.clone(),
        edited_at: None,
    };
    let delete = DeleteTranscript {
        transcript: transcript.clone(),
    };
    let codes = [
        code(hall.ask(&sam, &list).await),
        code(hall.ask(&sam, &get(&transcript)).await),
        code(hall.ask(&sam, &page(&transcript, None)).await),
        code(hall.ask(&sam, &search).await),
        code(hall.ask(&sam, &export).await),
        code(hall.ask(&sam, &GetTranscriptionSettings {}).await),
        code(hall.run(&sam, &rename(&transcript, "x")).await),
        code(hall.run(&sam, &edit).await),
        code(hall.run(&sam, &summarize).await),
        code(hall.run(&sam, &delete).await),
    ];
    assert_eq!(codes, [Code::Denied; 10]);

    // Someone who loses the right in the middle stops at once.
    let (theo, boss) = (hall.person("theo").await, hall.person("boss").await);
    let mut socket = hall.server.connect(&theo.token).await;
    open::<Library>(&mut socket, "transcripts").await;
    let take = aulora_api::access::UnassignRole {
        user: theo.user().clone(),
        role: Id::new("readers").unwrap(),
    };
    hall.run(&boss, &take).await.unwrap();
    assert!(matches!(
        socket.next().await.unwrap(),
        aulora_api::Server::Closed { .. }
    ));
    assert_eq!(code(hall.ask(&theo, &list).await), Code::Denied);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_started_it_may_correct_it() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let transcript = finished(&hall, &["Helo.", "Bye."]).await;
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let mut list = hall.server.connect(&theo.token).await;
    let library: Library = open(&mut list, "transcripts").await;
    assert_eq!(library.transcripts.len(), 1);
    let mut socket = hall.server.connect(&theo.token).await;
    open::<LiveTranscript>(&mut socket, &format!("transcript:{transcript}")).await;

    assert_eq!(
        code(hall.run(&theo, &rename(&transcript, "x")).await),
        Code::Denied
    );
    let long = "é".repeat(MAX_TITLE + 1);
    assert_eq!(
        code(hall.run(&mira, &rename(&transcript, &long)).await),
        Code::Invalid
    );
    hall.run(&mira, &rename(&transcript, " Plan\nB "))
        .await
        .unwrap();
    let change: Transcript = event(&mut socket, "transcript").await;
    assert_eq!(change.title.as_deref(), Some("Plan B"));
    // It had no title when they began.
    let late = RenameTranscript {
        before: Some(String::new()),
        ..rename(&transcript, "Plan C")
    };
    assert_eq!(code(hall.run(&mira, &late).await), Code::Conflict);
    assert!(!change.can_edit);
    let line = hall
        .ask(&theo, &page(&transcript, None))
        .await
        .unwrap()
        .lines
        .remove(0);
    let edit = |text: &str| EditLine {
        line: line.id.clone(),
        text: text.into(),
        before: None,
    };
    let over = |text: &str, before: &str| EditLine {
        before: Some(before.into()),
        ..edit(text)
    };
    assert_eq!(code(hall.run(&theo, &edit("x")).await), Code::Denied);
    assert_eq!(code(hall.run(&mira, &edit("  ")).await), Code::Invalid);
    hall.run(&mira, &edit("Hello.")).await.unwrap();
    let seen: Line = event(&mut socket, "line").await;
    assert_eq!((seen.text.as_str(), seen.edited), ("Hello.", true));
    assert_eq!(seen.name, "Mira");
    // Somebody who still sees the old text doesn't replace the new one, unless it is the same.
    let boss = hall.person("boss").await;
    assert_eq!(
        code(hall.run(&boss, &over("Hallo.", "Helo.")).await),
        Code::Conflict
    );
    hall.run(&boss, &over("Hello.", "Helo.")).await.unwrap();
    hall.run(&boss, &over("Hello!", " Hello. ")).await.unwrap();
    let lines = hall.ask(&theo, &page(&transcript, None)).await.unwrap();
    assert_eq!(lines.lines[0].text, "Hello!");
    let detail = hall.ask(&mira, &get(&transcript)).await.unwrap();
    assert!(detail.transcript.can_edit);
    assert_eq!((detail.summary, detail.summaries_go_to), (None, None));
    // The log says that it happened, and not what.
    let log = "SELECT string_agg(action || metadata::text, ' ') FROM audit_log";
    let log = hall.text(log).await.unwrap();
    assert!(log.contains("transcription.editSegment") && !log.contains("Hello"));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_goes_through_everything_in_parts() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let first = finished(&hall, &["The GRÜNE one.", "Nothing.", "Another grüne."]).await;
    let second = finished(&hall, &["More grüne."]).await;
    let theo = hall.person("theo").await;
    let search = |text: &str, after| SearchTranscripts {
        text: text.into(),
        after,
    };
    for bad in ["  ", &"a".repeat(101)] {
        assert_eq!(
            code(hall.ask(&theo, &search(bad, None)).await),
            Code::Invalid
        );
    }
    let found = hall.ask(&theo, &search(" grüne", None)).await.unwrap();
    let texts: Vec<_> = found
        .hits
        .iter()
        .map(|hit| hit.line.text.as_str())
        .collect();
    assert_eq!(texts, ["More grüne.", "The GRÜNE one.", "Another grüne."]);
    assert_eq!((found.next, &found.hits[0].transcript.id), (None, &second));
    // Copies of one line, sealed for its own ID, can't be opened, and that doesn't
    // stop the search. There are enough of them for more than one answer.
    hall.sql(&format!(
        "INSERT INTO transcript_lines (id, transcript_id, seq, speaker, name, text, start_ms,
            end_ms) SELECT 'copy' || n, transcript_id, seq + n, speaker, name, text,
            start_ms + n, end_ms + n FROM transcript_lines, generate_series(1, 2500) n
         WHERE transcript_id = '{second}'"
    ))
    .await;
    let (mut hits, mut after, mut answers) = (0, None, 0);
    loop {
        let found = hall.ask(&theo, &search("grüne", after)).await.unwrap();
        hits += found.hits.len();
        answers += 1;
        after = found.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!((hits, answers > 1), (3, true));
    assert_ne!(first, second);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lines_and_exports_come_in_parts_without_gaps() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let transcript = finished(&hall, &["# One *bold* <b>"]).await;
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    hall.run(&mira, &rename(&transcript, "Plan [B]"))
        .await
        .unwrap();
    // Several at the same time, so that only their place tells them apart.
    hall.sql(
        "INSERT INTO transcript_lines (id, transcript_id, seq, speaker, name, text, start_ms,
            end_ms) SELECT 'copy' || n, transcript_id, seq + n, speaker, name, text, 5, 6
         FROM transcript_lines, generate_series(1, 700) n",
    )
    .await;
    let (mut seen, mut after) = (Vec::new(), None);
    loop {
        let part = hall.ask(&theo, &page(&transcript, after)).await.unwrap();
        seen.extend(part.lines.into_iter().map(|line| line.id));
        after = part.next;
        if after.is_none() {
            break;
        }
    }
    let count = seen.len();
    seen.sort();
    seen.dedup();
    assert_eq!((count, seen.len()), (701, 701));

    let (mut text, mut after, mut parts) = (String::new(), None, 0);
    loop {
        let export = ExportTranscript {
            transcript: transcript.clone(),
            after,
        };
        let part = hall.ask(&theo, &export).await.unwrap();
        text += &part.text;
        parts += 1;
        after = part.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!((parts, text.matches("**00:00 ").count()), (2, 701));
    assert!(text.starts_with("# Plan \\[B\\]\n\n"), "{}", &text[..80]);
    assert!(text.contains("**00:00 Mira:** \\# One \\*bold\\* \\<b\\>\n"));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_transcript_is_gone_for_everyone() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let transcript = finished(&hall, &["Hello."]).await;
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let boss = hall.person("boss").await;
    let delete = DeleteTranscript {
        transcript: transcript.clone(),
    };
    // Having started it isn't enough.
    assert_eq!(code(hall.run(&mira, &delete).await), Code::Denied);
    let mut list = hall.server.connect(&theo.token).await;
    open::<Library>(&mut list, "transcripts").await;
    let mut live = hall.server.connect(&theo.token).await;
    open::<LiveTranscript>(&mut live, &format!("transcript:{transcript}")).await;
    for answer in hall.twice(&boss, &delete).await {
        answer.unwrap();
    }
    let change: TranscriptChange = event(&mut list, "transcript").await;
    assert_eq!((change.id, change.transcript), (transcript.clone(), None));
    let closed = live.next().await.unwrap();
    assert!(
        matches!(&closed, aulora_api::Server::Closed { error, .. } if error.code == Code::NotFound),
        "{closed:?}"
    );
    assert_eq!(
        code(hall.ask(&theo, &get(&transcript)).await),
        Code::NotFound
    );
    for table in ["transcript_lines", "transcript_speakers"] {
        assert_eq!(
            hall.count(&format!("SELECT count(*) FROM {table}")).await,
            0
        );
    }

    // One that is being written has to be stopped first.
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let running = hall.transcribe(&mira, &call).await;
    let delete = DeleteTranscript {
        transcript: running,
    };
    assert_eq!(code(hall.run(&boss, &delete).await), Code::Conflict);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn transcripts_are_deleted_when_their_time_is_up() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let old = finished(&hall, &["a"]).await;
    let boss = hall.person("boss").await;
    let keep = serde_json::json!({"retentionDays": 0});
    assert_eq!(settings(&hall, &boss, &keep).await.0, 200);
    let kept = finished(&hall, &["b"]).await;
    hall.server.advance(30 * DAY - 3 * MINUTE);
    hall.both().await;
    let theo = hall.person("theo").await;
    let list = ListTranscripts { before: None };
    assert_eq!(hall.ask(&theo, &list).await.unwrap().len(), 2);
    hall.server.advance(3 * MINUTE);
    hall.both().await;
    let left = hall.ask(&theo, &list).await.unwrap();
    assert_eq!(left.iter().map(|one| &one.id).collect::<Vec<_>>(), [&kept]);
    assert_eq!(left[0].expires_at, None);
    assert_ne!(old, kept);
    hall.close().await;
}

/// Changes the settings through their route, which names no `no-store`.
async fn settings(
    hall: &Hall,
    person: &crate::world::Person,
    change: &serde_json::Value,
) -> (u16, String) {
    let reply = reqwest::Client::new()
        .post(format!("http://{}{}", hall.server.address, path::SETTINGS))
        .bearer_auth(&person.token)
        .header("content-type", "application/json")
        .body(change.to_string())
        .send()
        .await
        .unwrap();
    (reply.status().as_u16(), reply.text().await.unwrap())
}
