//! A stand-in for the server's call control, which another package builds.
//!
//! It keeps the rules that the media depends on: one seat for each member, a
//! generation that grows with every claim, identities that name it, short
//! tokens minted only for the seat's holder, and removal that also revokes.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use aulora_media::control::{
    AudioTicket, CallControl, CallId, CallKind, CallSnapshot, CallStatus, ClientId, Generation,
    Grant, JoinTarget, Joined, MediaFlags, MediaNews, Participant, Refusal, Relay, Rights,
    SeatIdentity, ServerEvent, ShareId, TranscriptId, UserId, VideoCodec,
};
use livekit_api::{
    access_token::{AccessToken, VideoGrants},
    services::{
        ServerError, ServerErrorCode, ServiceError,
        room::{RemoveParticipantOptions, RoomClient},
    },
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Everything but H.264, which the test server refuses.
const DECODES: [VideoCodec; 3] = [VideoCodec::Vp8, VideoCodec::Vp9, VideoCodec::Av1];

type Answer<T> = std::pin::Pin<Box<dyn Future<Output = T> + Send>>;

/// The plan allows ten minutes at most.
const TOKEN_LIFE: Duration = Duration::from_secs(600);

/// How long LiveKit may take to remove someone, with every try. A takeover waits for it, and
/// the engine gives that 20 seconds.
const REMOVAL: Duration = Duration::from_secs(15);
const PAUSE: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub struct LiveKit {
    pub url: String,
    pub key: String,
    pub secret: String,
    /// The relay beside it, which a real server hands out with each grant.
    pub relay: Option<Relay>,
}

/// One claim of a member's seat. A real server hides the account. Here it can be
/// read back, for programs that share a room but no server.
pub struct Seat {
    user: UserId,
    generation: Generation,
}

impl Seat {
    fn identity(&self) -> SeatIdentity {
        SeatIdentity(format!("{}#{}", self.user, self.generation))
    }

    fn parse(identity: &str) -> Option<Self> {
        let (user, generation) = identity.rsplit_once('#')?;
        Some(Self {
            user: user.into(),
            generation: generation.parse().ok()?,
        })
    }
}

impl LiveKit {
    /// The defaults are the public credentials of the test server's
    /// configuration, which works for nothing else.
    pub fn from_env() -> Self {
        let read = |name: &str, fallback: &str| {
            std::env::var(name).unwrap_or_else(|_| fallback.to_owned())
        };
        Self {
            url: read("LIVEKIT_URL", "ws://127.0.0.1:7880"),
            key: read("LIVEKIT_API_KEY", "fixture"),
            secret: read(
                "LIVEKIT_API_SECRET",
                "fixture-secret-for-tests-only-0123456789",
            ),
            relay: std::env::var("TURN_URLS").ok().map(|urls| Relay {
                urls: urls.split(',').map(|url| url.trim().to_owned()).collect(),
                username: read("TURN_USERNAME", ""),
                credential: read("TURN_CREDENTIAL", ""),
            }),
        }
    }

    pub fn rooms(&self) -> RoomClient {
        let host = self.url.replacen("ws", "http", 1);
        RoomClient::with_api_key(&host, &self.key, &self.secret)
    }

    /// A token for one seat. `life` may be zero, for one that has expired.
    pub fn token(&self, room: &str, seat: &SeatIdentity, life: Duration) -> String {
        AccessToken::with_api_key(&self.key, &self.secret)
            .with_identity(&seat.0)
            .with_ttl(life)
            .with_grants(VideoGrants {
                room_join: true,
                room: room.to_owned(),
                can_publish: Some(true),
                can_subscribe: Some(true),
                can_publish_data: Some(false),
                ..VideoGrants::default()
            })
            .to_jwt()
            .expect("a token can be signed")
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_millis() as u64
}

#[derive(Default)]
struct State {
    version: u64,
    room_generation: u64,
    last_seat: Generation,
    seats: BTreeMap<UserId, (Generation, ClientId, MediaFlags)>,
    shut_out: BTreeSet<UserId>,
    /// Members that count as able to show VP8 only.
    only_vp8: BTreeSet<UserId>,
    grants: u64,
    /// Why the old seat is still in LiveKit's room after a takeover.
    not_removed: Option<String>,
    listeners: Vec<(UserId, UnboundedSender<ServerEvent>)>,
}

/// One call on one LiveKit server.
pub struct Server {
    livekit: LiveKit,
    call: CallId,
    state: Mutex<State>,
}

impl Server {
    /// Seats start above `first`, so that a program started again doesn't use
    /// an identity twice.
    pub fn new(livekit: LiveKit, call: &str, first: Generation) -> Arc<Self> {
        Arc::new(Self {
            livekit,
            call: call.into(),
            state: Mutex::new(State {
                version: 1,
                room_generation: 1,
                last_seat: first,
                ..State::default()
            }),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn room(&self) -> String {
        format!("m0e-{}-{}", self.call, self.state().room_generation)
    }

    pub fn grants(&self) -> u64 {
        self.state().grants
    }

    pub fn control(self: &Arc<Self>, user: &str, client: &str) -> Arc<Control> {
        Arc::new(Control {
            server: Arc::clone(self),
            user: user.into(),
            client: client.into(),
        })
    }

    fn snapshot(&self, state: &State, viewer: &UserId) -> CallSnapshot {
        CallSnapshot {
            id: self.call.clone(),
            channel: None,
            kind: CallKind::Voice,
            status: CallStatus::Active,
            version: state.version,
            room_generation: state.room_generation,
            started_at: 0,
            ringing: vec![],
            participants: state
                .seats
                .iter()
                .map(|(user, (generation, client, media))| Participant {
                    user: user.clone(),
                    generation: *generation,
                    identity: Seat {
                        user: user.clone(),
                        generation: *generation,
                    }
                    .identity(),
                    client: (user == viewer).then(|| client.clone()),
                    guest: None,
                    joined_at: *generation,
                    media: *media,
                    silenced: false,
                    rights: None,
                    share: None,
                })
                .collect(),
            sharer: None,
            alone_deadline: None,
            alone_timeout_seconds: None,
            ended_because: None,
            transcript: None,
            put_out: None,
            codecs: if state.seats.keys().any(|user| state.only_vp8.contains(user)) {
                vec![VideoCodec::Vp8]
            } else {
                DECODES.to_vec()
            },
            report: false,
            server_now: now_ms(),
        }
    }

    fn publish(&self, state: &mut State) {
        state.version += 1;
        let listeners = std::mem::take(&mut state.listeners);
        for (user, listener) in listeners {
            let call = self.snapshot(state, &user);
            if listener.send(ServerEvent::Call(call)).is_ok() {
                state.listeners.push((user, listener));
            }
        }
    }

    fn grant(&self, state: &mut State, seat: &Seat) -> Grant {
        state.grants += 1;
        let room = format!("m0e-{}-{}", self.call, state.room_generation);
        Grant {
            url: self.livekit.url.clone(),
            token: self.livekit.token(&room, &seat.identity(), TOKEN_LIFE),
            generation: seat.generation,
            room_generation: state.room_generation,
            expires_at: now_ms() + TOKEN_LIFE.as_millis() as u64,
            rights: Rights::ALL,
            relays: self.livekit.relay.iter().cloned().collect(),
        }
    }

    /// Ejects a seat and refuses every token it was given before now. Like the real server it
    /// tries again until LiveKit has confirmed it, but not for longer than [`REMOVAL`].
    async fn eject(&self, room: &str, seat: &Seat) -> Result<(), String> {
        let identity = seat.identity();
        // LiveKit refuses tokens from before this second, so one made in the
        // current second needs the next.
        let revoke_token_ts = (now_ms() / 1_000 + 1) as i64;
        let rooms = self.livekit.rooms();
        let began = Instant::now();
        let mut was_missing = false;
        let mut reason = "no answer".to_owned();
        loop {
            let options = RemoveParticipantOptions { revoke_token_ts };
            let asked = rooms.remove_participant_with_options(room, &identity.0, options);
            let left = REMOVAL.saturating_sub(began.elapsed());
            match tokio::time::timeout(left, asked).await {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(ServiceError::Twirp(ServerError::Twirp(error))))
                    if error.code == ServerErrorCode::NOT_FOUND =>
                {
                    // The real server asks twice too: LiveKit notes nothing if the room closes
                    // in between.
                    if was_missing {
                        return Ok(());
                    }
                    was_missing = true;
                    continue;
                }
                Ok(Err(error)) => reason = error.to_string(),
                Err(_) => {}
            }
            if began.elapsed() + PAUSE >= REMOVAL {
                return Err(format!(
                    "LiveKit didn't remove {identity} within {REMOVAL:?}: {reason}"
                ));
            }
            eprintln!("removing {identity} failed, trying again: {reason}");
            tokio::time::sleep(PAUSE).await;
        }
    }

    /// Whether LiveKit has removed the old seat after each takeover until now.
    pub fn removed(&self) -> Result<(), String> {
        self.state().not_removed.clone().map_or(Ok(()), Err)
    }

    /// Makes a member look like an old browser.
    pub fn limit_to_vp8(&self, user: &str) {
        let mut state = self.state();
        state.only_vp8.insert(user.into());
        self.publish(&mut state);
    }

    /// Takes a member's access away in the middle of a call.
    pub async fn remove(&self, user: &str) -> Result<(), String> {
        let user = UserId::from(user);
        let seat = {
            let mut state = self.state();
            state.shut_out.insert(user.clone());
            let seat = state.seats.remove(&user);
            self.publish(&mut state);
            seat
        };
        match seat {
            Some((generation, ..)) => self.eject(&self.room(), &Seat { user, generation }).await,
            None => Ok(()),
        }
    }

    /// Adds members that other programs seated, as LiveKit lists them. The two
    /// devices of the call test have no server of their own to share.
    pub async fn mirror_room(self: Arc<Self>) {
        let rooms = self.livekit.rooms();
        loop {
            if let Ok(present) = rooms.list_participants(&self.room()).await {
                let mut state = self.state();
                let mut seats: BTreeMap<_, _> = present
                    .iter()
                    .filter_map(|row| Seat::parse(&row.identity))
                    .map(|seat| {
                        let row = (seat.generation, "elsewhere".into(), MediaFlags::default());
                        (seat.user, row)
                    })
                    .collect();
                // Ours are known better here.
                let local: BTreeSet<_> = state
                    .listeners
                    .iter()
                    .map(|(user, _)| user.clone())
                    .collect();
                seats.retain(|user, _| !local.contains(user));
                for user in &local {
                    if let Some(seat) = state.seats.get(user) {
                        seats.insert(user.clone(), seat.clone());
                    }
                }
                if seats != state.seats {
                    state.seats = seats;
                    self.publish(&mut state);
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

/// The call control of one member on one client.
pub struct Control {
    server: Arc<Server>,
    user: UserId,
    client: ClientId,
}

impl Control {
    fn holds(&self, state: &State, seat: Generation) -> Result<Seat, Refusal> {
        if state.shut_out.contains(&self.user) {
            return Err(Refusal::Forbidden);
        }
        match state.seats.get(&self.user) {
            Some((generation, ..)) if *generation == seat => Ok(Seat {
                user: self.user.clone(),
                generation: seat,
            }),
            Some(_) => Err(Refusal::SeatTaken),
            None => Err(Refusal::Forbidden),
        }
    }
}

impl CallControl for Control {
    fn join(
        &self,
        _: JoinTarget,
        takeover: bool,
        _: Vec<VideoCodec>,
    ) -> Answer<Result<Joined, Refusal>> {
        let server = Arc::clone(&self.server);
        let mut state = server.state();
        if state.shut_out.contains(&self.user) {
            return Box::pin(async { Err(Refusal::Forbidden) });
        }
        let held = state.seats.get(&self.user).cloned();
        if let Some((_, client, _)) = &held
            && *client != self.client
            && !takeover
        {
            let call = server.call.clone();
            return Box::pin(async {
                Err(Refusal::Elsewhere {
                    call,
                    channel: None,
                })
            });
        }
        state.last_seat += 1;
        let generation = state.last_seat;
        state.seats.insert(
            self.user.clone(),
            (generation, self.client.clone(), MediaFlags::default()),
        );
        server.publish(&mut state);
        let joined = Joined {
            call: server.snapshot(&state, &self.user),
            generation,
        };
        drop(state);
        let room = server.room();
        let old = held.map(|(generation, ..)| Seat {
            user: self.user.clone(),
            generation,
        });
        Box::pin(async move {
            if let Some(old) = old
                && let Err(reason) = server.eject(&room, &old).await
            {
                eprintln!("{reason}");
                server.state().not_removed = Some(reason);
            }
            Ok(joined)
        })
    }

    fn grant(&self, _: CallId, seat: Generation) -> Answer<Result<Grant, Refusal>> {
        let mut state = self.server.state();
        let answer = self
            .holds(&state, seat)
            .map(|seat| self.server.grant(&mut state, &seat));
        Box::pin(async { answer })
    }

    fn leave(&self, _: CallId, seat: Generation) -> Answer<()> {
        let mut state = self.server.state();
        if self.holds(&state, seat).is_ok() {
            state.seats.remove(&self.user);
            self.server.publish(&mut state);
        }
        Box::pin(async {})
    }

    fn end(&self, _: CallId) -> Answer<Result<(), Refusal>> {
        Box::pin(async { Ok(()) })
    }

    fn decline(&self, _: CallId) -> Answer<Result<(), Refusal>> {
        Box::pin(async { Ok(()) })
    }

    fn stay(&self, _: CallId, _: Generation) -> Answer<Result<(), Refusal>> {
        Box::pin(async { Ok(()) })
    }

    fn connected(&self, _: CallId, seat: Generation) -> Answer<Result<(), Refusal>> {
        let answer = self.holds(&self.server.state(), seat).map(|_| ());
        Box::pin(async { answer })
    }

    fn media(&self, _: CallId, seat: Generation, news: MediaNews) -> Answer<Result<(), Refusal>> {
        let mut state = self.server.state();
        let answer = self.holds(&state, seat).map(|_| ());
        if answer.is_ok()
            && let Some((_, _, media)) = state.seats.get_mut(&self.user)
        {
            *media = MediaFlags {
                muted: news.muted,
                deafened: news.deafened,
                camera: news.camera,
                sharing: media.sharing,
            };
            self.server.publish(&mut state);
        }
        Box::pin(async { answer })
    }

    fn share(
        &self,
        _: CallId,
        seat: Generation,
        _: ShareId,
        on: bool,
    ) -> Answer<Result<bool, Refusal>> {
        let mut state = self.server.state();
        let answer = self.holds(&state, seat).map(|_| on);
        if answer.is_ok()
            && let Some((_, _, media)) = state.seats.get_mut(&self.user)
        {
            media.sharing = on;
            self.server.publish(&mut state);
        }
        Box::pin(async { answer })
    }

    fn audio_ticket(&self, _: TranscriptId) -> Answer<Result<AudioTicket, Refusal>> {
        Box::pin(async { Err(Refusal::Ended) })
    }

    fn opt_out(&self, _: TranscriptId, _: bool) -> Answer<Result<(), Refusal>> {
        Box::pin(async { Err(Refusal::Ended) })
    }

    fn events(&self) -> UnboundedReceiver<ServerEvent> {
        let (listener, events) = unbounded_channel();
        let mut state = self.server.state();
        if !state.seats.is_empty() {
            let call = self.server.snapshot(&state, &self.user);
            let _ = listener.send(ServerEvent::Call(call));
        }
        state.listeners.push((self.user.clone(), listener));
        events
    }
}
