# M9: what the web client has to prove

Written 28 December 2026 from [the architecture](architecture.md#milestones-through-release), the
[release matrix](feature-audit.md#platform-release-matrix) and [the plan for calls](web-calls.md). M9 passes if the
client is qualified "for accessibility, IME, storage isolation, guest and member calls and reload from 1.x".

**How to read it.** "Proved" names the test that fails without it. "By code" means that somebody read it and no test
would notice a mistake. "Nothing" means that. The tests are in [`rust/web/tests`](../../rust/web/tests/real/stage.mjs)
unless it says otherwise, and `real/` ones run with the real server and Postgres. All run in Chromium, Firefox and WebKit
of Playwright 1.64.1, at the size of a desktop, and in Chromium and WebKit at the size of a phone.

**State.** The tests marked ◦ were written with this page and haven't run yet.

## Browsers

| What | State |
| --- | --- |
| Current Chromium, Firefox and WebKit on Linux | Proved, by every test |
| The same engines on macOS | Only the components of the trial (`trial/tests`), and the call engine in Safari itself (`rust-web-call.yml`) |
| Safari itself with the signed-in client | **Nothing.** Playwright's WebKit isn't Safari |
| The oldest versions: Safari 16, Chrome and Edge 108, Firefox 102 | **Nothing.** The list comes from MDN's data. `boot.js` checks for what they need |
| Browsers on real phones | **Nothing.** A phone's size, touch and user agent are tested, and its keyboard, bars and zoom aren't |
| A browser that is too old is told so in words | Proved: `real/5-parts`, "a browser that is too old is told so" |
| A page without an encrypted connection says so | By code: `obstacle()` in `boot.js` |

## A browser that can't do something

| What is missing | What happens | State |
| --- | --- | --- |
| The database, or all storage, such as in a locked-down profile | It works until the tab closes, and says so | Proved: `real/20-limits` ◦ |
| Room on the disk | It says so, keeps everything in the page, and stores it once there is room | Proved: `real/20-limits` ◦ |
| A second tab of the same account | It says that it can't keep unsent work, and doesn't touch the first one's data | Proved: `demo`, `harness` |
| Service workers | Everything but the start without a network | Proved: `real/5-parts`, "without a service worker" |
| A file of the client, or half of one | It says so, and the next try works | Proved: `real/5-parts` |
| Notifications refused by the browser | The client says it | Proved: `demo` |
| A microphone, a camera, sound without a click, a screen to share | Each has its words, and the call goes on | Proved: `demo-calls` |
| Copying refused | It says so | By code: `copy` in `features/workspace` |
| Emojis that the system can't draw | They aren't offered, and are shown if others sent them | By code: `probe` in `emoji_picker.rs` |

## Offline, and coming back

| What | State |
| --- | --- |
| Sending without a connection, in order, once, also over a reload | Proved: `real/2-chat`, `harness` |
| A lost answer sends the same operation again and not a second one | Proved: `harness`, `demo` |
| A draft outlasts a reload, a closed tab and a page that is torn down | Proved: `harness`, `demo`, `real/2-chat` |
| A draft outlasts more than two weeks without the server | Proved: `real/20-limits` ◦. Before, it was replaced by an empty one |
| What was missed is marked and not spoken | Proved: `real/2-chat` |
| Files that are on their way go on | Proved: `real/9-attachments` |
| Access lost meanwhile takes the content away | Proved: `real/2-chat`, both while open and while closed |
| Starting without the server | It says that it can't reach it and tries again by itself. Proved: `demo` ◦. It shows nothing that is stored, as in 1.x, and [that stays so for 2.0](../../rust/BACKLOG.md#web-client-starting-without-the-server) |

## Updates

| What | State |
| --- | --- |
| A new release waits for a click, and that brings it | Proved: `demo` |
| A client that is too old for its server is told when it starts | Proved: `demo` |
| The same for a page that is open while the server is updated | Proved: `demo` ◦. Before, nothing said so. The page goes on, so that nobody loses work |
| What is typed stays through that | A draft, and the browser asks before it leaves a form with changes. Proved for drafts |
| Another open tab after the update | By code: it goes on, and a part that it hasn't loaded yet says that it needs a reload |
| An update during a call | Proved: `demo-calls`. It waits for the end of the call |
| Coming from 1.x: its service worker is replaced | By code: the same scope. It kept no files, so none can be stale |
| Coming from 1.x: servers and the side of one's messages are taken over | Proved: `real/3-workspace`, `real/2-chat` ◦ |

## Accessibility

| What | State |
| --- | --- |
| Everything that can be used has a name, one `h1`, no level left out, no ID twice, a title | Proved on 46 pages: `real/19-every-page`, and for guests in `harness-guest` ◦ |
| Targets of 24 pixels and more (WCAG 2.2, 2.5.8) | The same ◦ |
| The keyboard reaches everything on each page, each stop is on screen and marked | The same ◦, at a desktop's size. Each page is walked from its beginning to its end |
| Moving channels, cards and folders by keys and by a menu | Proved: `real/15-order`, `real/6-board`. Folders and notes: by a dialog |
| Dialogs keep the focus and give it back | Proved in many tests, for example `real/2-chat` |
| New messages are spoken once, also in an open thread, and old ones never | Proved: `demo`, `real/2-chat` |
| A list of 10,000 messages by keys, with position and size | Proved on the component: `trial` |
| 320 pixels wide, and text at 200%, without scrolling to the side | Proved on the same pages ◦ |
| Contrast of text, controls and focus in both themes | Proved on the tokens: `crates/tokens`. Role colours are only a dot beside the name |
| Less motion | Proved: `real/19-every-page` ◦ |
| High contrast (`forced-colors`) | By code: the style sheet has rules for it |
| **VoiceOver, NVDA, Orca, TalkBack** | **Nothing.** Owner evidence |
| Pages of the calendar, GitHub and connected accounts with an account behind them | **Nothing.** `19-every-page` sees them as somebody does who has connected none |

## Input methods

| What | State |
| --- | --- |
| Japanese, Chinese and Korean words through Chromium's own path | Proved on the component: `trial` |
| The same as events, in all three engines, in the real composer. Its Enter neither sends nor chooses a name | Proved: `real/19-every-page` ◦. Before, it chose a name in Safari |
| Emoji picker, "Go to", notes and cards | By code: all ask `composes()` |
| **Real input methods, and dictation** | **Nothing.** Owner evidence |

## Large workspaces and memory

| What | Limit | State |
| --- | --- | --- |
| Messages in one account | 100,000 open in 531 to 953 ms, with 49 MB of Wasm memory | Measured in each run: `harness` |
| Messages in a list | Only what is near the viewport is drawn | Proved: `trial`, 10,000 |
| Channels | 300 | Measured and held below 10 s: `real/20-limits` ◦ |
| Cards on a board | 500, the server's limit | Held below 2 s: `real/8-large` |
| Notes | 2,000, the server's limit | Held below 5 s: `real/8-large` |
| Members | They come in pages of the server | By code. No test with thousands |
| Views that stay in the page | 5, and those with something unsaved | Proved: `kept.rs`, `real/20-limits` ◦ |
| Many pages one after the other leave nothing behind | 78 views | Proved in Chromium: `real/20-limits` ◦ |
| The first screen | 550 kB compressed | Held by `budget.mjs` |
| Opening a channel for the first time | 260 to 698 ms near the server, 832 to 1,284 ms with 80 ms there and back | Measured: `real/17-open` |
| **Memory and speed of a real phone** | | **Nothing** |

## Keeping accounts apart

| What | State |
| --- | --- |
| Nothing readable is stored, and the key can't be taken out | Proved: `harness` |
| Signing out leaves nothing, also without a server and in every tab | Proved: `harness`, and `real/4-session` ◦ over everything that a page can store. What stays says nothing about anybody: `own.rs` |
| Another account in the same browser sees and sends nothing of the first | Proved: `real/4-session` |
| A guest gets no cookie, no data that outlives the tab and none of the client | Proved: `harness` |
| The policy stops code from elsewhere | Proved: `harness`, `trial` |

## Calls

Members' calls are proved with a made-up engine (`demo-calls`), and the engine by itself with the real LiveKit in
Chromium, Firefox and Safari (`tests/call`). `real/21-call` joins the two: two people in the real client over the real
LiveKit, in Chromium and Firefox. Two real devices, Bluetooth and forced TURN are owner evidence.

## Still open

| What | Who |
| --- | --- |
| Safari itself, the oldest browsers, real phones, screen readers, input methods | Owner |
| Lines for new pages in `real/19-every-page` | Whoever adds a page |
| A test with thousands of members | Web worker, later |
