//! Files made for one test each. Whatever is private in them contains [`SECRET`], so a test
//! can look whether anything of it is left. The fuzz target begins with them too.
#![allow(dead_code)]

use aulora_client_clean::{Cleaner, MAX_READ, Outcome, Step};
use std::io::Cursor;

pub const SECRET: &[u8] = b"52.0907N 5.1214E Domplein";

pub fn joined(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

pub fn holds(file: &[u8], wanted: &[u8]) -> bool {
    file.windows(wanted.len()).any(|part| part == wanted)
}

/// Looks at a file as an app does that can only read parts of it.
pub fn look(file: &[u8]) -> Outcome {
    let mut cleaner = Cleaner::new(file.len() as u64);
    loop {
        match cleaner.step() {
            Step::Done(outcome) => return outcome,
            Step::Read(range) => {
                assert!(range.start < range.end && range.end - range.start <= MAX_READ);
                cleaner.give(file[range.start as usize..range.end as usize].to_vec());
            }
        }
    }
}

/// The file to send, if it is another one. Whatever came in, that has nothing left to
/// clean, and is as long as was said.
pub fn checked(file: &[u8]) -> Option<Vec<u8>> {
    let outcome = look(file);
    let Outcome::Cleaned(plan) = &outcome else {
        return None;
    };
    let sent = plan.read(&mut Cursor::new(file), 0..plan.size()).unwrap();
    assert_eq!(sent.len() as u64, plan.size());
    assert_eq!(look(&sent), Outcome::Clean(plan.kind()));
    Some(sent)
}

/// A camera's notes: which way up it was held, and where.
pub fn notes(way: u8) -> Vec<u8> {
    let mut all = b"II*\0\x08\0\0\0\x02\0".to_vec();
    // A description, behind the list, and then the orientation.
    all.extend(b"\x0e\x01\x02\0");
    all.extend((SECRET.len() as u32).to_le_bytes());
    all.extend(38_u32.to_le_bytes());
    all.extend([0x12, 1, 3, 0, 1, 0, 0, 0, way, 0, 0, 0]);
    all.extend([0; 4]);
    all.extend(SECRET);
    all
}

/// Notes that say only which way up it was held.
pub fn fresh(way: u8) -> Vec<u8> {
    let start = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0";
    joined(&[start, &[way], &[0; 6]])
}

pub fn words(more: &str) -> Vec<u8> {
    let secret = String::from_utf8_lossy(SECRET);
    format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description \
         photoshop:City=\"{secret}\" {more}/></rdf:RDF></x:xmpmeta>"
    )
    .into_bytes()
}

// JPEG

pub fn segment(code: u8, body: &[u8]) -> Vec<u8> {
    let length = (body.len() as u16 + 2).to_be_bytes();
    joined(&[&[0xff, code], &length, body])
}

pub fn exif_segment(notes: &[u8]) -> Vec<u8> {
    segment(0xe1, &joined(&[b"Exif\0\0", notes]))
}

pub fn words_segment(more: &str) -> Vec<u8> {
    segment(
        0xe1,
        &joined(&[b"http://ns.adobe.com/xap/1.0/\0", &words(more)]),
    )
}

/// The part of a JPEG that is drawn. Its compressed data has everything that isn't a marker.
pub fn drawing() -> Vec<u8> {
    joined(&[
        &segment(0xdb, &[1; 65]),
        &segment(0xc0, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]),
        &segment(0xc4, &[2; 20]),
        &segment(0xda, &[1, 1, 0, 0, 63, 0]),
        &[1, 2, 0xff, 0, 3, 0xff, 0xd0, 4, 5, 0xff, 0xd9],
    ])
}

pub fn jfif() -> Vec<u8> {
    segment(0xe0, b"JFIF\0\x01\x02\x01\0\x48\0\x48\0\0")
}

pub fn profile() -> Vec<u8> {
    segment(0xe2, b"ICC_PROFILE\0\x01\x01the colours")
}

pub fn jpeg(parts: &[&[u8]]) -> Vec<u8> {
    joined(&[&[0xff, 0xd8], &parts.concat(), &drawing()])
}

// PNG

fn checksum(bytes: &[u8]) -> u32 {
    let mut sum = u32::MAX;
    for byte in bytes {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = if sum & 1 == 1 {
                (sum >> 1) ^ 0xedb8_8320
            } else {
                sum >> 1
            };
        }
    }
    !sum
}

pub fn chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let named = joined(&[name, body]);
    let length = (body.len() as u32).to_be_bytes();
    joined(&[&length, &named, &checksum(&named).to_be_bytes()])
}

