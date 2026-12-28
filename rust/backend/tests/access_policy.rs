//! The 200 decisions that 1.x made on the Identity-100 fixture, asked again.
//! `rust/m0c/identity.ts` is where the roles and overrides come from, and
//! `rust/evidence/m0c` has the accounts and the answers.
mod support;

use aulora_api::{
    Code, Id, Query,
    access::{Explain, Explanation, GetJoining, Joining, Permission, Scope},
};
use aulora_backend::{Caller, Result, State, modules, query};
use serde_json::Value;
use sqlx::AssertSqlSafe;
use std::collections::HashMap;
use support::{Fixture, server};

const EVIDENCE: &str = include_str!("../../evidence/m0c/diagnostic/runs.json");
const ADMINISTRATOR: i64 = 1 << 22;
const VIEW: i64 = 1;
const SEND: i64 = 4096;

async fn sql(server: &Fixture, text: &str) {
    sqlx::raw_sql(AssertSqlSafe(text))
        .execute(server.state.pool())
        .await
        .unwrap();
}

async fn ask<Q: Query>(state: &State, caller: &Caller, question: &Q) -> Result<Q::Output> {
    let args = serde_json::to_value(question)?;
    let output = query(state, caller, Q::NAME, args).await?;
    Ok(serde_json::from_value(output)?)
}

fn user(number: u64) -> String {
    format!("user{number:03}")
}

