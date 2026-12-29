//! Files that someone adds from the phone, from the moment they are picked until `aulora-drive`
//! has them. Drive keeps an original as it is. So if others will read a picture that says where
//! it was taken, someone is asked first, and until then nothing of it leaves the phone.

use std::collections::BTreeMap;

use aulora_api::{Id, files::FilePlace};
use aulora_conversation::Picked;
use aulora_drive::{Doing, Finding, Source, Take, Telling};

use crate::files::Fetched;

/// The numbers of files in messages begin at one, and never get here.
const FIRST: u64 = 1 << 62;
/// The app gets so many files for Drive at once.
pub const MOST_AT_ONCE: usize = 50;

/// Where something goes that someone picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goes {
    /// It becomes a new file there.
    New(FilePlace),
    /// It becomes the next version of this file, over the one that they saw.
    Version(Id, i64),
}

/// Where a phone takes it from, if the system has more than one way for that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The system's own choice between them.
    Any,
    Photos,
    Camera,
    Documents,
}

#[derive(Debug)]
pub(super) enum State {
    /// The app is still getting it.
    Coming(Fetched),
    /// It is looked at, because others will read it.
    Looking(Picked),
    /// It waits for the others that were picked with it, or for an answer.
    Ready(Picked, Finding),
    /// The place is being taken out of the copy.
    Cleaning(Picked),
    Lost(String),
}

#[derive(Debug)]
pub(super) struct Item {
    pub goes: Goes,
    pub name: String,
    pub state: State,
}

/// Several files, and what has to be asked about them.
#[derive(Debug)]
struct Group {
    goes: Goes,
    files: Vec<u64>,
    telling: Telling,
}

/// What has to happen now.
#[derive(Debug, Default)]
pub(super) struct Settled {
    /// These can go to the server.
    pub goes: Vec<(Goes, Vec<Source>)>,
    /// Nobody needs these copies.
    pub frees: Vec<String>,
    /// These have to be cleaned.
    pub cleans: Vec<(u64, String)>,
    /// This question has to be asked.
    pub asks: Option<u64>,
}

#[derive(Default)]
pub(super) struct Adding {
    items: BTreeMap<u64, Item>,
    groups: BTreeMap<u64, Group>,
    last: u64,
}

pub(crate) fn is_file(number: u64) -> bool {
    number >= FIRST
}

fn source(picked: Picked) -> Source {
    Source {
        source: picked.source,
        name: picked.name,
        mime: picked.mime,
        size: picked.size,
        modified: picked.modified,
    }
}

impl Adding {
    fn number(&mut self) -> u64 {
        self.last += 1;
        FIRST + self.last
    }

    /// Whether the app gets as many files now as it may.
    pub fn is_full(&self) -> bool {
        let all = self.items.values();
        let coming = all.filter(|item| matches!(item.state, State::Coming(_)));
        coming.count() >= MOST_AT_ONCE
    }

    /// Someone picked a file, and the app gets it now. Nothing if there can only be one, or if
    /// this [is full](Self::is_full).
    pub fn add(&mut self, goes: &Goes, name: String) -> Option<u64> {
        let is_one = |item: &Item| item.goes == *goes && !matches!(item.state, State::Lost(_));
        let has_one = matches!(goes, Goes::Version(..)) && self.items.values().any(is_one);
        if has_one || self.is_full() {
            return None;
        }
        let number = self.number();
        let item = Item {
            goes: goes.clone(),
            name,
            state: State::Coming(Fetched::default()),
        };
        self.items.insert(number, item);
        Some(number)
    }

    pub fn items(&self) -> impl Iterator<Item = (u64, &Item)> {
        self.items.iter().map(|(number, item)| (*number, item))
    }

    pub fn get(&self, number: u64) -> Option<&Item> {
        self.items.get(&number)
    }

    /// Something is still being done here that ends with the app.
    pub fn is_busy(&self) -> bool {
        let mut all = self.items.values();
        all.any(|item| !matches!(item.state, State::Ready(..) | State::Lost(_)))
    }

    pub fn fetching(&mut self, number: u64, fetched: Fetched) {
        if let Some(item) = self.items.get_mut(&number)
            && let State::Coming(own) = &mut item.state
        {
            *own = fetched;
        }
    }