pub fn png(parts: &[&[u8]]) -> Vec<u8> {
    joined(&[
        b"\x89PNG\r\n\x1a\n",
        &chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]),
        &parts.concat(),
        &chunk(b"IDAT", b"pixels"),
        &chunk(b"IEND", b""),
    ])
}

// WebP

pub fn riff(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let length = (body.len() as u32).to_le_bytes();
    joined(&[name, &length, body, &vec![0; body.len() % 2]])
}

pub fn webp(parts: &[&[u8]]) -> Vec<u8> {
    let inside = joined(&[b"WEBP", &parts.concat()]);
    let length = (inside.len() as u32).to_le_bytes();
    joined(&[b"RIFF", &length, &inside])
}

// GIF

/// A block that a program has added under its own name.
pub fn added(name: &[u8; 11], body: &[u8]) -> Vec<u8> {
    let length = body.len() as u8;
    joined(&[&[0x21, 0xff, 11], name, &[length], body, &[0]])
}

pub fn gif(parts: &[&[u8]]) -> Vec<u8> {
    joined(&[
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff",
        &parts.concat(),
        // How long it is shown, and one frame.
        b"\x21\xf9\x04\x01\x0a\0\0\0",
        b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x4c\x01\0",
        b"\x3b",
    ])
}

// Boxes

pub fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let length = (body.len() as u32 + 8).to_be_bytes();
    joined(&[&length, name, &body])
}

pub fn ftyp(brand: &[u8; 4]) -> Vec<u8> {
    boxed(b"ftyp", &[brand, &[0; 4], brand])
}

fn numbers(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|one| one.to_be_bytes()).collect()
}

/// A track with one chunk of data. `at` is where that is in the file.
pub fn track(kind: &[u8; 4], at: u32, size: u32, wide: bool, notes: &[u8]) -> Vec<u8> {
    let name = joined(&[SECRET, &[0]]);
    let handler = boxed(b"hdlr", &[&[0; 8], kind, &[0; 12], &name]);
    let mut entry = vec![0; 78];
    if kind == b"vide" {
        // Some cameras write here what they are.
        entry[42..42 + SECRET.len()].copy_from_slice(SECRET);
    }
    let entry = boxed(b"avc1", &[&entry, &boxed(b"avcC", &[b"how to draw"])]);
    let tables = boxed(
        b"stbl",
        &[
            &boxed(b"stsd", &[&numbers(&[0, 1]), &entry]),
            &boxed(b"stts", &[&numbers(&[0, 1, 2, 10])]),
            &boxed(b"stsc", &[&numbers(&[0, 1, 1, 2, 1])]),
            &boxed(b"stsz", &[&numbers(&[0, 0, 2, 4, size - 4])]),
            &if wide {
                boxed(b"co64", &[&numbers(&[0, 1, 0, at])])
            } else {
                boxed(b"stco", &[&numbers(&[0, 1, at])])
            },
        ],
    );
    let here = boxed(b"url ", &[&[0, 0, 0, 1]]);
    let origin = boxed(b"dinf", &[&boxed(b"dref", &[&numbers(&[0, 1]), &here])]);
    let times = numbers(&[0, 0xda7e_da7e, 0xda7e_da7e, 1000, 1, 0]);
    let media = boxed(
        b"mdia",
        &[
            &boxed(b"mdhd", &[&times]),
            &handler,
            &boxed(b"minf", &[&origin, &tables]),
        ],
    );
    boxed(
        b"trak",
        &[&boxed(b"tkhd", &[&times, &[7; 60]]), &media, notes],
    )
}

/// What phones write about a film or a track.
pub fn film_notes() -> Vec<u8> {
    let length = (SECRET.len() as u16).to_be_bytes();
    joined(&[
        &boxed(
            b"udta",
            &[
                &boxed(b"\xa9xyz", &[&length, &[0x15, 0xc7], SECRET]),
                &boxed(b"loci", &[&[0; 6], SECRET]),
                &[0; 4],
            ],
        ),
        &boxed(
            b"meta",
            &[
                &boxed(b"hdlr", &[&[0; 8], b"mdta", &[0; 14]]),
                &boxed(b"keys", &[b"com.apple.quicktime.location.ISO6709"]),
                &boxed(b"ilst", &[SECRET]),
            ],
        ),
    ])
}

pub struct Film {
    pub file: Vec<u8>,
    /// Where the pictures are.
    pub pictures: std::ops::Range<usize>,
}

