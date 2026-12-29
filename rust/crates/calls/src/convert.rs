//! The server's words for a call, in the engine's.

use aulora_api::{Code, Id, calls as api, meetings, transcripts};
use aulora_media::control::{
    AudioTicket, CallId, CallKind, CallSnapshot, CallStatus, Claim, EndedBecause, Grant,
    JoinTarget, Joined, MediaFlags, MeetingId, Participant, PutOut, PutOutBecause, Refusal, Relay,
    Rights, SeatIdentity, UserId, VideoCodec,
};

/// The server counts in signed numbers, and never below zero.
pub fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// Back to the server. No generation is as high as this could fail for.
pub fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn user(id: Id) -> UserId {
    UserId(id.into())
}

pub fn kind(kind: CallKind) -> api::CallKind {
    match kind {
        CallKind::Voice => api::CallKind::Voice,
        CallKind::Video => api::CallKind::Video,
    }
}

pub fn decodes(codecs: Vec<VideoCodec>) -> Vec<api::VideoCodec> {
    let named = |codec| match codec {
        VideoCodec::Vp8 => api::VideoCodec::Vp8,
        VideoCodec::Vp9 => api::VideoCodec::Vp9,
        VideoCodec::Av1 => api::VideoCodec::Av1,
    };
    codecs.into_iter().map(named).collect()
}

fn codec(codec: api::VideoCodec) -> Option<VideoCodec> {
    match codec {
        api::VideoCodec::Vp8 => Some(VideoCodec::Vp8),
        api::VideoCodec::Vp9 => Some(VideoCodec::Vp9),
        api::VideoCodec::Av1 => Some(VideoCodec::Av1),
        api::VideoCodec::Other => None,
    }
}

fn rights(rights: api::Rights) -> Rights {
    Rights {
        speak: rights.speak,
        camera: rights.camera,
        share: rights.share,
    }
}

fn participant(row: api::Participant) -> Participant {
    Participant {
        user: user(row.user),
        generation: count(row.generation),
        identity: SeatIdentity(row.identity),
        client: row.client.map(|client| client.as_str().into()),
        guest: row.guest,
        joined_at: count(row.joined_at),
        media: MediaFlags {
            muted: row.media.muted,
            deafened: row.media.deafened,
            camera: row.media.camera,
            sharing: row.media.sharing,
        },
        silenced: row.silenced,
        rights: row.rights.map(rights),
        share: row.share.map(|share| share.as_str().into()),
    }
}

pub fn snapshot(call: api::Call) -> CallSnapshot {
    CallSnapshot {
        id: call.id.as_str().into(),
        channel: call.channel.map(|channel| channel.as_str().into()),
        kind: match call.kind {
            api::CallKind::Voice => CallKind::Voice,
            api::CallKind::Video => CallKind::Video,
        },
        status: match call.status {
            api::CallStatus::Ringing => CallStatus::Ringing,
            api::CallStatus::Active => CallStatus::Active,
            api::CallStatus::Ended => CallStatus::Ended,
        },
        version: count(call.version),
        room_generation: count(call.room),
        started_at: count(call.started_at),
        ringing: call.ringing.into_iter().map(user).collect(),
        participants: call.participants.into_iter().map(participant).collect(),
        sharer: call.sharer.map(user),
        alone_deadline: call.alone_deadline.map(count),
        alone_timeout_seconds: call
            .alone_timeout_seconds
            .and_then(|seconds| u32::try_from(seconds).ok()),
        ended_because: call.ended_because.map(|because| match because {
            api::EndedBecause::Finished => EndedBecause::Finished,
            api::EndedBecause::Alone => EndedBecause::Alone,
            api::EndedBecause::Unanswered => EndedBecause::Unanswered,
            api::EndedBecause::Lost => EndedBecause::Lost,
        }),
        transcript: call.transcript.map(|id| id.as_str().into()),
        put_out: call.put_out.map(|out| PutOut {
            because: match out.because {
                api::PutOutBecause::Removed => PutOutBecause::Removed,
                api::PutOutBecause::Meeting => PutOutBecause::Meeting,
            },
            ask: out.ask.into_iter().map(user).collect(),
        }),
        codecs: call.codecs.into_iter().filter_map(codec).collect(),
        report: call.report,
        server_now: count(call.server_now),
    }
}

