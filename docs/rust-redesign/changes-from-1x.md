# Changes from 1.x

Every deliberate difference in what the 2.0 server allows, refuses or remembers. M2 stops on any
difference in permissions that isn't listed here. Each package adds its own section.

## Access

### Can break something that works today

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| An archived channel still took messages, reactions, files and calls. Only webhooks were refused. | It takes nothing new. Reading, moderation and settings still work. | **Bots** that post to an archived channel get `denied`. Webhooks see no change. People see that the channel is closed. | Before the import, find bots that post to archived channels. Restore the channel or point the bot elsewhere. |
| `ManageChannels` was enough to grant any permission through a category override, or through the overrides of a new channel. | The rule for existing channels applies everywhere: only permissions that you hold, and only for roles and people below yours. Nobody but an owner changes an entry that names themselves. | Managers who used categories this way. **Existing overrides keep their full effect**, also those that grant more than their author holds. They are checked only when someone changes them. | Review category overrides for `Administrator` and management rights. Anyone who may edit an entry can remove it. Only someone who holds the permission can put it back. |
| Someone in a timeout could still kick, ban, change roles and manage channels. | A timeout leaves only reading, whatever the roles say. | Moderators who are in a timeout. Owners can't be in one. | Another moderator above them, or an owner, ends the timeout. |
| An invite for one address worked for any account with that address, verified or not. | The address must be verified first. | Invited people with an unverified account. They are told to verify it. | Set up outgoing mail, which 2.0 needs anyway, or send an invite without an address. |
| Someone with `ManageChannels` could change a private channel without being in it, if they had its ID. The apps never showed it to them. | Whoever isn't in the channel gets `not_found`. | Scripts and bots that manage private channels from outside, also as an owner. | Add the account to the channel first. A member with `ManageChannels` can do that. |
| `AUDIT_LOG_RETENTION_DAYS` and the `INVITE_*` limits were environment variables. | An owner sets the log's retention in the workspace settings. A new workspace starts with 180 days, and 0 still keeps it forever. The invite limits are fixed at the old defaults. | Operators who set these variables. After an import nothing is cleaned up until the retention is known. | The import carries the setting over. Otherwise an owner sets it. |

### Grants

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| `ManageEmoji`, `EmbedLinks`, `DeafenMembers` and `MoveMembers` could be granted. Only `MoveMembers` did anything: it also ended calls. | Retired. Imported masks keep the bits, and `MoveMembers` still ends calls. Nobody can add them. | People who edit roles. | Use `MuteMembers` to let someone end calls. |
| Nothing could mute another person. `MuteMembers` only ended calls. | `ModerateAudio` can. Nobody has it until a role or an override names it, not even owners and administrators. | Whoever wants to mute others. | Give a role `ModerateAudio`. This is the default for question Q7, and the owner can change it. |
| Owners couldn't change their own roles. | They can. | Owners. It adds no power except grants like the one above. | Nothing. |

### Stricter

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Invite codes were stored as a plain SHA-256. Anyone with a copy of the database could check guesses of a typed code, such as `welcome-team`. | They are stored under a secret of the server, so a copy confirms nothing. Imported codes keep working. | Nobody. **Backups of 1.x still hold the plain hashes** of codes that work in 2.0. | After the move, revoke typed codes that are still open and make new ones, or let the old backups expire. Generated links and codes are too long to guess. |
| Somebody who was banned could delete their account and register again with the same address. | The ban goes on. It keeps a keyed digest of the address and of each account at a provider, and refuses whoever proves one of them. It goes with the ban: at once when somebody lifts it, and within an hour of its end. Nothing is kept of anybody who isn't banned. | Moderators see "A deleted account" in the list of bans, without a name or an address, and can lift the ban. | Nothing. [What the server keeps, and why](../../rust/deploy/README.md#what-stays-of-somebody-who-was-banned). |
| Any signed-in owner session could promote or demote owners. | The session must have been confirmed in the last ten minutes. | Owners, who are asked for their password or second factor. | Nothing. |
| Moving a channel needed `ManageChannels` in the channel only. | It is also needed in the target category, or in the workspace when moving out of all categories. So deleting a category with channels in it needs it in the workspace too. | Managers of single categories. | Grant `ManageChannels` in both. |
| A role that an identity provider's group created started at the top. | It starts at the bottom. Neither has permissions. | New roles only. Existing ones keep their place. | Move the role up. |
| Anyone with a link could look at an invite. | One has to sign in first, and guesses are limited. | People who open a link before they have an account. | Nothing. |
| An allowlisted address was proven with an emailed code. | Verifying the account's address does the same. | People who join through the allowlist. | Nothing. |
| Anyone's ID could be put in a private channel or a conversation. | They have to be members of the workspace. | Scripts that add people before they join. | Add them after they join. |
| A conversation could be opened during a timeout. | It can't. | People in a timeout. | Nothing. |
| Names, topics and the number of roles, categories and channels had no limit. | New ones have generous limits. Imported ones stay. | Workspaces with over 250 roles, 250 categories or 5,000 channels can't add more. | Remove some. |

### More forgiving

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Only a current member could be banned. | Any account can, also after it has left. | Moderators. | Nothing. |
| Someone who was kicked and came back got the same conversation again without being in it. | They keep their conversations, and can't read them while they are outside. | People who return. | Nothing. |
| A bot in a private channel got live events only with `ViewChannel`, though it could read the messages without it. | `ReadHistory` is enough for both. | Bots with `ReadHistory` and without `ViewChannel`. | Nothing. |
| Overrides of a deleted role stayed behind and blocked later edits. | They go with the role. | Nobody loses a right. | Nothing. |

### The same as 1.x

These were checked because they may look like changes.

- An owner or administrator can't read a private channel or a conversation without being in it.
  `requireChannelAccessForUser` already demanded that.
- People see every private channel and conversation that they are in, and read it with `ReadHistory`.
  `ViewChannel` isn't needed for that. Downloads, typing and read markers do ask for it, as before.
- A bot holds exactly its grants and never the rights of everyone.
- All 200 decisions of the M0c answer key.

## Calls

