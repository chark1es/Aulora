//! Tries the call relay as a phone behind a strict network would: it takes an
//! address there and sends a question through it to LiveKit's media port. An
//! address alone proves little, because a relay gives one out and can still
//! refuse to pass anything on to LiveKit.
//!
//! LiveKit answers only within a call, so this joins an empty room of its own
//! and introduces itself with a made-up session description.
use super::doctor::livekit_token;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use md5::{Digest, Md5};
use ring::hmac;
use serde_json::json;
use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

const COOKIE: u32 = 0x2112_a442;
const BINDING: u16 = 0x0001;
const ALLOCATE: u16 = 0x0003;
const REFRESH: u16 = 0x0004;
const SEND: u16 = 0x0016;
const DATA_CAME: u16 = 0x0017;
const PERMIT: u16 = 0x0008;
const SUCCESS: u16 = 0x0100;
const FAILURE: u16 = 0x0110;

const USERNAME: u16 = 0x0006;
const INTEGRITY: u16 = 0x0008;
const ERROR_CODE: u16 = 0x0009;
const LIFETIME: u16 = 0x000d;
const PEER: u16 = 0x0012;
const DATA: u16 = 0x0013;
const REALM: u16 = 0x0014;
const NONCE: u16 = 0x0015;
const TRANSPORT: u16 = 0x0019;
const PRIORITY: u16 = 0x0024;
const FINGERPRINT: u16 = 0x8028;
const CONTROLLED: u16 = 0x8029;
const CONTROLLING: u16 = 0x802a;

/// How the server reaches LiveKit, and the key that both know.
pub(super) struct LiveKit<'a> {
    pub url: &'a str,
    pub key: &'a str,
    pub secret: &'a str,
}

/// One of the relay's addresses, as clients get them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Address {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

/// The way to the relay.
enum Link {
    Datagrams(UdpSocket),
    /// Messages follow each other without a gap. `rest` is what came of the
    /// next one, so giving up in between loses nothing.
    Stream {
        stream: Box<TlsStream<TcpStream>>,
        rest: Vec<u8>,
    },
}

impl Link {
    async fn open(to: &Address) -> Result<Self, String> {
        let silent = || "it can't be reached. Open its port and check its name".to_owned();
        let found = tokio::net::lookup_host((to.host.as_str(), to.port)).await;
        let relay = found
            .ok()
            .and_then(|mut all| all.find(SocketAddr::is_ipv4))
            .ok_or("its name leads nowhere")?;
        if !to.tls {
            let socket = UdpSocket::bind("0.0.0.0:0").await.map_err(|_| silent())?;
            socket.connect(relay).await.map_err(|_| silent())?;
            return Ok(Self::Datagrams(socket));
        }
        let connected = timeout(Duration::from_secs(5), TcpStream::connect(relay)).await;
        let stream = connected.map_err(|_| silent())?.map_err(|_| silent())?;
        // The same authorities as for every other request of the server.
        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        // And the same cryptography: the one provider that this build has.
        let config = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = ServerName::try_from(to.host.clone()).map_err(|_| "its name is invalid")?;
        let secured = TlsConnector::from(std::sync::Arc::new(config)).connect(name, stream);
        let secured = timeout(Duration::from_secs(5), secured).await;
        match secured {
            Ok(Ok(stream)) => Ok(Self::Stream {
                stream: Box::new(stream),
                rest: Vec::new(),
            }),
            _ => Err(format!(
                "it offers no encrypted connection with a valid certificate for {}",
                to.host
            )),
        }
    }

    async fn send(&mut self, packet: &Packet) -> std::io::Result<()> {
        match self {
            Self::Datagrams(socket) => socket.send(&packet.0).await.map(drop),
            Self::Stream { stream, .. } => {
                stream.write_all(&packet.0).await?;
                stream.flush().await
            }
        }
    }

    /// The next whole message.
    async fn receive(&mut self) -> std::io::Result<Vec<u8>> {
        match self {
            Self::Datagrams(socket) => {
                let mut buffer = vec![0; 2048];
                let length = socket.recv(&mut buffer).await?;
                buffer.truncate(length);
                Ok(buffer)
            }
            Self::Stream { stream, rest } => loop {
                if let Some(length) = rest.get(2..4) {
                    let length = 20 + usize::from(u16::from_be_bytes([length[0], length[1]]));
                    if rest.len() >= length {
                        let next = rest.split_off(length);
                        return Ok(std::mem::replace(rest, next));
                    }
                }
                if stream.read_buf(rest).await? == 0 {
                    return Err(std::io::ErrorKind::UnexpectedEof.into());
                }
            },
        }
    }
}

