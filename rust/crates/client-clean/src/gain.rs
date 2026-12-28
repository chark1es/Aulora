//! What a picture needs to shine on a bright screen. Its numbers stand between private
//! things, so they are read out and written anew. Only numbers and fixed words come along.
use std::ops::Range;

const HDRGM: usize = 0;
const APPLE: usize = 1;
const AUXILIARY: usize = 2;

const SPACES: [(&str, &str); 3] = [
    ("hdrgm", "http://ns.adobe.com/hdr-gain-map/1.0/"),
    ("HDRGainMap", "http://ns.apple.com/HDRGainMap/1.0/"),
    ("apdi", "http://ns.apple.com/pixeldatainfo/1.0/"),
];

/// By namespace, in the order in which they are written.
const NAMES: [(usize, &str); 15] = [
    (HDRGM, "hdrgm:Version"),
    (HDRGM, "hdrgm:BaseRenditionIsHDR"),
    (HDRGM, "hdrgm:GainMapMin"),
    (HDRGM, "hdrgm:GainMapMax"),
    (HDRGM, "hdrgm:Gamma"),
    (HDRGM, "hdrgm:OffsetSDR"),
    (HDRGM, "hdrgm:OffsetHDR"),
    (HDRGM, "hdrgm:HDRCapacityMin"),
    (HDRGM, "hdrgm:HDRCapacityMax"),
    (APPLE, "HDRGainMap:HDRGainMapVersion"),
    (APPLE, "HDRGainMap:HDRGainMapHeadroom"),
    (AUXILIARY, "apdi:AuxiliaryImageType"),
    (AUXILIARY, "apdi:NativeFormat"),
    (AUXILIARY, "apdi:StoredFormat"),
    (AUXILIARY, "apdi:AuxiliaryImageSubType"),
];

const GAIN_MAP: &[u8] = b"urn:com:apple:photo:2020:aux:hdrgainmap";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gain {
    /// Which of [`NAMES`], with one value, or with one for each colour.
    values: Vec<(usize, Vec<String>)>,
}

/// Numbers and the two truth values. Anything else could be a text.
fn plain(value: &[u8]) -> Option<String> {
    let number = |b: &u8| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E');
    let fits = (1..=24).contains(&value.len()) && value.iter().all(number);
    let known = fits || matches!(value, b"True" | b"False") || value == GAIN_MAP;
    let value = known.then_some(value)?;
    Some(value.iter().map(|b| char::from(*b)).collect())
}

fn find(text: &[u8], wanted: &[u8], from: usize) -> Option<usize> {
    let rest = text.get(from..)?;
    let at = rest.windows(wanted.len()).position(|part| part == wanted)?;
    Some(from + at)
}

/// What stands between here and the next `end`.
fn until<'a>(text: &'a [u8], from: usize, end: &[u8]) -> Option<&'a [u8]> {
    text.get(from..find(text, end, from)?)
}

/// The values of one name, as an attribute, as an element or as a list in one.
fn values(text: &[u8], name: &str) -> Option<Vec<String>> {
    let at = find(text, name.as_bytes(), 0)? + name.len();
    match text.get(at)? {
        b'=' => {
            let quote = text.get(at + 1..at + 2)?;
            if !matches!(quote, b"\"" | b"'") {
                return None;
            }
            Some(vec![plain(until(text, at + 2, quote)?)?])
        }
        b'>' => {
            const ITEM: &[u8] = b"<rdf:li>";
            let inside = until(text, at + 1, b"</")?;
            if find(inside, ITEM, 0).is_none() {
                return Some(vec![plain(inside.trim_ascii())?]);
            }
            let list = until(text, at + 1, b"</rdf:Seq>")?;
            let (mut all, mut from) = (Vec::new(), 0);
            while let Some(item) = find(list, ITEM, from) {
                let value = until(list, item + ITEM.len(), b"<")?;
                all.push(plain(value.trim_ascii())?);
                from = item + ITEM.len();
            }
            (all.len() <= 3).then_some(all)
        }
        _ => None,
    }
}

