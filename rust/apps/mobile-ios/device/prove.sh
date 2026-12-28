#!/usr/bin/env bash
# Shows on simulators whether the real checks can be built the way they are planned:
#   1. Apple's test runner runs a check that is written in Rust, and the check can fail.
#   2. An app that is only signed ad hoc has a keychain.
# For each, a second way is tried if the first doesn't work. The last lines say which did.
#   ./prove.sh <iOS version>...     such as 18.5 26.2
set -euo pipefail

if [[ "$(uname -s)/$(uname -m)" != Darwin/arm64 ]]; then
  echo "This needs an Apple silicon Mac with Xcode." >&2
  exit 1
fi

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
cd "$here/../../.."
triple=aarch64-apple-ios-sim
probe_id=dev.spwnd.aulora.probe
IPHONEOS_DEPLOYMENT_TARGET=$(/usr/libexec/PlistBuddy -c 'Print :MinimumOSVersion' "$here/../ios/Info.plist")
export IPHONEOS_DEPLOYMENT_TARGET
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target}
export CARGO_TARGET_DIR
built=$CARGO_TARGET_DIR/$triple/debug/examples
sdk=$(xcrun --sdk iphonesimulator --show-sdk-path)
platform=$(xcrun --sdk iphonesimulator --show-sdk-platform-path)
work=$(mktemp -d)
said=()

# The keys of an Info.plist: <file> <type> <identifier> <executable>
plist() {
  cat > "$1" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundlePackageType</key><string>$2</string>
	<key>CFBundleIdentifier</key><string>$3</string>
	<key>CFBundleExecutable</key><string>$4</string>
	<key>CFBundleName</key><string>$4</string>
	<key>CFBundleShortVersionString</key><string>1.0</string>
	<key>CFBundleVersion</key><string>1</string>
	<key>CFBundleSupportedPlatforms</key><array><string>iPhoneSimulator</string></array>
	<key>MinimumOSVersion</key><string>$IPHONEOS_DEPLOYMENT_TARGET</string>
	<key>LSRequiresIPhoneOS</key><true/>
	<key>UIDeviceFamily</key><array><integer>1</integer></array>
	<key>UILaunchScreen</key><dict/>
</dict>
</plist>
PLIST
  plutil -lint -s "$1"
}

# <folder>, with the probe that was built last
package_probe() {
  mkdir -p "$1/Probe.app"
  cp "$built/probe" "$1/Probe.app/Probe"
  plist "$1/Probe.app/Info.plist" APPL "$probe_id" Probe
  codesign --force --sign - "$1/Probe.app"
}

# <folder> <library with the checks>
package_checks() {
  local runner=$1/Checks-Runner.app
  local bundle=$runner/PlugIns/Checks.xctest
  mkdir -p "$1"
  cp -R "$platform/Developer/Library/Xcode/Agents/XCTRunner.app" "$runner"
  chmod -R u+w "$runner"
  plutil -replace CFBundleIdentifier -string dev.spwnd.aulora.checks.xctrunner "$runner/Info.plist"
  plutil -replace CFBundleName -string Checks-Runner "$runner/Info.plist"
  plutil -replace CFBundleExecutable -string XCTRunner "$runner/Info.plist"
  mkdir -p "$bundle"
  cp "$2" "$bundle/Checks"
  plist "$bundle/Info.plist" BNDL dev.spwnd.aulora.checks Checks
  codesign --force --sign - "$bundle"
  codesign --force --sign - "$runner"
}

# <folder> <text to look for>
describe_run() {
  cat > "$1/checks.xctestrun" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>__xctestrun_metadata__</key>
	<dict><key>FormatVersion</key><integer>1</integer></dict>
	<key>Checks</key>
	<dict>
		<key>IsUITestBundle</key><true/>
		<key>IsXCTRunnerHostedTestBundle</key><true/>
		<key>ProductModuleName</key><string>Checks</string>
		<key>TestHostPath</key><string>__TESTROOT__/Checks-Runner.app</string>
		<key>TestHostBundleIdentifier</key><string>dev.spwnd.aulora.checks.xctrunner</string>
		<key>TestBundlePath</key><string>__TESTHOST__/PlugIns/Checks.xctest</string>
		<key>UITargetAppPath</key><string>$work/plain/Probe.app</string>
		<key>EnvironmentVariables</key>
		<dict><key>AULORA_LOOK_FOR</key><string>$2</string></dict>
		<key>TestingEnvironmentVariables</key>
		<dict>
			<key>DYLD_FRAMEWORK_PATH</key>
			<string>$platform/Developer/Library/Frameworks:$platform/Developer/Library/PrivateFrameworks</string>
			<key>DYLD_LIBRARY_PATH</key>
			<string>$platform/Developer/usr/lib</string>
		</dict>
	</dict>
</dict>
</plist>
PLIST
  plutil -lint -s "$1/checks.xctestrun"
}

