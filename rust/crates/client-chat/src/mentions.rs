//! Whom and what a text names, and what to suggest while someone types.
use crate::text::{is_word, prose};
use aulora_api::{Id, chat::Mentions};
use std::collections::BTreeMap;

/// For so long, in milliseconds, a client believes an answer about who can read a channel. It
/// hears nothing when somebody is let into a private one. So whoever begins to write a name after
/// that asks again, and has the old answer until the new one is here.
pub const READERS_STAY: u64 = 15_000;

/// What `@name` and `#name` can stand for. To send, fill in whoever can be
/// named here. To show a message, only what its [`Mentions`] list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names {
    pub people: Vec<(Id, String)>,
    pub roles: Vec<(Id, String)>,
    pub channels: Vec<(Id, String)>,
    pub categories: Vec<(Id, String)>,
    pub everyone: bool,
    pub here: bool,
}

/// What one tag stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    /// More than one, if they share the name.
    People(Vec<Id>),
    Role(Id),
    Channel(Id),
    Category(Id),
    Everyone,
    Here,
}

/// How many bytes of `text` spell `name`, in any case.
fn spelled(text: &str, name: &str) -> Option<usize> {
    let mut letters = name.chars().flat_map(char::to_lowercase);
    let mut next = letters.next();
    next?;
    for (at, c) in text.char_indices() {
        for lower in c.to_lowercase() {
            if next != Some(lower) {
                return None;
            }
            next = letters.next();
        }
        if next.is_none() {
            return Some(at + c.len_utf8());
        }
    }
    None
}

/// Whether a name can end before this text. `.` and `-` go on with it only if
/// a letter or digit follows them.
fn ends(rest: &str) -> bool {
    let mut rest = rest.chars();
    match rest.next() {
        None => true,
        Some('.' | '-') => !rest.next().is_some_and(is_word),
        Some(c) => !is_word(c),
    }
}

/// The rule of the server, which is stricter than the one for names.
fn is_broadcast(text: &str, name: &str) -> bool {
    text.get(..name.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(name))
        && !text[name.len()..]
            .chars()
            .next()
            .is_some_and(|c| is_word(c) || ".-".contains(c))
}

/// Of the names that are spelled here, the longest. `@alice` is no mention of
/// Alice in `@alice.smith`.
fn longest<'a>(text: &str, names: &'a [(Id, String)]) -> Option<(usize, Vec<&'a Id>)> {
    let mut best: Option<(usize, Vec<&Id>)> = None;
    for (id, name) in names {
        let Some(length) = spelled(text, name).filter(|length| ends(&text[*length..])) else {
            continue;
        };
        let most = best.as_ref().map_or(0, |(most, _)| *most);
        if length > most {
            best = Some((length, vec![id]));
        } else if let Some((_, ids)) = best.as_mut().filter(|_| length == most) {
            ids.push(id);
        }
    }
    best
}

