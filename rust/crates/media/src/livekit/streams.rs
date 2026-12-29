//! Which stream of someone's microphone, camera or screen is the current one. Whoever takes
//! another camera can have the new stream here before the old one says goodbye. So whatever is
//! said about a stream says which one it is, by LiveKit's number for it.

use std::collections::HashMap;

use tokio::task::AbortHandle;

use crate::transport::TrackKey;

struct Stream<P> {
    number: String,
    publication: P,
    /// Moves decoded media out. `None` until the media arrives.
    pump: Option<AbortHandle>,
}

impl<P> Drop for Stream<P> {
    fn drop(&mut self) {
        self.stop();
    }
}

impl<P> Stream<P> {
    fn stop(&mut self) {
        if let Some(pump) = self.pump.take() {
            pump.abort();
        }
    }
}

/// One for each person and source.
pub(super) struct Streams<P>(HashMap<TrackKey, Stream<P>>);

impl<P> Default for Streams<P> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<P> Streams<P> {
    pub fn get(&self, key: &TrackKey) -> Option<&P> {
        self.0.get(key).map(|stream| &stream.publication)
    }

    pub fn keys(&self) -> impl Iterator<Item = &TrackKey> {
        self.0.keys()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    fn current(&mut self, key: &TrackKey, number: &str) -> Option<&mut Stream<P>> {
        self.0.get_mut(key).filter(|own| own.number == number)
    }

    /// There is a new one, still without media. True if it takes the place of another one. That
    /// one is over then, and nobody hears of it again.
    pub fn announced(&mut self, key: TrackKey, number: String, publication: P) -> bool {
        let is_other = self.is_replaced(&key, &number);
        let stream = Stream {
            number,
            publication,
            pump: None,
        };
        self.0.insert(key, stream);
        is_other
    }

    /// Whether another one has the place of this one.
    pub fn is_replaced(&self, key: &TrackKey, number: &str) -> bool {
        self.0.get(key).is_some_and(|own| own.number != number)
    }

    /// Its media is here.
    pub fn arrived(&mut self, key: TrackKey, number: String, publication: P, pump: AbortHandle) {
        let stream = Stream {
            number,
            publication,
            pump: Some(pump),
        };
        self.0.insert(key, stream);
    }

    /// Its media has ended, but it is still there. False if it isn't the current one.
    pub fn paused(&mut self, key: &TrackKey, number: &str) -> bool {
        let current = self.current(key, number);
        current.map(Stream::stop).is_some()
    }

    /// It is gone. False if it isn't the current one.
    pub fn gone(&mut self, key: &TrackKey, number: &str) -> bool {
        self.current(key, number).is_some() && self.0.remove(key).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Source;

    fn camera() -> TrackKey {
        TrackKey {
            seat: "mira".into(),
            source: Source::Camera,
        }
    }

    /// Something that moves media until somebody stops it.
    fn pump() -> tokio::task::JoinHandle<()> {
        tokio::spawn(std::future::pending())
    }

    async fn is_stopped(pump: tokio::task::JoinHandle<()>) -> bool {
        pump.await.is_err_and(|why| why.is_cancelled())
    }

    #[tokio::test]
    async fn the_goodbye_of_an_old_camera_leaves_the_new_one_alone() {
        let mut streams = Streams::default();
        assert!(!streams.announced(camera(), "old".into(), 1));
        let old = pump();
        streams.arrived(camera(), "old".into(), 1, old.abort_handle());
        // Whoever draws has to hear that the old one is over, because its goodbye comes too late.
        assert!(streams.announced(camera(), "new".into(), 2));
        assert!(is_stopped(old).await);
        let new = pump();
        streams.arrived(camera(), "new".into(), 2, new.abort_handle());

        assert!(streams.is_replaced(&camera(), "old"));
        assert!(!streams.paused(&camera(), "old"));
        assert!(!streams.gone(&camera(), "old"));
        tokio::task::yield_now().await;
        assert!(!new.is_finished());
        assert_eq!(streams.get(&camera()), Some(&2));

        assert!(streams.paused(&camera(), "new"));
        assert!(is_stopped(new).await);
        assert!(streams.gone(&camera(), "new"));
        assert!(!streams.gone(&camera(), "new"));
        assert_eq!(streams.keys().count(), 0);
    }

    #[test]
    fn the_same_one_takes_nobodys_place() {
        let mut streams = Streams::default();
        assert!(!streams.is_replaced(&camera(), "one"));
        assert!(!streams.announced(camera(), "one".into(), ()));
        assert!(!streams.announced(camera(), "one".into(), ()));
        let share = TrackKey {
            source: Source::Share,
            ..camera()
        };
        assert!(!streams.announced(share, "two".into(), ()));
        assert!(!streams.is_replaced(&camera(), "one"));
    }
}
