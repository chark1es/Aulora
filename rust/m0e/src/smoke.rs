//! The short call that CI runs against a real LiveKit server.
//!
//! Two participants exchange sound and pictures, share a screen, come back
//! after the room is deleted and after the server restarts, move to another
//! device and are removed. Tokens that are expired, revoked or replaced are
//! refused.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use aulora_media::{
    control::{Grant, Refusal, SeatIdentity, VideoCodec},
    engine::{Command, Phase, TileKey},
    livekit::{LiveKitTransport, check_relay},
    session::Notice,
    share::SourceId,
    synthetic::ColourCamera,
    transport::{RemoteMedia, Source, TrackKey, Transport, TransportError},
    video::DecodedPicture,
};
use tokio::{process, sync::mpsc::unbounded_channel};

use crate::{
    control::{LiveKit, Server, now_ms},
    party::{Party, eventually},
};

const CALL: &str = "smoke";
const SOON: Duration = Duration::from_secs(30);
/// The SDK alone may retry for a minute before it gives up.
const RECOVERY: Duration = Duration::from_secs(150);
const ANA_HZ: f32 = 440.0;
const BEN_HZ: f32 = 660.0;
const RED: [u8; 3] = [220, 30, 30];
const BLUE: [u8; 3] = [30, 30, 220];

fn close_to(colour: Option<[u8; 3]>, rgb: [u8; 3]) -> bool {
    let [red, green, blue] = rgb;
    colour.is_some_and(|colour| {
        colour
            .iter()
            .zip([blue, green, red])
            .all(|(a, b)| a.abs_diff(b) < 40)
    })
}

/// Both hear and see each other.
async fn exchange(ana: &Party, ben: &Party, stage: &str) -> Result<(), String> {
    for (here, there, hz, rgb) in [(ana, ben, BEN_HZ, BLUE), (ben, ana, ANA_HZ, RED)] {
        let (me, them) = (&here.name, &there.name);
        eventually(&format!("sound from {them} for {me} {stage}"), SOON, || {
            here.ears.heard(hz) > 0.05
        })
        .await?;
        eventually(&format!("picture of {them} for {me} {stage}"), SOON, || {
            here.show_cameras((640, 360));
            here.track(them, Source::Camera)
                .is_some_and(|track| close_to(here.colour(&TileKey::Remote(track)), rgb))
        })
        .await?;
    }
    println!("ok: sound and pictures both ways {stage}");
    Ok(())
}

struct Ignore;
impl RemoteMedia for Ignore {
    fn audio(&self, _: &TrackKey, _: &[i16]) {}
    fn video(&self, _: &TrackKey, _: &dyn DecodedPicture) {}
    fn ended(&self, _: &TrackKey) {}
}

/// Tries one token, straight at the media server.
async fn knock(livekit: &LiveKit, token: String) -> Result<(), TransportError> {
    let grant = Grant {
        url: livekit.url.clone(),
        token,
        generation: 0,
        room_generation: 0,
        expires_at: now_ms() + 600_000,
        may_speak: true,
        may_use_camera: true,
        may_share: true,
    };
    let (events, _keep) = unbounded_channel();
    let connection = LiveKitTransport::default()
        .connect(grant, Arc::new(Ignore), events)
        .await?;
    connection.close().await;
    Ok(())
}

async fn refused(livekit: &LiveKit, what: &str, token: String) -> Result<(), String> {
    match knock(livekit, token).await {
        Err(TransportError::Unauthorized) => {
            println!("ok: {what} is refused");
            Ok(())
        }
        other => Err(format!("{what} was not refused: {other:?}")),
    }
}

/// Proves that the server's TURN relay gives out addresses.
pub async fn turn() -> Result<(), String> {
    let livekit = LiveKit::from_env();
    let seat = SeatIdentity {
        user: "turn".into(),
        generation: 1,
    };
    let token = livekit.token("m0e-turn", &seat, Duration::from_secs(60));
    let address = check_relay(&livekit.url, &token).await?;
    println!("ok: TURN gave us {address}");
    Ok(())
}

