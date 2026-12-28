//! OpenID Connect: discovery, signing keys and ID tokens.
use super::settings::ProviderConfig;
use crate::{Request, State, outbound::https_url};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};
use subtle::ConstantTimeEq;

/// How long a provider's description and keys are kept.
const KEEP_MS: i64 = 60 * 60 * 1000;
/// An unknown key asks the provider again, but not more often than this.
const REFRESH_MS: i64 = 30 * 1000;
/// Clocks may differ by this much, in seconds.
const SKEW: i64 = 60;
const MAX_SUBJECT: usize = 255;

pub(super) type Claims = Map<String, Value>;

/// Why a sign-in with a provider failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    /// It can't be reached, or it answers something that isn't its protocol.
    Unavailable,
    /// Its description names another issuer than the settings.
    WrongIssuer,
    /// What it says about the person doesn't hold up.
    Untrusted,
}

impl Problem {
    pub(super) fn explain(self) -> &'static str {
        match self {
            Self::Unavailable => "The provider can't be reached, or its discovery URL is wrong.",
            Self::WrongIssuer => "The provider names another issuer than the one that is set.",
            Self::Untrusted => "The provider's answer couldn't be verified.",
        }
    }
}

type Outcome<T> = Result<T, Problem>;

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Metadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub jwks_uri: String,
    pub userinfo_endpoint: Option<String>,
    #[serde(default)]
    pub token_endpoint_auth_methods_supported: Vec<String>,
    #[serde(default)]
    pub authorization_response_iss_parameter_supported: bool,
}

type Kept<T> = Mutex<HashMap<String, (i64, Arc<T>)>>;

/// What providers published, by URL.
#[derive(Default)]
pub(crate) struct Cache {
    metadata: Kept<Metadata>,
    keys: Kept<Vec<Key>>,
}

fn kept<T>(cache: &Kept<T>, url: &str, since: i64) -> Option<Arc<T>> {
    let cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    let (at, value) = cache.get(url)?;
    (*at > since).then(|| value.clone())
}

fn keep<T>(cache: &Kept<T>, url: &str, now: i64, value: T) -> Arc<T> {
    let value = Arc::new(value);
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    cache.retain(|_, (at, _)| *at > now - KEEP_MS);
    cache.insert(url.into(), (now, value.clone()));
    value
}

pub(super) async fn json(state: &State, request: Request) -> Outcome<Value> {
    let request = request.header("accept", "application/json");
    let reply = state.outbound().send(request).await;
    let reply = reply.map_err(|_| Problem::Unavailable)?;
    if !reply.ok() {
        return Err(Problem::Unavailable);
    }
    serde_json::from_slice(&reply.body).map_err(|_| Problem::Unavailable)
}

impl Cache {
    pub(super) async fn metadata(
        &self,
        state: &State,
        config: &ProviderConfig,
    ) -> Outcome<Arc<Metadata>> {
        let url = config.discovery.as_deref().ok_or(Problem::Unavailable)?;
        match kept(&self.metadata, url, state.now() - KEEP_MS) {
            // The settings may have changed since it was read.
            Some(metadata) if issuer_fits(config, &metadata.issuer) => Ok(metadata),
            _ => self.fresh_metadata(state, config).await,
        }
    }

    pub(super) async fn fresh_metadata(
        &self,
        state: &State,
        config: &ProviderConfig,
    ) -> Outcome<Arc<Metadata>> {
        let url = config.discovery.as_deref().ok_or(Problem::Unavailable)?;
        let document = json(state, Request::get(url)).await?;
        let metadata: Metadata =
            serde_json::from_value(document).map_err(|_| Problem::Unavailable)?;
        if !issuer_fits(config, &metadata.issuer) {
            return Err(Problem::WrongIssuer);
        }
        let endpoints = [
            Some(&metadata.authorization_endpoint),
            Some(&metadata.token_endpoint),
            Some(&metadata.jwks_uri),
            metadata.userinfo_endpoint.as_ref(),
        ];
        if endpoints
            .into_iter()
            .flatten()
            .any(|url| https_url(url).is_none())
        {
            return Err(Problem::Unavailable);
        }
        Ok(keep(&self.metadata, url, state.now(), metadata))
    }

