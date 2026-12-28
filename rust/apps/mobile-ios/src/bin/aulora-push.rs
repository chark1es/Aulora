//! What iOS starts beside the app when a push comes. The library has all of it.
#[cfg(target_os = "ios")]
fn main() {
    aulora_mobile_ios::push::main();
}

/// Keeps `cargo build --workspace` working on hosts without the iOS SDK.
#[cfg(not(target_os = "ios"))]
fn main() -> std::process::ExitCode {
    eprintln!("aulora-push runs on iOS. See rust/apps/mobile-ios/README.md.");
    std::process::ExitCode::FAILURE
}
