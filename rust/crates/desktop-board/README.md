# The Board of the desktop app

`aulora-desktop-board` draws [`aulora-boards`](../boards/README.md) with [`aulora-ui-gpui`](../ui-gpui/README.md),
over the account that [`aulora-feature`](../feature/README.md) gives. The app registers
[`BoardFeature`](src/lib.rs) once. Files of a card go through [`aulora-local-files`](../local-files/README.md),
which takes out where a photo, a film or a voice was recorded.

**Owner:** the boards worker.

| Route | Page |
| --- | --- |
| `board` | [Every board](src/home.rs), a new one, and the search over all of them |
| `board/board/<id>` | [One board](src/board.rs). `?at=<card>` shows a card on it |
| `board/card/<id>` | [One card](src/card.rs). Its ID is enough: the board follows |
| `board/settings/<id>` | [The settings of a board](src/settings.rs) |

- [`Model`](src/model.rs) is one for each account, shared by all of its tabs. The feature keeps it after the last
  tab closes, because a move or a file can still be on its way.
- [`Page`](src/page.rs) is around every page: who is signed in, the title of the tab, why something didn't work,
  and words that can't be saved any more.
- A column is a [`ListState`](../ui-gpui/src/rows.rs) that begins at its top. Only the cards in view are drawn, and
  a change puts in only the rows that are different.

## Keys on a board

Tab leads to one card. The arrow keys, Home and End go to others, Enter opens one. Space picks a card up: then the
same keys move it, and Space puts it down. Tab from a card leads to its menu, which can do everything that dragging
does.

## Tests

[The tests here](src/tests.rs) use the model alone, with an account whose server is the test. Those of whole
screens are in [`apps/desktop`](../../apps/desktop/src/board_tests.rs).
