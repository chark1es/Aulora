# What is in a file of sound or video

`aulora-media-kind` looks at the bytes of a file and says whether a player of the system may get it. The desktop's
player and both phones use it. It depends on nothing, and plays nothing.

| Call | What it says |
| --- | --- |
| `kind(file)` | The format, whether there is a picture, how it is stored and how far it has to be turned. Or why no player gets the file |
| `Kind::words()` | What is in it, such as "H.265 video and AAC sound", for a sentence to the person |
| `Kind::upright()` | How wide and high the picture is once it stands upright |

## What to hold to

1. **The name and the type that somebody sent mean nothing.** Only the bytes count, and the file's ending comes from
   `Kind::ending`.
2. **Whatever isn't on the list never reaches a player:** no playlist, no streaming manifest, and no Windows Media file.
3. **`Refused::Elsewhere`** is a film that keeps a part of itself somewhere else. Playing it would tell that place who
   watches.
4. **A kind that is known here can still be one that this system can't play.** Only the player finds that out.

With the feature `fixtures`, `samples` makes small files for tests.
