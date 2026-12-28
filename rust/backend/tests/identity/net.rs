//! The network as the server sees it: a mail service and sign-in providers
//! that follow the rules, or break them in one way that a test chooses.
use aulora_backend::{HttpClient, Reply, Request, Sending, Unreachable};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as URL};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug)]
pub struct Letter {
    pub to: String,
    pub subject: String,
    pub text: String,
}

impl Letter {
    /// The paragraph that is a code.
    pub fn code(&self) -> Option<String> {
        self.text
            .split("\n\n")
            .find(|part| part.len() == 8 && part.bytes().all(|b| b.is_ascii_digit()))
            .map(str::to_owned)
    }
    pub fn token(&self) -> Option<String> {
        let (_, rest) = self.text.split_once("#token=")?;
        rest.split_whitespace().next().map(str::to_owned)
    }
}

#[derive(Default)]
pub struct Net {
    pub letters: Mutex<Vec<Letter>>,
    /// The mail service refuses everything.
    pub mail_down: Mutex<bool>,
    idps: Mutex<Vec<Arc<Idp>>>,
    pub github: Mutex<Vec<Value>>,
}

impl Net {
    pub fn add(&self, idp: Idp) -> Arc<Idp> {
        let idp = Arc::new(idp);
        self.idps.lock().unwrap().push(idp.clone());
        idp
    }

    fn answer(&self, request: Request) -> Result<Value, u16> {
        if request.url == "https://api.resend.com/emails" {
            if *self.mail_down.lock().unwrap() {
                return Err(500);
            }
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let text = |name: &str| body[name].as_str().unwrap().to_owned();
            self.letters.lock().unwrap().push(Letter {
                to: text("to"),
                subject: text("subject"),
                text: text("text"),
            });
            return Ok(json!({"id": "1"}));
        }
        if request.url.contains("github.com") {
            return self.github(&request);
        }
        let idps = self.idps.lock().unwrap().clone();
        let idp = idps.iter().find(|idp| request.url.starts_with(&idp.base));
        idp.ok_or(404u16)?.answer(&request)
    }

    /// One account whose addresses a test sets.
    fn github(&self, request: &Request) -> Result<Value, u16> {
        match request.url.as_str() {
            "https://github.com/login/oauth/access_token" => {
                let form = form(&request.body);
                if form["code"] == "github-code" && !form["code_verifier"].is_empty() {
                    Ok(json!({"access_token": "gh", "token_type": "bearer"}))
                } else {
                    Ok(json!({"error": "bad_verification_code"}))
                }
            }
            "https://api.github.com/user" => Ok(json!({"id": 7, "login": "mira", "name": null})),
            "https://api.github.com/user/emails" => {
                Ok(Value::Array(self.github.lock().unwrap().clone()))
            }
            _ => Err(404),
        }
    }
}

impl HttpClient for Net {
    fn send(&self, request: Request) -> Sending<'_> {
        let answer = self.answer(request);
        Box::pin(async move {
            let (status, body) = match answer {
                Ok(body) => (200, body),
                // The connection fails instead of answering.
                Err(0) => return Err(Unreachable),
                Err(status) => (status, Value::Null),
            };
            Ok(Reply {
                status,
                location: None,
                body: body.to_string().into_bytes(),
            })
        })
    }
}

pub fn form(body: &[u8]) -> HashMap<String, String> {
    url::form_urlencoded::parse(body).into_owned().collect()
}

pub fn encode(bytes: &[u8]) -> String {
    URL.encode(bytes)
}

struct Signer {
    id: String,
    pair: EcdsaKeyPair,
}

struct Grant {
    challenge: String,
    redirect: String,
    claims: Value,
}

/// How the provider breaks the rules.
#[derive(Default)]
pub struct Tricks {
    /// Replaces claims of the ID token. `null` removes one.
    pub claims: Value,
    /// Replaces fields of the discovery document.
    pub document: Value,
    /// Signs with a key that it doesn't publish.
    pub secret_key: bool,
    pub unsigned: bool,
    /// What the user info says, if there is any.
    pub user_info: Option<Value>,
    pub down: bool,
}

pub struct Idp {
    base: String,
    issuer: String,
    client: String,
    pub tricks: Mutex<Tricks>,
    keys: Mutex<Vec<Signer>>,
    grants: Mutex<HashMap<String, Grant>>,
}

fn signer(id: &str) -> Signer {
    let random = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &random)
        .unwrap();
    Signer {
        id: id.into(),
        pair,
    }
}