# <folder> <simulator> <text to look for>. Leaves how many passed and failed.
run_checks() {
  local result=$1/result.xcresult summary=$1/summary.json
  rm -rf "$result" "$summary"
  passed=0 failed=0
  describe_run "$1" "$3"
  xcodebuild test-without-building -xctestrun "$1/checks.xctestrun" \
    -destination "platform=iOS Simulator,id=$2" -resultBundlePath "$result" 2>&1 | tail -n 60 || true
  if xcrun xcresulttool get test-results summary --path "$result" > "$summary"; then
    cat "$summary"
    passed=$(plutil -extract passedTests raw -o - "$summary" || echo 0)
    failed=$(plutil -extract failedTests raw -o - "$summary" || echo 0)
  fi
}

# <folder> <simulator> <name>. True if the check passes, and fails when it should.
try_runner() {
  echo "::group::Runner, $3"
  local works=1
  run_checks "$1" "$2" Ready
  if [[ "$passed/$failed" == 1/0 ]]; then
    run_checks "$1" "$2" "Not there"
    if [[ "$passed/$failed" == 0/1 ]] && grep -q "doesn't show" "$1/summary.json"; then works=0; fi
  fi
  echo "::endgroup::"
  return "$works"
}

# <folder> <simulator> <name>. True if a second start reads what the first one wrote.
try_keychain() {
  echo "::group::Keychain, $3"
  local first second
  xcrun simctl uninstall "$2" "$probe_id" || true
  xcrun simctl install "$2" "$1/Probe.app"
  first=$(SIMCTL_CHILD_AULORA_ONCE=1 xcrun simctl launch --console-pty "$2" "$probe_id" 2>&1 || true)
  second=$(SIMCTL_CHILD_AULORA_ONCE=1 xcrun simctl launch --console-pty "$2" "$probe_id" 2>&1 || true)
  printf '%s\n' "$first" "$second"
  echo "::endgroup::"
  [[ "$first" == *"wrote true"* && "$second" == *"was proof, wrote true"* ]]
}

cargo build --locked -p aulora-mobile-ios --target "$triple" --example probe --example checks
package_probe "$work/plain"

# What Xcode does for the simulator: the entitlements are a part of the program, and the
# signature has none.
cat > "$work/entitlements.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>application-identifier</key><string>AULORACI00.$probe_id</string>
	<key>keychain-access-groups</key><array><string>AULORACI00.$probe_id</string></array>
</dict>
</plist>
PLIST
cargo rustc --locked -p aulora-mobile-ios --target "$triple" --example probe -- \
  -C "link-arg=-Wl,-sectcreate,__TEXT,__entitlements,$work/entitlements.plist"
package_probe "$work/entitled"

package_checks "$work/rust" "$built/libchecks.dylib"

# The smallest thing that a compiler lists as a test case. It only calls the same check.
cat > "$work/case.m" <<'OBJC'
#import <XCTest/XCTest.h>
void aulora_check(XCTestCase *test);
@interface AuloraChecks : XCTestCase
@end
@implementation AuloraChecks
- (void)testProbe { aulora_check(self); }
@end
OBJC
xcrun --sdk iphonesimulator clang -bundle -fobjc-arc \
  -target "arm64-apple-ios$IPHONEOS_DEPLOYMENT_TARGET-simulator" -isysroot "$sdk" \
  -F "$platform/Developer/Library/Frameworks" -L "$platform/Developer/usr/lib" \
  -framework XCTest -framework Foundation -framework CoreFoundation -lobjc -liconv \
  "$work/case.m" "$built/libchecks.a" -o "$work/case"
package_checks "$work/wrapped" "$work/case"

worked=0
for version in "$@"; do
  runtime=com.apple.CoreSimulator.SimRuntime.iOS-${version//./-}
  phone=$(xcrun simctl create "Proof $version" "iPhone 16" "$runtime")
  xcrun simctl bootstatus "$phone" -b

  if try_keychain "$work/plain" "$phone" "signed ad hoc"; then
    said+=("iOS $version: the keychain works, signed ad hoc")
  elif try_keychain "$work/entitled" "$phone" "with entitlements in the program"; then
    said+=("iOS $version: the keychain works, but only with entitlements in the program")
  else
    said+=("iOS $version: THE KEYCHAIN DOESN'T WORK")
    worked=1
  fi

  if try_runner "$work/rust" "$phone" "only Rust"; then
    said+=("iOS $version: the runner runs a check that is only Rust")
  elif try_runner "$work/wrapped" "$phone" "with a generated test case"; then
    said+=("iOS $version: the runner runs a Rust check, but only from a generated test case")
  else
    said+=("iOS $version: THE RUNNER DOESN'T RUN A RUST CHECK")
    worked=1
  fi
  xcrun simctl shutdown "$phone"
done
printf '%s\n' "${said[@]}"
if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then printf -- '- %s\n' "${said[@]}" >> "$GITHUB_STEP_SUMMARY"; fi
exit "$worked"
