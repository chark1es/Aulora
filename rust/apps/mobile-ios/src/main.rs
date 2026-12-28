//! Aulora for iOS. The library has everything, so that the checks can use its parts.
#[cfg(target_os = "ios")]
fn main() {
    aulora_mobile_ios::app::main();
}

/// Keeps `cargo build --workspace` working on hosts without the iOS SDK.
#[cfg(not(target_os = "ios"))]
fn main() -> std::process::ExitCode {
    eprintln!("aulora-mobile-ios runs on iOS. See rust/apps/mobile-ios/README.md.");
    std::process::ExitCode::FAILURE
}
