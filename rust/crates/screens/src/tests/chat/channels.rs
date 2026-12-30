//! Channels beside what is said in them, from a tap to the server and back.

use aulora_settings::{Field, Page};

use super::*;
use crate::{
    channels::{Act, Pane as Of, Place},
    paper::Paper,
    people::Text,
};

const OVERRIDES: &str = "/v2/query/access.overrides";
const DIRECTORY: &str = "/v2/query/people.directory";

fn general() -> Value {
    let mut general = channel("general", "text", 0);
    general["permissions"] = json!(Permissions::ALL);
    general
}

const MANAGES: [Permission; 3] = [
    Permission::ManageChannels,
    Permission::ManageRoles,
    Permission::SendMessages,
];

fn plans() -> Value {
    let mut plans = general();
    plans["id"] = "c2".into();
    plans["name"] = "plans".into();
    plans
}

impl Phone {
    /// Mira manages the channels.
    fn manager() -> Self {
        let mut this = Self::new();
        this.may(&MANAGES, &[general()]);
        this
    }

    /// Mira writes a name, and the channel is on its way.
    fn creating(name: &str) -> Self {
        let paper = Paper::People(Text::NewChannel);
        let mut this = Self::manager();
        this.channels(Of::New);
        this.put(&paper, 0, name);
        this.button(&paper, "Create channel");
        this
    }

    fn channels(&mut self, pane: Of) {
        self.act(&Action::Channels(self.account, Act::Open(pane)));
    }

    /// A long press on the channel with this name.
    fn long_press(&mut self, title: &str) {
        let more = self.row(title).more.unwrap();
        self.act(&more);
    }
}

#[test]
fn a_long_press_hides_a_channel_and_brings_it_back() {
    let mut phone = Phone::new();
    phone.long_press("general");
    assert_eq!(phone.title(), "general");
    phone.press("Hide from list");
    // The menu is gone, and the list is there again.
    assert_eq!(phone.title(), "Ridgeline");
    let args = phone.args("access.hide_channel");
    assert_eq!(args, json!({"channel": "general", "hidden": true}));
    phone.finish("access.hide_channel", Value::Null);
    let hidden = json!({"channel": "general", "pinnedAt": null, "hidden": true});
    phone.tell("user:mira", "preference", hidden);
    assert_eq!(
        titles(&mut phone.client),
        ["Hidden and archived", "general"]
    );
    phone.long_press("general");
    phone.press("Show in list");
    assert_eq!(phone.args("access.hide_channel")["hidden"], false);
}

#[test]
fn leaving_a_private_channel_asks_first() {
    let mut secret = general();
    secret["private"] = true.into();
    let mut phone = Phone::new();
    phone.tell("workspace", "channel", secret);
    phone.long_press("general");
    phone.press("Leave channel");
    assert!(phone.left("access.leave_channel").is_empty());
    assert_eq!(phone.title(), "Leave general?");
    phone.press("Leave");
    assert_eq!(
        phone.args("access.leave_channel"),
        json!({"channel": "general"})
    );
    // Gone while its menu is open again, which then says so.
    phone.long_press("general");
    phone.may(&[], &[]);
    assert!(status(&mut phone.client).contains("doesn’t exist any more"));
}

#[test]
fn everything_in_a_channel_is_marked_as_read() {
    let mut phone = Phone::new();
    let mut other = general();
    other["id"] = "news".into();
    phone.tell("workspace", "access", access(&[general(), other], false));
    let news = json!({"channel": "news", "read": 0, "unread": 3, "mentions": 0,
        "massMentions": 0, "threads": 0, "lastAt": null, "lastAuthor": null, "cursor": 1});
    phone.answer("/v2/query/chat.unread", json!([news]));
    phone.act(&crate::channels::menu_of(phone.account, &id("news")));
    phone.press("Mark as read");
    let window = json!({"messages": [message(7, "theo")], "older": true, "newer": false});
    phone.answer("/v2/query/chat.history", window);
    let args = phone.args("chat.mark_read");
    assert_eq!(args, json!({"channel": "news", "seq": 7}));
}

