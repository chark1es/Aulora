//! What features share beyond commands: addresses, settings and endings.
mod support;

use aulora_api::{Code, Command, Id};
use aulora_backend::{
    Address, Cleanup, Ctx, Error, Handle, HttpClient, Module, Outbound, Proxies, Reply, Request,
    Result, Sending, State, execute,
};
use axum::{Router, routing::get};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use support::{call, server, server_with};

fn echo() -> Module {
    Module::new().routes(Router::<State>::new().route(
        "/test/address",
        get(async |address: Address| address.as_str().to_owned()),
    ))
}

async fn address(server: &support::Fixture, forwarded: &str) -> String {
    reqwest::Client::new()
        .get(format!("http://{}/test/address", server.address))
        .header("x-forwarded-for", forwarded)
        .header("x-real-ip", "8.8.8.8")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forged_address_counts_only_from_a_listed_proxy() {
    let Some(direct) = server(vec![echo()]).await else {
        return;
    };
    assert_eq!(address(&direct, "9.9.9.9").await, "127.0.0.1");
    direct.close().await;
    let listed = |list: &str| Proxies::parse(list).unwrap();
    let other = server_with(vec![echo()], |s| s.proxies = listed("10.0.0.0/8")).await;
    let other = other.unwrap();
    assert_eq!(address(&other, "9.9.9.9").await, "127.0.0.1");
    other.close().await;
    let proxied = server_with(vec![echo()], |s| s.proxies = listed("127.0.0.1")).await;
    let proxied = proxied.unwrap();
    assert_eq!(address(&proxied, "1.1.1.1, 9.9.9.9").await, "9.9.9.9");
    proxied.close().await;
}

#[derive(Serialize, Deserialize)]
struct End {
    refuse: bool,
}
impl Command for End {
    const NAME: &'static str = "test.end";
    type Output = ();
}
impl Handle for End {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let caller = ctx.caller()?.clone();
        ctx.sessions_ended(&caller.user, &[]).await?;
        ctx.sessions_ended(&caller.user, std::slice::from_ref(&caller.session))
            .await?;
        ctx.account_ended(&caller.user).await?;
        if self.refuse {
            return Err(Error::confirm());
        }
        Ok(())
    }
}

struct Tokens;
impl Tokens {
    async fn note(ctx: &mut Ctx, what: String) -> Result<()> {
        sqlx::query("INSERT INTO endings VALUES ($1)")
            .bind(what)
            .execute(ctx.db())
            .await?;
        Ok(())
    }
}
impl Cleanup for Tokens {
    async fn sessions(ctx: &mut Ctx, user: &Id, sessions: &[Id]) -> Result<()> {
        Self::note(ctx, format!("{user} {}", sessions.len())).await
    }
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        Self::note(ctx, format!("{user} gone")).await
    }
    async fn access(ctx: &mut Ctx, user: Option<&Id>) -> Result<()> {
        let who = user.map_or("anyone", Id::as_str);
        Self::note(ctx, format!("{who} changed")).await?;
        if who == "theo" {
            return Err(Error::denied());
        }
        Ok(())
    }
}
/// Uses the defaults, which do nothing.
struct Nothing;
impl Cleanup for Nothing {}

#[tokio::test(flavor = "multi_thread")]
async fn endings_reach_every_feature_and_roll_back_together() {
    let feature = Module::new()
        .migration(90_001, "endings", "CREATE TABLE endings (what text)")
        .command::<End>()
        .cleanup::<Nothing>()
        .cleanup::<Tokens>();
    let Some(server) = server(vec![feature]).await else {
        return;
    };
    let (mira, _) = server.sign_in("mira").await;
    let endings = async || -> Vec<String> {
        sqlx::query_scalar("SELECT what FROM endings ORDER BY what")
            .fetch_all(server.state.pool())
            .await
            .unwrap()
    };
    let refused = call("a", server.now(), &End { refuse: true });
    let error = execute(&server.state, &mira, &refused).await.unwrap_err();
    assert_eq!(error.code(), Code::ConfirmRequired);
    assert!(endings().await.is_empty());
    let done = call("b", server.now(), &End { refuse: false });
    execute(&server.state, &mira, &done).await.unwrap();
    assert_eq!(endings().await, ["mira 1", "mira gone"]);
    server.close().await;
}

