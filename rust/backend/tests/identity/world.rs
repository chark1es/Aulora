//! A server with an owner, working mail and clients that talk to it over HTTP.
use crate::{
    net::{Letter, Net, form},
    support::{Fixture, ORIGIN, server_with},
};
use aulora_api::{Command, Id, Query, identity::*};
use aulora_backend::{Module, Outbound, Proxies, modules, run_next, start};
use ring::hmac;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

pub const TOKEN: &str = "synthetic-setup-token";
pub const OWNER: &str = "owner@example.com";
pub const PASSWORD: &str = "Synthetic-pass-1";
pub const MINUTE: i64 = 60_000;
pub const DAY: i64 = 24 * 60 * MINUTE;

pub struct World {
    pub server: Fixture,
    pub net: Arc<Net>,
    pub http: reqwest::Client,
    count: AtomicU64,
}

/// What came back over HTTP.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Value,
    pub cookie: Option<String>,
    pub location: Option<String>,
}

impl Answer {
    pub fn token(&self) -> String {
        assert_eq!(self.body["type"], "session", "{self:?}");
        self.body["token"].as_str().unwrap().to_owned()
    }
    pub fn text(&self, name: &str) -> String {
        self.body[name]
            .as_str()
            .unwrap_or_else(|| panic!("no {name} in {self:?}"))
            .to_owned()
    }
    #[track_caller]
    pub fn ok(self) -> Self {
        assert_eq!(self.status, 200, "{self:?}");
        self
    }
    #[track_caller]
    pub fn refused(&self, code: &str) {
        assert_eq!(self.body["code"], code, "{self:?}");
    }
}

