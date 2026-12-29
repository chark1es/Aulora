#!/usr/bin/env bash
# Shows on simulators what the real checks stand on:
#   1. An app that is only signed ad hoc has a keychain, with entitlements in the program.
#   2. Apple's test runner runs a check that is written in Rust, and the check can fail.
#   3. The app itself opens, and passes every check.
#   ./prove.sh <iOS version>...     such as 18.5 26.2
# With $AULORA_SERVER, the address of what server.sh has started, it does something else on the
# same simulators: it opens the app and runs the checks that need a server. $AULORA_AUTHORITY is
# then the certificate of the server's authority.
# Every log and a picture of the app go to $AULORA_EVIDENCE, if that is set.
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
platform=$(xcrun --sdk iphonesimulator --show-sdk-platform-path)
work=$(mktemp -d)
evidence=${AULORA_EVIDENCE:-$work/evidence}
mkdir -p "$evidence"
runs=0
said=()
# With a place in it, as a camera writes it. Made up, like everything on the server.
photo=$work/aulora-photo.jpg
# How long each start of the runner took.
starts=()
# Xcode takes up to a minute after a failure to collect diagnostics of the whole system. Most
# failures here are on purpose, and a check keeps the screen of its own.
diagnostics=()
usage=$(xcodebuild -help 2>&1 || true)
if [[ "$usage" == *-collect-test-diagnostics* ]]; then
  diagnostics=(-collect-test-diagnostics never)
else
  echo "This xcodebuild always collects diagnostics after a failure, which takes long."
fi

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

# <folder> <app> <text to look for, or what a check with the server leaves out>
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
		<key>UITargetAppPath</key><string>$2</string>
		<key>PreferredScreenCaptureFormat</key><string>screenshots</string>
		<key>SystemAttachmentLifetime</key><string>deleteOnSuccess</string>
		<key>UserAttachmentLifetime</key><string>deleteOnSuccess</string>
		<key>EnvironmentVariables</key>
		<dict>
			<key>AULORA_APP</key><string>$(plutil -extract CFBundleIdentifier raw -o - "$2/Info.plist")</string>
			<key>AULORA_LOOK_FOR</key><string>$3</string>
			<key>AULORA_SERVER</key><string>${AULORA_SERVER:-}</string>
			<key>AULORA_PHOTO</key><string>$photo</string>
			<key>AULORA_PICTURES</key><string>$(cd "$evidence" && pwd)/$version-run-$runs</string>
		</dict>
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

