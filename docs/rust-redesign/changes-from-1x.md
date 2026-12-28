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
| Mail went through the SMTP gateway container. | The server speaks SMTP itself. | Operators | Remove `SMTP_GATEWAY_URL` and `SMTP_GATEWAY_TOKEN`. Set `SMTP_HOST` and the other `SMTP_` variables |
| One database login did everything. | The tables belong to a second role. | Operators | Set `AULORA_MIGRATION_DATABASE_URL` |
| `X-Real-IP` was believed. | Only listed proxies are, through `X-Forwarded-For`. | Operators behind a proxy | Set `AULORA_TRUSTED_PROXIES` |
| Sensitive changes needed a session. | They need a password or code from the last ten minutes. | Everyone, now and then | Nothing |
| `SETUP_TOKEN` could be short. | It needs 16 characters. | Automated installs | Use a longer one |

## Attachments

| 1.x | 2.0 | Who notices | What an operator can do |
| --- | --- | --- | --- |
| An upload was one request. An interruption meant starting again. | It is sent in parts of 4 MiB, and goes on where it stopped. | Bots and scripts that upload files. The importer changes nothing for stored ones. | Move them to the new addresses. |
| The type was what the uploader said. | Pictures, sound and video count as that only if their bytes agree. Otherwise the file is offered to save. | People who send a file with the wrong ending. It still downloads. | Nothing. |
| An unfinished or unused upload could stay in the storage. | It is deleted after a day. | Nobody, unless a script uploads today and posts days later. | Attach the file on the same day. |
| A download address worked for five minutes, whatever happened to the session. | It also ends when the person signs out or loses access, also in the middle of a file. | People who sign out during a download. | Nothing. |
| Profile pictures and the logo were stored as they were. | They are sealed like every other file. | Nobody. | Nothing. |
| A logo could be any file that said it was a picture. | It is a PNG, JPEG, GIF, WebP or AVIF by its bytes, up to 4 MB as before. | Owners with an SVG as the logo, when they upload it again. | Export it as PNG. |
| Files over the limit were refused after the upload. | They are refused before it. | Nobody. | Nothing. |
| A picture without a preview answered with the original when the preview was asked for. | There is no address for a preview then. | Bots that always ask for the preview. | Use the original if `thumbnailUrl` is missing. |

## Files with a history

1.x had none, so nothing here takes anything away. These may surprise:

- A server's owner can't open a private file, and neither can an administrator.
- Linking a file in a channel to Google Drive needs `ManageWorkspace`.
- When the people who may use a linked file change, sync stops until somebody approves them.
- A deleted file can be brought back for 30 days, by whoever may manage it.
- Office files, PDFs, pictures and text can be edited on the server. When two people edit the same
  version, both changes are kept if they are in different places. Otherwise the second person is told
  and decides. They can always keep their version beside the other.
- An animated GIF is only shown, because an edit would lose its animation.
- Formulas are worked out as Excel does. The app says where LibreOffice shows something else, and
  where a result can't be told.
- Each file is read by a process of its own. Together these use at most half of the server's memory, and
  never more than 2 GiB. On a small server large files wait for each other. `DOCUMENT_MEMORY_MB` sets
  another limit.
- If a restored backup is damaged, the versions it lost stay in the history and say so. The rest works.