### Can break something that works today

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Two people were connected directly, and LiveKit was optional. | Every call goes through LiveKit. Without it calls are off. | Servers without LiveKit | Install with `--calls`, or run a LiveKit and set `LIVEKIT_*` |
| Everyone in a call could speak. `Speak` was in the role editor and did nothing. | Without `Speak` one can only listen. | People to whom a role or an override denies it. New workspaces give it to everyone | Nothing, if nobody was denied it. The server can list everyone it affects, by role and override |
| A timeout, a kick or a lost channel didn't end a running call. | The person is out at once, and their token is refused. | People who lose access during a call | Nothing |
| Calls went on after a channel was archived or calls were turned off. | They end. Without video, cameras go off. | People in such a call | Nothing |

### Different

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| The app sent a heartbeat every few seconds, and lost its seat after 45 without one. | LiveKit says who is there. A lost app keeps its seat for 75 seconds, because apps try to come back for a minute. | Others see someone who crashed for up to two minutes | Nothing |
| Signing out left the call running. | It ends the seat, also when the session is ended from another device. | People who sign out during a call | Nothing |
| `disablePipVideo` and `disableAutoDegrade` could only be set through the API. | The workspace settings have a switch for each: pictures in the small call window, and lowering video on a poor connection. The import takes both along. `disableNewCallTransport` is gone with direct calls. | Whoever manages the workspace | Turn one off only if that part has a fault. The apps follow at once |
| One could make others' devices ring as often as one liked. | 10 calls in a row ring, and then 3 more each minute. Beyond that a call still starts and people can join it, but it rings nobody, and the person who started it is told so. Calls in voice channels ring nobody and don't count. | People who call very often | Nothing |
| The phone app had a volume of its own for the microphone and one for the sound of a call. | The phone’s own volume buttons do that for the sound, and the system keeps the level of the voice. New: under *Sound and people* in a call one can stop hearing a single person. A volume for each person, as on the desktop, isn’t possible on phones with LiveKit’s SDK. | People who had changed them on a phone | Nothing |
| The camera went on by itself in a video call. | It is off when somebody joins, everywhere, until they turn it on. *Join with camera on* changes that for every call on this device, and is off at first, also for whoever had it on in 1.x. A guest can say so before each visit. The first time that somebody shows their room, one line says that a background can be chosen. | Whoever joins a video call | Nothing |
| Whoever started a ringing call and opened it again had answered it. | It goes on ringing. | People whose app restarts while it rings | Nothing |
| A conversation rang everyone in it. | It rings only those who could answer, so nobody in a timeout. | People in a timeout | Nothing |
| Calls and camera had one token for 4 hours and screens another for an hour. | One token for ten minutes, for one device and one room. | Nobody. The app gets a new one for each connection | Nothing |
| Tokens let an old connection of the same person in. | Each entry has an identity of its own, and the earlier one is refused. | Nobody | Nothing |
| A picture of one's own could stand behind one in calls. | It still can. The desktop app doesn't bring it along, because 1.x keeps it to itself. The room is blurred until they choose it once more, and the settings say so. | People who had such a picture in the desktop app | Nothing |
| A call could last without its media server. | It ends after five minutes, if neither the server nor any app in it reaches LiveKit. | People in a call during a long outage | Nothing |

### New

| What | Who may |
| --- | --- |
| Taking someone's microphone away for the rest of the call, and giving it back | `ModerateAudio`, over people with a lower role |
| Putting someone out for the rest of the call, and letting them back in | Whoever may end the call, over people with a lower role |

Both are in the audit log, and so is a moderator's end of a call that they aren't in. Conversations have
no moderators.

### The same as 1.x

- One call for each voice channel or conversation, one seat for each person, and one share at a time.
- Ringing for 60 seconds. The first answer stops it for everyone in a group.
- Taking a call over from another of your devices has to be confirmed first.
- Five minutes alone, Stay, and `AULORA_CALL_ALONE_TIMEOUT_SECONDS`.
- Participants, the person who started it, and holders of `MuteMembers` or `MoveMembers` can end a call.
- Relay sign-ins, with the same variables and limits.
- No history of calls. An import brings none.

## Meetings

### Can surprise someone

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| An invitation of everyone's role let nobody in. | It invites every member. | People who chose it for a planned call | Look at planned calls that name this role |
| A planned call in a private channel was in everyone's list. | Only people in the channel see it. | Members who aren't in the channel | Nothing |
| Whoever was in the channel's call stayed when an invite-only meeting began there. | The first invited person who joins is asked. If they agree, the room is the meeting's, and people who aren't invited are put out and told why. Until then everything stays as it is. | People in the channel at that moment | Plan the meeting without a channel |
| A setting in the app was enough to send summaries to a model in the own network, or over http. | The host must also be in `SUMMARY_ALLOWED_HOSTS`. Everything else has to be a public https address, also after its name was looked up. | Servers with a model at home. The import and the settings say so | Set `SUMMARY_ALLOWED_HOSTS=ollama:11434`, with the host and port of the service |
| The key for summaries went to any address that was entered. | A new address needs the key again. | Whoever changes the settings | Enter the key once more |

### Different

| 1.x | 2.0 | Who notices |
| --- | --- | --- |
| Invited people needed `ViewScheduledCalls` to see their meeting. | An invitation is enough. | Invited people without that permission |
| Someone who was turned away could ask again at once by leaving first. | They wait a minute either way. | People who knock |
| Hidden meetings used up places in the list of past ones. | The list is always full. | People with many meetings |
| Keeping your voice out of a transcript was only in the app. | The server refuses it too, also from an old app. | Nobody |
| A lost answer to the transcriber ended that person's transcript. | The same lines again get the same answer. | People with a bad connection to the transcriber |
| Someone in a timeout could ask for a summary. | They can only read. | People in a timeout |
| A new summary that was stopped halfway hid the old one. | The old one stays. | Whoever asks for another summary |
| Someone in the call could let a guest into an invite-only meeting with a link to the channel. | Such a guest needs a link to the meeting. | Whoever invites guests to meetings |
| Whoever held `ManageGuestAccess` saw and let in the guests of every call. | Only of calls that they can join themselves. They can still revoke every link. | Whoever manages guests without being in a private channel |
| A guest link went on when whoever made it lost the channel. | It pauses until they may join there again. | Guests with a link of somebody who changed teams |
| A guest stayed when whoever let them in lost the channel. | They go too, unless somebody else let them in. | Guests of somebody who loses their place during a call |
| Turning guests off left them in the call. | They are out at once. | Guests in a call |
| The names of guests lost look-alike characters. | Only characters that change the text around them go. | Nobody |

