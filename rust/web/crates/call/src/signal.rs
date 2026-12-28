//! The messages of LiveKit's signalling that a call needs, out of
//! `livekit_rtc.proto` and `livekit_models.proto` of LiveKit 1.14.1.
use crate::wire::{Value, Writer, fields};
use aulora_api::calls::VideoCodec;

/// As LiveKit and the browsers name it.
#[must_use]
pub fn codec_name(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::Vp8 => "vp8",
        VideoCodec::Vp9 => "vp9",
        VideoCodec::Av1 => "av1",
        VideoCodec::Other => "other",
    }
}

/// Reads a name such as `video/VP9`.
#[must_use]
pub fn codec_named(kind: &str) -> Option<VideoCodec> {
    let (video, name) = kind.split_once('/')?;
    if !video.eq_ignore_ascii_case("video") {
        return None;
    }
    let is = |codec: &VideoCodec| name.eq_ignore_ascii_case(codec_name(*codec));
    VideoCodec::USED.into_iter().find(is)
}

/// Where a codec stands in an offer that wants `first`, counted from 0. What isn't used here
/// has no place: Safari would offer H.264, which the deployment doesn't allow.
///
/// An offer has to name the others too. LiveKit's own library takes the first offer with a
/// picture as the list of all that will ever come, and reads later pictures by it. A share in
/// VP9 would be lost after a camera in VP8, and so would one that moves to VP8.
#[must_use]
pub fn codec_place(kind: &str, first: VideoCodec) -> Option<u8> {
    let repairs = ["video/rtx", "video/red", "video/ulpfec"];
    match codec_named(kind) {
        Some(codec) if codec == first => Some(0),
        Some(_) => Some(1),
        None => repairs
            .iter()
            .any(|name| kind.eq_ignore_ascii_case(name))
            .then_some(2),
    }
}

/// What a track shows or lets hear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Camera = 1,
    Microphone = 2,
    Share = 3,
    ShareSound = 4,
}

impl Source {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::Share => "share",
            Self::ShareSound => "share-sound",
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        [
            Self::Camera,
            Self::Microphone,
            Self::Share,
            Self::ShareSound,
        ]
        .into_iter()
        .find(|source| source.name() == name)
    }

    #[must_use]
    pub fn is_video(self) -> bool {
        matches!(self, Self::Camera | Self::Share)
    }

    fn numbered(number: u64) -> Option<Self> {
        Some(match number {
            1 => Self::Camera,
            2 => Self::Microphone,
            3 => Self::Share,
            4 => Self::ShareSound,
            _ => return None,
        })
    }
}

/// One of the sizes in which a picture is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// 0 is the smallest.
    pub quality: u8,
    pub rid: &'static str,
    pub scale: f64,
    pub width: u32,
    pub height: u32,
    pub bitrate: u32,
    pub rate: u32,
}

pub struct NewTrack<'a> {
    /// How the offer names the track.
    pub cid: &'a str,
    pub source: Source,
    pub muted: bool,
    pub width: u32,
    pub height: u32,
    /// Of a picture.
    pub codec: VideoCodec,
    pub layers: &'a [Layer],
}

/// What the server has to know to go on where the connection broke.
pub struct Known<'a> {
    /// The newest descriptions of the receiving connection.
    pub answer: Option<&'a str>,
    pub offer: Option<&'a str>,
    pub subscribed: &'a [&'a str],
    /// Of every track that is sent, its name in the offer and what the server
    /// said about it.
    pub published: &'a [(&'a str, &'a [u8])],
}

fn request(field: u32, body: Writer) -> Vec<u8> {
    Writer::default().bytes(field, &body.done()).done()
}

fn description(kind: &str, sdp: &str, id: u32) -> Writer {
    Writer::default()
        .text(1, kind)
        .text(2, sdp)
        .number(3, u64::from(id))
}

#[must_use]
pub fn offer(sdp: &str, id: u32) -> Vec<u8> {
    request(1, description("offer", sdp, id))
}

#[must_use]
pub fn answer(sdp: &str, id: u32) -> Vec<u8> {
    request(2, description("answer", sdp, id))
}

/// `candidate` is the browser's own JSON.
#[must_use]
pub fn trickle(candidate: &str, receiving: bool) -> Vec<u8> {
    request(3, Writer::default().text(1, candidate).flag(2, receiving))
}

