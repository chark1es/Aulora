# Emojis for clients

What every client needs to offer emojis: the list, search, `:codes:`, what someone used last, and a picker
without any drawing. No dependencies, no network, no views and no clock.

The list is that of Unicode 18.0: 1,923 emojis in nine groups, 3,963 with their skin tones. Names and
search words are in English, from CLDR 49.1. It takes about 31 kB compressed.

| Module | What it does |
| --- | --- |
| [`picker`](src/picker.rs) | Rows and sections to draw, keyboard, search, skin tones, and what a screen reader is told |
| [`support`](src/support.rs) | Finds out what a device can draw. The rest is left out |
| [`recent`](src/recent.rs) | The last 24 emojis and the skin tone of one account. It doesn't touch the list |
| [`shortcode`](src/shortcode.rs) | `:smile:` in the composer |
| [`search`](src/search.rs) | The search by itself |
| [`spoken`, `find`](src/data.rs) | The name of an emoji on a reaction |

## The picker

```rust,ignore
let mut recent = Recent::from_text(store.setting(recent::SETTING)?.as_deref());
let mut picker = Picker::new(&recent, support, columns);

picker.set_query("rocket");             // for each letter in the search field
picker.press(Key::Down);                // Move::To(place): scroll there. Move::Leave: to the search field
let cell = picker.selected();           // Enter, or a tap after `select(position)`

recent.used(&cell.text, &cell.spoken()); // then send `cell.text` as it is
store.save_setting(recent::SETTING, &recent.to_text())?;
```

- **Draw** `rows()` in a virtual list: a `Heading`, or `Cells` with positions in `cells()`. Draw
  `cell.text`, and nothing that you put together yourself: the skin tone is in it.
- **Buttons for the groups** come from `sections()` with the row to scroll to, and `Group::sample` is
  their picture. `section_of(first visible row)` is the one to mark.
- **A width that changes** calls `set_columns`. The same emoji stays selected.
- **Skin tones.** `set_tone` changes all of them. Store the choice in `recent.tone`. A long press, or
  Shift+F10, offers `choices(cell)`: each tone, and for two people two of them.
- **Open** a new `Picker` each time. The recent ones don't move while it is open.
- **From right to left,** swap `Left` and `Right`.

## For a screen reader

Make it a grid: `place().lines` rows and `columns()` columns. A cell is a button with `cell.spoken()`, for
example "thumbs up, medium skin tone". `place()` counts from zero, and ARIA from one. Say `announcement()`
politely after each change of the search, a moment after the last letter. A reaction is said with
`spoken(emoji)`, its number and whether it is one's own.

## What a device can draw

`Support::probe` asks about some thirty emojis, one of each kind and release. Say yes only if there is a
picture **and it is as wide as `😀`**: an unknown sequence falls apart into several. Do it once for each
start of the app and keep the result in memory. Without an answer use `Support::default()`, which leaves
out nothing.

Never leave out a reaction that others have chosen. Show it as the device can.

## Before the list is loaded

`recent.quick(6)` gives a few emojis for the menu of a message, each with its name. It doesn't touch the list,
because `recent.used` keeps the name too. For a tap on the reaction of someone else, that name can be empty:
an earlier one stays then. On the web, only the picker and `spoken` belong into the part that is
loaded later: everything else stays out of the first screen.

## In the composer

1. `shortcode::token(text, caret)` finds an unfinished `:smi`. Offer `suggest(&token.query, …)`, and put
   the choice into the text with `complete`.
2. After each `:` that someone types, call `closed`. It returns the text with the emoji if the code exists.

Ask `aulora_client_chat::text::prose` first. Nothing in code or a link is an emoji. The caret is a position
in bytes. `text` there converts it from UTF-16.

## Where the data comes from

```sh
python3 crates/client-emoji/data/generate.py <folder for the downloads>
```

writes [`src/emoji.txt`](src/emoji.txt) from the pinned files of Unicode, CLDR and
[gemoji](https://github.com/github/gemoji), whose codes GitHub and others use. It stops if the rules for
skin tones miss a single emoji of the official list. For a new release, change the addresses and digests in
the script. gemoji knows nothing after 15.0, so newer emojis have their name as the code.

A client that contains the list has to show the notices of [Unicode](licenses/UNICODE.txt) and
[gemoji](licenses/GEMOJI.txt).

## What is different from 1.x

1.x offered 32 emojis without a search, names, skin tones or recent ones. All of them are here.