impl Gain {
    /// Out of the XMP of a picture.
    pub fn read(text: &[u8]) -> Self {
        let names = NAMES.iter().enumerate();
        let values = names.filter_map(|(place, (_, name))| Some((place, values(text, name)?)));
        Self {
            values: values.collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    fn has(&self, name: &str) -> bool {
        self.values.iter().any(|(place, _)| NAMES[*place].1 == name)
    }

    /// Whether the picture with these is itself the gain map of another one.
    pub fn is_map(&self) -> bool {
        self.has("hdrgm:GainMapMax") || self.has("HDRGainMap:HDRGainMapVersion")
    }

    /// XMP with these values. `map` is the size of the gain map behind this picture.
    pub fn write(&self, map: Option<u64>) -> Vec<u8> {
        let mut text = String::from("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"");
        text.push_str(RDF);
        text.push_str("\"><rdf:Description rdf:about=\"\"");
        for (space, (prefix, address)) in SPACES.iter().enumerate() {
            if self
                .values
                .iter()
                .any(|(place, _)| NAMES[*place].0 == space)
            {
                for part in [" xmlns:", *prefix, "=\"", *address, "\""] {
                    text.push_str(part);
                }
            }
        }
        if map.is_some() {
            text.push_str(CONTAINER);
        }
        let (single, lists): (Vec<_>, Vec<_>) = self
            .values
            .iter()
            .partition(|(_, values)| values.len() == 1);
        for (place, values) in single {
            for part in [" ", NAMES[*place].1, "=\"", values[0].as_str(), "\""] {
                text.push_str(part);
            }
        }
        text.push('>');
        for (place, values) in lists {
            let name = NAMES[*place].1;
            for part in ["<", name, "><rdf:Seq>"] {
                text.push_str(part);
            }
            for value in values {
                for part in ["<rdf:li>", value.as_str(), "</rdf:li>"] {
                    text.push_str(part);
                }
            }
            for part in ["</rdf:Seq></", name, ">"] {
                text.push_str(part);
            }
        }
        if let Some(size) = map {
            let size = size.to_string();
            for part in [BEFORE_SIZE, size.as_str(), AFTER_SIZE] {
                text.push_str(part);
            }
        }
        text.push_str("</rdf:Description></rdf:RDF></x:xmpmeta>");
        text.into_bytes()
    }
}

/// How Android finds the gain map behind a JPEG.
const CONTAINER: &str = " xmlns:Container=\"http://ns.google.com/photos/1.0/container/\" \
                         xmlns:Item=\"http://ns.google.com/photos/1.0/container/item/\"";
const BEFORE_SIZE: &str = "<Container:Directory><rdf:Seq><rdf:li rdf:parseType=\"Resource\">\
                           <Container:Item Item:Semantic=\"Primary\" Item:Mime=\"image/jpeg\"/>\
                           </rdf:li><rdf:li rdf:parseType=\"Resource\">\
                           <Container:Item Item:Semantic=\"GainMap\" Item:Mime=\"image/jpeg\" \
                           Item:Length=\"";
const AFTER_SIZE: &str = "\"/></rdf:li></rdf:Seq></Container:Directory>";

/// Where the tables of [`index`] begin in their JPEG segment, and how long they are.
pub const INDEX: Range<usize> = 4..86;

/// The other way in which a JPEG names the pictures behind it (CIPA DC-007). `second` is
/// where the gain map begins, counted from the tables.
pub fn index(first_size: u32, second_size: u32, second: u32) -> Vec<u8> {
    let mut all = b"MPF\0MM\0*\0\0\0\x08\0\x03".to_vec();
    all.extend(b"\xb0\0\0\x07\0\0\0\x040100");
    all.extend(b"\xb0\x01\0\x04\0\0\0\x01\0\0\0\x02");
    all.extend(b"\xb0\x02\0\x07\0\0\0\x20\0\0\0\x32");
    all.extend([0; 4]);
    // The first is the one to show. It has no place, because it is where this stands.
    for part in [0x0003_0000, first_size, 0, 0, 0, second_size, second, 0] {
        all.extend(part.to_be_bytes());
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: &[u8] = b"<x:xmpmeta><rdf:Description hdrgm:Version=\"1.0\" \
        photoshop:City=\"Tilburg\" hdrgm:HDRCapacityMax='2.3' hdrgm:Gamma=\"1 Main Street\">\
        <hdrgm:GainMapMax><rdf:Seq><rdf:li>1.5</rdf:li>\n<rdf:li> 1.6 </rdf:li><rdf:li>1.7\
        </rdf:li></rdf:Seq></hdrgm:GainMapMax><hdrgm:OffsetSDR> 0.015625 </hdrgm:OffsetSDR>\
        </rdf:Description></x:xmpmeta>";

    #[test]
    fn only_numbers_come_along() {
        let gain = Gain::read(PHONE);
        assert!(gain.is_map());
        let text = String::from_utf8(gain.write(None)).unwrap();
        for part in [
            "hdrgm:Version=\"1.0\"",
            "hdrgm:HDRCapacityMax=\"2.3\"",
            "hdrgm:OffsetSDR=\"0.015625\"",
            "<rdf:li>1.6</rdf:li>",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(
            !text.contains("Tilburg") && !text.contains("Main"),
            "{text}"
        );
    }

    #[test]
    fn what_is_written_is_read_as_the_same() {
        let gain = Gain::read(PHONE);
        for map in [None, Some(12_345)] {
            let text = gain.write(map);
            assert_eq!(Gain::read(&text), gain);
            assert_eq!(Gain::read(&text).write(map), text);
        }
        assert!(Gain::read(b"hdrgm:Version").is_empty());
        assert!(Gain::read(b"hdrgm:Version=\"").is_empty());
        assert!(Gain::read(b"").is_empty());
    }

    #[test]
    fn the_index_has_the_length_that_its_places_expect() {
        let all = index(1, 2, 3);
        assert_eq!(all.len(), INDEX.end);
        // The list of pictures is where its entry says.
        assert_eq!(all[INDEX.start + 0x32..][..4], [0, 3, 0, 0]);
    }
}
