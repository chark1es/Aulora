//! Every control has a name, a role, a state and an action, and room to touch.

use super::ensure;
use crate::phone::{ACTION_CLICK, ACTION_LONG_CLICK, ACTION_SET_TEXT, Node, Outcome, Phone};

pub const BUTTON: &str = "android.widget.Button";
/// What a screen reader can say of something that takes a tap.
const ROLES: [&str; 4] = [
    BUTTON,
    "android.widget.CheckBox",
    "android.widget.RadioButton",
    "android.widget.Switch",
];
const FIELD: &str = "android.widget.EditText";
/// Android's minimum touch target, in dp.
const TARGET: f32 = 48.;

/// Checks every control on the screen, which must include `expected`.
pub fn audit(phone: &Phone, screen: &str, expected: &[(&str, &str)]) -> Outcome {
    for (label, _) in expected {
        phone.find_start(label)?;
    }
    phone.settled_or_empty()?;
    let least = (TARGET * phone.density()?).floor() as i32;
    let nodes = phone.app()?;
    let scrolls = |node: &&Node| node.is_list() || node.class == "android.widget.ScrollView";
    let pages: Vec<&Node> = nodes.iter().filter(scrolls).collect();
    let lines: Vec<&Node> = nodes
        .iter()
        .filter(|node| node.class.ends_with("HorizontalScrollView"))
        .collect();
    // A row that is partly scrolled away reports only what is in view, in a list as on a page
    // with fields, and so does a button in a line that scrolls sideways.
    let cut = |node: &Node| {
        let above = pages.iter().any(|page| {
            page.bounds.contains(node.bounds)
                && (node.bounds.top <= page.bounds.top || node.bounds.bottom >= page.bounds.bottom)
        });
        let beside = lines.iter().any(|line| {
            line.bounds.contains(node.bounds)
                && (node.bounds.left <= line.bounds.left || node.bounds.right >= line.bounds.right)
        });
        above || beside
    };
    let controls: Vec<&Node> = nodes
        .iter()
        .filter(|node| node.clickable || node.long_clickable || node.editable || node.focusable)
        .collect();
    let mut problems = Vec::new();
    for node in &controls {
        let mut problem = |what: &str| {
            problems.push(format!(
                "{what}: “{}” {} {:?}",
                node.label(),
                node.class,
                node.bounds
            ));
        };
        if node.label().is_empty() && !node.class.ends_with("ScrollView") {
            problem("no name");
        }
        if !node.enabled {
            problem("disabled");
        }
        if node.clickable {
            if node.class != FIELD && !ROLES.contains(&node.class.as_str()) {
                problem("no role");
            }
            if !node.can(ACTION_CLICK) {
                problem("no click action");
            }
            if !cut(node) && (node.bounds.width() < least || node.bounds.height() < least) {
                problem("too small to touch");
            }
        }
        if node.long_clickable && node.class == BUTTON && !node.can(ACTION_LONG_CLICK) {
            problem("no long click action");
        }
        if node.editable && !node.can(ACTION_SET_TEXT) {
            problem("no way to set its text");
        }
    }
    let clickable: Vec<&&Node> = controls.iter().filter(|node| node.clickable).collect();
    for (index, one) in clickable.iter().enumerate() {
        for other in &clickable[index + 1..] {
            // The Edit button is inside its message.
            let nested = one.bounds.contains(other.bounds) || other.bounds.contains(one.bounds);
            if !nested && one.bounds.overlaps(other.bounds) {
                problems.push(format!("“{}” overlaps “{}”", one.label(), other.label()));
            }
        }
    }
    for (label, role) in expected {
        let found = controls
            .iter()
            .any(|node| node.label().starts_with(label) && node.class == *role);
        if !found {
            problems.push(format!("no {role} called “{label}”"));
        }
    }
    if !nodes.iter().any(|node| node.heading) {
        problems.push("no heading".into());
    }
    ensure!(problems.is_empty(), "{screen}: {}", problems.join("; "));
    Ok(())
}

/// The label that a screen reader reads for an action.
fn names(node: &Node, action: i32) -> &str {
    let mut actions = node.actions.iter();
    actions
        .find(|(id, label)| *id == action && !label.is_empty())
        .map_or("", |(_, label)| label)
}

fn every_screen(phone: &Phone) -> Outcome {
    let row = phone.find_start("#general: ")?;
    ensure!(
        names(&row, ACTION_CLICK) == "Open" && row.row.is_some(),
        "a conversation’s action is called “{}”",
        names(&row, ACTION_CLICK)
    );
    let directory = [("Audio", BUTTON), ("Search", FIELD), ("#general: ", BUTTON)];
    audit(phone, "directory", &directory)?;

    // A search that finds more than one message.
    set_text(phone, "Search", "maps")?;
    let search = [("Clear search", BUTTON), ("#design-review: ", BUTTON)];
    audit(phone, "search", &search)?;
    phone.open_conversation("#design-review")?;
    let steps = [
        ("Back", BUTTON),
        ("Older match", BUTTON),
        ("Newer match", BUTTON),
        ("Search result. Theo Park: ", BUTTON),
        ("Message", FIELD),
        ("Send", BUTTON),
    ];
    audit(phone, "search result", &steps)?;
    phone.find("Match 2 of 2")?;
    phone.press("Older match")?;
    phone.find("Match 1 of 2")?;

    // A reply.
    let message = phone.find_start("Search result. ")?;
    ensure!(
        names(&message, ACTION_CLICK) == "Reply"
            && names(&message, ACTION_LONG_CLICK) == "Copy message",
        "a message’s actions are {:?}",
        message.actions
    );
    phone.press(message.label())?;
    let reply = [("Cancel reply", BUTTON), ("Message", FIELD)];
    audit(phone, "reply", &reply)?;
    phone.press("Cancel reply")?;

    // An edit, which needs a message of one's own.
    set_text(phone, "Message", "Mine")?;
    phone.press("Send")?;
    phone.find("Eli Rowan: Mine")?;
    audit(phone, "own message", &[("Edit message", BUTTON)])?;
    phone.press("Edit message")?;
    let editor = [("Cancel edit", BUTTON), ("Save", BUTTON), ("Mine", FIELD)];
    audit(phone, "edit", &editor)?;
    phone.press("Cancel edit")?;
    phone.press("Back")?;
    phone.press("Clear search")?;

    phone.press("Audio")?;
    audit(phone, "audio", &[("Back", BUTTON), ("Start", BUTTON)])?;
    phone.press("Back")
}

fn set_text(phone: &Phone, hint: &str, text: &str) -> Outcome {
    phone.set_text(hint, text)?;
    phone.until("typed text", 10, || {
        Ok(phone
            .app()?
            .iter()
            .any(|node| node.hint == hint && node.text == text)
            .then_some(()))
    })
}

pub fn normal(phone: &Phone) -> Outcome {
    phone.use_scripted_keyboard()?;
    phone.fresh("")?;
    every_screen(phone)?;
    phone.reopen("")?;
    phone.rotate(1)?;
    every_screen(phone).map_err(|error| format!("landscape: {error}"))
}

pub fn largest(phone: &Phone) -> Outcome {
    phone.use_scripted_keyboard()?;
    phone.fresh("")?;
    let small = phone.find_start("#general: ")?.bounds.height();
    phone.shell("settings put system font_scale 2.0")?;
    phone.until("larger rows", 15, || {
        let rows = phone.app()?;
        let row = rows.iter().find(|n| n.label().starts_with("#general: "));
        Ok(row.filter(|row| row.bounds.height() > small).map(|_| ()))
    })?;
    every_screen(phone)
}
