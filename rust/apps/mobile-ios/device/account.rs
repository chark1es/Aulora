//! One's own account with the real server: where someone is signed in, the question before the end
//! of an account, and signing out, which leaves nothing on the phone.

use crate::{
    check::{ADDRESS, open},
    phone::{App, Kind},
    server::{Audits, leaves_out, lists, way_back},
};

fn account() -> App {
    let app = lists();
    app.element(Kind::Button, "Account").tap();
    app.begins(Kind::Row, "Devices").wait();
    app
}

/// Everyone can read these pages, and nobody deletes anything with one tap.
pub fn looks() {
    let mut audits = Audits::default();
    let app = account();
    audits.look(&app, "account");
    if !leaves_out("devices") {
        app.begins(Kind::Row, "Devices").tap();
    }
    app.contains(Kind::Row, "This phone").wait();
    audits.look(&app, "devices");
    way_back(&app).tap();

    app.begins(Kind::Row, "Delete account").tap();
    app.shows("Delete your account?");
    audits.look(&app, "delete-account");
    app.element(Kind::Button, "Cancel").tap();
    app.begins(Kind::Row, "Licences").tap();
    app.begins(Kind::Row, "a").wait();
    audits.look(&app, "licences");
    audits.end();
}

/// `prove.sh` runs it after all others, because they need someone who is signed in.
pub fn signs_out() {
    let app = account();
    app.element(Kind::Button, "Sign out").tap();
    app.shows("Sign out of Ridgeline?");
    if !leaves_out("sign out") {
        app.element(Kind::Button, "Sign out").tap();
    }
    app.element(Kind::Field, ADDRESS).wait();
    let app = open();
    app.element(Kind::Field, ADDRESS).wait();
    let left = app.contains(Kind::Text, "Ridgeline");
    assert!(!left.is_there(), "the workspace is still there");
}
