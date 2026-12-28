# Changes from 1.x

Every deliberate difference in what the 2.0 server allows, refuses or remembers. M2 stops on any
difference in permissions that isn't listed here. Each package adds its own section.

## Access

### Can break something that works today

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| An archived channel still took messages, reactions, files and calls. Only webhooks were refused. | It takes nothing new. Reading, moderation and settings still work. | **Bots** that post to an archived channel get `denied`. Webhooks see no change. People see that the channel is closed. | Before the import, find bots that post to archived channels. Restore the channel or point the bot elsewhere. |
| `ManageChannels` was enough to grant any permission through a category override, or through the overrides of a new channel. | The rule for existing channels applies everywhere: only permissions that you hold, and only for roles below yours. | Managers who used categories this way. **Existing overrides keep their full effect**, also those that grant more than their author holds. They are checked only when someone changes them. | Review category overrides for `Administrator` and management rights. Anyone who may edit an entry can remove it. Only someone who holds the permission can put it back. |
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
| Any signed-in owner session could promote or demote owners. | The session must have been confirmed in the last ten minutes. | Owners, who are asked for their password or second factor. | Nothing. |
| Moving a channel needed `ManageChannels` in the channel only. | It is also needed in the target category, or in the workspace when moving out of all categories. | Managers of single categories. | Grant `ManageChannels` in both. |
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

## Installing and running a server

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| Setup finished without mail. | It finishes once a relay has accepted a test mail. | Operators without a relay. | Set up any SMTP relay, or Resend. |
| An update kept the server running, and only the web page could go back. | The server is away while it is backed up and updated. If the new version doesn't start, the old one and its data come back. | Everyone, for a few minutes. | Update at a quiet time. |
| Backups ran only with the `backups` profile, and a request from the app did nothing but leave a note. | They run by default, and the runner answers requests. | Operators, who need disk space for them. | `BACKUP_ENABLED=false`, or fewer with `BACKUP_RETENTION`. |
| A restored server went on sending mail, notifications and webhooks. | It sends nothing until `aulora go-live`, and everyone signs in again. The same goes for a server whose public address changed. | Operators who restore or move a server. | Run `auloractl go-live` after checking it. |
| Postgres, MinIO and the Convex dashboard were open on the machine's ports. | Only the proxy is. | Scripts that connected to them. | Use `docker compose exec`, or publish a port in `compose.override.yaml`. |
| The bundled Vault kept its keys in memory and lost them on a restart. | It keeps them on disk and has to be unsealed after a restart. | Operators who used `--profile ekm`. | `auloractl vault unseal`. |
| Installing meant cloning the repository, and updates built images on the machine if none were published. | `auloractl` needs only Docker and signed releases. | Operators with local changes to the source. | Build the images and use `--local-images`. |