type Id = [u8; 12];

/// A STUN or TURN message that is being written.
struct Packet(Vec<u8>);

impl Packet {
    fn new(kind: u16, id: &Id) -> Self {
        let mut bytes = kind.to_be_bytes().to_vec();
        bytes.extend([0, 0]);
        bytes.extend(COOKIE.to_be_bytes());
        bytes.extend(id);
        Self(bytes)
    }

    /// The length counts what follows the header, with `more` still to come.
    fn count(&mut self, more: usize) {
        let length = (self.0.len() - 20 + more) as u16;
        self.0[2..4].copy_from_slice(&length.to_be_bytes());
    }

    fn with(mut self, kind: u16, value: &[u8]) -> Self {
        self.0.extend(kind.to_be_bytes());
        self.0.extend((value.len() as u16).to_be_bytes());
        self.0.extend(value);
        while !self.0.len().is_multiple_of(4) {
            self.0.push(0);
        }
        self.count(0);
        self
    }

    /// Signs everything so far.
    fn signed(mut self, key: &[u8]) -> Self {
        self.count(24);
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key);
        let tag = hmac::sign(&key, &self.0);
        self.with(INTEGRITY, tag.as_ref())
    }

    fn fingerprinted(mut self) -> Self {
        self.count(8);
        let sum = crc32(&self.0) ^ 0x5354_554e;
        self.with(FINGERPRINT, &sum.to_be_bytes())
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |mut crc, byte| {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
        crc
    })
}

/// The kind and ID of a message, if it is one.
fn head(bytes: &[u8]) -> Option<(u16, &[u8])> {
    let sound = bytes.len() >= 20 && bytes[4..8] == COOKIE.to_be_bytes();
    sound.then(|| (u16::from_be_bytes([bytes[0], bytes[1]]), &bytes[8..20]))
}

fn attribute(bytes: &[u8], wanted: u16) -> Option<&[u8]> {
    let mut rest = bytes.get(20..)?;
    while let [a, b, c, d, more @ ..] = rest {
        let length = usize::from(u16::from_be_bytes([*c, *d]));
        let value = more.get(..length)?;
        if u16::from_be_bytes([*a, *b]) == wanted {
            return Some(value);
        }
        rest = more.get(length.next_multiple_of(4)..)?;
    }
    None
}

fn masked(peer: SocketAddrV4) -> [u8; 8] {
    let port = (peer.port() ^ (COOKIE >> 16) as u16).to_be_bytes();
    let ip = (peer.ip().to_bits() ^ COOKIE).to_be_bytes();
    [0, 1, port[0], port[1], ip[0], ip[1], ip[2], ip[3]]
}

/// Credentials as the server gives them to people, for five minutes.
fn credentials(secret: &str, now: i64) -> (String, String) {
    let name = format!("{}:doctor", now / 1000 + 300);
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret.as_bytes());
    let password = STANDARD.encode(hmac::sign(&key, name.as_bytes()));
    (name, password)
}

struct Turn {
    link: Link,
    name: String,
    realm: Vec<u8>,
    nonce: Vec<u8>,
    key: Vec<u8>,
}

/// Asks until an answer to this very question comes. UDP loses packets.
async fn exchange(link: &mut Link, id: &Id, packet: &Packet) -> Result<Vec<u8>, String> {
    let silent = || "it doesn't answer. Open its port, also in the firewall".to_owned();
    for _ in 0..3 {
        link.send(packet).await.map_err(|_| silent())?;
        let answer = timeout(Duration::from_secs(1), async {
            loop {
                let message = link.receive().await?;
                if head(&message).is_some_and(|(_, answered)| answered == id) {
                    return std::io::Result::Ok(message);
                }
            }
        });
        if let Ok(Ok(message)) = answer.await {
            return Ok(message);
        }
    }
    Err(silent())
}

fn refusal(answer: &[u8]) -> u16 {
    match attribute(answer, ERROR_CODE) {
        Some([_, _, hundreds, rest, ..]) => u16::from(*hundreds) * 100 + u16::from(*rest),
        _ => 0,
    }
}

