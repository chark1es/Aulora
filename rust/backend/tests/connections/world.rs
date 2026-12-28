//! A workspace with people who connect their accounts, over HTTP.
#![allow(dead_code)]
use super::{
    net::Net,
    support::{self, Fixture, ORIGIN, server_with},
};
use aulora_api::{
    Command, Id, Query,
    access::{Addon, SetAddon},
    connections::{Access, Connection, Connections, Disconnect, Service, path},
    github::Fetch,
};
use aulora_backend::{Caller, Outbound, modules, run_next};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::AssertSqlSafe;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub const MINUTE: i64 = 60_000;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;
pub const VERIFIER: &str = "a-verifier-that-only-this-client-knows";
pub const TX: &str = "transaction-0000000001";
pub const HOOK: &str = "synthetic-hook-key";

pub const SETTINGS: [(&str, &str); 8] = [
    ("GITHUB_APP_CLIENT_ID", "github-client"),
    ("GITHUB_APP_CLIENT_SECRET", "synthetic"),
    ("GITHUB_APP_WEBHOOK_SECRET", HOOK),
    ("GITHUB_APP_SLUG", "team-app"),
    ("GOOGLE_CALENDAR_CLIENT_ID", "calendar-client"),
    ("GOOGLE_CALENDAR_CLIENT_SECRET", "synthetic"),
    ("GOOGLE_DRIVE_CLIENT_ID", "drive-client"),
    ("GOOGLE_DRIVE_CLIENT_SECRET", "synthetic"),
];

pub struct World {
    pub server: Fixture,
    pub net: Arc<Net>,
    pub http: reqwest::Client,
    count: AtomicU64,
}

/// Someone with a session.
pub struct Person {
    pub id: Id,
    pub token: String,
    pub caller: Caller,
}

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Value,
    /// What isn't JSON.
    pub text: String,
    pub cookie: Option<String>,
    pub location: Option<String>,
}

impl Answer {
    #[track_caller]
    pub fn ok(self) -> Self {
        assert_eq!(self.status, 200, "{self:?}");
        self
    }
    #[track_caller]
    pub fn refused(&self, code: &str) {
        assert_eq!(self.body["code"], code, "{self:?}");
    }
    #[track_caller]
    pub fn read<T: serde::de::DeserializeOwned>(self) -> T {
        serde_json::from_value(self.ok().body).unwrap()
    }
}

/// A browser at the service's page.
pub struct Visit {
    pub page: String,
    pub cookie: String,
    pub state: String,
}

pub fn parts(url: &str) -> std::collections::HashMap<String, String> {
    let (_, query) = url.split_once(['?', '#']).unwrap();
    url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect()
}

