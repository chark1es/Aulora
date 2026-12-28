# The packages for phones

How the apps for iPhone, iPad and Android are built for a release, and how they replace 1.x.
[Releasing 2.x](releasing-2.md) says how they become a part of one.

**They may not replace 1.x in a store before notices are in the apps.** 1.x has them.

| | iPhone and iPad | Android |
| --- | --- | --- |
| Files | `Aulora_<version>_ios.ipa` | `Aulora_<version>_android.apk` and `.aab` |
| Workflow | [`rust-release-ios.yml`](../../.github/workflows/rust-release-ios.yml) | [`rust-release-android.yml`](../../.github/workflows/rust-release-android.yml) |
| Builds, without any key | [`package.sh`](../../rust/apps/mobile-ios/package.sh) | [`build.sh --ship`](../../rust/apps/mobile-android/build.sh) |
| Signs, and runs nothing of others | [`sign.py`](../../rust/apps/mobile-ios/sign.py) | [`sign.sh`](../../rust/apps/mobile-android/sign.sh) |
| Checks the result | [`check.py`](../../rust/apps/mobile-ios/check.py) | [`check-apk.sh --ships`](../../rust/apps/mobile-android/check-apk.sh), [`check-aab.sh --ships`](../../rust/apps/mobile-android/check-aab.sh) |
| Installs and starts on an empty phone. **Stops a release** | `rust-ios.yml`, in the simulator | [`fresh.sh`](../../rust/apps/mobile-android/device/fresh.sh), with the APK of the release |
| Starts over 1.x's data. Only warns | [`leftovers.sh`](../../rust/apps/mobile-ios/device/leftovers.sh), with files made to look like those of 1.x | [`update.sh`](../../rust/apps/mobile-android/device/update.sh), over the released 1.9.1 |

A pull request builds the same packages: the one for iPhones **isn't signed**, and those for Android have a **test
key**. The owner's identities are used only when `rust-release.yml` publishes, or when somebody ticks `signed` there. The
environment `release-signing` has to allow the branch or tag too. Nothing here uploads to a store.

**Compiling and signing are separate jobs, on separate machines.** Compiling runs the code of hundreds of packages, so it
gets no secret. The other job checks that it has what was built, signs with Apple's and Android's own tools, and runs
nothing of it. The Firebase project's values are no key, and have to be there while the package is made: a small job reads
them from the secret, and hands on only what every published APK contains anyway.

Each run says how large the packages are. The files `symbols-ios` and `symbols-android` turn the addresses in a crash
report into names. A release keeps them for 90 days, so put them somewhere for longer.

## What makes it an update

| | As in 1.x |
| --- | --- |
| ID | `dev.spwnd.aulora` on both. Previews have others, and sit beside the released app |
| Number | 1000000 and the number of the workflow run. 1.9.1 has 33 |
| Version | The store, the package and what the app tells servers are the same, and the checks compare them. Apple takes only the digits of a preview such as `2.0.0-rc.1` |
| Android's key | Its fingerprint is in [`signer.sh`](../../rust/apps/mobile-android/signer.sh), from the released APK. A release with any other key fails |
| Android's icon on the home screen | It belongs to `dev.spwnd.aulora.MainActivity`. With another name it would go from the home screen |
| iPhone **and** iPad | Apple refuses an update that leaves one out |
| Links | `aulora:` on both, and `dev.spwnd.aulora:` on iOS |

Who can't get the update keeps 1.x: iPhones and iPads below **iOS 18** (1.x: 16.4), and phones below **Android 10**
(1.x: 7).

**No links to web addresses open the app,** as in 1.x. Such an app has to name every server in its package, and
Aulora's servers belong to other people.

**Sharing into the app** works on Android. On iOS there is none, as in 1.x.

## What 1.x left on the phone

1.9.2 would have left [two files](client-handoff.md) for 2.0, but it won't be published: the saved workspaces, and drafts with unsent messages. **The apps
don't read them yet.** One shared crate will, for desktop and phones. Until then people type the address again.

