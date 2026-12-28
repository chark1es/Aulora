//! What the system calls the region that somebody has chosen there, for how they write numbers and
//! days. Drive reads what they type into a table by it.

/// The names for numbers and for days, or empty ones if the system says nothing.
#[cfg(target_os = "linux")]
pub fn names() -> (String, String) {
    // The first that is set counts, as in the C library.
    let first = |own: &str| {
        let mut all = ["LC_ALL", own, "LANG"].into_iter();
        let set = all.find_map(|name| std::env::var(name).ok().filter(|set| !set.is_empty()));
        set.unwrap_or_default()
    };
    (first("LC_NUMERIC"), first("LC_TIME"))
}

#[cfg(target_os = "macos")]
pub fn names() -> (String, String) {
    let name = objc2_foundation::NSLocale::currentLocale()
        .localeIdentifier()
        .to_string();
    (name.clone(), name)
}

#[cfg(target_os = "windows")]
pub fn names() -> (String, String) {
    // The longest that Windows has, with the nought at its end.
    let mut name = [0_u16; 85];
    // SAFETY: Windows writes no more than the buffer that it is given can hold.
    let count = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut name) };
    let count = usize::try_from(count).unwrap_or(0).saturating_sub(1);
    let name = String::from_utf16_lossy(&name[..count.min(name.len())]);
    (name.clone(), name)
}
