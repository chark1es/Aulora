//! Pushes that only the phone or browser they are for can read, and not the push service in
//! between: RFC 8291, in the one record that RFC 8188 calls `aes128gcm`.
#![forbid(unsafe_code)]

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as URL};
use p256::{
    PublicKey, SecretKey,
    elliptic_curve::{point::AffineCoordinates as _, sec1::ToEncodedPoint as _},
};
use ring::{
    aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    hkdf::{HKDF_SHA256, KeyType, Prk, Salt},
    rand::{SecureRandom as _, SystemRandom},
};
use zeroize::Zeroizing;

const SECRET: usize = 32;
const AUTH: usize = 16;
const SALT: usize = 16;
const TAG: usize = 16;
/// A point of the curve in full.
const POINT: usize = 65;
/// The salt, the size of a record, the length of the sender's key, and that key.
const HEAD: usize = SALT + 4 + 1 + POINT;
/// Every push service takes a message of this size.
const LONGEST: usize = 4096;
/// Shorter ones are filled up to this, so that their length says nothing.
const EVEN: usize = 512;
/// Stands after the text in the last record. Only zeros may follow.
const LAST: u8 = 2;

/// Who a push is for: what only the phone or browser itself has. It has no `Debug`, because it is
/// a secret.
pub struct Receiver {
    secret: SecretKey,
    auth: [u8; AUTH],
}

/// The part of a [`Receiver`] that a server needs. Whoever has it can only seal.
#[derive(Clone)]
pub struct Recipient {
    public: PublicKey,
    auth: [u8; AUTH],
}

/// Nothing if the system has no random numbers.
fn new_secret() -> Option<SecretKey> {
    let random = SystemRandom::new();
    // Nearly every number is one of the curve.
    for _ in 0..8 {
        let mut bytes = Zeroizing::new([0_u8; SECRET]);
        random.fill(&mut *bytes).ok()?;
        if let Ok(secret) = SecretKey::from_slice(&*bytes) {
            return Some(secret);
        }
    }
    None
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).ok()?;
    Some(bytes)
}

fn point(public: &PublicKey) -> Vec<u8> {
    public.to_encoded_point(false).as_bytes().to_vec()
}

struct Length(usize);

impl KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

fn expand<const N: usize>(from: &Prk, info: &[&[u8]]) -> Option<Zeroizing<[u8; N]>> {
    let mut out = Zeroizing::new([0; N]);
    from.expand(info, Length(N)).ok()?.fill(&mut *out).ok()?;
    Some(out)
}

/// The key and the nonce of one message. `own` and `other` are the two ends, and either gives the
/// same with the other's public half.
fn keys(
    own: &SecretKey,
    other: &PublicKey,
    auth: &[u8],
    receiver: &[u8],
    sender: &[u8],
    salt: &[u8],
) -> Option<(LessSafeKey, Nonce)> {
    let shared = (other.to_projective() * *own.to_nonzero_scalar()).to_affine();
    let shared: Zeroizing<[u8; SECRET]> = Zeroizing::new(shared.x().into());
    let first = Salt::new(HKDF_SHA256, auth).extract(&*shared);
    let secret = expand::<32>(&first, &[b"WebPush: info\0", receiver, sender])?;
    let second = Salt::new(HKDF_SHA256, salt).extract(&*secret);
    let key = expand::<16>(&second, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce = expand::<12>(&second, &[b"Content-Encoding: nonce\0"])?;
    let key = UnboundKey::new(&AES_128_GCM, &*key).ok()?;
    // Each message has a sender of its own, and so a key that seals nothing else.
    Some((LessSafeKey::new(key), Nonce::assume_unique_for_key(*nonce)))
}

impl Receiver {
    /// How many bytes [`Self::to_bytes`] has.
    pub const SIZE: usize = SECRET + AUTH;

    /// Nothing if the system has no random numbers.
    pub fn new() -> Option<Self> {
        Some(Self {
            secret: new_secret()?,
            auth: random()?,
        })
    }

    /// What [`Self::to_bytes`] gave. Nothing if it is something else.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (secret, auth) = bytes.split_at_checked(SECRET)?;
        Some(Self {
            secret: SecretKey::from_slice(secret).ok()?,
            auth: auth.try_into().ok()?,
        })
    }

    /// For a sealed file. Whoever has this can read every push.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let secret = Zeroizing::new(self.secret.to_bytes());
        Zeroizing::new([secret.as_slice(), &self.auth].concat())
    }

    pub fn recipient(&self) -> Recipient {
        Recipient {
            public: self.secret.public_key(),
            auth: self.auth,
        }
    }

    /// The text of a push. Nothing if it is for somebody else, or no such push at all.
    pub fn open(&self, message: &[u8]) -> Option<Vec<u8>> {
        let (head, sealed) = message.split_at_checked(HEAD)?;
        let (salt, rest) = head.split_at(SALT);
        let (size, rest) = rest.split_at(4);
        let size = u32::from_be_bytes(size.try_into().ok()?);
        let (length, sender) = rest.split_at(1);
        // More than one record would be too large for a push.
        if usize::from(length[0]) != POINT || sealed.len() > usize::try_from(size).ok()? {
            return None;
        }
        let other = PublicKey::from_sec1_bytes(sender).ok()?;
        let receiver = point(&self.secret.public_key());
        let (key, nonce) = keys(&self.secret, &other, &self.auth, &receiver, sender, salt)?;
        let mut text = sealed.to_vec();
        let text = key.open_in_place(nonce, Aad::empty(), &mut text).ok()?;
        let end = text.iter().rposition(|byte| *byte != 0)?;
        (text[end] == LAST).then(|| text[..end].to_vec())
    }
}

