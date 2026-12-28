//! People who had pasted a GitHub token in 1.x.
use crate::{
    content::workspace,
    world::{World, real},
};
use aulora_api::{
    Query,
    connections::{Connection, Connections, Lost, Service, State},
};
use aulora_backend::query;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn a_pasted_token_becomes_a_connection_to_renew() {
    let Some(world) = World::new().await else {
        return;
    };
    let export = workspace();
    let created: serde_json::Value =
        serde_json::from_str(&export.line_of("kanbanGithub", "kg1")).unwrap();
    let created = created["_creationTime"].as_f64().unwrap() as i64;
    let digest = export.write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    let about = |kind: &str, id: &str| {
        let mut notes = report.of_kind(kind);
        let note = notes.find(|note| note.table == "kanbanGithub" && note.id == id);
        note.map(|note| note.message.clone()).unwrap_or_default()
    };
    assert_eq!(about("noted", "kg1"), "mira has to connect GitHub again");
    assert!(about("left", "kg2").contains("already"));
    assert!(about("left", "kg3").contains("gone"));
    assert_eq!(world.count("connections").await, 1);
    // Not even the sealed token came along.
    let leftover = "connections c WHERE to_jsonb(c)::text LIKE '%aulora-sse%'";
    assert_eq!(world.count(leftover).await, 0);

    assert!(world.verify(0).await.unwrap().verified);
    for (change, undo) in [
        (
            "UPDATE connections SET created_at = created_at + 1",
            "UPDATE connections SET created_at = created_at - 1",
        ),
        (
            "UPDATE connections SET lost = 'revoked'",
            "UPDATE connections SET lost = 'retired'",
        ),
    ] {
        world.sql(change).await;
        let report = world.verify(0).await.unwrap();
        assert!(!report.verified && report.of_kind("difference").count() == 1);
        world.sql(undo).await;
    }
    assert!(world.verify(0).await.unwrap().verified);

    // What she sees when she opens her connections.
    let server = world.serve().await.unwrap();
    let mira = server.caller("mira").await;
    let list = query(&server.state, &mira, Connections::NAME, json!({})).await;
    let list: Vec<Connection> = serde_json::from_value(list.unwrap()).unwrap();
    let github = list.iter().find(|one| one.service == Service::Github);
    let github = github.unwrap();
    assert_eq!(
        (github.state, github.lost),
        (State::Lost, Some(Lost::Retired))
    );
    assert_eq!(github.id.as_ref().unwrap().as_str(), "kg1");
    assert_eq!(github.connected_at, Some(created));
    world.close().await;
}
