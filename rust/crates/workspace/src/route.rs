//! Typed destinations. Every durable object has one [`Route`], whichever tab,
//! window or link shows it. A route names a feature, a kind of object and the
//! object's ID, so a new feature adds routes without changing this crate.
use std::{fmt, str::FromStr, sync::Arc};

/// The scheme of links that open the desktop app.
pub const SCHEME: &str = "aulora";
const MAX_NAME: usize = 32;
const MAX_ID: usize = 128;
/// Longer than any valid link, so a hostile one is refused before parsing.
pub const MAX_LINK: usize = 1024;

/// Why a route or link was refused. The text of a link is never repeated,
/// since it can come from any web page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// Not a link for this app.
    Scheme,
    /// A well-formed link whose action this version doesn't know.
    Action,
    Server,
    Route,
    Anchor,
}

/// Feature and kind names: lowercase words such as `board` or `file-version`.
fn name(s: &str) -> bool {
    s.len() <= MAX_NAME
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// IDs use the URL's unreserved characters, so they need no escaping in a
/// link or a saved layout. `.` and `..` would change the path of a URL.
pub fn valid_id(s: &str) -> bool {
    (1..=MAX_ID).contains(&s.len())
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

/// A destination within one server: a feature's home, or one of its objects.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Route {
    feature: Arc<str>,
    object: Option<(Arc<str>, Arc<str>)>,
}

impl Route {
    /// The feature's own view, such as the list of boards.
    pub fn home(feature: &str) -> Result<Self, Invalid> {
        if !name(feature) {
            return Err(Invalid::Route);
        }
        Ok(Self {
            feature: feature.into(),
            object: None,
        })
    }

    /// One durable object, such as `Route::object("board", "card", id)`.
    pub fn object(feature: &str, kind: &str, id: &str) -> Result<Self, Invalid> {
        if !name(kind) || !valid_id(id) {
            return Err(Invalid::Route);
        }
        Ok(Self {
            object: Some((kind.into(), id.into())),
            ..Self::home(feature)?
        })
    }

    pub fn feature(&self) -> &str {
        &self.feature
    }
    /// `None` for the feature's home.
    pub fn kind(&self) -> Option<&str> {
        self.object.as_ref().map(|(kind, _)| &**kind)
    }
    /// `None` for the feature's home.
    pub fn id(&self) -> Option<&str> {
        self.object.as_ref().map(|(_, id)| &**id)
    }
    pub fn is_home(&self) -> bool {
        self.object.is_none()
    }
}

/// `feature` or `feature/kind/id`, without spaces, colons or commas.
impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.feature)?;
        if let Some((kind, id)) = &self.object {
            write!(f, "/{kind}/{id}")?;
        }
        Ok(())
    }
}

impl FromStr for Route {
    type Err = Invalid;
    fn from_str(s: &str) -> Result<Self, Invalid> {
        let mut parts = s.split('/');
        let feature = parts.next().unwrap_or_default();
        match (parts.next(), parts.next(), parts.next()) {
            (None, ..) => Self::home(feature),
            (Some(kind), Some(id), None) => Self::object(feature, kind, id),
            _ => Err(Invalid::Route),
        }
    }
}

/// What becomes of a tab when its window reopens. Access is checked again
/// either way, because rights can change while the app is closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Restore {
    /// Reopen the same object.
    #[default]
    Reopen,
    /// Reopen the feature's home, for objects that don't outlive a session.
    Home,
    /// Don't bring the tab back.
    Discard,
}

/// `aulora://open/<server>/<route>`, optionally with `?at=<anchor>` for a
/// place inside the object, such as a message or a heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub server: Arc<str>,
    pub route: Route,
    pub at: Option<Arc<str>>,
}

impl Link {
    pub fn new(server: &str, route: Route, at: Option<&str>) -> Result<Self, Invalid> {
        if !valid_id(server) {
            return Err(Invalid::Server);
        }
        if at.is_some_and(|at| !valid_id(at)) {
            return Err(Invalid::Anchor);
        }
        Ok(Self {
            server: server.into(),
            route,
            at: at.map(Into::into),
        })
    }
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{SCHEME}://open/{}/{}", self.server, self.route)?;
        if let Some(at) = &self.at {
            write!(f, "?at={at}")?;
        }
        Ok(())
    }
}