impl Turn {
    /// Takes an address at the relay.
    async fn allocate(mut link: Link, secret: &str, now: i64) -> Result<Self, String> {
        let transport = [17, 0, 0, 0];
        let id = rand::random();
        let first = Packet::new(ALLOCATE, &id).with(TRANSPORT, &transport);
        let answer = exchange(&mut link, &id, &first).await?;
        let (Some(realm), Some(nonce)) = (attribute(&answer, REALM), attribute(&answer, NONCE))
        else {
            return Err("it asked for no sign-in, so it isn't the relay that belongs here".into());
        };
        let (name, password) = credentials(secret, now);
        let mut key = Md5::new();
        for part in [name.as_bytes(), b":", realm, b":", password.as_bytes()] {
            key.update(part);
        }
        let mut turn = Self {
            name,
            realm: realm.to_vec(),
            nonce: nonce.to_vec(),
            key: key.finalize().to_vec(),
            link,
        };
        let answer = turn.ask(ALLOCATE, &[(TRANSPORT, &transport)]).await?;
        match head(&answer) {
            Some((kind, _)) if kind == ALLOCATE | SUCCESS => Ok(turn),
            _ if refusal(&answer) == 401 => {
                Err("it refuses the credentials. TURN_SECRET must be the same in both".into())
            }
            _ => Err(format!("it gave no address (error {})", refusal(&answer))),
        }
    }

    async fn ask(&mut self, kind: u16, attributes: &[(u16, &[u8])]) -> Result<Vec<u8>, String> {
        let id = rand::random();
        let packet = attributes
            .iter()
            .fold(Packet::new(kind, &id), |packet, (kind, value)| {
                packet.with(*kind, value)
            })
            .with(USERNAME, self.name.as_bytes())
            .with(REALM, &self.realm)
            .with(NONCE, &self.nonce)
            .signed(&self.key);
        exchange(&mut self.link, &id, &packet).await
    }

    /// Lets the relay pass packets to and from this address.
    async fn permit(&mut self, peer: SocketAddrV4) -> Result<(), String> {
        let answer = self.ask(PERMIT, &[(PEER, &masked(peer))]).await?;
        match head(&answer) {
            Some((kind, _)) if kind == PERMIT | SUCCESS => Ok(()),
            _ if refusal(&answer) == 403 => Err(format!(
                "it refuses to pass anything on to LiveKit at {}, so relayed calls connect and \
                 stay silent. Set NODE_IP to exactly this address",
                peer.ip()
            )),
            _ => Err(format!("it allows no packets (error {})", refusal(&answer))),
        }
    }

    /// Sends the question through the relay until LiveKit's answer comes back.
    async fn carry(&mut self, peer: SocketAddrV4, question: &Packet, id: &Id) -> bool {
        for _ in 0..16 {
            let packet = Packet::new(SEND, &rand::random())
                .with(PEER, &masked(peer))
                .with(DATA, &question.0);
            if self.link.send(&packet).await.is_err() {
                return false;
            }
            let answer = timeout(Duration::from_millis(500), async {
                while let Ok(came) = self.link.receive().await {
                    let from_peer = head(&came).is_some_and(|(kind, _)| kind == DATA_CAME);
                    let inner = attribute(&came, DATA).filter(|_| from_peer);
                    let answers = |inner: &[u8]| {
                        head(inner).is_some_and(|(kind, answered)| {
                            // A refusal of our role comes from LiveKit too.
                            answered == id && [BINDING | SUCCESS, BINDING | FAILURE].contains(&kind)
                        })
                    };
                    if inner.is_some_and(answers) {
                        return true;
                    }
                }
                false
            });
            if answer.await == Ok(true) {
                return true;
            }
        }
        false
    }

    async fn release(&mut self) {
        // It would end by itself after ten minutes.
        let _ = self.ask(REFRESH, &[(LIFETIME, &[0; 4])]).await;
    }
}

/// LiveKit's side of a call that is being set up.
#[derive(Debug, PartialEq)]
struct Offer {
    description: String,
    name: String,
    password: String,
    /// Such a server never leads.
    lite: bool,
}

/// Up to the end of the line, in plain text and inside JSON.
fn value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let rest = &text[text.find(name)? + name.len()..];
    rest.split(['\r', '\n', '\\', '"']).next()
}

/// LiveKit speaks protobuf until it gets JSON, and a session description is
/// plain text in both.
fn offer(message: &str) -> Option<Offer> {
    let start = message.find("v=0\r\n")?;
    let end = message.rfind("\r\n")? + 2;
    let description = message.get(start..end)?;
    Some(Offer {
        name: value(description, "a=ice-ufrag:")?.into(),
        password: value(description, "a=ice-pwd:")?.into(),
        lite: description.contains("a=ice-lite"),
        description: description.into(),
    })
}