    async fn keys(&self, state: &State, url: &str, max_age: i64) -> Outcome<Arc<Vec<Key>>> {
        if let Some(keys) = kept(&self.keys, url, state.now() - max_age) {
            return Ok(keys);
        }
        let document = json(state, Request::get(url)).await?;
        let keys = document["keys"].as_array().ok_or(Problem::Unavailable)?;
        let keys = keys.iter().filter_map(Key::parse).collect();
        Ok(keep(&self.keys, url, state.now(), keys))
    }

    /// Verifies an ID token for this server and returns its claims.
    pub(super) async fn id_token(
        &self,
        state: &State,
        config: &ProviderConfig,
        metadata: &Metadata,
        token: &str,
        nonce: &str,
    ) -> Outcome<Claims> {
        let keys = self.keys(state, &metadata.jwks_uri, KEEP_MS).await?;
        let claims = match verify(token, &keys) {
            // The provider may have started to use a new key.
            Err(Rejected::UnknownKey) => {
                let keys = self.keys(state, &metadata.jwks_uri, REFRESH_MS).await?;
                verify(token, &keys)
            }
            verified => verified,
        };
        let claims = claims.map_err(|_| Problem::Untrusted)?;
        let expected = Expected {
            issuer: &metadata.issuer,
            audience: &config.client_id,
            nonce,
            now: state.now() / 1000,
        };
        if expected.fits(&claims) {
            Ok(claims)
        } else {
            Err(Problem::Untrusted)
        }
    }
}

/// Microsoft's description covers every tenant of the discovery URL, so its
/// issuer has a gap for the tenant. Everyone else must match exactly.
fn issuer_fits(config: &ProviderConfig, issuer: &str) -> bool {
    if config.id == "microsoft" {
        return issuer
            .strip_prefix("https://login.microsoftonline.com/")
            .and_then(|rest| rest.strip_suffix("/v2.0"))
            .is_some_and(|tenant| tenant == "{tenantid}" || is_tenant(tenant));
    }
    issuer == config.issuer
}

fn is_tenant(text: &str) -> bool {
    text.len() == 36 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

struct Expected<'a> {
    issuer: &'a str,
    audience: &'a str,
    nonce: &'a str,
    now: i64,
}

impl Expected<'_> {
    fn fits(&self, claims: &Claims) -> bool {
        let text = |name: &str| claims.get(name).and_then(Value::as_str);
        // Some providers send a time with a fraction.
        let time = |name: &str| claims.get(name).and_then(Value::as_f64).map(|t| t as i64);
        let audience = match claims.get("aud") {
            Some(Value::String(one)) => one == self.audience,
            // With several, the token must say that it was made for us.
            Some(Value::Array(all)) => {
                all.iter().any(|one| one == self.audience)
                    && (all.len() == 1 || text("azp") == Some(self.audience))
            }
            _ => false,
        };
        self.issuer_is(text("iss"), text("tid"))
            && audience
            && text("azp").is_none_or(|party| party == self.audience)
            && time("exp").is_some_and(|exp| exp > self.now - SKEW)
            && time("iat").is_some_and(|iat| iat <= self.now + SKEW)
            && time("nbf").is_none_or(|nbf| nbf <= self.now + SKEW)
            && text("nonce")
                .is_some_and(|nonce| bool::from(nonce.as_bytes().ct_eq(self.nonce.as_bytes())))
            && text("sub").is_some_and(|sub| (1..=MAX_SUBJECT).contains(&sub.len()))
    }

    fn issuer_is(&self, issuer: Option<&str>, tenant: Option<&str>) -> bool {
        let Some(issuer) = issuer else { return false };
        if self.issuer.contains("{tenantid}") {
            return tenant.is_some_and(|tenant| {
                is_tenant(tenant) && self.issuer.replace("{tenantid}", tenant) == issuer
            });
        }
        // Google documents both spellings.
        issuer == self.issuer
            || (self.issuer == "https://accounts.google.com" && issuer == "accounts.google.com")
    }
}