# <folder> <simulator> <app> <text to look for> [<class>[/<check>]]... Leaves how many passed and
# failed, how long it took, and the log. One start of the runner, whatever number of checks.
run_checks() {
  local result=$1/result.xcresult summary=$1/summary.json begun=$SECONDS only=() names one again
  if [[ $# -lt 5 ]]; then
    only=(-only-testing:Checks/AuloraChecks)
  else
    for one in "${@:5}"; do only+=("-only-testing:Checks/$one"); done
  fi
  names=${only[*]#-only-testing:Checks/}
  runs=$((runs + 1))
  log=$evidence/$version-run-$runs.log
  rm -rf "$result" "$summary"
  passed=0 failed=0
  describe_run "$1" "$3" "$4"
  for again in once more; do
    xcodebuild test-without-building -xctestrun "$1/checks.xctestrun" \
      -destination "platform=iOS Simulator,id=$2" -resultBundlePath "$result" \
      ${diagnostics[@]+"${diagnostics[@]}"} "${only[@]}" > "$log" 2>&1 ||
      echo "xcodebuild ended with $?"
    # The simulator didn't even start the app within a minute, which says nothing about it.
    if [[ $again == more ]] || ! grep -q "Timed out attempting to launch app" "$log"; then break; fi
    echo "The simulator was too slow to start the app. All of it runs once more."
    names+=" (twice, because the simulator was too slow to start the app)"
    mv "$log" "${log%.log}-too-slow.log"
    rm -rf "$result"
  done
  # Without the frames of a crash of xcodebuild itself, which hide the reason for it.
  grep -vE '^[[:space:]]*[0-9]+[[:space:]]+' "$log" | tail -n 150 || true
  if xcrun xcresulttool get test-results summary --path "$result" > "$summary"; then
    cat "$summary"
    passed=$(plutil -extract passedTests raw -o - "$summary" || echo 0)
    failed=$(plutil -extract failedTests raw -o - "$summary" || echo 0)
  fi
  took=$((SECONDS - begun))
  starts+=("iOS $version, start $runs: $took s for $names")
}

# <check>, with its class. What became of it in the last start, and after how many seconds.
# Nothing if it never ended, such as after a crash.
became() {
  sed -nE "s/.*Test Case '-\[${1/\// }\]' (passed|failed) \(([0-9.]+) seconds\).*/\1 \2/p" "$log" |
    tail -n 1
}

# What the simulator's system and the Mac know about a failed step.
explain() {
  local log=$evidence/$version-system-$runs.log minutes=$((took / 60 + 3))
  xcrun simctl spawn "$phone" log show --last "${minutes}m" --style compact --predicate \
    'process == "aulora-mobile-ios" OR process == "Probe" OR process == "XCTRunner" OR eventMessage CONTAINS "dev.spwnd.aulora"' \
    > "$log" 2>&1 || true
  echo "--- the last lines of the simulator's log"
  tail -n 60 "$log" | cut -c 1-300
  # What wall.rs says of a card that somebody carries.
  if grep -q 'aulora drag: ' "$log"; then
    echo "--- what became of the cards that were carried"
    grep 'aulora drag: ' "$log" | tail -n 60 | cut -c 1-300
  fi
  echo "--- crash reports"
  find ~/Library/Logs/DiagnosticReports \( -name 'aulora-mobile-ios*' -o -name 'Probe*' \
    -o -name 'XCTRunner*' -o -name 'xcodebuild*' \) -mmin "-$((minutes + 2))" -print -exec cp {} "$evidence" \; || true
}

# <name> <command>...
step() {
  local name=$1 works="works"
  shift
  noticed=
  echo "::group::iOS $version: $name"
  "$@" || { works="DOESN'T WORK"; worked=1; explain; }
  echo "::endgroup::"
  said+=("iOS $version: $name: $works${noticed:+, by “${noticed}”}")
  [[ "$works" == works ]]
}

# <folder> <simulator> <app>. The check passes, and fails when it should.
can_fail() {
  run_checks "$1" "$2" "$3" Ready AuloraChecks/testShows
  [[ "$passed/$failed" == 1/0 ]] || return 1
  run_checks "$1" "$2" "$3" "Not there" AuloraChecks/testShows
  [[ "$passed/$failed" == 0/1 ]] && grep -q "doesn't show" "$1/summary.json"
}

# What the audit has to find in the probe. The order differs between versions of iOS.
faults='“Contrast failed” “Hardly to be seen”
“Dynamic Type font sizes are unsupported” “Hardly to be seen”
“Dynamic Type font sizes are unsupported” “Ready”
“Element has no description” “”'

# <folder> <simulator> <app>. The audit finds all that is wrong with the probe, and nothing else.
finds_faults() {
  local found
  run_checks "$1" "$2" "$3" "" AuloraProbeChecks/testAudit
  found=$(sed -nE 's/.*checks: the audit found (“[^”]*”) .*, about (“[^”]*”), element type .*/\1 \2/p' "$log" |
    LC_ALL=C sort -u)
  [[ "$passed/$failed" == 0/1 && "$found" == "$faults" ]] && return 0
  printf 'It found:\n%s\n' "$found"
  return 1
}

# <folder> <simulator> <app>. The screen of a made-up call, once while the app hides itself, once
# pages in place of it that change before anybody sees them, and once with another call that rings on
# top of what somebody has to read, which has to be noticed.
call_stays() {
  run_checks "$1" "$2" "$3" "" AuloraProbeChecks/testCall
  [[ "$passed/$failed" == 1/0 ]] || return 1
  local what
  for what in hidden pages; do
    run_checks "$1" "$2" "$3" "$what" AuloraProbeChecks/testCall
    [[ "$passed/$failed" == 1/0 ]] || return 1
  done
  run_checks "$1" "$2" "$3" covered AuloraProbeChecks/testCall
  [[ "$passed/$failed" == 0/1 ]] && grep -q "It can be read" "$1/summary.json"
}

# <folder> <simulator> <app> <text>. One that isn't found must not go unnoticed.
passes() {
  local count
  count=$(sed -n '/AuloraChecks"/,/^    }/p' "$here/check.rs" | grep -c '^        test[A-Z][A-Za-z]*: ')
  run_checks "$@"
  [[ "$passed/$failed" == "$count/0" ]]
}

# <folder> <simulator> <app> <check> <passed/failed> [<step>]. One check with the server. It
# leaves out that step, such as what somebody else does meanwhile, and has to notice. One that
# failed before it got there has shown nothing. Why it failed stands in the summary, because only
# a person can tell whether that is what the step is about.
with_server() {
  run_checks "$1" "$2" "$3" "${6:-}" "AuloraServerChecks/$4"
  noticed=$(plutil -extract testFailures.0.failureText raw -o - "$1/summary.json" 2>/dev/null |
    tr '\n' ' ' | cut -c 1-200) || noticed=
  if [[ -n "${6:-}" ]] && ! grep -qF "checks: this run leaves out $6" "$log"; then
    echo "$4 never got to the step that it leaves out: $6"
    return 1
  fi
  [[ "$passed/$failed" == "$5" ]]
}

# <folder> <simulator> <app> <name>, and for each check with the server: <check>
# <passed|failed> <what that shows>. They share one start of the runner, which takes longer than
# most checks. Each has a line of its own, and one that fails doesn't keep the others from
# running. XCTest runs them by the alphabet, so none may count on what another one has left.
together() {
  local at=("$1" "$2" "$3") name=$4 each only=() i came broken=
  shift 4
  each=("$@")
  for ((i = 0; i < ${#each[@]}; i += 3)); do only+=("AuloraServerChecks/${each[i]}"); done
  echo "::group::iOS $version: $name"
  run_checks "${at[@]}" "" "${only[@]}"
  for ((i = 0; i < ${#each[@]}; i += 3)); do
    came=$(became "AuloraServerChecks/${each[i]}")
    if [[ "${came% *}" == "${each[i + 1]}" ]]; then
      said+=("iOS $version: ${each[i + 2]}: works")
      if [[ "${each[i + 1]}" == passed ]]; then proven+="${each[i]} "; fi
      continue
    fi
    said+=("iOS $version: ${each[i + 2]}: DOESN'T WORK, ${each[i]} ${came:-never ended}")
    broken=yes
    # Its own part, which can be far from the end of the log.
    echo "--- ${each[i]}"
    sed -nE "/ ${each[i]}\]' started/,/ ${each[i]}\]' (passed|failed)/p" "$log" | tail -n 60
  done
  if [[ -n "$broken" ]]; then
    worked=1
    explain
  fi
  echo "::endgroup::"
  [[ -z "$broken" ]]
}

# A check that nobody has to pass would go unnoticed.
all_proven() {
  local all one missing=
  all=$(sed -n '/AuloraServerChecks"/,/^    }/p' "$here/check.rs" |
    sed -nE 's/^ *(test[A-Za-z]+): .*/\1/p')
  [[ -n "$all" ]] || return 1
  for one in $all; do
    [[ "$proven" == *" $one "* ]] || missing+=" $one"
  done
  if [[ -n "$missing" ]]; then
    echo "These haven't passed:$missing"
    return 1
  fi
}

# <folder> <simulator> <app>. Each check also runs once where it has to fail, so that it can't
# pass by itself. Those that have to pass go into one start. One with a step left out has a
# start of its own, because that step is left out for the whole start.
check_server() {
  local run=(with_server "$1" "$2" "$3") all=(together "$1" "$2" "$3")
  proven=" "
  "${all[@]}" "before the simulator knows the server's authority" \
    testServerRefused passed "a certificate that isn't good is refused and explained" \
    testServerSignIn failed "nobody signs in where the authority isn't known" || true
  xcrun simctl keychain "$2" add-root-cert "$AULORA_AUTHORITY"
  "${all[@]}" "before anyone is signed in" \
    testServerMessage failed "there is nowhere to write before that" \
    testServerRefused failed "no reason to refuse a certificate is made up" \
    testServerStays failed "nobody is signed in before they do it" || true
  # The others need it.
  "${all[@]}" "signing in" \
    testServerSignIn passed "someone signs in and sees the lists" || return 0

  step "no list of devices is made up" "${run[@]}" testAccountLook 0/1 devices || true
  step "nobody is signed out without a yes" "${run[@]}" testAccountSignOut 0/1 "sign out" || true
  step "nothing comes in while nobody writes" "${run[@]}" testServerNews 0/1 chat.send || true
  step "nobody comes back to a conversation that they never opened" \
    "${run[@]}" testServerReturns 0/1 conversation || true
  step "no rows are made up before they come" "${run[@]}" testServerLate 0/1 rows || true
  step "a page that didn't end the app isn't closed" \
    "${run[@]}" testServerGivesUp 0/1 end || true
  step "a card that goes elsewhere isn't in the next column" \
    "${run[@]}" testBoardMove 0/1 move || true
  step "a card that nobody carries stays" "${run[@]}" testBoardCarry 0/1 carry || true
  step "nobody else's title is made up" \
    "${run[@]}" testBoardTwoWrite 0/1 board.update_card || true
  step "a board that nobody takes away stays" "${run[@]}" testBoardLost 0/1 board.share || true
  step "a meeting that nobody cancels stays" \
    "${run[@]}" testMeetingComes 0/1 meetings.cancel || true
  step "no draft of a meeting is made up" "${run[@]}" testMeetingPlan 0/1 type || true
  step "a message that isn't an answer doesn't look like one" \
    "${run[@]}" testTalkAnswer 0/1 reply || true
  step "no members come by themselves" "${run[@]}" testTalkMembers 0/1 swipe || true
  step "another emoji isn't taken for the right one" \
    "${run[@]}" testTalkReaction 0/1 rocket || true
  step "nobody else's reaction is made up" "${run[@]}" testTalkReaction 0/1 chat.react || true
  step "the search finds nothing that nobody wrote" \
    "${run[@]}" testTalkSearch 0/1 chat.send || true
  step "nobody hears of calls without asking" "${run[@]}" testTalkNoCalls 0/1 call || true
  # Among the simulator's own photos, it is the only new one.
  local photos=()
  if step "the phone has a photo" xcrun simctl addmedia "$2" "$photo"; then
    step "no photo is sent that nobody picked" "${run[@]}" testTalkPhoto 0/1 photo || true
    step "a photo that still says its place is noticed" \
      "${run[@]}" testTalkPhoto 0/1 cleaning || true
    step "no photo is added without an answer" "${run[@]}" testDriveAdds 0/1 answer || true
    step "a photo in Drive that still says its place is noticed" \
      "${run[@]}" testDriveAdds 0/1 cleaning || true
    photos=(
      testDriveAdds passed "a photo goes to a channel's files after the answer, without its place"
      testTalkPhoto passed "a photo is sent without its place, and opened"
    )
  else
    said+=("iOS $version: no photo was sent, because the phone has none")
  fi
  step "no other columns of a table come by themselves" \
    "${run[@]}" testDriveReads 0/1 columns || true
  step "a note doesn't have what nobody typed" "${run[@]}" testNoteWrite 0/1 type || true
  step "no change of somebody else is made up" \
    "${run[@]}" testNoteTwoWrite 0/1 notes.update || true
  step "no draft is made up" "${run[@]}" testNoteStays 0/1 type || true
  step "a note opens to be read if nobody wrote in it" \
    "${run[@]}" testNoteOpens 0/1 edit || true
  step "a text doesn't grow by itself" "${run[@]}" testNoteGrows 0/1 type || true
  step "notes that nobody takes away stay" \
    "${run[@]}" testNoteLost 0/1 access.unassign_role || true

  "${all[@]}" "signed in" \
    testAccountLook passed "they see where they are signed in, and a question before the end" \
    testBoardCarry passed "a finger carries a card into the next column" \
    testBoardLost passed "a lost board goes, and the words for it stay" \
    testBoardMove passed "a card is made, moved, and found with a swipe" \
    testBoardTwoWrite passed "someone decides between two titles" \
    testMeetingComes passed "a meeting comes, changes and goes, in the calendar too" \
    testMeetingPlan passed "a meeting is planned, and a draft is there after the app was ended" \
    testServerGivesUp passed "a page that ended the app isn't opened again" \
    testServerLate passed "iOS finds rows that come after it has looked" \
    testServerMessage passed "they read and answer a message" \
    testServerNews passed "what somebody else writes comes in" \
    testServerReturns passed "the app opens there again, and the lists are behind it" \
    testServerStays passed "they are still signed in after a restart" \
    testDriveReads passed "a table is found by its name, and read" \
    testNoteWrite passed "a note is written, marked and read" \
    testNoteTwoWrite passed "two write in a note, and the cursor stays" \
    testNoteStays passed "a draft is there after the app was ended" \
    testNoteOpens passed "a note opens in its fields, also if its text comes late" \
    testNoteGrows passed "a text grows while someone types, and the cursor stays" \
    testNoteLost passed "lost notes go, and the words for them stay" \
    testNoteTyping passed "a letter is as fast in a long note" \
    testTalkAnswer passed "they answer one message" \
    testTalkAudit passed "everyone can use the conversations" \
    testTalkMembers passed "a swipe leads from a conversation to its members" \
    testTalkNoCalls passed "a server without calls says so" \
    ${photos[@]+"${photos[@]}"} \
    testTalkReaction passed "an emoji is found by its name, and said by it" \
    testTalkSearch passed "the search leads to a message, and back" \
    testTalkTitle failed "the usual letters aren't taken for the largest ones" || true
  # Also if it was too slow.
  said+=("iOS $version: $(grep -ohm 1 'measured: .*' "$log" || echo 'measured: nothing')")
  xcrun simctl ui "$2" content_size accessibility-extra-extra-extra-large || true
  "${all[@]}" "with the largest letters" \
    testTalkTitle passed "a title keeps its place beside its buttons" || true
  xcrun simctl ui "$2" content_size large || true
  # Nobody is signed in after it.
  "${all[@]}" "at the end" \
    testAccountSignOut passed "signing out leaves nothing" \
    testAccountTwo passed "one of two signs out, and only theirs goes" || true
  step "every check has a step that it has to pass" all_proven || true
}

# <simulator> <app>. Without the test runner, to tell the app's faults from the runner's.
opens() {
  local id program pid alive=1 name=$evidence/$version-app
  id=$(plutil -extract CFBundleIdentifier raw -o - "$2/Info.plist")
  program=$(plutil -extract CFBundleExecutable raw -o - "$2/Info.plist")
  xcrun simctl install "$1" "$2" || return 1
  pid=$(xcrun simctl launch --stdout="$name.out" --stderr="$name.err" "$1" "$id") || return 1
  pid=${pid##* }
  sleep 10
  # The simulator's programs are the Mac's own.
  if kill -0 "$pid"; then alive=0; fi
  xcrun simctl io "$1" screenshot "$name.png" || true
  cat "$name.out" "$name.err" || true
  if [[ "$alive" != 0 ]]; then
    echo "The app has ended by itself."
    # macOS takes a moment to write it.
    sleep 10
    find ~/Library/Logs/DiagnosticReports -name "$program*" -mmin -5 -exec cp {} "$evidence" \; || true
    head -c 6000 "$evidence/$program"* || true
  fi
  xcrun simctl terminate "$1" "$id" || true
  return "$alive"
}

# <simulator> <log>. Starts the probe for a moment, and waits until it has said something. Its
# words go to a file, because a terminal can lose them when the program ends at once.
start_once() {
  rm -f "$2"
  # It can have ended before simctl has seen it, which simctl calls an error.
  SIMCTL_CHILD_AULORA_ONCE=1 xcrun simctl launch --terminate-running-process \
    --stdout="$2" --stderr="$2.err" "$1" "$probe_id" || true
  for _ in {1..40}; do
    if grep -q "wrote" "$2" 2>/dev/null; then break; fi
    sleep 0.5
  done
  cat "$2" "$2.err" || true
}

# <simulator> <app>. A second start reads what the first one wrote.
keeps() {
  xcrun simctl install "$1" "$2"
  start_once "$1" "$evidence/$version-keychain-1.out"
  sleep 2
  start_once "$1" "$evidence/$version-keychain-2.out"
  grep -q "was nothing, wrote true" "$evidence/$version-keychain-1.out" &&
    grep -q "was proof, wrote true" "$evidence/$version-keychain-2.out"
}

app=$("$here/../simulator.sh" --package | tail -n 1)
test -d "$app"
cargo build --locked -p aulora-mobile-ios --target "$triple" --example checks
entitlements=$work/entitlements.plist
sed "s/dev\.spwnd\.aulora\.rust-preview/$probe_id/g" \
  "$CARGO_TARGET_DIR/dev.spwnd.aulora.rust-preview.entitlements" > "$entitlements"
grep -q "$probe_id" "$entitlements"
cargo rustc --locked -p aulora-mobile-ios --target "$triple" --features trial --example probe -- \
  -C "link-arg=-Wl,-sectcreate,__TEXT,__entitlements,$entitlements"
package_probe "$work"
package_checks "$work/checks" "$built/libchecks.dylib"
if [[ -n "${AULORA_SERVER:-}" ]]; then
  node "$here/../../mobile-android/device/server/photo.mjs" "$photo"
fi

worked=0 took=0
for version in "$@"; do
  runtime=com.apple.CoreSimulator.SimRuntime.iOS-${version//./-}
  phone=$(xcrun simctl create "Proof $version" "iPhone 16" "$runtime")
  xcrun simctl bootstatus "$phone" -b
  # Without these, no key can be found: a Mac's keyboard hides the phone's own, and iOS first
  # explains how to swipe over it.
  defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool false
  xcrun simctl spawn "$phone" defaults write com.apple.keyboard.preferences \
    DidShowContinuousPathIntroduction -bool true
  if [[ -n "${AULORA_SERVER:-}" ]]; then
    if step "the app opens and goes on" opens "$phone" "$app"; then
      check_server "$work/checks" "$phone" "$app"
    fi
    xcrun simctl shutdown "$phone"
    continue
  fi
  step "the keychain keeps a sign-in" keeps "$phone" "$work/Probe.app" || true
  # Each of the others takes minutes, and none can pass without this.
  if step "the app opens and goes on" opens "$phone" "$app"; then
    step "the runner runs a Rust check, which can fail" \
      can_fail "$work/checks" "$phone" "$work/Probe.app" || true
    step "an audit finds what nobody can use" \
      finds_faults "$work/checks" "$phone" "$work/Probe.app" || true
    step "a call keeps what has to be seen, with any letters" \
      call_stays "$work/checks" "$phone" "$work/Probe.app" || true
    step "the app passes every check" passes "$work/checks" "$phone" "$app" \
      "Enter the address of your workspace’s server." || true
  fi
  xcrun simctl shutdown "$phone"
done
printf '%s\n' "${said[@]}" ${starts[@]+"${starts[@]}"}
if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  printf -- '- %s\n' "${said[@]}" ${starts[@]+"${starts[@]}"} >> "$GITHUB_STEP_SUMMARY"
fi
exit "$worked"