impl Recipient {
    /// The two values of a browser's `PushSubscription`, which UnifiedPush has too. Nothing if
    /// they aren't such keys.
    pub fn parse(p256dh: &str, auth: &str) -> Option<Self> {
        let public = URL.decode(p256dh.trim_end_matches('=')).ok()?;
        let auth = URL.decode(auth.trim_end_matches('=')).ok()?;
        if public.len() != POINT {
            return None;
        }
        Some(Self {
            public: PublicKey::from_sec1_bytes(&public).ok()?,
            auth: auth.try_into().ok()?,
        })
    }

    pub fn p256dh(&self) -> String {
        URL.encode(point(&self.public))
    }

    pub fn auth(&self) -> String {
        URL.encode(self.auth)
    }

    /// Goes out with `content-encoding: aes128gcm`. Nothing if the text is too long for a push, or
    /// if the system has no random numbers.
    pub fn seal(&self, text: &[u8]) -> Option<Vec<u8>> {
        self.seal_with(text, &new_secret()?, &random()?, EVEN)
    }

    fn seal_with(
        &self,
        text: &[u8],
        own: &SecretKey,
        salt: &[u8; SALT],
        least: usize,
    ) -> Option<Vec<u8>> {
        let mut record = [text, &[LAST]].concat();
        record.resize(record.len().max(least), 0);
        if HEAD + record.len() + TAG > LONGEST {
            return None;
        }
        let (receiver, sender) = (point(&self.public), point(&own.public_key()));
        let (key, nonce) = keys(own, &self.public, &self.auth, &receiver, &sender, salt)?;
        key.seal_in_place_append_tag(nonce, Aad::empty(), &mut record)
            .ok()?;
        let size = u32::try_from(LONGEST).ok()?.to_be_bytes();
        let length = u8::try_from(POINT).ok()?;
        Some([&salt[..], &size, &[length], &sender, &record].concat())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The example of RFC 8291, sections 5 and A.
    const TEXT: &[u8] = b"When I grow up, I want to be a watermelon";
    const PRIVATE: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
    const PUBLIC: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const OTHER: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    const SENDER: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
    const MESSAGE: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIg\
        Dll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyou\
        BWLVWGNWQexSgSxsj_Qulcy4a-fN";

    fn bytes(text: &str) -> Vec<u8> {
        URL.decode(text).unwrap()
    }

    fn of_the_rfc() -> Receiver {
        Receiver::from_bytes(&[bytes(PRIVATE), bytes(OTHER)].concat()).unwrap()
    }

    #[test]
    fn the_example_of_the_rfc_opens() {
        assert_eq!(of_the_rfc().open(&bytes(MESSAGE)).unwrap(), TEXT);
    }

    #[test]
    fn the_example_of_the_rfc_is_sealed_to_the_byte() {
        let to = Recipient::parse(PUBLIC, OTHER).unwrap();
        let (message, own) = (bytes(MESSAGE), SecretKey::from_slice(&bytes(SENDER)));
        let salt = message[..SALT].try_into().unwrap();
        let sealed = to.seal_with(TEXT, &own.unwrap(), &salt, 0).unwrap();
        assert_eq!(sealed, message);
        let own = of_the_rfc().recipient();
        assert_eq!(
            (own.p256dh().as_str(), own.auth().as_str()),
            (PUBLIC, OTHER)
        );
    }

    #[test]
    fn only_whoever_it_is_for_can_read_it() {
        let (mira, theo) = (Receiver::new().unwrap(), Receiver::new().unwrap());
        let to = mira.recipient();
        let to = Recipient::parse(&to.p256dh(), &to.auth()).unwrap();
        let sealed = to.seal(b"slate").unwrap();
        assert_eq!(mira.open(&sealed).unwrap(), b"slate");
        assert!(theo.open(&sealed).is_none());
        // The public half alone isn't enough to look like the server.
        let guess = Recipient {
            auth: [7; AUTH],
            ..to.clone()
        };
        assert!(mira.open(&guess.seal(b"slate").unwrap()).is_none());
        // The same words look different each time.
        assert_ne!(to.seal(b"slate").unwrap(), sealed);
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            // The size of a record only says how long one could be.
            let is_size = (SALT..SALT + 4).contains(&at);
            assert!(is_size || mira.open(&changed).is_none(), "{at}");
        }
        for short in [0, 1, HEAD - 1, HEAD, HEAD + TAG, sealed.len() - 1] {
            assert!(mira.open(&sealed[..short]).is_none(), "{short}");
        }
    }