### New

| What | Who may |
| --- | --- |
| Closing the door of a meeting, so that nobody new gets in without asking | Its hosts |
| Silencing and removing people in the meeting's call while it runs, except administrators and people with a higher role. It is in the audit log | Its hosts |
| Seeing why one was put out of a call, and whom to ask to be let in again | Whoever was put out |
| Searching what was said in all transcripts | `ViewTranscripts` |
| Exporting a transcript with its summary as Markdown | `ViewTranscripts` |
| A notice when a meeting opens, when it is planned, changed or cancelled, and when someone knocks | Everyone it concerns, once notifications use it |
| A note that belongs to a meeting, made and opened from the meeting's page. Everyone who may see notes can read it, and the button says so | `ViewNotes`, and `CreateNotes` for the first one |
| A copy of a meeting in one's own calendar | Everyone who sees the meeting, once a calendar is connected |

### The same as 1.x

- No repeating meetings. 1.x had none either.
- Titles, descriptions, names of guests, what was said and summaries are sealed.
- The limits for meetings, links, guests and transcripts, and all their permissions.
- Whoever may read transcripts reads all of them.
- The requests of the transcriber, the prompts for summaries, and their provider and addresses.
- Transcripts are kept for 30 days unless the settings say otherwise.
- An import brings meetings, guest links, transcripts and the settings. Links that people have sent go on
  working. Waiting rooms and guests' visits stay behind, because every call has ended.

## Identity

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| A provider sign-in skipped the second factor. | Every sign-in asks for it. | People who turned one on | `aulora recover-factor <email>`, or an owner in the app, for someone who lost theirs |
| A Microsoft account could join an account with the same address if Better Auth took the address as verified. | Microsoft's plain `email` claim never counts. The person types a mailed code once. | People who sign in with Microsoft for the first time | Add the optional `xms_edov` claim to the Entra app |
| A provider that didn't vouch for the address made a separate account or was refused. | The person types a mailed code, and then joins their account. | First sign-ins through such a provider | `OIDC_TRUST_EMAIL=true`, for a provider that owns its addresses |
| An address was never checked. A first provider sign-in ended older sessions and kept the password. | It also removes the old password and providers, and says so. | People with an unconfirmed address who use a provider for the first time | Ask people to confirm their address, or to connect the provider in their settings, before they sign in with it |
| An account existed right after registration. | It exists after the mailed code. | New members | Mail must work |
| Mail was optional. | Nobody but the owner can join until a relay accepted a test mail. | Operators | Set up SMTP or Resend and send the test |
| STARTTLS was used if the relay offered it. | It is required, and a password is never sent without encryption. | Operators with an old or internal relay | `SMTP_TLS=implicit`, or `none` for an internal relay without a password |
| A letter that the relay didn't take was gone. | It is tried for three to five hours, and a code or link that has ended meanwhile isn't sent. | People during an outage of the relay | Nothing |
| Mail went through the SMTP gateway container. | The server speaks SMTP itself. | Operators | Remove `SMTP_GATEWAY_URL` and `SMTP_GATEWAY_TOKEN`. Set `SMTP_HOST` and the other `SMTP_` variables |
| One database login did everything. | The tables belong to a second role. | Operators | Set `AULORA_MIGRATION_DATABASE_URL` |
| `X-Real-IP` was believed. | Only listed proxies are, through `X-Forwarded-For`. | Operators behind a proxy | Set `AULORA_TRUSTED_PROXIES` |
| Sensitive changes needed a session. | They need a password or code from the last ten minutes. | Everyone, now and then | Nothing |
| A browser's cookie was renewed while it was in use. | It lives 400 days from the sign-in, the most that browsers accept. A session still ends 30 days after its last use. | People who use one browser for more than 400 days sign in again once | Nothing |
| `SETUP_TOKEN` could be short. | It needs 16 characters. | Automated installs | Use a longer one |

## Connected accounts and GitHub

Google Calendar is new in 2.0, so nothing changes there.

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| People pasted a personal access token. | They connect through the operator's GitHub App. Pasted tokens aren't imported. Whoever had one sees that they have to connect again. | **Everyone who connected GitHub** has to do it once more. Links on cards stay. | Register a GitHub App from the server settings, with one button there and one at GitHub. Without one nobody can browse GitHub. The import's report names the people. Ask them to delete their old token on GitHub, because Aulora can't. |
| A token reached every repository that it was made for. | The app sees only repositories whose owners installed it there. | People with repositories of an organization that hasn't installed the app. | Ask the organization to install it. |
| All repositories came as one list, the last changed first. | The list is grouped by the account that owns them. | People who browse. | Nothing. |
| Browsing needed the Board addon and `ViewKanban`. | GitHub is a section of its own with its own switch. Every member can connect. An import turns it on if the Board was on. | People without the Board. They can do more. | Turn GitHub off in the workspace settings. Nothing is deleted, and it goes on when it is on again. |
| Disconnecting deleted the token here. | It also revokes the grant at GitHub. | Nobody. | Nothing. |
| Someone in a timeout could browse, and couldn't connect. | The same. They can't comment either. | Nobody. | Nothing. |
| Linking an item from the browser shared its title without another question. | The person first sees what becomes visible, with a warning for private repositories. | People who link private items. | Nothing. |

