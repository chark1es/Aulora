//! Changes that must take nothing away from what somebody else did in the last minutes. They say
//! only what is different, or ask the server first how things are now.

use aulora_account::{Accounts, Now};
use aulora_api::{
    Command, Id, Query,
    access::BlockUsers,
    bots::{File, GetSource, SaveFiles},
};

use crate::{
    Field, Page, Settings, Step,
    acts::Act,
    bot::{BAD_PATH, is_path},
    making::UNREADABLE,
};

pub(crate) const WAIT: &str = "Wait until the last change here is done.";
const UNSAVED: &str = "Save your changes of this file first, or take them back.";
const TAKEN: &str = "A file with that name is there already.";
const GONE: &str = "That file isn’t there any more.";

impl Settings {
    /// Keeps someone out of a channel whatever their roles allow, or lets them in again.
    pub fn keep_out(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        user: &Id,
        out: bool,
        now: Now,
    ) -> Step {
        let page = Page::Channel(channel.clone());
        let (block, unblock) = match out {
            true => (vec![user.clone()], vec![]),
            false => (vec![], vec![user.clone()]),
        };
        let command = BlockUsers {
            channel: channel.clone(),
            block,
            unblock,
        };
        self.start(accounts, vec![Act::command(&page, command)], now)
    }

    /// A new and empty file of a bot.
    pub fn add_file(&mut self, accounts: &mut Accounts, bot: &Id, path: &str, now: Now) -> Step {
        self.place_file(accounts, bot, None, path, now)
    }

    /// Gives a file of a bot another path. It makes one new revision.
    pub fn rename_file(
        &mut self,
        accounts: &mut Accounts,
        bot: &Id,
        from: &str,
        to: &str,
        now: Now,
    ) -> Step {
        let page = Page::Bot(bot.clone());
        if self.changed(&page).contains(&Field::File(from.to_owned())) {
            return self.refuse(accounts, &page, UNSAVED, now);
        }
        self.place_file(accounts, bot, Some(from), to, now)
    }

    fn place_file(
        &mut self,
        accounts: &mut Accounts,
        bot: &Id,
        from: Option<&str>,
        to: &str,
        now: Now,
    ) -> Step {
        let page = Page::Bot(bot.clone());
        if !is_path(to) {
            return self.refuse(accounts, &page, BAD_PATH, now);
        }
        let question = GetSource {
            bot: bot.clone(),
            revision: None,
        };
        let same = format!("{from:?} {to}");
        let (bot, from, to) = (bot.clone(), from.map(str::to_owned), to.to_owned());
        let act = Act::after(&page, SaveFiles::NAME, same, question, move |page, came| {
            let source: <GetSource as Query>::Output = came.read().ok_or(UNREADABLE)?;
            let find = |path: &str| source.files.iter().find(|file| file.path == path);
            if find(&to).is_some() {
                return Err(TAKEN);
            }
            let content = match &from {
                Some(from) => find(from).ok_or(GONE)?.content.clone(),
                None => String::new(),
            };
            let command = SaveFiles {
                bot: bot.clone(),
                files: vec![File {
                    path: to.clone(),
                    content,
                }],
                delete: from.iter().cloned().collect(),
                language: None,
                base: Some(source.revision.revision),
            };
            Ok(Some(Act::command(page, command)))
        });
        self.start(accounts, vec![act], now)
    }
}