| What those files don't have | At the update |
| --- | --- |
| The session | Not taken over. Everybody signs in again |
| Which of a person's devices get notices | A device registers again once it is signed in |
| Notification settings of a workspace | They are on the server, and the import takes them over |
| Settings of this phone: sounds, microphone and camera in calls | Not taken over |
| The last searches | Not taken over |
| Permissions, such as for notices and the camera | The system keeps them |
| Android's notification channels, with what someone changed there | The system keeps `default` and `calls`. 2.0 has to use or delete them |
| Notices that are on screen | They stay until someone puts them away, and lead to the app only |
| Files that 1.x had opened | In the cache, which the system clears by itself |

Someone who updates from 1.9.1 or older has no such files. 2.0 then finds only 1.x's own store.

**1.x's session stays on the phone as plain text**, in its store: `databases/RKStorage` on Android, and
`RCTAsyncLocalStorage_V1` on iOS. While a server still runs 1.x, it is worth something. So 2.0 deletes the tokens, the
cookies, but only after it has taken over the workspaces, drafts and unsent messages. What it couldn't
take over stays until the person has seen or copied it. Nobody has built that yet.

## Calls

The repository's variable `AULORA_RELEASE_CALLS` is the one switch. **Leave it unset until the owner says yes** to handing
out an app with libwebrtc in it. On an iPhone nothing else is missing then: `package.sh --calls` builds it, with the
microphone, the sound in the background and what Apple's privacy manifest needs, and `check.py --calls` looks for all of
that. Android still refuses in [`build.sh`](../../rust/apps/mobile-android/build.sh).

