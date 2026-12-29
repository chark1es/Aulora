//! Changes that replace more than what somebody chose, such as a whole list. They ask the
//! server first how things are now, or somebody else's change of the last minutes would be lost.

use aulora_account::{Accounts, Now};
use aulora_api::{
    Command, Id, Query,
    access::{BlockUsers, GetOverrides, Scope},
    bots::{File, GetSource, SaveFiles},
};

use crate::{
    Field, Page, Settings, Step,
    acts::Act,
    bot::{BAD_PATH, is_path},
    kept_out,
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
        if self.is_doing(&page, BlockUsers::NAME) {
            return self.refuse(accounts, &page, WAIT, now);
        }
        let scope = Scope::Channel(channel.clone());
        let (channel, user) = (channel.clone(), user.clone());
        let same = format!("{user} {out}");
        let act = Act::after(
            &page,
            BlockUsers::NAME,
            same,
            GetOverrides { scope },
            move |page, came| {
                let overrides: <GetOverrides as Query>::Output = came.read().ok_or(UNREADABLE)?;
                let mut users = kept_out(&overrides);
                if users.contains(&user) == out {
                    return Ok(None);
                }
                if out {
                    users.push(user.clone());
                } else {
                    users.retain(|other| *other != user);
                }
                let channel = channel.clone();
                Ok(Some(Act::command(page, BlockUsers { channel, users })))
            },
        );
        self.start(accounts, vec![act], now)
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
