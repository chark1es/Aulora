//! People and channels in the app itself, with the real server. Each check signs in anew, as
//! those in [`server`](super::server) do.

use std::{thread::sleep, time::Duration};

use super::{
    accessibility::{BUTTON, audit},
    ensure,
    server::{
        CHANNEL, MESSAGE, PASSWORD, SERVER, THEO, authority, begin, channel, choose, field, lists,
        open, press_button, sign_in, signed_in,
    },
};
use crate::phone::{
    ACTION_CLICK, ACTION_LONG_CLICK, ACTION_SCROLL_BACKWARD, ACTION_SCROLL_FORWARD, APP, Outcome,
    Phone,
};

/// Whom the workspace belongs to.
const MIRA: &str = "owner@example.test";
/// Her row says after her name whether she is there.
const HER_ROW: &str = "Mira Solen, ";
const NOTE: &str = "Private note";
const FIND: &str = "Find by name";
const HIDDEN: &str = "Hidden and archived";

/// Presses the row that begins like this. What comes after it can change any moment.
fn press_row(phone: &Phone, start: &str) -> Outcome {
    phone.press_system(&format!("row “{start}…”"), |node| {
        node.package == APP && node.clickable && node.label().starts_with(start)
    })
}

/// Scrolls a screen with fields until this is in view, down first and then up.
fn reach(phone: &Phone, label: &str) -> Outcome {
    for way in [ACTION_SCROLL_FORWARD, ACTION_SCROLL_BACKWARD] {
        for _ in 0..8 {
            if phone.shows(label)? {
                return Ok(());
            }
            let page = |class: &str| class == "android.widget.ScrollView";
            phone.act(Some(APP), |node| page(&node.class), way, None)?;
            sleep(Duration::from_millis(300));
        }
    }
    phone.find(label).map(drop)
}

fn note_says(phone: &Phone, text: &str) -> Outcome {
    phone.until(&format!("the note “{text}”"), 20, || {
        Ok((field(phone, NOTE)? == text).then_some(()))
    })
}

fn open_note(phone: &Phone) -> Outcome {
    phone.press("Members")?;
    press_row(phone, HER_ROW)?;
    press_row(phone, "Private note, ")?;
    field(phone, NOTE).map(drop)
}

/// The list, a profile, and a note that is there again after Android has ended the app.
pub fn notes(phone: &Phone) -> Outcome {
    const SAVED: &str = "Knows every hut";
    const DRAFT: &str = "Knows every hut, and moves in May";
    signed_in(phone)?;
    phone.press("Members")?;
    phone.find_start("Theo Park (you), ")?;
    phone.find_start(HER_ROW)?;
    audit(phone, "members", &[("Back", BUTTON), (HER_ROW, BUTTON)])?;
    phone.picture("members")?;
    press_row(phone, HER_ROW)?;
    phone.find("Message")?;
    // Theo has no right to moderate anybody.
    ensure!(!phone.shows("Moderation")?, "Theo could moderate the owner");
    audit(phone, "profile", &[("Message", BUTTON)])?;
    phone.picture("profile")?;

    press_row(phone, "Private note, ")?;
    field(phone, NOTE)?;
    phone.set_text(NOTE, SAVED)?;
    press_button(phone, "Save")?;
    phone.find("Your note is saved.")?;
    phone.set_text(NOTE, DRAFT)?;
    phone.find("Not saved yet.")?;
    sleep(Duration::from_secs(2));
    phone.shell(&format!("am force-stop {APP}"))?;
    open(phone)?;
    lists(phone)?;
    open_note(phone)?;
    note_says(phone, DRAFT)?;
    audit(
        phone,
        "private note",
        &[("Save", BUTTON), ("Discard changes", BUTTON)],
    )?;
    phone.picture("private-note")?;
    press_button(phone, "Discard changes")?;
    note_says(phone, SAVED)
}

/// Whoever chooses someone gets the conversation, and not the choice again when they go back.
pub fn starts(phone: &Phone) -> Outcome {
    signed_in(phone)?;
    phone.press("New conversation")?;
    field(phone, FIND)?;
    phone.find_start(HER_ROW)?;
    audit(phone, "new conversation", &[("Back", BUTTON)])?;
    press_row(phone, HER_ROW)?;
    press_button(phone, "Start the conversation")?;
    field(phone, MESSAGE)?;
    phone.press("Back")?;
    lists(phone)
}

/// By a long press, and by the button that does the same for everybody else.
pub fn hides(phone: &Phone) -> Outcome {
    signed_in(phone)?;
    let row = channel(phone)?.label().to_owned();
    phone.do_to(&row, ACTION_LONG_CLICK)?;
    phone.find("Hide from list")?;
    audit(phone, "menu of a channel", &[("Hide from list", BUTTON)])?;
    phone.picture("channel-menu")?;
    phone.press("Hide from list")?;
    phone.find(HIDDEN)?;
    phone.press(&format!("More for {CHANNEL}"))?;
    phone.press("Show in list")?;
    phone.until("the channel in its place again", 20, || {
        Ok((!phone.shows(HIDDEN)?).then_some(()))
    })?;
    lists(phone)
}

/// The owner makes a private channel, and is in it at once.
pub fn makes_a_channel(phone: &Phone) -> Outcome {
    const NAME: &str = "packing-list";
    const PRIVATE: &str = "Private channel, Only people whom you let in can see it";
    authority(phone, "install")?;
    begin(phone)?;
    choose(phone, SERVER)?;
    sign_in(phone, MIRA, PASSWORD)?;
    phone.press("Manage channels")?;
    phone.find("New channel")?;
    audit(phone, "manage channels", &[("New channel", BUTTON)])?;
    phone.press("New channel")?;
    field(phone, "Name")?;
    phone.set_text("Name", NAME)?;
    audit(phone, "new channel", &[("Create channel", BUTTON)])?;
    phone.picture("new-channel")?;
    reach(phone, PRIVATE)?;
    phone.do_to(PRIVATE, ACTION_CLICK)?;
    reach(phone, "Create channel")?;
    press_button(phone, "Create channel")?;
    field(phone, MESSAGE)?;
    phone.find(NAME)?;
    // The form is gone, and not only covered.
    phone.press("Back")?;
    phone.find("New category")?;
    phone.press("Back")?;
    phone.find_start(&format!("{NAME}, Private")).map(drop)?;

    // It is private, so Theo doesn't see it.
    begin(phone)?;
    choose(phone, SERVER)?;
    sign_in(phone, THEO, PASSWORD)?;
    lists(phone)?;
    let rows = phone.app()?;
    let seen = rows.iter().any(|row| row.label().starts_with(NAME));
    ensure!(!seen, "Theo sees a channel that nobody let him into");
    Ok(())
}
