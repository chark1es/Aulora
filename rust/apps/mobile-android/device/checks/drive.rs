//! Files of the workspace in the app itself, with the real server. `device/server/files.mjs` has
//! put two there. The server of these checks can't draw PDFs, so no check looks at one.

use std::{thread::sleep, time::Duration};

use super::{
    accessibility::{BUTTON, audit},
    ensure,
    server::{
        CHANNEL, PHOTO, field, is_listed, network, open, pick, press_button, press_row,
        saves_clean, signed_in, unsave,
    },
};
use crate::phone::{
    ACTION_CLICK, ACTION_SCROLL_BACKWARD, ACTION_SCROLL_FORWARD, APP, Outcome, Phone,
};

const FIND: &str = "Find a file by name";
const KEEP: &str = "Keep on this phone, ";
const OFFLINE: &str = "You’re offline, so this can be old.";
const SWITCH: &str = "android.widget.Switch";

/// Scrolls a list until a row that begins like this is in view, and returns its whole label.
fn reach(phone: &Phone, start: &str) -> Outcome<String> {
    for way in [ACTION_SCROLL_FORWARD, ACTION_SCROLL_BACKWARD] {
        for _ in 0..6 {
            let mut nodes = phone.app()?.into_iter();
            if let Some(row) = nodes.find(|node| node.label().starts_with(start)) {
                return Ok(row.label().to_owned());
            }
            phone.act(Some(APP), |node| node.is_list(), way, None)?;
            sleep(Duration::from_millis(300));
        }
    }
    Ok(phone.find_start(start)?.label().to_owned())
}

fn press_reached(phone: &Phone, start: &str) -> Outcome {
    let label = reach(phone, start)?;
    phone.do_to(&label, ACTION_CLICK)
}

/// A table of someone else's: by its name, a few columns at a time, and a whole row.
pub fn finds_and_reads(phone: &Phone) -> Outcome {
    const FIRST: &str = "Row 2, Column A: Mera, Column B: 12, Column C: May";
    signed_in(phone)?;
    phone.press("Drive")?;
    phone.find("My files")?;
    phone.find(CHANNEL)?;
    let home = [("Back", BUTTON), ("Add", BUTTON), ("My files", BUTTON)];
    audit(phone, "drive", &home)?;
    phone.picture("drive")?;

    field(phone, FIND)?;
    phone.set_text(FIND, "hut")?;
    phone.find_start("huts.csv, Mira Solen, ")?;
    ensure!(!phone.shows("My files")?, "the lists are still there");
    audit(phone, "files that were found", &[("huts.csv, ", BUTTON)])?;
    press_row(phone, "huts.csv, ")?;

    phone.find(FIRST)?;
    phone.find("You can change this file in the desktop app.")?;
    let table = [("Back", BUTTON), ("Details", BUTTON), (FIRST, BUTTON)];
    audit(phone, "a table", &table)?;
    phone.picture("drive-table")?;
    phone.press(FIRST)?;
    phone.find("Row 2")?;
    // This one isn't among the first columns.
    phone.find("40, Column D")?;
    phone.press("Back")?;
    phone.press("Columns, A to C")?;
    phone.press("D")?;
    phone.find("Row 2, Column D: 40").map(drop)
}

