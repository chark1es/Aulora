# iPhone app: plan

Written 28 December 2026, for milestone M6. The app replaces 1.x in the App Store under the same bundle ID.
Where this disagrees with [the architecture](architecture.md), the architecture wins. The desktop has a plan
of its own, `desktop-client.md`, and its rules for accounts, lost access and signing out hold here too.

## Who decides what

| Part | What it holds | Knows about |
| --- | --- | --- |
| [`aulora-account`](../../rust/crates/account/README.md) | Everyone who is signed in: connections, sign-ins, lists. Also the network's own thread | No UIKit |
| [`aulora-screens`](../../rust/crates/screens/README.md) | What every open screen shows and what a tap means, for both phones | No UIKit |
| `aulora-conversation`, `aulora-client-chat` | An open conversation, as data in and data out | No UIKit |
| [`aulora-storage`](../../rust/crates/storage/README.md) | One account's data on this phone, sealed | The disk |
| [`aulora-ui-uikit`](../../rust/crates/ui-uikit/README.md) | Stacks of screens, callbacks, text, speech, and who owns what between Rust and UIKit | UIKit, and no account |
| [`apps/mobile-ios`](../../rust/apps/mobile-ios/README.md) | The screens, the keychain, the certificate check, notices, sound | Everything |

What a screen shows and what a tap means is decided without UIKit and tested on Linux. UIKit draws it, and
reports what a person did. Everything that is the same on both phones is written once.

## Rules that every slice keeps

- **UIKit's own parts.** Navigation bars, back swipe, sheets, menus, text fields and text selection are the
  system's. Tokens give colors, fonts and spacing.
- **Every workspace keeps its stack.** Going to another workspace, or getting there by a notice, leaves the
  first as it was: what is open, how far it was scrolled, what was half written.
- **The app can end at any moment.** Drafts, unfinished edits and unsent messages go to the account's sealed
  store while someone types. Where someone was goes to a small file with IDs and no text. The next start
  brings back both.
- **Text that is being composed stays in its field.** Nothing redraws, resizes or replaces a field while it
  has marked text, and nothing is sent without it.
- **Focus, cursor and keyboard stay** through a rotation, another text size and another theme.
- **A tap counts for the row that was meant,** in lists, conversations, boards and the emojis. Pages with fields and
  forms follow it with their buttons too. While a finger is there, the rows stay. If they moved in the 0.4 seconds
  before it came down, as when the line about the connection comes or goes, the row counts that lay there before, and
  none if that one is gone. A part of a message, such as a reaction, only counts if the message hasn't moved.
  `aulora_screens::aim` decides this for both phones, and `touches` tells it where the rows are.
- **Nobody answers a call by accident.** What comes by itself gets no finger for its first 0.4 seconds, and lets none
  through to what lies below: the card of a call that rings, the place where it lay if it goes by itself, a whole screen
  in place of another, and other buttons on a call's page. The window decides that when the finger comes down, in `gate`.
  What a tap has asked for waits for nothing, and neither does a screen reader, which has read the button out.
- **Lost access removes** what it showed at once, on every stack. Only `News::Closed` means that.
- **Signing out** ends the connection first and asks before unsent work would go. Then everything of the account is
  deleted. The same happens without a question once the server says that somebody signed this phone out from another
  device, or that the account is deleted or has no place in the workspace any more. An app that ends meanwhile finishes
  it at the next start.
- **A session that only ran out**, or that ended because of a new password, costs nobody a draft. The account stays in the
  list with "Sign in again" and "Remove from this phone", and shows nothing else. If the server gives no reason, it is
  the same. So whoever has lost a phone signs it out in the list of devices: a new password deletes nothing there, and the
  page for it says so. Whenever the app is opened, it asks whether such an account is gone for good meanwhile.
- **What waits, says so.** Offline, sending and refused are words on the screen, and VoiceOver hears each
  change once.
- **A check has to be able to fail.** Each check in the simulator is also run once against a planted fault.

## Slices

Each is one or more PRs. Host tests cover refusal, retry, a restart and lost access. The simulator job covers
what only UIKit shows.

