//! How this app came onto the computer, because that decides how it is replaced.
use semver::Version;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    /// This file.
    AppImage(PathBuf),
    /// The package of Debian and Ubuntu.
    Deb,
    /// This `.app`.
    Mac(PathBuf),
    /// Our installer.
    Windows,
}

/// Why this app can't replace itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoWay {
    /// Someone built it, or put it here in another way.
    Unknown,
    /// macOS runs an app from a hidden copy until someone has moved it.
    Unmoved,
}

impl NoWay {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unknown => "This copy of Aulora doesn’t update itself.",
            Self::Unmoved => {
                "Move Aulora to the Applications folder and start it from there. Until then it \
                 can’t update itself."
            }
        }
    }
}

impl Way {
    /// That of the app that is running.
    pub fn here() -> Result<Self, NoWay> {
        let program = std::env::current_exe().map_err(|_| NoWay::Unknown)?;
        if cfg!(target_os = "macos") {
            Self::mac(&program)
        } else if cfg!(target_os = "windows") {
            Self::windows(&program)
        } else {
            let path = |name| std::env::var_os(name).map(PathBuf::from);
            let mount = path("APPDIR").and_then(|path| path.canonicalize().ok());
            Self::linux(&program, path("APPIMAGE"), mount.as_deref(), Path::new("/"))
        }
    }

    /// Another AppImage, such as a terminal, hands its own variables down to what it starts.
    /// So they count only if this program is inside of that image.
    fn linux(
        program: &Path,
        image: Option<PathBuf>,
        mount: Option<&Path>,
        root: &Path,
    ) -> Result<Self, NoWay> {
        if let (Some(image), Some(mount)) = (image, mount)
            && image.is_absolute()
            && program.starts_with(mount)
        {
            return Ok(Self::AppImage(image));
        }
        let owned = root.join("var/lib/dpkg/info/aulora.list").is_file();
        if owned && program == Path::new("/usr/bin/aulora-desktop") {
            Ok(Self::Deb)
        } else {
            Err(NoWay::Unknown)
        }
    }

    fn mac(program: &Path) -> Result<Self, NoWay> {
        // Aulora.app/Contents/MacOS/aulora-desktop
        let app = program.ancestors().nth(3).ok_or(NoWay::Unknown)?;
        if app.extension().is_none_or(|end| end != "app") {
            return Err(NoWay::Unknown);
        }
        let mut parts = app.components();
        if parts.any(|part| part.as_os_str() == "AppTranslocation") {
            return Err(NoWay::Unmoved);
        }
        Ok(Self::Mac(app.to_owned()))
    }

    fn windows(program: &Path) -> Result<Self, NoWay> {
        let uninstaller = program.with_file_name("uninstall.exe");
        uninstaller
            .is_file()
            .then_some(Self::Windows)
            .ok_or(NoWay::Unknown)
    }

    /// What the feed calls the package for it.
    pub fn target(&self) -> &'static str {
        match self {
            Self::AppImage(_) => "linux-x86_64",
            Self::Deb => "linux-x86_64-deb",
            Self::Mac(_) if cfg!(target_arch = "aarch64") => "darwin-aarch64",
            Self::Mac(_) => "darwin-x86_64",
            Self::Windows => "windows-x86_64",
        }
    }

    /// The name of the package for it in a release of this version. The signature has it too,
    /// so that nobody can offer the package of another system, processor or form.
    pub fn package(&self, version: &Version) -> String {
        let end = match self {
            Self::AppImage(_) => "amd64.AppImage",
            Self::Deb => "amd64.deb",
            Self::Mac(_) if cfg!(target_arch = "aarch64") => "darwin-aarch64.app.tar.gz",
            Self::Mac(_) => "darwin-x86_64.app.tar.gz",
            Self::Windows => "x64-setup.exe",
        };
        format!("Aulora_{version}_{end}")
    }

    /// Windows starts only a file with the right ending.
    pub(crate) fn file_name(&self) -> &'static str {
        match self {
            Self::AppImage(_) => "Aulora.AppImage",
            Self::Deb => "aulora.deb",
            Self::Mac(_) => "Aulora.app.tar.gz",
            Self::Windows => "Aulora-setup.exe",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_way_has_a_package_of_its_own_as_a_release_names_it() {
        let parts = include_str!("../../../deploy/release/parts.json");
        let parts: serde_json::Value = serde_json::from_str(parts).unwrap();
        let version = Version::parse("2.0.0-rc.1").unwrap();
        for way in [
            Way::AppImage("a".into()),
            Way::Deb,
            Way::Mac("a".into()),
            Way::Windows,
        ] {
            let named = parts["desktop"]["updates"][way.target()].as_str().unwrap();
            let named = named.replace("{version}", "2.0.0-rc.1");
            assert_eq!(way.package(&version), named);
        }
    }

    // Windows has other absolute paths.
    #[cfg(unix)]
    #[test]
    fn an_appimage_is_only_the_one_that_this_program_is_in() {
        let nowhere = Path::new("/nowhere");
        let image = || Some(PathBuf::from("/home/eli/Aulora_1.9.2_amd64.AppImage"));
        let mount = Path::new("/tmp/.mount_AulorX");
        let inside = mount.join("usr/bin/aulora-desktop");
        assert_eq!(
            Way::linux(&inside, image(), Some(mount), nowhere),
            Ok(Way::AppImage(image().unwrap()))
        );
        // Started from a terminal that is an AppImage itself.
        let installed = Path::new("/usr/bin/aulora-desktop");
        for (program, image, mount) in [
            (installed, image(), Some(mount)),
            (&*inside, None, Some(mount)),
            (&*inside, image(), None),
            (&*inside, Some("Aulora.AppImage".into()), Some(mount)),
        ] {
            let found = Way::linux(program, image, mount, nowhere);
            assert_eq!(found, Err(NoWay::Unknown));
        }
    }

    #[test]
    fn a_mac_app_has_to_be_where_someone_put_it() {
        let program = |app: &str| PathBuf::from(format!("{app}/Contents/MacOS/aulora-desktop"));
        let app = "/Applications/Aulora.app";
        assert_eq!(Way::mac(&program(app)), Ok(Way::Mac(app.into())));
        let hidden = "/private/var/folders/x/T/AppTranslocation/1/d/Aulora.app";
        assert_eq!(Way::mac(&program(hidden)), Err(NoWay::Unmoved));
        let built = Path::new("/home/eli/target/debug/aulora-desktop");
        assert_eq!(Way::mac(built), Err(NoWay::Unknown));
    }
}
