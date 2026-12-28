//! The way to the main thread.
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};

/// Runs `turn` on the main thread soon, after what it is doing now. `turn` is a plain
/// function, so nothing travels with it and nothing has to live until then. It looks up the
/// app, and what there is to do.
pub fn wake(turn: fn()) {
    DispatchQueue::main().exec_async(turn);
}

/// Runs `turn` on the main thread after so many milliseconds, with the number that names this
/// pause. Whoever asked knows by it whether the pause still counts.
pub fn pause(after: u64, number: u64, turn: fn(u64)) {
    let when = DispatchTime::try_from(Duration::from_millis(after)).unwrap_or(DispatchTime::NOW);
    // It only refuses what it can't refuse here.
    let _ = DispatchQueue::main().after(when, move || turn(number));
}
