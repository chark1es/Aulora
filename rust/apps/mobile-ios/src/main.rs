//! Aulora for iOS. UIKit through objc2, over the shared offline chat state.
#[cfg(target_os = "ios")]
mod app;
#[cfg(target_os = "ios")]
mod chat;
#[cfg(target_os = "ios")]
mod copy;
#[cfg(target_os = "ios")]
mod directory;
#[cfg(target_os = "ios")]
mod edit;
#[cfg(target_os = "ios")]
mod header;
#[cfg(target_os = "ios")]
mod session;
#[cfg(target_os = "ios")]
mod theme;

#[cfg(target_os = "ios")]
fn main() {
    app::run();
}

/// Keeps `cargo build --workspace` working on hosts without the iOS SDK.
#[cfg(not(target_os = "ios"))]
fn main() -> std::process::ExitCode {
    eprintln!("aulora-mobile-ios runs on iOS. See rust/apps/mobile-ios/README.md.");
    std::process::ExitCode::FAILURE
}
