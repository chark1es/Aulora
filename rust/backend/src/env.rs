use std::{collections::BTreeMap, fmt, sync::Arc};

/// The operator's variables. Tests set their own instead of the process's.
#[derive(Clone, Default)]
pub struct Env(Arc<BTreeMap<String, String>>);

impl Env {
    pub fn process() -> Self {
        // `vars` panics on a value that isn't UTF-8, and it may not be ours.
        Self::new(
            std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))),
        )
    }

    pub fn new<K: Into<String>, V: Into<String>>(vars: impl IntoIterator<Item = (K, V)>) -> Self {
        Self(Arc::new(
            vars.into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        ))
    }

    /// A copy with one variable set.
    #[must_use]
    pub fn with(&self, name: &str, value: &str) -> Self {
        let mut vars = (*self.0).clone();
        vars.insert(name.into(), value.into());
        Self(Arc::new(vars))
    }

    /// The trimmed value. An empty one counts as unset.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.exact(name).map(str::trim)
    }

    /// The value with spaces around it, which can belong to a password.
    pub fn exact(&self, name: &str) -> Option<&str> {
        let value = self.0.get(name)?.as_str();
        (!value.trim().is_empty()).then_some(value)
    }
}

/// Values can be secrets, so not even the names are printed.
impl fmt::Debug for Env {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Env([redacted]; {})", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::Env;

    #[test]
    fn blank_is_unset_and_nothing_is_printed() {
        let env = Env::new([("A", " secret "), ("B", "  ")]);
        assert_eq!(env.get("A"), Some("secret"));
        assert_eq!(env.exact("A"), Some(" secret "));
        assert_eq!(env.exact("B"), None);
        assert_eq!((env.get("B"), env.get("C")), (None, None));
        assert!(!format!("{env:?}").contains("secret"));
    }
}
