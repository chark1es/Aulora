# The Android app

Rust and native Android views. The app is being built in milestone M8, on what the [trial of
M7](#the-trial-of-m7) showed. The preview installs as
`dev.spwnd.aulora.preview`, next to the released app.

| Part | State |
| --- | --- |
| Adding a workspace: the server's address, password, second factor, registering, a provider in the system browser, a link for a new password | Written, with host tests for what it decides. Not checked on a device or against a real server yet |
| Workspaces, and the channels and conversations of each | The same. Names, topics and order, without unread counts |
| Signed-in devices, and signing them out | The same |
| Channels, conversations and threads: reading, writing, replies, reactions, edits, pins, drafts and the outbox | Written, with host tests and a check with the real server |
| Searching all messages. The index is on the phone. While the app is in front, it fills slowly on a connection that isn't metered and with a battery that isn't saved, and quickly while the search is open | The same |
| The licences of what others made, under Account | The same |
| Joining a workspace with an invite link or code, or without one where that is allowed | The same |

### Before a release

- Targeting Android 17 (API 37), with the checks on it. The app targets API 36 now.
- With calls: the statements for [Google Play](#what-google-play-asks) about sound in the background and sharing the screen, with three videos.
- Notices, and what [the packages for phones](../../../docs/rust-redesign/phone-packages.md) still wait for.

## Servers and certificates

A typed address means HTTPS, except on the phone itself. Before anything else goes to a server, the
app asks which version it runs.

Android decides whom to trust, by the same rules as for every other app. In addition the app trusts
certificate authorities that a person installed on the phone, because many teams run their own server
with their own authority. Android apps don't do that unless [they say so](res/xml/network.xml). When
Android refuses a certificate, the screen says why and that nothing was sent: it has expired, isn't
valid yet, was withdrawn, is for another address, or comes from an authority that the phone doesn't
know.

## Where sign-ins are kept

In `accounts` in `getNoBackupFilesDir()`, sealed with AES-256-GCM under a key that Android's key store
made and never gives out. After the last sign-out both the file and its key are gone.

The key store is a service of its own and can fail for a moment, so the app tries three times. If the
sign-ins still can't be opened, it says so and offers another try, and leaves the file alone. If they
can't be saved, it says that they won't last. An earlier file stays then, unless it would bring back an
account that left this phone. Nothing is ever written in the clear.

When the server ends a session, the account and everything that it showed disappear at once.

## Emojis

[`emoji`](src/ui/emoji.rs) draws all emojis in rows, with as many next to each other as fit the width and the phone's
text size. A long press, or TalkBack's action for it, offers the skin tones of one, and the hand at the top changes it
for all. At each start the app asks Android which emojis it can draw, and leaves out the others.

## Files in messages

What happens to a file is decided in [`aulora-screens`](../../crates/screens/README.md#files-in-messages), and its
`Helper` does the work on the disk in threads of its own. [`files`](src/files.rs) adds what only Android can do:

- **Adding.** `+` beside the field opens Android's own app for picking files, which has the photos too. It needs no
  permission, and the app can read only what someone picks. That is copied into the app's private folder, which is
  left out of backups, because Android soon takes the right to read it back.
- **Photos.** A picture up to 32 MB is read once before it is copied, for its size and for a small one of at most 640
  pixels that others see first. In a message, a HEIC photo becomes a JPEG, because few others can show it. One that this
  phone can't read goes as it is. Drive gets every photo as it is, with its name and its kind.
- **Places.** `Helper` takes the place and the camera out of photos and films once they are copied, so that only the clean
  file is on the phone. If that isn't possible, the file waits above the field with a question, and nothing of it leaves
  before someone has answered.
- **Pasting and dropping.** The field takes pictures of a keyboard, such as GIFs, and files from the clipboard or
  dragged over from another app. They go the same way as picked ones. What has words too is pasted as words. Whoever
  lends a file only for this moment does so until it is open.
- **Camera.** `+` offers the phone's camera app beside the files. It writes the photo into a folder of this app and may
  open nothing else there. The photo isn't in the gallery, and its copy goes once it is in the message. If Android ends
  the app while someone takes a photo, that photo is lost.
- **Sharing from other apps.** Text and files can be shared with this app. Someone chooses the conversation in the app,
  the text goes into its field, and the files are added there. Nothing is sent by itself.
- **Not everything is taken.** Another app can name any address. Paths, and addresses of this app itself, are
  refused, so that nobody can have it send its own files away.
- **Saving.** A file is loaded into the private folder and then put into Android's Downloads. Other apps see it once
  it is complete. "Open" then hands a film, a sound or a PDF to an app that shows it, by what the server found in the
  file and never by its name.

- **Films and sounds** play in their message and on the file's own screen, with `MediaPlayer`. It asks for the file in
  threads of its own, through `FileSource`, and waits there for parts that are still on their way. A film also goes as
  large as the window: a tap shows the controls, and a wide film turns the phone on its side. Captions in the file
  (3GPP timed text) are shown in the look and the language of Android's settings, if they are on there. Android's player
  finds no other kind in a file.
- **Other apps' sound** pauses while something plays here, and goes on after a pause or the end. A phone call, a call
  that rings and a headset that is pulled out pause ours. Android itself makes it less loud for a notification.
- **Pictures.** The first one of a message stands in its row, in a place that has the right size before it has come. A
  file has a screen of its own, with the picture in large. Android's `ImageDecoder` reads them in the size in which they
  are shown. [`pictures`](../../crates/screens/src/pictures.rs) decides which are loaded and which leave the memory.

Not there yet: PDFs in the app, making a picture larger with two fingers, and going on with
an upload while the app is closed. It goes on at the next start.

## How a screen comes about

1. [`aulora-screens`](../../crates/screens/README.md) knows where someone is and describes the screens, for
   the iPhone too. What it knows about servers and accounts comes from
   [`aulora-account`](../../crates/account/README.md), which the desktop uses as well. Neither has Android in
   it, so all of it runs in host tests. Each call says what happened, and returns what to do.
2. [`app`](src/app.rs) runs it on the main thread. It outlives the activities, so a rotation has nothing
   to save.
3. One background thread sends the requests, holds the live connections and writes the sealed file. It is
   `thread` in `aulora-account`, and [`net`](src/net/mod.rs) adds Android's key store and its judgement of
   certificates.
4. [`ui`](src/ui/mod.rs) draws what is [described](../../crates/screens/src/view.rs). A new form or list needs
   no Android code:

   | In `Shape` | Drawn by |
   | --- | --- |
   | Nothing else, also a question before something happens | [`form`](src/ui/form.rs) |
   | `is_list`, also one out of several | [`list`](src/ui/list.rs), with rows from [`row`](src/ui/row.rs): switches, ticks, people with their picture, pieces of a longer text |
   | `paper` | [`paper`](src/ui/paper.rs): fields for texts that others may change too, and rows below them |
   | `room`, `emojis`, `call` | [`talk`](src/ui/talk.rs) with its rows from [`message`](src/ui/message.rs), [`emoji`](src/ui/emoji.rs), [`call`](src/ui/call.rs) |

   A screen stays while its shape does. Buttons can change on it, and everything outside of `Shape`. Any other
   change builds a new screen, which takes the focus and the keyboard away.

Each workspace keeps what is open in it, and each list its place, while someone is in another workspace.
With more than one, every list has a button to switch. That lasts as long as the app's process.

### During a call

**The usual build has no call engine,** so it says that it can't make calls. `build.sh --calls` adds it: LiveKit and
libwebrtc, whose archive [`webrtc.py`](../../crates/media/webrtc.py) checks. The workflow *Rust Android app with calls*
builds that for real phones and says how large it is. It also has an emulator with Android 16 call someone in a browser,
through the real server and LiveKit ([call.rs](device/checks/call.rs)). **No real phone has made a call with it yet,**
and `--ship` refuses it until there is a libwebrtc without H.264.

libwebrtc has a Java half and a C++ half, which find each other by name:

- [`build.rs`](build.rs) has the linker keep and export the C++ functions that Java calls.
- [`webrtc.pro`](packaging/app/webrtc.pro) has the shrinker keep the Java classes that C++ looks for.
- `check-apk.sh --calls` looks for both in the finished package.

What Android needs around a call is in every build:

- [`call`](src/call.rs) keeps a service in the foreground with a notification: mute, leave, and a tap that opens the
  call. Android would take the microphone away behind another app without it. The service and the listeners are those
  of the trial.
- Android is asked for the microphone when someone wants to be heard, and for notifications after that. Whoever
  refuses the microphone can listen, and the service is then only for playback.
- **Nobody answers a call by accident.** Everything that comes by itself waits 0.4 seconds for a finger
  ([guard.rs](src/ui/guard.rs)): the card of a call that rings, the place where it lay once the caller has given up,
  other buttons on the page of a call, and a screen that takes another's place without a tap, such as when the others
  hang up. What counts is when the finger came down, and nobody gets a touch that came too early. What TalkBack presses
  counts at once. `aulora-screens` decides it and has the tests.
- **A call that rings** is a card over every screen ([`ring`](src/ui/ring.rs)), and what is below it stays usable.
  It rings only while the app is in front. Behind another app the notice does that. Android's silent mode and "Do not
  disturb" apply, and during a phone call it doesn't ring at all.
- [`sounds`](src/sounds.rs) plays the ringtone and the short sounds of a call. They are computed in
  [`aulora-media`](../../crates/media/README.md), so there are no files.
- A phone call interrupts the call. Another app that keeps the sound ends it.
- **Somebody can hide the app in the list of open apps** ([`hiding`](src/hiding.rs)). It is off at first, and belongs to
  the phone. From Android 13 on, the activity says that no picture may be taken for that list. Older versions only know a
  mark for the whole window, so it has it from the moment when something else is in front until somebody sees it again.
  Pictures that people take in the app itself always work. The small window of a call never has the mark.
- Every other screen has a line under its title that leads back to the call. It gives way to a keyboard together with
  the title.
- The sentences about a transcript stand above everything that scrolls. They count as shown only when all of their
  lines have room.

The rules for connections, signing in and addresses are the same on every platform and come from
[`aulora-api-client`](../../crates/api-client/README.md).

# The trial of M7

An activity of its own, `SpikeActivity`, which only the device tests open. It works offline and stays
until the app has screens that show the same. The directory shows each
conversation’s draft or latest message. Search matches conversation titles,
senders, messages and drafts, and each result shows the text that matched. Opening
a result goes to the newest matching message and highlights it until you send
something or leave the conversation. If the conversation has more matches, ↑ goes to
an older one and ↓ to a newer one, wrapping at the ends. “2/3” shows where you
are, counting from the oldest. Sending adds a message on this device only.

Tap a message to reply to it. The message field opens with “Replying to …” above it,
and Cancel ends the reply without changing your draft. Sending puts a short quote of
the message above your text. Until you send or cancel, the reply waits with the draft in
its own conversation. Touch and hold a message to copy its whole text, without
the sender.

Messages you sent have an Edit button, in every conversation. The sample messages don't.
Edit puts the whole message in an editor in place of the message field, including the
quote at the start of a reply. Save changes the message where it is. Cancel or Back
leaves it as it was, and so does Save if you changed nothing. Your draft and pending
reply return unchanged either way.

Nothing in it uses the network. “Offline” under each screen's title is the
reminder that nothing is delivered.

Drafts, pending replies, recent messages and the open conversation come back the next
time you open the app. They are stored on the device and the app doesn't encrypt them, so don't
enter real data. Uninstalling the app or clearing its storage deletes them.

**Audio** opens a check of the microphone and speaker. Start asks for the microphone,
then records and plays a quiet test tone until you press Stop, here or on the
notification. Meanwhile it asks for notifications, and never waits for that answer. It keeps going when you leave the app, and pauses while another app
uses the audio. Nothing is saved or sent. This is not a call: the call engine is separate.

Colors follow the system's light or dark setting.

## Decision note

**Rust with generated JNI can carry the Android app.** The device checks below show every
M7 criterion that an emulator can show, on the signed and shrunk release APK that CI
builds. No criterion needs the fallback. The milestone still needs two phones, for what is
[listed below](#what-the-two-phones-still-have-to-show).

CI runs the checks on three emulators whenever this code changes: Android 10, the
[oldest version](#the-oldest-android) that the app runs on, Android 16, which it targets, and Android 17. They drive
the app from an APK of their own, in another process. One thing in the app is built differently
for them: it can fill a conversation with synthetic messages. The phones' APK can't.

| Criterion | Evidence |
| --- | --- |
| Generated JNI for the activity, adapter, service and listeners | Tables in the [bridge generator](../../crates/bridge-generator/src/lib.rs). CI writes the code again and compares it with `generated` |
| Signed, shrunk release build | [check-apk.sh](check-apk.sh): valid signature, one signer, not debuggable, aligned for 16 KB pages, every class, method, field and callback that Rust names still there, unused ones gone. Every keep rule of ours comes from the generator |
| RecyclerView timeline | [timeline](device/checks/timeline.rs): 10,000 messages of mixed height in a few recycled rows. Older ones arrive above without moving the page. Keyboard focus comes back to a row that was recycled, or to the button in it. A rotation keeps the place, also in the middle of a tall message |
| Text composition and keyboard | [typing](device/checks/typing.rs): a scripted keyboard composes through Android's input connection. Japanese, emoji and right-to-left text are sent exactly once. The message field stays above the keyboard, even one that claims the whole screen. A keyboard that is late can't bring back what was sent. A rotation keeps the cursor and the keyboard |
| Accessibility | [accessibility](device/checks/accessibility.rs): every control on every screen has a name, role, state and action and is at least 48 dp, in portrait, in landscape and at the largest text size |
| Lifecycle | [lifecycle](device/checks/lifecycle.rs): rotation, process death, themes, and Back previewed, cancelled and finished |
| Foreground audio | [audio](device/checks/audio.rs): both permissions refused and granted, pausing for another app, losing the audio to one, switching through every output that the device has, and stopping. Audio counts as off only once Android has taken back the microphone |
| 100 reopens | [reopen](device/checks/reopen.rs): one activity left, no late callback, and fewer than 10 more global references, with audio starting and stopping on the way. A deliberate leak is noticed |
| Room for M8 | One module for each screen, over models without Android types that run in host tests |

### What the two phones still have to show

Use a Pixel 8 and a second phone from another maker, if possible with one of the versions between
those that CI runs.

- TalkBack, by ear: reading order, announcements and its gestures.
- Real keyboards, such as Gboard in Japanese and a floating or one-handed one.
- Real sound. The emulator's microphone never heard the test tone, so CI only shows that
  samples flow both ways. Also the earpiece, a headset and Bluetooth, plugged in and removed
  while audio is on, and a phone call that comes in.
- How smooth scrolling and Back feel. CI doesn't measure frame times.
- The four lists of checks by hand below.

### What the reopen check counts

It opens the app 50 times to warm up, counts, opens it 100 more times, and counts again.
The second count may be at most 9 higher, over all classes. Before each count, every process
on the device collects its garbage, because Android's own processes hold on to objects that
an activity shared with them until they do.

An earlier version failed, and it was measuring the wrong thing. It read `globals=` from the
VM's stack dump. That is the size of the VM's table and
[includes empty places](https://android.googlesource.com/platform/art/+/refs/heads/android16-release/runtime/indirect_reference_table.h),
so it shows the most references there ever were at once, not how many there are. A heap dump
lists each one that exists. This run had both, at 0, 50 and 100 opens, and again at 100
after everyone had collected:

| Activity | Size of the table | Live references that changed in the end |
| --- | --- | --- |
| The app | 653, 698, 692, 687 | `ViewRootImpl$W` 3 to 8 |
| A blank activity | 441, 612, 612, 611 | `ViewRootImpl$W` 3 to 9 |
| One plain text field | 499, 790, 808, 793 | `ViewRootImpl$W` 3 to 7 |

`ViewRootImpl$W` is Android's own link between a window and the system, and the blank
activity keeps as many. The limit is the same as before. What changed is that the check
counts references instead of the table's size, and starts after the warm-up. To show that it
still finds a leak, the tests open an activity that keeps one reference each time, and the
same count has to find all 20.

## Run it

You need Linux, JDK 21, `~/Android/Sdk` (or `ANDROID_HOME`) with build tools 37.0.0, platform
`android-37.0` and NDK 27.1.12297006, and a device or emulator. From `rust/`:

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
apps/mobile-android/build.sh             # everything, for phones and the store
apps/mobile-android/build.sh arm64-v8a   # only for a current phone, which is quicker
~/Android/Sdk/platform-tools/adb install -r target/android-spike/release/aulora-spike.apk
~/Android/Sdk/platform-tools/adb shell am start -n dev.spwnd.aulora.preview/dev.spwnd.aulora.MainActivity
```

This is a release build: optimized, shrunk by R8, and not debuggable. `aulora-spike.aab`, beside the APK,
is the bundle for the store.

CI runs the [device tests](device/checks/mod.rs) on an emulator for every change here. Each
run keeps its report and the packages as artifacts. The tests replace the phone's keyboard and
clear the app's data, so don't run them on a phone you use. On a spare one:

```sh
apps/mobile-android/build.sh --device-tests arm64-v8a
out=target/android-spike/device-tests
apps/mobile-android/device/run.sh $out/aulora-spike.apk $out/device-tests.apk target/device
```

The two reopen checks need root to collect garbage in Android's own processes, so they fail
on an ordinary phone.

## What Google Play asks

An app for Android 14 or newer has to say in the Play Console, under **App content**, why its service runs in the
[foreground][play-services]. Each type of service has a form of its own. These answers are for calls. **Enter them only
once calls are in the app,** because Google compares them with the app and with the videos.

**Microphone.** Use case: *Background Audio Access*

> Aulora has voice calls in channels and conversations. Someone joins a call by pressing a button in the app and allows
> the microphone. The service sends what they say to the other people in that call. A notification shows the call for as
> long as it lasts, with buttons to mute the microphone and to leave. The service starts only when someone joins, never
> by itself, and ends with the call.

*If it is deferred or interrupted:*

> The others stop hearing this person in the middle of a sentence, for example when the screen turns off or they look
> something up in another app. A call takes place now, so sending the sound later is of no use.

**Media playback.** Use case: *Media Playback*

> The same service plays the voices of the other people in the call that someone has joined by pressing a button. People
> who don't allow the microphone can join too and only listen. Then the service uses this type alone. A notification
> shows the call, with a button to leave. Nothing plays when the app is opened.

*If it is deferred or interrupted:*

> The person stops hearing the call as soon as the screen turns off or another app is in front, and misses what is said
> to them.

**Media projection.** Use case: *Screen sharing in a call*

> Someone in a call can show the others the screen of their phone. They press a button, and Android asks each time what
> may be seen. The service has this type only from their answer until they stop, and its notification then says that
> others see the screen, with a button to stop. It also ends with the call. Nothing is stored.

*If it is deferred or interrupted:*

> The others see nothing of what the person is explaining to them at that moment, or go on seeing it after they stopped.

**Videos,** one for each type, from a workspace with invented people and content:

1. Microphone: open a channel, join the call, allow the microphone, speak, go to the home screen, show the notification,
   mute, leave.
2. Playback: join without the microphone, hear somebody, turn the screen off and on again, leave from the notification.
3. Media projection: in a call, press **Share screen**. Android's own question has to be readable, with what someone
   chooses in it. Go to another app, and show on a second device in the same picture that the others see it. Open the
   notification, which says "Others see your screen.", and press **Stop sharing** there. The second device shows that
   the screen is gone, and Android's own sign for recording goes too. Nothing private may be on the phone's home
   screen or in its notifications.

The type for phone calls isn't used. It is for apps that hand their calls to Android's own calling, which 2.0 doesn't
do. The camera has no type either: it goes off in the background, and stays on only while the call can be seen in the
small window.

**The small window** belongs to media playback, which has a use case of its own for it: *Show Picture in Picture*. Choose
that one as well, if the form allows several, and show the window in the second video: somebody else has their camera on,
and it appears after going to the home screen.

[play-services]: https://support.google.com/googleplay/android-developer/answer/13392821

## Packaging

[build.sh](build.sh) compiles the Rust code and writes the generated Java. [Gradle](packaging/app/build.gradle) only packages:
it merges the libraries' manifests, shrinker rules, native code and resources with ours, and makes and
signs the APK and the bundle. There is no Kotlin and no Java written by hand.

**When version 10 of the Android plugin comes.** [gradle.properties](packaging/gradle.properties) says
`android.builtInKotlin=false`, and version 10 drops that. Without it, the plugin has to ask for the libraries'
Android variants in another way:

1. Take the line out, and leave the plugin's own Kotlin support on. It asks for Android's variants, and has
   nothing to compile.
2. Build, and run [check-apk.sh](check-apk.sh). If a library came in its variant for computers, it names the
   missing class.
3. If it does, ask for `org.jetbrains.kotlin.platform.type` = `androidJvm` on `releaseCompileClasspath` and
   `releaseRuntimeClasspath` in [build.gradle](packaging/app/build.gradle), with a rule that takes `jvm` where a
   library has nothing else. That is what the plugin does today.

**Two forms.** Without an option it is the preview: `dev.spwnd.aulora.preview`, "Aulora Preview", with a test key and the
trial of M7. `--ship` builds the one that replaces 1.x, and doesn't sign it. [sign.sh](sign.sh) does, and only it ever
sees the owner's key. [The packages for phones](../../../docs/rust-redesign/phone-packages.md) has the whole way.

The classes are in `dev.spwnd.aulora` in both, because the icon on people's home screens belongs to
`dev.spwnd.aulora.MainActivity`. What the system has to know of a part that not every package has is in
[manifests](manifests/calls.xml), and `build.sh` says which of them it adds.

The test key is made once and used again for later builds, so that a phone takes them as updates. CI keeps its own in the
cache of the workflow, apart from yours. If that is ever dropped, remove the app from the phone once.

**Everything is pinned.** [gradle.lock](packaging/gradle.lock) has Gradle's own checksum.
`packaging/gradle/verification-metadata.xml` has one for every plugin and library, also those that
come along with others, and Gradle refuses anything else. To change a version, delete that file, build,
review what the build writes in its place, and run [check-checksums.py](packaging/check-checksums.py). It
downloads every file again and compares it with the list and with what its publisher says. CI fails if the
build had to write the list itself.

**What gets into the app.** Of the 303 archives in the list, 70 belong to the app: RecyclerView, Firebase
Cloud Messaging, and what those two need. The shrinker leaves only the parts that are used. All the others,
such as `io.netty` and `io.grpc`, belong to Android's Gradle plugin and only build it.

| In the app | Why | Licence |
| --- | --- | --- |
| `androidx.recyclerview` with `androidx.core`, `collection`, `customview` and others | The lists | Apache-2.0 |
| `com.google.firebase`, `com.google.android.datatransport` | Notices while the app is closed | Apache-2.0, and Android's SDK terms for two small parts |
| `com.google.android.gms` | How Firebase reaches Google's services on the phone. It isn't those services | Android's SDK terms, not open source |
| `androidx.datastore`, Okio, `androidx.fragment`, `lifecycle` and others | Firebase and the row above need them | Apache-2.0, and BSD-3-Clause for a copy of protobuf |
| Kotlin and its coroutines | The libraries are written in it | Apache-2.0 |

The Android plugin would add a list of these libraries that only Google can read. That is switched off, and
the checks refuse a package that has it.

**Reminders of someone's own events** need no Google. The app gives them to Android as alarms, in
[`reminders.rs`](src/reminders.rs), and all of them again at each start.

- From Android 12 on they come in the ten minutes before their moment, because an exact alarm needs a permission that
  new installs don't have.
- While the phone sleeps deeply, they wait until it wakes up. One whose event has begun by then isn't shown.
- After a restart of the phone, the same receiver sets them again as soon as someone has unlocked it. It needs neither
  the rest of the app nor a network. They are in a file for that, sealed with a key from Android's key store.
- After a "Force stop" there are none until someone opens Aulora. That is what Android means by it.

**Phones without Google's services** run the app like any other. The checks with the real server switch those services
off first. While the app is closed, another app on the phone wakes it, such as ntfy, with
[UnifiedPush](https://unifiedpush.org/developers/spec/android/) in version 3. It needs no library: a receiver and a few
broadcasts in [`unified.rs`](src/unified.rs). `aulora-screens` decides everything else
([unified.rs](../../crates/screens/src/unified.rs), [reach.rs](../../crates/screens/src/reach.rs)) and has the tests.

- **Which app:** with Google's services nothing changes, but somebody can choose another app in the settings of
  notifications. Without them the only one there is does it, and of several somebody chooses one. If there is none, the
  settings say in one sentence what to install.
- **At every start** the app registers again with the same token. It gives the server a new address if it has another
  one, and takes the next app if that one is gone.
- **Who can send it something:** every app on the phone, so the receiver only listens to whoever knows the token. That is
  made by chance, and the app gives it to nobody else. Without it the app doesn't even start.
- **A push** has only IDs, as from Google, and goes the same way from there: the app asks its own server what it is about.
- **Nobody in between can read it.** The app makes a pair of keys for each registration and gives its server the open half,
  which seals every push ([`aulora-web-push`](../../crates/web-push/README.md)). The other half is in the file `unified`,
  sealed with a key from Android's key store and left out of backups. **A push comes while nobody looks, so that key asks
  for no fingerprint and works on a locked phone.** So it protects against copies of the file, and not against somebody who
  can run code as this app, for example with root. What they could read is IDs, and no words. After a restart of the phone
  nothing comes before it was unlocked once, because Android keeps the app's files closed until then.
- **If the keys are lost,** the app makes others at its next start and tells the server. Pushes until then wake nobody.
- **A distributor that wants to know who sends** (`VAPID_REQUIRED`) gets the key of the first server that has one. Then
  only that server can wake the phone through it, and the settings of the other workspaces say so.
- **`WakeService`** does nothing. The other app holds on to it for a moment, so that Android gives this one the network
  while the phone sleeps. Neither needs a permission, but the manifest names what the app looks for on the phone.

**Firebase Cloud Messaging** brings notices while the app is closed, in [`notices.rs`](src/notices.rs) and
[`push.rs`](src/callbacks/push.rs). A push has only IDs: the app asks its own server what it is about. Google hears of a phone
only once someone wants notices from a server that has a relay. Without a Firebase project in the package it never does,
and [google.py](google.py) brings the project's values into a release.
[check-apk.sh](check-apk.sh) uses it to show that packaging works: its services are in the manifest, a class
that only its own shrinker rules keep is there, and so is native code from a library. No class may name another
that isn't there, because the shrinker doesn't say so. A real message needs the owner's project.

**32-bit phones.** `armeabi-v7a` is built too. Everything native exists for it: `ring` and SQLite are compiled
from source, and the published builds of WebRTC for calls and PDFium for documents, which the app
doesn't have yet, include it.

## With the real server

CI also starts the app itself, on the same versions of Android, with the server that this repository
builds. [start.sh](device/server/start.sh) puts it on the stage of the web client's tests, with HTTPS and a
certificate authority made for that run, and [people.mjs](device/server/people.mjs) fills it with a made-up
workspace. [act.mjs](../mobile-ios/device/act.mjs) lets a check have somebody else do something while the app is open.
The suite `faults` runs some of them once more, each without one step that it has to miss. Start the workflow by hand with
`faults` for that, once for each new check and its entry in [`checks`](device/checks/mod.rs).

The [checks](device/checks/server.rs) then do what a person does, also [on boards](device/checks/boards.rs):

- An authority that the phone doesn't know, and a certificate for another address, are refused and explained.
- A wrong password is explained. The right one leads to the channels and conversations, without the private
  channel of others. They are back after a restart, from what Android's key store sealed.
- Without a network the app says so, and it goes on by itself once there is one again.
- A message goes to the server, someone replies to it, and both are there after a restart, with a draft.
- A swipe across the messages leads to the members, and going back to the messages.
- The keyboard hands over a photo, which the app may read only then. Others get it without its place.
- A card is made on a board, moved from its menu, and found in the next column with a swipe.
- A finger that holds a card and lets go gets its menu. One that takes the card to the edge gets the next column, and the
  card stays where it lets go.
- Somebody else changes the title that this person is writing, and both titles are there to choose from.
- Somebody takes a board away while this person writes on it. The board goes, and the words stay for copying.
- In a note, "Undo" takes back a mark for Markdown and leaves the words before it. A letter takes at most one
  frame longer in 500 paragraphs than in a few words, and beside such a long text it still says "Saved". The log says
  what a letter is made of: the way between the test and the app, the app's own work, and for each picture its layout,
  recording and drawing. The wait for the next picture is in the whole time too.
- After signing out nothing is left, also after a restart. That is so for whoever signs out here. If the server ends the
  session, such as from another device, the sealed store and its drafts stay for the next sign-in.
- Someone outside the workspace pastes an invite, and the channels appear.
- [People and channels](device/checks/people.rs): someone finds a member, keeps a private note about them, whose draft is
  there after a restart, and starts a conversation. A long press hides a channel, and its button brings it back. The
  owner makes a private channel, which nobody else sees.
- [A push without Google](device/checks/push.rs): the test APK stands in for an app such as ntfy, and
  [push.mjs](device/server/push.mjs) for its push server. Someone gets a message while the app is closed, and its words
  are in a notice. The push doesn't have them, and one without the token wakes nobody.
- [Drive](device/checks/drive.rs), with the files of [files.mjs](device/server/files.mjs): someone finds a table by its name,
  and reads a few columns at a time and a whole row. A photo for a channel stays on the phone until they answer, and
  what others get says nothing of its place. A file gets another name, opens without a connection after a restart, is
  deleted and comes back. **Pages of a PDF aren't looked at,** because this server has nothing that draws them.

Google's services are switched off for all of it. The report says how long Android took to judge each certificate, and the check fails if that ever happens
outside the network thread. LiveKit's are counted apart, because the call engine has threads of its own.

### Calls

[rust-android-calls.yml](../../../.github/workflows/rust-android-calls.yml) builds the app with LiveKit and has an
emulator with Android 16 [call someone](device/checks/call.rs). The other person is
[a browser with LiveKit's own client](device/server/mira.mjs), so a fault of our engine can't hide behind the same
fault on the other side. LiveKit is behind TLS with the authority made for that run, as every phone meets it.

- Someone calls from a conversation and allows the microphone. The other person comes into the same call.
- Sound arrives there, stops being offered when the phone mutes, and comes again. Android plays the call's sound.
- It goes on for ten seconds behind the home screen, where Android takes the microphone from other apps.
- After leaving, the other person is alone, and the app holds neither the sound nor its service.
- The very color of the other person's camera is on the screen, also after someone has turned the phone, and in the
  small window that stays over other apps.
- When they take another camera, its pictures keep coming after the one before has gone.
- The phone's own camera stays off until Android's question is answered. The other person sees it from either side, the
  right way up however the phone is held, and it goes off when someone leaves the app.
- Android asks before the other person sees the phone's screen. They see it behind other apps too, and Android
  itself says that nothing is recorded before or afterwards.
- A call that comes in is answered on its card.
- After a call, the next one still rings behind the home screen, in a channel of its own that is loud. Another app that
  opens ours with all that this notice has, but for its secret, gets nobody into the call. The notice's own "Answer" does,
  and with "Decline" the caller stops hearing it ring.
- The button to talk ends with the finger that held it, also while another one is still on the screen.
- A tab and a whole screen that somebody shares from a browser are on the phone, in full, and black, white, a green
  and a gray are what they were there.

Every one of these is also looked at in its opposite state, so a check that always says yes would fail. Whether a tone
can really be heard is only noted: the emulator's microphone has never heard anything, so that needs two phones.

**Not covered yet:** signing in with a provider in the browser, the code from an authenticator, a new account,
and a session that is ended from another device while the app is open. Host tests cover their rules.

## The oldest Android

It is Android 10, and `min_api` in [ndk.sh](ndk.sh) is the only place that says so. What came later is marked
on its binding, and has another way for older versions:

| Came with | What it is | Without it | Where |
| --- | --- | --- | --- |
| 14 | A gesture for Back that shows where it leads | Back without a preview | [`widgets::Back`](../../crates/ui-android/src/widgets/back.rs) |
| 13 | Registering for Back | The activity is asked each time | The same |
| 13 | A question before the first notification | Notifications are on until someone turns them off | [`voice`](src/voice/mod.rs) |
| 12 | Choosing and following the device for a call | The switches for the speaker and Bluetooth | [`voice::output`](src/voice/output.rs) |
| 11 | Insets by kind, the size of the window, and the state of a control for a screen reader | The older insets, the size of the view, and the state as part of the name | [`older`](../../crates/ui-android/src/older.rs) |

[check-api.py](check-api.py) compares every binding with the SDK's own table, without a device. It fails if
something doesn't exist, has another signature, or is newer than the minimum and not marked. With a level
it lists what that version would need, such as `check-api.py 24` for Android 7. Some of that only needs a
mark, because only newer versions use it. The rest needs another way, on top of the row above it:

| Oldest | Needs another way for |
| --- | --- |
| 9 (API 28) | The kind of a foreground service |
| 8 (API 26) | Headings and the names of screen parts for a screen reader |
| 7 (API 24) | Notification channels, asking for the audio, starting a foreground service, autofill hints, and following the network |

The list covers what Rust calls. Themes, manifests and libraries have to be looked at too.

## How it works

| Part | Does |
| --- | --- |
| [packaging](packaging/app/build.gradle) | Gradle's part, described [above](#packaging) |
| [bridge-generator](../../crates/bridge-generator/src/lib.rs) | Writes all the Java, the matching Rust declarations and the shrinker rules, from one table for each crate that needs some |
| `generated` | What the generator wrote, for review. CI fails if it differs. Builds make their own copy |
| [ui-android](../../crates/ui-android/src/lib.rs) | What any screen needs: bindings for views, the list, text fields, Back, insets, and callbacks that find the right screen or nobody |
| `src/android` | Bindings for what only this app uses: audio and its service, trust, keys and the network |
| `src/files.rs` | Opening what someone picked, and saving into Downloads |
| `src/play.rs` | A film or a sound of a message, with Android's own player |
| `src/ui/play.rs`, `src/ui/film.rs` | Its controls in a row or on a page, and the full screen of a film |
| `src/callbacks` | What the activities, the network thread and the audio service report |
| `src/state.rs` | What one activity shows, shared by its screens. Nothing in it refers to a view |
| `src/model` | What the app knows and what each action does to it, without any Android types |
| `src/screens` | One module for each screen |
| `src/voice` | The foreground audio service and its audio thread |
| `src/camera.rs` | The phone's two cameras for a call, through the NDK and without any Java |
| `src/screen.rs` | Recording the phone's screen for a call, on a thread of its own |
| `src/small.rs` | The small window that keeps a call over other apps |
| `src/canvas.rs` | The pictures of others in a call, on their way from the engine to the screen. Neither the engine nor the main thread ever waits for a window |
| `device` | The device tests, in an APK of their own |
| `res/values`, `res/values-night` | Light and dark launch window, system bars and cursor |

To add a screen, add its file to `src/screens` and its model to `src/model`, then name both
in `Route` and in `screens::show`. A widget that a second screen needs goes in `ui-android`. To add a callback, add it to the generator's table and
write the function that the build then asks for.

- The `jni` crate's wrappers turn a Rust error or panic into a Java exception.
  Nothing passes a pointer to Java.
- Each activity has its own session, which is dropped in `onDestroy`. Each
  navigation starts a new screen. A callback from an old session or screen does
  nothing.
- Changing the system theme recreates the activity, like rotation. Rust then picks
  the matching `aulora-tokens` palette.
- The text field owns the text while someone types. Rust reads it before Back,
  Send and saving state. The search field reports each change instead.
- Rotation hands the whole session to the new activity in memory, with the cursor and whether
  the keyboard was open. If Android ends
  the process in the background, saved state restores the selected conversation,
  drafts, pending replies and recent messages. Only conversations with local sends share the
  saved-state history budget. If the file has more messages and its newest
  messages match the saved state, the older messages are restored too.
  A cold launch reads the file directly.
- The session file is written when you send or change a message, when the app pauses, and
  again when it stops. The last two include the text in the message field. This happens on the main thread, and
  so does searching. That is enough for the trial, whose file holds 64 KB of each conversation at most.
  The app keeps its messages in `aulora-storage`, away from the main thread. It is `session` in `getNoBackupFilesDir()`, which is
  private to the app and left out of backups. A failed write leaves the app running,
  and the next pause or stop tries again. If the file can't be read, the app starts
  fresh and replaces the file only once there is a new draft, reply or message.
- Files from earlier versions still open, without replies. An earlier version of the
  app can't read the current format.
- A search stays when you open a conversation and come back. Back in the list
  ends the search first, then leaves the app. Rotation keeps the search and the match.
  Process death ends both, because neither the session file nor Android's saved state
  includes them.
- Rows have ids that stay theirs. Older messages go in above without moving the page. If a
  row with keyboard focus scrolls away, the list holds the focus and gives it back when the
  row returns.
- A tap counts for the row that somebody aimed at, in lists, conversations, boards and among the emojis. If rows moved
  in the 0.4 seconds before the finger came down, such as when a message comes, somebody types, or the line about the
  connection goes, it is the row that lay there before, and none if that one is gone. The button of a row and a long
  press do the same. On a message that has moved, a tap on a link, a reaction or what it answers shows what one can do
  with the message. `aulora-screens` decides it ([aim.rs](../../crates/screens/src/aim.rs)) and has the tests, and
  [touches.rs](src/ui/touches.rs) tells it where the rows are. Android's own text opens links, so a touch that isn't
  for one gets a mark on its way there.
- A page with fields does the same for its rows and its buttons ([page.rs](src/ui/page.rs)), because "Saved" or another
  line of text moves them, and one of the buttons can replace what somebody else wrote. A tap where a field was right
  before counts for no button. While a finger is on the page, its rows and buttons also stay the same ones, and the
  fields go on. So do questions before something is deleted, and the other forms.
- The screen keeps clear of the system bars, the cutout and the keyboard. A keyboard can
  claim any height, so each screen says how much it needs at least: 56 dp for a field, and more
  for a bar above it. When there is no room for the title as well, it goes until the keyboard closes.
- A text that is too long stays in the field, with a note, and can't be sent. The field itself
  takes 20,000 characters.
- Autofill ignores the search and message fields, and is never shown what is around them.
  A field for a sign-in needs an ordinary `EditText` instead of `ProseField` or `MessageField`.
- Back is only registered while the app has somewhere to go back to, so that Android can
  preview the home screen otherwise. On Android 14 and newer the screen shrinks with the
  gesture. Before Android 13 nothing can be registered, and the activity answers.
- A conversation normally goes to its newest message whenever the list changes size.
  Opening the keyboard keeps a search result in view until you scroll by touch or
  with TalkBack. Scrolling leaves the highlight in place without pulling you back
  when the keyboard or composer resizes. Stepping to another match holds that one in
  view again. Sending returns to the newest message and removes the match controls.
- The match controls share the title's row, and each arrow is a 48 dp touch target.
  Pressing one doesn't touch the message field, so its text, cursor and keyboard stay
  as they are.
- TalkBack reads “Search result” before the highlighted message. It calls the arrows
  “Older match” and “Newer match”, and reads “2/3” as “Match 2 of 3”. After a step it
  stays on the button and reads the new place and message. It reads “Offline” as
  “Offline preview. Messages stay on this device.”
- `aulora-chat` holds one pending reply per conversation and adds the quote on Send. The
  preview above the message field shows the same excerpt, cut to two lines if needed.
  Sending a blank message keeps the reply. Tapping another message replaces it. Send and
  Cancel affect only the open conversation.
- A pending reply is the sender and a copy of the excerpt, up to 96 characters and an
  ellipsis, not a row number. It stays the same when the original is too old for the
  file or saved state, and it can't move to another message.
- Starting or cancelling a reply never reads or writes the message field, so a draft
  and any text the keyboard is still composing stay as they are. The message stays in
  view while the keyboard opens, until you scroll or send.
- Rotation, leaving the conversation, process death and a cold launch all keep the
  reply. The directory doesn't show it, and search doesn't look in it.
- TalkBack reads a message as one item with “Reply” as its double-tap action. It reads
  the preview when a reply starts and “Reply cancelled” when it ends. With a hardware
  keyboard, the arrow keys choose a message and Enter replies.
- A long press on a message copies its text exactly as Rust holds it, including
  spaces, line breaks and emoji. It replaces what was on the clipboard. The app
  copies only then, and it never reads the clipboard. Android vibrates and shows its
  own preview of the copied text, so the app adds nothing to the screen.
- Copying opens no menu and takes no focus, so the draft, its cursor or selection,
  the keyboard, the list position and any search result stay as they are. The list
  is asked which message was pressed at that moment, so a recycled row can't copy an
  old one.
- TalkBack offers “Copy message” as the long-press action on each message, by
  double-tapping and holding. It then reads “Message copied”, or “Couldn’t copy the
  message” if Android refuses.
- An edit has its own text field, so it never reads or writes the draft or the pending
  reply. It remembers its conversation, row and original text, and Save does nothing if
  any of them no longer match. Leaving the conversation always ends the edit first.
- Save refuses blank text and keeps the editor open. The editor allows 4,000 UTF-16
  units, or the length of the original if a quote made that longer, so opening a message
  never cuts it. Most letters are one unit and most emoji are two or more.
- While an edit is open, tapping a message or another Edit button returns to the editor.
  So does a late tap on the hidden Send or Cancel reply, which leaves the draft and
  reply alone. Copying and the match controls still work.
- When an edit ends, the message field returns in the same place. Send, Cancel reply,
  and taps on messages and their Edit buttons are ignored for Android's double-tap
  timeout plus its touch-and-hold delay, usually under a second. A double tap on Save or
  Cancel then can't send the draft or change the reply. Back, scrolling, typing, copying
  and the match controls work at once.
- Saving a change removes the highlight and match controls, like sending. Save without a
  change is the same as Cancel, so they stay. The results are searched again when you go
  back to them. The changed message goes into the session file at the next pause or stop.
- Rotation keeps an unfinished edit. Process death keeps it only if its message is still
  among those restored from saved state and the session file. If the message was too old
  to keep, the edit is lost with it. A cold launch always drops the edit, and keeps the
  original message if the file still has it. Replies already sent keep the quote they were sent with.
- TalkBack reaches “Edit message” as a separate button after the message. It reads
  “Editing your message”, “Message changed” or “Edit cancelled”, and says why when Save
  is refused. Save without a change reads “Edit cancelled”. The Cancel button reads
  “Cancel edit”.

## Check match navigation by hand

The unit tests cover the order, count and wrapping of matches, not the views. On a
device or emulator:

1. Search for `maps` and open #design-review. The second message is highlighted and
   the controls say “2/2”. Go back, search for `northern loop` and open Theo Park.
   There is one match, so there are no controls.
2. Send enough messages in #design-review to fill several screens, some containing
   `maps`. Go back, search for `maps` and open it again. Press ↑ and ↓ past both ends.
   Each press moves the highlight, scrolls to it and updates the count.
3. Type part of a word with a composing keyboard, such as Japanese or Gboard with
   suggestions, and press ↑. The keyboard stays open and the text stays underlined.
   Go back and open the conversation again. The draft is still there. If it contains
   `maps`, the result is now the draft and has no controls.
4. Clear the draft, open the result and scroll away by touch. Open and close the
   keyboard: the list doesn't jump back. Press ↓ during a fling: the list stops at the
   match. Open the keyboard: the match stays in view.
5. Repeat step 4 with TalkBack on, using its scroll gestures. Check the button names
   and what it reads after each press.
6. Send a message. The highlight and controls disappear and the new message is in
   view.
7. Go back. The search and its results are still there. Repeat steps 2 to 4 in
   landscape and with the largest system font size.

## Check copying by hand

On a device or emulator, paste into another app to compare:

1. Send a message with leading spaces, a blank line, `مرحبا` and 👩🏽‍💻. Touch and hold
   it, then paste. The text is the same and has no sender. Do the same beside the
   text and on the sender's name.
2. Type part of a word with a composing keyboard, select some of the draft, then
   touch and hold a message. The keyboard, underline, cursor and selection stay.
3. Search for `maps` and open #design-review. Copy the highlighted message, then
   another one. The highlight, count and scroll position stay. Paste has no “Search
   result”. ↑ and ↓ still work, and the results are still there after Back.
4. Fill several screens, scroll both ways and copy messages at the top, middle and
   bottom. Each paste matches its message. Drag slowly from a message: the list
   scrolls and nothing is copied. A tap starts a reply and copies nothing.
5. With TalkBack on, focus a message. It offers “Copy message”. Double-tap and hold.
   It reads “Message copied” and focus stays on the message.

## Check replies by hand

On a device or emulator:

1. Open #general and tap the first message. The keyboard opens, the preview names Nina
   Vale and the message is still in view. Type an answer and send it. The new message
   starts with one quote line, and the preview is gone.
2. Type part of a word with a composing keyboard, then tap a message, tap another one
   and press Cancel. The underline, text, cursor and keyboard stay each time.
3. Start a reply and press Send with an empty field. Nothing is sent and the preview
   stays. Type a draft and rotate: the preview and draft stay. Start another reply in
   Theo Park, then go back and forth: each conversation has its own preview and draft.
   Close the app from Recents and open it, then repeat with “Don't keep activities” on in
   the developer options: both are still there. Cancel one and send the other. Neither
   changes the other conversation.
4. Tap the reply from step 1. Its preview shows your answer, not the older quote.
5. Fill several screens, scroll both ways and tap messages at the top, middle and
   bottom. Each preview names the right message. Dragging, or tapping to stop a fling,
   doesn't start a reply. Touch and hold copies and doesn't start one either.
6. Search for `maps`, open #design-review and reply to a message other than the
   highlighted one. ↑ and ↓ still work and the preview stays.
7. With TalkBack on, focus a message. It offers “Reply” and “Copy message”. Reply, then
   find “Cancel reply” and use it. Repeat with a hardware keyboard, using the arrow
   keys, Enter and Tab.
8. Repeat steps 1 and 6 in landscape and with the largest system font size. The title,
   match controls, preview and Cancel stay readable and don't overlap.

## Check editing by hand

On a device or emulator:

1. Open each conversation. No sample message has an Edit button. Send a message in each:
   only that message has one. Fill several screens and scroll both ways: the buttons stay
   on your own messages, and Edit opens the message it is on.
2. Reply to a message and send it. Then type a draft, start another reply and press Edit
   on the sent one. The editor holds the quote and your text, and the message stays in
   view. Change both and press Save. The message changes in place, and the draft and
   pending reply are back.
3. Edit again and press Cancel, then edit and use Back. The message stays as it was, and
   Back doesn't leave the conversation until the edit has ended.
4. Clear the editor, or leave only spaces, and press Save. The editor stays open and the
   message is unchanged.
5. Type a draft and start a reply, then edit a sent message and double-tap Save. Try it
   quickly, then with the taps up to about a quarter of a second apart. The message
   changes once, nothing is sent, and the draft and reply are still there. Do the same
   with Cancel. Repeat Cancel with no pending reply, and with five lines in the editor
   and a one-line draft: no reply starts or changes and no other edit opens. Try each
   with the keyboard open and closed. Wait a second: Send, Cancel reply, tapping a
   message and Edit all work.
6. Fill the message field to its limit in a reply and send it. Edit it, change one
   character near the start and save. Copy it and compare: the end isn't cut.
7. Start an edit and tap another message, then another Edit button. The first edit and its
   text stay.
8. Send two messages with the same word, search for it and open the result. Edit one and
   press Save without changing it: the highlight and controls stay, and ↑ and ↓ still
   work. Edit it again and change the word. The highlight and controls go. Go back: the
   results no longer show that message, and a search for the new word finds it.
9. Type part of an edit and rotate, then repeat with “Don't keep activities” on. The edit,
   draft and pending reply stay. Save, close the app from Recents and open it: the changed
   message is there. Close it during another edit: the original message is there.
10. With TalkBack on, find “Edit message”, save one edit, save another without a change
    and cancel a third. It reads “Message changed” only for the first. Repeat steps 2, 4
    and 5 in both themes, in landscape and with the largest system font size.

## Limits

- **Another app's window over ours,** such as a filter for blue light, lets touches through. The app takes them, but not
  where a tap can't be taken back: signing in, being heard or seen in a call, the answer to a question, and whatever is
  red. There it says why, and `Action::is_costly` decides it. Android 12 and later stop most of this before the app hears
  of it.
- The list has one result per conversation. If the draft matches, the result is the
  draft, and matching messages can't be stepped through until it is sent or changed.
- The matches are the ones found when the conversation was opened. The whole message
  is highlighted, not the matching words. TalkBack's focus doesn't move to it.
- The file keeps up to 256 recent sends per conversation within 64 KiB.
  Android's saved state has a separate size limit. Older messages can be
  missing after process death or a cold launch. Messages are in the file
  once they are sent or changed. A crash loses what was typed since the app was last
  paused.
- Opening a conversation goes to the newest message unless a search matched an
  earlier one. Rotation keeps the place, but leaving the conversation and process death
  don't.
- A quote is plain text at the start of the message: it doesn't link to the original, and it
  is part of what search, copying and the directory's preview see. The limit of 4,000 UTF-16
  units applies to what you type, so a reply can be slightly longer than the server would
  accept.
- An edited message isn't marked as edited, and there is no undo.
- Copying takes the whole message, with no way to select part of one, and only touch, a
  mouse or an accessibility service can start it, not a hardware keyboard. Android's preview
  can cover part of the message field for a few seconds, and a keyboard or the system may
  keep a clipboard history. If Android refuses to copy, only TalkBack says so.
- The long history is synthetic: `am start` with `--ei archive 10000` loads it into
  #design-review, with 500 older messages that arrive in pages. Its messages can be replied
  to and copied, but not searched.
- There is no theme setting in the app, and no server, account or image.
