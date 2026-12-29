<!--
A draft of 28 December 2026, from `main` and the open pull requests #383, #393, #394, #395, #396 and #397. Nobody has
approved it, and under this name no release takes it. When it is time, compare it with what is in, remove this comment,
and copy it to `docs/release-notes-aulora-<version>.md`. The release puts its own part below it.

- Only with those pull requests: answering invitations and series in the calendar, two versions side by side, Google
  Drive on phones, films while they load, and notifications without Google.
- For a preview: say in the first line that it is one. `server-stable` isn't there yet, so nothing here may lead to it. The
  release adds how to install a preview, with the page `server-beta`, below this text. The guide at the end is for finished
  versions, so take `docs/installing-2.md` in its place, which knows both.
- If an app comes without calls, the release says so above this text by itself. Then change "Talk" too.
- Nobody has tried it on real phones, or with real accounts at Google and GitHub, when this was written.
-->
Aulora is chat, calls, boards, notes and files for a team, in one place and on a server that is yours.

**What you can do with it**

- **Write.** Channels, conversations between a few people, and threads. Search finds messages, people and files.
- **Talk.** Call from any conversation, with video and a shared screen. Plan a meeting, and let guests in without an
  account. Your server can write down what is said, if you switch that on. Everyone in the call sees it.
- **Plan.** Boards with cards, and a calendar that works with Google's: answer invitations, and see when others are busy.
- **Keep.** Notes with their history, and files with every version. Word, Excel, PowerPoint and PDF open in Aulora. In the
  desktop app you can change them, and put two versions side by side.
- **Connect.** GitHub, Google Calendar and Google Drive, each only if you want it. Bots and webhooks for the rest.

**Where it runs**

In a browser, and as an app for Mac (macOS 12), Windows 10, Linux, iPhone and iPad (iOS 18), and Android 10. The apps keep
what you have read, so you can go on without a connection. Your messages wait and leave later.

**Yours**

The server runs in Docker on a machine of your own, with 4 GB of memory. It encrypts messages and files where it stores
them, and it makes backups by itself. You hold the key: whoever runs the server could read what is on it, and nobody else.
Phones are woken without anything of a message going to Apple or Google.

**Good to know**

- Files are changed only in the desktop app. In a browser and on a phone you read them.
- The screen of an iPhone can't be shared.
- A call has room for ten people. An administrator can allow up to 50.
- Without mail set up, nobody but you can join.

Personal use is free, and so are many other uses that earn no money. A company needs
[a subscription](https://github.com/chark1es/Aulora/blob/main/COMMERCIAL.md).
[The installation](https://github.com/chark1es/Aulora/blob/main/apps/docs/content-2/install.md) takes about half an hour.
