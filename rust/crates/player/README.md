# Sound and video on the desktop

`aulora-player` plays a file with what the system has. Aulora ships no decoder.

| System | Player | Without it |
| --- | --- | --- |
| macOS | AVFoundation | It is always there |
| Windows | Media Foundation's Media Engine | The N editions don't have it. The app starts, and says so at the file |
| Linux | GStreamer, loaded while the app runs | The app starts, and says so at the file. The `.deb` recommends the packages, and the AppImage uses those of the system |

**Owner:** the desktop worker. Chat, Drive and other features use the same three parts:

1. `LocalCopy::begin(place)` makes an empty file in a folder that only this person can open. `add` the parts as
   they arrive.
2. `look_at(path)` reads the finished copy and returns its `Kind`, or why no player gets it.
   `finish(kind.ending)` gives it the right ending.
3. `View::new(host, focus, id, name, copy, kind, cx)` is an entity that draws the film and its controls. Drop it when
   the tab closes or access ends: then it is silent, and the copy is gone.

`clear(place)` takes away every copy that no app needs any more, such as after a crash. An app holds a lock in each
folder, and the system ends it with the app. Where nobody can tell, a copy goes after 24 hours. Call it at the start and
a moment after somebody has signed out. `keep_lent(servers, cx)` is for that moment too: it lets go of what another
program shows, except from accounts that are still here.

`pause_all(cx)` is for a call that begins. Only one `View` plays at a time, without any help.

## Files come from strangers

[`aulora-media-kind`](../media-kind/README.md) decides which files a player gets. The phones use the same rule.

- The name and the type that somebody sent are never used. The bytes decide, and the player only gets formats from a
  short list. Playlists, streaming manifests and Windows Media files aren't on it.
- An MP4 or QuickTime file that keeps a part of itself elsewhere is refused before a player sees it, on every system.
- On top of that AVFoundation gets `AVAssetReferenceRestrictionForbidAll`, and Media Foundation starts with
  `MFSTARTUP_NOSOCKET`. GStreamer gets the address of a file on this computer, and nothing answers it when a file
  asks to be sent elsewhere.
- "Open with another app" uses an ending from the same list, so the file opens as sound or video and never starts.

## Tests

With the feature `fixtures`, call `fixtures::played()` first: from then on no system player is used in that thread, and
the test sees each order and says what the player answers. `fixtures::samples` makes small files.

What only real computers can show: whether each system plays each format, and how smooth a film is.
