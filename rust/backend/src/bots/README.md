# Bots

Accounts that a program acts through. The wire types and addresses are in
[`bots.rs`](../../../crates/api/src/bots.rs). Rights come from [access](../access/README.md), and
[incoming webhooks](../webhooks/README.md) are a feature of their own.

## Rules

- **A bot is a member** with an account named `bot_<id>`, and holds exactly what it was granted. It gets
  nothing from the everyone role. `BLOCKED` lists what no bot ever gets, whoever grants it.
- **Nobody gives a bot more than they hold,** and nobody changes the code, environment or token of a bot
  that holds more than they do. Otherwise the bot would be a way around the first rule.
- **Nobody gets further in a channel through a bot than by themselves** ([`reach.rs`](reach.rs)). The rights in the
  [table below](#which-rights-are-compared-in-each-channel) are compared in every channel. As long as the bot has one of
  them where somebody doesn't, they can't give it a token, code or variables, or deploy it. That holds for private
  channels and for public ones that are closed to them, for owners, and for an AI client with their token. Nor can
  they let the bot begin to do more there than they can, because somebody may have its token already. The answer
  doesn't name the channel. Limiting the bot to other channels, taking rights from it, revoking, taking off the
  server, switching off and deleting always work.
- **`ManageChannels` is compared in every category too,** also for a bot that is limited to some channels. Whoever
  deletes a category opens its channels to those whom it kept out.
- **What a bot adds in its own name isn't compared in a channel,** only in the workspace. So somebody can let a bot post
  in a channel where they may only read, such as one for announcements. `AttachFiles` is among these, and it also lets
  a bot save new versions of files that others put there. The versions before stay as long
  as `FILE_RETENTION_DAYS` says, or without it for good.
- **For the log, only what opens something is compared.** Nobody decides anything by reading it.
- **A bot has no business at the door of a call.** It can't invite guests or let them in, because whoever lets somebody in
  vouches for them. If a bot stops because somebody who held it lost their place, links and guests that it brought from
  1.x go too.
- **A bot goes out of a call with whoever holds it.** While a moderator has put one of them out, the bot can't be in
  that call or moderate it. Muting counts only for the one who is muted.
- **Whoever lets a bot into something of theirs lets in those who run it, and nobody who comes later.** With a new
  token, a deployment, or rights with which it opens more there, the bot leaves what the person who does it isn't in:
  - every **conversation**. A line of the kind `bot.token`, `bot.code` or `bot.rights` says so there. A conversation
    of two is archived, and a group goes on without the bot. Whoever writes to it again gets a new conversation
  - every **private board** that names it. The bot is also taken off its cards, and the audit log says so
  - every **file** that is shared with it by name. Nothing says so but the list of people of the file.
- **What a bot owns stays with it,** such as a file that it made, also if others have worked on it since. It comes
  with the bot, like its code. **A bot inherits nothing.** When somebody deletes their account, a private file of theirs
  goes to a person who may edit it, or else with the account. Boards, notes, meetings and webhooks have no owner who
  could be followed by another.
- **A limited bot isn't in any private channel outside of its list,** although it is still among the people there.
- **What somebody holds of a bot stops with their membership** ([`holders.rs`](holders.rs)). `bot_holders` says
  who made the token and who deployed the code. When they are removed, banned or delete their account, the token
  or the hosted program stops in the same transaction, and the bot's sessions end. The same happens when they
  lose a right that the bot still has, in the workspace or in one channel, or a channel, a private board or a file that
  the bot still opens, but not in a timeout. A token that somebody else made goes on. Whoever manages bots reads it in the list, in `lost`, and gets
  a mail.
- **Somebody else can take over what runs** with `bots.take_over` (`deployed_by` says whose it is). The program goes on
  without a restart, and from then on it is theirs. So whoever leaves can hand a bot over before. The command names the
  revision and the holder that they saw, and is refused if either is another one by then. So it never starts again what
  somebody has just stopped, and never puts an older revision in place of a newer one.
- **What others give to a bot later stops nothing,** such as a private channel, a board or a file that they let it
  into. That is noted in `beyond` and `above`, so that only a loss counts. `bots.set_grants` is refused if a holder
  would get further in a channel with the bot than by themselves. A right in `above`, which somebody gave the bot
  although its holder doesn't have it in the workspace, stops nothing in a new channel or category either, unless it is
  one to see it, read there or join its calls. In every other channel it does: they can have had it there and lost it.
- **A new public channel that is closed to a holder** stops what they hold, because nobody let the bot in.
- **A new feature that names people** has to answer three things, if a bot can be named there: what the bot opens and
  another account doesn't, for `Beyond`, how it leaves, and when somebody is named or taken off, with
  `bots::let_in` or `bots::shared`. Meetings and connected accounts take no bots.
- **A token for AI clients** is held to its creator's rights each time, so it stops by itself.
- **Whoever adds a channel to a bot's list has to see it.** A private channel also needs the bot as one of
  its people.
- **Switching off, revoking or deleting ends the bot's sessions at once,** by the same rule as for people.
- **What a bot wrote stays,** also when it is deleted. `bots.names` still has its name.
- **Files, variables and logs are sealed.** Values of variables go in and never come out, except to the runner.
- **The log goes when somebody else gets the bot.** Whoever makes its token or deploys its code, and did neither before,
  finds it empty, and also what the program said when it crashed. The program before may still send lines for some
  seconds, until the runner has stopped it. Everybody else who may read the log can find words there from
  conversations, private boards and files that they aren't in. The apps say so beside it.

- **The list of bots only says how many channels each is limited to.** `bots.grants` has them for one bot. With all of
  them for each bot, the list and its stream wouldn't fit into an answer, and nobody could take a right away any more.

## Which rights are compared in each channel

`in_channel` in [`store.rs`](../access/store.rs) has every right in one of four groups. It doesn't compile without a new
one, so whoever adds a right decides this. Owners and administrators count as having each of them, also
`ModerateAudio`, because they may give it to anybody.

| Rights | Compared | Why |
| --- | --- | --- |
| `ViewChannel`, `ReadHistory`, `Connect`, `ViewScheduledCalls`, `ManageMessages` | Yes, also for the log | They open something: the channel with its files, its messages, its calls, its planned calls, and the files that were deleted there. `ManageMessages` also deletes what others wrote |
| `ManageChannels`, `PinMessages`, `MuteMembers`, `MoveMembers`, `ModerateAudio` | Yes | They decide about what others made or do there |
| `SendMessages`, `SendInThreads`, `CreateThreads`, `AttachFiles`, `AddReactions`, `MentionEveryone`, `Speak`, `Stream`, `UseVideo` | No | They only add something, in the bot's name. They open nothing |
| Everything about boards, notes, transcripts, planning calls, people and nicknames | No | The server asks for them in the whole workspace. An exception in a channel does nothing, and in the workspace nobody gives a bot more than they hold |
| `Administrator`, `ManageRoles`, `ManageWorkspace`, `ManageBots`, `ManageWebhooks`, `CreateInvites`, `DeleteInvites`, `ViewAuditLog`, `CreateGuestLinks`, `ManageGuestAccess` | No | No bot can have them (`BLOCKED`) |
| `ManageEmoji`, `EmbedLinks`, `DeafenMembers` | No | Retired. They do nothing |

## What a program does

1. It sends its API token as `Authorization: Bot abt_…` to `POST /bots/token` and gets a session for an
   hour. Using the session doesn't extend it. A token is exchanged at most 60 times a minute.
2. With `Authorization: Bearer …` it uses the same commands, queries and streams as people do. The server
   checks each of them for the bot, so there is no second list of rights to keep.
3. It listens on `chat:<channel>`, or it asks `POST /v2/bots/events` with a cursor.

**Events** are messages and reactions of the last hour in channels that the bot may read at that moment.
Messages are read when the bot asks, so one that was deleted meanwhile has no text. Without a cursor only
later events come. `missed` says that some are gone, after more than an hour or after a restored backup.

`missed` is about those that are gone. What is still there comes all the same.

After a restore the places go on behind the current time (`renew_streams`), and the events from the backup go. So no
cursor from before fits, however many new events there are when a bot asks again.

Senders write events without a place, so they never wait for each other. The next question gives out the
places. That way no event slips in behind a cursor, which a plain counter wouldn't guarantee.

New programs in Rust use [`aulora-bot`](../../../crates/bot/README.md), which does all of this. It runs
anywhere and doesn't need the bridge or a runner.

## Programs with the old SDKs

The published SDKs go on working through a bridge at `/bots/v1`. Whoever runs a bot changes two settings:

| Setting | Value |
| --- | --- |
| `AULORA_SITE_URL` | `https://<workspace>` |
| `AULORA_CONVEX_URL` | `https://<workspace>/bots/v1` |

It can't stay at the old Convex address, because the adapter for old clients answers there and never takes
a write. The API token stays the same.

The bridge has the eight functions that the SDKs have methods for: `botEvents:poll`, `channels:list`,
`messages:list`, `messages:send`, `messages:edit`, `messages:remove`, `reactions:toggle` and
`members:list`. They become the commands and queries of 2.0, with the same rights and limits.

**`bot.call` reached every function of Convex. It ends here** (audit row T11). Its replacement is the API
of 2.0: every command and query in [`aulora-api`](../../../crates/api/src/lib.rs) that the bot's rights
allow. These programs break and need a change:

- everything that calls another function, such as `messages:listThread`, `messages:pin`, `files:*`,
  `kanban:*` or `notes:*`. They get an error that names the function
- programs that read `overrides` or `memberIds` of a channel, which are empty or missing now
- programs that remove a reaction in a channel whose history they can't read
- programs that speak to Convex without an SDK, for example over its WebSocket.

Before the move, an operator can find them by searching the bots' code for `call(`.

## Code

Each change of files or variables makes a **revision** that never changes. Whoever saves files names the
revision that they began from, and is refused if somebody has changed one of these files since. Nothing runs before a person
**deploys** a revision, with exactly the files and variables that it has. The server keeps the last fifty
and the deployed one.

An AI client works through **MCP** at `/api/mcp`, with a token that a person makes for reading or writing,
for some bots or all, and for up to a year. The token never holds more than its creator does at that
moment. It writes drafts. It can't deploy, switch a bot on, restart it, grant anything, or see a value or
token. The audit decided this (T13). In 1.x such a client could start what it wrote.

## Hosted bots, and question Q2

Whether 2.0 may ship interpreters for TypeScript and Python is
[open](../../../../docs/rust-redesign/feature-audit.md#open-questions-for-the-product-owner). This server
has everything beside the runner: revisions, sealed variables, desired and reported state, bounded logs and
the runner's protocol of 1.x. So the 1.x runner can serve it.

**One switch.** `AULORA_HOSTED_BOTS=true`, together with `BOT_RUNNER_TOKEN`. The token alone starts nothing,
because every 1.x installation has one. The runner needs `CONVEX_HTTP_URL=http://<server>` and
`CONVEX_SELF_HOSTED_URL=http://<server>/bots/v1`.

| Answer to Q2 | What it means |
| --- | --- |
| **No** | Leave the switch off and remove the runner from the distribution. Programs run elsewhere with their API token. Code and variables stay readable for export, and `Deploy` is refused. The `/bots/runner` routes, `deployed`, `status` and `bot_logs` can go later. MCP and the editor then only keep source |
| **Yes, in the 1.x runner** | Ship its container with the switch off by default. It installs packages from npm and PyPI on every start, with network access. That is the gap that T06 wants closed. Its SDKs need the bridge for as long as they are published |
| **Yes, in a Rust supervisor** (T05) | The same protocol works for it. T06 adds locked dependencies that are resolved when a revision is deployed, so the build result has to be stored with the revision. That is a new table and one more state |
| **Only some languages** | Refuse the others in `Deploy`. Revisions keep their language, so nothing is lost |

Known values and tokens are blacked out in logs. What a program said when it crashed is hidden like its log. A program can still print them in another form, so
whoever reads logs is trusted with the bot.

## For other features

- **Licensing** must not count bots. An account with a row in `bots` is a bot. The authors of webhooks aren't members at all.
- **People** shows a bot's name through `set_bot_name`. `bots.names` and `webhooks.names` label messages.
  As in 1.x a new name is the nickname too, and a moderator can change that afterwards.
- **Files.** A bot sends uploads like a person, with `AttachFiles`.
- **The installer** sets the switch, and routes `/bots/`, `/v2/`, `/api/mcp` and `/api/webhooks/` to this
  server. `/bots/runner/` should be reachable only for the runner.
- **Desktop** compares `bots.source` of a revision with that of the deployed one, to show what a person is
  about to approve. `changed` marks variables, because their values can't be shown.
- **Changing the root key** seals the files, variables, logs and events again. The module names the columns.

## The import from 1.x

[`import.rs`](import.rs) moves code and tokens. Accounts, permissions and nicknames are parts of identity
and access.

| 1.x | 2.0 |
| --- | --- |
| `bots` | `bots` and one row in `bot_revisions`, with `revision` as it is. 1.x didn't know who made that state, so it stands under the bot's creator. Variables that can't be read are left out, and the report says so |
| `tokenHash`, `botMcpTokens` | The same digests, so tokens go on working. An MCP token without any of its bots stays behind and never becomes one for all |
| `botFiles` | `bot_files`, in that one revision |
| `botLogs` | `bot_logs`, by the time of each line. They keep what 1.x hadn't blacked out |
| `status`, `hostedTokenHash` | Only `stands_still`, if the old server ran its program |
| `restartNonce`, `botEvents`, `botRunner` | Nothing |

**No program starts by itself.** Bots that ran in the 1.x runner stand still after the move until a person
deploys them. The report has the name of each, under "Good to know". A bot that runs elsewhere goes on
with its token.

**Whoever misses such a bot has to learn why.** `Bot::stands_still` marks it, for the app's page and for
its profile. `aulora doctor` and the owners' overview count them, and so does the end of the import's
report. The mark goes when somebody deploys the bot, or when a program elsewhere signs in with its token.
