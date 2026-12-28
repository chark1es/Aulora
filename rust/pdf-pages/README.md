# PDF pages, drawn by PDFium in a process of its own

A trial. It answers whether the desktop app can show PDFs like this. Nothing ships from here yet.
[`aulora-pdf`](../files/pdf/README.md) keeps reading and marking files on the server.

```rust
let mut pages = Pages::open(&setup, &bytes, None)?;    // one process for one file
pages.sizes();                                         // of every page, in points
let tile = pages.tile(0, 2.0, area)?;                  // blue, green, red, 255
let text = pages.text(0)?;                             // letters, and where each one is
```

| File | What is in it |
| --- | --- |
| [`pages.rs`](src/pages.rs) | The app's side: one open file, its limits, and what went wrong |
| [`process`](src/process/mod.rs) | Starting and ending the process on each system |
| [`worker.rs`](src/worker.rs), [`pdfium.rs`](src/pdfium.rs) | The process's side, and the 44 functions of PDFium that it calls |
| [`fields.rs`](src/pdfium/fields.rs) | What is written in fields, and where in the text of the page it belongs |
| [`fonts.rs`](src/pdfium/fonts.rs) | The two fonts for letters that PDFium lacks, and when it gets them |
| [`guard`](src/guard/mod.rs) | What the process gives up before it sees a file |
| [`trial.rs`](src/bin/trial.rs), [`synthetic.rs`](src/synthetic.rs) | The measurement, and the harmless and hostile files for it |

- **One process for each open file.** It is started without the app's variables, loads PDFium, closes
  itself, and only then gets the file. When it ends or is ended, the app says so and goes on.
- **Pipes, not shared memory.** A tile of 1,024 pixels is 4 MB. Shared memory would save a copy, and give a
  process that was taken over something that the app reads while it changes. The measured times include the pipe.
- **Nothing that comes back is believed.** Lengths, sizes and places are checked. PDFium's answer is a picture
  and text, and never anything to open or to run.
- **Text** has a place for every letter, in points from the top left corner of the page as it is shown. That is
  enough to select, to search and to tell screen readers. The order is the one in which the page draws.
- **No fonts of the system.** Fonts inside the file are used, and PDFium's own ones for Latin letters. A file that names
  another font without bringing it along would have holes, and two more fonts fill them. Both are opened before the
  sandbox closes, and read only if a page needs them:
  - `Setup::fallback` for Chinese, Japanese and Korean.
  - `Setup::letters` for single letters that a font lacks: Greek, Cyrillic and Hebrew ones. It is used only for these, so
    that Latin text looks as it does without it. Notes and fields in Helvetica may use it as a whole.
- **Arabic has no font.** PDFium takes the basic shape of each letter and joins none, which is wrong in Arabic. A hole that
  is announced is better.
- **Holes are announced.** If letters are missing all the same, `Text::missing` says so, and a viewer has to say
  it too. It isn't noticed if every missing letter stands alone in its own piece of text: PDFium then leaves them out.
- **Fields of forms** show what is stored in the file. PDFium draws them only through its functions for filling in
  forms, so those run too, with nothing to call: no scripts, no addresses, no clock. The build has no JavaScript and no XFA.
  Links do nothing.
- **What fields say is part of the page's text,** so it can be selected, searched and read aloud. It stands behind the
  words to its left, or else before those to its right, or else behind those above. A box to tick is ☑ or ☐, and
  a list gives what is chosen in it. Text typed on the page without a form counts too. Hidden fields and passwords are
  left out, and the words on buttons aren't given. PDFium says where a field is, but not where its letters are, so each one gets
  the same part of the field. It is the value stored in the file: a file can show something else, as it can with any text.
  `Text::missing` doesn't notice letters that are missing in a field.

## What keeps the process in

| | Linux | macOS | Windows |
| --- | --- | --- | --- |
| By | Landlock, seccomp, limits | The system's sandbox, allowing nothing | AppContainer without capabilities, in a job |
| Files of the person | No | No | No |
| Network | No | No | No |
| Starting programs | No | No | No |
| Memory | Limited by the system | The app looks every 20 ms and ends it | Limited by the system |
| Time | The app ends it | The app ends it | The app ends it |
| A forbidden call | Ends the process | Only fails | Only fails |

