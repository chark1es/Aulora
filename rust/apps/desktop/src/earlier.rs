//! Whether the 1.x app is running now. While it does, nothing of its data may go, because it
//! would write all of it again.

/// Also if nobody can say. It asks the system, so call it away from the interface's thread.
#[cfg(target_os = "linux")]
pub fn runs() -> bool {
    linux::runs()
}

/// 1.x has the same name for the system as this app, so there are only others to look for.
#[cfg(target_os = "macos")]
pub fn runs() -> bool {
    use objc2_app_kit::NSRunningApplication;
    use objc2_foundation::NSString;
    let own = NSRunningApplication::currentApplication();
    let id = NSString::from_str(crate::APP_ID);
    let all = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    all.iter().any(|one| one != own)
}

/// 1.x holds this for as long as it runs, so that a second start finds the first.
#[cfg(target_os = "windows")]
pub fn runs() -> bool {
    windows::is_held(&format!("{}-sim", crate::APP_ID))
}

#[cfg(target_os = "linux")]
mod linux {
    use zbus::blocking::{Connection, connection::Builder};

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

    pub fn runs() -> bool {
        let look = || {
            let patience = std::time::Duration::from_secs(2);
            asks(&Builder::session()?.method_timeout(patience).build()?)
        };
        look().unwrap_or(true)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::tray::Bus;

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
        assert!(!super::runs());
    }
}
