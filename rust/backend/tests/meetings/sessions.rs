//! Starting and stopping a transcript, the ticket for each voice, and the model.
use crate::{
    hall::{Guest, Hall, MODEL, SHARED, TRANSCRIBER, event, open},
    world::{MINUTE, SECOND, code, id},
};
use aulora_api::{
    Code, Id,
    access::{Addon, SetAddon},
    calls::{EndCall, LeaveCall},
    guests::{GuestOptOut, GuestTicket, path},
    transcripts::*,
};
use aulora_backend::{TranscriberHealth, transcriber_health};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

const HELLO: &str = "/transcription/hello";
const PROGRESS: &str = "/transcription/model";

fn start(call: &Id) -> StartTranscript {
    StartTranscript { call: call.clone() }
}

fn stop(transcript: &Id) -> StopTranscript {
    StopTranscript {
        transcript: transcript.clone(),
    }
}

fn ticket(transcript: &Id) -> GetAudioTicket {
    GetAudioTicket {
        transcript: transcript.clone(),
    }
}

fn guest_ticket(transcript: &Id) -> Value {
    let transcript = transcript.clone();
    serde_json::to_value(GuestTicket { transcript }).unwrap()
}

/// What a ticket says, without checking its signature.
fn claims(ticket: &AudioTicket) -> Value {
    let (payload, _) = ticket.token.split_once('.').unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap()
}