/// Without an answer the engine tries again, so only what may pass is that.
pub fn refusal(code: Code) -> Refusal {
    match code {
        Code::Denied | Code::SignInRequired | Code::ConfirmRequired => Refusal::Forbidden,
        Code::NotFound | Code::Conflict => Refusal::Ended,
        Code::Unavailable | Code::RateLimited | Code::Expired => Refusal::Unreachable,
        Code::Invalid => Refusal::Unavailable,
    }
}

/// What came of joining this meeting, which had this call.
pub fn met(
    answer: Result<meetings::MeetingEntry, Code>,
    meeting: MeetingId,
    call: Option<CallId>,
) -> Result<Joined, Refusal> {
    use meetings::MeetingEntry::{Ended, Entered, InUse, MustAsk, NotOpen, Occupied};
    match answer.map_err(refusal)? {
        Entered { entry } => joined(Ok(entry)),
        NotOpen { opens_at } => Err(Refusal::NotOpen {
            opens_at: count(opens_at),
        }),
        MustAsk => Err(Refusal::MustAsk),
        InUse {
            claim, count: many, ..
        } => Err(Refusal::InUse {
            again: JoinTarget::Meeting {
                meeting,
                call,
                claim: Some(Claim {
                    call: claim.call.as_str().into(),
                    seen: claim.seen,
                }),
            },
            count: count(many),
        }),
        Occupied => Err(Refusal::Occupied),
        Ended => Err(Refusal::Ended),
    }
}

pub fn joined(answer: Result<api::Entry, Code>) -> Result<Joined, Refusal> {
    match answer.map_err(refusal)? {
        api::Entry::Joined {
            call, generation, ..
        } => Ok(Joined {
            call: snapshot(*call),
            generation: count(generation),
        }),
        api::Entry::Elsewhere { call, channel } => Err(Refusal::Elsewhere {
            call: call.as_str().into(),
            channel: channel.map(|channel| channel.as_str().into()),
        }),
        api::Entry::Full => Err(Refusal::Full),
        api::Entry::Ended => Err(Refusal::Ended),
        api::Entry::Off => Err(Refusal::Unavailable),
    }
}

pub fn seat(answer: Result<api::SeatState, Code>) -> Result<(), Refusal> {
    match answer.map_err(refusal)? {
        api::SeatState::Held => Ok(()),
        api::SeatState::Taken => Err(Refusal::SeatTaken),
        api::SeatState::Gone => Err(Refusal::Forbidden),
    }
}

/// Whether the share runs.
pub fn share(answer: Result<api::ShareState, Code>) -> Result<bool, Refusal> {
    match answer.map_err(refusal)? {
        api::ShareState::Shares => Ok(true),
        api::ShareState::Over => Ok(false),
        api::ShareState::Taken => Err(Refusal::SeatTaken),
        api::ShareState::Gone => Err(Refusal::Ended),
    }
}

/// A call often works without the relay, so not getting that is no reason to stay out.
pub fn grant(
    answer: Result<api::Granted, Code>,
    relay: Result<Option<api::Relay>, Code>,
) -> Result<Grant, Refusal> {
    let grant = match answer.map_err(refusal)? {
        api::Granted::Grant { grant } => grant,
        api::Granted::Taken => return Err(Refusal::SeatTaken),
        api::Granted::Gone => return Err(Refusal::Forbidden),
        api::Granted::Off => return Err(Refusal::Unavailable),
    };
    let relays = relay.ok().flatten().map(|relay| Relay {
        urls: relay.urls,
        username: relay.username,
        credential: relay.credential,
    });
    Ok(Grant {
        url: grant.url,
        token: grant.token,
        generation: count(grant.generation),
        room_generation: count(grant.room),
        expires_at: count(grant.expires_at),
        rights: rights(grant.rights),
        relays: relays.into_iter().collect(),
    })
}

/// `site` is the server's address, `https://` with a host.
pub fn ticket(
    answer: Result<transcripts::AudioTicket, Code>,
    site: &str,
) -> Result<AudioTicket, Refusal> {
    let ticket = answer.map_err(refusal)?;
    Ok(AudioTicket {
        // `http` becomes `ws`, and `https` becomes `wss`.
        url: site.replacen("http", "ws", 1) + transcripts::SOCKET,
        token: ticket.token,
    })
}