#[must_use]
pub fn add_track(track: &NewTrack) -> Vec<u8> {
    let mut body = Writer::default()
        .text(1, track.cid)
        .number(3, u64::from(track.source.is_video()))
        .number(4, u64::from(track.width))
        .number(5, u64::from(track.height))
        .flag(6, track.muted)
        .number(8, track.source as u64);
    let mut codec = Writer::default()
        .text(1, codec_name(track.codec))
        .text(2, track.cid);
    for layer in track.layers {
        let layer = Writer::default()
            .number(1, u64::from(layer.quality))
            .number(2, u64::from(layer.width))
            .number(3, u64::from(layer.height))
            .number(4, u64::from(layer.bitrate))
            .text(7, layer.rid)
            .done();
        body = body.bytes(9, &layer);
        codec = codec.bytes(4, &layer);
    }
    if track.source.is_video() {
        body = body.bytes(10, &codec.done());
    } else {
        // The sound is never sent twice: not every browser can read that.
        body = body.flag(13, true);
    }
    if track.source == Source::ShareSound {
        // In stereo and without pauses, as it is more often music than speech.
        body = body.bytes(17, &[0, 1]);
    }
    request(4, body)
}

#[must_use]
pub fn mute(sid: &str, muted: bool) -> Vec<u8> {
    request(5, Writer::default().text(1, sid).flag(2, muted))
}

#[must_use]
pub fn subscribe(sids: &[&str], wanted: bool) -> Vec<u8> {
    request(6, subscription(sids, wanted))
}

fn subscription(sids: &[&str], wanted: bool) -> Writer {
    sids.iter()
        .fold(Writer::default(), |body, sid| body.text(1, sid))
        .flag(2, wanted)
}

/// Asks for a picture in the size in which it is shown, or for none.
#[must_use]
pub fn picture(sid: &str, size: Option<(u32, u32)>) -> Vec<u8> {
    let (width, height) = size.unwrap_or_default();
    request(
        7,
        Writer::default()
            .text(1, sid)
            .flag(3, size.is_none())
            .number(5, u64::from(width))
            .number(6, u64::from(height)),
    )
}

#[must_use]
pub fn leave() -> Vec<u8> {
    request(8, Writer::default().number(2, 1))
}

#[must_use]
pub fn sync(state: &Known) -> Vec<u8> {
    let mut body = Writer::default();
    if let Some(sdp) = state.answer {
        body = body.bytes(1, &description("answer", sdp, 0).done());
    }
    body = body.bytes(2, &subscription(state.subscribed, true).done());
    for (cid, info) in state.published {
        body = body.bytes(3, &Writer::default().text(1, cid).bytes(2, info).done());
    }
    if let Some(sdp) = state.offer {
        body = body.bytes(5, &description("offer", sdp, 0).done());
    }
    request(12, body)
}

#[must_use]
pub fn ping(now: u64) -> Vec<u8> {
    request(16, Writer::default().number(1, now))
}

