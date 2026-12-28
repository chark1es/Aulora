//! Takes the place and the camera out of a photo, a film or a voice before
//! anything of it leaves. Whatever this client ever records goes through here too.
//! What that means is decided in `aulora-client-clean`, for every client. This
//! reads for it, and puts the cleaned file together.
use aulora_client_clean::{Cleaner, Kind, Outcome, Piece, Plan, Step, Tells};
use js_sys::{Array, Uint8Array};
use std::ops::Range;
use wasm_bindgen_futures::JsFuture;
use web_sys::Blob;

/// A film can have megabytes of zeros in the end, and they are one small piece
/// many times.
const ZEROS: u32 = 64 * 1024;

pub enum Look {
    /// There is nothing to take out.
    Nothing,
    /// The file without it, and what the original says.
    Cleaned(Blob, Kind, Tells),
    /// Only the person can decide.
    Unsure,
}

pub async fn look(file: &Blob) -> Look {
    let mut cleaner = Cleaner::new(file.size() as u64);
    loop {
        match cleaner.step() {
            Step::Read(range) => cleaner.give(read(file, &range).await.unwrap_or_default()),
            Step::Done(Outcome::Other | Outcome::Clean(_)) => return Look::Nothing,
            Step::Done(Outcome::Cleaned(plan)) => {
                // If it can't be put together, nothing of it was taken out.
                return build(file, &plan).map_or(Look::Unsure, |cleaned| {
                    Look::Cleaned(cleaned, plan.kind(), plan.tells())
                });
            }
            Step::Done(Outcome::Uncleanable(..)) => return Look::Unsure,
        }
    }
}

fn slice(file: &Blob, range: &Range<u64>) -> Option<Blob> {
    file.slice_with_f64_and_f64(range.start as f64, range.end as f64)
        .ok()
}

async fn read(file: &Blob, range: &Range<u64>) -> Option<Vec<u8>> {
    let bytes = slice(file, range)?.array_buffer();
    let bytes = JsFuture::from(bytes).await.ok()?;
    Some(Uint8Array::new(&bytes).to_vec())
}

/// The browser keeps the pieces of the original where they are.
fn build(file: &Blob, plan: &Plan) -> Option<Blob> {
    let pieces = Array::new();
    let zeros = Uint8Array::new_with_length(ZEROS);
    for piece in plan.pieces() {
        match piece {
            Piece::Keep(range) => {
                let kept = slice(file, range)?;
                pieces.push(&kept);
            }
            Piece::New(bytes) => {
                pieces.push(&Uint8Array::from(&bytes[..]));
            }
            Piece::Zeros(count) => {
                for _ in 0..*count / u64::from(ZEROS) {
                    pieces.push(&zeros);
                }
                pieces.push(&zeros.subarray(0, (*count % u64::from(ZEROS)) as u32));
            }
        }
    }
    let made = Blob::new_with_blob_sequence(&pieces).ok()?;
    (made.size() as u64 == plan.size()).then_some(made)
}
