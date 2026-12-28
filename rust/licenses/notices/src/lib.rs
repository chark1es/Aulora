//! Everything in this app that others made, with the texts of their licences. The data is
//! collected by `licenses/notices.py`. See the README for its form.

use miniz_oxide::inflate::decompress_to_vec;
use serde::Deserialize;

/// Those of the system that this is built for, compressed by build.rs.
const DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/notices"));

/// Something that others made.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Part {
    pub name: String,
    /// Empty if it has none.
    pub version: String,
    /// As an SPDX expression, or in words if there is none for it.
    pub license: String,
    /// Each with its name in the package, and its place in [`Notices::texts`].
    texts: Vec<(String, usize)>,
    /// What someone has to know about the texts, such as that the package brought none.
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Notices {
    /// By name.
    pub parts: Vec<Part>,
    /// Many parts share a text.
    texts: Vec<String>,
}

impl Notices {
    /// Those of this app. It reads all of them each time, so call it when someone opens the
    /// list, and drop them afterwards.
    pub fn of_this_app() -> Self {
        // The test below reads the same data.
        let data = decompress_to_vec(DATA).ok();
        let read = data.and_then(|data| Self::read(&data).ok());
        read.unwrap_or(Self {
            parts: vec![],
            texts: vec![],
        })
    }

    fn read(data: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(data)
    }

    /// The texts of a part, each with its name. There is always one.
    pub fn texts<'a>(&'a self, part: &'a Part) -> impl Iterator<Item = (&'a str, &'a str)> {
        let texts = part.texts.iter();
        texts.filter_map(|(name, at)| Some((name.as_str(), self.texts.get(*at)?.as_str())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_of_every_app_has_a_text() {
        let all: [(&str, &[u8]); 5] = [
            ("android", include_bytes!("../data/android.json")),
            ("ios", include_bytes!("../data/ios.json")),
            ("linux", include_bytes!("../data/linux.json")),
            ("macos", include_bytes!("../data/macos.json")),
            ("windows", include_bytes!("../data/windows.json")),
        ];
        for (system, data) in all {
            let notices = Notices::read(data).unwrap();
            assert!(notices.parts.len() > 100, "{system}");
            for part in &notices.parts {
                let texts: Vec<_> = notices.texts(part).collect();
                assert_eq!(texts.len(), part.texts.len(), "{system}: {part:?}");
                assert!(!texts.is_empty(), "{system}: {part:?}");
                assert!(!part.name.is_empty() && !part.license.is_empty());
            }
            let has = |name: &str| notices.parts.iter().any(|part| part.name == name);
            assert!(has("DM Sans") && has("SQLite") && has("ring"), "{system}");
            assert_eq!(has("jni"), system == "android");
            // What people get on a desktop can make calls. The phones follow.
            let calls = !matches!(system, "android" | "ios");
            for name in ["WebRTC", "libvpx (in WebRTC)", "rnnoise (in WebRTC)"] {
                assert_eq!(has(name), calls, "{system}: {name}");
            }
            assert!(!has("ffmpeg (in WebRTC)") && !has("openh264 (in WebRTC)"));
        }
        assert!(!Notices::of_this_app().parts.is_empty());
    }
}