| | What someone sees at the end | Needs |
| --- | --- | --- |
| **0. Foundation** | Nothing new. The rules of memory, stacks, text, saved state, keychain, certificate check and the network's thread | `aulora-account` (#223) |
| **1. The simulator job** | Nothing new. CI opens the app from outside and checks it, on an older iOS and the newest | 0 |
| **2. Signing in** | Adding a workspace by its address. Password, second factor, a provider in the system's sign-in sheet, registering, a new password. Still signed in after a restart | 0 |
| **3. Workspaces and lists** | Several workspaces with a switcher, channels and conversations with their counts, joining with an invite, signed-in devices, signing out | 2 |
| **4. Reading** | Messages, older ones on the way up, threads, typing, where the unread begin. Cached content at once and offline | 3, `aulora-conversation` |
| **5. Writing** | Send, answer, edit, delete, react, mention. Drafts and unsent messages survive everything | 4 |
| **6. Finding** | Search over people, conversations and messages, links to a message | 4 |
| **7. Files** | Camera, photos, videos, documents and the clipboard, previews, PDFs, saving and sharing | 5 |
| **8. Notices** | Push, badges over all workspaces, do not disturb, and the way from a notice to its message | 3, the relay, the owner's key |
| **9. Calls** | Everything that 1.x has, in [five parts](#calls): sound, others' pictures, the own camera, picture-in-picture, sharing the phone's screen | 3, `crates/media` |
| **10. Board, Notes, GitHub, Calendar** | Each as a section of its own | 3, one after the other |
| **11. Drive, meetings, moderation, bots' messages** | As in the [release matrix](feature-audit.md#platform-release-matrix) | 3 |
| **12. The store** | In place over 1.x: profiles taken over, recovery file kept for Files, review mode, signed builds | all |

4 to 11 can run beside each other once 3 is done, except where a row names another. The offline demo stays
until slice 4 shows the same, because its checks for typing and composition are worth keeping.

## The simulator job

One job on one Mac, on `macos-15`. That image has iOS 18.5 and 26.2, so nothing has to be downloaded. Goal:
under 20 minutes with a warm cache.

1. **Before the Mac:** Linux lints `ui-uikit` and runs every host test. The Mac starts only if that passed.
2. **Build once:** the app, the checks and the server for this Mac, with one cache. Building the server cold
   takes longest, so the cache is saved on `main`.
3. **The checks are Rust too.** They drive the app with Apple's XCUIAutomation through `objc2`, from a process of
   their own, as Android's device tests do. `xcodebuild test-without-building` runs them. No Xcode project and
   no Swift.
4. **Both systems, one after the other,** on the same build.

| Check | How it can fail |
| --- | --- |
| Name, role and size of every control, at the standard and the largest text size, in portrait and landscape | Apple's own accessibility audit, and 44 points |
| Typing with composition, on the system's Japanese keyboard | Text that is lost, doubled or sent half |
| Rotation, another theme and text size while typing | Focus, cursor or text are gone |
| The app killed and opened again | Another screen, a lost draft |
| Right to left, with the pseudo-language that iOS has for it | A control on the wrong side |
| Signing in against the real server, and a session that ends there | Whatever breaks between the two |
| 100 reopens and 100 times in and out of a conversation | Apple's `leaks`, and the number of our objects by class in `heap` |

What it can't show: real keyboards, VoiceOver by ear, sound, push, smoothness. Those stay with the phones.

**Proven on 28 December 2026, on iOS 18.5 and 26.2:** Apple's test runner runs a bundle that is only Rust, with a
test case that no compiler has listed, and reports its failure. An app that is only signed ad hoc is refused by
the keychain (-34018). It works with made-up entitlements in a section of the program, which is what Xcode does
for the simulator too. `simulator.sh` adds them.

**What the job checks today:** the keychain, that a check can fail, that the app opens and goes on, the keyboard of
the address field, typing while the phone is turned, a server that is away, a link that starts the app or finds it
open, and Apple's accessibility audit in both directions, each once the screen has come to rest. What the audit finds
fails the check, with the element, its place and a picture. In the offline demo of `demo.aulora.example`, it also plays
a film and a sound, on their own screens and in their message, pauses both, and sees that only one of them plays and
that neither goes on after its screen or its conversation.
A small app beside it shows the screen of a made-up call, because the simulator has no LiveKit: the sentences about a
transcript and the way out have to stay when somebody scrolls, also with the largest letters.
If the app doesn't open, it skips the rest on that iOS. Every log and a picture of the app are kept for
seven days. The other rows of the table are still to come.

**With a server** there is a job of its own, [Rust iPhone app with a server](../../.github/workflows/rust-ios-server.yml),
because it takes long. [`server.sh`](../../rust/apps/mobile-ios/device/server.sh) starts the real server on the Mac, with
the workspace of Android's checks. The job signs in, starts the app again, and answers a message. Before that it runs
each check once where it has to fail: before the simulator knows the server's authority, or before anyone is signed in.
A new check goes into [`server.rs`](../../rust/apps/mobile-ios/device/server.rs) and into `check_server` in `prove.sh`.
It begins with `lists`, because the app opens where it was in the check before. When a check fails, a picture of the
screen and a description of every element on it are kept as `<iOS>-run-<number>-<check>-failed`.
**A start of the runner takes longer than most checks.** So all checks that have to pass share one, in `together`, and
only one with a step left out has its own. XCTest runs them by the alphabet, and none may need what another one has left.
[`sections.mjs`](../../rust/apps/mobile-ios/device/sections.mjs) adds a library of notes and a board, and
[`act.mjs`](../../rust/apps/mobile-ios/device/act.mjs) does something there as somebody else, such as changing a note or
taking a right away. It also listens on the Mac, so that a check can have somebody do that while the app is open, with
`does` in `server.rs`. `prove.sh` can have a check leave such a step out, and then it has to fail. `asks` and
`fetches` are for what somebody else can see, such as whether a photo still says where it was taken. There is no Docker on
these Macs, so [`bucket.mjs`](../../rust/apps/mobile-ios/device/bucket.mjs) keeps the files in place of MinIO.

**Conversations** have their checks in [`talk.rs`](../../rust/apps/mobile-ios/device/talk.rs): answering, an emoji found by
its name, a photo from the library, the search and its way back, and a server without calls. Apple's audit then looks at
each of those screens. That it can find something at all, it shows on the probe, which has two faults on purpose. One check runs with
the largest letters, also while someone writes, and keeps pictures for people to look at.

**Boards** have theirs in [`boards.rs`](../../rust/apps/mobile-ios/device/boards.rs): it makes and moves a card, writes the
same title as somebody else, and loses a board in the middle of a sentence. Android's checks do the same.

**Notes** have theirs in [`notes.rs`](../../rust/apps/mobile-ios/device/notes.rs): writing with a button for Markdown and
"Undo", somebody else who writes at the same time, a draft after the app was ended, a text that grows, and lost access.
One opens a note before its text has come from the disk, which iOS once took for a page without anything on it.

**A table without rows stays empty for iOS.** If it looks into one before the first row is there, it remembers that. The
rows come and everybody sees them, but VoiceOver never finds them until the screen is left. That happened to every kind of
list on a slow start. So `has_rows` in `ui-uikit` keeps a table out of its reach for as long as it is empty. Whoever adds
a table calls it whenever rows come or go. That alone wasn't enough on iOS 26: the app itself named the table when it
said that another screen is shown, and in both starts that failed iOS had taken hold of it before anybody had looked. So
`screen_changed` lays out the rows first, and names no table without any. Left to luck, few starts show this. So
`testServerLate` and `testNoteOpens` hold the disk and the server, but for the sign-ins, with a file whose name they give
the app in `AULORA_HOLD`, look at the screen, and let go. Only a debug build knows of this.

**A lesson from it:** a method in Apple's documentation isn't always in the class. `UITextField` passes everything
about the keyboard on to something inside it, and `objc2` ends a debug build over that. `input` in `ui-uikit` sends
those messages.

## Calls

2.0 has everything in calls on phones that 1.x has. The audit had proposed to leave out cameras, screen capture and
picture-in-picture, but the owner wants every feature. Each part is a pull request of its own, in this order:

1. **Sound:** joining, mute, speaker, headset and Bluetooth, interruptions, taking over a seat, and going on when the
   phone is locked.
2. **Seeing others:** their cameras and shared screens, on the stage of `client-calls`. A shared screen can be made
   larger, and each picture is only loaded as large as its tile.
3. **The own camera,** front and back. It is off while the app is in the background, and the others see that.
4. **Picture-in-picture** while another app is in front. It opens by itself for whoever leaves the app while they see
   the call, and with a button. It shows what is in front, or a shared screen, or the first other person with a camera,
   and nothing else is loaded meanwhile. The own camera stays off there. iOS wouldn't let it film either, without the
   background mode "voip" or a permission from Apple. Without `Workspace::pip_video_enabled` there is no such window, and
   an open one closes.
5. **Sharing the phone's screen.** See [the proposal](#sharing-the-screen), which the owner decides on first.

Two rules for the pictures of calls, from a freeze on the desktop. `aulora_screens::seeing` keeps both, for both phones,
with a test for each that forces the bad order. On an iPhone the pictures go from the engine's threads straight to iOS,
through a renderer that Apple made for that, and the main thread only hears when one is turned:

- **The callback for a picture (`PlaneSink`) never waits for the main thread**, for example with `dispatch_sync`. It runs
  while the engine holds the picture's tile. If the main thread calls the engine at that moment, both wait for good.
- **At most one turn of the main thread waits for new pictures**, however many come, and after it the thread does
  something else first. On a slow phone the next picture is there before the last one is done. Otherwise no tap on
  "Mute" or "Leave call" gets through.

`aulora-screens` describes the stage and its pictures from the first part on, for both phones, so that nothing is built
twice.

**Whoever hid their background in 1.x never shows their room without being asked.** This is a condition for the third
part, on both phones. 1.9.2 leaves the choices for calls in `migration/v1/choices.json`, and 2.0 has no such effects yet.

- The choices are taken over and kept on the phone from the first part on, also before there is a camera, so that this
  one isn't lost.
- With such a choice the camera never goes on by itself. If someone turns it on, the engine leaves it off and says why,
  and the app asks: "Leave it off", or "Turn on the camera anyway".
- A yes is kept beside the choice, which stays as it was for the day when effects arrive.
- A test shows that nothing goes on by itself, and that nothing is sent before the yes.
- Until an app has said what 1.x left, with `Client::choices_from_1x`, the camera asks as well, and also if that can't be
  read. "Nothing" is an answer too, so an app says it at every start. Only without 1.x, or if nobody hid anything there,
  does the camera go on without this question.

### Sharing the screen

**A proposal, not decided yet.** Since iOS 27 there are two ways, and Apple has marked the older one as deprecated.

| | iOS 27 and later: [ScreenCaptureKit][sck] | iOS 12 to 26: [a broadcast extension][picker] |
| --- | --- | --- |
| Where it runs | In the app, as on a Mac | In a second process, with a limit of about 50 MB |
| How pictures get into the call | Straight to the engine | Through a shared folder of both, made smaller first |
| How someone begins | iOS's own picker: this app, another one, or everything | iOS's own button and sheet |
| What Apple wants | The background mode `screen-capture` | A new app ID, its profile, and the app group |
| Future | Apple's way from now on | Deprecated since iOS 27, and still there |

**Proposed: only the first way.** Whoever has an older iOS reads "Sharing your screen needs iOS 27." when they press the
button. They still see what others share. The second way would be a second program for iPhones that become fewer, with
the most fragile part of all: iOS ends that process without a word if it uses too much memory.

- **1.x:** by its code, an iPhone has the button there, and no extension that iOS would need for it. So probably nobody
  could share an iPhone's screen with 1.x. Somebody with 1.x on an iPhone can confirm that in a minute.
- **The person decides each time.** Only iOS's picker starts it. The app shows that the screen is shared for as long as it
  is, with a button to end it, also in the line above other screens. It ends with the call, whichever way that ends, and
  a test goes through all ways out as for the camera.
- **No sound of other apps at first.** It would go into the call beside the voice, and nobody hears yet how that sounds.

What nobody knows before it is tried on a real iPhone with iOS 27:

- whether the app can be built with the Xcode that we use now (26.2), which doesn't know this part of iOS 27. If not,
  the build needs Xcode 27 first
- whether Apple's review accepts the background mode `screen-capture` for calls without a question
- how warm the phone gets, and whether the call's sound suffers

If older versions of iOS have to be able to share as well, the second way comes on top of the first, not instead of it.

[sck]: https://developer.apple.com/documentation/screencapturekit/capturing-screen-content-on-ios
[picker]: https://developer.apple.com/documentation/replaykit/rpsystembroadcastpickerview

### When the app isn't in front

**Somebody can hide the app in the app switcher.** The setting belongs to the phone and is off at first. A plain cover
([`Front::cover`](../../rust/apps/mobile-ios/src/front.rs)) lies over the window as soon as the app isn't in front, because
the switcher shows the window itself before it shows a picture of it. The cover goes before the first frame that somebody
sees again. Four things to know:

- iOS doesn't say what has come to the front. So the cover also shows behind a question of the system or the Control
  Center.
- The cover lies over the page of a call and over the card of a call that rings too, because both say who is there.
  Whoever wants to answer comes back to the app first, or uses the notice. While it is covered, nobody can read the
  sentences about a transcript, so that time doesn't count.
- A call's small window is iOS's own and stays in front of everything. The setting says so. Only the workspace can turn such
  windows off.
- **Not tried yet, and only a real iPhone shows it:** that the small window still opens by itself, although the page that it
  grows out of is covered by then, that nobody sees the
  cover flash on the way back, and whether an open keyboard is in the picture. The cover doesn't reach the keyboard, which
  can suggest the last word that was typed.

A call goes on when the phone is locked or another app is in front, as it does in 1.x. This replaces the first plan,
in which calls lasted only while the app was in front: iOS stops an app soon after someone leaves it, so locking the
phone would have ended the call. The decision has two parts.

**The background mode for sound: yes.** `UIBackgroundModes` in Info.plist has `audio`, under these conditions:

- The app's audio session is active only while a call runs, so iOS keeps the app running only then.
- iOS shows its own sign for the microphone. The app never hides that something is being sent.
- Whoever comes back to the app finds its line about the call, with a way into it.
- The own camera pauses in the background, and the others see that it does.
- Whoever refuses the microphone can still listen.
- Something else can take the sound, such as a phone call, and iOS promises no word when that is over. So the app tries
  to get it back whenever it comes to the front, and the call has a button for it, "Go on". Android does the same.
- Android behaves the same, and has a notification for it.

**The sentences about a transcript stand above everything that scrolls.** Nobody hears a person before all of these
sentences have stood on their screen for three seconds. [`fitting`](../../rust/crates/screens/src/fitting.rs) decides
that for both phones: a text that is cut off, or that a ringing call lies on, doesn't count. With very large letters only
the first button and "Leave call" stay below, and the others scroll with the people.

**The background mode for pushes: yes.** `remote-notification` lets a push without a text take away a notice that was
read on another device. iOS starts the app for that without showing it. The app asks its server what is over, and shows
nothing. Apple drops some of these pushes, so the app asks again whenever somebody opens it.

**CallKit: not in 2.0.** It would add ringing like a phone call while the app is closed, and controls on the lock
screen. Ringing also needs Apple's special push for calls and a relay that sends it, estimated together at 5 to 8
person-weeks. Apple also demanded in 2018 that apps in the Chinese App Store switch it off, and developers still report
rejections over that. Without it, everyone has the same app. An incoming call is an ordinary notice, and shows by
itself while the app is open. CallKit can come later without rebuilding the rest, and then has to stay off in the
Chinese App Store.

### For the App Store review

For the review notes of the first build with calls. Cameras, picture-in-picture and sharing need words of their own when
they come:

> Aulora declares the background mode "remote-notification" so that a notification disappears from this device once the
> person has read the message on another one. Such a push shows nothing, and is used for nothing else.
>
> Aulora declares the background mode "audio" for voice calls between members of a workspace. When someone is in a call
> and locks the phone or opens another app, they go on hearing the others, and the others go on hearing them. The mode
> is not used for anything else: the audio session starts when someone joins a call, and ends with it. iOS shows its
> microphone indicator for as long as the microphone is on. The app asks for the microphone when someone first joins a
> call, and people who decline can still listen. Aulora does not use CallKit or PushKit.
>
> To try it: join a call in a voice channel on two devices, lock one of them, and speak on the other.

Before it is sent, compare it with what the build really does, above all the last two sentences of the first paragraph.

## What only the owner can provide

| What | For | When |
| --- | --- | --- |
| Apple team, distribution certificate and profile for `dev.spwnd.aulora` | Signed builds | Slice 12. A build for phones before that needs a development profile |
| Push key (APNs) for the bundle ID, in the relay | Notices | Slice 8 |
| TestFlight group, App Store texts, privacy answers, export compliance | Testers and review | From slice 5 on |
| An iPhone 15, and the oldest iPhone that should work | What the simulator can't show | From slice 2 on |
| Associated domain on the servers, or the decision to keep `aulora://` only | Links that open the app | Slice 3 |

## Open

- **The oldest iOS** is 18 for now, and the owner has the last word. The number is in one place,
  `MinimumOSVersion` in [Info.plist](../../rust/apps/mobile-ios/ios/Info.plist). 1.x runs on 16.4 and later, so
  this leaves out the iPhone 8, 8 Plus and X, and everyone who doesn't update. iOS 17 runs on the same phones as
  18, so it is no way in between. 16.4 would mean downloading that system for a check before each release.
- **VoiceOver in a list.** It loads all its rows again when one changes, which may move the focus. To be looked
  at on a phone.
- **iPad.** 1.x runs there, stretched, and Apple refuses an update that no longer does. So 2.0 does the same, and a
  layout with two columns comes later. No check opens the app on one yet.
