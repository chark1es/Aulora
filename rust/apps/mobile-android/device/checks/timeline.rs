//! A RecyclerView with 10,000 messages.

use std::collections::BTreeSet;

use super::ensure;
use crate::phone::{
    ACTION_FOCUS, ACTION_SCROLL_BACKWARD, ACTION_SCROLL_FORWARD, Node, Outcome, Phone,
};

const LOADED: i32 = 10_000;
/// How many older messages arrive at once.
const PAGE: i32 = 100;

fn open(phone: &Phone) -> Outcome {
    phone.fresh(&format!("--ei archive {LOADED}"))?;
    phone.open_conversation("#design-review")?;
    let rows = phone.list()?.rows.unwrap_or(0);
    ensure!(rows >= LOADED, "the list has only {rows} rows");
    Ok(())
}

pub fn recycles(phone: &Phone) -> Outcome {
    open(phone)?;
    let newest = phone.settled()?;
    let last = newest.last().map_or("", Node::label);
    ensure!(
        last.starts_with("Nina Vale: Done!"),
        "it opened at “{last}” instead of the newest message"
    );
    let mut heights = BTreeSet::new();
    for _ in 0..40 {
        // The first and last rows can be cut off by the edge of the list.
        let rows = phone.rows()?;
        for row in rows.iter().skip(1).rev().skip(1) {
            heights.insert(row.bounds.height());
        }
        ensure!(
            phone.scroll(ACTION_SCROLL_BACKWARD)?,
            "it stopped scrolling"
        );
    }
    ensure!(heights.len() >= 4, "only these heights: {heights:?}");
    let made = phone.counter("rows_made")?;
    let bound = phone.counter("rows_bound")?;
    let recycled = phone.counter("rows_recycled")?;
    ensure!(
        bound >= 200 && recycled >= 100 && made * 4 <= bound,
        "{made} rows were made for {bound} messages, and {recycled} given back"
    );
    Ok(())
}

pub fn prepends(phone: &Phone) -> Outcome {
    open(phone)?;
    let before = phone.list()?.rows.unwrap_or(0);
    ensure!(phone.counter("pages")? == 0, "older messages came unasked");
    // Close enough to the top to ask for more. The fixture numbers messages from
    // the newest, so row 5 is the sixth oldest.
    let wanted = format!("#{} ", LOADED - 5);
    phone.scroll_to(5)?;
    phone.until_counter("pages", |pages| pages == 1)?;
    let list = phone.until("longer list", 10, || {
        let list = phone.list()?;
        Ok((list.rows == Some(before + PAGE)).then_some(list))
    })?;
    let rows = phone.settled()?;
    let first = rows.first().ok_or("no rows")?;
    ensure!(
        first.label().contains(&wanted) && first.bounds.top == list.bounds.top,
        "{wanted}moved. First is “{}” at {:?} in {:?}",
        first.label(),
        first.bounds,
        list.bounds
    );
    ensure!(
        first.row == Some(PAGE + 5),
        "the row says it is at {:?}",
        first.row
    );
    // And again with the finger-like scroll that usually leads there.
    for _ in 0..60 {
        if phone.counter("pages")? >= 2 {
            return Ok(());
        }
        phone.scroll(ACTION_SCROLL_BACKWARD)?;
    }
    Err("scrolling to the top loaded nothing".into())
}

/// The Edit button of a message, and not only its row, gets the focus back.
pub fn keeps_focus_in_a_row(phone: &Phone) -> Outcome {
    open(phone)?;
    phone.set_text("Message", "Mine")?;
    phone.press("Send")?;
    phone.find("Edit message")?;
    phone.do_to("Edit message", ACTION_FOCUS)?;
    let on_edit = || -> Outcome<bool> {
        let nodes = phone.app()?;
        Ok(nodes
            .iter()
            .any(|n| n.focused && n.label() == "Edit message"))
    };
    ensure!(on_edit()?, "the button didn’t take the focus");
    let recycled = phone.counter("rows_recycled")?;
    for _ in 0..60 {
        if !phone.shows("Edit message")? && phone.counter("rows_recycled")? > recycled {
            break;
        }
        phone.scroll(ACTION_SCROLL_BACKWARD)?;
    }
    ensure!(!phone.shows("Edit message")?, "the button never left");
    for _ in 0..60 {
        if phone.shows("Edit message")? {
            break;
        }
        phone.scroll(ACTION_SCROLL_FORWARD)?;
    }
    phone.until("focus on the Edit button", 5, || {
        Ok(on_edit()?.then_some(()))
    })
}

/// Someone who reads the middle of a message that is taller than the screen, at the end
/// of a conversation, is still there after a rotation.
pub fn keeps_the_place_in_a_tall_row(phone: &Phone) -> Outcome {
    phone.fresh("")?;
    phone.open_conversation("#general")?;
    let tall: Vec<String> = (1..=120).map(|line| format!("line {line}")).collect();
    phone.set_text("Message", &tall.join("\n"))?;
    phone.press("Send")?;
    phone.settled()?;
    // How much of the last row is below the list. A node ends where the list does, so
    // this is told by whether the list can still go down.
    let can_go = |action| -> Outcome<bool> { Ok(phone.list()?.can(action)) };
    ensure!(!can_go(ACTION_SCROLL_FORWARD)?, "it didn’t go to the end");
    phone.scroll(ACTION_SCROLL_BACKWARD)?;
    ensure!(
        can_go(ACTION_SCROLL_FORWARD)?,
        "the message isn’t tall enough"
    );
    for turns in [1, 0] {
        phone.rotate(turns)?;
        phone.settled()?;
        ensure!(
            can_go(ACTION_SCROLL_FORWARD)?,
            "turn {turns} jumped to the end of the message"
        );
    }
    Ok(())
}

pub fn keeps_focus(phone: &Phone) -> Outcome {
    open(phone)?;
    // Near enough to the top that going up also loads older messages.
    phone.scroll_to(40)?;
    let rows = phone.settled()?;
    let row = rows.get(rows.len() / 2).ok_or("no rows")?;
    let label = row.label().to_owned();
    phone.do_to(&label, ACTION_FOCUS)?;
    let focused = || -> Outcome<Option<String>> {
        let nodes = phone.app()?;
        let node = nodes.iter().find(|node| node.focused);
        Ok(node.map(|node| node.label().to_owned()))
    };
    // One look, because a second one for the message could see something else.
    let now = focused()?;
    ensure!(
        now.as_ref() == Some(&label),
        "right after moving it, focus is on {now:?} and not on {label:?}"
    );
    let recycled = phone.counter("rows_recycled")?;
    for _ in 0..60 {
        if phone.counter("pages")? >= 1 {
            break;
        }
        phone.scroll(ACTION_SCROLL_BACKWARD)?;
    }
    ensure!(phone.counter("pages")? >= 1, "nothing older was loaded");
    ensure!(!phone.shows(&label)?, "the focused row never left");
    ensure!(
        phone.counter("rows_recycled")? > recycled,
        "no row was recycled"
    );
    let parked = focused()?;
    ensure!(
        parked.as_deref() == Some("Messages"),
        "focus went to {parked:?} instead of waiting in the list"
    );
    for _ in 0..60 {
        if phone.shows(&label)? {
            break;
        }
        phone.scroll(ACTION_SCROLL_FORWARD)?;
    }
    phone.until("focus on the row it started from", 5, || {
        Ok((focused()?.as_ref() == Some(&label)).then_some(()))
    })
}
