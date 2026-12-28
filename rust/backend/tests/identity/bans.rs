//! Somebody who is banned and deletes their account.
use crate::{
    provider::{IDP, mira, with_idp},
    world::{DAY, World},
};
use aulora_api::{
    access::{Ban, BanUser, Bans, Page, Unban},
    identity::{DeleteAccount, Unlink},
    people::{PeopleById, Person},
};
use serde_json::json;

const MIRA: &str = "mira@example.com";
const THEO: &str = "theo@example.com";

/// What everybody hears who is banned, and not a word more.
const BANNED: &str = "You're banned from this workspace.";

async fn bans(world: &World, owner: &str) -> Vec<Ban> {
    let answer = world.query(owner, &Bans { before: None }).await.ok();
    let page: Page<Ban> = serde_json::from_value(answer.body).unwrap();
    page.items
}

/// Registers up to the mailed code, which looks the same for everybody.
async fn register(world: &World, email: &str) -> crate::world::Answer {
    let proof = world.register(email).await.ok().text("proof");
    let to = email.trim().to_lowercase();
    let code = world.letter(&to).await.code().unwrap();
    world.verify(&proof, &code).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ban_outlives_the_account() {
    let Some((world, owner, idp)) = with_idp(&[]).await else {
        return;
    };
    let session = world.account(MIRA).await;
    world.provider_sign_in("oidc", &idp, mira()).await.ok();
    world.letter(MIRA).await;
    let user = world.user(&session).await;
    let ban = BanUser {
        user: user.clone(),
        reason: Some("spam".into()),
        duration_ms: Some(DAY),
    };
    world.command(&owner, &ban).await.ok();
    assert!(!bans(&world, &owner).await[0].deleted);
    assert_eq!(world.count("ban_marks").await, 0);
    world.command(&session, &DeleteAccount {}).await.ok();
    assert_eq!(world.count("ban_marks").await, 2);

    // Not with the address, also written in another way, and not before it is proven.
    let refused = register(&world, " Mira@Example.com").await;
    refused.refused("denied");
    assert_eq!(refused.body["message"], BANNED);
    let sign_in = |sub: &str, email: &str| {
        let person = json!({"sub": sub, "email": email, "email_verified": true});
        world.provider_sign_in("oidc", &idp, person)
    };
    // Not with the address and another provider account, nor the other way round.
    for (sub, email) in [("m-1", MIRA), ("m-2", MIRA), ("m-1", "new@example.com")] {
        let refused = sign_in(sub, email).await;
        refused.refused("denied");
        assert_eq!(refused.body["message"], BANNED);
    }
    assert_eq!(world.count("accounts").await, 1);
    // Nor through the account of somebody else.
    let theo = world.account(THEO).await;
    let person = json!({"sub": "m-1", "email": THEO, "email_verified": true});
    let refused = world.connect(&theo, &idp, person.clone()).await;
    refused.refused("denied");
    let refused = world.provider_sign_in("oidc", &idp, person).await;
    refused.refused("denied");
    assert!(world.me(&theo).await.providers.is_empty());
    // It is only about them.
    sign_in("k-1", "kim@example.com").await.ok();

    // Owners see it, without a name or an address.
    let list = bans(&world, &owner).await;
    assert_eq!(list.len(), 1);
    assert!(list[0].deleted && list[0].user == user);
    let who = PeopleById {
        users: vec![user.clone()],
    };
    let who = world.query(&owner, &who).await.ok();
    let who: Vec<Person> = serde_json::from_value(who.body).unwrap();
    assert!(who.iter().all(|person| person.name.is_none()));

    // It ends with the ban, and then nothing is left of them.
    world.server.advance(DAY);
    world.drain().await;
    world.take_letters();
    assert_eq!(world.count("ban_marks").await, 0);
    let back = register(&world, MIRA).await.ok().token();
    assert_ne!(world.user(&back).await, user);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lifted_ban_keeps_nothing() {
    let Some((world, owner, idp)) = with_idp(&[]).await else {
        return;
    };
    let session = world.account(MIRA).await;
    world.connect(&session, &idp, mira()).await.ok();
    world.letter(MIRA).await;
    let user = world.user(&session).await;
    let ban = BanUser {
        user: user.clone(),
        reason: None,
        duration_ms: None,
    };
    world.command(&owner, &ban).await.ok();
    // Taking the provider out first is no way around it. It can come back to this account.
    let unlink = Unlink {
        provider: "oidc".into(),
    };
    world.command(&session, &unlink).await.ok();
    assert_eq!(world.count("ban_marks").await, 1);
    world.connect(&session, &idp, mira()).await.ok();
    world.letter(MIRA).await;
    world.command(&session, &unlink).await.ok();
    world.command(&session, &DeleteAccount {}).await.ok();
    let person = json!({"sub": "m-1", "email": "new@example.com", "email_verified": true});
    let refused = world.provider_sign_in("oidc", &idp, person.clone()).await;
    refused.refused("denied");

    // A longer ban goes on with what is known.
    world.command(&owner, &ban).await.ok();
    register(&world, MIRA).await.refused("denied");
    let unban = Unban { user };
    world.command(&owner, &unban).await.ok();
    assert_eq!(world.count("ban_marks").await, 0);
    assert!(bans(&world, &owner).await.is_empty());
    let back = register(&world, MIRA).await.ok().token();
    world.provider_sign_in("oidc", &idp, person).await.ok();

    // Whoever isn't banned leaves nothing behind.
    world
        .connect(&back, &idp, json!({"sub": "m-3", "email": MIRA}))
        .await
        .ok();
    world.command(&back, &DeleteAccount {}).await.ok();
    assert_eq!(world.count("ban_marks").await, 0);
    world.server.close().await;
}

/// An address that nobody had proven belongs to whoever proves it. The ways in from before
/// go, and those of a banned account stay with its ban.
#[tokio::test(flavor = "multi_thread")]
async fn a_claimed_account_keeps_its_ban_on_what_went() {
    let Some((world, owner, idp)) = with_idp(&[]).await else {
        return;
    };
    world.imported().await;
    world.link_by_hand(IDP, "m-1", "oidc").await;
    let find = "SELECT user_id FROM accounts WHERE email = 'mira@example.com'";
    let user: String = sqlx::query_scalar(find)
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    let ban = BanUser {
        user: aulora_api::Id::new(user).unwrap(),
        reason: None,
        duration_ms: None,
    };
    world.command(&owner, &ban).await.ok();
    let person = json!({"sub": "m-2", "email": MIRA, "email_verified": true});
    let claimed = world.provider_sign_in("oidc", &idp, person).await.ok();
    assert_eq!(claimed.body["removed"]["providers"], json!(["oidc"]));
    let moved = json!({"sub": "m-1", "email": "new@example.com", "email_verified": true});
    let refused = world.provider_sign_in("oidc", &idp, moved).await;
    refused.refused("denied");
    world.server.close().await;
}