/// The first IPv4 address for UDP that LiveKit offers.
fn media_address(message: &str) -> Option<SocketAddrV4> {
    message.match_indices("candidate:").find_map(|(at, _)| {
        let mut words = message[at..].split_whitespace().skip(2);
        if !words.next()?.eq_ignore_ascii_case("udp") {
            return None;
        }
        let ip: Ipv4Addr = words.nth(1)?.parse().ok()?;
        Some(SocketAddrV4::new(ip, words.next()?.parse().ok()?))
    })
}

/// Accepts everything that was offered, under our name.
fn accept(offer: &str, name: &str, password: &str, fingerprint: &str) -> String {
    let mut answer = String::new();
    for line in offer.lines() {
        let line = match line.split_once(':').map_or(line, |(kind, _)| kind) {
            "a=ice-ufrag" => format!("a=ice-ufrag:{name}"),
            "a=ice-pwd" => format!("a=ice-pwd:{password}"),
            "a=fingerprint" => format!("a=fingerprint:sha-256 {fingerprint}"),
            "a=setup" => "a=setup:active".into(),
            "a=sendonly" | "a=sendrecv" => "a=recvonly".into(),
            "a=candidate"
            | "a=end-of-candidates"
            | "a=ice-lite"
            | "a=ssrc"
            | "a=ssrc-group"
            | "a=msid" => continue,
            _ => line.to_owned(),
        };
        answer.push_str(&line);
        answer.push_str("\r\n");
    }
    answer
}

pub(super) fn letters(count: usize) -> String {
    (0..count)
        .map(|_| char::from(rand::random_range(b'a'..=b'z')))
        .collect()
}

/// The STUN servers that LiveKit tells an app to ask, in its answer to a join.
fn stun_servers(message: &[u8]) -> Vec<String> {
    // Protobuf has a field's number and its length before a name. The next field follows
    // without a gap, and its first byte can look like one more digit of the port.
    const ADDRESS: u8 = 0x0a;
    let named = message.windows(2).enumerate().filter_map(|(at, head)| {
        let length = usize::from(head[1]);
        let name = message.get(at + 2..at + 2 + length)?;
        let name = name.strip_prefix(b"stun:").filter(|_| head[0] == ADDRESS)?;
        String::from_utf8(name.to_vec()).ok()
    });
    named.collect()
}

/// An empty call of our own, in which LiveKit knows us.
struct Call {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    our_name: String,
    theirs: Offer,
    told: Told,
}

/// What every app in a call hears from LiveKit.
#[derive(Debug, PartialEq)]
pub(super) struct Told {
    /// Where to send media.
    pub media: SocketAddrV4,
    /// Whom to ask for one's own address.
    pub stun: Vec<String>,
}

/// Joins a room of its own. It speaks no TLS with LiveKit, so that has to be in a
/// network of ours.
async fn enter(livekit: &LiveKit<'_>, now: i64) -> Option<Call> {
    let room = format!("aulora-doctor-{}", letters(12));
    let grants = json!({"roomJoin": true, "room": room, "canPublish": false,
        "canPublishData": false, "canSubscribe": true, "hidden": true});
    let token = livekit_token(livekit.key, livekit.secret, now, "doctor", &grants);
    let base = livekit.url.trim_end_matches('/').replacen("http", "ws", 1);
    let url = format!("{base}/rtc?protocol=9&auto_subscribe=1&access_token={token}");
    // The error can hold the address, and with it the token.
    let joined = timeout(Duration::from_secs(5), connect_async(url)).await;
    let (mut socket, _) = joined.ok()?.ok()?;
    let (our_name, our_password) = (letters(8), letters(24));
    let fingerprint: Vec<String> = rand::random::<[u8; 32]>()
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect();
    let (mut theirs, mut media, mut stun) = (None, None, Vec::new());
    let introduced = timeout(Duration::from_secs(10), async {
        while theirs.is_none() || media.is_none() {
            let message = socket.next().await?.ok()?.into_data();
            stun.extend(stun_servers(&message));
            let message = String::from_utf8_lossy(&message);
            media = media.or_else(|| media_address(&message));
            if theirs.is_none()
                && let Some(found) = offer(&message)
            {
                let description = accept(
                    &found.description,
                    &our_name,
                    &our_password,
                    &fingerprint.join(":"),
                );
                let answer = json!({"answer": {"type": "answer", "sdp": description}});
                let answer = Message::Text(answer.to_string().into());
                socket.send(answer).await.ok()?;
                theirs = Some(found);
            }
        }
        Some(())
    });
    introduced.await.ok()??;
    let told = Told {
        media: media?,
        stun,
    };
    Some(Call {
        socket,
        our_name,
        theirs: theirs?,
        told,
    })
}

