//! The page's own connection and lists, as the rules want to see them. The rules ask for
//! references, and signals give none, so this holds a copy that is made again when something
//! has changed.
use crate::{engine, start::begun};
use aulora_account::{Do, Now, Standing, Told};
use aulora_api::{
    Id,
    access::{Channel, Me},
    chat::Unread,
};
use aulora_api_client::Reader;
use aulora_client_chat::ById;
use aulora_client_notices::{Host, Known, Roster};
use aulora_web_client::{Link, new_id};
use aulora_web_shell::Shell;
use aulora_web_workspace::{Standing as Here, Workspace, workspace};
use leptos::{prelude::*, task::spawn_local};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

thread_local! {
    /// The commands of the rules that are on their way.
    static SENT: RefCell<Vec<Id>> = const { RefCell::new(vec![]) };
}

/// Whether the rules sent this command, whose answer is here. They hear of nobody else's:
/// after each piece of news they go over every channel, and a board or an import can send
/// hundreds of commands.
pub(crate) fn is_answered(op: &Id) -> bool {
    SENT.with_borrow_mut(|sent| {
        let at = sent.iter().position(|own| own == op);
        at.map(|at| sent.swap_remove(at)).is_some()
    })
}

/// What a name is until it is known.
const UNKNOWN: &str = "…";

pub(crate) struct Page {
    shell: Shell,
    /// Another one for each account that signs in here, so that nothing of the last one stays.
    number: u64,
    user: Option<Id>,
    host: String,
    /// The server has said its time.
    met: bool,
    online: bool,
    tickets: u64,
    unread: ById<Unread>,
    lists: Lists,
    stale: bool,
}

pub(crate) struct Lists {
    workspace: Workspace,
    name: Option<String>,
    standing: Standing,
    me: Option<Me>,
    channels: ById<Channel>,
    hidden: BTreeSet<Id>,
    names: BTreeMap<Id, String>,
    renamed: u64,
    /// Whose names are wanted. An effect of the engine keeps `names` current.
    wanted: RwSignal<BTreeSet<Id>>,
}

impl Page {
    pub fn new(shell: Shell, wanted: RwSignal<BTreeSet<Id>>) -> Self {
        Self {
            shell,
            number: 0,
            user: None,
            host: window().location().host().unwrap_or_default(),
            met: false,
            online: false,
            tickets: 0,
            unread: ById::new(),
            lists: Lists {
                workspace: workspace(),
                name: None,
                standing: Standing::Unknown,
                me: None,
                channels: ById::new(),
                hidden: BTreeSet::new(),
                names: BTreeMap::new(),
                renamed: 0,
                wanted,
            },
            stale: true,
        }
    }

    /// Someone signed in, or out.
    pub fn enter(&mut self, user: Option<Id>) {
        if self.user == user {
            return;
        }
        self.number += 1;
        self.user = user;
        self.met = false;
        SENT.with_borrow_mut(Vec::clear);
        self.lists.names.clear();
        self.lists.wanted.set(BTreeSet::new());
        self.stale = true;
    }

    /// Nothing while nobody is signed in.
    pub fn number(&self) -> Option<u64> {
        self.user.as_ref().map(|_| self.number)
    }

    pub fn lists(&self) -> &Lists {
        &self.lists
    }

    pub fn spoil(&mut self) {
        self.stale = true;
    }

    pub fn learn_names(&mut self, names: BTreeMap<Id, String>) {
        if self.lists.names != names {
            self.lists.names = names;
            self.lists.renamed += 1;
        }
    }

    /// Copies what has changed. Call it before the rules get this.
    pub fn refresh(&mut self) {
        self.online = self.shell.link().get_untracked() == Link::Online;
        self.met |= self.online;
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let lists = &mut self.lists;
        let workspace = lists.workspace;
        lists.standing = match workspace.standing().get_untracked() {
            Here::Unknown => Standing::Unknown,
            Here::Member => Standing::Member,
            Here::Outside => Standing::Outside,
        };
        lists.name = workspace
            .about()
            .with_untracked(|about| about.as_ref().map(|about| about.name.clone()));
        lists.me = workspace.me().get_untracked();
        lists.channels = workspace.channels().get_untracked();
        lists.hidden = workspace.preferences().with_untracked(|all| {
            let hidden = all.values().filter(|own| own.hidden);
            hidden.map(|own| own.channel.clone()).collect()
        });
        let unread = begun().unread();
        self.unread = unread
            .map(|unread| unread.get_untracked())
            .unwrap_or_default();
    }
}

