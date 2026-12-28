use crate::common::*;
use aulora_storage::*;

#[test]
fn a_setting_stays_for_its_account_until_that_signs_out() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    assert_eq!(store.setting("emoji")?, None);
    store.save_setting("emoji", "first")?;
    store.save_setting("emoji", "private words")?;
    store.save_setting("other", "")?;
    drop(store);

    let mut store = device.open()?;
    assert_eq!(store.setting("emoji")?.as_deref(), Some("private words"));
    assert_eq!(store.setting("other")?.as_deref(), Some(""));
    // Neither the name nor the text can be read without the key.
    let bytes = device.bytes_at_rest();
    assert!(!contains(&bytes, "private words") && !contains(&bytes, "emoji"));

    for (name, text) in [
        ("", String::new()),
        (&*"n".repeat(65), String::new()),
        ("emoji", "x".repeat(MAX_SETTING + 1)),
    ] {
        assert!(store.save_setting(name, &text).is_err());
    }
    assert!(store.sign_out(|| Ok::<_, ()>(())).cleared.confirmed());
    assert!(store.setting("emoji").is_err());
    drop(store);
    let mut store = device.open()?;
    store.authorize()?;
    assert_eq!(store.setting("emoji")?, None);
    Ok(())
}