impl Names {
    /// The tag that starts at this byte of the text, and its length. `masked`
    /// is the [`prose`] of `text`.
    pub(crate) fn tag(&self, text: &str, masked: &str, at: usize) -> Option<(Named, usize)> {
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| is_word(c) || "@#.-".contains(c)) {
            return None;
        }
        let mark = masked[at..].chars().next()?;
        let rest = &masked[at + mark.len_utf8()..];
        let (named, length) = match mark {
            '@' if is_broadcast(rest, "everyone") => self
                .everyone
                .then_some((Named::Everyone, "everyone".len()))?,
            '@' if is_broadcast(rest, "here") => self.here.then_some((Named::Here, 4))?,
            '@' => {
                let person = longest(rest, &self.people);
                let role = longest(rest, &self.roles);
                match (person, role) {
                    (Some((length, ids)), role) if role.as_ref().is_none_or(|r| r.0 <= length) => {
                        let ids = ids.into_iter().cloned().collect();
                        (Named::People(ids), length)
                    }
                    (_, Some((length, ids))) => (Named::Role((*ids.first()?).clone()), length),
                    _ => return None,
                }
            }
            '#' => {
                let channel = longest(rest, &self.channels);
                let category = longest(rest, &self.categories);
                match (channel, category) {
                    (Some((length, ids)), other)
                        if other.as_ref().is_none_or(|o| o.0 <= length) =>
                    {
                        (Named::Channel((*ids.first()?).clone()), length)
                    }
                    (_, Some((length, ids))) => (Named::Category((*ids.first()?).clone()), length),
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some((named, mark.len_utf8() + length))
    }

    /// What to send along with this text. The server drops what the author
    /// may not name.
    pub fn resolve(&self, body: &str) -> Mentions {
        let masked = prose(body);
        let mut found = Mentions::default();
        let add = |list: &mut Vec<Id>, id: Id| {
            if !list.contains(&id) {
                list.push(id);
            }
        };
        for (at, _) in masked.match_indices(['@', '#']) {
            match self.tag(body, &masked, at) {
                Some((Named::People(ids), _)) => {
                    for id in ids {
                        add(&mut found.users, id);
                    }
                }
                Some((Named::Role(id), _)) => add(&mut found.roles, id),
                Some((Named::Channel(id), _)) => add(&mut found.channels, id),
                Some((Named::Category(id), _)) => add(&mut found.categories, id),
                Some((Named::Everyone, _)) => found.everyone = true,
                Some((Named::Here, _)) => found.here = true,
                None => {}
            }
        }
        found
    }
}

/// An unfinished `@name` or `#name` in front of the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub mark: char,
    /// Where the mark stands, in bytes.
    pub start: usize,
    pub query: String,
}

/// Longer than any name that is worth a suggestion.
const MAX_QUERY: usize = 40;

/// `caret` is a byte position.
pub fn token(text: &str, caret: usize) -> Option<Token> {
    let before = text.get(..caret)?;
    let start = before.rfind(['@', '#', '\n'])?;
    let mark = before[start..].chars().next().filter(|c| *c != '\n')?;
    let query = &before[start + mark.len_utf8()..];
    let left = before[..start].chars().next_back();
    let fresh = left.is_none_or(|c| !(is_word(c) || "@#.-".contains(c)));
    // Names have spaces, and an ordinary sentence has more of them.
    let short = query.chars().count() <= MAX_QUERY && query.matches(' ').count() <= 2;
    // Nothing in code, quotes and links is a mention.
    let told = prose(before).as_bytes().get(start) == before.as_bytes().get(start);
    (fresh && short && told && !query.starts_with(' ')).then(|| Token {
        mark,
        start,
        query: query.into(),
    })
}

/// Puts the chosen name in place of the token. Returns the caret too.
pub fn complete(text: &str, caret: usize, token: &Token, name: &str) -> (String, usize) {
    let mut done = String::with_capacity(text.len() + name.len());
    done.push_str(&text[..token.start]);
    done.push(token.mark);
    done.push_str(name);
    let rest = &text[caret..];
    if !rest.starts_with(' ') {
        done.push(' ');
    }
    let caret = done.len() + usize::from(rest.starts_with(' '));
    done.push_str(rest);
    (done, caret)
}

/// Each name once, with how many people have it. Offer it like this: writing a
/// name calls everyone who has it, so there is nothing to choose between them.
pub fn by_name(people: &[(Id, String)]) -> Vec<(String, usize)> {
    let mut names: Vec<(String, usize)> = vec![];
    let mut places = BTreeMap::new();
    for (_, name) in people {
        let place = *places.entry(name.to_lowercase()).or_insert(names.len());
        match names.get_mut(place) {
            Some((_, count)) => *count += 1,
            None => names.push((name.clone(), 1)),
        }
    }
    names
}

/// The best matches for a query, as positions in `names`: first those that
/// start with it, then those with a word that does, then the rest.
pub fn suggest<'a>(
    query: &str,
    names: impl IntoIterator<Item = &'a str>,
    limit: usize,
) -> Vec<usize> {
    let query = query.to_lowercase();
    let mut found: Vec<(u8, String, usize)> = names
        .into_iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let name = name.to_lowercase();
            let rank = if name.starts_with(&query) {
                0
            } else if name
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word.starts_with(&query))
            {
                1
            } else if name.contains(&query) {
                2
            } else {
                return None;
            };
            Some((rank, name, index))
        })
        .collect();
    found.sort();
    found.into_iter().take(limit).map(|f| f.2).collect()
}

