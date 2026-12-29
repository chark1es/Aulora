# What a player of the system gets to read

`aulora-media-kind` decides which files of sound and video a player may get, by their bytes, and has the copies that such
a player reads, also while their parts are still coming. The desktop's player and both phones use it. It depends on
nothing, plays nothing and draws nothing.

| Call | What it does |
| --- | --- |
| `look_at(file)` | The format, whether there is a picture, how it is stored and how far it has to be turned. Or why no player gets the file |
| `Kind::words()` | What is in it, such as "H.265 video and AAC sound", for a sentence to the person |
| `Kind::upright()` | How wide and high the picture is once it stands upright |
| `LocalCopy` | A file in a folder that only this person can open. It goes with the last who plays it |
| `clear(place)` | Takes away what a crash has left of those |
| `Coming` | A copy whose parts come in any order. `next()` says which one should come: the one that a player waits for, or else the one after the last |
| `Coming::nameless(place, size, part)` | The same in a file without a name, for the phones. Nothing is left of it after a crash |
| `Coming::open()` | A `Reader` for one player, and a `Leash` |
| `Feed` | For a player that asks for several pieces at once and takes questions back, such as AVFoundation. One thread has all of them |

## What to hold to

1. **The name and the type that somebody sent mean nothing.** Only the bytes count, and the file's ending comes from
   `Kind::ending`.
2. **Whatever isn't on the list never reaches a player:** no playlist, no streaming manifest, and no Windows Media file.
3. **`Refused::Elsewhere`** is a film that keeps a part of itself somewhere else. Playing it would tell that place who
   watches.
4. **What isn't found is never guessed.** The list of the tracks says whether there is a picture, wherever it stands in
   the file. If it isn't here yet, its part comes next. A film without such a list isn't one.
5. **A kind that is known here can still be one that this system can't play.** Only the player finds that out.
6. **`Reader::fill` waits for a part that isn't here.** So it is never for the interface's thread. Drop the `Leash`
   before the player: whoever still waits is let go, and a player can't end before that.

With the feature `fixtures`, `samples` makes small files for tests, and `while_it_comes` hands their parts out one after
the other.
