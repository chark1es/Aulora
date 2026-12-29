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
out an app with libwebrtc in it. Then nothing else is missing in the packages:

| | iPhone and iPad | Android |
| --- | --- | --- |
| Builds it | `package.sh --calls` | `build.sh --ship --calls` |
| What it adds | The microphone, sound in the background, and what Apple's privacy manifest needs | Microphone, camera, and [a service in the foreground](../../rust/apps/mobile-android/manifests/calls.xml) for playback, the microphone and the screen |
| Checks it | `check.py --calls` | `check-apk.sh --ships --calls` and `check-aab.sh --ships --calls` |
| Tries it for each change to calls | [`rust-ios-calls.yml`](../../.github/workflows/rust-ios-calls.yml) builds the package | [`rust-android-calls.yml`](../../.github/workflows/rust-android-calls.yml) builds the package, and an emulator calls someone with one like it |

Before Android's goes to Google Play, fill in [Google's forms for calls](#forms-at-google-for-calls).

[LiveKit's archives for phones](../../rust/crates/media/webrtc-without-h264.md#what-brings-them-in) are built without H.264,
so they need no build of ours. The checks look for its codecs in the finished packages all the same. What a phone itself
can do with H.264 belongs to its system and isn't handed out with Aulora, and calls never send it. The licences of
libwebrtc and of what is in it are under **Account** in both apps.

Without calls, a package names no microphone, no sound in the background and no service in the foreground. The checks
refuse one that does, because Apple and Google ask about each of them. An iPhone's package names
`remote-notification` in any case: a push without a text takes away what was read on another device.
Both workflows for calls also see that the checks for a package without calls refuse one that has them.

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
- [ ] Google, only with calls: [the forms](#forms-at-google-for-calls) with three videos, and a privacy policy that names
      the voice, the camera and the screen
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
| Audio | With calls: the voice. It isn't kept, unless the server writes transcripts: then it keeps the words | How the app works. Optional |
| Photos and videos | With calls: the camera and the screen, once someone turns them on. They aren't kept | How the app works. Optional |

Not collected: location (it is taken out of photos), contacts, payment data, health, browsing, crash reports, use of the
app. There are no ads and no analytics. Firebase only delivers notices, and stays off until somebody wants them.

Google asks for each kind whether it is only processed for a moment ("ephemerally"). For voice, camera and screen that
is right as long as the server only passes them on. If it writes transcripts, the answer for the voice is no.

## Forms at Google for calls

An app for Android 14 or newer has to say in the Play Console, under **App content**, why its service runs in the
[foreground][play-services]. Each type of service has a form of its own. **Fill them in only for a package with calls,**
because Google compares them with the app and with the videos. One without calls has no such service.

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
do.

**Camera.** There is no form for it. Android asks each person before it goes on for the first time. It has no type of
service either: it goes off in the background, and stays on only while the call can be seen in the small window.

**Notices over the full screen.** Leave that form out. It is for apps that ask for `USE_FULL_SCREEN_INTENT`, and Aulora
doesn't: a call that rings behind another app or on a locked phone comes as an ordinary loud notice. The checks refuse a
package that asks for it.

**The small window** belongs to media playback, which has a use case of its own for it: *Show Picture in Picture*. Choose
that one as well, if the form allows several, and show the window in the second video: somebody else has their camera on,
and it appears after going to the home screen.

[play-services]: https://support.google.com/googleplay/android-developer/answer/13392821
