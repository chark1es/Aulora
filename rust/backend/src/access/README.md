# Access control

Who may do what in the workspace. The rules are those of 1.x
(`packages/core/src/permissions.ts`), and [`policy.rs`](policy.rs) has them without a database.

## Use it from another feature

| Call | For |
| --- | --- |
| `require(db, user, permission, scope, now)` | A command. Call it before you lock rows of your own. The answer stays true until the commit. |
| `allowed(..)`, with the same arguments | A query or stream, which sees one moment and takes no lock. |
| `require_owner(db, user, now)` | What only owners may do. |
| `require_addon(db, addon)` | An optional feature, apart from anyone's roles. |
| `readers_of(db, channel, now)` | Everyone who can read a channel's messages, for fan-out. |
| `viewers_of(db, channel, now)` | Everyone who sees that a channel exists. |
| `readable_channels(db, user, now)` | Where someone can read messages. The scope of a search. |
| `visible_channels(db, user, now)` | Every channel and conversation that someone sees, with their rights there. |
| `members_among(db, users, now)` | Several people at once, with their rights in the workspace. Ask `member.may(..)` of each. |
| `effective(db, user, scope, now)` | Someone's rights and what decided each of them. It doesn't check who asks. |
| `audit(ctx, action, target, metadata)` | The log. Never put content, codes or keys in it. |
| `enter(db, user, scope, now)`, or `look` in a query | What needs no permission, only that they see the place. `participates` also refuses a timeout. |
| `join_to_hear(ctx, user, channel)` | Someone wants to hear everything of a channel, so they join it. |
| `browse(view)` | A list that every member may read. |
| `change(db)` | A command that changes policy. Call it first, then `allowed`. |
| `settings(db)` | The workspace's switches and limits. |

`require` returns a `Member`. Ask `member.has(..)` for a second permission in the same place and
`member.may_grant(..)` before handing permissions out. `member.outranks(..)` says whether one member may
moderate another. The same rule holds for exceptions that name a person in a category or channel.

- What someone can't see is `not_found`. What they see and may not do is `denied`.
- A timeout refuses everything except reading. An archived channel refuses new content.
- People see a private channel or conversation because they are in it, with or without
  `ViewChannel`. Reading messages needs `ReadHistory`, so ask for that and not for `ViewChannel`.
- Use `Permissions::has`, not `contains`. Only `has` knows about administrators.

The names and topics of channels are sealed with `State::keys`, as in 1.x.

Identity calls `may_register`, `account_created`, `email_changed`, `claim_owner` and
`account_deleted`. It calls `refuse_banned` before an address or a provider's account becomes part of an
account, and `keep_out` before one goes away. Bots call `save_bot` and `remove_bot`. Attachments call `set_logo` after
checking the file. A command that calls `account_deleted`, `save_bot` or `remove_bot` takes access
away, so it must set `REVOKES`.

**Events.** `workspace` has a snapshot for each reader and the events `workspace`, `roles`,
`categories`, `access`, `channel` and `member`. `invite` belongs to the list of invites, and only whoever
may see that gets data with it. `user:<id>` is for one account and has `access`,
`direct`, `preference` and `own`. `access` says nothing of conversations, so whoever joins the workspace or
leaves a conversation gets `own` too: the snapshot of `user:<id>` once more. Lists that are longer than a
snapshot go on in `access.channels`, `access.directs` and `access.preferences`. Other features may add kinds
of their own to `user:<id>`. They are
passed on as stored, so send only IDs.

## Decisions

- **One lock for all policy.** `require` takes a shared advisory lock and `change` takes it alone.
  Row locks can't hold a ban or override that doesn't exist yet, and Postgres lets new row readers
  pass a waiting writer, so a busy channel could delay a ban. Policy changes wait for each other.
  While one waits for a slow command, new commands queue behind it for at most 250 ms at a time,
  and then pass. Never make a network call in a transaction that has called `require` or `change`.
