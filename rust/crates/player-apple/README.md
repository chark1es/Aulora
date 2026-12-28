# Films and sounds for AVFoundation

`aulora-player-apple` hands a file to AVFoundation whose parts can still be on their way. The desktop's player on macOS
and the iPhone's app use it. On other systems it is empty.

`asset(Source::Parts(reader), kind)` gives an `AVURLAsset` with an address that nobody knows, so the system asks our
`Feeder` for every piece. Each question is answered in a thread of its own, which waits for the parts that it needs. The
reader comes from `Coming::open` in [`aulora-media-kind`](../media-kind/README.md).

- Keep the `Feeder` as long as the player. The system only holds it weakly.
- Drop the reader's `Leash` before the player, so that nobody waits any more.
- `AVAssetReferenceRestrictionForbidAll` is always set: a film can't make the system fetch something from elsewhere.