/// Pictures, sound and one more track of this kind, whose data is `data`. The tables stand
/// before the data or behind it.
pub fn film(kind: &[u8; 4], data: &[u8], tables_first: bool, wide: bool) -> Film {
    let pictures = b"every picture of the film";
    let sound = b"every sound of it";
    let start = ftyp(b"isom");
    let build = |at: u32| {
        let times = numbers(&[0, 0xda7e_da7e, 0xda7e_da7e, 1000, 2000]);
        let sound_at = at + pictures.len() as u32;
        let data_at = sound_at + sound.len() as u32;
        boxed(
            b"moov",
            &[
                &boxed(b"mvhd", &[&times, &[3; 80]]),
                &track(b"vide", at, pictures.len() as u32, wide, &film_notes()),
                &track(b"soun", sound_at, sound.len() as u32, wide, b""),
                &track(kind, data_at, data.len() as u32, wide, b""),
                &film_notes(),
            ],
        )
    };
    let media = boxed(b"mdat", &[pictures, sound, data]);
    let more = boxed(b"uuid", &[&[0xbe; 16], &words("")]);
    let before = if tables_first { build(0).len() } else { 0 };
    let at = start.len() + before + more.len() + 8;
    let tables = build(at as u32);
    let file = if tables_first {
        joined(&[&start, &tables, &more, &media])
    } else {
        joined(&[&start, &more, &media, &tables])
    };
    Film {
        file,
        pictures: at..at + pictures.len(),
    }
}

/// A photo of a phone: the picture, its notes, and a film behind it.
pub fn heic(brand: &[u8; 4], picture: &[u8; 4]) -> Vec<u8> {
    let pixels = b"every pixel of the photo";
    let camera = joined(&[&[0, 0, 0, 6], b"Exif\0\0", &notes(6)]);
    let text = words("");
    let start = ftyp(brand);
    let item = |id: u8, kind: &[u8; 4], more: &[u8]| {
        boxed(b"infe", &[&[2, 0, 0, 0, 0, id, 0, 0], kind, &[0], more])
    };
    let build = |at: u32| {
        let place = |id: u8, at: u32, size: usize| {
            joined(&[
                &[0, id, 0, 0, 0, 1],
                &at.to_be_bytes(),
                &(size as u32).to_be_bytes(),
            ])
        };
        let camera_at = at + pixels.len() as u32;
        let text_at = camera_at + camera.len() as u32;
        boxed(
            b"meta",
            &[
                &[0; 4],
                &boxed(b"hdlr", &[&[0; 8], b"pict", &[0; 12], SECRET, &[0]]),
                &boxed(b"pitm", &[&[0, 0, 0, 0, 0, 1]]),
                &boxed(
                    b"iinf",
                    &[
                        &[0, 0, 0, 0, 0, 3],
                        &item(1, picture, b""),
                        &item(2, b"Exif", b""),
                        &item(3, b"mime", b"application/rdf+xml\0"),
                    ],
                ),
                &boxed(
                    b"iloc",
                    &[
                        &[0, 0, 0, 0, 0x44, 0, 0, 3],
                        &place(1, at, pixels.len()),
                        &place(2, camera_at, camera.len()),
                        &place(3, text_at, text.len()),
                    ],
                ),
                &boxed(
                    b"iprp",
                    &[&boxed(
                        b"ipco",
                        &[
                            &boxed(b"irot", &[&[1]]),
                            &boxed(b"udes", &[&[0; 4], SECRET, &[0]]),
                        ],
                    )],
                ),
            ],
        )
    };
    let at = start.len() + build(0).len() + 8;
    joined(&[
        &start,
        &build(at as u32),
        &boxed(b"mdat", &[pixels, &camera, &text, b"forgotten ", SECRET]),
        &boxed(b"mpvd", &[&film(b"meta", SECRET, true, false).file]),
    ])
}

/// A film that is sent while it is made. Its pictures stand behind each part of the tables.
pub fn live(kind: &[u8; 4]) -> Vec<u8> {
    joined(&[
        &ftyp(b"iso5"),
        &boxed(
            b"moov",
            &[
                &boxed(b"mvhd", &[&[0; 100]]),
                &track(kind, 0, 8, false, &film_notes()),
                &boxed(b"mvex", &[&boxed(b"trex", &[&[0; 24]])]),
            ],
        ),
        &boxed(
            b"moof",
            &[
                &boxed(b"mfhd", &[&numbers(&[0, 1])]),
                &boxed(
                    b"traf",
                    &[&boxed(b"tfhd", &[&numbers(&[0, 1])]), &film_notes()],
                ),
            ],
        ),
        &boxed(b"mdat", &[b"every picture so far"]),
    ])
}

