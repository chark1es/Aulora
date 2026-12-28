//! The way to the main thread.
use dispatch2::DispatchQueue;

/// Runs `turn` on the main thread soon, after what it is doing now. `turn` is a plain
/// function, so nothing travels with it and nothing has to live until then. It looks up the
/// app, and what there is to do.
pub fn wake(turn: fn()) {
    DispatchQueue::main().exec_async(turn);
}