#[derive(Debug)]
struct Key {
    id: Option<String>,
    algorithm: Option<String>,
    material: Material,
}

#[derive(Debug)]
enum Material {
    Rsa { n: Vec<u8>, e: Vec<u8> },
    P256(Vec<u8>),
}

#[derive(Debug, PartialEq, Eq)]
enum Rejected {
    UnknownKey,
    Invalid,
}

fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

impl Key {
    /// Keys of other kinds, and keys for encryption, are left out.
    fn parse(key: &Value) -> Option<Self> {
        if key["use"].as_str().is_some_and(|usage| usage != "sig") {
            return None;
        }
        let part = |name: &str| decode(key[name].as_str()?);
        let material = match (key["kty"].as_str()?, key["crv"].as_str()) {
            ("RSA", _) => Material::Rsa {
                n: part("n")?,
                e: part("e")?,
            },
            ("EC", Some("P-256")) => {
                let (x, y) = (part("x")?, part("y")?);
                if x.len() != 32 || y.len() != 32 {
                    return None;
                }
                Material::P256([&[4u8][..], &x, &y].concat())
            }
            _ => return None,
        };
        Some(Self {
            id: key["kid"].as_str().map(str::to_owned),
            algorithm: key["alg"].as_str().map(str::to_owned),
            material,
        })
    }

    /// The algorithm must fit the kind of key. The token alone never decides,
    /// so nothing can pass a public key off as a shared secret.
    fn verifies(&self, algorithm: &str, message: &[u8], signature: &[u8]) -> bool {
        if self
            .algorithm
            .as_deref()
            .is_some_and(|own| own != algorithm)
        {
            return false;
        }
        match (&self.material, algorithm) {
            (Material::Rsa { n, e }, "RS256" | "PS256") => {
                let scheme = if algorithm == "RS256" {
                    &signature::RSA_PKCS1_2048_8192_SHA256
                } else {
                    &signature::RSA_PSS_2048_8192_SHA256
                };
                RsaPublicKeyComponents { n, e }
                    .verify(scheme, message, signature)
                    .is_ok()
            }
            (Material::P256(point), "ES256") => {
                UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, point)
                    .verify(message, signature)
                    .is_ok()
            }
            _ => false,
        }
    }
}