/// `resources` in `identity.ts`, with the same arguments as `seed.py`.
async fn resources(server: &Fixture) {
    sql(
        server,
        &format!(
            "UPDATE workspace SET id = 'w', claimed_at = 1;
             INSERT INTO roles (id, name, position, permissions) VALUES
                ('everyone', 'everyone', 0, 1), ('moderator', 'moderator', 1, 4),
                ('administrator', 'administrator', 2, {ADMINISTRATOR});
             INSERT INTO categories VALUES ('category', 'Category', 0);
             INSERT INTO channels (id, kind, category_id, private, created_at) VALUES
                ('channel', 'text', 'category', false, 0), ('restricted', 'text', NULL, true, 0);
             INSERT INTO overrides VALUES
                ('category', NULL, 'moderator', NULL, {}, 0),
                ('category', NULL, NULL, 'user021', {ADMINISTRATOR}, 0),
                ('category', NULL, 'everyone', NULL, 0, {SEND}),
                (NULL, 'channel', NULL, 'user003', 0, {SEND}),
                (NULL, 'channel', NULL, 'user004', 0, {SEND}),
                (NULL, 'channel', NULL, 'user060', {SEND}, 0),
                (NULL, 'channel', NULL, 'user022', {ADMINISTRATOR}, 0),
                (NULL, 'channel', NULL, 'user043', 0, {VIEW}),
                (NULL, 'restricted', 'moderator', NULL, {ADMINISTRATOR}, {VIEW}),
                (NULL, 'restricted', NULL, 'user023', 0, {VIEW});",
            ADMINISTRATOR | SEND
        ),
    )
    .await;
    for number in 23..43 {
        let user = user(number);
        sql(
            server,
            &format!(
                "INSERT INTO overrides VALUES
                    ('category', NULL, NULL, '{user}', {SEND}, 0),
                    (NULL, 'channel', NULL, '{user}', 0, {SEND});"
            ),
        )
        .await;
    }
    for number in (3..24).filter(|n| *n != 20).chain([81]) {
        let user = user(number);
        sql(
            server,
            &format!("INSERT INTO channel_members VALUES ('restricted', '{user}', 0);"),
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn all_200_decisions_are_those_of_1x() {
    let Some(server) = server(modules()).await else {
        return;
    };
    let evidence: Value = serde_json::from_str(EVIDENCE).unwrap();
    let run = &evidence[0];
    let mut answers = run["answers"].as_array().unwrap().clone();
    assert_eq!(answers.len(), 200);
    answers.sort_by_key(|answer| answer["source"].as_i64());
    // The test clock starts elsewhere, so every time moves by the same amount.
    let shift = server.now() - answers[0]["source"].as_i64().unwrap();
    let mut callers = HashMap::new();
    for account in run["target"]["accounts"].as_array().unwrap() {
        let id = account["id"].as_str().unwrap();
        callers.insert(id.to_owned(), server.sign_in(id).await.0);
    }
    resources(&server).await;
    for account in run["target"]["accounts"].as_array().unwrap() {
        let id = account["id"].as_str().unwrap();
        if account["member"] == true {
            let owner = account["owner"] == true;
            sql(
                &server,
                &format!(
                    "INSERT INTO members (user_id, owner, joined_at) VALUES ('{id}', {owner}, 0);"
                ),
            )
            .await;
        }
        for role in account["roles"].as_array().unwrap() {
            let role = role.as_str().unwrap();
            if role != "@everyone" {
                sql(
                    &server,
                    &format!("INSERT INTO member_roles VALUES ('{id}', '{role}');"),
                )
                .await;
            }
        }
        for ban in account["bans"].as_array().unwrap() {
            sqlx::query(
                "INSERT INTO bans (user_id, reason, at, expires_at) VALUES ($1, $2, $3, $4)",
            )
            .bind(id)
            .bind(ban["reason"].as_str())
            .bind(ban["at"].as_i64().unwrap() + shift)
            .bind(ban["expiresAt"].as_i64().map(|at| at + shift))
            .execute(server.state.pool())
            .await
            .unwrap();
        }
    }
    // An administrator who is also in the private channel, so that they may
    // ask about everyone everywhere.
    let administrator = &callers["user003"];
    let state = &server.state;
    let mut matched = 0;
    for answer in &answers {
        server.advance(answer["source"].as_i64().unwrap() + shift - server.now());
        let case = &answer["case"];
        let group = case["group"].as_str().unwrap();
        let name = user(case["user"].as_u64().unwrap());
        let own = &callers[&name];
        let channel = match group {
            "override" => Some("channel"),
            "private" => Some("restricted"),
            // The first 20 files are in the public channel.
            "attachment" if case["resource"].as_u64().unwrap() < 20 => Some("channel"),
            "attachment" => Some("restricted"),
            _ => None,
        };
        let scope = match channel {
            Some(id) => Scope::Channel(Id::new(id).unwrap()),
            None => Scope::Workspace,
        };
        let question = Explain {
            user: Some(own.user.clone()),
            scope: scope.clone(),
        };
        let told: Explanation = ask(state, administrator, &question).await.unwrap();
        let allow = match group {
            "role" => told.permissions.has(Permission::ManageRoles),
            "override" => told.visible && told.permissions.has(Permission::SendMessages),
            // The key asks 1.x's `ViewChannel` check. Files and typing need it.
            // Listing and reading don't.
            "private" => told.visible && told.permissions.has(Permission::ViewChannel),
            "attachment" => {
                told.visible && told.permissions.has(Permission::ViewChannel) && !told.banned
            }
            "ban" => !told.banned,
            other => panic!("unknown group {other}"),
        };
        assert_eq!(answer["allow"], allow, "{case} {told:?}");
        matched += 1;

        // The account's own request agrees. A ban ends everything here, where
        // 1.x left that to each caller.
        let mine = ask(state, own, &Explain { user: None, scope }).await;
        let expected = told.member && told.visible && !told.banned;
        match mine {
            Ok(mine) => assert!(expected && mine == told, "{case}"),
            Err(e) => {
                assert!(!expected, "{case}");
                let hidden = if channel.is_some() {
                    Code::NotFound
                } else {
                    Code::Denied
                };
                assert_eq!(e.code(), hidden, "{case}");
            }
        }
        let joining: Joining = ask(state, own, &GetJoining {}).await.unwrap();
        assert_eq!(
            (joining.banned, joining.member),
            (told.banned, told.member && !told.banned)
        );
    }
    assert_eq!(matched, 200);
    server.close().await;
}
