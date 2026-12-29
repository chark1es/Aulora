//! Meetings and the calendar with the real server. This server has no calls and no Google, so
//! nobody gets into a meeting here, and the calendar has only what is planned in the workspace.

use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    check::open,
    phone::{Kind, until},
    server::{does, go_back, leaves_out, lists, once},
};

/// The right to plan meetings, as `Permission` in `aulora-api` has it.
const SCHEDULE_CALLS: u64 = 1 << 47;

/// The workspace has both sections only during this check.
fn with_sections(check: fn()) {
    let turn = |on: bool| {
        for addon in ["scheduledCalls", "calendar"] {
            let args = format!(r#"{{"addon": "{addon}", "enabled": {on}}}"#);
            does("mira", "access.set_addon", &args);
        }
    };
    turn(true);
    let done = catch_unwind(AssertUnwindSafe(check));
    turn(false);
    if let Err(why) = done {
        resume_unwind(why);
    }
}

/// Somebody plans a meeting, changes it and cancels it while Theo looks on.
pub fn comes_and_goes() {
    with_sections(|| {
        let title = once("Route");
        let theirs = title.replace("Route", "Way");
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let start = now.expect("it is after 1970").as_millis() + 3_600_000;
        let args = format!(
            r#"{{"title": "{title}", "startsAt": {start}, "durationMinutes": 30, "people": ["@theo"]}}"#
        );
        let id = does("mira", "meetings.create", &args);
        let app = lists();
        app.begins(Kind::Row, "Meetings").tap();
        app.begins(Kind::Row, &title).tap();
        app.element(Kind::Button, "Wait for it to open").tap();
        app.element(Kind::Button, "Stop waiting").wait();
        let args = format!(r#"{{"meeting": {id}, "title": "{theirs}"}}"#);
        does("mira", "meetings.update", &args);
        app.shows(&theirs);
        go_back(&app);

        app.begins(Kind::Row, "Calendar").tap();
        let row = app.begins(Kind::Row, &theirs);
        row.wait();
        does(
            "mira",
            "meetings.cancel",
            &format!(r#"{{"meeting": {id}}}"#),
        );
        until("the calendar is without the meeting", || !row.is_there());
        // The screen itself is still there.
        app.begins(Kind::Row, "Show").wait();
        go_back(&app);
    });
}

/// Theo may plan one. What is filled in is there again after the app was ended.
pub fn plans() {
    with_sections(|| {
        let title = once("Packing");
        let name = once("Hosts");
        let args = format!(r#"{{"name": "{name}", "permissions": "{SCHEDULE_CALLS}"}}"#);
        let role = does("mira", "access.create_role", &args);
        let args = format!(r#"{{"user": "@theo", "role": {role}}}"#);
        does("mira", "access.assign_role", &args);
        let app = lists();
        app.begins(Kind::Row, "Meetings").tap();
        app.element(Kind::Button, "Plan a meeting").tap();
        app.element(Kind::Area, "Title").tap();
        if !leaves_out("type") {
            app.types(&title);
        }
        app.element(Kind::Button, "Plan it").wait();

        // It opens where they were.
        let app = open();
        let field = app.element(Kind::Area, "Title");
        until("the title is there again", || field.text() == title);
        // “People can join” is another row.
        app.begins(Kind::Row, "People, ").tap();
        app.begins(Kind::Row, "Mira Solen").tap();
        app.back();
        app.element(Kind::Button, "Plan it").tap();
        app.shows("The meeting is planned.");
        app.shows(&title);
        go_back(&app);
        // Nobody finds an old draft next time.
        app.begins(Kind::Row, "Meetings").tap();
        app.element(Kind::Button, "Plan a meeting").wait();
        go_back(&app);
    });
}