- **Owners in private channels.** As in 1.x, nobody reads a private channel without being in it.
- **Nobody falls out of a channel that becomes private or public.** One that becomes private keeps whoever has joined
  it or sits in its call, and `access.staying` names them before. Only those who see the channel at that moment stay:
  somebody who was blocked after joining would come back in otherwise, because being in a private channel is enough.
  Following a thread isn't being in the channel. Whoever follows one loses sight of it, and finds it again if the channel
  is public later. In a public channel roles decide again, so a role that may not see it takes its people out.
- **Cleanup after an import.** `audit_days` starts as `None`, and then nothing is deleted. The import
  or an owner sets it.
- **The last owner.** Deleting an account and ending its membership share one transaction. The
  reservations and the repair job of 1.x aren't needed.
- **Invite codes** are made by the client, and people choose some of them. `invites.code_mac` is
  HMAC-SHA256 of the SHA-256 of the normalized code, so a copy of the database can neither show a
  code nor confirm a guess. It does show the hint, which is the last two to four characters.
  - The secret is in `invite_secret`, sealed under `access.invite-codes`. It is random and never
    rotates, because an invite can outlive a key version. Only its envelope changes with the root key.
    If that key is lost, every open invite is lost with it.
  - The receipt of a command keeps a digest that covers the code. Migration 0301 keys that one.
  - 1.x stored the plain SHA-256, so an import runs it through `CodeKey::mac`. Old copies of a 1.x
    database still confirm guesses. Revoke typed codes that were imported if that matters.
- **A ban outlives the account.** The row in `bans` stays when the account goes, and `ban_marks` has a digest
  of each way in that it had, under a key that comes from `invite_secret`. Lifting the ban removes them with the row.
  `may_register` says nothing about it, because it is asked before the address is proven, and the answer
  would tell strangers who is banned. If the secret can't be opened, nobody is let in by mistake.
- **The mail of an invite** is `waiting`, `sent` or `failed`, with a reason in words for people. The job
  in [`mail`](../mail/mod.rs) reports each change through `invite_mailed`. `sent` means that the relay
  took it. A relay that sends it back later can't tell the server. A revoked, used or deleted invite is no
  longer mailed.
- **What somebody made to come in from outside ends with their membership:** links and codes for invites, except
  those for an address, links for guests, tokens of bots and addresses of webhooks. A feature with something like
  that ends it in `Cleanup::left`. A link for guests also lets nobody in while whoever made it can't join there.
- **Kicked people keep their conversations.** They can't read them until they return. In 1.x they
  got the same conversation back without being in it.
- **Before anybody signs in,** `GET /v2/setup` says the workspace's name, its description and the text behind
  its icon, once somebody owns it, and `/v2/workspace/logo` has the logo. As in 1.x, and nothing else is public.

### Grants from the R16 plan

This is the proposal for question Q7, built as the default. The owner can still change it.

- Every bit and every imported mask stays as it is.
- `ManageEmoji`, `EmbedLinks`, `DeafenMembers` and `MoveMembers` are retired. Stored bits stay, and
  nobody can add them.
- `MuteMembers` and `MoveMembers` still end calls, through `Permissions::ends_calls`.
- **Nobody undoes what another manager has just done.** `block_users` names only who is kept out or let in. Whoever
  replaces a whole list, such as overrides, the rights of a role or the order of roles, sends what they saw in
  `before`, and gets a conflict if it is another one by now.
- Muting someone needs the new `ModerateAudio`, bit 50. Nobody has it until a role or an override
  grants it by name, not even owners and administrators. An owner can assign themselves a role with
  it. To give it to them automatically, remove it from `Permissions::EXPLICIT`.

### Differences from 1.x

[Changes from 1.x](../../../../docs/rust-redesign/changes-from-1x.md) lists every deliberate one.
Add a line there when you make another.
