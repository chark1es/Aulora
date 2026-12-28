# Pictures for people without one

`aulora-client-avatars` draws the picture of everybody who hasn't uploaded one, and of a workspace without a logo.
Every app draws it by itself from a text that never changes. Nothing is stored or loaded.

| Of | Text |
| --- | --- |
| A person or a bot | `person(<the account's ID>)`, never the name |
| A workspace | Its `iconSeed` as it is |

`svg(text)` returns an SVG file with 100 by 100 units and no background. People get a circle, and workspaces a square
whose corners are rounded by 30 % of its width, both on the colour `surface-3`.

`drawing(text)` returns the same picture as shapes, for an app that can't draw SVG: circles and paths with their colour,
the body first and then the eyes.

The rules and numbers are those of [Blobatar](https://blobatar.dev) 2.7.0, which 1.x uses, so everybody keeps their
picture. Its licence is in [`LICENSE-blobatar.txt`](LICENSE-blobatar.txt). Its movements and expressions aren't here.

A web page has the browser's tables of letters. It turns off the feature `unicode`, and brings a text with other letters
than ASCII into the form NFC and small letters by itself.

## Tests

[`tests/pictures.tsv`](tests/pictures.tsv) has what Blobatar draws for some texts of every shape.
[`tests/pictures.rs`](tests/pictures.rs) compares them, and 5,000 more by their sum.
