# What 2.0 has of every feature

Written 28 December 2026. It goes through the 178 items of [the feature audit](feature-audit.md) and says for each
client whether a person can reach it. [What's left](whats-left.md#what-1x-has-and-20-doesnt) sorts what is missing.

**What it describes:** `main` at 8e560196d with the open bundles for the server (#389), the phones (#390), the web
(#391), the desktop (#385) and the documents (`rust/engine-gaps`), as they were then, and with this branch.

**How it was found:** by reading. Every command and query of the server was looked for in each client, then the words
and buttons on its screens, and those were compared with the controls that 1.x has. **Nobody pressed anything for
this.** So "yes" says that the way there is in the code, and not that it works on a real device. The gates for
[the desktop](desktop-gate.md), [the web](web-gate.md) and [the documents](documents-gate.md) say what is proved. The
last two pages are still in the bundles.

| Word | Meaning |
| --- | --- |
| yes | A person can reach all of it there. For the server: it is built |
| part | Something of it is missing, and the last column says what |
| no | It isn't there |
| – | Not meant for this client, by [the release matrix](feature-audit.md#platform-release-matrix) or because 1.x never had it there |
| cut | Dropped on purpose |

### Connections, identity and membership

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| A01 | Finding a server by its address | yes | yes | yes | yes | yes |  |
| A02 | Several servers and accounts | yes | yes | yes | yes | yes | On the web, other servers are links |
| A03 | Getting out of a connection that hangs | – | yes | yes | yes | yes |  |
| A04 | Too old an app is told so, with the way to a newer one | yes | yes | yes | yes | yes |  |
| A05 | Staying signed in, and signing out | yes | yes | yes | yes | yes |  |
| A06 | Registering, password, confirming the address, a new password | yes | yes | yes | yes | yes |  |
| A07 | GitHub, Google, Microsoft and Apple | yes | yes | yes | yes | yes |  |
| A08 | A provider of one's own (OIDC) with groups | yes | yes | yes | yes | yes |  |
| A09 | Signing in through the system's browser | yes | yes | – | yes | yes |  |
| A10 | The first owner | yes | yes | yes | yes | yes |  |
| A11 | Who may register, and who may join | yes | yes | yes | – | – |  |
| A12 | Making invites | yes | yes | yes | yes | yes | Phones make a link. The other kinds are for administrators |
| A13 | Using an invite | yes | yes | yes | yes | yes |  |
| A14 | Joining by an allowed address | yes | yes | yes | yes | yes |  |
| A15 | Deleting one's account | yes | yes | yes | yes | yes |  |
| A16 | Second factor and backup codes | yes | yes | yes | yes | yes |  |

### Workspace, roles and access

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| R01 | Settings by rights | yes | yes | yes | – | – |  |
| R02 | Owners | yes | yes | yes | – | – |  |
| R03 | Name, description, logo | yes | yes | part | yes | yes | Web: the logo only stands on the sign-in page and can't be changed. #325 has both |
| R04 | Roles, their order and colors | yes | yes | yes | – | – |  |
| R05 | Rights, and why something is refused | yes | yes | yes | – | – |  |
| R06 | Other rights in a channel or category | yes | yes | yes | yes | yes |  |
| R07 | Kick, timeout, ban | yes | yes | yes | yes | yes |  |
| R08 | Audit log with filters | yes | yes | yes | – | – |  |
| R09 | Switching parts of Aulora on | yes | yes | yes | – | – |  |
| R10 | Addons menu | cut | cut | cut | cut | cut |  |
| R11 | Making, changing and archiving channels | yes | yes | yes | yes | yes |  |
| R12 | Private channels, joining, blocking someone | yes | yes | yes | yes | yes |  |
| R13 | Categories, and moving channels | yes | yes | yes | yes | yes | Phones choose the category, and don't change the order, as in 1.x |
| R14 | Conversations of two and groups | yes | yes | yes | yes | yes |  |
| R15 | Pinning and hiding, links to channels | yes | yes | yes | yes | yes |  |
| R16 | Muting others for all, and unused rights | yes | yes | yes | – | – | Built as proposed. Q7 is open |

### Messages, threads and reactions

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| C01 | Reading, older pages, going to a message | yes | yes | yes | yes | yes |  |
| C02 | Sending, with limits | yes | yes | yes | yes | yes |  |
| C03 | Bold, italics, links, code | yes | yes | yes | yes | yes |  |
| C04 | Drafts | – | yes | yes | yes | yes |  |
| C05 | Sending without a connection | yes | yes | yes | yes | yes |  |
| C06 | Old drafts without an account | cut | cut | cut | cut | cut |  |
| C07 | Replies with a quote | yes | yes | yes | yes | yes |  |
| C08 | Copy, edit, delete | yes | yes | yes | yes | yes |  |
| C09 | Names while typing | yes | yes | yes | yes | yes |  |
| C10 | @here and @everyone | yes | yes | yes | yes | yes |  |
| C11 | Pinned messages | yes | yes | yes | yes | yes |  |
| C12 | Reactions | yes | yes | yes | yes | yes |  |
| C13 | Threads | yes | yes | yes | yes | yes | Following and leaving one on phones is new on this branch |
| C14 | A reply that also goes to the channel | yes | yes | yes | yes | yes |  |
| C15 | One's threads | yes | yes | yes | yes | yes |  |
| C16 | Read and unread | yes | yes | yes | yes | yes |  |

### Files, search and people

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| F01 | Adding files, with progress | – | yes | yes | yes | yes |  |
| F02 | Uploads, checked and sealed | yes | – | – | – | – |  |
| F03 | Downloads by short-lived addresses | yes | – | – | – | – |  |
| F04 | Pictures, sound and film in the app | yes | yes | yes | part | part | Phones can't play sound or film. See M04 |
| F05 | Going to a channel, person or message | yes | yes | yes | yes | yes |  |
| F06 | Search on the device | – | yes | yes | yes | yes |  |
| F07 | Members | yes | yes | yes | yes | yes |  |
| F08 | Profile and picture | yes | yes | part | yes | yes | Web: no pictures of people anywhere, and no way to choose one's own. #325 has both |
| F09 | Private notes about someone | yes | yes | yes | yes | yes |  |
| F10 | Presence and status | yes | yes | yes | yes | yes |  |
| F11 | Who is typing | yes | yes | yes | yes | yes |  |

### Notifications

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| N01 | What notifies, and for how long not | yes | yes | yes | yes | yes |  |
| N02 | Sounds, with volume and switches | – | yes | yes | yes | yes |  |
| N03 | Notices while the app is open, unread totals | yes | yes | part | yes | yes | Web: no totals of other servers, because the page asks no other server anything |
| N04 | Notices of a closed browser | yes | – | yes | – | – |  |
| N05 | One's devices | yes | yes | yes | yes | yes |  |
| N06 | Push through the relay | part | – | – | yes | yes | The bundled relay is that of 1.9.1 and wakes no phone over UnifiedPush |
| N07 | Many receivers, once each | yes | – | – | – | – |  |

### Calls

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| V01 | Calling, ringing, voice channels | yes | yes | yes | yes | yes |  |
| V02 | Limits and rights for calls | yes | yes | yes | yes | yes |  |
| V03 | One device at a time, and moving the call | yes | yes | yes | yes | yes |  |
| V04 | Alone in a call | yes | yes | yes | yes | yes |  |
| V05 | Calls through LiveKit | yes | yes | yes | yes | yes |  |
| V06 | Relay for strict networks, with a test | yes | – | – | – | – |  |
| V07 | No calls without LiveKit | yes | yes | yes | yes | yes |  |
| V08 | Sharing a screen | yes | yes | yes | no | yes | iPhone: [needs the owner's decision](ios-client.md#sharing-the-screen) |
| V09 | The stage and its controls | yes | yes | yes | yes | yes |  |
| V10 | Devices, levels, push-to-talk | – | yes | yes | part | part | Phones have "Join muted" only. 1.x also had push-to-talk, both volumes, the gate, switches for noise, echo and level, mirroring, camera quality and "Join with camera on" |
| V11 | Taking noise away | – | yes | yes | yes | yes | Phones use what the system has |
| V12 | Voice isolation | – | no | no | – | – | Waits for Q8. The web says that it isn’t there. The desktop takes "Enhanced" instead, without a word |
| V13 | Backgrounds | – | yes | yes | – | – |  |
| V14 | Less video on a poor connection | yes | part | yes | part | part | Desktop and phones lower the camera and then turn it off **without a word**, and offer no "Undo". The engine has both (`View::reduction`, `Command::UndoReduction`) |
| V15 | A small window for the call | – | yes | yes | – | – | Phones: M07 |

### Meetings, guests and transcripts

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| H01 | Lists of meetings | yes | yes | yes | yes | yes |  |
| H02 | Planning and changing one | yes | yes | yes | yes | yes |  |
| H03 | When it opens, and for whom | yes | yes | yes | yes | yes |  |
| H04 | Waiting, knocking, letting in | yes | yes | yes | yes | yes |  |
| H05 | Links for guests | yes | yes | yes | – | – |  |
| H06 | The guests' own page | yes | – | yes | – | – |  |
| H07 | Letting guests in, removing them | yes | yes | yes | – | – |  |
| H08 | Transcripts while a call runs | yes | yes | yes | yes | yes | Phones show that and the text, and let someone opt out. They don't start one |
| H09 | The transcriber | part | – | – | – | – | Still the Python program of 1.x. Waits for Q1 |
| H10 | Library of transcripts | yes | yes | yes | – | – |  |
| H11 | Summaries | yes | yes | yes | – | – |  |

### Boards, GitHub and notes

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| K01 | Boards and who may see them | yes | yes | yes | yes | yes |  |
| K02 | Columns, labels, limits | yes | yes | yes | yes | yes |  |
| K03 | Making and moving cards | yes | yes | yes | yes | yes |  |
| K04 | A card and two people who change it | yes | yes | yes | yes | yes |  |
| K05 | Search and filters | yes | yes | yes | yes | yes |  |
| K06 | Comments and activity | yes | yes | yes | yes | yes |  |
| K07 | Files on cards | yes | yes | yes | yes | yes |  |
| K08 | Timer | yes | yes | yes | yes | yes |  |
| K09 | Archive and delete | yes | yes | yes | yes | yes |  |
| K10 | Connecting GitHub | yes | yes | yes | yes | yes |  |
| K11 | Repositories, issues and pull requests | yes | yes | yes | yes | yes |  |
| K12 | GitHub on cards | yes | yes | yes | yes | yes |  |
| K13 | Library and folders | yes | yes | yes | yes | yes |  |
| K14 | Writing notes | yes | yes | yes | yes | yes |  |
| K15 | Tags | yes | yes | yes | yes | yes |  |
| K16 | Search in notes | yes | yes | yes | yes | yes |  |
| K17 | History | yes | yes | yes | yes | yes |  |
| K18 | Archive and delete | yes | yes | yes | yes | yes |  |

### Bots and webhooks

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| T01 | Bots | yes | yes | yes | – | – |  |
| T02 | Their rights | yes | yes | yes | – | – |  |
| T03 | Their code | yes | yes | yes | – | – |  |
| T04 | Their variables | yes | yes | yes | – | – |  |
| T05 | Running them on the server | part | – | – | – | – | The server speaks with a runner, and 2.0 ships none. Bots that run elsewhere work. Waits for Q2 |
| T06 | Their npm and pip packages | no | – | – | – | – | Belongs to T05 |
| T07 | State and logs | yes | yes | yes | – | – |  |
| T08 | Bots that run elsewhere | yes | yes | yes | – | – |  |
| T09 | Events for bots | yes | – | – | – | – |  |
| T10 | SDKs | yes | – | – | – | – | Those of 1.x through a bridge, and one in Rust |
| T11 | Any function of the backend | cut | cut | cut | cut | cut |  |
| T12 | Tokens for AI clients | yes | yes | yes | – | – |  |
| T13 | What AI clients write, and who approves it | yes | yes | yes | – | – |  |
| T14 | Webhooks | yes | yes | yes | – | – |  |
| T15 | Posting through a webhook | yes | – | – | – | – |  |

### The apps themselves

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| D01 | A place for everything, and coming back to it | – | yes | yes | yes | yes |  |
| D02 | Light and dark | – | yes | yes | yes | yes |  |
| D03 | One's own messages on the right | – | no | yes | – | – | Desktop: not there, and 1.x had it. Waits for Q8 |
| D04 | Error log | – | yes | yes | yes | yes |  |
| D05 | Window | – | yes | – | – | – |  |
| D06 | Menus, tray, shortcuts | – | yes | – | – | – |  |
| D07 | Links that open the app | – | yes | – | – | – |  |
| D08 | Notices of the system, unread mark | – | yes | – | – | – |  |
| D09 | Choosing a screen or window, with its sound | – | yes | – | – | – |  |
| D10 | Call window on top | – | yes | – | – | – |  |
| D11 | Updates | – | part | – | – | – | Built. Packages aren't [ready](../../rust/deploy/release/parts.json) |
| M01 | Getting around | – | – | – | part | part | No swipe from a conversation to its members. The iPhone ticks for emojis only |
| M02 | Text size, touch, role colors | – | – | – | yes | yes |  |
| M03 | Search | – | – | – | yes | yes |  |
| M04 | Camera, photos, files | – | – | – | part | part | Neither plays sound or film. Android opens them in another app after saving (new on this branch), and the iPhone's sheet can do that too. Android can't paste a picture |
| M05 | Notices and marks | – | – | – | yes | yes |  |
| M06 | Sound routes, camera, sharing | – | – | – | part | yes | iPhone: V08 |
| M07 | Calls in the background, small window | – | – | – | yes | yes |  |
| M08 | Boards by touch | – | – | – | yes | yes |  |
| M09 | Notes on a phone | – | – | – | part | part | The list can't be sorted by title or by when a note was made |
| M10 | Demo for the stores | – | – | – | yes | yes |  |
| M11 | Packages for the stores | – | – | – | part | part | Built by CI, without the owner's keys |
| M12 | Updates past the stores | – | – | – | cut | cut |  |

### Administration

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| O01 | Overview | yes | yes | yes | – | – |  |
| O02 | Ways to sign in | yes | yes | yes | – | – |  |
| O03 | Variables | yes | yes | yes | – | – |  |
| O04 | Mail | yes | yes | yes | – | – |  |
| O05 | Storage | yes | yes | yes | – | – |  |
| O06 | Push relay | yes | yes | yes | – | – |  |
| O07 | Sealed data | yes | – | – | – | – |  |
| O08 | Keys of an external service | yes | – | – | – | – |  |
| O09 | State of the keys | yes | yes | yes | – | – |  |
| O10 | Versions and switches for all apps | yes | yes | yes | – | – |  |
| O11 | License | yes | yes | yes | – | – |  |
| O12 | Monthly numbers | yes | yes | yes | – | – |  |

### Installation and releases

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| I01 | Installer | yes | – | – | – | – |  |
| I02 | Compose files | yes | – | – | – | – |  |
| I03 | Convex dashboard | cut | – | – | – | – |  |
| I04 | Setup | yes | – | – | – | – |  |
| I05 | Proxies | yes | – | – | – | – |  |
| I06 | Coolify | yes | – | – | – | – |  |
| I07 | Backups on request and at night | yes | yes | yes | – | – |  |
| I08 | What is in a backup | yes | – | – | – | – |  |
| I09 | Restore, with a trial | yes | – | – | – | – |  |
| I10 | Updates of the server | yes | yes | yes | – | – |  |
| I11 | Service for the updater | yes | – | – | – | – |  |
| I12 | Update with a way back | yes | – | – | – | – |  |
| I13 | Jobs and their state | yes | – | – | – | – |  |
| I14 | Releases | part | – | – | – | – | Everything but the web says "not ready" |

### Website and guides

| | | Server | Desktop | Web | iPhone | Android | What is missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P01 | Website and downloads | – | – | part | – | – | Says nothing of 2.0 yet |
| P02 | Demo on the website | – | – | cut | – | – | Still there |
| P03 | Guides | – | – | no | – | – | All 19 are about 1.x |
| P04 | List of the settings | – | – | no | – | – | 2.0 has [one](../../rust/deploy/SETTINGS.md) that the website doesn't show |