async fn status(hall: &Hall, transcript: &Id) -> String {
    let sql = format!("SELECT status FROM transcripts WHERE id = '{transcript}'");
    hall.text(&sql).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transcript_needs_a_seat_a_right_and_a_service() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (call, _, _) = hall.arrive(&theo, "voice").await;
    assert_eq!(code(hall.run(&theo, &start(&call)).await), Code::Denied);
    assert_eq!(
        code(hall.run(&mira, &start(&call)).await),
        Code::Denied,
        "no seat"
    );
    let (_, generation, _) = hall.arrive(&mira, "voice").await;
    assert_eq!(
        code(hall.run(&mira, &start(&id("gone"))).await),
        Code::Conflict
    );
    for (broken, repaired) in [
        ("speech_status = 'downloading'", "speech_status = 'ready'"),
        ("loaded = false", "loaded = true"),
        ("seen_at = seen_at - 200000", "seen_at = seen_at + 200000"),
        (
            "speech_model = 'whisper'",
            "speech_model = 'parakeet-tdt-0.6b-v3'",
        ),
    ] {
        hall.sql(&format!("UPDATE transcription SET {broken}"))
            .await;
        assert_eq!(
            code(hall.run(&mira, &start(&call)).await),
            Code::Conflict,
            "{broken}"
        );
        hall.sql(&format!("UPDATE transcription SET {repaired}"))
            .await;
    }
    hall.addon("transcription", false).await;
    assert_eq!(code(hall.run(&mira, &start(&call)).await), Code::Denied);
    hall.addon("transcription", true).await;
    // A refusal says nothing in the call.
    assert_eq!(hall.see(&theo, &call).await.transcript, None);

    let made = hall.twice(&mira, &start(&call)).await;
    let made: Vec<_> = made.into_iter().map(Result::unwrap).collect();
    assert_eq!(made[0], made[1]);
    let transcript: Id = serde_json::from_value(made[0].clone()).unwrap();
    assert_eq!(
        hall.see(&theo, &call).await.transcript,
        Some(transcript.clone())
    );
    assert_eq!(code(hall.run(&mira, &start(&call)).await), Code::Conflict);
    // Whoever only reads can't stop it, and whoever can't read isn't told of it.
    assert_eq!(
        code(hall.run(&theo, &stop(&transcript)).await),
        Code::Denied
    );
    let sam = hall.person("sam").await;
    assert_eq!(
        code(hall.run(&sam, &stop(&transcript)).await),
        Code::NotFound
    );
    // Whoever started it can stop it from anywhere.
    let leave = LeaveCall {
        call: call.clone(),
        generation,
    };
    hall.run(&mira, &leave).await.unwrap();
    hall.run(&mira, &stop(&transcript)).await.unwrap();
    hall.run(&mira, &stop(&transcript)).await.unwrap();
    assert_eq!(hall.see(&theo, &call).await.transcript, None);
    assert_eq!(status(&hall, &transcript).await, "ending");
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transcript_ends_with_its_call_and_once() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let transcript = hall.transcribe(&mira, &call).await;
    hall.run(&mira, &EndCall { call }).await.unwrap();
    assert_eq!(status(&hall, &transcript).await, "ending");
    hall.server.advance(30 * SECOND - 1);
    hall.both().await;
    assert_eq!(status(&hall, &transcript).await, "ending");
    hall.server.advance(1);
    hall.both().await;
    assert_eq!(status(&hall, &transcript).await, "ended");
    // Kept for 30 days, unless someone decides otherwise.
    let days = "SELECT (expires_at - ended_at) / 86400000 FROM transcripts";
    assert_eq!(hall.count(days).await, 30);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_end_is_found_again() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let first = hall.transcribe(&mira, &call).await;
    hall.run(&mira, &stop(&first)).await.unwrap();
    hall.sql("DELETE FROM jobs WHERE kind = 'transcripts.finish'")
        .await;
    hall.pass(2 * MINUTE).await;
    assert_eq!(status(&hall, &first).await, "ended");
    // The call can have another one now. Its end gets lost completely.
    let (status_code, _) = hall
        .post(HELLO, SHARED, &json!({"loadedStatus": "ready"}))
        .await;
    assert_eq!(status_code, 200);
    hall.sql("UPDATE transcription SET loaded = true").await;
    let second = hall.transcribe(&mira, &call).await;
    hall.sql("UPDATE calls SET status = 'ended', ended_at = 1, ended_because = 'finished'")
        .await;
    hall.pass(2 * MINUTE).await;
    assert_eq!(status(&hall, &second).await, "ended");
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_transcription_off_ends_everything_at_once() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let boss = hall.person("boss").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let transcript = hall.transcribe(&mira, &call).await;
    let mut socket = hall.server.connect(&theo.token).await;
    let live: LiveTranscript = open(&mut socket, &format!("transcript:{transcript}")).await;
    assert_eq!(live.transcript.status, TranscriptStatus::Active);
    let off = SetAddon {
        addon: Addon::Transcription,
        enabled: false,
    };
    hall.run(&boss, &off).await.unwrap();
    assert_eq!(status(&hall, &transcript).await, "ended");
    assert_eq!(hall.see(&mira, &call).await.transcript, None);
    assert_eq!(
        hall.hear(&transcript, "user:mira", &[(1, 0, 9, "late")])
            .await
            .0,
        400
    );
    assert_eq!(
        code(hall.ask(&mira, &ticket(&transcript)).await),
        Code::Denied
    );
    // Nobody reads on, neither here nor there.
    loop {
        match socket.next().await.unwrap() {
            aulora_api::Server::Closed { error, .. } => {
                assert_eq!(error.code, Code::Denied);
                break;
            }
            aulora_api::Server::Event { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    let list = ListTranscripts { before: None };
    assert_eq!(code(hall.ask(&theo, &list).await), Code::Denied);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_voice_has_its_own_ticket() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, sam) = (hall.person("mira").await, hall.person("sam").await);
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Mo");
    hall.receive(&mira, &call, &link, &guest).await;
    let none = guest_ticket(&id("none"));
    assert_eq!(hall.post(path::TICKET, &guest.token, &none).await.0, 409);
    let started_at = hall.now();
    let transcript = hall.transcribe(&mira, &call).await;
    hall.server.advance(500);
    let own = hall.ask(&mira, &ticket(&transcript)).await.unwrap();
    let said = claims(&own);
    let expected = json!({
        "sid": transcript, "cid": call, "sub": "user:mira", "start": started_at,
        "iat": hall.now() / 1000, "exp": hall.now() / 1000 + 60,
    });
    assert_eq!(said, expected);
    assert_eq!(own.expires_at, (hall.now() / 1000 + 60) * 1000);
    // Not without a seat. Someone who comes later gets one too.
    assert_eq!(
        code(hall.ask(&sam, &ticket(&transcript)).await),
        Code::NotFound
    );
    hall.arrive(&sam, "voice").await;
    let ticket_of_sam = hall.ask(&sam, &ticket(&transcript)).await.unwrap();
    assert_eq!(claims(&ticket_of_sam)["sub"], "user:sam");
    // Although they may read none of it.
    let lines = ListLines {
        transcript: transcript.clone(),
        after: None,
    };
    assert_eq!(code(hall.ask(&sam, &lines).await), Code::Denied);

    let room = guest.look(&hall).await.room.unwrap();
    assert_eq!(
        (room.transcript, room.opted_out),
        (Some(transcript.clone()), false)
    );
    let theirs: AudioTicket = guest
        .send(&hall, path::TICKET, guest_ticket(&transcript))
        .await;
    let speaker = claims(&theirs)["sub"].as_str().unwrap().to_owned();
    assert!(speaker.starts_with("guest:"));
    let before = guest.look(&hall).await.version;
    let out = GuestOptOut {
        transcript: transcript.clone(),
        out: true,
    };
    guest.send::<Value>(&hall, path::OPT_OUT, out).await;
    let view = guest.look(&hall).await;
    assert!(view.room.unwrap().opted_out && view.version != before);
    let again = guest_ticket(&transcript);
    assert_eq!(hall.post(path::TICKET, &guest.token, &again).await.0, 403);
    hall.close().await;
}

/// Their page can hear nothing of the server for a while, and the call goes on.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_guest_says_about_one_transcript_counts_for_no_other() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Mo");
    hall.receive(&mira, &call, &link, &guest).await;
    let first = hall.transcribe(&mira, &call).await;
    let asks = async |transcript: &Id| {
        let asked = guest_ticket(transcript);
        hall.post(path::TICKET, &guest.token, &asked).await.0
    };
    let says = async |transcript: &Id, out: bool| {
        let transcript = transcript.clone();
        let said = serde_json::to_value(GuestOptOut { transcript, out }).unwrap();
        hall.post(path::OPT_OUT, &guest.token, &said).await.0
    };
    assert_eq!(asks(&first).await, 200);
    hall.run(&mira, &stop(&first)).await.unwrap();
    hall.server.advance(31 * SECOND);
    hall.both().await;
    assert_eq!(status(&hall, &first).await, "ended");
    let second = hall.transcribe(&mira, &call).await;
    assert_ne!(first, second);

    assert_eq!(asks(&first).await, 409);
    assert_eq!(says(&first, true).await, 409);
    let room = guest.look(&hall).await.room.unwrap();
    assert_eq!(
        (room.transcript, room.opted_out),
        (Some(second.clone()), false),
        "nobody has asked them about this one"
    );
    // Nor does a yes to the first one let their voice into the second.
    assert_eq!(says(&second, true).await, 200);
    assert_eq!(says(&first, false).await, 409);
    assert!(guest.look(&hall).await.room.unwrap().opted_out);
    assert_eq!(asks(&second).await, 403);
    assert_eq!(says(&second, false).await, 200);
    assert_eq!(asks(&second).await, 200);

    // One of another call isn't theirs, whoever names it.
    let (other, _, _) = hall.arrive(&theo, "other").await;
    let sql = format!("UPDATE transcripts SET call_id = '{other}' WHERE id = '{second}'");
    hall.sql(&sql).await;
    assert_eq!(asks(&second).await, 409);
    assert_eq!(says(&second, true).await, 409);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operator_downloads_a_model() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, boss) = (hall.person("mira").await, hall.person("boss").await);
    let install = |model: &str| InstallModel {
        model: model.into(),
    };
    let service = async || hall.ask(&mira, &GetService {}).await.unwrap();
    let sam = hall.person("sam").await;
    assert_eq!(code(hall.ask(&sam, &GetService {}).await), Code::Denied);
    assert_eq!(code(hall.run(&mira, &install(MODEL)).await), Code::Denied);
    assert_eq!(
        code(hall.run(&boss, &install("whisper")).await),
        Code::Invalid
    );
    let mut socket = hall.server.connect(&mira.token).await;
    let library: Library = open(&mut socket, "transcripts").await;
    assert!(library.service.ready && library.transcripts.is_empty());
    hall.outside.answer(202, "{}");
    hall.run(&boss, &install(MODEL)).await.unwrap();
    let seen: Service = event(&mut socket, "service").await;
    assert_eq!(
        (seen.model_status, seen.progress),
        (ModelStatus::Downloading, None)
    );
    hall.both().await;
    let asked = hall.outside.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].0, format!("{TRANSCRIBER}/admin/model"));
    assert_eq!(asked[0].1, format!("Bearer {SHARED}"));
    assert_eq!(asked[0].2, json!({"modelId": MODEL}));

    let report = json!({"modelId": MODEL, "status": "downloading", "progress": 140.5});
    assert_eq!(hall.post(PROGRESS, SHARED, &report).await.0, 200);
    assert_eq!(service().await.progress, Some(100));
    // It restarted and has forgotten the download.
    hall.server.advance(MINUTE);
    let cold = json!({"type": "hello", "loadedStatus": "not_installed"});
    hall.post(HELLO, SHARED, &cold).await;
    let failed = service().await;
    assert_eq!(
        (failed.model_status, failed.ready),
        (ModelStatus::Failed, false)
    );
    let warm = json!({"loadedStatus": "ready", "loadedModelId": MODEL});
    hall.post(HELLO, SHARED, &warm).await;
    let ready = service().await;
    assert_eq!(
        (ready.model_status, ready.error, ready.ready),
        (ModelStatus::Ready, None, true)
    );

    // The transcriber can't be reached, and that is what people see.
    hall.run(&boss, &install(MODEL)).await.unwrap();
    hall.jobs().await;
    let failed = service().await;
    assert_eq!(failed.model_status, ModelStatus::Failed);
    assert!(!failed.error.unwrap().contains(SHARED));
    // Silence for some minutes means that it is gone.
    hall.pass(5 * MINUTE).await;
    assert!(!service().await.installed);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_transcriber_may_report() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    for path in [HELLO, PROGRESS, "/transcription/ingest"] {
        for wrong in ["", "synthetic", "synthetic-transcriber2"] {
            let (status, answer) = hall.post(path, wrong, &json!({})).await;
            assert_eq!(
                (status, &answer["error"]),
                (401, &json!("unauthorized")),
                "{path}"
            );
        }
        let (status, answer) = hall.post(path, SHARED, &json!([])).await;
        assert_eq!(
            (status, &answer["error"]),
            (400, &json!("invalid_body")),
            "{path}"
        );
    }
    for bad in [
        json!({"modelId": MODEL, "status": "lost"}),
        json!({"modelId": "m".repeat(41), "status": "ready"}),
        json!({"modelId": MODEL, "status": "error", "error": "e".repeat(301)}),
        json!({"modelId": MODEL, "status": "ready", "progress": "all"}),
    ] {
        assert_eq!(hall.post(PROGRESS, SHARED, &bad).await.0, 400, "{bad}");
    }
    // One of an older transcriber changes nothing.
    let old = json!({"modelId": "whisper", "status": "error"});
    assert_eq!(hall.post(PROGRESS, SHARED, &old).await.0, 200);
    let status = hall.text("SELECT speech_status FROM transcription").await;
    assert_eq!(status.as_deref(), Some("ready"));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checkup_learns_what_is_wrong_with_the_transcriber() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let health = async |body: Value| {
        hall.outside.answer(200, body.to_string());
        transcriber_health(hall.state()).await.unwrap()
    };
    // As it answers: the state of the model has taken the place of an "ok".
    let ready = json!({
        "status": "ready", "models": [MODEL], "modelId": MODEL, "progress": 100, "error": null,
    });
    let expected = TranscriberHealth::Ready {
        model: MODEL.into(),
    };
    assert_eq!(health(ready.clone()).await, expected);
    let asked = hall.outside.asked().remove(0);
    assert_eq!(asked.0, format!("{TRANSCRIBER}/health"));
    assert_eq!(asked.1, "", "it needs no secret");
    for (status, downloading) in [("not_installed", false), ("downloading", true)] {
        let body = json!({"status": status, "modelId": null, "error": null});
        let expected = TranscriberHealth::WithoutModel { downloading };
        assert_eq!(health(body).await, expected);
    }
    let broken = json!({"status": "error", "modelId": MODEL, "error": "no\nspace"});
    let expected = TranscriberHealth::Failed("no space".into());
    assert_eq!(health(broken).await, expected);
    // Nobody is there, or something else is.
    let nobody = transcriber_health(hall.state()).await.unwrap();
    assert_eq!(nobody, TranscriberHealth::Unreachable);
    assert_eq!(health(json!("hello")).await, TranscriberHealth::Unreachable);
    // It answers, but its reports don't arrive.
    hall.server.advance(4 * MINUTE);
    assert_eq!(health(ready).await, TranscriberHealth::Silent);
    hall.close().await;

    let without = Hall::build(Vec::new, |env| env.with("TRANSCRIBER_TOKEN", "")).await;
    let without = without.unwrap();
    let off = transcriber_health(without.state()).await.unwrap();
    assert_eq!(off, TranscriberHealth::NotSetUp);
    without.close().await;
}