**What isn't prevented:**

- **All systems:** using the processor for as long as an answer may take. A wrong picture or text of the file
  itself. A flaw in the kernel, which the process still talks to.
- **Linux:** without seccomp filters nothing is opened: `Pages::open` says `Unguarded`, and the process never gets
  the file. Landlock comes on top where the kernel has it. It isn't enough alone: before Linux 7.2 it leaves some
  connections open, and before 6.7 all of them. So no PDF opens on a kernel built without `CONFIG_SECCOMP_FILTER`, on
  Linux before 3.17 (3.19 on ARM64), in a container whose runtime doesn't let a program set a filter, and on
  processors other than x86-64 and ARM64.
- **macOS:** a file can pass the memory limit for a moment. `sandbox_init` has been called deprecated by Apple
  for years. Chromium and others depend on it, and there is no other way for a helper that isn't an app.
- **Windows:** the process can read what every AppContainer can, such as Windows itself and Program Files. It
  can still make calls into the window system, because PDFium's library needs it to load. Another program that
  the app starts at the same moment could inherit the pipes, and the app would then wait for that one too.

## Where PDFium comes from

Version 162.0.8230.0, pinned in [`pdfium.sha256`](pdfium.sha256) for six systems. [`fetch.sh`](fetch.sh)
unpacks nothing with another checksum.

| | Ready-made, from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) | Built in our CI |
| --- | --- | --- |
| Trust | One maintainer and GitHub. Each archive has a signed statement of the commit and workflow that built it, and CI checks that | Google's source and us |
| Work | A checksum for each update | Chromium's tools, a large checkout and a build for each of six systems |
| Settings | Theirs: no JavaScript, no XFA. Everything else as PDFium has it | Ours, such as fewer image formats and stricter compiler checks |
| Updates | Within days of each Chromium version | When we find the time |
| Size | 3.8 to 4.2 MB for each system, with licences | Not measured |

**Recommendation: the ready-made builds.** Security fixes arrive with little work, and the sandbox is there for
the case that PDFium has a flaw or is one. Keep a copy of the pinned archives with our releases, so that nobody
can take them away. Build it ourselves if the project stops, its statements are missing, or we need a setting.

**Licences.** The archive's `LICENSE` and `licenses/` have to go along with the library, and three texts from here:
OpenJPEG's, of which the archive has only a part, and those of libc++ and libc++abi, which it leaves out. With each update,
fetch them again at the revisions in the archive's `revinfo.json`, and correct their checksums.

