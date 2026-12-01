//! A plain C-ABI wrapper around DeepFilterNet's `libDF` (tract runtime).
//!
//! Upstream's own `wasm` feature bakes a default model into the binary and goes
//! through wasm-bindgen glue that needs `TextDecoder`, which AudioWorklet scopes
//! do not reliably have. This wrapper exports raw functions that work on linear
//! memory, so the module can be instantiated with an empty import object inside
//! an AudioWorkletGlobalScope. The model is supplied at run time.

use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::prelude::*;

pub struct State {
    df: DfTract,
    frame: usize,
    /// One hop of input, written by the host through `df_input_ptr`.
    input: Vec<f32>,
    /// One hop of output, read by the host through `df_output_ptr`.
    output: Vec<f32>,
}

static mut LAST_ERROR: String = String::new();

fn set_error(message: String) {
    // SAFETY: wasm32-unknown-unknown without atomics is single threaded.
    #[allow(static_mut_refs)]
    unsafe { // nosemgrep -- single-threaded wasm32 global, see the SAFETY note on `set_error`
        LAST_ERROR = message;
    }
}

/// Allocates `len` bytes in linear memory for the host to fill (the model bytes).
#[no_mangle]
pub extern "C" fn df_alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len.max(1));
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// Releases memory from `df_alloc`.
///
/// # Safety
/// `ptr` and `len` must be exactly what `df_alloc` returned and was asked for.
#[no_mangle]
pub unsafe extern "C" fn df_dealloc(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len.max(1)));
}

/// Pointer to the UTF-8 message of the last failure, and its length.
#[no_mangle]
pub extern "C" fn df_error_ptr() -> *const u8 {
    #[allow(static_mut_refs)]
    unsafe { // nosemgrep -- single-threaded wasm32 global, see the SAFETY note on `set_error`
        LAST_ERROR.as_ptr()
    }
}

#[no_mangle]
pub extern "C" fn df_error_len() -> usize {
    #[allow(static_mut_refs)]
    unsafe { // nosemgrep -- single-threaded wasm32 global, see the SAFETY note on `set_error`
        LAST_ERROR.len()
    }
}

/// Builds a single-channel model from the bytes of a DeepFilterNet `.tar.gz`.
/// Returns null on failure; see `df_error_ptr`.
///
/// # Safety
/// `model` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn df_create(model: *const u8, len: usize, atten_lim_db: f32) -> *mut State {
    let bytes = std::slice::from_raw_parts(model, len);
    let runtime = RuntimeParams::default_with_ch(1).with_atten_lim(atten_lim_db);
    let built = DfParams::from_bytes(bytes)
        .and_then(|params| DfTract::new(params, &runtime))
        .map(|df| State {
            frame: df.hop_size,
            input: vec![0.0; df.hop_size],
            output: vec![0.0; df.hop_size],
            df,
        });
    match built {
        Ok(state) => Box::into_raw(Box::new(state)),
        Err(error) => {
            set_error(format!("{error:#}"));
            std::ptr::null_mut()
        }
    }
}

/// Samples per `df_process` call (the hop size).
///
/// # Safety
/// `state` must come from `df_create`.
#[no_mangle]
pub unsafe extern "C" fn df_frame_length(state: *const State) -> usize {
    (*state).frame
}

/// Sample rate the model was trained for.
///
/// # Safety
/// `state` must come from `df_create`.
#[no_mangle]
pub unsafe extern "C" fn df_sample_rate(state: *const State) -> usize {
    (*state).df.sr
}

/// # Safety
/// `state` must come from `df_create`.
#[no_mangle]
pub unsafe extern "C" fn df_set_atten_lim(state: *mut State, db: f32) {
    (*state).df.set_atten_lim(db);
}

/// # Safety
/// `state` must come from `df_create`.
#[no_mangle]
pub unsafe extern "C" fn df_set_post_filter_beta(state: *mut State, beta: f32) {
    (*state).df.set_pf_beta(beta);
}

/// Where the host writes the next input hop: `df_frame_length` f32 values.
/// Stable for the life of `state`.
///
/// # Safety
/// `state` must come from `df_create`.
#[no_mangle]
pub unsafe extern "C" fn df_input_ptr(state: *mut State) -> *mut f32 {
    (*state).input.as_mut_ptr()
}

/// Where the host reads the enhanced hop after `df_process`: `df_frame_length`
/// f32 values. Stable for the life of `state`.
///
/// # Safety
/// `state` must come from `df_create`.
#[no_mangle]
pub unsafe extern "C" fn df_output_ptr(state: *mut State) -> *const f32 {
    (*state).output.as_ptr()
}

/// Enhances the hop in the input buffer into the output buffer. Returns the
/// local SNR, or NaN on failure.
///
/// # Safety
/// `state` must come from `df_create`.
#[no_mangle]
pub unsafe extern "C" fn df_process(state: *mut State) -> f32 {
    let State { df, frame, input, output } = &mut *state;
    let n = *frame;
    let noisy = ArrayView2::from_shape((1, n), &input[..n]);
    let mut enhanced = ArrayViewMut2::from_shape((1, n), &mut output[..n]);
    match (noisy, enhanced.as_mut()) {
        (Ok(noisy), Ok(enhanced)) => match df.process(noisy, enhanced.view_mut()) {
            Ok(lsnr) => lsnr,
            Err(error) => {
                set_error(format!("{error:#}"));
                f32::NAN
            }
        },
        _ => f32::NAN,
    }
}

/// # Safety
/// `state` must come from `df_create` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn df_free(state: *mut State) {
    if !state.is_null() {
        drop(Box::from_raw(state));
    }
}

/// Entropy for hash-map seeding inside dependencies. This module never needs
/// cryptographic randomness, and the wasm has no imports to ask the host for
/// any, so this is a simple xorshift stream. Do not reuse it for security.
fn fill_seed(buf: &mut [u8]) -> Result<(), getrandom::Error> {
    static mut STATE: u64 = 0x9E37_79B9_7F4A_7C15;
    for byte in buf.iter_mut() {
        // SAFETY: single threaded, see `set_error`.
        unsafe { // nosemgrep -- single-threaded wasm32 global, see the SAFETY note on `set_error`
            STATE ^= STATE << 13;
            STATE ^= STATE >> 7;
            STATE ^= STATE << 17;
            *byte = (STATE >> 32) as u8;
        }
    }
    Ok(())
}
getrandom::register_custom_getrandom!(fill_seed);
