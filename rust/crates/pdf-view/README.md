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
| [`pages`](src/pages.rs) | The sizes, the pictures and the text of the pages. It asks for a new address when the old one has ended, once, and loads only what is near. The places of a million letters stay, and beyond that only the words and the lines of pages far away |
| [`select`](src/select.rs) | Which letter is at a place, which lines a selection covers, and where words are |
| [`view`](src/view.rs) | One long column that fits into the window, with sizes from half to four times that |

**Keys:** the arrows, Page Up, Page Down, Space, Home and End move. Left and right go to the page before and after.
`+`, `-` and `0` change the size. Mod+C copies what is selected, and Mod+A selects the page. Shift with left and right
makes a selection longer or shorter by a word.

**A selection is whole or nothing.** Somebody can jump from the first page to the last and go on there with Shift. The
pages in between are read first then, and nothing can be copied or marked before all of them are here. The bar says which
one is missing, or that one can't be read. `selection` gives nothing until then, and `has_selection` says whether it would.
Of the pages in between it keeps only the words and one area for each line, however many there are. Only on its first and
its last page does it need the place of each letter.

**A page whose text didn't come** says so, and "Try again" asks for it once more. That also happens by itself when the
connection is back. If the server gave only a part of a page's text, the bar says that before somebody copies it.

**Searching** reads the text of every page from the server, three at a time, and says how far it is. Each page is looked
through once for the same words, beside the window's own thread. It ends when the words go, or after 10,000 places. Enter
goes to the
next place and Shift+Enter to the last one, and so do two buttons beside the field. The place is selected then, so
everything that needs a selection works without a mouse.

**Drawing over a page:** `set_over` gets a `Leaf` for each page in view and returns an element, which is exactly as large
as the page. `selection` has one area for each line. All places are in points from the page's upper left corner, and
`Leaf::scale` turns them into points of the window. `Leaf::width` and `height` are
those of the window already.

**Screen readers** get each page in view as one element, with its number and what it says. "Next page" brings the next.

**Not here:** marks. Whoever shows the file draws them over the page.
