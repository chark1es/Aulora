//! What the search finds beside messages, and what someone searched for last.

use super::*;
use crate::people::{Act as Of, Pane as About};

const DIRECTORY: &str = "/v2/query/people.directory";

impl Phone {
    pub(super) fn searches(&mut self, words: &str) {
        self.act(&Action::OpenSearch(self.account));
        self.call(|client, now| client.search(words, now));
        self.pass(PAUSE);
    }
}

fn huts(count: usize) -> Vec<Value> {
    let huts = (1..=count).map(|at| {
        let mut hut = channel(&format!("hut{at}"), "text", at as i32);
        hut["permissions"] = json!(Permissions::ALL);
        hut
    });
    huts.collect()
}

#[test]
fn conversations_and_people_stand_above_the_messages() {
    let mut phone = Phone::new();
    phone.may(&[], &huts(6));
    phone.searches("HUT");
    assert_eq!(phone.body(DIRECTORY)["search"], "HUT");
    let found = json!([
        person("mira", "Mira Hut", None),
        person("theo", "Theo Hutter", None)
    ]);
    phone.answer(DIRECTORY, json!({"items": found, "next": null}));
    // Nobody looks for themselves.
    assert_eq!(
        titles(&mut phone.client),
        [
            "Conversations",
            "hut1",
            "hut2",
            "hut3",
            "hut4",
            "Show all 6 conversations",
            "People",
            "Theo Hutter"
        ]
    );
    phone.press("Show all 6 conversations");
    let shown = titles(&mut phone.client);
    assert_eq!((&*shown[0], shown.len()), ("Back to all results", 8));
    phone.press("Back to all results");
    assert_eq!(titles(&mut phone.client).len(), 8);
    // Other words begin with everything again, and forget the people for the old ones.
    phone.press("Show all 6 conversations");
    phone.call(|client, now| client.search("hut6", now));
    assert_eq!(titles(&mut phone.client), ["Conversations", "hut6"]);
}

#[test]
fn the_last_searches_are_there_again_after_the_app_ended() {
    let mut phone = Phone::new();
    phone.act(&Action::OpenSearch(phone.account));
    assert!(titles(&mut phone.client).is_empty());
    phone.act(&Action::Back);
    // What someone only looked at isn't worth it.
    phone.searches("gen");
    phone.act(&Action::Back);
    phone.searches("general");
    phone.press("general");
    phone.act(&Action::Back);
    phone.searches("theo");
    let about = Of::Open(About::Person(id("theo")));
    phone.act(&Action::People(phone.account, about));
    phone.pass(1_000);

    let mut phone = phone.again();
    phone.act(&Action::OpenSearch(phone.account));
    let recent = ["Recent", "theo", "general", "Clear recent searches"];
    assert_eq!(titles(&mut phone.client), recent);
    phone.press("general");
    assert_eq!(phone.client.searched(), "general");
    phone.call(|client, now| client.search("", now));
    phone.press("Clear recent searches");
    assert!(titles(&mut phone.client).is_empty());
    phone.pass(1_000);
    let mut phone = phone.again();
    phone.act(&Action::OpenSearch(phone.account));
    assert!(titles(&mut phone.client).is_empty());
}

/// Someone took this person out of the workspace. Their own words about it go too.
#[test]
fn the_last_searches_go_with_the_place_in_the_workspace() {
    let mut phone = Phone::new();
    phone.searches("theo");
    phone.act(&Action::Back);
    phone.pass(1_000);
    phone.hear(snapshot("user:mira", user(false, &[], false)));
    phone.pass(1_000);

    let mut phone = phone.again();
    phone.act(&Action::OpenSearch(phone.account));
    assert!(titles(&mut phone.client).is_empty());
}