/// Checks the signature of a compact JWT and returns its claims, unchecked.
fn verify(token: &str, keys: &[Key]) -> Result<Claims, Rejected> {
    let (message, signature) = token.rsplit_once('.').ok_or(Rejected::Invalid)?;
    let (header, payload) = message.split_once('.').ok_or(Rejected::Invalid)?;
    let object = |part: &str| -> Option<Claims> { serde_json::from_slice(&decode(part)?).ok() };
    let header = object(header).ok_or(Rejected::Invalid)?;
    // An extension that must be understood, and isn't.
    if header.contains_key("crit") {
        return Err(Rejected::Invalid);
    }
    let algorithm = header.get("alg").and_then(Value::as_str);
    let algorithm = algorithm.ok_or(Rejected::Invalid)?;
    if !matches!(algorithm, "RS256" | "PS256" | "ES256") {
        return Err(Rejected::Invalid);
    }
    let signature = decode(signature).ok_or(Rejected::Invalid)?;
    let id = header.get("kid").and_then(Value::as_str);
    let mut candidates = keys
        .iter()
        .filter(|key| id.is_none() || key.id.as_deref() == id)
        .peekable();
    if candidates.peek().is_none() {
        return Err(Rejected::UnknownKey);
    }
    if candidates.any(|key| key.verifies(algorithm, message.as_bytes(), &signature)) {
        object(payload).ok_or(Rejected::Invalid)
    } else {
        Err(Rejected::Invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Made once with OpenSSL. The private key was thrown away.
    const N: &str = "28CqmyW53UMBeGPN174A9PvQsysbELVDX48_Vyd9FC4RRSc-5G_cn_yneVg8iE-UivmkiOYkvBDPoQRVFEvjs38GA8P5KvIzT1EV3lJOVoVhHERGb9_F-YUV41PnoIr7Dk-fZh7dgl7g3QDx66NHligKrlN0GzHGHMRCVWDrgRzkyWtIDiCgYq4uf0pBZrlr4BD_ch-Zvze7tJnFE3I-vovuRTgCoPqiq6UMajs7XhrfUocVlgqTStEDCMKFFJlw3pTMqEE9lr4mgSUt7M47t3eu-vPD0X-JdXWxx_6buIfxXvz_UqcmlwSnq1DMGWQXHGxOaDyHqs9X1LLb09Nj0w";
    const RS256: &str = "eyJhbGciOiJSUzI1NiIsImtpZCI6InIifQ.eyJzdWIiOiJtaXJhIn0.J-2GJ6I4XC91nesY3ZOfFylx2GPrAI4zG0QbB-YsR3CdkUB8OwiFKlMHqJD3NOzPlVYWHqavMF5HSOLr0YiWkqseOPBc2p7nm46XiTyref2LAn8QCmqULZQcpoz7vlpXAvauVfBQ5JR-uVwlKjGw9QCwNxSJbsYs3aJO0ZAsu9MfN7xu9BJwTTGUsINKCGzaUnn-jwvg1gsUQYw-EiTWaIvZn67f_MS6W_r9hEmC4bxFfitsNPpLviHWXOTGZLjtT7wUbHae9LpZBXLX5B4kJ90QXBi-cof0l5otQfST6cEDiFznXePzkxVPR8Nfc6Ma_HzuxWiBG8HTdECuETbMQQ";
    const PS256: &str = "eyJhbGciOiJQUzI1NiIsImtpZCI6InIifQ.eyJzdWIiOiJtaXJhIn0.W6zXpIBST9hVUqzFCJHOnVE7aApa5VQLBfuYqZD7qLeYKid7jID01XglFwzVbXE5-hmDrqcl1fl-I-Hg5_DScTf9e0Qy-ylNZ-FUmIgcbTAhGmGFXRoAu_FYFTrEaULZsoEq5gMs2q5DiYh6PHjw5TqPjSiLt7f0o5JaFgGNXlhAAmB27yoZVnarxZ3MD6ms2t78kx7w6W0NmvmKXdJEmILpAitbuSzR7DZehN7KPiAYNG13Pp3aAXttviWvTM12qdX3vsP9XSbAfqEf3G938VyV1F1qrXMjNEpaGWa8cMqv2VM1Cqiw6KoHrHMTIzYN3Z20WAXyTCep_IqswjVSDw";

    fn rsa(id: &str, algorithm: Option<&str>) -> Vec<Key> {
        let mut key = json!({"kty": "RSA", "kid": id, "use": "sig", "n": N, "e": "AQAB"});
        if let Some(algorithm) = algorithm {
            key["alg"] = algorithm.into();
        }
        vec![Key::parse(&key).unwrap()]
    }

    #[test]
    fn signatures_and_their_algorithm_are_checked() {
        for token in [RS256, PS256] {
            let claims = verify(token, &rsa("r", None)).unwrap();
            assert_eq!(claims["sub"], "mira");
        }
        let error = |token: &str, keys: &[Key]| verify(token, keys).unwrap_err();
        assert_eq!(error(RS256, &rsa("other", None)), Rejected::UnknownKey);
        assert_eq!(error(RS256, &[]), Rejected::UnknownKey);
        assert_eq!(error(RS256, &rsa("r", Some("PS256"))), Rejected::Invalid);
        // Another payload under the same signature.
        let forged = RS256.replace("eyJzdWIiOiJtaXJhIn0", "eyJzdWIiOiJ0aGVvIn0");
        assert_eq!(error(&forged, &rsa("r", None)), Rejected::Invalid);
        for header in [
            r#"{"alg":"none","kid":"r"}"#,
            r#"{"alg":"HS256","kid":"r"}"#,
            r#"{"alg":"RS256","kid":"r","crit":["x"]}"#,
            r#"{"kid":"r"}"#,
        ] {
            let rest = RS256.split_once('.').unwrap().1;
            let token = format!("{}.{rest}", URL_SAFE_NO_PAD.encode(header));
            assert_eq!(error(&token, &rsa("r", None)), Rejected::Invalid);
        }
        for broken in ["", ".", "..", "a.b", "a.b.c"] {
            assert_eq!(error(broken, &rsa("r", None)), Rejected::Invalid);
        }
    }

    #[test]
    fn keys_for_other_uses_are_left_out() {
        for key in [
            json!({"kty": "RSA", "use": "enc", "n": N, "e": "AQAB"}),
            json!({"kty": "oct", "k": "c2VjcmV0"}),
            json!({"kty": "EC", "crv": "P-256", "x": "AA", "y": "AA"}),
            json!({"kty": "EC", "crv": "secp256k1", "x": "AA", "y": "AA"}),
            json!("junk"),
        ] {
            assert!(Key::parse(&key).is_none(), "{key}");
        }
    }

    fn fits(issuer: &str, change: &[(&str, Value)]) -> bool {
        let mut claims = json!({
            "iss": "https://idp.example", "aud": "client", "sub": "mira", "nonce": "n",
            "iat": 1000, "exp": 1300,
        });
        for (name, value) in change {
            claims[name] = value.clone();
        }
        let expected = Expected {
            issuer,
            audience: "client",
            nonce: "n",
            now: 1000,
        };
        expected.fits(claims.as_object().unwrap())
    }

    #[test]
    fn every_claim_counts() {
        const OURS: &str = "https://idp.example";
        assert!(fits(OURS, &[]));
        assert!(!fits("https://idp.example/", &[]));
        for (name, bad) in [
            ("iss", json!("https://evil.example")),
            ("iss", Value::Null),
            ("aud", json!("other")),
            ("aud", json!(["other"])),
            ("aud", json!([])),
            ("aud", json!(["client", "other"])),
            ("azp", json!("other")),
            ("nonce", json!("m")),
            ("nonce", Value::Null),
            ("sub", json!("")),
            ("sub", json!(7)),
            ("sub", json!("x".repeat(256))),
            ("exp", json!(1000 - SKEW)),
            ("exp", Value::Null),
            ("iat", json!(1000 + SKEW + 1)),
            ("nbf", json!(1000 + SKEW + 1)),
        ] {
            assert!(!fits(OURS, &[(name, bad.clone())]), "{name} {bad}");
        }
        assert!(fits(OURS, &[("exp", json!(1000 - SKEW + 1))]));
        assert!(fits(OURS, &[("aud", json!(["client"]))]));
        let several = [
            ("aud", json!(["client", "other"])),
            ("azp", json!("client")),
        ];
        assert!(fits(OURS, &several));
    }

    #[test]
    fn microsoft_names_the_tenant_in_the_token() {
        const ANY: &str = "https://login.microsoftonline.com/{tenantid}/v2.0";
        let tenant = "9188040d-6c67-4c5b-b112-36a304b66dad";
        let issuer = ANY.replace("{tenantid}", tenant);
        let with = |tid: &str| [("iss", json!(issuer)), ("tid", json!(tid))];
        assert!(fits(ANY, &with(tenant)));
        assert!(!fits(ANY, &with("9188040d-6c67-4c5b-b112-36a304b66dae")));
        assert!(!fits(ANY, &with("../evil")));
        assert!(!fits(ANY, &[("iss", json!(ANY))]));
        assert!(fits(
            "https://accounts.google.com",
            &[("iss", json!("accounts.google.com"))]
        ));
        assert!(!fits(
            "https://idp.example",
            &[("iss", json!("accounts.google.com"))]
        ));
    }
}