/// More don't help anyone who can type another letter.
const OFFERED: usize = 8;

/// A name to choose while someone types one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// Without its mark. Give it to [`complete`].
    pub name: String,
    /// What it stands for, beside it and for screen readers.
    pub kind: String,
}

/// What someone can mean who has typed this far, the likeliest first. `names`
/// are those that can be named here.
pub fn offers(names: &Names, token: &Token) -> Vec<Offer> {
    let of = |list: &[(Id, String)], kind: &str| -> Vec<Offer> {
        let each = list.iter().map(|(_, name)| Offer {
            name: name.clone(),
            kind: kind.into(),
        });
        each.collect()
    };
    let all = if token.mark == '#' {
        [
            of(&names.channels, "channel"),
            of(&names.categories, "category"),
        ]
        .concat()
    } else {
        let people = by_name(&names.people).into_iter();
        let people = people.map(|(name, count)| Offer {
            name,
            kind: match count {
                1 => "person".into(),
                _ => format!("{count} people with this name"),
            },
        });
        let broadcast = |allowed: bool, name: &str, kind: &str| {
            allowed.then(|| Offer {
                name: name.into(),
                kind: kind.into(),
            })
        };
        people
            .chain(of(&names.roles, "role"))
            .chain(broadcast(
                names.everyone,
                "everyone",
                "all who can read this",
            ))
            .chain(broadcast(names.here, "here", "all who are online"))
            .collect()
    };
    let best = suggest(
        &token.query,
        all.iter().map(|offer| offer.name.as_str()),
        OFFERED,
    );
    best.into_iter().map(|at| all[at].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }
    fn list(names: &[&str]) -> Vec<(Id, String)> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| (id(&format!("n{i}")), (*name).into()))
            .collect()
    }
    fn names() -> Names {
        Names {
            people: list(&["Mira", "Mira Solen", "theo", "Ünal", "mira"]),
            roles: list(&["Design", "theo park"]),
            channels: list(&["general", "general-news"]),
            categories: list(&["Teams"]),
            everyone: true,
            here: true,
        }
    }
    fn ids(list: &[Id]) -> Vec<&str> {
        list.iter().map(Id::as_str).collect()
    }

    #[test]
    fn a_text_names_whoever_it_spells_out() {
        for (body, people, roles) in [
            ("hi @mira", vec!["n0", "n4"], vec![]),
            ("hi @Mira Solen!", vec!["n1"], vec![]),
            ("thanks @theo.", vec!["n2"], vec![]),
            ("(@THEO) and @design", vec!["n2"], vec!["n0"]),
            ("@theo park", vec![], vec!["n1"]),
            ("@ünal", vec!["n3"], vec![]),
            ("@theo.smith @theo-x @theos a@theo @@theo", vec![], vec![]),
            ("`@theo` https://a.example/@theo", vec![], vec![]),
            ("> @theo", vec![], vec![]),
            ("@theo @theo", vec!["n2"], vec![]),
        ] {
            let found = names().resolve(body);
            assert_eq!(ids(&found.users), people, "{body}");
            assert_eq!(ids(&found.roles), roles, "{body}");
        }
    }

    #[test]
    fn a_shared_name_is_offered_once_and_calls_all_of_them() {
        let names = names();
        let offered = by_name(&names.people);
        let expected = [("Mira", 2), ("Mira Solen", 1), ("theo", 1), ("Ünal", 1)];
        assert_eq!(offered, expected.map(|(name, count)| (name.into(), count)));
        assert_eq!(names.resolve("@Mira").users.len(), 2);
    }

    #[test]
    fn a_mark_offers_what_can_stand_behind_it() {
        let offered = |names: &Names, text: &str| -> Vec<String> {
            let offers = offers(names, &token(text, text.len()).unwrap());
            let words = offers
                .iter()
                .map(|one| format!("{}, {}", one.name, one.kind));
            words.collect()
        };
        let names = names();
        assert_eq!(
            offered(&names, "hi @mi"),
            ["Mira, 2 people with this name", "Mira Solen, person"]
        );
        assert_eq!(offered(&names, "@the"), ["theo, person", "theo park, role"]);
        assert_eq!(
            offered(&names, "@every"),
            ["everyone, all who can read this"]
        );
        assert_eq!(offered(&names, "#te"), ["Teams, category"]);
        assert_eq!(offered(&names, "#gen")[0], "general, channel");
        let quiet = Names {
            everyone: false,
            here: false,
            ..names
        };
        assert!(offered(&quiet, "@every").is_empty());
    }

    #[test]
    fn channels_and_categories_have_their_own_mark() {
        let found = names().resolve("#general-news, #general and #teams, not @general");
        assert_eq!(ids(&found.channels), ["n1", "n0"]);
        assert_eq!(ids(&found.categories), ["n0"]);
        assert!(found.users.is_empty());
    }

    /// The list of `rust/backend/src/chat/broadcast.rs`. The server drops the
    /// mark if the two disagree.
    #[test]
    fn everyone_is_called_exactly_when_the_server_says_so() {
        for (body, everyone, here) in [
            ("> Someone wrote @everyone", false, false),
            ("before\r\n  > @everyone\r\n@here", false, true),
            ("`@everyone` @here", false, true),
            ("``@everyone ` @here``", false, false),
            ("`@everyone", true, false),
            ("`code\n@everyone\ncode` @here", false, true),
            ("   ~~~js\n@everyone\n~~~\n@here", false, true),
            ("````\n```\n@everyone\n````\n@here", false, true),
            ("```\n> ```\n@everyone\n```\n@here", false, true),
            ("> ```\n@everyone", true, false),
            ("```\n@everyone\n``` trailing\n@here", false, false),
            ("é@everyone 中@here", true, true),
            ("*@EVERYONE* (@here)", true, true),
            ("foo@everyone @@here @everyone.com @hereafter", false, false),
            ("see https://example.org/@everyone", false, false),
            ("https://example.org/?q=@here", false, false),
            ("(https://example.org/@everyone) @here", false, true),
            ("@everyone.foo @here-after", false, false),
            ("@EVERYONE!", true, false),
            ("@everyon", false, false),
            ("@everyoné", false, false),
            ("    ```\n@everyone", true, false),
            ("HTTPS://example.org/@everyone", false, false),
            ("xhttps://example.org/ @here", false, true),
            ("https:// @here", false, true),
        ] {
            let found = names().resolve(body);
            assert_eq!((found.everyone, found.here), (everyone, here), "{body:?}");
        }
        let nobody = Names::default().resolve("@everyone @here");
        assert!(!nobody.everyone && !nobody.here);
    }

    #[test]
    fn a_name_is_completed_where_the_caret_is() {
        let text = "hi @mi, all";
        let found = token(text, 6).unwrap();
        assert_eq!((found.mark, found.query.as_str()), ('@', "mi"));
        assert_eq!(
            complete(text, 6, &found, "Mira Solen"),
            ("hi @Mira Solen , all".into(), 15)
        );
        let (done, caret) = complete("@m x", 2, &token("@m x", 2).unwrap(), "Mira");
        assert_eq!((done.as_str(), caret), ("@Mira x", 6));
        for (text, caret) in [
            ("a@mi", 4),
            ("@ mi", 4),
            ("`@mi", 1),
            ("@a\nmi", 5),
            ("> @mi", 5),
            ("@one two three four", 19),
            ("mi", 2),
        ] {
            assert_eq!(token(text, caret), None, "{text}");
        }
        assert_eq!(token("#", 1).unwrap().query, "");
    }

    #[test]
    fn the_likeliest_name_comes_first() {
        let names = ["Theo Park", "Parker", "Spark", "Mira"];
        assert_eq!(suggest("par", names, 9), [1, 0, 2]);
        assert_eq!(suggest("", names, 2).len(), 2);
        assert!(suggest("x", names, 9).is_empty());
    }
}
