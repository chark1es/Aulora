//! What the iPhone app has beside its screens: where sign-ins rest, and whom to trust.
//! `aulora-account` does the rest of the work for them, on a thread of its own. The screens
//! that use this come with the first slice of `docs/rust-redesign/ios-client.md`.

#[cfg(target_os = "ios")]
pub mod keychain;
#[cfg(target_os = "ios")]
pub mod trust;
pub mod vault;
