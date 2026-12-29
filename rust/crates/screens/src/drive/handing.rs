//! Before a picture, a film or a sound of Drive leaves Aulora. Drive keeps files as they are, so one
//! can say where it was made. [`Helper`](crate::chores::Helper) looks at what this phone has loaded, keeps it
//! back, and waits for the answer. The file in Drive stays as it is in any case.

use aulora_account::{Do, Now};
use aulora_drive::Take;

use super::{Act, Desk, Pane, action};
use crate::{
    Client,
    files::Chore,
    sections::Outcome,
    view::{Action, Button, Shape, View},
};

const TELLS: &str = "This file says where it was made, and whoever gets it can read that. Without the place, it \
                     doesn’t name the camera or the time either. The file in Drive stays as it is.";
const UNSURE: &str = "This file may say where it was made, and Aulora can’t take that out safely. Whoever gets \
                      it may be able to read it.";

/// On an iPhone the system's sheet comes next, which offers other apps. Android puts the file into
/// its Downloads.
pub(super) fn question(account: u64, desk: &Desk, load: u64, is_iphone: bool) -> View {
    let (title, clean, as_it_is) = if is_iphone {
        (
            "Before you share it",
            "Share without the place",
            "Share as it is",
        )
    } else {
        (
            "Before you save it",
            "Save without the place",
            "Save as it is",
        )
    };
    let can_clean = desk.handing.get(&load).copied();
    let button = |label: &str, take: Take| {
        let answer = action(account, Act::Hand(load, take));
        Button::other(answer, label)
    };
    let mut buttons = vec![];
    if let Some(can_clean) = can_clean {
        buttons.extend(can_clean.then(|| button(clean, Take::Clean)));
        buttons.push(button(as_it_is, Take::AsItIs));
        buttons.push(Button::other(Action::Back, "Cancel"));
    }
    let text = can_clean.map(|can_clean| if can_clean { TELLS } else { UNSURE });
    View {
        shape: Shape {
            title: title.to_owned(),
            text: text.map(str::to_owned),
            buttons,
            goes_back: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

impl Desk {
    fn asks_to_hand(&mut self, load: u64, can_clean: bool) -> Outcome {
        self.handing.insert(load, can_clean);
        let mut out = Outcome::default();
        let question = crate::Pane::Drive(Pane::Handing(load));
        out.opens.push((self.number, question));
        out
    }

    /// Somebody has answered, or gone away from the question. Nothing if nobody was asked.
    pub(super) fn hand(&mut self, load: u64, take: Take) -> Option<Chore> {
        self.handing.remove(&load)?;
        let account = self.number;
        Some(Chore::Hand {
            account,
            load,
            take,
        })
    }
}

impl Client {
    /// [`Helper`](crate::chores::Helper) keeps a loaded file back, because it says where it was
    /// taken: [`Done::Holds`](crate::chores::Done::Holds). Somebody is asked now, and the answer
    /// is a [`Chore::Hand`].
    pub fn ask_before_handing(
        &mut self,
        account: u64,
        load: u64,
        can_clean: bool,
        now: Now,
    ) -> Vec<Do> {
        // It only said that the file is being loaded.
        self.notice = None;
        let mut out = self.with_desk(account, |desk, _| desk.asks_to_hand(load, can_clean));
        self.settled(&mut out, now);
        out
    }

    pub(super) fn hand(&mut self, account: u64, load: u64, take: Take) -> Vec<Do> {
        let desk = self.sections.drive.of_mut(account);
        // Before the screen closes, so that nobody takes that for a no.
        let chore = desk.and_then(|desk| desk.hand(load, take));
        self.rooms.chores.extend(chore);
        let shown = crate::Pane::Drive(Pane::Handing(load));
        self.panes.cut_in(&account, |pane| *pane == shown);
        if take == Take::Clean {
            self.tell("Making a copy without the place…");
        }
        vec![]
    }
}