    #[test]
    fn the_length_says_nothing() {
        let to = Receiver::new().unwrap().recipient();
        let size = |text: &[u8]| to.seal(text).map(|sealed| sealed.len());
        assert_eq!(size(b""), Some(614));
        assert_eq!(size(&[7; EVEN - 1]), Some(614));
        assert_eq!(size(&[7; LONGEST - HEAD - TAG - 1]), Some(LONGEST));
        assert_eq!(size(&[7; LONGEST - HEAD - TAG]), None);
    }

    #[test]
    fn zeros_at_the_end_of_a_text_stay() {
        let own = Receiver::new().unwrap();
        for text in [&b""[..], b"\0", b"slate\0\0", b"slate\x02"] {
            let sealed = own.recipient().seal(text).unwrap();
            assert_eq!(own.open(&sealed).unwrap(), text);
        }
    }

    #[test]
    fn a_receiver_comes_back_from_its_file() {
        let own = Receiver::new().unwrap();
        let kept = own.to_bytes();
        assert_eq!(kept.len(), Receiver::SIZE);
        let again = Receiver::from_bytes(&kept).unwrap();
        let sealed = own.recipient().seal(b"slate").unwrap();
        assert_eq!(again.open(&sealed).unwrap(), b"slate");
        for bad in [&kept[1..], &[0; Receiver::SIZE], &[]] {
            assert!(Receiver::from_bytes(bad).is_none());
        }
    }

    #[test]
    fn what_isnt_a_key_is_refused() {
        // The same point in the short form, one that isn't on the curve, and nonsense.
        let mut off = bytes(PUBLIC);
        off[40] ^= 1;
        let short = [&[2_u8][..], &bytes(PUBLIC)[1..33]].concat();
        for public in [
            URL.encode(off),
            URL.encode(short),
            "a b".into(),
            String::new(),
        ] {
            assert!(Recipient::parse(&public, OTHER).is_none(), "{public}");
        }
        for auth in ["", "BTBZ", "BTBZMqHH6r4Tts7J_aSIggAA"] {
            assert!(Recipient::parse(PUBLIC, auth).is_none(), "{auth}");
        }
        let padded = format!("{PUBLIC}=");
        assert!(Recipient::parse(&padded, &format!("{OTHER}==")).is_some());
    }
}
