//! People for the window's Jump, also those that one has no conversation with. The server knows
//! them all, so this asks it once someone stops typing.

use std::{cell::RefCell, rc::Rc, time::Duration};

use aulora_api::people::{Directory, Section};
use aulora_feature::account;
use aulora_people::name;
use aulora_workspace::Route;
use gpui::{App, SharedString, Task};

use crate::person;

const REST: Duration = Duration::from_millis(200);
/// With fewer letters nearly everybody would fit.
const SHORTEST: usize = 2;
/// Whoever isn't among so many is found with one more letter.
const MOST: usize = 10;

#[derive(Default)]
struct Found {
    server: String,
    phrase: String,
    rows: Vec<(SharedString, Route)>,
    asks: Option<Task<()>>,
}

/// What was looked for last. Nobody has two hands to jump with.
#[derive(Clone, Default)]
pub struct Jump(Rc<RefCell<Found>>);

impl Jump {
    pub fn rows(&self, server: &str) -> Vec<(SharedString, Route)> {
        let found = self.0.borrow();
        let rows = found.rows.iter().filter(|_| found.server == server);
        rows.cloned().collect()
    }

    pub fn look(&self, server: &str, phrase: &str, cx: &mut App) {
        let phrase = phrase.trim();
        {
            let found = self.0.borrow();
            if found.server == server && found.phrase == phrase {
                return;
            }
        }
        let found = Found {
            server: server.to_owned(),
            phrase: phrase.to_owned(),
            ..Found::default()
        };
        // This also ends the question before, whose answer is for nobody any more.
        self.0.replace(found);
        if phrase.chars().count() < SHORTEST {
            return;
        }
        let question = Directory {
            section: Section::All,
            search: Some(phrase.to_owned()),
            after: None,
        };
        let (found, server) = (Rc::downgrade(&self.0), server.to_owned());
        let asks = cx.spawn(async move |cx| {
            cx.background_executor().timer(REST).await;
            let asked = cx.update(|cx| Some(account(&server, cx)?.ask(&question, cx)));
            let Some(asked) = asked else { return };
            // Without an answer, Jump has everything that it had before.
            let Ok(page) = asked.await else { return };
            let people = page.items.iter().take(MOST);
            let rows = people.filter_map(|one| {
                let label = format!("Profile of {}", name(one));
                Some((label.into(), person(&one.user)?))
            });
            let rows = rows.collect();
            if let Some(found) = found.upgrade() {
                found.borrow_mut().rows = rows;
                cx.update(App::refresh_windows);
            }
        });
        self.0.borrow_mut().asks = Some(asks);
    }
}