/// A photo that says where it was taken, for a channel. What others get doesn't say it.
pub fn adds_a_photo(phone: &Phone) -> Outcome {
    const QUESTION: &str = "Before others can see it";
    const CLEAN: &str = "Add without the place";
    const NOTHING: &str = "Add nothing";
    // Only the one with a place may be there to pick.
    unsave(phone, PHOTO)?;
    is_listed(phone)?;
    signed_in(phone)?;
    phone.press("Drive")?;
    phone.press(CHANNEL)?;
    phone.find_start("huts.csv, ")?;
    let row = format!("{PHOTO}, ");
    let is_there = |phone: &Phone| -> Outcome<bool> {
        Ok(phone
            .app()?
            .iter()
            .any(|node| node.label().starts_with(&row)))
    };
    ensure!(!is_there(phone)?, "the photo is there already");

    phone.press("Add")?;
    pick(phone, "Add")?;
    phone.until("question before others see the photo", 15, || {
        let nodes = phone.app()?;
        if let Some(node) = nodes.iter().find(|node| node.label().starts_with(&row)) {
            // Its size says which one it is.
            return Err(format!(
                "“{}” is there, and nobody was asked. Either it left with its place, or a copy \
                 without one was picked",
                node.label()
            ));
        }
        let asks = nodes.iter().any(|node| node.label() == QUESTION);
        Ok(asks.then_some(()))
    })?;
    audit(phone, "a question", &[(CLEAN, BUTTON), (NOTHING, BUTTON)])?;
    phone.picture("drive-question")?;
    phone.press("Back")?;
    phone.find("Nothing was added.")?;
    phone.find_start("huts.csv, ")?;
    // Long enough for it to come, if it had left all the same.
    sleep(Duration::from_secs(5));
    ensure!(!is_there(phone)?, "the photo was added without an answer");

    phone.press("Add")?;
    pick(phone, "Add")?;
    phone.press(CLEAN)?;
    phone.until("the photo in the channel’s files", 60, || {
        Ok(is_there(phone)?.then_some(()))
    })?;
    phone.picture("drive-added")?;
    press_row(phone, &row)?;
    phone.until("the photo in large", 30, || {
        let nodes = phone.app()?;
        let is_shown = |class: &str, label: &str| {
            let mut all = nodes.iter();
            all.any(|node| node.class == class && node.label() == label)
        };
        let waits = nodes.iter().any(|node| node.label() == "Loading…");
        Ok((!waits && is_shown("android.widget.ImageView", PHOTO)).then_some(()))
    })?;
    saves_clean(phone, PHOTO)
}

/// A name, reading without a connection after a restart, and the way back after deleting.
pub fn manages(phone: &Phone) -> Outcome {
    // Both begin alike, so that this can run twice with the same server.
    const FILE: &str = "packing";
    const NAME: &str = "packing-list.txt";
    signed_in(phone)?;
    phone.press("Drive")?;
    phone.press("My files")?;
    press_row(phone, FILE)?;
    phone.find("Two ropes")?;
    phone.press("Details")?;
    phone.find("Who can read it, Only you can read it.")?;
    audit(phone, "a file", &[("Back", BUTTON), (KEEP, SWITCH)])?;
    phone.picture("drive-details")?;
    press_reached(phone, "Rename")?;
    field(phone, "Name")?;
    phone.set_text("Name", "other")?;
    phone.set_text("Name", NAME)?;
    audit(phone, "another name", &[("Back", BUTTON)])?;
    if phone.shows("Save")? {
        press_button(phone, "Save")?;
    } else {
        // An earlier run has given it this name.
        phone.press("Back")?;
    }
    phone.find(NAME)?;
    press_reached(phone, KEEP)?;
    phone.press("Back")?;
    phone.find("Two ropes")?;
    // The lists are written down a little later than what is in a file.
    sleep(Duration::from_secs(4));

    let offline = network(phone, false).and_then(|()| {
        phone.shell(&format!("am force-stop {APP}"))?;
        open(phone)?;
        // All of it comes from what the phone has.
        phone.press("Drive")?;
        phone.press("My files")?;
        press_row(phone, FILE)?;
        phone.find("Two ropes")?;
        phone.find(OFFLINE)?;
        phone.picture("drive-offline")
    });
    // Also after a failure, because the next checks need it.
    let back = network(phone, true);
    offline?;
    back?;
    phone.until("the file as the server has it", 60, || {
        Ok((!phone.shows(OFFLINE)?).then_some(()))
    })?;

    phone.press("Details")?;
    press_reached(phone, "Delete")?;
    phone.find(&format!("Delete {NAME}?"))?;
    press_button(phone, "Delete")?;
    phone.find_start("The file is deleted.")?;
    phone.press("Back")?;
    phone.press("Deleted files")?;
    press_row(phone, FILE)?;
    press_button(phone, "Bring back")?;
    phone.until("an empty list of deleted files", 20, || {
        let nodes = phone.app()?;
        let still = nodes.iter().any(|node| node.label().starts_with(FILE));
        Ok((!still).then_some(()))
    })?;
    phone.press("Back")?;
    phone.press("My files")?;
    phone.find_start(FILE).map(drop)
}