    /// The app has a copy. Gives it back if nobody wants the file any more. `is_read` says
    /// whether others will read it.
    pub fn picked(&mut self, number: u64, picked: Picked, is_read: bool) -> Result<(), String> {
        let Some(item) = self.items.get_mut(&number) else {
            return Err(picked.source);
        };
        item.name.clone_from(&picked.name);
        item.state = if is_read {
            State::Looking(picked)
        } else {
            State::Ready(picked, Finding::Nothing)
        };
        Ok(())
    }

    pub fn looked(&mut self, number: u64, finding: Finding) {
        let Some(item) = self.items.get_mut(&number) else {
            return;
        };
        if let State::Looking(picked) = &item.state {
            item.state = State::Ready(picked.clone(), finding);
        }
    }

    pub fn lost(&mut self, number: u64, why: String) {
        if let Some(item) = self.items.get_mut(&number) {
            item.state = State::Lost(why);
        }
    }

    /// Nobody wants this file any more. Returns its copy, if there is one yet.
    pub fn remove(&mut self, number: u64) -> Option<String> {
        match self.items.remove(&number)?.state {
            State::Looking(picked) | State::Ready(picked, _) | State::Cleaning(picked) => {
                Some(picked.source)
            }
            State::Coming(_) | State::Lost(_) => None,
        }
    }

    /// Whether the files for this place are all here, and what comes next then.
    pub fn settle(&mut self, goes: &Goes) -> Settled {
        let asked = |number: &u64| self.groups.values().any(|own| own.files.contains(number));
        let own = self.items.iter();
        let own = own.filter(|(number, item)| item.goes == *goes && !asked(number));
        let (mut files, mut findings) = (vec![], vec![]);
        for (number, item) in own {
            match &item.state {
                // What was picked together is one question.
                State::Coming(_) | State::Looking(_) => return Settled::default(),
                State::Ready(picked, finding) => {
                    files.push(*number);
                    findings.push((picked.name.clone(), *finding));
                }
                State::Cleaning(_) | State::Lost(_) => {}
            }
        }
        if files.is_empty() {
            return Settled::default();
        }
        let number = self.number();
        let group = Group {
            goes: goes.clone(),
            files,
            telling: Telling::new(findings, Doing::Add),
        };
        self.groups.insert(number, group);
        self.go_on(number)
    }

    /// What has to be answered.
    pub fn asks(&self, group: u64) -> Option<aulora_drive::Ask> {
        self.groups.get(&group)?.telling.ask()
    }

    pub fn questions(&self) -> Vec<u64> {
        self.groups.keys().copied().collect()
    }

    /// Without an answer nothing of it goes.
    pub fn answer(&mut self, group: u64, take: Option<Take>) -> Settled {
        if let Some(take) = take {
            if let Some(own) = self.groups.get_mut(&group) {
                own.telling.answer(take);
            }
            return self.go_on(group);
        }
        let files = self.groups.remove(&group).map(|own| own.files);
        let files = files.unwrap_or_default().into_iter();
        Settled {
            frees: files.filter_map(|file| self.remove(file)).collect(),
            ..Settled::default()
        }
    }

    fn go_on(&mut self, number: u64) -> Settled {
        let mut out = Settled::default();
        let Some(takes) = self.groups.get(&number).map(|own| own.telling.takes()) else {
            return out;
        };
        let Some(takes) = takes else {
            out.asks = Some(number);
            return out;
        };
        let Some(group) = self.groups.remove(&number) else {
            return out;
        };
        let mut sources = vec![];
        for (file, take) in group.files.into_iter().zip(takes) {
            let Some(item) = self.items.get_mut(&file) else {
                continue;
            };
            let State::Ready(picked, _) = &item.state else {
                continue;
            };
            let picked = picked.clone();
            match take {
                Take::Clean => {
                    out.cleans.push((file, picked.source.clone()));
                    item.state = State::Cleaning(picked);
                    continue;
                }
                Take::AsItIs => sources.push(source(picked)),
                Take::Leave => out.frees.push(picked.source),
            }
            self.items.remove(&file);
        }
        if !sources.is_empty() {
            out.goes.push((group.goes, sources));
        }
        out
    }