/// Changes the access of these people. An empty name stands for everyone.
#[derive(Serialize, Deserialize)]
struct Change {
    users: Vec<String>,
}
impl Command for Change {
    const NAME: &'static str = "test.change";
    type Output = ();
}
impl Handle for Change {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        for user in self.users {
            ctx.access_changed(Id::new(user).as_ref());
        }
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_access_reaches_every_feature_before_it_commits() {
    let feature = Module::new()
        .migration(90_001, "endings", "CREATE TABLE endings (what text)")
        .command::<Change>()
        .cleanup::<Nothing>()
        .cleanup::<Tokens>();
    let Some(server) = server(vec![feature]).await else {
        return;
    };
    let (mira, _) = server.sign_in("mira").await;
    let changed = async |op: &str, users: &[&str]| -> Result<Vec<String>> {
        let users = users.iter().map(|user| user.to_string()).collect();
        let change = call(op, server.now(), &Change { users });
        execute(&server.state, &mira, &change).await?;
        let told = sqlx::query_scalar("DELETE FROM endings RETURNING what");
        Ok(told.fetch_all(server.state.pool()).await?)
    };
    assert!(changed("a", &[]).await.unwrap().is_empty());
    // Each person once, and everyone includes them.
    let told = changed("b", &["sam", "sam"]).await.unwrap();
    assert_eq!(told, ["sam changed"]);
    let told = changed("c", &["sam", ""]).await.unwrap();
    assert_eq!(told, ["anyone changed"]);
    // A feature that can't follow stops the change, with everything it wrote.
    let refused = changed("d", &["theo"]).await.unwrap_err();
    assert_eq!(refused.code(), Code::Denied);
    assert!(changed("e", &[]).await.unwrap().is_empty());
    server.close().await;
}

struct Fake;
impl HttpClient for Fake {
    fn send(&self, request: Request) -> Sending<'_> {
        Box::pin(async move {
            if request.url.ends_with("/slow") {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            Ok(Reply {
                status: 200,
                location: None,
                body: vec![b'x'; 100],
            })
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn features_see_the_settings_and_client_of_their_server() {
    let changed = server_with(vec![], |settings| {
        settings.env = settings.env.with("TEST_SETTING", "on");
        settings.outbound = Outbound::new(Arc::new(Fake));
    });
    let Some(server) = changed.await else {
        return;
    };
    assert_eq!(server.state.env().get("TEST_SETTING"), Some("on"));
    let outbound = server.state.outbound();
    let reply = outbound.send(Request::get("https://a.example/")).await;
    assert!(reply.is_ok_and(|reply| reply.ok()));
    let mut small = Request::get("https://a.example/");
    small.max_reply = 99;
    assert!(outbound.send(small).await.is_err());
    let mut slow = Request::get("https://a.example/slow");
    slow.timeout = Duration::from_millis(50);
    assert!(outbound.send(slow).await.is_err());
    server.close().await;
}

/// An orchestrator restarts a server that isn't ready, and that would only make it worse.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_a_free_connection_is_busy_and_not_broken() {
    let Some(server) = server(vec![]).await else {
        return;
    };
    let ready = async || {
        let url = format!("http://{}/health/ready", server.address);
        let answer = reqwest::get(url).await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    };
    assert_eq!(ready().await, (200, "ready".into()));
    // One of the twelve always listens for what other servers do. All others come back, also
    // after a check of the health.
    for _ in 0..2 {
        let mut all = Vec::new();
        while all.len() < 11 {
            all.push(server.state.pool().acquire().await.unwrap());
        }
        assert!(server.state.pool().try_acquire().is_none());
        assert_eq!(ready().await, (200, "busy".into()));
        drop(all);
        assert_eq!(ready().await, (200, "ready".into()));
    }
    server.close().await;
}
