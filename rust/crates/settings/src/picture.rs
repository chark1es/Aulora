//! Pictures that others see: the one of a profile, and the logo of the workspace.

use std::io::Cursor;

use aulora_account::Bytes;
use aulora_api::attachments::PART;
use aulora_client_clean::{Kind, Outcome, plan};

/// A picture for a profile, or the logo of the workspace. It can only be made without the place
/// where it was taken and without the camera, because every member can save it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub(crate) name: String,
    pub(crate) mime: &'static str,
    pub(crate) bytes: Bytes,
}

impl Picture {
    /// The server takes no larger one.
    pub const LARGEST: u64 = PART;
    /// Why one is refused that is too large, or no picture.
    pub const UNFIT: &str = "It has to be a PNG, JPEG, GIF, WebP or AVIF picture of at most 4 MB.";
    /// The same for one whose place can't be taken out.
    pub const UNCLEANABLE: &str = "Aulora can’t remove the place and camera data from this picture, so it can’t be used. \
         Choose a PNG, JPEG, GIF, WebP or AVIF picture of at most 4 MB.";

    /// Takes the place and the camera out of these bytes. Nobody is asked whether it should go
    /// up anyway if that can't be done: no profile needs a picture with a place in it. It can
    /// take a moment, so call it away from the interface's thread.
    ///
    /// # Errors
    ///
    /// Words for the person.
    pub fn new(name: impl Into<String>, bytes: Vec<u8>) -> Result<Self, &'static str> {
        if bytes.is_empty() {
            return Err(Self::UNFIT);
        }
        let bytes = match look(&bytes)? {
            Outcome::Cleaned(plan) => {
                let read = plan.read(&mut Cursor::new(&bytes), 0..plan.size());
                read.map_err(|_| Self::UNCLEANABLE)?
            }
            _ => bytes,
        };
        if bytes.len() as u64 > Self::LARGEST {
            return Err(Self::UNFIT);
        }
        // Nobody should have to believe that it worked.
        let Outcome::Clean(kind) = look(&bytes)? else {
            return Err(Self::UNCLEANABLE);
        };
        Ok(Self {
            name: name.into(),
            mime: mime(kind, &bytes).ok_or(Self::UNFIT)?,
            bytes: Bytes(bytes),
        })
    }
}

/// What is known about these bytes, if they can be a picture.
fn look(bytes: &[u8]) -> Result<Outcome, &'static str> {
    match plan(&mut Cursor::new(bytes)).map_err(|_| Picture::UNFIT)? {
        Outcome::Other | Outcome::Uncleanable(Kind::Film | Kind::Sound, _) => Err(Picture::UNFIT),
        Outcome::Uncleanable(..) => Err(Picture::UNCLEANABLE),
        known => Ok(known),
    }
}

/// By the bytes and never by the name. Nothing for what a browser doesn't show.
fn mime(kind: Kind, bytes: &[u8]) -> Option<&'static str> {
    Some(match kind {
        Kind::Jpeg => "image/jpeg",
        Kind::Png => "image/png",
        Kind::Webp => "image/webp",
        Kind::Gif => "image/gif",
        // A HEIC begins in the same way, and says other names there.
        Kind::Heif => {
            let start = &bytes[..bytes.len().min(64)];
            let avif = |name: &[u8]| name == b"avif" || name == b"avis";
            start.windows(4).any(avif).then_some("image/avif")?
        }
        Kind::Film | Kind::Sound | Kind::Raw | Kind::Rare => return None,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const PLACE_IN_IT: &[u8] = b"the boat house";

    fn segment(code: u8, body: &[u8]) -> Vec<u8> {
        let length = u16::try_from(body.len() + 2).unwrap().to_be_bytes();
        [&[0xff, code][..], &length, body].concat()
    }

    /// A made-up photo with so many bytes in its drawing, and with this between its beginning
    /// and that.
    fn jpeg(notes: &[u8], drawing: usize) -> Vec<u8> {
        [
            &[0xff, 0xd8][..],
            notes,
            &segment(0xc0, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]),
            &segment(0xda, &[1, 1, 0, 0, 63, 0]),
            &vec![1; drawing],
            &[0xff, 0xd9],
        ]
        .concat()
    }

    /// One that has nothing to take out.
    pub(crate) fn plain(drawing: usize) -> Vec<u8> {
        jpeg(&[], drawing)
    }

    /// One whose camera has written down where it was.
    pub(crate) fn photo(drawing: usize) -> Vec<u8> {
        let notes = [&b"Exif\0\0MM\0\x2a\0\0\0\x08\0\0\0\0\0\0"[..], PLACE_IN_IT];
        jpeg(&segment(0xe1, &notes.concat()), drawing)
    }

    fn says_where(bytes: &[u8]) -> bool {
        bytes
            .windows(PLACE_IN_IT.len())
            .any(|some| some == PLACE_IN_IT)
    }

    #[test]
    fn a_picture_never_says_where_it_was_taken() {
        assert!(says_where(&photo(9)));
        // The name doesn't count.
        let picture = Picture::new("me.png", photo(9)).ok().unwrap();
        assert_eq!(picture.mime, "image/jpeg");
        assert!(!says_where(&picture.bytes.0));
        assert_eq!(picture.bytes.0, plain(9));
        // What says nothing stays as it is.
        let picture = Picture::new("me.jpg", plain(9)).ok().unwrap();
        assert_eq!(picture.bytes.0, plain(9));
    }

    #[test]
    fn what_cant_be_cleaned_or_shown_is_refused_with_the_formats_that_work() {
        let refused = |bytes: Vec<u8>| Picture::new("me.jpg", bytes).err().unwrap();
        let mut raw = b"II*\0\x08\0\0\0".to_vec();
        raw.resize(64, 0);
        assert_eq!(refused(raw), Picture::UNCLEANABLE);
        // A photo that is damaged where nobody can tell what is in it.
        assert_eq!(refused(photo(9)[..30].to_vec()), Picture::UNCLEANABLE);
        for unfit in [vec![], b"tiles".to_vec(), plain(4 << 20)] {
            assert_eq!(refused(unfit), Picture::UNFIT);
        }
        for words in [Picture::UNCLEANABLE, Picture::UNFIT] {
            assert!(words.contains("PNG, JPEG, GIF, WebP or AVIF"));
        }
    }
}