**Updates.** [`check.sh`](check.sh) warns once the pinned version is older than 60 days, and fails if the server's
image has another one. The workflow that builds the server's images runs it, and so has every release workflow to.
Who looks at security fixes, and how fast one has to reach servers, is in the
[architecture](../../docs/rust-redesign/architecture.md#m0d-pdf-saves-23-december-2026).

The app doesn't use the crate `pdfium-render`, which the architecture names: 44 functions are less than it brings
along, and the process has to decide what is loaded before it closes itself.

## What the trial has to show

The workflow [Rust PDF pages](../../.github/workflows/rust-pdf-pages.yml) measures each system and writes a table
into its summary. The runners are virtual and shared, so a missed time asks for a look on a real computer.

| What | Has to be |
| --- | --- |
| Start, open a small file and draw it | 95% within 300 ms |
| Draw a page 1,200 pixels high, and read its text | 95% within 50 ms each |
| Open 1,000 pages | 1 s |
| Memory of the process after all 1,000 | 300 MiB |
| Added to the download | 6 MB |
| Hostile and damaged files | None does more than end its own process |
| Reaching a file, the network or a program | Refused everywhere |

**We would drop it if:**

1. a file reaches anything outside of its process on any of the three systems, and it can't be closed;
2. the AppContainer or macOS's sandbox doesn't work in the packaged, signed app, or a store or virus scanner
   rejects it;
3. a page takes longer than 100 ms, or starting longer than half a second, on the reference computers;
4. common files look wrong without the system's fonts, and we can't bring along fonts that fix it;
5. nobody provides fixed builds within two weeks of a flaw that is being used.

Then the app shows no pages: it lists marks and text from our own engine, and offers to save the file.

## As a small server

The web, iOS and Android could get pages from the server and not bring PDFium along. The example
[`small_server`](examples/small_server.rs) measures that in the server's base image, with 2 processors, 4 GB and
no network. The numbers are from 28 December 2026, commit `15948541`. The middle of 20 tries, 1,600 pixels wide:

| Page | New process, file, picture and text | Next page of an open file | Memory of the process |
| --- | --- | --- | --- |
| Text of a report, 0.4 MB | 36 ms | 30 ms | 18 MiB |
| Scan, 1.1 MB | 75 ms | 40 ms | 40 MiB |
| 60 scans, 68 MB | 157 ms | 78 ms | 104 to 133 MiB |
| Map of 100,000 lines, 2.2 MB | 566 ms | 528 ms | 47 MiB |

| Format of the picture | Report | Scan | Map |
| --- | --- | --- | --- |
| PNG | 1,048 kB, 15 ms | 7,961 kB, 33 ms | 10,870 kB, 40 ms |
| JPEG, quality 85 | 564 kB, 81 ms | 1,072 kB, 95 ms | 2,266 kB, 111 ms |
| WebP without loss | 333 kB, 20 ms | 3,421 kB, 37 ms | 3,043 kB, 27 ms |

- **WebP for text, JPEG for scans and maps.** Lossless WebP is a third of the size of PNG, and as fast.
- **Two at once.** With two processes the server draws 30 pages of the report in a second, 13 scans or 2 maps. With
  four or eight it is the same number, and each only waits longer.
- The process is as closed there as on the runner itself, also in a container without any capability.

## Known limits

- **Bold and slanted letters from `Setup::letters` look regular.** If a file names Arial Bold without bringing it along,
  its Latin letters are bold, and its Greek, Cyrillic and Hebrew ones aren't. This goes for text of the page and for fields.
- **Old files with fonts of the kind Type 1** that name Greek, Cyrillic or Hebrew letters and don't bring the font along
  still have holes. PDFium looks for no other font there. `Text::missing` says so.
- **Arabic** without its font has holes, as said above.
- **In fields** the place of a single letter is only roughly right, and `Text::missing` doesn't notice letters that are
  missing there.

## Not tried yet

- The packaged app: signing PDFium's library on macOS, and the rights for the container on Windows in an
  installation for one person. The workflow sets those rights by hand.
- Printing, and files with a password, which the interface has but no test.

## In depth, once a week

[`rust-pdf-deep.yml`](../../.github/workflows/rust-pdf-deep.yml) runs weekly or by hand, and not on a push:

- **Real files** without fonts of the system. [`real.sh`](real.sh) fetches the 56 files of [`real.sha256`](real.sha256):
  tax forms and gazettes of the US government, old scans, Arabic, Chinese, Japanese, Korean and Russian, and fonts that
  are named and missing, filled-in forms, ticks, stamps and notes. All are public domain, CC BY-SA or from Mozilla's tests under Apache 2.0, and none is kept here.
  [`real_files`](examples/real_files.rs) puts each page beside Poppler's, which has fonts, and says where one of
  the two has something and the other nothing. The job fails if a listed file or page isn't compared. If a file has
  changed at its address, look at the new one and correct the list.
- **Damaged files,** for two hours. [`long_fuzz`](examples/long_fuzz.rs) unpacks streams, damages them and packs them
  again, and leaves pictures alone. What ends PDFium's process is kept with the run, for a report to its authors. The
  job fails if a file does more than that, or if the process doesn't start. It also fails if it did too little to count:
  fewer than 40 real files, fewer than 10 files a second, or hardly any that got as far as being drawn.

**Before a release** start it by hand, on the branch that is released. It then damages files for our own engine as well,
and the job `result` says first of all whether everything passed:

```sh
gh workflow run rust-pdf-deep.yml --ref <branch> -f seconds=7200
```

It takes the seconds, up to 18,000, and about ten minutes more. The runs go side by side.

## Checks

```sh
./fetch.sh linux-x64 pdfium
export AULORA_PDFIUM="$PWD/pdfium/lib/libpdfium.so"
cargo test --locked
cargo run --release --locked --bin trial -- "$AULORA_PDFIUM"
```

Without `AULORA_PDFIUM` most tests are skipped, except in CI, where they fail.
