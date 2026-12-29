# Updates of the desktop app

Decides when to look for a newer version, loads it, checks who signed it, and puts it in the place of the app. It has no
views. [`update.rs`](../../apps/desktop/src/update.rs) in the app shows it.

| Module | What it does |
| --- | --- |
| [`updates`](src/updates.rs) | `Updates` decides, from what happened. No thread, clock, file or network, so all of it runs in tests |
| [`worker`](src/worker.rs) | `Worker` carries out each `Order` in a thread of its own, and says what came of it |
| [`feed`](src/feed.rs) | Reads the list of the newest release. Only the same major version is offered, and a preview only to somebody who has one |
| [`sign`](src/sign.rs) | Checks a package with the update key of 1.x. The signature has to name the version, and the file that this app needs |
| [`way`](src/way.rs) | How this app came here: AppImage, `.deb`, Mac or the Windows installer. Any other copy doesn't update itself |
| [`install`](src/install.rs) | Exchanges the app in one step. If anything fails, the old one stays. An administrator uses only a copy with the digest of what was checked |
| [`links`](src/links.rs) | Tells Linux that `aulora://` links open this AppImage |

## What happens when

1. It asks at the start and about every six hours, as 1.x does. After a computer was offline, it asks again after 15
   minutes.
2. It loads a newer version by itself, unless the computer saves data or battery. Then somebody has to ask for it.
3. The app says once that it is ready, when somebody comes back to its window. The screen **Updates** always shows it.
4. **Nothing is replaced before somebody agrees.** The app first asks about unfinished changes, as before it quits. During
   a call there is no restart.
5. The package is checked once more, exchanged, and the app starts again.

If a server wants a newer app than this one, the screen says which server and which version, and it looks for one at once.

## Try it

The example `exchange` does all of that with real packages and a feed on the same computer. It needs the feature `trial`,
which no package has: only that takes a feed without TLS.
[`try_exchange.py`](../../apps/desktop/packaging/try_exchange.py) runs it, also with packages that have to be refused, with
an end at each step, and on a full disk. **An app that starts has to be there every time.**
