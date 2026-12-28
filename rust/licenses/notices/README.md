# The licences that an app shows

Each app has to show who made what is in it, and under which licence. The data for that is in `data`, one file
for each system, named like Rust's `target_os`. [`notices.py`](../notices.py) writes it, and CI fails if it isn't
current. Don't change it by hand.

`aulora-notices` reads the file of the system that an app is built for: `Notices::of_this_app()`.
It is compressed there, to about a seventh.

## The form

```json
{
 "parts": [
  {"name": "ring", "version": "0.17.14", "license": "Apache-2.0 AND ISC", "texts": [["LICENSE", 72]]}
 ],
 "texts": ["…"]
}
```

| Key | What it is |
| --- | --- |
| `name`, `version` | As its package has them. A font has an empty version |
| `license` | An SPDX expression. `Public domain` has none, and a `LicenseRef-…` is a licence without a name there, whose text says it all |
| `texts` | Each with its name in the package, and its place in the other `texts`. Many parts share one |
| `note` | Only if someone has to know something about the texts. Show it above them |

## Where it comes from

- **Crates:** whatever Cargo compiles into the app, without macros and build tools. The texts are the files in each
  package.
- **Android's libraries:** the archives in Gradle's reviewed list, by their checksums. They come from the network,
  so `notices.py --fetch` keeps them in `data/maven.json`. If Gradle's list changes, the check asks for that.
- **libwebrtc,** the library that carries calls, has some 25 others in it, and only the archives say which. So
  `notices.py --webrtc FOLDER` keeps their texts in `data/libwebrtc.json`, with the digest of each archive. An app
  has them if it links `webrtc-sys`. For desktops they are those of
  [our build without H.264](../../crates/media/webrtc-without-h264.md), because the other one may not be distributed.
  Once the digests of that build are in the engine's inventory, the check compares them.
- **Fonts and copied code:** the files that [`inventory.toml`](../inventory.toml) names. A new part that is in an
  app needs a line in `notices.py`, or it fails.

Some packages name their licence and bring no text. Then the licence's own text is there, with the authors that the
package names, and `note` says so. A package with any other licence and no text stops the script.

`maven.json` and `libwebrtc.json` aren't in any app by themselves. Their form is the same.
