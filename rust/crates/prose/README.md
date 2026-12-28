# Markdown on the desktop

`aulora-prose` draws what [`aulora-client-chat`](../client-chat/README.md) reads: [`Line`](src/line.rs) the words of
one paragraph, also those of a message, and [`Prose`](src/lib.rs) a whole document, such as a note or the
description of a card.

**Owner:** the documents worker.

```rust,ignore
let prose = Prose::new(host.control_id("card.text"), "Description", cx);
// While it is drawn. The text is read again only if it is another one.
prose.set(&text);
prose.show(&host, Some(on_tick), cx)
```

- Only what is in view is drawn, so a long document scrolls as fast as a short one. It fills the room that it gets.
- It is one stop for Tab, and scrolls with the arrows, Page Up, Page Down, Home and End. Each box to tick is another.
- Screen readers get headings with their level, lists, boxes and paragraphs.
- Links open with the mouse. `links` has them all, for buttons that the keyboard reaches.
