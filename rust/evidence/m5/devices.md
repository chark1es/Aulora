# Many devices at once

[Rust devices](../../../.github/workflows/rust-devices.yml) runs [one test](../../backend/tests/devices.rs) by hand. Each
device follows 180 channels, as a desktop does in a large workspace. The server, Postgres 17 and all devices share one
machine of GitHub with four processors, and the server has 32 connections to the database, as in production. The data is
synthetic, and there are no messages in the channels.

## A change that concerns everybody

Switching calls off can change what anybody may do. So every socket checks all that it follows, and each quiet one also
looks every 30 seconds. Until 28 December 2026 each stream was checked in a transaction of its own. Since `84e415797` a
socket checks all of them in one.

[Run 52355847340](https://github.com/chark1es/Aulora/actions/runs/52355847340) on 28 December 2026 measured both:
`0a54f22cc` before, and `ccfa7a000`.

| | Before: 50 | 200 | 1,000 | Now: 50 | 200 | 1,000 | Good enough |
| --- | --- | --- | --- | --- | --- | --- | --- |
| A device is held up, half (ms) | 1,752 | 8,354 | failed | 201 | 205 | 313 | |
| 95% (ms) | 1,760 | 8,377 | failed | 202 | 205 | 558 | 3,000 |
| all (ms) | 1,763 | 8,378 | failed | 202 | 206 | 580 | 8,000 |
| Transactions for the change | 6,957 | 40,237 | failed | 850 | 534 | 699 | |
| Somebody else is answered meanwhile, half (ms) | 9 | 44 | failed | 2 | 5 | 1 | |
| 95% (ms) | 12 | 52 | failed | 2 | 5 | 1 | 500 |
| all (ms) | 13 | 56 | failed | 2 | 5 | 374 | 2,000 |
| Transactions at rest, each second | 352 | 1,302 | failed | 3 | 10 | 47 | 1,000 |
| All streams are open after (ms) | 4,763 | 20,099 | failed | 7,941 | 34,169 | 171,573 | had none |

The goals were written down before anything was measured, and all are met with 1,000 devices. The first 200 ms of each
delay belong to the test, which waits that long before it asks. With 1,000 devices the state before failed, because a
device heard nothing for 20 seconds.

**The last row doesn't compare the two states.** Each ran on a machine of its own, in another region. The one that
measured "now" also took a third longer to compile (6:42 minutes instead of 4:59). Both states open a stream in the same
way. Now the workflow measures only one state, unless somebody names another commit. Then both run on one machine, one
after the other.

## Opening everything

That last row had no goal, and it is what happens after every update or restart of the server: all devices connect again
and open what they follow. Each stream took a transaction of its own with about ten questions to the database. The
clients ask in the order of the names, so `activity:`, the counts in the list of channels, came before `chat:`, which is
what somebody looks at.

Now a socket takes all questions that have arrived, answers those about the screen first, and reads up to 100 counts in
one transaction.

**Good enough**, written down on 28 December 2026 before it was measured:

| Devices | All streams are open | Somebody else is answered meanwhile, 95% |
| --- | --- | --- |
| 200 | 10 seconds | 500 ms |
| 1,000 | 50 seconds | 500 ms |

It hasn't been measured yet.