[LiveKit's archives for phones](../../rust/crates/media/webrtc-without-h264.md#what-brings-them-in) are built without H.264,
so they need no build of ours. The check of the iPhone's package looks for its codecs in the finished app all the same.

Without calls, a package names no microphone, no sound in the background and no service in the foreground. The checks
refuse one that does, because Apple and Google ask about each of them. An iPhone's package names
`remote-notification` in any case: a push without a text takes away what was read on another device.
[`rust-ios-calls.yml`](../../.github/workflows/rust-ios-calls.yml) packages the iPhone app with calls, checks it, and sees
that the check for one without calls refuses it.

## What only the owner can set up or confirm

By name only. Never send a value to anybody.

**On GitHub, in the environment `release-signing`**

- [ ] It allows `main` only. It needs tags `aulora-*` too
- [ ] These secrets of 1.x are still right: `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`,
      `ANDROID_KEY_PASSWORD`, `ANDROID_GOOGLE_SERVICES_JSON`, `IOS_CERTIFICATE_BASE64`, `IOS_CERTIFICATE_PASSWORD`,
      `IOS_PROVISIONING_PROFILE_BASE64`, `IOS_SIGNING_IDENTITY`, `APPLE_TEAM_ID`

**At Apple, for notices that say what they are about.** Until all three are there, a release goes without the process that
iOS starts for a push, and iPhones show "New Aulora message" for each one

- [ ] An app group, `group.dev.spwnd.aulora`. Sharing the screen in calls will use the same one
- [ ] That group on the ID `dev.spwnd.aulora`, and then a new App Store profile for `IOS_PROVISIONING_PROFILE_BASE64`
- [ ] A new ID `dev.spwnd.aulora.notices` with the same group, and an App Store profile for it, as the new secret
      `IOS_NOTICES_PROFILE_BASE64`

**The push relay**

- [ ] Update the relay that wakes the apps from the stores to the image `aulora-push` of the first release of 2.x, which
      knows `"v": 2`. Do it before 2.0 is in a store. Servers and apps of 1.x go on as before with it.
      Until then Android shows "New message" by itself for every push of a 2.0 server, also during quiet hours, and a
      touch still leads to the message. iPhones notice no difference

**To confirm**

- [ ] Apple, export compliance: 1.x says that it uses no encryption that needs papers, and the package repeats that. 2.0
      also encrypts what it keeps on the phone. The answer is yours
- [ ] Apple, privacy: 1.x says that the app collects nothing, because everything goes to a server that somebody else
      runs. If you run servers for other people, look at it again
- [ ] iOS 18 and Android 10 as the oldest systems
- [ ] Apple, a question of its own: may Aulora leave out a push that has nothing new
      (`com.apple.developer.usernotifications.filtering`)? Apple gives that to apps for messages who ask. Without it,
      an iPhone shows a silent "Open Aulora to see what is new." for something that was read already, and during a pause
- [ ] Google: the data safety form below, and the address where people ask for their account to be deleted

**To try on real phones.** Neither CI nor a simulator can show these

You need an iPhone, an Android phone, and one workspace on both. The film and the sound of the address
`demo.aulora.example` do for the last two, without any server: enter any email and password, and open `design`.

*Which films and sounds play*

1. On each phone, film something for ten seconds with its own camera. Record your voice for ten seconds too, with Voice
   Memos on the iPhone and the recorder on the Android phone.
2. Send all four into the same channel, and an MP3 as well.
3. On **both** phones, press **Play** in each message.

- [ ] All five play on the iPhone, with picture and sound, and none lies on its side
- [ ] The same on the Android phone
- [ ] If one doesn't play, the app says what is missing, and **Save** still works. Note the phone and the file

- [ ] A film of several minutes begins long before all of it is loaded, also after you move the line to its end

*Music of another app*

1. Play music in another app, and then a film or a sound in Aulora.

- [ ] The music pauses, and goes on by itself after **Pause** and at the end
- [ ] Pull out a headset, or turn it off: it is quiet at once
- [ ] Have someone call you in Aulora: you hear the ringing, and not the film

*Captions, full screen and screen readers*

1. Turn captions on in the settings of each phone. Send a film with captions of its own (an MP4 with "timed text").
2. Play it in the message, and then in full screen.
3. Turn VoiceOver or TalkBack on, and play and pause both files of `design` with it.

- [ ] The captions are there, in the size and the colors of the settings
- [ ] The wide film turns the Android phone on its side, and turns back afterwards
- [ ] Every control is found, says what it is, and the position can be moved

*The silent iPhone*

1. Turn the volume up. Then silence the iPhone, with the switch on its side or the Action button.
2. Open `Waves.wav` in `design`, and tap **Play**.

- [ ] You hear a soft tone that comes and goes, although the iPhone is silent
- [ ] Go back while it plays. It is quiet at once

*A film while the phone is turned*

1. Allow the phone to turn its screen, in the control center or the quick settings.
2. Open `Sunrise.mp4` in `design`, and tap **Play**.
3. Turn the phone on its side, and back again. Do the same on the other phone.

- [ ] The sun goes on rising from where it was, without beginning again
- [ ] The picture isn't stretched, and the buttons are still there. On its side you may have to scroll to them

## Google's data safety form

Google calls everything collected that leaves the phone, also when it goes to a server that the person chose. Compare
this with what 1.x says there now, and with the app when notices and calls are in.

| Question | Answer |
| --- | --- |
| Does the app collect or share data? | It collects, and shares nothing |
| Is it encrypted on the way? | Yes, always |
| Can people ask to have it deleted? | From whoever runs their server. Check that this holds for yours |

| Kind | What | Why |
| --- | --- | --- |
| Personal info | Name, email address, user ID | The account, and how the app works |
| Messages | Messages in the app | How the app works |
| Photos and videos, files and docs | Only what someone attaches | How the app works. Optional |
| App activity | What people write or make in the app | How the app works |
| Device or other IDs | From the first notice on: the push address of the phone | Notices. Optional |
| Audio | With calls: the voice. It isn't kept | How the app works. Optional |

Not collected: location (it is taken out of photos), contacts, payment data, health, browsing, crash reports, use of the
app. There are no ads and no analytics. Firebase only delivers notices, and stays off until somebody wants them.

The forms for services in the foreground come with calls: see [the Android
app](../../rust/apps/mobile-android/README.md#what-google-play-asks).
