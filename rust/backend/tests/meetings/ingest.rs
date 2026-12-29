//! Which lines of the transcriber are taken.
use crate::{
    hall::{Guest, Hall, event, open},
    world::{MINUTE, SECOND, id},
};
use aulora_api::{
    Id,
    calls::{LeaveCall, RemoveFromCall},
    guests::RemoveGuest,
    transcripts::*,
};
use serde_json::json;

const MIRA: &str = "user:mira";

async fn texts(hall: &Hall, transcript: &Id) -> Vec<String> {
    let theo = hall.person("theo").await;
    let lines = ListLines {
        transcript: transcript.clone(),
        after: None,
    };
    let lines = hall.ask(&theo, &lines).await.unwrap().lines;
    lines.into_iter().map(|line| line.text).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn readers_see_each_line_as_it_is_said() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    hall.arrive(&theo, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let session = hall
        .receive(&mira, &call, &link, &Guest::new("Sam Smith"))
        .await;
    hall.sql("UPDATE members SET nickname = 'Captain' WHERE user_id = 'mira'")
        .await;
    let transcript = hall.transcribe(&mira, &call).await;
    let mut socket = hall.server.connect(&theo.token).await;
    let live: LiveTranscript = open(&mut socket, &format!("transcript:{transcript}")).await;
    assert!(live.lines.is_empty() && !live.transcript.can_edit);

    let (status, answer) = hall
        .hear(
            &transcript,
            MIRA,
            &[(1, 1000, 2000, " Hello. "), (2, 2000, 2500, "  ")],
        )
        .await;
    assert_eq!((status, answer), (200, json!({"ok": true, "accepted": 1})));
    let line: Line = event(&mut socket, "line").await;
    assert_eq!(
        (line.speaker.as_str(), line.name.as_str()),
        (MIRA, "Captain")
    );
    assert_eq!(
        (line.text.as_str(), line.start_ms, line.end_ms),
        ("Hello.", 1000, 2000)
    );
    hall.hear(&transcript, "user:theo", &[(1, 1500, 1800, "Hi.")])
        .await;
    let guest = format!("guest:{session}");
    hall.hear(&transcript, &guest, &[(1, 500, 900, "Is it on?")])
        .await;
    // In the order in which they were said, not in which they came.
    assert_eq!(
        texts(&hall, &transcript).await,
        ["Is it on?", "Hello.", "Hi."]
    );
    let mut again = hall.server.connect(&theo.token).await;
    let live: LiveTranscript = open(&mut again, &format!("transcript:{transcript}")).await;
    let names: Vec<_> = live.lines.iter().map(|line| line.name.as_str()).collect();
    assert_eq!(names, ["Sam Smith", "Captain", "Theo"]);
    assert_eq!(live.transcript.lines, 3);
    let stored = "SELECT string_agg(l::text, '') FROM transcript_lines l";
    let stored = hall.text(stored).await.unwrap();
    for hidden in ["Hello", "Captain", "Sam Smith"] {
        assert!(!stored.contains(hidden));
    }
    // Nor in what the events keep.
    let events = "SELECT string_agg(data::text, '') FROM stream_events";
    assert!(!hall.text(events).await.unwrap().contains("Hello"));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_is_written_once_whatever_the_transcriber_repeats() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let transcript = hall.transcribe(&mira, &call).await;
    let hear = async |lines: &[(i64, i64, i64, &str)]| hall.hear(&transcript, MIRA, lines).await;
    let batch = [(5, 10_000, 12_000, "a"), (6, 12_000, 14_000, "b")];
    // Two copies at once, and one more: the answer to the first was lost.
    let (one, two) = tokio::join!(hear(&batch), hear(&batch));
    let expected = (200, json!({"ok": true, "accepted": 2}));
    assert_eq!((&one, &two), (&expected, &expected));
    assert_eq!(hear(&batch).await, expected);
    assert_eq!(texts(&hall, &transcript).await, ["a", "b"]);
    for (why, wrong) in [
        (
            "the same number with another time",
            &[(6, 20_000, 21_000, "c")][..],
        ),
        (
            "the same time with a new number",
            &[(4, 11_000, 13_000, "c")][..],
        ),
        (
            "numbers that go back",
            &[(8, 30_000, 31_000, "c"), (7, 31_000, 32_000, "d")][..],
        ),
        ("an end before the start", &[(9, 30_000, 29_000, "c")][..]),
        ("too long", &[(9, 30_000, 151_000, "c")][..]),
        ("before the start", &[(9, -5, 10, "c")][..]),
    ] {
        // The first is new if time has gone on, as after a restart.
        let taken = why.starts_with("the same number");
        assert_eq!(hear(wrong).await.0, if taken { 200 } else { 400 }, "{why}");
    }
    assert_eq!(texts(&hall, &transcript).await, ["a", "b", "c"]);
    // It restarted and counts from 1 again. Its first words follow at once.
    assert_eq!(hear(&[(1, 21_000, 22_000, "d")]).await.0, 200);
    // A late batch of a socket that was replaced, for a gap.
    assert_eq!(hear(&[(3, 5_000, 6_000, "z")]).await.0, 200);
    assert_eq!(texts(&hall, &transcript).await, ["z", "a", "b", "c", "d"]);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn last_words_count_for_half_a_minute() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let (_, generation, _) = hall.arrive(&theo, "voice").await;
    let transcript = hall.transcribe(&mira, &call).await;
    let hear = async |who: &str, seq: i64, start: i64| {
        let lines = [(seq, start, start + 1000, "a")];
        hall.hear(&transcript, who, &lines).await.0
    };
    // Nobody without a seat, and nobody who isn't somebody.
    for stranger in ["user:sam", "guest:theo", "theo", "user:", "bot:x"] {
        assert_eq!(hear(stranger, 1, 0).await, 400, "{stranger}");
    }
    hall.server.advance(MINUTE);
    let leave = LeaveCall {
        call: call.clone(),
        generation,
    };
    hall.run(&theo, &leave).await.unwrap();
    hall.server.advance(30 * SECOND);
    assert_eq!(hear("user:theo", 1, 59_000).await, 200);
    // Said after they left.
    assert_eq!(hear("user:theo", 2, 65_001).await, 400);
    hall.server.advance(1);
    assert_eq!(hear("user:theo", 2, 60_500).await, 400);
    // Whoever comes back is heard again.
    hall.arrive(&theo, "voice").await;
    assert_eq!(hear("user:theo", 3, 91_000).await, 200);

    let stop = StopTranscript {
        transcript: transcript.clone(),
    };
    hall.run(&mira, &stop).await.unwrap();
    hall.server.advance(30 * SECOND);
    assert_eq!(hear(MIRA, 1, 90_000).await, 200);
    assert_eq!(hear(MIRA, 2, 95_002).await, 400);
    hall.server.advance(1);
    assert_eq!(hear(MIRA, 2, 91_000).await, 400);
    hall.jobs().await;
    assert_eq!(hear(MIRA, 2, 91_000).await, 400);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_was_put_out_or_opted_out_is_not_written_down() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let boss = hall.person("boss").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    hall.arrive(&theo, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = hall.receive(&mira, &call, &link, &Guest::new("Mo")).await;
    let transcript = hall.transcribe(&mira, &call).await;
    hall.server.advance(MINUTE);
    let remove = |removed| RemoveFromCall {
        call: call.clone(),
        user: id("theo"),
        removed,
    };
    hall.run(&boss, &remove(true)).await.unwrap();
    let gone = RemoveGuest {
        guest: guest.clone(),
    };
    hall.run(&mira, &gone).await.unwrap();
    let guest = format!("guest:{guest}");
    for speaker in ["user:theo", &guest] {
        let (status, _) = hall.hear(&transcript, speaker, &[(1, 10, 20, "a")]).await;
        assert_eq!(status, 400, "{speaker}");
    }
    hall.run(&boss, &remove(false)).await.unwrap();
    hall.arrive(&theo, "voice").await;
    let (status, _) = hall
        .hear(&transcript, "user:theo", &[(1, 61_000, 62_000, "b")])
        .await;
    assert_eq!(status, 200);

    let opt = |out| OptOut {
        transcript: transcript.clone(),
        out,
    };
    hall.run(&mira, &opt(true)).await.unwrap();
    // Their client goes on sending. Only what they said before is kept, also if the
    // transcriber never got the answer and says it again.
    let mixed = [(1, 1000, 2000, "c"), (2, 60_500, 61_500, "secret")];
    for _ in 0..2 {
        let (status, answer) = hall.hear(&transcript, MIRA, &mixed).await;
        assert_eq!((status, &answer["accepted"]), (200, &json!(1)));
    }
    hall.server.advance(10 * SECOND);
    hall.run(&mira, &opt(true)).await.unwrap();
    let answer = hall
        .hear(&transcript, MIRA, &[(3, 65_000, 66_000, "secret")])
        .await
        .1;
    assert_eq!(answer["accepted"], 0);
    hall.run(&mira, &opt(false)).await.unwrap();
    // What they said in between stays out: said again, for the first time, and also the end
    // of it.
    for late in [
        (3, 65_000, 66_000, "secret"),
        (4, 67_000, 68_000, "secret"),
        (5, 69_500, 70_500, "secret"),
    ] {
        let (status, answer) = hall.hear(&transcript, MIRA, &[late]).await;
        assert_eq!((status, &answer["accepted"]), (200, &json!(0)));
    }
    hall.hear(&transcript, MIRA, &[(6, 71_000, 72_000, "d")])
        .await;
    // The second time that they keep out doesn't forget the first.
    hall.server.advance(10 * SECOND);
    hall.run(&mira, &opt(true)).await.unwrap();
    hall.run(&mira, &opt(false)).await.unwrap();
    let (status, answer) = hall.hear(&transcript, MIRA, &mixed).await;
    assert_eq!((status, &answer["accepted"]), (200, &json!(1)));
    assert_eq!(texts(&hall, &transcript).await, ["c", "b", "d"]);
    // Nobody can speak for someone who was never there.
    let sam = hall.person("sam").await;
    let refused = hall.run(&sam, &opt(true)).await;
    assert_eq!(refused.unwrap_err().code(), aulora_api::Code::NotFound);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transcript_does_not_grow_without_end() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let transcript = hall.transcribe(&mira, &call).await;
    hall.sql("UPDATE transcripts SET lines = 19999").await;
    let full = hall
        .hear(&transcript, MIRA, &[(1, 0, 10, "a"), (2, 10, 20, "b")])
        .await;
    assert_eq!(full.0, 400);
    assert_eq!(
        hall.hear(&transcript, MIRA, &[(1, 0, 10, "a")]).await.0,
        200
    );
    let long = "é".repeat(MAX_LINE + 1);
    hall.sql("UPDATE transcripts SET lines = 1").await;
    hall.hear(&transcript, MIRA, &[(2, 10, 20, long.as_str())])
        .await;
    let line = texts(&hall, &transcript).await.pop().unwrap();
    assert_eq!(line.chars().count(), MAX_LINE);
    let many: Vec<_> = (3..54).map(|n| (n, n * 10, n * 10 + 5, "a")).collect();
    assert_eq!(hall.hear(&transcript, MIRA, &many).await.0, 400);
    assert_eq!(hall.hear(&transcript, MIRA, &[]).await.0, 400);
    hall.close().await;
}
