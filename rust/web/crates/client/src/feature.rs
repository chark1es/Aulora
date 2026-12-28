use crate::Route;
use aulora_api::Config;

/// What waits for the reader in a feature. Shown on the rail and spoken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Badge {
    /// Addressed to this person. Shown as a number.
    pub for_you: u32,
    /// Other new activity. Shown as a dot.
    pub activity: bool,
}

impl Badge {
    /// What a screen reader adds to the feature's name.
    pub fn describe(self) -> Option<String> {
        match (self.for_you, self.activity) {
            (0, false) => None,
            (0, true) => Some("new activity".into()),
            (n, _) => Some(format!("{n} for you")),
        }
    }
}

/// One product area: chat, board, notes, calendar, meetings, GitHub, drive,
/// settings, admin. This half says where it is. The renderer's half draws it.
pub trait Feature: 'static {
    /// It draws the routes whose [`Route::feature`] is this.
    fn name(&self) -> &'static str;

    /// Its name on the rail. `None` leaves it out, as for calls and invites.
    fn label(&self) -> Option<&'static str>;

    /// Where its rail link leads.
    fn home(&self) -> Route;

    /// Whether this server offers it, usually by a capability. This only
    /// hides it. The server checks every request.
    fn available(&self, _config: &Config) -> bool {
        true
    }
}

/// Which registered feature draws a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The shell's own start page.
    Shell,
    /// An index into the registered features.
    Feature(usize),
    /// This server has switched it off.
    Unavailable,
    /// This client has no such feature.
    Missing,
}

pub fn owner<F: Feature + ?Sized>(features: &[Box<F>], config: &Config, route: &Route) -> Owner {
    if *route == Route::Home {
        return Owner::Shell;
    }
    match features.iter().position(|f| f.name() == route.feature()) {
        None => Owner::Missing,
        Some(i) if features[i].available(config) => Owner::Feature(i),
        Some(_) => Owner::Unavailable,
    }
}

/// What is wrong with a list of features. Test it where they are registered.
pub fn mistakes<F: Feature + ?Sized>(features: &[Box<F>]) -> Vec<String> {
    let mut found = vec![];
    for (i, feature) in features.iter().enumerate() {
        let name = feature.name();
        if features[..i].iter().any(|f| f.name() == name) {
            found.push(format!("{name} is registered twice"));
        }
        if feature.home().feature() != name {
            found.push(format!("{name} doesn't draw its own home"));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(&'static str, &'static str);
    impl Feature for Fake {
        fn name(&self) -> &'static str {
            self.0
        }
        fn label(&self) -> Option<&'static str> {
            Some("Fake")
        }
        fn home(&self) -> Route {
            Route::parse(self.1).unwrap()
        }
        fn available(&self, config: &Config) -> bool {
            config.capabilities.iter().any(|c| c == self.0)
        }
    }

    fn config(capabilities: &[&str]) -> Config {
        Config {
            api_version: 2,
            version: "2.0.0".into(),
            min_client_version: "2.0.0".into(),
            recommended_client_version: None,
            capabilities: capabilities.iter().map(|&c| c.into()).collect(),
        }
    }

    #[test]
    fn a_route_goes_to_its_feature_or_says_why_not() {
        let features = [
            Box::new(Fake("notes", "/notes")),
            Box::new(Fake("chat", "/chat")),
        ];
        let find = |path, on: &[&str]| owner(&features, &config(on), &Route::parse(path).unwrap());
        assert_eq!(find("/", &[]), Owner::Shell);
        assert_eq!(find("/chat/c1/thread/m1", &["chat"]), Owner::Feature(1));
        assert_eq!(find("/chat/c1", &["notes"]), Owner::Unavailable);
        assert_eq!(find("/board/b1", &["board"]), Owner::Missing);
    }

    #[test]
    fn a_bad_registration_is_named() {
        let good = [
            Box::new(Fake("chat", "/chat")),
            Box::new(Fake("notes", "/notes")),
        ];
        assert!(mistakes(&good).is_empty());
        let bad = [
            Box::new(Fake("chat", "/chat")),
            Box::new(Fake("chat", "/chat")),
            Box::new(Fake("board", "/notes")),
        ];
        assert_eq!(mistakes(&bad).len(), 2);
    }

    #[test]
    fn a_badge_says_what_it_shows() {
        let badge = |for_you, activity| Badge { for_you, activity }.describe();
        assert_eq!(badge(0, false), None);
        assert_eq!(badge(0, true).as_deref(), Some("new activity"));
        assert_eq!(badge(3, true).as_deref(), Some("3 for you"));
    }
}
