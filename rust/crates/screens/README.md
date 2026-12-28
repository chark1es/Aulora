# What the phones show

`aulora-screens` decides what the Android and the iPhone app show, and what a tap means. It has no JNI, no
UIKit, no network and no files, so all of it runs in host tests. The desktop has its own screens.

| Module | What it does |
| --- | --- |
| [`Client`](src/lib.rs) | Runs `aulora-account`, goes where that leads, and describes the lists |
| [`enter`](src/enter.rs) | The steps of adding a workspace, and what their buttons mean |
| [`view`](src/view.rs) | What a screen is made of: a form with fields and buttons, or a list with rows |
| [`panes`](src/panes.rs) | What is open in every workspace |

An app tells the client what happened, carries out what it returns, and draws what is open:

| | Android | iPhone |
| --- | --- | --- |
| Drawing | `view()`, the screen on top | `open()`, all of them. A swipe back shows the one below while it lasts |
| Going back | `back()` closes the top one. If it returns false, the app is left | UIKit does it by itself, and `settle()` says how many screens are left |

`place()` says where someone is, by addresses and IDs, and `resume()` takes that at the next start.

`view()` is always the one on top in `open()`. Every test checks that each time it looks.

Texts say “this phone”. An app passes in only what it says about a certificate whose issuer the phone doesn't
know, because that names the system's settings.