impl Lists {
    fn want(&self, person: &Id) {
        let new = |wanted: &BTreeSet<Id>| !wanted.contains(person);
        if self.wanted.with_untracked(new) {
            self.wanted.update(|wanted| {
                wanted.insert(person.clone());
            });
        }
    }

    pub fn channels(&self) -> impl Iterator<Item = &Channel> {
        self.channels.values()
    }

    pub fn title(&self, channel: &Channel) -> String {
        untrack(|| self.workspace.title(channel))
    }
}

/// This client carries out everything at once, so there is nothing left to do for anybody.
/// What comes of it reaches the rules through the engine, in order.
impl Host for Page {
    fn numbers(&self) -> Vec<u64> {
        self.number().into_iter().collect()
    }

    fn account(&self, number: u64) -> Option<&dyn Known> {
        (self.number() == Some(number)).then_some(self as &dyn Known)
    }

    fn ask_by_name(
        &mut self,
        number: u64,
        name: &'static str,
        args: Value,
    ) -> Option<(u64, Vec<Do>)> {
        self.account(number)?;
        self.tickets += 1;
        let (ticket, http) = (self.tickets, self.shell.http());
        spawn_local(async move {
            let answer = http.ask_by_name(name, &args).await;
            engine::tell(Told::Answer {
                number,
                ticket,
                answer: answer.map(|answer| answer.to_string()),
            });
        });
        Some((ticket, vec![]))
    }

    fn ask_names(&mut self, _: u64, people: Vec<Id>) -> Vec<Do> {
        for person in &people {
            self.lists.want(person);
        }
        vec![]
    }

    fn follow(
        &mut self,
        number: u64,
        stream: &str,
        from: Option<i64>,
        _: Now,
    ) -> Option<(Reader, Vec<Do>)> {
        self.account(number)?;
        let reader = self.shell.live().follow(stream, from)?;
        Some((reader, vec![]))
    }

    fn unfollow(&mut self, _: u64, reader: Reader, _: Now) -> Vec<Do> {
        self.shell.live().unfollow(reader);
        vec![]
    }

    fn change_by_name(
        &mut self,
        number: u64,
        name: &'static str,
        args: Value,
        _: Now,
    ) -> Option<(Id, Vec<Do>)> {
        self.account(number)?;
        let (op, live) = (new_id(), self.shell.live());
        let own = op.clone();
        SENT.with_borrow_mut(|sent| sent.push(op.clone()));
        // The engine hears the answer with the other news.
        spawn_local(async move {
            let _ = live.send(own, name, args).await;
        });
        Some((op, vec![]))
    }
}

impl Known for Page {
    fn user(&self) -> &Id {
        self.user.as_ref().expect("only `account` gives this out")
    }

    fn host(&self) -> &str {
        &self.host
    }

    fn name(&self) -> &str {
        self.lists.name.as_deref().unwrap_or(&self.host)
    }

    fn is_online(&self) -> bool {
        self.online
    }

    fn server_time(&self, _: u64) -> Option<i64> {
        self.met.then(|| self.shell.live().server_time())
    }

    fn unread(&self, channel: &Id) -> Option<&Unread> {
        self.unread.get(channel)
    }

    fn lists(&self) -> &dyn Roster {
        &self.lists
    }
}

impl Roster for Lists {
    fn standing(&self) -> Standing {
        self.standing
    }

    fn me(&self) -> Option<&Me> {
        self.me.as_ref()
    }

    fn channel(&self, id: &Id) -> Option<&Channel> {
        self.channels.get(id)
    }

    fn channels(&self) -> Box<dyn Iterator<Item = &Channel> + '_> {
        Box::new(self.channels.values())
    }

    fn is_hidden(&self, channel: &Id) -> bool {
        self.hidden.contains(channel)
    }

    fn title(&self, channel: &Channel) -> String {
        Self::title(self, channel)
    }

    fn called(&self, person: &Id) -> &str {
        self.want(person);
        self.names.get(person).map_or(UNKNOWN, String::as_str)
    }

    fn renamed(&self) -> u64 {
        self.renamed
    }
}