#[must_use]
pub fn resize(sid: &str, width: u32, height: u32) -> Vec<u8> {
    request(
        18,
        Writer::default()
            .text(1, sid)
            .number(2, u64::from(width))
            .number(3, u64::from(height)),
    )
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Description {
    pub sdp: String,
    pub id: u32,
    /// Which track each part of the description carries. A browser may use a
    /// part again for another track, and then only this names the new one.
    pub tracks: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub sid: String,
    pub source: Source,
    pub muted: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Member {
    pub sid: String,
    pub identity: String,
    pub gone: bool,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Relay {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Join {
    pub me: Member,
    pub others: Vec<Member>,
    pub relays: Vec<Relay>,
    /// Both in seconds, 0 if the server didn't say.
    pub silence: u32,
    pub interval: u32,
}

/// What the server wants to happen after it hung up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum After {
    #[default]
    Nothing,
    Resume,
    Restart,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Leave {
    pub after: After,
    /// LiveKit's `DisconnectReason`.
    pub reason: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Speaker {
    pub sid: String,
    pub level: f32,
    pub speaking: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Response {
    Join(Join),
    Answer(Description),
    Offer(Description),
    Trickle {
        candidate: String,
        receiving: bool,
    },
    Update(Vec<Member>),
    Published {
        cid: String,
        sid: String,
        /// The codec that the server takes a picture in. It may not be ours.
        codec: Option<VideoCodec>,
        info: Vec<u8>,
    },
    Leave(Leave),
    Mute {
        sid: String,
        muted: bool,
    },
    Speakers(Vec<Speaker>),
    /// Of each person, how good the connection is: poor, good, excellent, lost.
    Connections(Vec<(String, u8)>),
    /// Which sizes of a track that we send anybody wants.
    Wanted {
        sid: String,
        sizes: Vec<(u8, bool)>,
    },
    Unpublished {
        sid: String,
    },
    Resumed(Vec<Relay>),
    /// A track that we may not send.
    Refused {
        cid: String,
    },
    /// Everything that a call doesn't need, answers to a ping among it.
    Other,
}

fn small(value: Value) -> u32 {
    u32::try_from(value.number()).unwrap_or_default()
}

fn text(bytes: &[u8], field: u32) -> Option<String> {
    Some(
        fields(bytes)?
            .into_iter()
            .find(|(at, _)| *at == field)
            .map(|(_, value)| value.text())
            .unwrap_or_default(),
    )
}

fn read_description(bytes: &[u8]) -> Option<Description> {
    let mut found = Description::default();
    for (field, value) in fields(bytes)? {
        match field {
            2 => found.sdp = value.text(),
            3 => found.id = small(value),
            4 => found
                .tracks
                .push((text(value.bytes(), 1)?, text(value.bytes(), 2)?)),
            _ => {}
        }
    }
    Some(found)
}

fn read_track(bytes: &[u8]) -> Option<Option<Track>> {
    let (mut sid, mut source, mut muted) = (String::new(), None, false);
    for (field, value) in fields(bytes)? {
        match field {
            1 => sid = value.text(),
            4 => muted = value.flag(),
            9 => source = Source::numbered(value.number()),
            _ => {}
        }
    }
    // A track without a source isn't one of ours, and is left alone.
    Some(source.map(|source| Track { sid, source, muted }))
}

/// The first codec of a track. There is one, unless it is sent in two.
fn read_codec(track: &[u8]) -> Option<Option<VideoCodec>> {
    let fields = fields(track)?;
    let Some((_, first)) = fields.iter().find(|(field, _)| *field == 13) else {
        return Some(None);
    };
    Some(codec_named(&text(first.bytes(), 1)?))
}

fn read_member(bytes: &[u8]) -> Option<Member> {
    let mut found = Member::default();
    for (field, value) in fields(bytes)? {
        match field {
            1 => found.sid = value.text(),
            2 => found.identity = value.text(),
            3 => found.gone = value.number() == 3,
            4 => found.tracks.extend(read_track(value.bytes())?),
            _ => {}
        }
    }
    Some(found)
}

fn read_relay(bytes: &[u8]) -> Option<Relay> {
    let mut found = Relay::default();
    for (field, value) in fields(bytes)? {
        match field {
            1 => found.urls.push(value.text()),
            2 => found.username = value.text(),
            3 => found.credential = value.text(),
            _ => {}
        }
    }
    Some(found)
}

/// LiveKit names public STUN servers of other companies unless its operator says
/// otherwise. Nobody needs them: it has an address that everyone can reach, or a
/// relay. So a call tells nobody else that it happens.
#[must_use]
pub fn relays(servers: &[Relay]) -> Vec<Relay> {
    let is_relay = |url: &String| url.starts_with("turn:") || url.starts_with("turns:");
    let mut found: Vec<Relay> = Vec::new();
    for server in servers {
        let mut relay = server.clone();
        relay.urls.retain(is_relay);
        if !relay.urls.is_empty() && !found.contains(&relay) {
            found.push(relay);
        }
    }
    found
}

fn read_join(bytes: &[u8]) -> Option<Join> {
    let mut found = Join::default();
    for (field, value) in fields(bytes)? {
        match field {
            2 => found.me = read_member(value.bytes())?,
            3 => found.others.push(read_member(value.bytes())?),
            5 => found.relays.push(read_relay(value.bytes())?),
            10 => found.silence = small(value),
            11 => found.interval = small(value),
            _ => {}
        }
    }
    Some(found)
}

fn read_leave(bytes: &[u8]) -> Option<Leave> {
    let (mut found, mut may_return) = (Leave::default(), false);
    for (field, value) in fields(bytes)? {
        match field {
            1 => may_return = value.flag(),
            2 => found.reason = small(value),
            3 => {
                found.after = match value.number() {
                    1 => After::Resume,
                    2 => After::Restart,
                    _ => After::Nothing,
                }
            }
            _ => {}
        }
    }
    if may_return && found.after == After::Nothing {
        found.after = After::Restart;
    }
    Some(found)
}

fn read_sizes(bytes: &[u8]) -> Option<(u8, bool)> {
    let (mut quality, mut wanted) = (0, false);
    for (field, value) in fields(bytes)? {
        match field {
            1 => quality = value.number() as u8,
            2 => wanted = value.flag(),
            _ => {}
        }
    }
    Some((quality, wanted))
}

fn read_wanted(bytes: &[u8]) -> Option<Response> {
    let (mut sid, mut plain, mut coded) = (String::new(), Vec::new(), Vec::new());
    for (field, value) in fields(bytes)? {
        match field {
            1 => sid = value.text(),
            2 => plain.push(read_sizes(value.bytes())?),
            // We send one codec, so there is one entry.
            3 => {
                for (field, value) in fields(value.bytes())? {
                    if field == 2 {
                        coded.push(read_sizes(value.bytes())?);
                    }
                }
            }
            _ => {}
        }
    }
    let sizes = if coded.is_empty() { plain } else { coded };
    Some(Response::Wanted { sid, sizes })
}

fn read_speaker(bytes: &[u8]) -> Option<Speaker> {
    let mut found = Speaker {
        sid: String::new(),
        level: 0.0,
        speaking: false,
    };
    for (field, value) in fields(bytes)? {
        match field {
            1 => found.sid = value.text(),
            2 => found.level = value.float(),
            3 => found.speaking = value.flag(),
            _ => {}
        }
    }
    Some(found)
}

/// Every entry of the list in field 1.
fn list<T>(bytes: &[u8], read: impl Fn(&[u8]) -> Option<T>) -> Option<Vec<T>> {
    fields(bytes)?
        .into_iter()
        .filter(|(field, _)| *field == 1)
        .map(|(_, value)| read(value.bytes()))
        .collect()
}

/// One message from the server, or nothing if it is garbled.
#[must_use]
pub fn read(bytes: &[u8]) -> Option<Response> {
    let Some((field, value)) = fields(bytes)?.into_iter().next() else {
        return Some(Response::Other);
    };
    let body = value.bytes();
    Some(match field {
        1 => Response::Join(read_join(body)?),
        2 => Response::Answer(read_description(body)?),
        3 => Response::Offer(read_description(body)?),
        4 => {
            let receiving = fields(body)?
                .iter()
                .any(|(field, value)| *field == 2 && value.flag());
            Response::Trickle {
                candidate: text(body, 1)?,
                receiving,
            }
        }
        5 => Response::Update(list(body, read_member)?),
        6 => {
            let info = fields(body)?
                .iter()
                .find(|(field, _)| *field == 2)
                .map(|(_, value)| value.bytes())
                .unwrap_or_default();
            Response::Published {
                cid: text(body, 1)?,
                sid: text(info, 1)?,
                codec: read_codec(info)?,
                info: info.to_vec(),
            }
        }
        8 => Response::Leave(read_leave(body)?),
        9 => {
            let muted = fields(body)?
                .iter()
                .any(|(field, value)| *field == 2 && value.flag());
            Response::Mute {
                sid: text(body, 1)?,
                muted,
            }
        }
        10 => Response::Speakers(list(body, read_speaker)?),
        12 => Response::Connections(list(body, |entry| {
            let quality = fields(entry)?
                .iter()
                .find(|(field, _)| *field == 2)
                .map_or(0, |(_, value)| value.number() as u8);
            Some((text(entry, 1)?, quality))
        })?),
        14 => read_wanted(body)?,
        17 => Response::Unpublished {
            sid: text(body, 1)?,
        },
        19 => Response::Resumed(list(body, read_relay)?),
        22 => {
            let parts = fields(body)?;
            let refused = parts
                .iter()
                .any(|(field, value)| *field == 2 && value.flag());
            match parts.iter().find(|(field, _)| *field == 5) {
                Some((_, track)) if refused => Response::Refused {
                    cid: text(track.bytes(), 1)?,
                },
                _ => Response::Other,
            }
        }
        _ => Response::Other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(field: u32, body: Writer) -> Option<Response> {
        read(&Writer::default().bytes(field, &body.done()).done())
    }

    fn member(sid: &str, identity: &str) -> Writer {
        Writer::default().text(1, sid).text(2, identity)
    }

    #[test]
    fn reads_who_is_there_and_how_to_reach_the_server() {
        let camera = Writer::default()
            .text(1, "TR_1")
            .number(2, 1)
            .flag(4, true)
            .number(9, 1);
        let strange = Writer::default().text(1, "TR_2").number(9, 77);
        let other = member("PA_2", "b")
            .number(3, 2)
            .bytes(4, &camera.done())
            .bytes(4, &strange.done());
        let relay = Writer::default()
            .text(1, "turn:one")
            .text(1, "turn:two")
            .text(2, "u")
            .text(3, "p");
        let join = Writer::default()
            .bytes(2, &member("PA_1", "a").done())
            .bytes(3, &other.done())
            .bytes(5, &relay.done())
            .number(10, 15)
            .number(11, 5);
        assert_eq!(
            response(1, join),
            Some(Response::Join(Join {
                me: Member {
                    sid: "PA_1".into(),
                    identity: "a".into(),
                    ..Member::default()
                },
                others: vec![Member {
                    sid: "PA_2".into(),
                    identity: "b".into(),
                    gone: false,
                    tracks: vec![Track {
                        sid: "TR_1".into(),
                        source: Source::Camera,
                        muted: true
                    }],
                }],
                relays: vec![Relay {
                    urls: vec!["turn:one".into(), "turn:two".into()],
                    username: "u".into(),
                    credential: "p".into(),
                }],
                silence: 15,
                interval: 5,
            }))
        );
    }

    #[test]
    fn tells_somebody_who_left_from_somebody_who_is_there() {
        let gone = Writer::default().bytes(1, &member("PA_1", "a").number(3, 3).done());
        let Some(Response::Update(list)) = response(5, gone) else {
            panic!("an update")
        };
        assert!(list[0].gone);
        let there = Writer::default().bytes(1, &member("PA_1", "a").number(3, 2).done());
        let Some(Response::Update(list)) = response(5, there) else {
            panic!("an update")
        };
        assert!(!list[0].gone);
    }

    #[test]
    fn reads_an_offer_with_the_names_of_its_tracks() {
        let entry = Writer::default().text(1, "2").text(2, "TR_9");
        let offer = description("offer", "v=0", 7).bytes(4, &entry.done());
        assert_eq!(
            response(3, offer),
            Some(Response::Offer(Description {
                sdp: "v=0".into(),
                id: 7,
                tracks: vec![("2".into(), "TR_9".into())],
            }))
        );
    }

    #[test]
    fn reads_what_to_do_after_the_server_hung_up() {
        let leave = |body| match response(8, body) {
            Some(Response::Leave(leave)) => leave,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            leave(Writer::default().number(2, 4)),
            Leave {
                after: After::Nothing,
                reason: 4
            }
        );
        assert_eq!(leave(Writer::default().number(3, 1)).after, After::Resume);
        assert_eq!(
            leave(Writer::default().number(2, 6).number(3, 2)).after,
            After::Restart
        );
        // The older way to say it.
        assert_eq!(leave(Writer::default().flag(1, true)).after, After::Restart);
    }

    #[test]
    fn reads_which_sizes_are_wanted_in_both_places() {
        let size = |quality, on| Writer::default().number(1, quality).flag(2, on).done();
        let codec = Writer::default()
            .text(1, "vp8")
            .bytes(2, &size(0, true))
            .bytes(2, &size(2, false));
        let new = Writer::default()
            .text(1, "TR")
            .bytes(2, &size(1, true))
            .bytes(3, &codec.done());
        assert_eq!(
            response(14, new),
            Some(Response::Wanted {
                sid: "TR".into(),
                sizes: vec![(0, true), (2, false)]
            })
        );
        let old = Writer::default().text(1, "TR").bytes(2, &size(1, true));
        assert_eq!(
            response(14, old),
            Some(Response::Wanted {
                sid: "TR".into(),
                sizes: vec![(1, true)]
            })
        );
    }

    #[test]
    fn a_refused_track_is_told_from_an_accepted_one() {
        let track = Writer::default().text(1, "cid");
        let refused = Writer::default().number(2, 2).bytes(5, &track.done());
        assert_eq!(
            response(22, refused),
            Some(Response::Refused { cid: "cid".into() })
        );
        let track = Writer::default().text(1, "cid");
        assert_eq!(
            response(22, Writer::default().bytes(5, &track.done())),
            Some(Response::Other)
        );
    }

    #[test]
    fn keeps_what_the_server_said_about_a_track() {
        let info = Writer::default().text(1, "TR_1").number(99, 5).done();
        assert_eq!(
            response(6, Writer::default().text(1, "cid").bytes(2, &info)),
            Some(Response::Published {
                cid: "cid".into(),
                sid: "TR_1".into(),
                codec: None,
                info
            })
        );
    }

    #[test]
    fn an_offer_names_the_wanted_codec_first_and_every_other_one_too() {
        let place = |kind| codec_place(kind, VideoCodec::Vp9);
        assert_eq!(place("video/VP9"), Some(0));
        assert_eq!(place("video/VP8"), Some(1));
        assert_eq!(place("video/AV1"), Some(1));
        assert_eq!(place("video/rtx"), Some(2));
        assert_eq!(place("video/H264"), None);
        assert_eq!(codec_place("video/VP8", VideoCodec::Vp8), Some(0));
    }

    #[test]
    fn reads_which_codec_the_server_takes() {
        let taken = |kind: &str| {
            let codec = Writer::default().text(1, kind).done();
            let info = Writer::default().text(1, "TR_1").bytes(13, &codec).done();
            match response(6, Writer::default().text(1, "cid").bytes(2, &info)) {
                Some(Response::Published { codec, .. }) => codec,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(taken("video/VP9"), Some(VideoCodec::Vp9));
        assert_eq!(taken("video/vp8"), Some(VideoCodec::Vp8));
        assert_eq!(taken("audio/opus"), None);
        assert_eq!(taken("video/h264"), None);
    }

    #[test]
    fn garbled_messages_are_refused_at_every_depth() {
        assert_eq!(read(&[0x0a, 5, 1]), None);
        let broken = Writer::default().bytes(3, &[0x0a, 200]);
        assert_eq!(response(1, broken), None);
        assert_eq!(read(&[]), Some(Response::Other));
        assert_eq!(response(77, Writer::default()), Some(Response::Other));
    }

    #[test]
    fn a_new_camera_names_its_sizes_for_the_codec_that_is_sent() {
        let layers = crate::layers::camera(1280, 720, 30);
        let bytes = add_track(&NewTrack {
            cid: "cid",
            source: Source::Camera,
            muted: false,
            width: 1280,
            height: 720,
            codec: VideoCodec::Vp8,
            layers: &layers,
        });
        let request = fields(&bytes).expect("a message");
        let body = fields(request[0].1.bytes()).expect("a track");
        assert_eq!(request[0].0, 4);
        assert_eq!(body.iter().filter(|(field, _)| *field == 9).count(), 3);
        let codec = body
            .iter()
            .find(|(field, _)| *field == 10)
            .expect("a codec")
            .1;
        assert_eq!(text(codec.bytes(), 1).as_deref(), Some("vp8"));
        assert_eq!(text(codec.bytes(), 2).as_deref(), Some("cid"));
        assert!(!body.iter().any(|(field, _)| *field == 13));
    }

    #[test]
    fn a_tile_that_nobody_sees_asks_for_no_picture() {
        let body = |bytes: Vec<u8>| {
            let request = fields(&bytes).expect("a message")[0].1.bytes().to_vec();
            fields(&request)
                .expect("settings")
                .iter()
                .map(|(field, value)| (*field, value.number()))
                .collect::<Vec<_>>()
        };
        assert_eq!(body(picture("TR", None)), [(1, 0), (3, 1)]);
        assert_eq!(
            body(picture("TR", Some((320, 180)))),
            [(1, 0), (5, 320), (6, 180)]
        );
    }

    #[test]
    fn only_relays_are_used_and_each_once() {
        let server = |urls: &[&str]| Relay {
            urls: urls.iter().map(ToString::to_string).collect(),
            username: "u".into(),
            credential: "p".into(),
        };
        let given = [
            server(&["stun:stun.example.test:19302", "stun:other.example.test"]),
            server(&["turn:relay.test?transport=udp", "stun:relay.test"]),
            server(&["turn:relay.test?transport=udp"]),
            server(&["turns:relay.test:5349"]),
        ];
        let expected = [
            server(&["turn:relay.test?transport=udp"]),
            server(&["turns:relay.test:5349"]),
        ];
        assert_eq!(relays(&given), expected);
    }

    #[test]
    fn every_source_has_a_name_that_leads_back() {
        for number in 1..=4 {
            let source = Source::numbered(number).expect("a source");
            assert_eq!(source as u64, number);
            assert_eq!(Source::named(source.name()), Some(source));
        }
        assert_eq!(Source::named("else"), None);
    }
}