/// A photo with the picture behind it that makes it shine.
pub fn shining() -> Vec<u8> {
    let version = "hdrgm:Version=\"1.0\"";
    let map = format!("{version} hdrgm:GainMapMax=\"2.5\"");
    joined(&[
        &jpeg(&[&exif_segment(&notes(6)), &words_segment(version)]),
        &jpeg(&[&words_segment(&map), &exif_segment(&notes(6))]),
        &jpeg(&[&exif_segment(&notes(1))]),
    ])
}

/// One element of a WebM. An open one says that nobody knew its length yet.
pub fn element(id: &[u8], open: bool, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let mut length = (0x1000_0000 | body.len() as u32).to_be_bytes();
    if open {
        length = [0x1f, 0xff, 0xff, 0xff];
    }
    joined(&[id, &length, &body])
}

/// A film for the web: from a program that knew its length, or from a browser that sent it
/// while it was made.
pub fn webm(open: bool) -> Vec<u8> {
    let moment = |pixels: &[u8]| {
        element(
            b"\x1f\x43\xb6\x75",
            open,
            &[
                &element(b"\xe7", false, &[&[0]]),
                &element(b"\xa3", false, &[pixels]),
            ],
        )
    };
    let track = [
        element(b"\xd7", false, &[&[1]]),
        element(b"\x83", false, &[&[1]]),
        element(b"\x53\x6e", false, &[SECRET]),
        element(b"\x86", false, &[b"V_VP9"]),
    ];
    let about = [
        element(b"\x2a\xd7\xb1", false, &[&[0x0f, 0x42, 0x40]]),
        element(b"\x44\x61", false, &[b"some day"]),
        element(b"\x7b\xa9", false, &[SECRET]),
        element(b"\x57\x41", false, &[SECRET]),
    ];
    joined(&[
        &element(b"\x1a\x45\xdf\xa3", false, &[b"\x42\x82\x84webm"]),
        &element(
            b"\x18\x53\x80\x67",
            open,
            &[
                &element(b"\x15\x49\xa9\x66", false, &[&about.concat()]),
                &element(
                    b"\x16\x54\xae\x6b",
                    false,
                    &[&element(b"\xae", false, &[&track.concat()])],
                ),
                &moment(b"the first picture"),
                // The shortest thing that can go.
                b"\xec\x80",
                &moment(b"the second picture"),
                &element(b"\x12\x54\xc3\x67", false, &[SECRET]),
                &element(b"\x19\x41\xa4\x69", false, &[SECRET]),
            ],
        ),
    ])
}

/// One of each, all with something to take out.
pub fn all() -> Vec<Vec<u8>> {
    let comment = joined(&[&[0x21, 0xfe, SECRET.len() as u8], SECRET, &[0]]);
    let frame = joined(&[&[0; 16], &riff(b"VP8L", b"one"), &riff(b"EXIF", &notes(3))]);
    let large = [0x2c, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    vec![
        joined(&[
            &jpeg(&[
                &jfif(),
                &exif_segment(&notes(6)),
                &words_segment(""),
                &segment(0xed, SECRET),
                &segment(0xfe, SECRET),
                &profile(),
                &segment(0xee, &joined(&[b"Adobe\0\x64\0\0\0\0\x01", SECRET])),
            ]),
            &jpeg(&[&exif_segment(&notes(1))]),
        ]),
        shining(),
        joined(&[
            &png(&[
                &chunk(b"gAMA", &[0, 0, 1, 0]),
                &chunk(b"eXIf", &notes(3)),
                &chunk(b"tEXt", SECRET),
                &chunk(b"zTXt", SECRET),
                &chunk(b"iTXt", SECRET),
                &chunk(b"tIME", &[7; 7]),
            ]),
            SECRET,
        ]),
        webp(&[
            &riff(b"VP8X", &large),
            &riff(b"ICCP", b"colours"),
            &riff(b"VP8L", b"pixels"),
            &riff(b"EXIF", &notes(8)),
            &riff(b"XMP ", &words("")),
        ]),
        webp(&[
            &riff(b"VP8X", &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            &riff(b"ANIM", &[0; 6]),
            &riff(b"ANMF", &frame),
            &riff(b"ANMF", &frame),
        ]),
        gif(&[
            &added(b"NETSCAPE2.0", &[1, 0, 0]),
            &added(b"XMP DataXMP", SECRET),
            &comment,
        ]),
        film(b"meta", SECRET, true, false).file,
        film(b"meta", SECRET, false, true).file,
        film(b"text", b"GPS(5.1214,52.0907,19)", true, false).file,
        live(b"vide"),
        webm(false),
        webm(true),
        heic(b"heic", b"hvc1"),
        heic(b"avif", b"av01"),
    ]
}
