# People and presence

Names, bios and avatars, the member directory, private notes, and who is there. Membership, roles and
nicknames belong to [access](../access/README.md). The wire types are in
[`people.rs`](../../../crates/api/src/people.rs).

## For clients

- Subscribe to `people` first, then ask for the people on screen with `PeopleById` or `GetPresence`. Ask
  again after every new snapshot of the stream. When two answers disagree, the higher `version` is newer.
- `Sections` gives the headings of the member list with their counts, and `Directory` pages one of them.
- A nickname goes before the account's name. Without an uploaded picture, draw the avatar of the ID.
- Send `Activity { active: false }` when nobody has touched the device for five minutes or its window is
  hidden, and `active: true` when they are back. There is no heartbeat.
- `user:<id>` has the events `status` (ask `GetStatus`) and `note` with the ID of the person.

## For other features

| Call | For |
| --- | --- |
| `set_avatar(ctx, file)` | Files, after checking that the caller owns the file and that it is an image under 4 MB. |
| `is_avatar(db, file)` | Files. Every member may download such a file, and one that no profile shows can go. |
| `set_bot_name(ctx, bot, name)` | Bots. They have no account, so their name is kept here. |
| `standings(db, users, now)` | Whether people are at a device, present, or don't want to be disturbed. |

When files replaces a picture, it reads the old ID before `set_avatar` and deletes that file if
`is_avatar` is false afterwards. `RemoveAvatar` only drops the reference, so files also needs a sweep
for pictures without a profile.

## Presence

- A connection is one row, written when it opens, when it closes and when someone comes to the device or
  leaves it. **No sign of life is written for a person.** Each server process renews one row of its own
  every 20 seconds, for all of its connections together.
- Someone is online while any device is active, idle while devices are only connected, and offline 20
  seconds after the last one closed. A device that reconnects within that time never left.
- After a crash, another process finds the row that isn't renewed. Those people are offline within 90 to
  120 seconds. A process that was only paused notices that its row is gone and writes its connections again.
- Whoever chose something else than `Automatic` keeps it without a device, as in 1.x.
- Invisible is the same as offline for everybody else: same status, no event, the same version, and
  `last_online_at` stays at the moment when they became invisible.
- Only members see presence, and only that of members. Losing the membership closes the stream.
- Events of `people` are kept for one hour. Whoever was away for longer starts with a new snapshot.

## Importing from 1.x

[`import.rs`](import.rs) does this.

| 1.x | 2.0 |
| --- | --- |
| `members.bioCiphertext`, `avatarStorageId` | `profiles`. The envelope moves as it is. |
| `userNotes` | `member_notes`, with its ID, time and envelope |
| `presence` | `presence`, for whoever chose a status (`manual`) or has a status text. `offline` becomes `invisible`. The envelope moves as it is. Automatic statuses and heartbeats start again when people connect. |
