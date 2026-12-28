# UIKit from Rust

`aulora-ui-uikit` is what the iPhone app's screens stand on: how Rust and UIKit own each other's objects,
the stacks of screens, text, and what the app remembers of where someone was. It has no network and no
account. What the screens show comes from [`aulora-screens`](../screens/README.md). The plan for the app is
[ios-client.md](../../../docs/rust-redesign/ios-client.md).

| Module | What it does | Runs in host tests |
| --- | --- | --- |
| [`input`](src/input.rs) | What a text field tells the keyboard and the password manager | |
| [`rows`](src/rows.rs) | What changed between two versions of a list, so that a table keeps the rest | Yes |
| [`saved`](src/saved.rs) | One small file that survives the app, replaced whole | Yes |
| [`turn`](src/turn.rs) | Wakes the main thread from another one | |
| [`callback`](src/callback.rs) | Buttons, menu entries and other blocks that keep nothing alive | |
| [`deck`](src/deck.rs) | The stacks of screens on the phone, one for each workspace | |
| [`speech`](src/speech.rs) | What VoiceOver says when something changes | |
| [`theme`](src/theme.rs) | Colors that follow light and dark, and text that follows its size setting | |

## Who owns what

UIKit counts references, and two objects that hold each other never go. The compiler doesn't see that. So
these rules hold for every screen, and the device test that opens the app 100 times looks for what breaks them.

1. **UIKit owns screens.** A stack holds its controllers, a controller its view, a view its subviews. Rust
   keeps a `Retained` only down that line: a controller may hold its own views. No view and no block ever
   holds a controller.
2. **A block names the screen that it is for weakly.** Use `callback::weakly`. If the screen has gone, the
   block does nothing. That also takes care of an answer that comes too late.
3. **Delegates and data sources are weak in UIKit,** so somebody has to hold them. A controller is its own
   delegate. If another object has to be one, the controller holds it in its ivars, for as long as the view.
4. **Calls that go up to the app are plain functions.** They look up the app, and hold nothing.
5. **Never borrow across a call to UIKit.** It can call back before it returns, and a second borrow of a
   `RefCell` ends the app. Clone the `Retained` out, let go of the borrow, then call.
6. **UIKit belongs to the main thread.** Every class here is `MainThreadOnly`, so the compiler refuses to take
   one along. Other threads send plain data and wake the main thread with `turn::wake`.
7. **A panic in a callback ends the app.** It can't pass through Objective-C. What a server or a person can
   cause is never an `unwrap`.

## Rules for every view

- **Keyboard type, secret text and the like only through `input`.** `UITextField` passes those messages on
  instead of having the methods, and `objc2` ends the app over that.
- **Leading and trailing, never left and right.** Text has its natural alignment. In Arabic and Hebrew the
  whole screen then turns around, and so does the swipe that goes back.
- **Text has a text style, never a fixed size,** and wraps. A single line needs a reason, and then the whole
  text in reach.
- **A row or a button is at least 44 points high and wide,** also where its icon is smaller.
- **Every control has a name, a role and a state** for VoiceOver. What changes by itself is announced once.

[A test](tests/rules.rs) looks for the first two in the source of this crate and of the app.
