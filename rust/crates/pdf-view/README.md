# Pages of a PDF on the desktop

`aulora-pdf-view` shows a PDF from a message, a card or Drive. The server draws the pages, so this computer never opens
a file that somebody sent. What the requests are, [`aulora-client-files`](../client-files/README.md) knows for all apps.

**Owner:** the desktop worker.

```rust,ignore
let of = PageSource::File { file, revision };
let pdf = cx.new(|cx| PdfView::new(host, access, of, "body", name, cx));
```

It draws its own buttons for the pages, the size and the text of a page. What belongs to the place, such as its name,
Save and Close, stands around it. Drop it when access to the place ends: it hears by itself only of a sign-out.

| Part | What it does |
| --- | --- |
| [`pages`](src/pages.rs) | The sizes, the pictures and the text of the pages. It asks for a new address when the old one has ended, once, and loads only what is near |
| [`view`](src/view.rs) | One long column that fits into the window, with sizes from half to four times that |

**Keys:** the arrows, Page Up, Page Down, Space, Home and End move. Left and right go to the page before and after.
`+`, `-` and `0` change the size.

**Screen readers** get each page in view as one element, with its number and what it says. "Next page" brings the next.

**Not here:** finding words, selecting a part of the text, and marks. The text of a page can be copied as a whole.
