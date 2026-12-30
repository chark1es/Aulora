//! What meetings tell people's devices, through the real notifications.
use crate::{
    hall::Hall,
    world::{MINUTE, Person, id},
};
use aulora_api::{
    meetings::{AskToJoin, CancelMeeting, UpdateMeeting},
    notifications::{PushTarget, REGISTER_DEVICE, RegisterDevice},
};

const RELAY: &str = "http://push-relay:8790";

async fn hall() -> Option<Hall> {
    Hall::build(Vec::new, |env| {
        env.with("PUSH_RELAY_URL", RELAY)
            .with("PUSH_RELAY_TOKEN", "synthetic")
    })
    .await
}

/// A phone of this person, with their name as its address.
async fn phone(hall: &Hall, name: &str) -> Person {
    let person = hall.person(name).await;
    let wire = RegisterDevice {
        platform: "android".into(),
        target: PushTarget::Android { token: name.into() },
        beside: vec![],
    };
    let reply = reqwest::Client::new()
        .post(format!("http://{}{REGISTER_DEVICE}", hall.server.address))
        .bearer_auth(&person.token)
        .header("content-type", "application/json")
        .body(serde_json::to_string(&wire).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status().as_u16(), 200);
    person
}

/// Whose phones were woken by both servers together, sorted. The relay takes
/// everything.
async fn woken(hall: &Hall) -> Vec<String> {
    for _ in 0..10 {
        hall.outside.answer(202, "{}");
    }
    hall.both().await;
    hall.outside.forget();
    let asked = hall.outside.asked().into_iter();
    let mut names: Vec<String> = asked
        // The checkup asks the relay too, with something that is no wake.
        .filter(|(url, _, body)| url.starts_with(RELAY) && !body.is_null())
        .map(|(_, _, body)| {
            assert!(!body.to_string().contains("Plan"), "no title leaves");
            body["token"].as_str().unwrap().to_owned()
        })
        .collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reminder_wakes_each_phone_once() {
    let Some(hall) = hall().await else {
        return;
    };
    let mira = phone(&hall, "mira").await;
    phone(&hall, "theo").await;
    phone(&hall, "sam").await;
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")]);
        })
        .await;
    assert_eq!(woken(&hall).await, ["theo"], "an invitation");
    hall.server.advance(5 * MINUTE);
    assert_eq!(woken(&hall).await, ["mira", "theo"], "the reminder");
    // Neither the sweep nor the other server says it again.
    for _ in 0..3 {
        hall.server.advance(MINUTE);
        assert!(woken(&hall).await.is_empty());
    }
    // An open meeting that gets another time soon reminds nobody twice either.
    let rename = UpdateMeeting {
        meeting: meeting.clone(),
        title: Some("Plan B".into()),
        description: None,
        starts_at: None,
        duration_minutes: None,
        lead_minutes: None,
        people: None,
        roles: None,
        invite_only: None,
        before_title: None,
        before_description: None,
        before_starts_at: None,
        before_duration_minutes: None,
        before_lead_minutes: None,
        before_people: None,
        before_roles: None,
    };
    hall.run(&mira, &rename).await.unwrap();
    assert!(woken(&hall).await.is_empty());
    let sam = hall.person("sam").await;
    hall.run(&sam, &AskToJoin { meeting }).await.unwrap();
    assert_eq!(woken(&hall).await, ["mira"], "someone knocks");
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_woken_for_a_meeting_that_is_over() {
    let Some(hall) = hall().await else {
        return;
    };
    let mira = phone(&hall, "mira").await;
    phone(&hall, "theo").await;
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")]);
        })
        .await;
    // Cancelled before the invitation has left. Only the end is news.
    let cancel = CancelMeeting { meeting };
    hall.run(&mira, &cancel).await.unwrap();
    assert_eq!(hall.count("SELECT count(*) FROM notices").await, 1);
    assert_eq!(woken(&hall).await, ["theo"]);

    // The jobs of a server that was off find a meeting that has begun and ended.
    hall.plan(&mira, |plan| {
        (plan.invite_only, plan.people) = (true, vec![id("theo")]);
    })
    .await;
    hall.server.advance(50 * MINUTE);
    hall.sql("DELETE FROM notices").await;
    assert!(woken(&hall).await.is_empty());
    hall.close().await;
}