/// The variables that most tests start with.
fn variables(extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let base = [
        ("SETUP_TOKEN", TOKEN),
        ("RESEND_API_KEY", "synthetic"),
        ("AULORA_EMAIL_FROM", "Aulora <aulora@team.example>"),
    ];
    base.iter()
        .chain(extra)
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

impl World {
    /// Nobody has claimed this server yet.
    pub async fn unclaimed(extra: &[(&str, &str)]) -> Option<Self> {
        Self::with(extra, vec![]).await
    }

    pub async fn with(extra: &[(&str, &str)], features: Vec<Module>) -> Option<Self> {
        let net = Arc::new(Net::default());
        let client = Outbound::new(net.clone());
        let mut all = modules();
        all.extend(features);
        let server = server_with(all, |settings| {
            for (name, value) in variables(extra) {
                settings.env = settings.env.with(&name, &value);
            }
            settings.outbound = client;
            // As behind the bundled proxy, for those who come from elsewhere.
            settings.proxies = Proxies::parse("127.0.0.1").unwrap();
        })
        .await?;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        Some(Self {
            server,
            net,
            http,
            count: AtomicU64::new(0),
        })
    }

    /// Ready for others, with the owner's token.
    pub async fn new(extra: &[(&str, &str)]) -> Option<(Self, String)> {
        let world = Self::unclaimed(extra).await?;
        let owner = world.claim(TOKEN).await.ok().token();
        world.test_mail(&owner).await.ok();
        world.take_letters();
        Some((world, owner))
    }

    /// The address of a second server on this database.
    pub async fn second(&self) -> String {
        let state = &self.server.state;
        let (router, _) = start(state.pool().clone(), state.settings().clone(), modules())
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
        address
    }

    pub async fn claim(&self, token: &str) -> Answer {
        let claim = json!({
            "token": token, "workspace": "Team", "email": OWNER, "password": PASSWORD,
            "name": "Owner",
        });
        self.post(path::CLAIM, claim).await
    }

    pub async fn test_mail(&self, token: &str) -> Answer {
        let to = json!({ "to": OWNER });
        self.post_as(path::MAIL_TEST, token, to).await
    }

    pub async fn send(&self, request: reqwest::RequestBuilder) -> Answer {
        let response = request.send().await.unwrap();
        let header = |name: &str| {
            let value = response.headers().get(name)?;
            Some(value.to_str().unwrap().to_owned())
        };
        let (cookie, location) = (header("set-cookie"), header("location"));
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        Answer {
            status,
            body: serde_json::from_str(&text).unwrap_or(Value::Null),
            cookie,
            location,
        }
    }

    pub fn request(&self, path: &str, body: &Value) -> reqwest::RequestBuilder {
        self.http
            .post(format!("http://{}{path}", self.server.address))
            .header("content-type", "application/json")
            .body(body.to_string())
    }
    pub async fn post(&self, path: &str, body: Value) -> Answer {
        self.send(self.request(path, &body)).await
    }
    pub async fn post_as(&self, path: &str, token: &str, body: Value) -> Answer {
        self.send(self.request(path, &body).bearer_auth(token))
            .await
    }
    /// As a page of ours would send it.
    pub async fn post_from_browser(&self, path: &str, body: Value) -> Answer {
        self.send(self.request(path, &body).header("origin", ORIGIN))
            .await
    }
    /// The same, with the cookie that the browser has.
    pub async fn post_with(&self, path: &str, cookie: &str, body: Value) -> Answer {
        let request = self.request(path, &body).header("origin", ORIGIN);
        self.send(request.header("cookie", cookie)).await
    }
    pub async fn get(&self, path: &str) -> Answer {
        let url = format!("http://{}{path}", self.server.address);
        self.send(self.http.get(url)).await
    }

    pub async fn command<C: Command>(&self, token: &str, command: &C) -> Answer {
        let op = format!("op-{}", self.count.fetch_add(1, Ordering::SeqCst));
        let call = crate::support::call(&op, self.server.now(), command);
        self.post_as(aulora_api::COMMAND, token, json!(call)).await
    }
    pub async fn query<Q: Query + Serialize>(&self, token: &str, query: &Q) -> Answer {
        let path = format!("{}/{}", aulora_api::QUERY, Q::NAME);
        self.post_as(&path, token, json!(query)).await
    }
    pub async fn me(&self, token: &str) -> Me {
        let answer = self.query(token, &GetMe {}).await.ok();
        serde_json::from_value(answer.body).unwrap()
    }
    /// Whether the session still works.
    pub async fn works(&self, token: &str) -> bool {
        self.query(token, &GetMe {}).await.status == 200
    }

    /// Stops `sign_in` where it has shown everything and has no session yet, starts `ending`
    /// beside it, and lets both go on once that waits as well.
    pub async fn while_held<A, B>(
        &self,
        email: &str,
        sign_in: impl Future<Output = A>,
        ending: impl Future<Output = B>,
    ) -> (A, B) {
        let mut hold = self.server.state.pool().begin().await.unwrap();
        // Every sign-in locks this row right before it starts a session.
        sqlx::query(
            "SELECT 1 FROM users WHERE id = (SELECT user_id FROM accounts WHERE email = $1)
             FOR UPDATE",
        )
        .bind(email)
        .fetch_one(&mut *hold)
        .await
        .unwrap();
        let ending = async {
            self.until_waiting(1).await;
            ending.await
        };
        let release = async {
            self.until_waiting(2).await;
            hold.commit().await.unwrap();
        };
        let (sign_in, ending, ()) = tokio::join!(sign_in, ending, release);
        (sign_in, ending)
    }

    /// Until so many statements wait for a lock.
    async fn until_waiting(&self, wanted: i64) {
        for _ in 0..3000 {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(self.server.state.pool())
            .await
            .unwrap();
            if waiting >= wanted {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{wanted} never waited");
    }

    /// Runs every job that is due.
    pub async fn drain(&self) {
        while run_next(&self.server.state).await.unwrap() {}
    }
    pub fn take_letters(&self) -> Vec<Letter> {
        std::mem::take(&mut *self.net.letters.lock().unwrap())
    }
    /// Sends what is queued and returns the only letter to this address.
    pub async fn letter(&self, to: &str) -> Letter {
        self.drain().await;
        let mut letters = self.take_letters();
        letters.retain(|letter| letter.to == to);
        assert_eq!(letters.len(), 1, "{letters:?}");
        letters.remove(0)
    }

    pub async fn register(&self, email: &str) -> Answer {
        let wire = json!({"email": email, "password": PASSWORD, "name": "Mira"});
        self.post(path::REGISTER, wire).await
    }
    pub async fn verify(&self, proof: &str, code: &str) -> Answer {
        self.post(path::VERIFY, json!({"proof": proof, "code": code}))
            .await
    }
    /// A new account with a password. Returns its token.
    pub async fn account(&self, email: &str) -> String {
        let proof = self.register(email).await.ok().text("proof");
        let code = self.letter(email).await.code().unwrap();
        self.verify(&proof, &code).await.ok().token()
    }
    pub async fn sign_in(&self, email: &str, password: &str) -> Answer {
        let wire = json!({
            "email": email, "password": password,
            "device": {"name": "Laptop", "platform": "linux"},
        });
        self.post(path::SIGN_IN, wire).await
    }
    pub async fn confirm(&self, token: &str, proof: Confirm) -> Answer {
        self.post_as(path::CONFIRM, token, json!(proof)).await
    }

    /// Turns the second factor on.
    pub async fn protect(&self, token: &str) -> Authenticator {
        let answer = self.post_as(path::FACTOR_ENROLL, token, json!({})).await;
        let mut app = Authenticator {
            secret: base32(&answer.ok().text("secret")),
            codes: vec![],
        };
        let code = json!({"code": app.code(self.server.now())});
        let answer = self.post_as(path::FACTOR_ENABLE, token, code).await.ok();
        app.codes = serde_json::from_value(answer.body["codes"].clone()).unwrap();
        // The code that enabled it can't be used again.
        self.server.advance(30_000);
        self.drain().await;
        self.take_letters();
        app
    }
    pub async fn answer(&self, challenge: &str, code: &str) -> Answer {
        self.post(path::FACTOR, json!({"challenge": challenge, "code": code}))
            .await
    }

    /// Who did what to whom, oldest first, with what the log says about it.
    pub async fn log(&self, action: &str) -> Vec<(Option<String>, Option<String>, Value)> {
        sqlx::query_as(
            "SELECT actor, target, metadata FROM audit_log WHERE action = $1 ORDER BY at, id",
        )
        .bind(action)
        .fetch_all(self.server.state.pool())
        .await
        .unwrap()
    }

    pub async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(self.server.state.pool())
            .await
            .unwrap()
    }
    pub async fn sql(&self, sql: &str) -> Result<u64, String> {
        sqlx::query(AssertSqlSafe(sql))
            .execute(self.server.state.pool())
            .await
            .map(|done| done.rows_affected())
            .map_err(|e| e.to_string())
    }
    pub async fn user(&self, token: &str) -> Id {
        self.me(token).await.user
    }
}

pub struct Authenticator {
    secret: Vec<u8>,
    pub codes: Vec<String>,
}

impl Authenticator {
    pub fn code(&self, now: i64) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &self.secret);
        let tag = hmac::sign(&key, &(now / 30_000).to_be_bytes());
        let at = usize::from(tag.as_ref()[19] & 15);
        let word: [u8; 4] = tag.as_ref()[at..at + 4].try_into().unwrap();
        format!(
            "{:06}",
            (u32::from_be_bytes(word) & 0x7fff_ffff) % 1_000_000
        )
    }
}

fn base32(text: &str) -> Vec<u8> {
    let (mut bits, mut held, mut bytes) = (0u32, 0, vec![]);
    for b in text.bytes() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'2'..=b'7' => b - b'2' + 26,
            _ => panic!("not Base32"),
        };
        bits = (bits << 5) | u32::from(value);
        held += 5;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    bytes
}

/// The part of a cookie that a browser sends back.
pub fn pair(cookie: &str) -> &str {
    cookie.split(';').next().unwrap()
}

/// What a client reads from the address that its browser ended at.
pub fn result(location: &str) -> std::collections::HashMap<String, String> {
    let (_, result) = location.split_once(['?', '#']).unwrap();
    form(result.as_bytes())
}