    /// The copy has no place any more, and this size. Or that didn't work, and then nothing of
    /// it goes.
    pub fn cleaned(&mut self, number: u64, size: Option<u64>) -> Settled {
        const UNCLEAN: &str = "The place couldn’t be taken out, so this file wasn’t added.";
        let mut out = Settled::default();
        let Some(item) = self.items.get_mut(&number) else {
            return out;
        };
        let State::Cleaning(picked) = &item.state else {
            return out;
        };
        let mut picked = picked.clone();
        let Some(size) = size else {
            out.frees.push(picked.source);
            item.state = State::Lost(UNCLEAN.to_owned());
            return out;
        };
        picked.size = size;
        out.goes.push((item.goes.clone(), vec![source(picked)]));
        self.items.remove(&number);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_client_clean::{Kind, Tells};

    const PLACE: Finding = Finding::Tells(
        Kind::Jpeg,
        Tells {
            place: true,
            camera: false,
        },
    );

    fn channel() -> Goes {
        Goes::New(FilePlace::Channel(Id::new("general").unwrap()))
    }

    fn picked(source: &str) -> Picked {
        Picked {
            source: source.into(),
            name: format!("{source}.jpg"),
            mime: "image/jpeg".into(),
            size: 9,
            modified: None,
            dimensions: None,
            thumbnail_size: None,
        }
    }

    /// Two files for a channel, of which the second says where it was taken.
    fn two() -> (Adding, u64, u64) {
        let mut adding = Adding::default();
        let first = adding.add(&channel(), "a".into()).unwrap();
        let second = adding.add(&channel(), "b".into()).unwrap();
        adding.picked(first, picked("a"), true).unwrap();
        adding.looked(first, Finding::Nothing);
        // The other one isn't here yet, and can say anything.
        let settled = adding.settle(&channel());
        assert!(settled.goes.is_empty() && settled.asks.is_none());
        adding.picked(second, picked("b"), true).unwrap();
        adding.looked(second, PLACE);
        (adding, first, second)
    }

    #[test]
    fn nothing_leaves_before_the_answer() {
        let (mut adding, _, second) = two();
        let settled = adding.settle(&channel());
        assert!(settled.goes.is_empty());
        let question = settled.asks.unwrap();
        assert!(adding.asks(question).is_some());
        let settled = adding.answer(question, Some(Take::Clean));
        // The one that says nothing goes, and the other one is cleaned first.
        assert_eq!(settled.goes.len(), 1);
        assert_eq!(settled.goes[0].1[0].source, "a");
        assert_eq!(settled.cleans, [(second, "b".to_owned())]);
        let settled = adding.cleaned(second, Some(7));
        assert_eq!(settled.goes[0].1[0].size, 7);
        assert_eq!(adding.items().count(), 0);
    }

    #[test]
    fn whoever_goes_away_adds_nothing() {
        let (mut adding, ..) = two();
        let question = adding.settle(&channel()).asks.unwrap();
        let settled = adding.answer(question, None);
        assert!(settled.goes.is_empty());
        assert_eq!(settled.frees, ["a", "b"]);
        assert!(adding.items().count() == 0 && adding.questions().is_empty());
    }

    #[test]
    fn a_picture_that_stays_unclean_never_goes() {
        let (mut adding, _, second) = two();
        let question = adding.settle(&channel()).asks.unwrap();
        adding.answer(question, Some(Take::Clean));
        let settled = adding.cleaned(second, None);
        assert!(settled.goes.is_empty());
        assert_eq!(settled.frees, ["b"]);
        assert!(matches!(adding.get(second).unwrap().state, State::Lost(_)));
    }

    #[test]
    fn there_is_room_again_once_a_file_is_here() {
        let mut adding = Adding::default();
        let add = |adding: &mut Adding| adding.add(&channel(), "a".into());
        let first = add(&mut adding).unwrap();
        for _ in 1..MOST_AT_ONCE {
            add(&mut adding).unwrap();
        }
        assert!(adding.is_full());
        assert_eq!(add(&mut adding), None);
        adding.picked(first, picked("a"), false).unwrap();
        assert!(add(&mut adding).is_some());
    }

    #[test]
    fn a_copy_that_nobody_wants_any_more_is_given_back() {
        let mut adding = Adding::default();
        let goes = Goes::Version(Id::new("plan").unwrap(), 4);
        let file = adding.add(&goes, "a".into()).unwrap();
        // A file has one next version.
        assert_eq!(adding.add(&goes, "b".into()), None);
        assert_eq!(adding.remove(file), None);
        assert_eq!(adding.picked(file, picked("a"), false), Err("a".to_owned()));
    }
}
