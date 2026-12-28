//! One's own camera before anybody else sees it: as it would be sent, and sent nowhere.
use crate::sending::{Camera, Covering, Filmed};
use js_sys::Array;
use wasm_bindgen::JsValue;
use web_sys::{MediaStream, MediaStreamConstraints};

/// The camera is on for as long as this is there.
pub struct Preview {
    filmed: Filmed,
    stream: Option<MediaStream>,
}

impl Preview {
    /// Takes what a browser takes as `video`. With a covering there is no picture without it.
    pub async fn open(constraints: &JsValue, covering: Option<Covering>) -> Result<Self, JsValue> {
        let options = MediaStreamConstraints::new();
        options.set_video(constraints);
        let filmed = Camera { options, covering }.film().await?;
        let mut preview = Self {
            filmed,
            stream: None,
        };
        let tracks = Array::of1(&preview.filmed.track);
        preview.stream = Some(MediaStream::new_with_tracks(&tracks)?);
        Ok(preview)
    }

    #[must_use]
    pub fn stream(&self) -> Option<&MediaStream> {
        self.stream.as_ref()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.filmed.track.stop();
        if let Some(shaper) = &self.filmed.shaper {
            shaper.source().stop();
        }
    }
}
