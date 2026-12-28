//! Where 1.x keeps its files. The phones know theirs from the system.
use std::path::PathBuf;

/// The name of 1.x's own folders.
const ID: &str = "dev.spwnd.aulora";

/// Each can be missing.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// It has `migration/v1`.
    pub data: Option<PathBuf>,
    /// Only its web view made this one. It says that 1.x was here.
    pub web: Option<PathBuf>,
}

impl Places {
    /// On a computer.
    pub fn of_this_person() -> Self {
        Self::from(|name| std::env::var_os(name).map(PathBuf::from))
    }

    fn from(variable: impl Fn(&str) -> Option<PathBuf>) -> Self {
        let absolute = |name| variable(name).filter(|path| path.is_absolute());
        let (data, web) = if cfg!(target_os = "windows") {
            (absolute("APPDATA"), absolute("LOCALAPPDATA"))
        } else if cfg!(target_os = "macos") {
            let library = absolute("HOME").map(|home| home.join("Library"));
            let below = |name| library.as_ref().map(|library| library.join(name));
            (below("Application Support"), below("WebKit"))
        } else {
            let home = || Some(absolute("HOME")?.join(".local/share"));
            let data = absolute("XDG_DATA_HOME").or_else(home);
            (data.clone(), data)
        };
        Self {
            data: data.map(|folder| folder.join(ID)),
            web: web.map(|folder| folder.join(ID)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_folders_are_those_of_1x() {
        let home = Path::new(if cfg!(windows) { r"C:\eli" } else { "/eli" });
        let found = Places::from(|name| (name != "XDG_DATA_HOME").then(|| home.join(name)));
        let below = |path: &str| Some(home.join(path).join(ID));
        let (data, web) = if cfg!(target_os = "windows") {
            (below("APPDATA"), below("LOCALAPPDATA"))
        } else if cfg!(target_os = "macos") {
            (
                below("HOME/Library/Application Support"),
                below("HOME/Library/WebKit"),
            )
        } else {
            (below("HOME/.local/share"), below("HOME/.local/share"))
        };
        assert_eq!((found.data, found.web), (data, web));
        // A path that leads nowhere for certain is none.
        let odd = Places::from(|_| Some(PathBuf::from("here")));
        assert!(odd.data.is_none() && odd.web.is_none());
    }
}
