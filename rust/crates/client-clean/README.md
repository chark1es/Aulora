# Photos, films and voices without their place

Cameras write into a file where it was taken, when and with what. This crate takes that out before a file leaves the
device. Every app calls it at the one place where a picked, pasted, shared or dropped file enters, before the size and
the checksum are taken. It has no dependencies.

Nothing is encoded again, so no picture gets worse and a film of 4 GB is quick. A cleaned file is a list of ranges of
the original, with a few new bytes between them. No second copy is needed.

## How to use it

With a file that can be read here and now:

```rust,ignore
match aulora_client_clean::plan(&mut file)? {
    Outcome::Other | Outcome::Clean(_) => {} // Send the file as it is.
    Outcome::Cleaned(plan) => {
        // Send this instead: plan.size() bytes, in parts of any length.
        let part = plan.read(&mut file, 0..plan.size().min(8 << 20))?;
    }
    Outcome::Uncleanable(_kind, _why) => {} // Ask, with WARNING, SEND and REMOVE.
}
```

Where reading takes a while, as in a browser, `Cleaner` asks for one range after the other, of at most `MAX_READ` bytes:

```rust,ignore
let mut cleaner = Cleaner::new(size);
let outcome = loop {
    match cleaner.step() {
        Step::Read(range) => cleaner.give(read(range).await), // Give nothing if it can't be read.
        Step::Done(outcome) => break outcome,
    }
};
```

`Plan::pieces` then names what to send: `Keep` a range of the original, `New` bytes, or as many `Zeros`. `Plan::part`
does so for one part of an upload.

The same file always has the same plan. An upload that goes on after a restart can make it again, if `RULES` is still
the same number. Raise `RULES` with every change after which any file could have another outcome.

## When the original could be kept

A message always takes the cleaned file. Drive keeps originals, so there the app asks before others can read one, but
only if it says something. `Plan::tells` says whether that is a place, or the time, the device and names. What can't be
read for sure counts as both. `question` makes one question for all files that somebody picked, with its two answers for
adding or for sharing. Whoever shares an original also shares its older versions, so the question says that, and that a
copy is a second file. Files that can't be cleaned aren't in it. Ask about each with `Doing::warning`.

## When a file can't be cleaned

It is never cleaned by half, and the crate looks at its own result: a file that would no longer be what it was, such as
a film that lost its pictures, counts as one that can't be cleaned.

The file stands above the message field and isn't uploaded yet, with the question in `WARNING` and the two answers
`SEND` and `REMOVE`. Nothing is chosen beforehand. The message waits for the answer only if somebody sends it, and then
the question gets the focus. The answer counts for this one file. Nobody is asked about a file that is no picture or
film. Music or a voice that can't be read for sure is `Other`, and goes as it is.

1.x draws a picture again to get rid of its place. If that fails, it sends the picture as it is and says nothing. It
never cleans a film.

## What goes and what stays

The content decides what a file is, never its name.

| Kind | What stays |
| --- | --- |
| JPEG | What the picture is drawn from, the size of a pixel, the orientation, the colour profile and the HDR gain map |
| PNG | The chunks that are drawn, also those of an animation, and the orientation |
| WebP | The same, with each frame of an animation |
| GIF | The frames, how long each is shown, how often they repeat, and the colour profile |
| HEIC, AVIF | The pictures and their properties, with orientation and gain map |
| MP4, MOV, M4V, 3GP | Pictures, sound and subtitles, all where they were in the file |
| WebM, Matroska | The same |
| M4A, and voices in a container for films | The sound. Of music also title, artist, album, cover and so on |
| MP3, WAV, FLAC, Ogg | Everything, except a place in a field with a name such as `LOCATION` or `GPSLatitude` |

Except for the last row these are lists of what is kept. Whatever isn't on them goes, also what nobody knows yet:
Exif, XMP, IPTC, comments, dates, names, small pictures, tracks with the movements of a camera, and everything behind
the end of the picture. In a film and in HEIC nothing may move, because tables say where the pictures are. There it
becomes zeros. The orientation is written into new notes that say nothing else. Of a gain map only the numbers are
taken over, one by one.

## What it doesn't do

- **Not cleaned, so people are asked:** TIFF and what cameras store without developing it (DNG, CR2, NEF …), JPEG XL,
  JPEG 2000, Photoshop, AVI, WMV and AVCHD, and a film with a camera's data in many small parts.
- **Not looked at:** documents, sound in other files such as AMR or AIFF, and the cover of a piece of music.
- A recorder can name a voice after the street. That name goes from the file, but the file can still be called so.
- **Not changed:** what can be seen or heard, subtitles and chapters, the time code, and what is written inside of the
  compressed pictures.
- A photo with a film behind it, or inside of it, becomes a photo.
- The gain map of a HEIC from an iPhone stays. The headroom in Apple's own notes goes, so the photo can look a little
  less bright.
- A damaged picture can be cleaned if all that is left of it is known. A damaged film can't, except for a WebM that was
  cut off.

The drawing engine in [`rust/files/plain`](../../files/plain/README.md) reads the orientation too. It is another
workspace, and encodes what it saves, so the two share no code.

## Tests

The tests make every file themselves, each with one known text in all places where programs put something private. They
check that nothing of it is left, that the pictures are still where they were, and that a cleaned file has nothing left
to clean. Then they cut each file off at every length, and change it at random. The fuzz target goes on from there:

```sh
../../files/fuzz.sh ../crates/client-clean 60
```
