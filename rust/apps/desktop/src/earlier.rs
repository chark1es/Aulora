//! Whether the 1.x app is running now. While it does, nothing of its data may go, because it
//! would write all of it again.

/// Nothing if nobody can say. It asks the system, so call it away from the interface's thread.
#[cfg(target_os = "linux")]
pub fn runs() -> Option<bool> {
    linux::runs()
}

/// 1.x has the same name for the system as this app, so there are only others to look for.
#[cfg(target_os = "macos")]
pub fn runs() -> Option<bool> {
    use objc2_app_kit::NSRunningApplication;
    use objc2_foundation::NSString;
    let own = NSRunningApplication::currentApplication();
    let id = NSString::from_str(crate::APP_ID);
    let all = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    Some(all.iter().any(|one| one != own))
}

/// 1.x holds this for as long as it runs, so that a second start finds the first.
#[cfg(target_os = "windows")]
pub fn runs() -> Option<bool> {
    Some(windows::is_held(&format!("{}-sim", crate::APP_ID)))
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{fs, os::unix::fs::MetadataExt as _, path::Path};

    use zbus::blocking::{Connection, connection::Builder};

    /// The program of 1.x, and of this app too.
    const PROGRAM: &str = "aulora-desktop";

    /// 1.x has this name on the session bus for as long as it runs. This app never asks for it.
    fn asks(connection: &Connection) -> zbus::Result<bool> {
        let name = format!("{}.SingleInstance", crate::APP_ID);
        let bus = Some("org.freedesktop.DBus");
        let reply = connection.call_method(
            bus,
            "/org/freedesktop/DBus",
            bus,
            "NameHasOwner",
            &(name.as_str(),),
        )?;
        reply.body().deserialize()
    }

    /// Whether this person has another process with that program. Another start of this app
    /// counts too, since nobody can tell the two apart. Nothing if the system doesn't show them.
    fn looks(processes: &Path, own: u32) -> Option<bool> {
        // Whoever doesn't find this app there wouldn't find 1.x either.
        let person = fs::metadata(processes.join(own.to_string())).ok()?.uid();
        for process in fs::read_dir(processes).ok()? {
            let process = process.ok()?;
            let number = process
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok());
            if number.is_none_or(|number: u32| number == own) {
                continue;
            }
            let folder = process.path();
            if !fs::metadata(&folder).is_ok_and(|about| about.uid() == person) {
                // Somebody else's, or it has just ended.
                continue;
            }
            let name = fs::read_to_string(folder.join("comm"));
            let program = fs::read_link(folder.join("exe"));
            if name.is_err() && folder.exists() {
                return None;
            }
            let program = program.unwrap_or_default();
            let program = program.file_name().unwrap_or_default().to_string_lossy();
            // An update has put another file in its place.
            let program = program.trim_end_matches(" (deleted)");
            if program == PROGRAM || name.is_ok_and(|name| name.trim_end() == PROGRAM) {
                return Some(true);
            }
        }
        Some(false)
    }

    /// 1.x starts without a session bus too, so one answer isn't enough for a no.
    fn either(bus: Option<bool>, processes: Option<bool>) -> Option<bool> {
        match (bus, processes) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (None, None) => None,
            _ => Some(false),
        }
    }

    pub fn runs() -> Option<bool> {
        let bus = || {
            let patience = std::time::Duration::from_secs(2);
            asks(&Builder::session()?.method_timeout(patience).build()?)
        };
        let processes = looks(Path::new("/proc"), std::process::id());
        either(bus().ok(), processes)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::tray::Bus;
        use std::{
            os::unix::{fs::symlink, process::CommandExt as _},
            path::PathBuf,
            process::{Child, Command},
        };

        struct Room(PathBuf);

        impl Room {
            fn new(test: &str) -> Self {
                let name = format!("aulora-earlier-{test}-{}", std::process::id());
                let room = std::env::temp_dir().join(name);
                fs::create_dir_all(&room).unwrap();
                Self(room)
            }

            /// A process as the system shows one.
            fn has(&self, number: u32, name: &str, program: &str) {
                let folder = self.0.join(number.to_string());
                fs::create_dir(&folder).unwrap();
                fs::write(folder.join("comm"), format!("{name}\n")).unwrap();
                symlink(program, folder.join("exe")).unwrap();
            }
        }

        impl Drop for Room {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        /// Ends with the test, also if that fails.
        struct Ends(Child);

        impl Drop for Ends {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        #[test]
        fn without_a_bus_the_earlier_app_is_known_by_its_program() {
            let room = Room::new("shown");
            assert_eq!(looks(&room.0, 7), None, "nobody can say");
            fs::create_dir(room.0.join("sys")).unwrap();
            room.has(7, PROGRAM, "/usr/bin/aulora-desktop");
            room.has(8, "bash", "/usr/bin/bash");
            assert_eq!(looks(&room.0, 7), Some(false), "only this app");
            // The system doesn't always say which program it is, or its file was replaced.
            for (name, program) in [
                (PROGRAM, "/hidden"),
                ("another", "/usr/bin/aulora-desktop (deleted)"),
                ("another", "/tmp/.mount_Aulora1/usr/bin/aulora-desktop"),
            ] {
                room.has(9, name, program);
                assert_eq!(looks(&room.0, 7), Some(true), "{name}, {program}");
                fs::remove_dir_all(room.0.join("9")).unwrap();
            }
        }

        #[test]
        fn a_real_process_is_found_until_it_ends() {
            let room = Room::new("real");
            let program = room.0.join(PROGRAM);
            symlink("/bin/sleep", &program).unwrap();
            let all = Path::new("/proc");
            // Some systems have one program for many commands, which goes by this name.
            let mut sleeps = Command::new(&program);
            let earlier = Ends(sleeps.arg0("sleep").arg("60").spawn().unwrap());
            assert_eq!(looks(all, std::process::id()), Some(true));
            drop(earlier);
            assert_eq!(looks(all, std::process::id()), Some(false));
        }

        #[test]
        fn one_yes_is_enough_and_one_answer_too() {
            assert_eq!(either(Some(false), Some(true)), Some(true));
            assert_eq!(either(Some(true), None), Some(true));
            assert_eq!(either(None, Some(false)), Some(false));
            assert_eq!(either(Some(false), None), Some(false));
            assert_eq!(either(None, None), None);
        }

        #[test]
        fn the_earlier_app_is_known_by_its_name_on_the_bus() {
            let bus = Bus::new();
            let own = bus.builder().build().unwrap();
            assert!(!asks(&own).unwrap());
            let name = "dev.spwnd.aulora.SingleInstance";
            let earlier = bus.builder().name(name).unwrap().build().unwrap();
            assert!(asks(&own).unwrap());
            earlier.release_name(name).unwrap();
            assert!(!asks(&own).unwrap());
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use ::windows::{
        Win32::{
            Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND},
            System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
        },
        core::HSTRING,
    };

    pub fn is_held(name: &str) -> bool {
        // SAFETY: the name ends with a zero and lives longer than the call. What is opened is
        // closed again, and 1.x keeps its own.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(name)) {
                Ok(held) => {
                    let _ = CloseHandle(held);
                    true
                }
                // Any other reason, such as another person's rights, says that it is there.
                Err(why) => why.code() != ERROR_FILE_NOT_FOUND.to_hresult(),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use ::windows::Win32::System::Threading::CreateMutexW;

        #[test]
        fn the_earlier_app_is_known_by_what_it_holds() {
            let name = format!("aulora-test-{}", std::process::id());
            assert!(!is_held(&name));
            // SAFETY: as above.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            unsafe {
                let held = CreateMutexW(None, true, &HSTRING::from(&name)).unwrap();
                assert!(is_held(&name));
                CloseHandle(held).unwrap();
            }
            assert!(!is_held(&name));
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn this_app_doesnt_count_as_the_earlier_one() {
        assert_eq!(super::runs(), Some(false));
    }
}
