//! Links to github.com. The rules are those of 1.x (`packages/core/src/kanban.ts`),
//! so that every link on an imported card still counts.
use crate::{Error, Result};
use aulora_api::github::Kind;

const PREFIX: &str = "https://github.com/";
/// Nobody reads more in one text.
const MAX_LINKS: usize = 50;

/// A repository, issue or pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    /// `owner/name`.
    pub repository: String,
    pub item: Option<(Kind, u64)>,
}

/// `owner/name`, and safe to put into an address.
pub(super) fn is_repository(name: &str) -> bool {
    let Some((owner, repository)) = name.split_once('/') else {
        return false;
    };
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
    (1..=39).contains(&owner.len())
        && owner.bytes().all(plain)
        && !owner.starts_with('-')
        && (1..=100).contains(&repository.len())
        && repository
            .bytes()
            .all(|b| plain(b) || b == b'_' || b == b'.')
        && repository != "."
        && repository != ".."
}

pub(super) fn repository(name: &str) -> Result<&str> {
    if is_repository(name) {
        Ok(name)
    } else {
        Err(Error::invalid("Use an owner/repository name."))
    }
}

/// `None` for anything else, also on github.com.
pub(crate) fn link(url: &str) -> Option<Link> {
    let rest = url.strip_prefix(PREFIX)?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let parts: Vec<&str> = rest.split('/').collect();
    let (name, item) = match parts[..] {
        [owner, name] => (format!("{owner}/{name}"), None),
        [owner, name, kind, number] => {
            let kind = match kind {
                "issues" => Kind::Issue,
                "pull" => Kind::Pull,
                _ => return None,
            };
            if !number.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (
                format!("{owner}/{name}"),
                Some((kind, number.parse().ok()?)),
            )
        }
        _ => return None,
    };
    is_repository(&name).then_some(Link {
        repository: name,
        item,
    })
}

/// The links in a text, each one once, for a message or a note. More is allowed
/// there than on a card: a page of a pull request counts as the pull request.
pub(crate) fn links(text: &str) -> Vec<Link> {
    let mut found: Vec<Link> = Vec::new();
    for (at, _) in text.match_indices(PREFIX).take(MAX_LINKS) {
        let rest = &text[at..];
        let ends = |c: char| c.is_whitespace() || "<>()[]{}\"'`|\\?#".contains(c);
        let url = &rest[..rest.find(ends).unwrap_or(rest.len())];
        let url = url.trim_end_matches(['.', ',', ';', ':', '!', '*']);
        let parts: Vec<&str> = url[PREFIX.len()..].split('/').collect();
        let short = match parts[..] {
            [owner, name, kind @ ("issues" | "pull"), number, ..] => {
                format!("{PREFIX}{owner}/{name}/{kind}/{number}")
            }
            _ => url.to_owned(),
        };
        if let Some(link) = link(&short)
            && !found.contains(&link)
        {
            found.push(link);
        }
    }
    found
}

pub(super) fn address(repository: &str, item: Option<(Kind, u64)>) -> String {
    match item {
        None => format!("{PREFIX}{repository}"),
        Some((Kind::Issue, number)) => format!("{PREFIX}{repository}/issues/{number}"),
        Some((Kind::Pull, number)) => format!("{PREFIX}{repository}/pull/{number}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found_in_a_text() {
        let text = "See https://github.com/octo/app/pull/7/files#diff, \
            (https://github.com/octo/app/issues/12) and **https://github.com/octo/app**.\n\
            Again https://github.com/octo/app/pull/7. Not https://github.com/octo/app/tree/main \
            or https://github.com/ or http://github.com/octo/app";
        let found = links(text);
        let items: Vec<_> = found.iter().map(|link| link.item).collect();
        assert_eq!(
            items,
            [Some((Kind::Pull, 7)), Some((Kind::Issue, 12)), None]
        );
        assert!(found.iter().all(|link| link.repository == "octo/app"));
        assert!(links("nothing here").is_empty());
    }

    #[test]
    fn the_links_of_1x_count_and_nothing_else() {
        let good = [
            ("https://github.com/octo/app", None),
            ("https://github.com/octo/app/", None),
            (
                "https://github.com/octo/a.b_c-d/issues/12",
                Some((Kind::Issue, 12)),
            ),
            ("https://github.com/octo/app/pull/7/", Some((Kind::Pull, 7))),
        ];
        for (url, item) in good {
            let found = link(url).unwrap_or_else(|| panic!("{url}"));
            assert_eq!(found.item, item, "{url}");
            assert!(link(&address(&found.repository, found.item)).is_some());
        }
        for bad in [
            "http://github.com/octo/app",
            "https://github.com.evil.example/octo/app",
            "https://github.com/octo",
            "https://github.com/octo/..",
            "https://github.com/-octo/app",
            "https://github.com/octo/app/pulls",
            "https://github.com/octo/app/issues/",
            "https://github.com/octo/app/issues/1x",
            "https://github.com/octo/app/issues/1/2",
            "https://github.com/octo/app/tree/main",
            "https://github.com/octo/app?x=1",
            "https://github.com/octo/app/pull/99999999999999999999999",
        ] {
            assert_eq!(link(bad), None, "{bad}");
        }
    }
}