fn change(target: &mut Value, changes: &Value) {
    for (name, value) in changes.as_object().into_iter().flatten() {
        if value.is_null() {
            target.as_object_mut().unwrap().remove(name);
        } else {
            target[name] = value.clone();
        }
    }
}

impl Idp {
    pub fn new(base: &str, client: &str) -> Self {
        Self {
            base: base.into(),
            issuer: base.into(),
            client: client.into(),
            tricks: Mutex::default(),
            keys: Mutex::new(vec![signer("one")]),
            grants: Mutex::default(),
        }
    }

    /// Signs with a new key from now on, and publishes only that one.
    pub fn rotate(&self, id: &str) {
        *self.keys.lock().unwrap() = vec![signer(id)];
    }

    /// What happens on the provider's page: the person agrees, and the browser
    /// goes back with this code.
    pub fn agree(&self, page: &str, now: i64, person: Value) -> String {
        let page = url::Url::parse(page).unwrap();
        let query: HashMap<String, String> = page.query_pairs().into_owned().collect();
        assert!(
            page.as_str()
                .starts_with(&format!("{}/authorize", self.base))
        );
        assert_eq!(query["client_id"], self.client);
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["code_challenge_method"], "S256");
        let mut claims = json!({
            "iss": self.issuer, "aud": self.client, "nonce": query["nonce"],
            "iat": now / 1000, "exp": now / 1000 + 300,
        });
        change(&mut claims, &person);
        let code = format!("code-{:032x}", rand::random::<u128>());
        self.grants.lock().unwrap().insert(
            code.clone(),
            Grant {
                challenge: query["code_challenge"].clone(),
                redirect: query["redirect_uri"].clone(),
                claims,
            },
        );
        code
    }

    fn answer(&self, request: &Request) -> Result<Value, u16> {
        let tricks = self.tricks.lock().unwrap();
        if tricks.down {
            return Err(0);
        }
        let base = &self.base;
        match request.url.strip_prefix(base.as_str()).unwrap() {
            "/.well-known/openid-configuration" => {
                let mut document = json!({
                    "issuer": self.issuer,
                    "authorization_endpoint": format!("{base}/authorize"),
                    "token_endpoint": format!("{base}/token"),
                    "jwks_uri": format!("{base}/keys"),
                    "userinfo_endpoint": format!("{base}/me"),
                });
                change(&mut document, &tricks.document);
                Ok(document)
            }
            "/keys" => {
                let keys = self.keys.lock().unwrap();
                let keys: Vec<Value> = keys
                    .iter()
                    .map(|key| {
                        let point = key.pair.public_key().as_ref();
                        json!({
                            "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig",
                            "kid": key.id, "x": encode(&point[1..33]), "y": encode(&point[33..]),
                        })
                    })
                    .collect();
                Ok(json!({ "keys": keys }))
            }
            "/token" => self.token(&form(&request.body), &tricks),
            "/me" => {
                let bearer = request
                    .headers
                    .iter()
                    .any(|(name, value)| *name == "authorization" && value == "Bearer access");
                assert!(bearer, "user info without the token");
                tricks.user_info.clone().ok_or(404)
            }
            _ => Err(404),
        }
    }

    fn token(&self, form: &HashMap<String, String>, tricks: &Tricks) -> Result<Value, u16> {
        assert_eq!(form["client_id"], self.client);
        assert_eq!(form["client_secret"], "secret");
        // A code works once.
        let grant = self.grants.lock().unwrap().remove(&form["code"]);
        let grant = grant.ok_or(400u16)?;
        let verifier = Sha256::digest(form["code_verifier"].as_bytes());
        if encode(&verifier) != grant.challenge || form["redirect_uri"] != grant.redirect {
            return Err(400);
        }
        let mut claims = grant.claims;
        change(&mut claims, &tricks.claims);
        let keys = self.keys.lock().unwrap();
        let stranger = signer(&keys[0].id);
        let key = if tricks.secret_key {
            &stranger
        } else {
            &keys[0]
        };
        let header = if tricks.unsigned {
            json!({"alg": "none"})
        } else {
            json!({"alg": "ES256", "kid": key.id})
        };
        let message = format!(
            "{}.{}",
            encode(header.to_string().as_bytes()),
            encode(claims.to_string().as_bytes())
        );
        let signature = key.pair.sign(&SystemRandom::new(), message.as_bytes());
        let signature = if tricks.unsigned {
            String::new()
        } else {
            encode(signature.unwrap().as_ref())
        };
        Ok(json!({"id_token": format!("{message}.{signature}"), "access_token": "access"}))
    }
}
