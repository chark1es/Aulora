# Films and sounds for AVFoundation

`aulora-player-apple` hands a file to AVFoundation whose parts can still be on their way. The desktop's player on macOS
and the iPhone's app use it. On other systems it is empty.

`asset(Source::Parts(reader), kind)` gives an `AVURLAsset` with an address that nobody knows, so the system asks our
`Feeder` for every piece. One thread answers all questions of a player, waits for the parts that they need, and drops a
question as soon as the player takes it back: see `Feed` in [`aulora-media-kind`](../media-kind/README.md). It gets a
question only after the `Feeder` has told the system that it takes it, so no answer comes before that. The reader comes
from `Coming::open` in [`aulora-media-kind`](../media-kind/README.md).

- Keep the `Feeder` as long as the player. The system only holds it weakly.
- Drop the reader's `Leash` before the player, so that nobody waits any more.
- `AVAssetReferenceRestrictionForbidAll` is always set: a film can't make the system fetch something from elsewhere.
