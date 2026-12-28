//! Where 1.x keeps its files. The phones know theirs from the system.
use std::path::PathBuf;

/// The name of 1.x's own folders.
pub(crate) const ID: &str = "dev.spwnd.aulora";

/// A part of what 1.x's web view kept.
#[derive(Clone, Debug)]
pub struct Store {
    /// 1.x's own folder, in which it is, or which it is.
    pub(crate) folder: PathBuf,
    pub(crate) path: PathBuf,
    /// Whether it is certain that this belongs to the web view of 1.x.
    pub(crate) sure: bool,
}

/// Each can be missing.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// It has `migration/v1`.
    pub data: Option<PathBuf>,
    /// Only its web view made this one. It says that 1.x was here.
    pub web: Option<PathBuf>,
    /// What its web view had only to be faster, where the system keeps that elsewhere.
    pub cache: Option<PathBuf>,
}

impl Places {
    /// On a computer.
    pub fn of_this_person() -> Self {
        Self::from(|name| std::env::var_os(name).map(PathBuf::from))
    }

    /// Where the web view of 1.x kept everything: what people read, their drafts and their
    /// sessions. It is one store for all accounts of all workspaces. On a phone 1.x had no web
    /// view, and `web` is a folder that the app needs.
    pub(crate) fn stores(&self) -> Vec<Store> {
        /// The web view shares this folder with the files of 1.x, and with 2.0. So only its own
        /// names count. These were there after 1.9.1 had run, or after the system's web view had
        /// stored something in the same way.
        const LINUX: [&str; 7] = [
            "CacheStorage",
            "WebKitCache",
            "databases",
            "hsts-storage.sqlite",
            "localstorage",
            "mediakeys",
            "storage",
        ];
        /// WebKitGTK has these names too, and nobody has seen them there. They only say that
        /// there is a store, and then nothing of it is removed.
        const UNSEEN: [&str; 7] = [
            "AlternativeServices",
            "MediaCache",
            "cookies",
            "deviceidhashsalts",
            "itp",
            "resourcemonitorthrottler",
            "serviceworkers",
        ];
        let Some(web) = &self.web else { return vec![] };
        let store = |path: PathBuf, sure| Store {
            folder: web.clone(),
            path,
            sure,
        };
        if cfg!(any(target_os = "android", target_os = "ios")) {
            vec![]
        } else if cfg!(target_os = "macos") {
            // The system can keep something of 2.0 in the cache's folder, too.
            let cache = self.cache.iter().map(|cache| Store {
                folder: cache.clone(),
                path: cache.join("WebKit"),
                sure: true,
            });
            cache.chain([store(web.clone(), true)]).collect()
        } else if cfg!(target_os = "windows") {
            vec![store(web.join("EBWebView"), true)]
        } else {
            let seen = LINUX.iter().map(|name| store(web.join(name), true));
            let unseen = UNSEEN.iter().map(|name| store(web.join(name), false));
            seen.chain(unseen).collect()
        }
    }

    fn from(variable: impl Fn(&str) -> Option<PathBuf>) -> Self {
        let absolute = |name| variable(name).filter(|path| path.is_absolute());
        let (data, web, cache) = if cfg!(target_os = "windows") {
            (absolute("APPDATA"), absolute("LOCALAPPDATA"), None)
        } else if cfg!(target_os = "macos") {
            let library = absolute("HOME").map(|home| home.join("Library"));
            let below = |name| library.as_ref().map(|library| library.join(name));
            (
                below("Application Support"),
                below("WebKit"),
                below("Caches"),
            )
        } else {
            let home = || Some(absolute("HOME")?.join(".local/share"));
            let data = absolute("XDG_DATA_HOME").or_else(home);
            (data.clone(), data, None)
        };
        Self {
            data: data.map(|folder| folder.join(ID)),
            web: web.map(|folder| folder.join(ID)),
            cache: cache.map(|folder| folder.join(ID)),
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
        let cache = cfg!(target_os = "macos").then(|| below("HOME/Library/Caches"));
        assert_eq!(found.cache, cache.flatten());
        // A path that leads nowhere for certain is none.
        let odd = Places::from(|_| Some(PathBuf::from("here")));
        assert!(odd.data.is_none() && odd.web.is_none() && odd.cache.is_none());
    }
}