fn challenge() -> String {
    let digest = Sha256::digest(VERIFIER.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn callback(service: Service) -> &'static str {
    match service {
        Service::Github => "/oauth/github",
        Service::GoogleCalendar => "/oauth/google/calendar",
        Service::GoogleDrive => "/oauth/google/picker",
    }
}

impl World {
    pub async fn new() -> Option<Self> {
        Self::with(&SETTINGS).await
    }

    pub async fn with(settings: &[(&str, &str)]) -> Option<Self> {
        let net = Arc::new(Net::default());
        net.set_now(support::NOW);
        let client = Outbound::new(net.clone());
        let server = server_with(modules(), |change| {
            for (name, value) in settings {
                change.env = change.env.with(name, value);
            }
            change.outbound = client;
        })
        .await?;
        for sql in [
            r#"UPDATE workspace SET id = 'team', claimed_at = 1,
                settings = '{"addons": ["github", "calendar", "drive"]}'"#,
            "INSERT INTO roles (id, name, position, permissions)
             VALUES ('everyone', 'everyone', 0, 1) ON CONFLICT DO NOTHING",
        ] {
            sqlx::query(sql).execute(server.state.pool()).await.unwrap();
        }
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

    pub fn advance(&self, ms: i64) {
        self.server.advance(ms);
        self.net.set_now(self.server.now());
    }

    pub async fn sql(&self, sql: &str) -> u64 {
        let done = sqlx::query(AssertSqlSafe(sql))
            .execute(self.server.state.pool())
            .await;
        done.unwrap().rows_affected()
    }
    pub async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(self.server.state.pool())
            .await
            .unwrap()
    }

    /// Another session of someone who may be new here.
    pub async fn session(&self, name: &str) -> Person {
        let (caller, token) = self.server.sign_in(name).await;
        Person {
            id: Id::new(name).unwrap(),
            token,
            caller,
        }
    }
    pub async fn member(&self, name: &str) -> Person {
        let person = self.session(name).await;
        let sql = format!(
            "INSERT INTO members (user_id, owner, joined_at) VALUES ('{name}', false, 1)
             ON CONFLICT DO NOTHING"
        );
        self.sql(&sql).await;
        person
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
            text,
            cookie,
            location,
        }
    }
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.address)
    }
    pub async fn post(&self, person: &Person, path: &str, body: Value) -> Answer {
        let request = self
            .http
            .post(self.url(path))
            .header("content-type", "application/json")
            .bearer_auth(&person.token)
            .body(body.to_string());
        self.send(request).await
    }
    pub async fn command<C: Command>(&self, person: &Person, command: &C) -> Answer {
        let op = format!("op-{}", self.count.fetch_add(1, Ordering::SeqCst));
        let call = support::call(&op, self.server.now(), command);
        self.post(person, aulora_api::COMMAND, json!(call)).await
    }
    pub async fn query<Q: Query>(&self, person: &Person, query: &Q) -> Answer {
        let path = format!("{}/{}", aulora_api::QUERY, Q::NAME);
        self.post(person, &path, json!(query)).await
    }
    pub async fn fetch<F: Fetch>(&self, person: &Person, fetch: &F) -> Answer {
        self.post(person, F::PATH, json!(fetch)).await
    }

    /// Turns a part of the product on or off, as someone who manages the workspace.
    pub async fn switch(&self, person: &Person, addon: Addon, enabled: bool) {
        let owner = format!(
            "UPDATE members SET owner = true WHERE user_id = '{}'",
            person.id
        );
        self.sql(&owner).await;
        self.command(person, &SetAddon { addon, enabled })
            .await
            .ok();
    }

    /// Runs every job that is due.
    pub async fn drain(&self) {
        while run_next(&self.server.state).await.unwrap() {}
    }

    pub async fn start(&self, person: &Person, service: Service, access: Access) -> Answer {
        let start = json!({
            "service": service, "access": access, "returnTo": "app", "tx": TX,
            "challenge": challenge(),
        });
        self.post(person, path::START, start).await
    }
    /// Opens the address in the system browser.
    pub async fn go(&self, started: &str) -> Answer {
        let path = started.strip_prefix(ORIGIN).unwrap();
        self.send(self.http.get(self.url(path))).await
    }
    pub async fn visit(&self, person: &Person, service: Service, access: Access) -> Visit {
        let started = self.start(person, service, access).await.ok();
        let answer = self.go(started.body["url"].as_str().unwrap()).await;
        assert_eq!(answer.status, 303, "{answer:?}");
        let page = answer.location.unwrap();
        let cookie = answer.cookie.unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
        Visit {
            state: parts(&page)["state"].clone(),
            page,
            cookie: cookie.split(';').next().unwrap().to_owned(),
        }
    }
    /// The service sends the browser back. Returns where it ends.
    pub async fn come_back(
        &self,
        service: Service,
        cookie: Option<&str>,
        query: &str,
    ) -> std::collections::HashMap<String, String> {
        let url = self.url(&format!("{}?{query}", callback(service)));
        let mut request = self.http.get(url);
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let answer = self.send(request).await;
        assert_eq!(answer.status, 303, "{answer:?}");
        parts(&answer.location.unwrap())
    }
    pub async fn returns(
        &self,
        service: Service,
        visit: &Visit,
        more: &str,
    ) -> std::collections::HashMap<String, String> {
        let query = format!("state={}&{more}", visit.state);
        self.come_back(service, Some(&visit.cookie), &query).await
    }
    pub async fn collect(&self, person: &Person, code: &str, verifier: &str) -> Answer {
        let collect = json!({"code": code, "verifier": verifier});
        self.post(person, path::COLLECT, collect).await
    }

    /// The person agrees at the service. `account` is GitHub's or Google's ID.
    pub fn agree(&self, service: Service, visit: &Visit, account: &str) -> String {
        match service {
            Service::Github => {
                let mut octo = self.net.octo.lock().unwrap();
                octo.agree(&visit.page, account.parse().unwrap())
            }
            _ => {
                let mut google = self.net.google.lock().unwrap();
                google.agree(&visit.page, account, &[])
            }
        }
    }

    /// The whole way up to what the client shows before it activates.
    pub async fn pending(
        &self,
        person: &Person,
        service: Service,
        access: Access,
        account: &str,
    ) -> Value {
        let visit = self.visit(person, service, access).await;
        let code = self.agree(service, &visit, account);
        let more = match service {
            Service::GoogleDrive => format!("code={code}&picked_file_ids=file-A,file-B"),
            _ => format!("code={code}"),
        };
        let back = self.returns(service, &visit, &more).await;
        let code = back.get("code").unwrap_or_else(|| panic!("{back:?}"));
        self.collect(person, code, VERIFIER).await.ok().body
    }
    pub async fn activate(&self, person: &Person, pending: &Value) -> Answer {
        let pending = serde_json::from_value(pending["id"].clone()).unwrap();
        let command = aulora_api::connections::Activate { pending };
        self.command(person, &command).await
    }
    pub async fn connect(&self, person: &Person, service: Service, access: Access, account: &str) {
        let pending = self.pending(person, service, access, account).await;
        self.activate(person, &pending).await.ok();
    }
    pub async fn disconnect(&self, person: &Person, service: Service) {
        let command = Disconnect {
            service,
            reviewed: vec![],
        };
        self.command(person, &command).await.ok();
    }
    pub async fn connection(&self, person: &Person, service: Service) -> Connection {
        let list: Vec<Connection> = self.query(person, &Connections {}).await.read();
        list.into_iter()
            .find(|connection| connection.service == service)
            .unwrap()
    }
}