/// Joins an empty call only to hear that.
pub(super) async fn what_apps_hear(livekit: &LiveKit<'_>, now: i64) -> Option<Told> {
    let mut call = enter(livekit, now).await?;
    let _ = call.socket.close(None).await;
    Some(call.told)
}

/// Sends data through the relay to LiveKit and back. Returns the address that
/// it reached, or what is wrong in words that follow the relay's name.
pub(super) async fn try_out(
    relay: &Address,
    secret: &str,
    livekit: &LiveKit<'_>,
    now: i64,
) -> Result<SocketAddr, String> {
    let unwilling = "it can't be tried, because LiveKit let nobody into a call";
    let mut call = enter(livekit, now).await.ok_or(unwilling)?;
    let (theirs, peer) = (&call.theirs, call.told.media);

    let id = rand::random();
    let role = if theirs.lite { CONTROLLING } else { CONTROLLED };
    let question = Packet::new(BINDING, &id)
        .with(
            USERNAME,
            format!("{}:{}", theirs.name, call.our_name).as_bytes(),
        )
        .with(PRIORITY, &0x7e00_00ff_u32.to_be_bytes())
        .with(role, &rand::random::<[u8; 8]>())
        .signed(theirs.password.as_bytes())
        .fingerprinted();

    let mut turn = Turn::allocate(Link::open(relay).await?, secret, now).await?;
    let result = match turn.permit(peer).await {
        Ok(()) if turn.carry(peer, &question, &id).await => Ok(peer.into()),
        Ok(()) => Err(format!(
            "it takes packets for LiveKit at {peer}, and none come back. In a private network, set \
             NODE_IP to this machine's own address there. Otherwise check that this machine can \
             reach that address itself"
        )),
        Err(e) => Err(e),
    };
    turn.release().await;
    let _ = call.socket.close(None).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEER_ADDRESS: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 20), 7882);

    #[test]
    fn a_message_can_be_taken_apart_again() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let id = [7; 12];
        let packet = Packet::new(PERMIT, &id)
            .with(USERNAME, b"mira!")
            .with(PEER, &masked(PEER_ADDRESS))
            .signed(b"key")
            .fingerprinted();
        let bytes = &packet.0;
        assert_eq!(head(bytes), Some((PERMIT, id.as_slice())));
        assert_eq!(bytes.len(), 20 + 12 + 12 + 24 + 8);
        let length = u16::from_be_bytes([bytes[2], bytes[3]]);
        assert_eq!(usize::from(length), bytes.len() - 20);
        assert_eq!(attribute(bytes, USERNAME), Some(b"mira!".as_slice()));
        // 192.168.1.20 and 7882, each masked with the cookie.
        let peer = [0, 1, 0x3f, 0xd8, 0xe1, 0xba, 0xa5, 0x56];
        assert_eq!(attribute(bytes, PEER), Some(peer.as_slice()));
        assert_eq!(attribute(bytes, INTEGRITY).unwrap().len(), 20);
        assert_eq!(attribute(bytes, NONCE), None);
        for cut in 0..bytes.len() {
            attribute(&bytes[..cut], NONCE);
            head(&bytes[..cut]);
        }
    }

    #[test]
    fn livekits_offer_is_found_in_what_it_sends() {
        let description = "v=0\r\no=- 1 2 IN IP4 0.0.0.0\r\na=fingerprint:sha-256 AA:BB\r\n\
            m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=setup:actpass\r\n\
            a=sendrecv\r\na=ice-ufrag:theirs\r\na=ice-pwd:their-password\r\n\
            a=candidate:1 1 udp 2130706431 10.0.0.9 7882 typ host\r\na=mid:0\r\n";
        let message = format!("\u{1a}\u{5}offer\u{12}{description}\u{18}\u{1}");
        let found = offer(&message).unwrap();
        assert_eq!(found.description, description);
        assert_eq!(
            (&*found.name, &*found.password),
            ("theirs", "their-password")
        );
        assert!(!found.lite);
        let answer = accept(&found.description, "ours", "secret", "CC:DD");
        for line in [
            "a=ice-ufrag:ours",
            "a=ice-pwd:secret",
            "a=fingerprint:sha-256 CC:DD",
            "a=setup:active",
            "a=recvonly",
            "a=mid:0",
        ] {
            assert!(answer.contains(&format!("{line}\r\n")), "{answer}");
        }
        assert!(!answer.contains("theirs") && !answer.contains("candidate"));
        assert_eq!(offer("nothing"), None);
    }

    #[test]
    fn stun_servers_end_where_their_length_says() {
        // As LiveKit joins them: field 5 with two addresses, and field 6, whose first
        // byte is the character 0. A port would get that as its last digit.
        let mut servers: Vec<u8> = Vec::new();
        for name in ["stun:stun.l.google.com:19302", "stun:127.0.0.1:9"] {
            servers.extend([0x0a, name.len() as u8]);
            servers.extend(name.as_bytes());
        }
        let mut join = vec![0x22, 1, b'J', 0x2a, servers.len() as u8];
        join.extend(servers);
        join.extend([0x30, 1, 0x50, 15]);
        let found = stun_servers(&join);
        assert_eq!(found, ["stun.l.google.com:19302", "127.0.0.1:9"]);
        for other in [
            &b"a=ice-ufrag:stunned stun:a.example:3478"[..],
            b"\nstun:cut off",
            b"\x0a\x7fstun:a",
            b"\n",
        ] {
            assert!(stun_servers(other).is_empty(), "{other:?}");
        }
    }

    #[test]
    fn the_media_address_is_the_one_for_udp() {
        let trickle = r#"{"candidate":"candidate:9 1 tcp 1 192.168.1.20 7881 typ host",
            "x":"candidate:8 1 udp 2 192.168.1.20 7882 typ host ufrag a"}"#;
        assert_eq!(media_address(trickle), Some(PEER_ADDRESS));
        assert_eq!(media_address(r#"{"candidate":""}"#), None);
        assert_eq!(media_address("candidate:8 1 udp 2 fd00::1 7882 typ"), None);
    }

    /// A relay that lets one address through and answers for it.
    async fn relay(allowed: Ipv4Addr) -> SocketAddr {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buffer = [0; 2048];
            loop {
                let (length, from) = socket.recv_from(&mut buffer).await.unwrap();
                let asked = &buffer[..length];
                let (kind, id) = head(asked).unwrap();
                let id: Id = id.try_into().unwrap();
                let error = |code: [u8; 2]| {
                    Packet::new(kind | FAILURE, &id)
                        .with(ERROR_CODE, &[0, 0, code[0], code[1]])
                        .with(REALM, b"aulora")
                        .with(NONCE, b"once")
                };
                let peer = masked(SocketAddrV4::new(allowed, 7882));
                let answer = match kind {
                    SEND => {
                        let question = attribute(asked, DATA).unwrap();
                        let (_, inner) = head(question).unwrap();
                        let inner = Packet::new(BINDING | SUCCESS, &inner.try_into().unwrap());
                        Packet::new(DATA_CAME, &id).with(DATA, &inner.0)
                    }
                    _ if attribute(asked, USERNAME).is_none() => error([4, 1]),
                    PERMIT if attribute(asked, PEER) != Some(peer.as_slice()) => error([4, 3]),
                    _ => Packet::new(kind | SUCCESS, &id),
                };
                socket.send_to(&answer.0, from).await.unwrap();
            }
        });
        address
    }

    async fn turn(allowed: Ipv4Addr) -> Result<Turn, String> {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.connect(relay(allowed).await).await.unwrap();
        Turn::allocate(Link::Datagrams(socket), "north", 0).await
    }

    #[tokio::test]
    async fn an_address_is_not_enough() {
        let question = Packet::new(BINDING, &[9; 12]);
        let mut good = turn(*PEER_ADDRESS.ip()).await.unwrap();
        good.permit(PEER_ADDRESS).await.unwrap();
        assert!(good.carry(PEER_ADDRESS, &question, &[9; 12]).await);
        // This one gives out addresses too, and passes nothing on.
        let mut strict = turn(Ipv4Addr::new(10, 0, 0, 1)).await.unwrap();
        let refused = strict.permit(PEER_ADDRESS).await.unwrap_err();
        assert!(refused.contains("192.168.1.20") && refused.contains("NODE_IP"));
    }

    #[test]
    fn credentials_are_those_of_the_turn_rest_api() {
        let (name, password) = credentials("north", 1_800_000_000_000);
        assert_eq!(name, "1800000300:doctor");
        // printf 1800000300:doctor | openssl dgst -sha1 -hmac north -binary | base64
        assert_eq!(password, "nKywGibV6LWkcf4Yv+6X/4V9IYs=");
    }
}