#[test]
fn only_those_who_may_manage_channels_see_the_way_there() {
    let mut phone = Phone::new();
    phone.may(&[], &[channel("general", "text", 0)]);
    let has_row = |phone: &mut Phone| {
        let rows = view(&mut phone.client).rows;
        rows.iter().any(|row| row.title == "Manage channels")
    };
    assert!(!has_row(&mut phone));
    phone.long_press("general");
    assert!(!titles(&mut phone.client).contains(&"Edit channel".to_owned()));
    phone.act(&Action::Back);
    phone.may(&[Permission::ManageChannels], &[general()]);
    assert!(has_row(&mut phone));
}

#[test]
fn a_new_channel_opens_and_a_refused_one_keeps_its_words() {
    let paper = Paper::People(Text::NewChannel);
    let mut phone = Phone::manager();
    phone.press("Manage channels");
    phone.press("New channel");
    assert!(phone.sheet(&paper).buttons.is_empty());
    phone.put(&paper, 0, " plans ");
    phone.put(&paper, 1, "What comes next");
    phone.press("Announcements");
    phone.press("Private channel");
    assert_eq!(phone.row("Private channel").check, Some(true));
    phone.button(&paper, "Create channel");
    let args = phone.args("access.create_channel");
    assert_eq!(args["name"], "plans");
    assert_eq!(args["topic"], "What comes next");
    assert_eq!(args["kind"], "announcement");
    assert_eq!(args["private"], true);
    phone.refuse("access.create_channel", Code::Conflict);
    assert_eq!(status(&mut phone.client), "Not like this.");

    phone.button(&paper, "Create channel");
    phone.may(&MANAGES, &[general(), plans()]);
    phone.finish("access.create_channel", json!("c2"));
    assert_eq!(phone.title(), "plans");
    // The next one begins empty.
    phone.channels(Of::New);
    assert!(phone.sheet(&paper).buttons.is_empty());
}

#[test]
fn a_new_channel_opens_also_if_the_list_comes_after_the_answer() {
    let mut phone = Phone::creating("plans");
    phone.finish("access.create_channel", json!("c2"));
    let room = view(&mut phone.client).shape.room.unwrap();
    assert_eq!(room.channel, id("c2"));
    phone.may(&MANAGES, &[general(), plans()]);
    assert_eq!(phone.title(), "plans");
    // The form is gone, and not only covered.
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "Ridgeline");
}

#[test]
fn whoever_may_not_make_channels_any_more_keeps_the_words() {
    let paper = Paper::People(Text::NewChannel);
    let mut phone = Phone::creating("plans");
    phone.may(&[], &[general()]);
    assert_eq!(phone.title(), "New channel");
    assert!(status(&mut phone.client).contains("Manage channels"));
    phone.may(&MANAGES, &[general()]);
    phone.button(&paper, "Create channel");
    assert_eq!(phone.left("access.create_channel").len(), 2);
}

#[test]
fn an_answer_about_older_words_lets_no_channel_leave() {
    let paper = Paper::People(Text::NewChannel);
    let mut phone = Phone::manager();
    phone.channels(Of::New);
    phone.put(&paper, 0, "plans");
    // The name is on its way to the phone's disk, which hasn't answered when Mira presses.
    phone.ticks += 400;
    let now = phone.now();
    let out = phone.client.tick(now);
    phone.out.extend(out);
    let older = phone.client.errands();
    assert!(!older.is_empty());
    let buttons = phone.sheet(&paper).buttons;
    let create = buttons.iter().find(|one| one.label == "Create channel");
    let create = create.unwrap().action.clone();
    let out = phone.client.act(&create, &Typed::default(), now);
    phone.out.extend(out);
    let newer = phone.client.errands();

    // What the disk was given before says nothing of the channel.
    phone.held = older;
    phone.settle(vec![]);
    assert!(phone.left("access.create_channel").is_empty());
    assert_eq!(status(&mut phone.client), "Creating…");
    phone.held = newer;
    phone.settle(vec![]);
    assert_eq!(phone.left("access.create_channel").len(), 1);
}

