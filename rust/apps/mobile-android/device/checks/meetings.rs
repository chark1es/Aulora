//! Meetings and the calendar with the real server. This server has no calls and no Google, so
//! nobody gets into a meeting here, and the calendar has only what is planned in the workspace.

use std::{
    thread::sleep,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use super::{
    accessibility::{BUTTON, audit},
    boards::once,
    ensure, leaves_out,
    people::reach,
    server::{does, field, open, press_button, press_row, signed_in},
};
use crate::phone::{APP, Outcome, Phone};

const TITLE: &str = "Title";
const WAIT: &str = "Wait for it to open";
/// The right to plan meetings, as `Permission` in `aulora-api` has it.
const SCHEDULE_CALLS: u64 = 1 << 47;

/// The workspace has both sections only during this check. In the others they would push
/// something off the screen.
fn with_sections(phone: &Phone, check: fn(&Phone) -> Outcome) -> Outcome {
    let turn = |on: bool| -> Outcome {
        for addon in ["scheduledCalls", "calendar"] {
            let args = format!(r#"{{"addon": "{addon}", "enabled": {on}}}"#);
            does("mira", "access.set_addon", &args)?;
        }
        Ok(())
    };
    // The lists have to be on the screen for this, so it comes first.
    signed_in(phone)?;
    turn(true)?;
    let outcome = check(phone);
    turn(false)?;
    outcome
}

/// In an hour, as the server counts.
fn soon() -> u128 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis()) + 3_600_000
}

fn has_row(phone: &Phone, start: &str) -> Outcome<bool> {
    let nodes = phone.app()?;
    Ok(nodes.iter().any(|node| node.label().starts_with(start)))
}

/// Somebody plans a meeting, changes it and cancels it while Theo looks on.
pub fn comes_and_goes(phone: &Phone) -> Outcome {
    with_sections(phone, |phone| {
        let title = once("Route");
        let theirs = title.replace("Route", "Way");
        let start = soon();
        let args = format!(
            r#"{{"title": "{title}", "startsAt": {start}, "durationMinutes": 30, "people": ["@theo"]}}"#
        );
        let id = does("mira", "meetings.create", &args)?;
        phone.press("Meetings")?;
        press_row(phone, &title)?;
        phone.find(WAIT)?;
        audit(phone, "a meeting", &[("Back", BUTTON), (WAIT, BUTTON)])?;
        phone.picture("meeting")?;
        press_button(phone, WAIT)?;
        phone.find("Stop waiting")?;
        ensure!(!phone.shows(&theirs)?, "nobody has written that yet");
        let args = format!(r#"{{"meeting": {id}, "title": "{theirs}"}}"#);
        does("mira", "meetings.update", &args)?;
        phone.find(&theirs)?;
        phone.press("Back")?;
        phone.press("Back")?;

        phone.press("Calendar")?;
        phone.find_start(&theirs)?;
        audit(phone, "the calendar", &[("Back", BUTTON)])?;
        phone.picture("calendar")?;
        does(
            "mira",
            "meetings.cancel",
            &format!(r#"{{"meeting": {id}}}"#),
        )?;
        phone.until("the calendar without the meeting", 20, || {
            Ok((!has_row(phone, &theirs)?).then_some(()))
        })?;
        // The screen itself is still there.
        phone.find_start("Show, ").map(drop)
    })
}

/// Theo may plan one. What is filled in is there again after Android has ended the app.
pub fn plans(phone: &Phone) -> Outcome {
    const PEOPLE: &str = "People, Nobody yet";
    with_sections(phone, |phone| {
        let title = once("Packing");
        let name = once("Hosts");
        let args = format!(r#"{{"name": "{name}", "permissions": "{SCHEDULE_CALLS}"}}"#);
        let role = does("mira", "access.create_role", &args)?;
        let args = format!(r#"{{"user": "@theo", "role": {role}}}"#);
        does("mira", "access.assign_role", &args)?;
        phone.press("Meetings")?;
        press_button(phone, "Plan a meeting")?;
        field(phone, TITLE)?;
        if !leaves_out("type") {
            phone.set_text(TITLE, &title)?;
        }
        audit(phone, "planning a meeting", &[("Back", BUTTON)])?;
        phone.picture("plan-a-meeting")?;
        sleep(Duration::from_secs(2));
        phone.shell(&format!("am force-stop {APP}"))?;
        open(phone)?;
        phone.press("Meetings")?;
        press_button(phone, "Go on with your draft")?;
        phone.until("what was filled in", 20, || {
            Ok((field(phone, TITLE)? == title).then_some(()))
        })?;
        reach(phone, PEOPLE)?;
        phone.press(PEOPLE)?;
        press_row(phone, "Mira Solen")?;
        phone.press("Back")?;
        reach(phone, "Plan it")?;
        press_button(phone, "Plan it")?;
        phone.find("The meeting is planned.")?;
        phone.find(&title)?;
        // Nobody finds an old draft next time.
        phone.press("Back")?;
        phone.find("Plan a meeting").map(drop)
    })
}
