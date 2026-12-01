# DeepFilterNet runtime (WebAssembly)

`deepfilter.wasm` runs the **Hush** speech-enhancement model for the optional "Voice isolation" noise suppression
(`src/lib/voice/hush-worklet.js`, `src/lib/voice/mic-pipeline.ts`). It is the inference runtime only: **no model is
included**. The user downloads the Hush model (Apache-2.0, `weya-ai/hush` on Hugging Face) on demand; see
`src/lib/voice/hush-model.ts`.

It is built from source and committed, like the RNNoise WebAssembly, so a build never depends on a third-party host.

| | |
| --- | --- |
| Source | `libDF` from [Rikorose/DeepFilterNet](https://github.com/Rikorose/DeepFilterNet) at commit `7b14b895fe7fc42cab72b4a4c1e49c982bd6404b` |
| Wrapper | `apps/web/scripts/deepfilter-wasm/` (a small C-ABI crate; upstream's `wasm` feature is not used because it bakes in a model and needs wasm-bindgen glue and `TextDecoder`, which an AudioWorklet may lack) |
| Features | `tract` only, `default-features = false`, no SIMD (it measured no faster and was larger) |
| Toolchain | Rust 1.100.0 (`rustc 1.100.0 (0ef1bc386 2026-11-09)`), target `wasm32-unknown-unknown`, `opt-level = "s"`, fat LTO, `panic = "abort"`, pinned in `rust-toolchain.toml`; dependency versions in `Cargo.lock` (built with `--locked`) |
| Output | `deepfilter.wasm`, 6,121,137 bytes, no imports |
| SHA-256 | `f398c6fee6f900c665925ddaa926d02fb399802c789caceda23b6dfb69ce9c10` |
| License | DeepFilterNet is MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`); the crates it links are listed with their licenses in `CRATES.txt` |

To rebuild (needs `git`, `rustup` and `node`; the toolchain is installed by rustup from `rust-toolchain.toml`):

```sh
bash apps/web/scripts/deepfilter-wasm/build.sh
```

The script clones upstream at the pinned commit into a temporary directory, builds with remapped paths, and
prints the SHA-256. Building from two different temporary directories gave identical bytes. It also refreshes
`LICENSE-*`, `CRATES.txt` and the copies in the repository's `licenses/` folder. After a change, update the
commit, toolchain and hash above, and the bundle budget (`bun run perf:bundle -- --update`).

Exports: `df_alloc`, `df_dealloc`, `df_create(model, len, atten_lim_db)`, `df_frame_length`, `df_sample_rate`,
`df_set_atten_lim`, `df_set_post_filter_beta`, `df_input_ptr`, `df_output_ptr`, `df_process(state)`, `df_free`, `df_error_ptr`,
`df_error_len`. Hush runs at 16 kHz with 160-sample hops.
