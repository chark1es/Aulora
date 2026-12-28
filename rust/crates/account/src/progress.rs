//! Transfers that may take as long as they need, but not without any progress. On a slow
//! line a part of a file takes minutes, and a dead one must not hold it for as long.

use std::{
    convert::Infallible,
    future::Future,
    pin::{Pin, pin},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    task::{Context, Poll},
    time::Duration,
};

use http_body::{Body, Frame, SizeHint};
use tokio::time::timeout;

/// As much as the connection takes at once.
const CHUNK: usize = 64 * 1024;

/// Counts the bytes that have left.
#[derive(Clone, Default)]
pub(crate) struct Moved(Arc<AtomicU64>);

impl Moved {
    /// Waits for `work`, and gives it up once nothing has left for as long as `silence`.
    pub(crate) async fn within<T>(
        &self,
        silence: Duration,
        work: impl Future<Output = T>,
    ) -> Option<T> {
        let mut work = pin!(work);
        let mut before = self.0.load(Relaxed);
        loop {
            if let Ok(done) = timeout(silence, work.as_mut()).await {
                return Some(done);
            }
            let now = self.0.load(Relaxed);
            if now == before {
                return None;
            }
            before = now;
        }
    }
}

/// What a request sends, in small pieces.
pub(crate) struct Pieces {
    left: bytes::Bytes,
    moved: Moved,
}

impl Pieces {
    pub(crate) fn new(bytes: Vec<u8>, moved: Moved) -> Self {
        let left = bytes.into();
        Self { left, moved }
    }
}

impl Body for Pieces {
    type Data = bytes::Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        if this.left.is_empty() {
            return Poll::Ready(None);
        }
        let piece = this.left.split_to(this.left.len().min(CHUNK));
        this.moved.0.fetch_add(piece.len() as u64, Relaxed);
        Poll::Ready(Some(Ok(Frame::data(piece))))
    }

    fn is_end_stream(&self) -> bool {
        self.left.is_empty()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left.len() as u64)
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;

    use tokio::time::sleep;

    use super::*;

    #[test]
    fn only_silence_ends_a_transfer() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let silence = Duration::from_millis(400);
        runtime.block_on(async {
            let moved = Moved::default();
            // Longer than the silence as a whole, and never silent for as long.
            let slow = async {
                for _ in 0..12 {
                    sleep(Duration::from_millis(50)).await;
                    moved.0.fetch_add(1, Relaxed);
                }
                "there"
            };
            assert_eq!(moved.within(silence, slow).await, Some("there"));
            assert_eq!(moved.within(silence, pending::<()>()).await, None);
        });
    }

    #[test]
    fn a_part_leaves_whole_and_in_order() {
        let bytes: Vec<u8> = (0..150_000_u32).map(|at| at as u8).collect();
        let moved = Moved::default();
        let mut body = Pieces::new(bytes.clone(), moved.clone());
        assert_eq!(body.size_hint().exact(), Some(150_000));
        let mut context = Context::from_waker(std::task::Waker::noop());
        let mut sent = vec![];
        while let Poll::Ready(Some(Ok(frame))) = Pin::new(&mut body).poll_frame(&mut context) {
            sent.extend(frame.into_data().unwrap());
        }
        assert!(sent == bytes && body.is_end_stream());
        assert_eq!(moved.0.load(Relaxed), 150_000);
    }
}