pub async fn run(relay: bool, container: Option<String>) -> Result<(), String> {
    let livekit = LiveKit::from_env();
    let server = Server::new(livekit.clone(), CALL, 0);
    // Expires while the rest runs.
    let nobody = SeatIdentity {
        user: "late".into(),
        generation: 1,
    };
    let expired = livekit.token(&server.room(), &nobody, Duration::ZERO);
    let expired_at = Instant::now();
    let party = |name: &str, client: &str, hz, rgb| {
        let camera = Arc::new(ColourCamera::new(rgb));
        Party::synthetic(
            name,
            server.control(name, client),
            client,
            hz,
            camera,
            relay,
        )
    };
    let ana = party("ana", "desk", ANA_HZ, RED);
    let ben = party("ben", "laptop", BEN_HZ, BLUE);
    for party in [&ana, &ben] {
        party.join(CALL);
        party.live().await?;
        party.engine.send(Command::Camera(true));
    }
    println!(
        "ok: both joined, {}",
        if relay { "relayed" } else { "direct" }
    );
    exchange(&ana, &ben, "after joining").await?;

    // What Ben holds now will be stale later.
    let seat = |party: &Party, user: &str| {
        party
            .track(user, Source::Microphone)
            .map(|track| track.seat)
            .ok_or_else(|| format!("{user} is not in the roster"))
    };
    let life = Duration::from_secs(600);
    let ben_token = livekit.token(&server.room(), &seat(&ana, "ben")?, life);
    let ana_token = livekit.token(&server.room(), &seat(&ben, "ana")?, life);

    ana.engine.send(Command::Share(SourceId::Screen(1)));
    eventually("shared screen", SOON, || {
        let Some(track) = ben.track("ana", Source::Share) else {
            return false;
        };
        let tile = TileKey::Remote(track);
        ben.engine
            .send(Command::Show(tile.clone(), Some((1280, 720))));
        close_to(ben.colour(&tile), [200, 200, 0])
    })
    .await?;
    eventually("sound of the share", SOON, || {
        ben.ears.heard(1_320.0) > 0.03
    })
    .await?;
    println!("ok: a screen is shared with its sound");
    server.limit_to_vp8("ben");
    ana.until("share in VP8", SOON, |view| {
        view.sharing_codec == Some(VideoCodec::Vp8)
    })
    .await?;
    // Long enough for the old stream to be gone.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let pictures = ben.engine.picture_stats().converted;
    eventually("the share in VP8", SOON, || {
        ben.track("ana", Source::Share)
            .is_some_and(|track| close_to(ben.colour(&TileKey::Remote(track)), [200, 200, 0]))
            && ben.engine.picture_stats().converted > pictures + 60
    })
    .await?;
    ana.engine.send(Command::StopSharing);
    println!("ok: the share moves to VP8 for someone who needs it");

    // The room goes away: only a new grant brings them back.
    let grants = server.grants();
    livekit
        .rooms()
        .delete_room(&server.room())
        .await
        .map_err(|error| format!("deleting the room: {error}"))?;
    eventually("new grants", SOON, || server.grants() >= grants + 2).await?;
    ana.live().await?;
    ben.live().await?;
    exchange(&ana, &ben, "with new grants").await?;

    if let Some(container) = container {
        let status = process::Command::new("docker")
            .args(["restart", &container])
            .status()
            .await
            .map_err(|error| format!("docker restart: {error}"))?;
        if !status.success() {
            return Err(format!("docker restart {container} failed"));
        }
        for party in [&ana, &ben] {
            party
                .until("recovery", RECOVERY, |view| view.phase == Phase::Live)
                .await?;
        }
        // The first look can still be the old connection, so media decides.
        for (here, hz) in [(&ana, BEN_HZ), (&ben, ANA_HZ)] {
            eventually("sound after the restart", RECOVERY, || {
                here.ears.heard(hz) > 0.05
            })
            .await?;
        }
        exchange(&ana, &ben, "after the server restarted").await?;
    }

    // Ana picks up on a second device.
    let ana2 = party("ana", "phone", ANA_HZ, RED);
    ana2.until("roster", SOON, |view| view.other_device.is_some())
        .await?;
    ana2.join(CALL);
    ana2.until("question", SOON, |view| view.elsewhere.is_some())
        .await?;
    ana2.engine.send(Command::TakeOver);
    ana2.live().await?;
    let old = ana
        .until("takeover", SOON, |view| view.phase == Phase::Idle)
        .await?;
    if old.notice != Some(Notice::TakenOver) {
        return Err(format!("the first device was told {:?}", old.notice));
    }
    ana2.engine.send(Command::Camera(true));
    exchange(&ana2, &ben, "after moving to another device").await?;
    refused(
        &livekit,
        "the token of a seat that was taken over",
        ana_token,
    )
    .await?;

    server.remove("ben").await;
    let gone = ben
        .until("removal", SOON, |view| view.phase == Phase::Idle)
        .await?;
    if gone.notice != Some(Notice::Removed) {
        return Err(format!("the removed member was told {:?}", gone.notice));
    }
    ana2.until("departure", SOON, |view| view.participants.len() == 1)
        .await?;
    eventually("silence after the removal", SOON, || {
        ana2.ears.heard(BEN_HZ) < 0.005
    })
    .await?;
    println!("ok: a removed member is out and silent");

    ben.join(CALL);
    let turned_away = ben
        .until("refusal", SOON, |view| view.refusal.is_some())
        .await?;
    if turned_away.refusal != Some(Refusal::Forbidden) {
        return Err(format!("the server said {:?}", turned_away.refusal));
    }
    refused(&livekit, "the token of a removed member", ben_token).await?;
    // LiveKit allows a minute of clock drift.
    tokio::time::sleep_until((expired_at + Duration::from_secs(62)).into()).await;
    refused(&livekit, "an expired token", expired).await?;
    knock(&livekit, livekit.token(&server.room(), &nobody, life))
        .await
        .map_err(|error| format!("a good token must still work: {error}"))?;
    println!("ok: a valid token still works");
    println!("m0e smoke passed");
    Ok(())
}
