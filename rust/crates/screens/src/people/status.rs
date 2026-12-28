//! One's own status: what others see, and a few words about it.

use aulora_account::{Account, Do, Now};
use aulora_api::people::{Choice, GetStatus, SetStatus, SetStatusText};
use aulora_settings::{Field, Page, Settings, words};

use super::{Act, action, time};
use crate::{
    Client, Numbers,
    asking::{self, Pick},
    paper::Paper,
    rows::List,
    view::{Action, Shape, Sign, View},
};

const MINUTE: i64 = 60_000;
const KEEPS: [(&str, Option<i64>); 5] = [
    ("Until I change it", None),
    ("30 minutes", Some(30 * MINUTE)),
    ("1 hour", Some(60 * MINUTE)),
    ("4 hours", Some(240 * MINUTE)),
    ("1 day", Some(1440 * MINUTE)),
];
const FIRST: &str = "Save a few words first. Then choose how long they stay.";

fn about(choice: Choice) -> &'static str {
    match choice {
        Choice::Automatic => "Online while you use Aulora, and away after a while",
        Choice::Idle => "Until you change it",
        Choice::Dnd => "Others see it, and Aulora stays quiet",
        Choice::Invisible => "You still get everything",
    }
}

pub(super) fn view(
    account: &Account,
    numbers: &mut Numbers,
    settings: &Settings,
    now: Now,
) -> View {
    let number = account.number;
    let seen = settings.answer(&GetStatus {});
    let mut list = List::new(account, numbers, "status".into());
    if let Some(own) = seen.value {
        let text = own.presence.text.as_ref();
        let text = text.filter(|text| text.until.is_none_or(|until| until > time(account, now)));
        if let Some(text) = text {
            let options = KEEPS.iter().map(|(label, time)| {
                let is_now = time.is_none() && text.until.is_none();
                asking::Choice::new(*label, is_now, action(number, Act::StatusFor(*time)))
            });
            let pick = Pick {
                title: "Take the words away".to_owned(),
                text: None,
                options: options.collect(),
            };
            let detail = if text.until.is_some() {
                "They go by themselves"
            } else {
                "They stay until you change them"
            };
            let pick = Action::Pick(number, Box::new(pick));
            let row = list.tap("until", "How long they stay", detail, pick, "Choose");
            row.at = text.until;
        }
        list.heading("Show me as");
        for choice in words::CHOICES {
            let label = words::choice(choice);
            let act = action(number, Act::Status(choice));
            let row = list.tap(label, label, about(choice), act, "Choose");
            row.check = Some(own.choice == choice);
            row.sign = Sign::One;
        }
    }
    let problem = settings.problem(&Page::Profile).or(seen.problem);
    let status = if let Some(problem) = problem {
        Some(problem.to_owned())
    } else if seen.value.is_none() {
        Some("Loading…".to_owned())
    } else if seen.old {
        Some("You’re offline, so this can be old.".to_owned())
    } else {
        None
    };
    let paper = Paper::Setting(Page::Profile, vec![Field::Status]);
    View {
        shape: Shape {
            title: "Status".to_owned(),
            goes_back: true,
            paper: Some((number, paper)),
            ..Shape::default()
        },
        status,
        busy: false,
        rows: list.rows,
    }
}

impl Client {
    pub(super) fn set_status(&mut self, account: u64, choice: Choice, now: Now) -> Vec<Do> {
        self.with_settings(account, now, |settings, accounts, now| {
            settings.change(accounts, &Page::Profile, SetStatus { choice }, now)
        })
    }

    /// The words that others see now stay for this long.
    pub(super) fn keep_status_for(
        &mut self,
        account: u64,
        duration: Option<i64>,
        now: Now,
    ) -> Vec<Do> {
        let settings = self.sections.setting.of(account);
        let own = settings.and_then(|settings| settings.answer(&GetStatus {}).value);
        let text = own.and_then(|own| Some(own.presence.text.as_ref()?.text.clone()));
        let time = self.accounts.account(account).map(|own| time(own, now));
        let (Some(text), Some(time)) = (text, time) else {
            self.tell(FIRST);
            return vec![];
        };
        let command = SetStatusText {
            text: Some(text),
            until: duration.map(|duration| time + duration),
        };
        self.with_settings(account, now, |settings, accounts, now| {
            settings.change(accounts, &Page::Profile, command, now)
        })
    }
}