## Installing and running a server

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Setup finished without mail. | It finishes once a relay has accepted a test mail. | Operators without a relay. | Set up any SMTP relay, or Resend. |
| An update kept the server running, and only the web page could go back. | The server is away while it is backed up and updated. If the new version doesn't start, the old one and its data come back. | Everyone, for a few minutes. | Update at a quiet time. |
| The beta channel took previews from the tags of the repository. | `AULORA_UPDATE_CHANNEL=beta` reads a signed page of its own. `import --old-env` offers to take the setting along. | Operators on the beta channel. | Nothing. |
| Backups ran only with the `backups` profile, and a request from the app did nothing but leave a note. | They run by default, and the runner answers requests. | Operators, who need disk space for them. | `BACKUP_ENABLED=false`, or fewer with `BACKUP_RETENTION`. |
| A restored server went on sending mail, notifications and webhooks. | It sends nothing until `aulora go-live`, and everyone signs in again. The same goes for a server whose public address changed. | Operators who restore or move a server. | Run `auloractl go-live` after checking it. |
| A restore overwrote the database. | The old one is kept as the way back. As long as it is there, **deleted files stay in the storage, also after 30 days**. | Whoever deletes something after a restore. Owners get a mail after 14 days. | `auloractl restore --undo`, or `--forget` once nobody needs it. |
| A restore brought back the tokens of AI clients that had been revoked. | It deletes them all, and names the bots and webhooks whose old tokens work again. | People who connected an AI client. | Connect it again. |
| Retention counted every backup. | It counts only whole ones, and keeps the last one of each day for itself. Of the others it keeps as many again until a whole one follows. An empty server removes nothing from the second store, and no server removes another one's backups. | Operators, who can have nearly twice as many backups as before. | Lower `BACKUP_RETENTION`. Remove the backups of a server that is gone by hand. |
| Postgres, MinIO and the Convex dashboard were open on the machine's ports. | Only the proxy is. | Scripts that connected to them. | Use `docker compose exec`, or publish a port in `compose.override.yaml`. |
| After a change of the root key, old data kept the old one for good. | It is sealed again in the background, uploaded files too. `auloractl key remove` takes the old key out of the settings once nothing needs it. **Backups from before still do.** | Operators who change the key. Uploaded files take more space for a while. | Read [Changing the root key](../../rust/deploy/README.md#changing-the-root-key). |
| The bundled Vault kept its keys in memory and lost them on a restart. | It keeps them on disk and has to be unsealed after a restart. | Operators who used `--profile ekm`. | `auloractl vault unseal`. |
| The push relay had a profile of its own and a port on the machine. | `auloractl push-relay on` starts it, and only the server reaches it. `import --old-env` takes it along if its keys are in the old `.env`. It is still the program of 1.9.1, and serves only Apple and Google. | Operators whose relay ran next to the server. | Put a key that was in a file into `APNS_KEY_P8` or `FCM_SERVICE_ACCOUNT_JSON`. |
| The bundled relay needed 49160–49200/udp open and `TURN_EXTERNAL_IP` behind NAT. | It needs only 3478, and 5349/tcp for TLS. | Operators with a relay. | Close the range in the firewall and remove the setting. |
| Installing meant cloning the repository, and updates built images on the machine if none were published. | `auloractl` needs only Docker and signed releases. | Operators with local changes to the source. | Build the images and use `--local-images`. |

## Import

[The guide](import.md) has the procedure. Everyone signs in once more after the move. The report names
each person for whom one of the first four rows applies. Any other change of someone's access or
sign-in stops the move.

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Signing in with a provider never asked for the second factor. | It does. | People with a confirmed second factor and a linked provider. | Tell them to have their authenticator or a backup code ready. |
| A second factor could be switched off on the account and still be stored as confirmed. Then nobody asked for it. | It counts, and is asked for. | Accounts where switching it off was cut short. | `aulora recover-factor <email>`, or an owner does it. |
| An account could ask for a second factor that was missing or never confirmed. A backup code sometimes got past that. | Nobody gets in before the factor is recovered. | Accounts where enrolling was cut short. | The same. |
| A damaged second factor failed each time someone entered a code. | The account needs a recovery. | Its owner, who couldn't get in with a code before either. | The same. |
| Mail went through an SMTP gateway, with encryption if the relay offered it. | Aulora talks to the relay itself and needs STARTTLS or TLS. | Operators whose relay has neither. | Send a test mail before traffic switches. |
| New accounts worked at once. | They work once an owner's test mail was accepted. | People who join right after the move. | The same test mail. |
| `AULORA_EMAIL_PROVIDER` could be overruled with "no mail" in the settings. | There is no such setting, and the environment counts. | Operators who had switched mail off there. | Take the relay out of the environment. |
| A profile picture or logo could be an SVG. | It is a PNG now, up to 512 pixels wide or high, and 1024 for the logo. Its words are set in DM Sans if they were text. One with letters outside the Latin alphabet, another picture in it or unusual parts stays an SVG, which can be saved but isn't shown. | People with such a picture. The report names each stored file and says what became of it. | Upload it again as PNG if it isn't shown or looks wrong. |
| A mail with an invite could still be waiting. | Nobody sends it, and the list says so. | People who were invited shortly before the move. | Make a new invite, or finish the queue before the move. |
| Several bans of one person could exist, and any of them counted. | One remains, the one that lasts longest. | Nobody. | Nothing. |

## Moving to the new app

1.9.2 won't be published, so nobody brings anything along but what the phones find by themselves.
[The handoff](client-handoff.md) has the details.

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| The apps could use a server at an address with a path, such as `https://example.com/team`, if a proxy was made for it. | A server has a host of its own, or a port. | People with such a workspace. The desktop names it and says to ask for the new address. | Give the server a host of its own before the move. |
| The apps could use `http://` in the local network and over Tailscale. | Only for a server on the same device. Everything else needs `https://`. | The same | [Set up a certificate](../../rust/deploy/README.md#tls-and-addresses). |
| Every version read its own store. | The desktop doesn't read that of an older app. | Whoever installs 2.0 over one. The first page says that unsent messages are still on the computer. | Tell people to send what they have written, and the address of the workspace. |

## Chat

### Can surprise someone

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| A deleted message was hidden from everyone, and its sealed text and reactions stayed in the database. | They are erased. Only a marker with the author and the time stays. | Operators who looked into the database for it. Backups that were made before still hold the sealed text until they expire. | Export what must be kept before it is deleted, and keep backups only as long as you need them. A message that was deleted in 1.x arrives without its text. |
| An archived channel still let people edit messages and pin them. | Editing and pinning are refused. Deleting and unpinning still work. | Authors and moderators there. | Restore the channel. |
| Someone in a timeout could still pin, and unpin. | A timeout leaves only reading. | Moderators in a timeout. | Another moderator ends it. |
| A limit on sending started again after each window, 30 messages in 10 seconds and 3 calls of `@everyone` in a minute. | The same numbers refill steadily: three messages each second, and one call each 20 seconds. | Bots that send in bursts. | `SEND_RATE_LIMIT` and `SEND_RATE_WINDOW_MS` still work. |

### Stricter

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Unread counts and read marks needed `ViewChannel` only. | They also need `ReadHistory`. | People who see a channel and can't read it. They had a badge for messages that they couldn't open. | Grant `ReadHistory`. |
| Whoever saw a channel could show that they were typing. | They have to be allowed to send messages there. | Nobody who can write. | Nothing. |
| A role's mention told everyone who saw the channel. | It tells those who can read it. | People without `ReadHistory`. | Grant `ReadHistory`. |
| A deleted message could still be pinned and get reactions. The line about a pin could be edited. | Neither works. | Scripts. | Nothing. |
| Any text counted as a reaction, and their number had no limit. | At most 64 bytes without spaces, and 50 different ones on a message. Imported ones stay. | Scripts. | Nothing. |
| A message could mention any number of people one by one. | At most 500 of each kind. A role still reaches everyone who holds it. | Scripts. | Use a role. |

### Counts

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| A thread counted replies that had been deleted, and showed their authors. | It doesn't. | People see lower numbers after the import. | Nothing. |
| A thread stayed marked after the reply that mentioned someone was deleted. | The mark goes with the reply. | Mentioned people. | Nothing. |
| Unread counts looked at a limited number of messages and could be too low or guess. Mentions stopped at 200. | They are exact up to 100, which shows as 99+. | Nobody. | Nothing. |
| Threads from before 1.x kept a list of who takes part were missing from Threads. | They are there after the import, as read. | People who replied in old threads. | Nothing. |
| The line about a pin made a channel unread in the list and not in the badge. | It is quiet in both. | Nobody misses anything. | Nothing. |

New: people can unfollow a thread, or follow one that they haven't replied in.
Also new: every emoji of Unicode with a search, skin tones and the last used ones. 1.x offered 32.

### The same as 1.x

- A message can have 4,000 characters, counted in UTF-16 units, and ten attachments.
- A reply that goes to the channel too gets there once the server has it, and not if it is refused. New: its files
  go with it. 1.x left them out.
- There is no slow mode, no forwarding and no retention for messages. Drafts stay on the device.
- An edit notifies nobody. A moderator's edit or deletion of someone else's message is logged.
- Threads are one level deep. `@everyone` doesn't work in threads and conversations.
- An account that is deleted takes its reactions and marks with it. What it wrote stays.

## Attachments

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| An upload was one request. An interruption meant starting again. | It is sent in parts of 4 MiB, and goes on where it stopped. | Bots and scripts that upload files. The importer changes nothing for stored ones. | Move them to the new addresses. |
| The type was what the uploader said. | Pictures, sound and video count as that only if their bytes agree. Otherwise the file is offered to save. | People who send a file with the wrong ending. It still downloads. | Nothing. |
| An unfinished or unused upload could stay in the storage. | It is deleted after a day. | Nobody, unless a script uploads today and posts days later. | Attach the file on the same day. |
| On phones, a film or a sound played in its message, and went on while someone read further. | It plays in its message, on the screen of the file, and a film in full screen. It begins before all of it is there. It goes on while someone reads further in the same conversation, and pauses during a call and behind another app. Only one plays at a time. | People who listened while they read in another conversation. | Nothing. |
| A download address worked for five minutes, whatever happened to the session. | It also ends when the person signs out or loses access, also in the middle of a file. | People who sign out during a download. | Nothing. |
| Any number of downloads ran at once. | Six for each person, and 32 in all. The others wait up to 30 seconds, and then hear `unavailable` with a pause. A connection that takes nothing for 30 seconds ends. | Scripts that load many files at once. The apps come back by themselves. | Load a few at a time, and try again after the pause. |
| Any number of uploads ran at once. | Six parts for each person, and 24 in all, with the same waiting as for downloads. | Scripts that upload many files at once. The apps come back by themselves. | Send a few at a time, and the same part again after the pause. |
| The files of a deleted message could still be downloaded by whoever had their ID. | Only the uploader still can, for a day. Then they are deleted. | Scripts that kept IDs. | Send the file again. |
| Profile pictures and the logo were stored as they were. | They are sealed like every other file. | Nobody. | Nothing. |
| A logo could be any file that said it was a picture. | It is a PNG, JPEG, GIF, WebP or AVIF by its bytes, up to 4 MB as before. | Owners with an SVG as the logo, when they upload it again. | Export it as PNG. |
| Files over the limit were refused after the upload. | They are refused before it. | Nobody. | Nothing. |
| Somebody could begin 30 uploads a minute. | 300 at once and then 10 a second, so that a whole folder doesn't take an hour. Values of the owner's own stay. If only one of the two variables is set, the other is still that of 1.x. | People who add folders, and scripts that upload. | Set `UPLOAD_RATE_LIMIT` and `UPLOAD_RATE_WINDOW_MS` for other numbers. |
| A picture without a preview answered with the original when the preview was asked for. | There is no address for a preview then. | Bots that always ask for the preview. | Use the original if `thumbnailUrl` is missing. |

## Files with a history

1.x had none, so nothing here takes anything away. These may surprise:

- A server's owner can't open a private file, and neither can an administrator.
- Linking a file in a channel to Google Drive needs `ManageWorkspace`.
- When the people who may use a linked file change, sync stops until the person whose Google account it
  uses agrees. That also counts for somebody who comes into a private channel, or gets more rights there.
  A channel that is open to the whole workspace is agreed to as such, also for people who join later.
- Somebody who has left the workspace can stay on a file's list. They have nothing from it, and the
  others can still be added and removed.
- One person has at most 4 of the 16 downloads and 2 of the 4 changes that the server does at once. A
  download that takes nothing for 30 seconds ends, and an app goes on with it by itself.
- A deleted file can be brought back for 30 days, by whoever may manage it.
- Office files, PDFs, pictures and text can be edited on the server. When two people edit the same
  version, both changes are kept if they are in different places. Otherwise the second person is told
  and decides. They can always keep their version beside the other.
- Before others can read a picture, the app offers to remove the place and camera data. PDFs and Office
  files aren't looked at, so the names, places and photos inside them stay as they are.
- An animated GIF is only shown, because an edit would lose its animation.
- Formulas are worked out as Excel does. The app says where LibreOffice shows something else, and
  where a result can't be told.
- **Numbers in a workbook are shown as they have to be typed,** by the region of the device: `1.234,50` in
  Germany and `1,234.50` in the United States. Everywhere else the app writes numbers and days in one way for
  everybody. Both are on purpose: with one way for workbooks too, a cell would show a number that means
  another one when somebody types it.
- Each file is read by a process of its own. Together these use at most half of the server's memory, and
  never more than 2 GiB, with the pages of PDFs that the server draws. On a small server large files wait
  for each other. `DOCUMENT_MEMORY_MB` sets another limit.
- If a restored backup is damaged, the versions it lost stay in the history and say so. The rest works.

## People and notifications

### Can break something that works today

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| A UnifiedPush address could use HTTP or lead into the local network. The last 1.x release already asks for a list. | It must be a public https address, or its host is in `UNIFIEDPUSH_ALLOWED_HOSTS`. | People with a push server at home or without a certificate | Set the list for the server |
| The relay sent wakes for UnifiedPush, and only with `UNIFIEDPUSH_ENABLED=1`. | The server sends them itself and needs no relay. It is on unless `UNIFIEDPUSH_ENABLED` turns it off. | Operators whose firewall lets only the relay out | Let the server reach the push servers of its people |
| Wakes for phones carried the IDs of the channel and the message. | They carry a random ID, and `-` instead of the channel. | Operators of a relay of their own, if it reads these fields | Nothing for the bundled relay |

### Who is woken

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| An open app held back every push, also in a hidden tab. | Only a device that someone is using does. | People who left a tab open. Their phone is woken now. | Nothing |
| Invisible people were woken while they used the app. | They aren't, like everyone else. | People who are invisible | Nothing |
| A `#channel` mention also woke people who couldn't read the message. | They have to be able to read it when it is delivered. | Members of a mentioned channel without access to the other one | Nothing |
| Every reply in a thread woke everyone who had joined the channel. | **You hear of a reply if you follow its thread, or if you are named in it.** You follow a thread once you begin it, write in it or are named in it. To follow another one, open it and choose **Follow**. To hear of every reply in a channel, set that channel to **All messages** in its notification settings. If you unfollow a thread, you hear of it only when a reply names you or your role, and then you follow it again. Muted channels stay quiet. | People who read threads along without writing in them. After an import, a channel with settings of its own from 1.x, such as one that was hidden, usually counts as set to all messages, so nothing gets quieter there. | Tell people about it, because their phones get quieter |
| At the level "mentions", an ordinary message in a conversation woke nobody. | **It does, with one person and in a group.** The choice is called **What is meant for you**: mentions, conversations and calls. A conversation can still be muted or set to **Nothing**. | People who chose "mentions". They hear more than before | Nothing |
| Whoever wrote the first message of a thread had it in their list of threads only if they replied or were named, too. | It is in their list from the next reply on. | People who begin threads | Nothing |
| Someone who was named in a public channel that they hadn't joined wasn't woken. | They are, if they can read it. | People who are mentioned there | Nothing |
| `@everyone` asked for `ViewChannel`. | It asks for `ReadHistory`, like all messages. | People who see a channel and can't read it | Nothing |
| A push to a browser about a call waited for up to four weeks. | It ends with the ringing, after 60 seconds. | People whose browser was closed | Nothing |
| Nobody was woken about a call that they had missed. | They are, unless they declined it. | People who are called | Nothing |
| Do Not Disturb silenced only `@everyone` and `@here`. | The same, and people can choose more. | Nobody, until they choose | Nothing |
| A failed push was tried again even if it may have arrived. | It is tried again only if it surely didn't. | Nobody is woken twice. In rare cases a wake is lost. | Nothing |
| A browser's push address that never answered was asked for every message. | After three times in a row it gets nothing for 15 minutes. | People whose push service has trouble. They may miss notices for as long. | Nothing |
| Pushes for ordinary messages weren't tried again, and dead addresses stayed. | They are tried for up to a day, and dead ones are removed. | People with a bad connection to their push service | Nothing |

### For you

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Only mentions and threads were in a list, and each device knew for itself what it had announced. | Missed calls, meetings, cards, reviews, lost connections and notices about files are in it, too. What was seen is the same on every device. | Everyone | Nothing |
| | Several missed calls of one person in one conversation are one entry with their number. | People who are called | Nothing |
| | Reviews on GitHub are new only if someone was asked for that review. The rest of their queue is in the list, and is never new. | People who connected GitHub | Nothing |
| | Someone at the door of a meeting stays new until a host lets them in or refuses. Nobody can mark that as seen. | Hosts of meetings | Nothing |
| The list ended with the threads that the app had loaded. | Older ones can be loaded. Without a connection the last list is there and says how old it is, also after a restart. | Everyone | Nothing |
| There was no list of missed calls or of cards. | It has the newest 200 entries for up to 90 days. After an import it is empty and fills with what happens from then on. Mentions and threads come from their own marks, so what was unread before the move still is. | Everyone, on the first day | Nothing |

### Preferences

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Muting a channel forgot its level. | The mute is separate, so the level comes back. After an import, the level from before an old mute is unknown and follows the workspace. | People who mute | Nothing |
| A channel with any setting copied the level of the workspace and kept it. | It follows the workspace until it has a level of its own. Imported levels stay. | People who change the workspace's level later | Nothing |
| A mute for the workspace didn't silence channels with a setting. | It silences everything. | People who mute the workspace | Nothing |

### People and devices

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Clients reported every 30 seconds, and a silent one was idle after one minute and offline after two and a half. | The connection counts. Offline comes 20 seconds after the last one closed, and up to two minutes after a crash. | Bots and scripts that sent heartbeats. They connect to the socket now. | Nothing |
| The last tab to report decided between online and idle. | Someone is online while anyone uses one of their devices. | People with several devices | Nothing |
| A custom status stayed until it was removed, without a limit. | It can have an end, and at most 140 characters. | People who write a longer one. Imported ones stay, and so do chosen statuses. | Nothing |
| The search looked only at the first 500 members. | It looks at all of them. | Larger workspaces | Nothing |
| Someone in a timeout could change their bio, avatar and status text. | They can't. The choice between online, idle, Do Not Disturb and invisible still works. | People in a timeout | Nothing |
| The apps couldn't change the account's name. | They can. It needs `ChangeOwnNickname`, like the nickname. | People who want another name | Nothing |
| If someone changed the same private note on two devices, the last one won, and the other words were gone. | The second device sees both and chooses. | People who write notes on several devices | Nothing |
| A private note had no limit on the server. | New ones have at most 10,000 characters. Imported ones stay. | Nobody. The apps stopped at 1,000. | Nothing |
| One person had one device for each push address. | Each session has one. Signing out, or someone else signing in on that device, ends its wakes. | People who share a browser | Nothing |

Message alignment (D03) is still kept in the browser and needs nothing from the server. The desktop app doesn't have it yet.

## Board

Nobody loses a board, card or comment that they could read.

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| A running timer stopped only when the addon was turned off, when its card or board was archived, or when its owner was removed from a private board. After a kick or a lost role it ran on. | It stops as soon as its owner couldn't start it any more, also during a timeout. The time until then counts. | People with a running timer who lose a role or get a timeout. They start it again afterwards. After the import, a timer of someone who lost that right before has stopped with the time until the freeze. | Nothing. |
| Moving a card, archiving it or commenting on it made an open editor refuse to save. | Only a change of the card's own fields does. | Editors, who see fewer conflicts. | Nothing. |
| A card couldn't be moved inside a column that was over its limit. | It can. The limit counts only cards that come in. | People who sort a full column. | Nothing. |
| A removed attachment, or an upload that no card ever showed, stayed stored until its board was deleted. | It is deleted when no card shows it. | People who kept a download address. | Nothing. |
| Nobody was told about assignments or comments. | The person who is assigned or mentioned is told, and so are the author and the people of a card when someone comments. Only if they can see the board. Devices that aren't in use are woken too: at once for what is meant for that person, and at most once an hour for comments on one card. Do Not Disturb silences those comments. | Members of boards. | Nothing. |
| The audit log held names of boards and titles of cards in readable form. | It holds IDs. Imported entries stay as they are. | Readers of the audit log. | Nothing. |
| Saving a board failed if anyone on its list had left the workspace. | Only newly added people are checked. | Managers of private boards. | Nothing. |
| Search looked only at the open board, in the client. | It can also search every board that one sees. | Nobody loses anything. | Nothing. |

## Notes

Nobody loses a note or a revision that they could read.

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Search looked at the newest 300 notes and didn't say so. | It goes on to older notes page by page, and says when there are more. | People with over 300 notes find more. | Nothing. |
| When two people renamed or moved the same folder, or changed the same tag, the later one won without a word. | The later one is told, and sees what the other one did first. | People who arrange folders and tags together. | Nothing. |
| Saving a note without a change added a revision. | It doesn't. | Readers of a history. | Nothing. |
| The history came with the text of all its revisions. | It is a list, and each revision is read by its number. | Scripts that read it. | Nothing. |

A search still finds whole words and the start of words only, and all bodies stay sealed.

## Limits

Board and note limits are those of 1.x. They count characters where 1.x counted UTF-16 units, so a text
with emoji can be longer. A request that saves a note may have 1 MB, so that 100,000 characters fit in
every script. The same goes for one that saves the files of a bot. All others keep the limit of 256 KB.

**For each account**, with all its devices and programs. 1.x had none of these. They are far above normal use;
[`usage.rs`](../../rust/backend/src/usage.rs) says how the numbers came about.

| What | Limit | What happens then |
| --- | --- | --- |
| Changes of any kind | 1,000 at once, and 30 more each second | The app waits a moment and tries again by itself |
| Requests at the database at the same time | 6 | The others wait their turn |
| Open connections, one for each device and tab | 64 | The next one is refused until another closes |
| Channels, boards and other things that all its devices follow together | 5,000 | The next one is followed later |
| Wrong passwords for one account | 10 from one network and 2 more each minute. 200 from everywhere, and 20 more each minute | People wait. **A stranger can't lock somebody out**, unless they have many networks |

A limit for one network means one IPv4 address. With IPv6 it means a /64, which is what one place gets. All of
a /56 together may do twice as much, and all of a /48 four times as much. So somebody who has a whole /48 from their
provider can use up at most 40 of the 200 tries for one account, and four times what one place may do of everything else.
The same goes for large requests from people who haven't signed in: 4 at once from one place, 8 from a /56, and 12 from
a /48, of 16 in all.

## Bots and webhooks

### Can break something that works today

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| `bot.call` in the SDKs reached every Convex function. | The bridge for 1.x has the eight functions behind the SDKs' own methods. Everything else is refused by name. | Bots that use `bot.call`, or speak to Convex without an SDK. | Search the bots' code for `call(` before the move. [The bots guide](../../rust/backend/src/bots/README.md#programs-with-the-old-sdks) says what replaces it. |
| Bots called the address of Convex. | They call `/bots/v1` at the workspace's address. | Everyone who runs a bot elsewhere. | Set `AULORA_CONVEX_URL` and `AULORA_SITE_URL`. The token stays the same. |
| The server ran every bot that was switched on. | It runs none until the operator sets `AULORA_HOSTED_BOTS` and a person deploys a revision. | Everyone with a hosted bot. **It stands still after the move,** with its code, settings and token. 2.0 comes without a runner, and whether it will get one isn't decided. | The import's report names each of them. Run their programs elsewhere with the same token, or wait for the decision. |
| A saved file ran within seconds. | Saving makes a revision. It runs after someone deploys it. | People who edit bots. | Nothing. |
| An AI client could switch bots on and restart them, so what it wrote ran at once. | It writes drafts, and a person deploys them. It can still switch a bot off. | People who work on bots through MCP. | Deploy the revision that the client names. |

### Stricter

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| After a token was changed or revoked, the bot could go on for up to an hour. | Its sessions end at once. | Nobody with a working program. The SDKs get a new session by themselves. | Nothing. |
| Whoever managed bots could give any of them a new token or new code, and read through it. | Only someone who can see, read and manage as much in every channel as the bot can do that, or let it do more. For its log they have to see and read as much. Owners are no exception. Revoking, switching off and deleting always work. | Managers of bots that get further in a channel than they do. | Limit the bot to channels where they get as far, or let someone do it who does. |
| After a bot got a new token, it went on in its conversations. | It leaves those that the person who changed it isn't in, and the conversation says so. The same goes for a new program. | People who write to bots. | Write to the bot again. That begins a new conversation. |
| Any channel ID could be put into a bot's list. | Only channels that one sees. Those already in the list can stay. | Managers of bots outside a private channel. | Someone in the channel adds it. |
| Every member could ask for the names of all webhooks. | They get those of channels that they see. | Nobody who only reads messages. A webhook that moved to a hidden channel has no name in its old one. | Nothing. |
| A bot's list of channels had their overrides and people. | It hasn't. | Bots that read them. | Nothing. |
| Logs showed what a program printed. | Values of its variables and Aulora's tokens are blacked out. | People who print secrets to look at them. | Nothing. |
| A bot could have the rights to invite guests into calls and let them in. | It can't. The move takes them away. | Bots that did that. No method of the SDKs did. | Let a person do it. |
| Whoever was put out of a call could come back through a bot that they ran. | The bot goes out of that call too, until a moderator lets them in again. | People who run a bot that joins calls. | Nothing. |
| A bot's log stayed, whoever ran it. | It is emptied when somebody makes its token or deploys its code who did neither before. | People who take over a bot. | Copy the log before that, if it is still needed. |

### More forgiving

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Messages of a deleted bot lost its name. | They keep it. | Everyone. | Nothing. |
| A bot that was away for more than an hour didn't learn that it had missed events. | The new address says so. The bridge can't. | New programs. | Nothing. |
| The list of webhooks needed `ManageWebhooks` in the workspace. | It shows those of every channel where one holds the right. | Managers of single channels. | Nothing. |

### The same as 1.x

- API tokens, MCP tokens and webhook addresses go on working after the import.
- The helpers of the SDKs. There is one for Rust too, [`aulora-bot`](../../rust/crates/bot/README.md).
- A bot starts switched off and without any right. It can't start a conversation.
- The payloads, limits and answers of webhooks, and that they name nobody.
- The limits of files, variables and logs, and the runner's protocol.
- Someone who manages bots can switch on, restart or delete one that holds more than they do.

## Administration

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Backups could fail for months, and only the backup list said so. | Owners get a mail when one fails or none was made for two days, and again each week. | Owners | Repair the backups. With `BACKUP_ENABLED=false` nobody gets mail. |
| The push relay's switch, address and server ID in the panel did nothing. Only the environment counted. | They work. The address and the token are saved together. | Owners who use the panel. **The import leaves the old values behind:** they did nothing, and now they could stop push that works. | Set `PUSH_RELAY_URL` and `PUSH_RELAY_TOKEN` as before, or enter them in the app. |
| An `http` address was accepted for the push relay. | An owner can enter only `https`. The deployment can still set `http`. | Owners with a relay on a private network | `PUSH_RELAY_URL` in the deployment |
| A switch in the panel turned off nightly backups. Before the last release of 1.x it turned off only the note about them. | It turns them off, and it moves along if the old server followed it. A deployment with `BACKUP_ENABLED=false` makes none, whatever the switch says. | Owners who used it | `BACKUP_ENABLED=false` |
| `AULORA_ICE_SERVERS` could be set. | It is gone. `TURN_URLS` adds relays. | Operators with their own STUN server | `TURN_URLS`, or `LIVEKIT_STUN_SERVERS` |
| Calls asked STUN servers of Google and others for addresses. | Nobody outside is asked. The server has to know its address, `NODE_IP`. | Operators behind a router or the NAT of a cloud: the installer asks for the public address. | `NODE_IP`, or a server of your choice in `LIVEKIT_STUN_SERVERS` |
| `TURN_URLS` took any text. | Every entry must start with `turn:` or `turns:`. | Owners who mistyped one | Nothing |
| Changing a variable needed an owner's session. | It also needs a password or code from the last ten minutes. | Owners | Nothing |
| The channel count included conversations. | It doesn't. | Owners, who see a smaller number | Nothing |
| Every number was exact. | Above 5,000 rows it can be half an hour old. | Owners of large workspaces | Nothing |

## Licensing

The key, the requests, the signed answers, who counts and what an expired license means are as in 1.x.

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Anyone who could read the database could read the key. | It is sealed. | Nobody | Nothing |
| Changing or removing the key needed an owner's session. | It also needs a password or code from the last ten minutes. | Owners | Nothing |
| Saving the same key again made it invalid until the next answer. | It keeps its state. | Nobody | Nothing |
| The panel said nothing about a failed validation until the old one had expired. | It says at once what went wrong. | Owners | Nothing |
| An answer that a license had expired could show as a connection problem. | It shows as expired. | Owners of an expired license | Renew it |
| The last report of a month could be sent before the month's last message was stored. | It waits five minutes. | Nobody | Nothing |
| Months that were refused every time could keep newer ones from being reported. | Each month has its turn. | Nobody so far | Nothing |
| With more than 24 licenses over time, the newest ones weren't reported. | Finished licenses no longer take a place. | Nobody so far | Nothing |