#[test]
fn a_store_that_opens_late_takes_no_answer_from_a_newer_channel() {
    let older = Phone::creating("plans");
    let (store, _) = &older.stores[&older.account];
    let words = store.long_draft("user:mira", crate::people::SLOT).unwrap();
    let mut phone = Phone::creating("maps");
    let account = phone.account;
    let opened = crate::keeping::Back {
        slot: crate::people::SLOT,
        what: crate::keeping::What::Opened(words),
    };
    let backs = crate::stores::Backs::Words(opened);
    phone.call(|client, now| client.stored(Stored::Back { account, backs }, now));
    // Nobody knows about the older one, and the new one is still the one that is made.
    assert!(status(&mut phone.client).starts_with("Aulora doesn’t know whether"));
    let all = phone.left("access.create_channel");
    assert_eq!((all.len(), &all[0]["args"]["name"]), (1, &json!("maps")));
    phone.finish("access.create_channel", json!("c2"));
    phone.channels(Of::New);
    let paper = Paper::People(Text::NewChannel);
    assert!(phone.sheet(&paper).buttons.is_empty());
}

#[test]
fn a_channel_that_was_sent_right_before_the_end_is_made_once() {
    let paper = Paper::People(Text::NewChannel);
    let mut phone = Phone::creating("plans");
    let first = phone.left("access.create_channel").remove(0);
    // The server has it, and the app ends before it hears of that.
    let mut phone = phone.again();
    phone.may(&MANAGES, &[general()]);
    phone.channels(Of::New);
    // The same one is on its way again, so nobody can send a second.
    assert_eq!(status(&mut phone.client), "Creating…");
    phone.button(&paper, "Create channel");
    let mut later = phone.left("access.create_channel").into_iter();
    assert!(later.all(|call| call["op"] == first["op"]));
    phone.done(&first, json!("c2"));
    // The next one begins empty.
    phone.channels(Of::New);
    assert!(phone.sheet(&paper).buttons.is_empty());
}

#[test]
fn a_channel_without_an_answer_goes_again_as_it_was() {
    let paper = Paper::People(Text::NewChannel);
    let mut phone = Phone::creating("plans");
    for _ in 0..6 {
        phone.refuse("access.create_channel", Code::Unavailable);
    }
    assert!(status(&mut phone.client).contains("may have worked"));
    phone.put(&paper, 0, "plans for May");
    phone.button(&paper, "Create channel");
    let all = phone.left("access.create_channel");
    assert_eq!(all.len(), 2);
    assert_eq!(
        (&all[1]["op"], &all[1]["args"]),
        (&all[0]["op"], &all[0]["args"])
    );
    phone.finish("access.create_channel", json!("c2"));
    // What was written since then isn't in it, and isn't lost.
    phone.channels(Of::New);
    // The screen is another one, so the app has built its fields again.
    phone.client.page_is_new(phone.account, &paper);
    let fill = phone.sheet(&paper).fields.remove(0).fill.unwrap();
    assert_eq!(fill.text, "plans for May");
}

#[test]
fn nobody_closes_a_channel_without_reading_who_stays_in_it() {
    let mut phone = Phone::manager();
    phone.channels(Of::Edit(id("general")));
    phone.answer(OVERRIDES, json!([]));
    assert!(phone.row("Private channel").tap.is_none());
    phone.answer("/v2/query/access.staying", json!(["mira", "theo"]));
    phone.answer(
        "/v2/query/people.by_id",
        json!([person("theo", "Theo Park", None)]),
    );
    phone.press("Private channel");
    assert_eq!(phone.title(), "Make private: general?");
    let text = view(&mut phone.client).shape.text.unwrap();
    assert!(text.contains("stay in it: You and Theo Park."), "{text}");
    phone.press("Make private");
    assert_eq!(
        phone.args("access.set_private"),
        json!({"channel": "general", "private": true, "members": []})
    );
}

