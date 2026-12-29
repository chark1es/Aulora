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
- Open a file only once `Coming::look_at` knows its kind. AVFoundation gives up if it waits about ten seconds for
  something that it needs to open one: the index of a film, and the end of a WAV, AIFF or CAF sound. `look_at` has those
  parts loaded first. FLAC, AAC, M4A and MP3 open with their beginning. Once a file is open, it waits for a late part as
  long as it takes, also after somebody went to another place.
- A sound of less than about 16 kB has to be here whole. AVFoundation gives up on it if the beginning is shorter than what
  it wants to read. The apps load parts of 4 MiB, so none of theirs is ever split.

If the test fails, it has every question of the system, what it got and when, and all errors behind the first one. An
error with the domain `dev.spwnd.aulora.player-file` is our own answer: 1 is no thread, and 2 is a rest that never comes.
