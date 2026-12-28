//! Checks against values that the 1.x TypeScript produced. CI regenerates
//! `fixtures/v1.json` and compares it, so it can't drift from the old code.
use crate::{
    BoxFuture, ChunkOpener, Context, Error, FileHead, HttpClient, HttpRequest, HttpResponse,
    Keyring, LegacyFactor, ProviderKind, Providers, Remote, RootKey, Secret, Status,
    TransportFailed, VersionRecord, WholeVerifier,
    envelope::{decode_iv, seal_blob, seal_text},
    password,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

fn vectors() -> Value {
    serde_json::from_str(include_str!("../fixtures/v1.json")).unwrap()
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    let items = value[name].as_array().unwrap();
    assert!(!items.is_empty(), "{name}");
    items
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_else(|| panic!("{name}"))
}

fn bytes(value: &Value, name: &str) -> Vec<u8> {
    STANDARD.decode(text(value, name)).unwrap()
}

/// Answers with a fixed response and keeps the requests.
struct Canned {
    response: String,
    requests: Mutex<Vec<HttpRequest>>,
}

impl HttpClient for Canned {
    fn post(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportFailed>> {
        let url = request.url.clone();
        self.requests.lock().unwrap().push(request);
        Box::pin(async move {
            Ok(HttpResponse {
                url,
                status: 200,
                location: None,
                body: self.response.as_str().into(),
            })
        })
    }
}

fn canned(response: String) -> Arc<Canned> {
    Arc::new(Canned {
        response,
        requests: Mutex::default(),
    })
}

fn providers(env: &Value, client: Arc<Canned>) -> Providers {
    let lookup = |name: &str| env[name].as_str().map(str::to_owned);
    Providers::from_env(&lookup, &Remote::new(client, Duration::from_secs(5))).unwrap()
}

fn record(version: &str) -> VersionRecord {
    VersionRecord {
        version: version.into(),
        provider: ProviderKind::Local,
        kek_id: "aulora-kek".into(),
        status: Status::Active,
        check: None,
    }
}

async fn ring(all: &Value, vector: &Value) -> Keyring {
    let env = &all["envs"][text(vector, "env")];
    let version = env["AULORA_ENCRYPTION_KEY_VERSION"].as_str().unwrap_or("1");
    Keyring::load(&providers(env, canned(String::new())), &[record(version)]).await
}

fn context(vector: &Value) -> Context {
    let context = &vector["context"];
    let mut made = Context::new(text(context, "scope").to_owned());
    if let Some(record) = context["recordId"].as_str() {
        made = made.record(record);
    }
    if let Some(workspace) = context["workspaceId"].as_str() {
        made = made.workspace(workspace.to_owned());
    }
    made
}

/// Collects every mismatch, so that one bad vector doesn't hide the others.
#[derive(Default)]
struct Mismatches(Vec<String>);

impl Mismatches {
    fn same<T: PartialEq + std::fmt::Debug>(&mut self, name: &str, what: &str, got: T, want: T) {
        if got != want {
            self.0
                .push(format!("{name}: {what}: got {got:?}, want {want:?}"));
        }
    }

    fn rejected(&mut self, name: &str, what: &str, result: Result<impl Sized, Error>) {
        if !rejected(result) {
            self.0.push(format!("{name}: {what} was not rejected"));
        }
    }

    fn finish(self) {
        assert!(self.0.is_empty(), "{}", self.0.join("\n"));
    }
}

fn rejected(result: Result<impl Sized, Error>) -> bool {
    matches!(result, Err(Error::Unauthentic { .. }))
}

/// Contexts that differ from `context` in one authenticated field each.
fn neighbours(context: &Context) -> [Context; 3] {
    [
        Context {
            scope: format!("{}x", context.scope).into(),
            ..context.clone()
        },
        context.clone().record(format!("{}x", context.record)),
        context.clone().workspace("other"),
    ]
}

#[tokio::test]
async fn roots_match() {
    let all = vectors();
    for vector in list(&all, "roots") {
        let ring = ring(&all, vector).await;
        let env = &all["envs"][text(vector, "env")];
        let root = if let Some(key) = env["AULORA_ENCRYPTION_KEY"].as_str() {
            RootKey::from_encryption_key(crate::encoding::trim(key))
        } else {
            RootKey::from_instance_secret(text(env, "INSTANCE_SECRET"))
        };
        assert_eq!(hex::encode(root.unwrap().expose()), text(vector, "root"));
        assert_eq!(ring.readiness().len(), 1);
    }
}

#[tokio::test]
async fn text_opens_and_seals_to_the_same_bytes() {
    let all = vectors();
    let mut found = Mismatches::default();
    for vector in list(&all, "strings") {
        let name = text(vector, "name");
        let ring = ring(&all, vector).await;
        let context = context(vector);
        let sealed = text(vector, "sealed");
        let opened = Ok(text(vector, "opened").to_owned());
        found.same(name, "opens", ring.open_string(&context, sealed), opened);
        let parts: Vec<_> = sealed.split('.').collect();
        let iv = decode_iv(parts[2]).unwrap();
        let key = ring.key(parts[1]).unwrap();
        let again = seal_text(&key, &context, &iv, text(vector, "plaintext"));
        found.same(name, "seals", again, Ok(sealed.to_owned()));

        for other in neighbours(&context) {
            let what = format!("{other:?}");
            found.rejected(name, &what, ring.open_string(&other, sealed));
        }
        for index in [2, 3] {
            let mut data = crate::encoding::decode(parts[index]).unwrap();
            for position in [0, data.len() - 1] {
                data[position] ^= 1;
                let mut changed: Vec<String> = parts.iter().map(|p| (*p).to_owned()).collect();
                changed[index] = crate::encoding::encode_url(&data);
                let what = format!("part {index} changed at {position}");
                let result = ring.open_string(&context, &changed.join("."));
                found.rejected(name, &what, result);
                data[position] ^= 1;
            }
        }
        let unknown = format!("aulora-sse-v1.other.{}.{}", parts[2], parts[3]);
        let missing = Err(Error::UnknownVersion("other".into()));
        let result = ring.open_string(&context, &unknown);
        found.same(name, "unknown version", result, missing);
    }
    found.finish();
}

/// The version is authenticated too: the same local root under another number
/// must not open the value.
#[tokio::test]
async fn relabelled_versions_are_rejected() {
    let all = vectors();
    let env = &all["envs"]["key"];
    let records = ["1", "2"].map(|version| VersionRecord {
        status: Status::Retired,
        ..record(version)
    });
    let ring = Keyring::load(&providers(env, canned(String::new())), &records).await;
    let vector = &list(&all, "strings")[0];
    let sealed = text(vector, "sealed");
    assert!(ring.open_string(&context(vector), sealed).is_ok());
    let relabelled = sealed.replacen("v1.1.", "v1.2.", 1);
    assert_ne!(relabelled, sealed);
    assert!(rejected(ring.open_string(&context(vector), &relabelled)));
}

/// Reads a 1.x file with bounded memory, `step` bytes at a time.
fn stream(ring: &Keyring, context: &Context, sealed: &[u8], step: usize) -> Result<Vec<u8>, Error> {
    let (head, start) = FileHead::parse(sealed)?.unwrap();
    let mut plaintext = Vec::new();
    match head {
        FileHead::Whole(head) => {
            let mut verifier = WholeVerifier::new(ring, context, &head)?;
            for part in sealed[start..].chunks(step) {
                verifier.update(part)?;
            }
            let mut opener = verifier.finish()?;
            for part in sealed[start..].chunks(step) {
                opener.update(part, &mut plaintext)?;
            }
            opener.finish(&mut plaintext)?;
        }
        FileHead::Chunked(head) => {
            let mut opener = ChunkOpener::new(ring, context, head)?;
            opener.update(&sealed[start..], &mut plaintext)?;
            opener.finish(&mut plaintext)?;
        }
    }
    Ok(plaintext)
}

#[tokio::test]
async fn files_open_and_seal_to_the_same_bytes() {
    let all = vectors();
    let mut found = Mismatches::default();
    for vector in list(&all, "blobs") {
        let name = text(vector, "name");
        let ring = ring(&all, vector).await;
        let context = context(vector);
        let sealed = bytes(vector, "sealed");
        let plaintext = bytes(vector, "plaintext");
        let opened = ring.open_bytes(&context, &sealed);
        found.same(name, "opens", opened, Ok(plaintext.clone()));
        for step in [1, 7, sealed.len()] {
            let opened = stream(&ring, &context, &sealed, step);
            let what = format!("streams by {step}");
            found.same(name, &what, opened, Ok(plaintext.clone()));
        }
        let Some((FileHead::Whole(head), start)) = FileHead::parse(&sealed).unwrap() else {
            panic!("{name}");
        };
        let key = ring.key(&head.version).unwrap();
        let again = seal_blob(&key, &context, &head.iv, &plaintext);
        found.same(name, "seals", again, Ok(sealed.clone()));

        for other in neighbours(&context) {
            let what = format!("{other:?}");
            found.rejected(name, &what, ring.open_bytes(&other, &sealed));
            found.rejected(name, &what, stream(&ring, &other, &sealed, 7));
        }
        for position in [start, sealed.len() - 1] {
            let mut changed = sealed.clone();
            changed[position] ^= 1;
            let what = format!("changed at {position}");
            found.rejected(name, &what, ring.open_bytes(&context, &changed));
            found.rejected(name, &what, stream(&ring, &context, &changed, 7));
        }
    }
    found.finish();
}

#[test]
fn password_hashes_verify() {
    let all = vectors();
    for vector in list(&all, "passwords") {
        let (stored, candidate) = (text(vector, "hash"), text(vector, "password"));
        assert_eq!(password::verify(stored, candidate), Ok(true));
        assert_eq!(
            password::verify(stored, &format!("{candidate}x")),
            Ok(false)
        );
        assert!(password::needs_rehash(stored));
        let replacement = password::hash(candidate).unwrap();
        assert_eq!(password::verify(&replacement, candidate), Ok(true));
        assert!(!password::needs_rehash(&replacement));
    }
}

#[tokio::test]
async fn factors_convert() {
    let all = vectors();
    let factor = &all["factor"];
    let ring = ring(&all, &list(&all, "strings")[0]).await;
    let vector = &list(&all, "strings")[0];
    ring.open_string(&context(vector), text(vector, "sealed"))
        .unwrap();
    let legacy = LegacyFactor {
        secret: text(factor, "sealedSecret"),
        backup_codes: text(factor, "sealedCodes"),
    };
    // 1.x trimmed the variable, so the raw value must work too.
    let auth = Secret::from(format!(" {}\n", text(factor, "authSecret")));
    let sealed = ring.convert_factor(&auth, "account", legacy).unwrap();
    let secret = ring
        .open_totp_secret("account", &sealed.totp_secret)
        .unwrap();
    assert_eq!(secret.expose(), text(factor, "secret").as_bytes());
    let mut codes = ring
        .open_backup_codes("account", &sealed.backup_codes)
        .unwrap();
    let expected = list(factor, "codes");
    assert_eq!(codes.remaining(), expected.len());
    for code in expected {
        assert!(codes.redeem(code.as_str().unwrap()));
        assert!(!codes.redeem(code.as_str().unwrap()));
    }
    assert_eq!(codes.remaining(), 0);
}

#[tokio::test]
async fn providers_send_what_1x_sent() {
    let all = vectors();
    for vector in list(&all, "providers") {
        let mut env = vector["env"].clone();
        // 1.x left signing to its caller, so its environment has no credentials.
        let aws = env["AULORA_EKM_PROVIDER"] == "aws-kms";
        if aws {
            env["AWS_ACCESS_KEY_ID"] = "AKIDEXAMPLE".into();
            env["AWS_SECRET_ACCESS_KEY"] = "synthetic".into();
        }
        let client = canned(vector["response"].to_string());
        let key = providers(&env, client.clone()).unwrap("1").await.unwrap();
        let root = hex::decode(text(vector, "root")).unwrap();
        let expected =
            crate::key::VersionKey::new("1".into(), RootKey::from_manager(root).unwrap());
        assert!(key.same_root(&expected));

        let requests = client.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.url, text(&vector["request"], "url"));
        assert_eq!(
            request.body.expose(),
            text(&vector["request"], "body").as_bytes()
        );
        let mut headers = serde_json::Map::new();
        let mut added = Vec::new();
        for (name, value) in &request.headers {
            if aws && matches!(*name, "authorization" | "x-amz-date") {
                added.push(*name);
                continue;
            }
            let value = std::str::from_utf8(value.expose()).unwrap();
            headers.insert((*name).into(), value.into());
        }
        assert_eq!(Value::Object(headers), vector["request"]["headers"]);
        assert_eq!(added.len(), if aws { 2 } else { 0 });
    }
}