#[test]
fn a_name_is_saved_without_the_rights_that_are_half_done() {
    let place = Place::Channel(id("general"));
    let mut phone = Phone::manager();
    phone.channels(Of::Role(place.clone(), id("guest")));
    phone.answer(OVERRIDES, json!([]));
    phone.press("Send messages");
    phone.press("Not allowed");
    assert_eq!(phone.row("Send messages").detail, "Not allowed");
    phone.act(&Action::Back);

    phone.channels(Of::Edit(id("general")));
    phone.answer(OVERRIDES, json!([]));
    let page = Page::Channel(id("general"));
    let paper = Paper::Setting(page, vec![Field::Name, Field::About]);
    phone.put(&paper, 0, "plans");
    phone.button(&paper, "Save");
    assert_eq!(phone.args("access.update_channel")["name"], "plans");
    assert!(phone.left("access.set_overrides").is_empty());
    phone.finish("access.update_channel", Value::Null);

    phone.channels(Of::Role(place, id("guest")));
    phone.answer(OVERRIDES, json!([]));
    assert_eq!(phone.row("Send messages").detail, "Not allowed");
    phone.press("Save");
    let args = phone.args("access.set_overrides");
    let deny = json!(Permissions::of(&[Permission::SendMessages]));
    assert_eq!(args["overrides"][0]["deny"], deny);
    // Nobody gives or takes what they haven't got.
    assert!(phone.row("Pin messages").tap.is_none());
}

#[test]
fn someone_is_blocked_from_a_channel() {
    let mut phone = Phone::manager();
    phone.channels(Of::Blocked(id("general")));
    phone.answer(OVERRIDES, json!([]));
    let found = json!({"items": [person("theo", "Theo Park", None)], "next": null});
    phone.answer(DIRECTORY, found);
    phone.press("Theo Park");
    let args = phone.args("access.block_users");
    assert_eq!(
        args,
        json!({"channel": "general", "block": ["theo"], "unblock": []})
    );
}

#[test]
fn a_role_gets_a_colour_that_can_be_read() {
    let mut phone = Phone::manager();
    phone.channels(Of::Colors);
    // Only those below Mira's own.
    assert_eq!(titles(&mut phone.client), ["guest", "everyone"]);
    phone.press("guest");
    let paper = Paper::Setting(Page::Role(id("guest")), vec![Field::Color]);
    phone.put(&paper, 0, "#ffff00");
    assert!(
        phone
            .row("guest")
            .detail
            .contains("In light, names get a darker shade")
    );
    phone.press("Teal");
    assert_eq!(phone.row("Teal").check, Some(true));
    let fill = phone.sheet(&paper).fields.remove(0).fill.unwrap();
    assert_eq!(fill.text, "#0e9f8e");
    phone.button(&paper, "Save");
    assert_eq!(phone.args("access.update_role")["color"], "#0e9f8e");
}

#[test]
fn a_channel_is_muted_for_a_while_and_heard_again() {
    // Without notices there is nothing to mute.
    let mut phone = Phone::new();
    phone.long_press("general");
    assert!(!titles(&mut phone.client).contains(&"Mute".to_owned()));

    let mut phone = Phone::noticing(false, None);
    phone.long_press("general");
    phone.press("Mute");
    phone.press("For 8 hours");
    assert_eq!(phone.title(), "Ridgeline");
    let args = phone.args("notifications.set_mute");
    assert_eq!(args["channel"], "general");
    // It counts at once, and says that the server doesn't know yet.
    phone.long_press("general");
    let row = phone.row("Unmute");
    assert_eq!(row.at, Some(NOW.unix + 8 * 3_600_000));
    assert_eq!(row.detail, "Saving…");
    phone.press("Unmute");
    phone.long_press("general");
    assert_eq!(phone.row("Mute").at, None);
}
