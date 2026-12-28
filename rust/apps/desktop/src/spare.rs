//! Whether this computer has data and battery to spare for work that nobody waits for: the
//! connection isn't metered, and the system doesn't save power. What a system doesn't say
//! counts as a yes, since most computers are at home on a line without a limit.

/// Call it off the main thread, since asking can take a moment.
pub fn is_spare() -> bool {
    // Tests must not depend on the computer that they run on.
    cfg!(test) || !(is_metered() || saves_power())
}

/// macOS tells this only to an app that watches the network all the time.
#[cfg(target_os = "macos")]
fn is_metered() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn saves_power() -> bool {
    objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled()
}

#[cfg(target_os = "windows")]
fn is_metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let cost = NetworkInformation::GetInternetConnectionProfile()
        .and_then(|profile| profile.GetConnectionCost())
        .and_then(|cost| cost.NetworkCostType());
    // `Fixed` has a limit, and `Variable` is paid by the byte.
    cost.is_ok_and(|cost| cost == NetworkCostType::Fixed || cost == NetworkCostType::Variable)
}

#[cfg(target_os = "windows")]
fn saves_power() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: this query fills one `SYSTEM_POWER_STATUS`, and `status` outlives the call.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let read = unsafe { GetSystemPowerStatus(&raw mut status) };
    // 1 means that battery saver is on.
    read.is_ok() && status.SystemStatusFlag == 1
}

#[cfg(target_os = "linux")]
use portal::{is_metered, saves_power};

/// The desktop portal knows both. Without it, or with an older one, neither is known.
#[cfg(target_os = "linux")]
mod portal {
    use zbus::{
        blocking::{Connection, connection::Builder},
        zvariant::{OwnedValue, Value},
    };

    const PORTAL: Option<&str> = Some("org.freedesktop.portal.Desktop");
    const PATH: &str = "/org/freedesktop/portal/desktop";

    fn connect() -> zbus::Result<Connection> {
        Builder::session()?
            .method_timeout(std::time::Duration::from_secs(2))
            .build()
    }

    pub fn is_metered() -> bool {
        let ask = || -> zbus::Result<bool> {
            let monitor = Some("org.freedesktop.portal.NetworkMonitor");
            let reply = connect()?.call_method(PORTAL, PATH, monitor, "GetMetered", &())?;
            reply.body().deserialize()
        };
        ask().unwrap_or(false)
    }

    pub fn saves_power() -> bool {
        let ask = || -> zbus::Result<bool> {
            let properties = Some("org.freedesktop.DBus.Properties");
            let wanted = (
                "org.freedesktop.portal.PowerProfileMonitor",
                "power-saver-enabled",
            );
            let reply = connect()?.call_method(PORTAL, PATH, properties, "Get", &wanted)?;
            let value: OwnedValue = reply.body().deserialize()?;
            Ok(matches!(&*value, Value::Bool(true)))
        };
        ask().unwrap_or(false)
    }
}
