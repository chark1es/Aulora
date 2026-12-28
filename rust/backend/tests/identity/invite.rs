//! What whoever invites sees of the mail.
use crate::{
    support::Socket,
    world::{Answer, MINUTE, World},
};
use aulora_api::{
    Id, Server,
    access::{
        CreateInvite, DeleteInvite, Expiry, Invite, InviteChange, InviteKind, InviteMail, Invites,
        Page, RevokeInvite,
    },
};
use serde_json::Value;

const MIRA: &str = "mira@example.com";
const LATER: &str = "The mail relay can't take mail right now.";

fn invite(to: &str, digit: char) -> CreateInvite {
    CreateInvite {
        kind: InviteKind::Email,
        code: digit.to_string().repeat(48),
        max_uses: None,
        expires: Expiry::Week,
        email: Some(to.into()),
        note: None,
    }
}

fn id(answer: Answer) -> Id {
    serde_json::from_value(answer.ok().body).unwrap()
}

async fn follow(world: &World, token: &str) -> Socket {
    let mut socket = world.server.connect(token).await;
    socket.subscribe("workspace", None).await;
    while !matches!(socket.next().await, Some(Server::Ready { .. })) {}
    socket
}

/// What the next word of an invite brings to this reader.
async fn next(socket: &mut Socket) -> Option<Value> {
    loop {
        match socket.next().await.expect("the socket closed") {
            Server::Event { kind, data, .. } if kind == "invite" => return data,
            _ => {}
        }
    }
}

async fn change(socket: &mut Socket) -> InviteChange {
    serde_json::from_value(next(socket).await.unwrap()).unwrap()
}

async fn mail(socket: &mut Socket) -> InviteMail {
    change(socket).await.invite.unwrap().mail.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_follows_the_mail_of_an_invite() {
    let Some((world, owner)) = World::new(&[]).await else {
        return;
    };
    // Mira belongs to the workspace and may not see invites.
    let mira = world.account(MIRA).await;
    let user = world.user(&mira).await;
    for sql in [
        "UPDATE roles SET permissions = 1 WHERE id = 'everyone'".to_owned(),
        format!(
            "INSERT INTO members (user_id, owner, joined_at) VALUES ('{user}', false, 1)
             ON CONFLICT DO NOTHING"
        ),
    ] {
        world.sql(&sql).await.unwrap();
    }
    let (mut open, mut hers) = (follow(&world, &owner).await, follow(&world, &mira).await);
    let list = async || -> Vec<Invite> {
        let answer = world.query(&owner, &Invites { before: None }).await.ok();
        let page: Page<Invite> = serde_json::from_value(answer.body).unwrap();
        page.items
    };

    *world.net.mail_down.lock().unwrap() = true;
    let first = world.command(&owner, &invite("sam@example.com", 'a')).await;
    let first = id(first);
    let waiting = |reason: Option<&str>| InviteMail::Waiting {
        reason: reason.map(str::to_owned),
    };
    assert_eq!(mail(&mut open).await, waiting(None));
    assert_eq!(next(&mut hers).await, None);
    let refused = world.query(&mira, &Invites { before: None }).await;
    refused.refused("denied");
    // A try fails. The next one works.
    world.drain().await;
    assert_eq!(mail(&mut open).await, waiting(Some(LATER)));
    *world.net.mail_down.lock().unwrap() = false;
    world.server.advance(MINUTE);
    let letter = world.letter("sam@example.com").await;
    assert!(letter.text.contains(&"a".repeat(48)));
    assert_eq!(mail(&mut open).await, InviteMail::Sent);
    assert_eq!(list().await[0].mail, Some(InviteMail::Sent));

    // The relay never takes this one, and in the end nobody tries again.
    *world.net.mail_down.lock().unwrap() = true;
    let second = world.command(&owner, &invite("kim@example.com", 'b')).await;
    let second = id(second);
    assert_eq!(mail(&mut open).await, waiting(None));
    world.drain().await;
    assert_eq!(mail(&mut open).await, waiting(Some(LATER)));
    // The same reason again is no news.
    for _ in 0..13 {
        world.server.advance(90 * MINUTE);
        world.drain().await;
    }
    let failed = InviteMail::Failed {
        reason: LATER.into(),
    };
    assert_eq!(mail(&mut open).await, failed);
    let shown = list().await;
    assert_eq!(shown[0].id, second);
    assert_eq!(shown[0].mail, Some(failed));
    assert_eq!(shown[1].mail, Some(InviteMail::Sent));

    // Without a mail there is nothing to say about one.
    let link = CreateInvite {
        kind: InviteKind::Link,
        email: None,
        ..invite("", 'c')
    };
    world.command(&owner, &link).await.ok();
    assert_eq!(change(&mut open).await.invite.unwrap().mail, None);
    // The rest of the list follows as well.
    let revoke = RevokeInvite {
        invite: first.clone(),
    };
    world.command(&owner, &revoke).await.ok();
    let revoked = change(&mut open).await;
    assert_eq!(revoked.id, first);
    assert_eq!(
        revoked.invite.unwrap().status,
        aulora_api::access::InviteStatus::Revoked
    );
    let delete = DeleteInvite {
        invite: second.clone(),
    };
    world.command(&owner, &delete).await.ok();
    let gone = change(&mut open).await;
    assert_eq!((gone.id, gone.invite), (second, None));
    world.server.close().await;
}
