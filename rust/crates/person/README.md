# Finding the person in a picture

What a blurred or replaced background needs (V13): a picture of 256 by 144 pixels goes in, and a mask comes
out that says for each pixel how sure it is that a person is there. The crate knows no camera, no browser and
no window, and has no dependencies, so every client can use it.

```rust,ignore
let finder = Finder::default();                // once: it reads the weights, 213 kB
let mut mask = vec![0; SIZE];
finder.find(&rgb, &mut mask);                  // three bytes for each pixel, row by row

if pace.is_due() { /* find */ }                // for each picture of the camera
pace.took(milliseconds);                       // with the drawing
if pace.is_too_slow() { /* the camera goes off, with a word on why */ }
```

- **It is the model of 1.x,** Google's Selfie Segmenter for wide pictures, without MediaPipe's runtime. There are
  33 million multiplications in a picture. [`net.rs`](src/net.rs) has its steps, and [`layers.rs`](src/layers.rs)
  what they do.
- **The masks are those of MediaPipe.** [`original.rs`](tests/original.rs) compares four pictures: each pixel may
  be one step of 255 off, and one in a thousand may be so.
- **SIMD** comes from the compiler, because all sums are over arrays of eight. On 64-bit Intel, AMD and ARM it is
  always there. A Wasm file needs `-C target-feature=+simd128`, and a program of its own with `opt-level = 3`:
  a program that is built to be small stays without SIMD, also if only this package has another level.
- **The time for a picture,** on GitHub's Linux machine on 28 December 2026, over 60 pictures. The engine's trial
  measures it again in each run:

  | | With SIMD | Without |
  | --- | --- | --- |
  | Chromium | 5.1 ms, at most 5.9 | 14.1 ms, at most 15.1 |
  | Firefox | 5.4 ms, at most 7.0 | 14.5 ms, at most 16.0 |

- **A slow computer** gets a mask for every other picture, by the limits of 1.x. If even that is too much,
  [`Pace`](src/pace.rs) says so, and then the camera has to go off. Never show the room instead.
- **Blend each mask into the last one,** or the edge of a person flickers. 1.x takes 60 % of the new one.

## Its data

`src/weights.bin` is written by [`convert.py`](data/convert.py) from the file that 1.x ships, and
`tests/pictures` by [`record.py`](data/record.py) with MediaPipe itself. The pictures are [paintings in
the public domain](tests/pictures/README.md) and a drawing. The licence is in [`licenses`](licenses/SELFIE_SEGMENTER.txt), and has to be in every
client that has the crate.