impl FromStr for Link {
    type Err = Invalid;
    fn from_str(s: &str) -> Result<Self, Invalid> {
        let (scheme, rest) = s.split_once("://").ok_or(Invalid::Scheme)?;
        if s.len() > MAX_LINK || !scheme.eq_ignore_ascii_case(SCHEME) {
            return Err(Invalid::Scheme);
        }
        let rest = rest.split_once('#').map_or(rest, |(rest, _)| rest);
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (action, path) = path.split_once('/').unwrap_or((path, ""));
        // Browsers lowercase the host, and some add a final slash.
        if !action.eq_ignore_ascii_case("open") {
            return Err(Invalid::Action);
        }
        let path = path.strip_suffix('/').unwrap_or(path);
        let (server, route) = path.split_once('/').ok_or(Invalid::Route)?;
        let mut at = None;
        for (key, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
            // Later versions may add parameters. Two anchors are ambiguous.
            if key == "at" && at.replace(value).is_some() {
                return Err(Invalid::Anchor);
            }
        }
        Self::new(server, route.parse()?, at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_round_trip_without_escaping() {
        for text in [
            "drive",
            "board/card/c-1",
            "meetings/transcript/0198f0c2-7c1e-7a55-b5a4-6d4e2f0a9b11",
            "notes/page/A.b~c",
        ] {
            let route: Route = text.parse().unwrap();
            assert_eq!(route.to_string(), text);
            assert!(!text.contains(|c: char| c.is_whitespace() || ":,".contains(c)));
        }
        let home: Route = "drive".parse().unwrap();
        assert!(home.is_home());
        assert_eq!(
            (home.feature(), home.kind(), home.id()),
            ("drive", None, None)
        );
        let card: Route = "board/card/7".parse().unwrap();
        assert_eq!((card.kind(), card.id()), (Some("card"), Some("7")));
        assert_ne!(card, "board/list/7".parse().unwrap());
    }

    #[test]
    fn ambiguous_or_unsafe_routes_are_refused() {
        let long = format!("board/card/{}", "x".repeat(MAX_ID + 1));
        for bad in [
            "",
            "/",
            "Board",
            "7board",
            "board/",
            "board/card",
            "board/card/",
            "board/card/..",
            "board/card/a/b",
            "board//x",
            "board/card/a b",
            "board/card/%2e",
            "board/card/é",
            "board/card/a:b",
            "board/card/a,b",
            "board/card/a\n",
            &long,
        ] {
            assert_eq!(bad.parse::<Route>(), Err(Invalid::Route), "{bad:?}");
        }
    }

    #[test]
    fn links_open_one_object_and_an_optional_place_in_it() {
        let link = Link::new("RS", "chat/channel/7".parse().unwrap(), Some("m-42")).unwrap();
        assert_eq!(link.to_string(), "aulora://open/RS/chat/channel/7?at=m-42");
        for same in [
            "aulora://open/RS/chat/channel/7?at=m-42",
            "AULORA://OPEN/RS/chat/channel/7/?later=1&at=m-42#ignored",
        ] {
            assert_eq!(same.parse::<Link>().as_ref(), Ok(&link), "{same}");
        }
        let home: Link = "aulora://open/RS/drive".parse().unwrap();
        assert_eq!((home.route.is_home(), home.at), (true, None));
    }

    #[test]
    fn hostile_or_unknown_links_are_refused_by_kind() {
        let long = format!("aulora://open/RS/drive?x={}", "y".repeat(MAX_LINK));
        for (bad, why) in [
            ("https://open/RS/drive", Invalid::Scheme),
            ("aulora:open/RS/drive", Invalid::Scheme),
            (long.as_str(), Invalid::Scheme),
            ("aulora://erase/RS/drive", Invalid::Action),
            ("aulora://", Invalid::Action),
            ("aulora://open/RS", Invalid::Route),
            ("aulora://open//drive", Invalid::Server),
            ("aulora://open/a%20b/drive", Invalid::Server),
            ("aulora://open/RS/../../etc", Invalid::Route),
            ("aulora://open/RS/drive?at=<b>", Invalid::Anchor),
            ("aulora://open/RS/drive?at=a&at=b", Invalid::Anchor),
        ] {
            assert_eq!(bad.parse::<Link>(), Err(why), "{bad}");
        }
    }
}
