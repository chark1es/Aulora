//! A workspace with owners, others who may do everything else, and a network
//! that a test controls.
use super::{
    Fixture,
    authority::{Authority, LICENSES, public_pem},
    call, server_with,
};
use aulora_api::{
    Command, Id, Query,
    access::{Permission, Permissions},
};
use aulora_backend::{Outbound, Result, execute, modules, query, run_next};
use serde_json::Value;
use sqlx::AssertSqlSafe;
use std::sync::Arc;

pub struct Office {
    pub server: Fixture,
    pub net: Arc<Authority>,
    http: reqwest::Client,
}

/// `mira` and `theo` own it. `boss` is an administrator, `lena` a member,
/// `robo` a bot, and `stranger` has an account and isn't a member.
pub async fn office(extra: &[(&str, &str)]) -> Option<Office> {
    let net = Arc::new(Authority::default());
    let (client, clock) = (Outbound::new(net.clone()), net.clone());
    let server = server_with(modules(), |settings| {
        for (name, value) in [
            ("RESEND_API_KEY", "synthetic"),
            ("AULORA_EMAIL_FROM", "Aulora <aulora@team.example>"),
            ("AULORA_LICENSE_SERVER_URL", LICENSES),
            ("AULORA_LICENSE_PUBLIC_KEY", public_pem().as_str()),
        ]
        .iter()
        .chain(extra)
        {
            settings.env = settings.env.with(name, value);
        }
        settings.outbound = client;
        clock.clock.set(settings.clock.clone()).unwrap();
    })
    .await?;
    let all = Permissions::of(&[Permission::Administrator]).bits();
    let sql = format!(
        "INSERT INTO users (id, created_at) SELECT unnest(ARRAY['mira', 'theo', 'boss', 'lena',
            'robo', 'stranger']), 1;
         INSERT INTO accounts (user_id, email, name, created_at)
            SELECT id, id || '@example.com', id, 1 FROM users WHERE id <> 'robo';
         UPDATE workspace SET id = 'w', claimed_at = 1;
         INSERT INTO roles (id, name, position, permissions) VALUES
            ('everyone', 'everyone', 0, 0), ('admins', 'admins', 1, {all});
         INSERT INTO members (user_id, owner, joined_at, bot_grants) VALUES
            ('mira', true, 1, NULL), ('theo', true, 1, NULL), ('boss', false, 1, NULL),
            ('lena', false, 1, NULL), ('robo', false, 1, 0);
         INSERT INTO member_roles VALUES ('boss', 'admins');"
    );
    let office = Office {
        server,
        net,
        http: reqwest::Client::new(),
    };
    office.sql(&sql).await;
    Some(office)
}

/// What came back over HTTP.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    /// Null if it isn't JSON.
    pub body: Value,
    pub text: String,
}

impl Answer {
    #[track_caller]
    pub fn ok(self) -> Value {
        assert_eq!(self.status, 200, "{self:?}");
        self.body
    }
    #[track_caller]
    pub fn refused(&self, code: &str) {
        assert_eq!(self.body["code"], code, "{self:?}");
    }
}

impl Office {
    pub async fn sql(&self, text: &str) {
        let done = sqlx::raw_sql(AssertSqlSafe(text))
            .execute(self.server.state.pool())
            .await;
        done.unwrap_or_else(|e| panic!("{text}: {e}"));
    }
    pub async fn number(&self, text: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(text))
            .fetch_one(self.server.state.pool())
            .await
            .unwrap()
    }
    /// Everything in a table, to look for what mustn't be there.
    pub async fn dump(&self, table: &str) -> String {
        let sql = format!("SELECT coalesce(string_agg(t::text, E'\\n'), '') FROM {table} t");
        sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(self.server.state.pool())
            .await
            .unwrap()
    }

    pub async fn run<C: Command>(&self, user: &str, command: &C) -> Result<C::Output> {
        let op = format!("op-{:x}", rand::random::<u64>());
        self.run_as(&op, user, command).await
    }
    /// With an operation ID of the test's choice.
    pub async fn run_as<C: Command>(&self, op: &str, user: &str, command: &C) -> Result<C::Output> {
        let (caller, _) = self.server.sign_in(user).await;
        let call = call(op, self.server.now(), command);
        let output = execute(&self.server.state, &caller, &call).await?;
        Ok(serde_json::from_value(output)?)
    }
    pub async fn ask<Q: Query>(&self, user: &str, question: &Q) -> Result<Q::Output> {
        let (caller, _) = self.server.sign_in(user).await;
        let args = serde_json::to_value(question)?;
        let answer = query(&self.server.state, &caller, Q::NAME, args).await?;
        Ok(serde_json::from_value(answer)?)
    }
    /// Without a token, nobody is signed in.
    pub async fn post(&self, path: &str, token: Option<&str>, body: Value) -> Answer {
        let url = format!("http://{}{path}", self.server.address);
        let mut request = self.http.post(url).body(body.to_string());
        request = request.header("content-type", "application/json");
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        Answer {
            status,
            body: serde_json::from_str(&text).unwrap_or(Value::Null),
            text,
        }
    }
    pub async fn token(&self, user: &str) -> String {
        self.server.sign_in(user).await.1
    }

    /// Runs every job that is due.
    pub async fn drain(&self) {
        while run_next(&self.server.state).await.unwrap() {}
    }
    /// The recipients and texts of all mail since the last time, sorted.
    pub fn letters(&self) -> Vec<(String, String)> {
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let mails = self.net.take("/emails");
        let mails = mails.iter().map(|mail| &mail.body);
        let mut letters: Vec<_> = mails.map(|m| (text(&m["to"]), text(&m["text"]))).collect();
        letters.sort();
        letters
    }
    /// How often an action is in the audit log.
    pub async fn audited(&self, action: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = $1")
            .bind(action)
            .fetch_one(self.server.state.pool())
            .await
            .unwrap()
    }
}

pub fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}
