//! Every kind of file, with something private in each place where programs put it.
mod files;

use aulora_client_clean::{Cleaner, Kind, MAX_READ, Outcome, Piece, Plan, Step, Why, plan};
use files::*;
use std::io::Cursor;

/// The file to send. It has nothing private any more.
fn cleaned(file: &[u8], kind: Kind) -> Vec<u8> {
    let Outcome::Cleaned(plan) = look(file) else {
        panic!("{kind:?}: {:?}", look(file));
    };
    assert_eq!(plan.kind(), kind);
    let sent = checked(file).unwrap();
    assert!(!holds(&sent, SECRET), "{kind:?}");
    sent
}

fn place(file: &[u8], wanted: &[u8]) -> usize {
    let mut all = file.windows(wanted.len());
    all.position(|part| part == wanted).unwrap()
}

fn number(file: &[u8], at: usize) -> usize {
    u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize
}

#[test]
fn a_jpeg_keeps_its_orientation_and_colours() {
    let photo = &all()[0];
    let adobe = segment(0xee, b"Adobe\0\x64\0\0\0\0\x01");
    let wanted = jpeg(&[&jfif(), &exif_segment(&fresh(6)), &profile(), &adobe]);
    assert_eq!(cleaned(photo, Kind::Jpeg), wanted);

    // One that is the right way up needs no notes at all.
    let upright = jpeg(&[&exif_segment(&notes(1))]);
    assert_eq!(cleaned(&upright, Kind::Jpeg), jpeg(&[]));
}

#[test]
fn a_jpeg_loses_the_small_picture_and_what_stands_between() {
    // The small picture is one pixel, and its notes are behind it.
    let mut small = jfif();
    small[3] += 3 + SECRET.len() as u8;
    small[16..18].fill(1);
    small.extend([9, 9, 9]);
    small.extend(SECRET);
    let filled = joined(&[&small, SECRET, &[0xff, 0xff]]);
    let photo = jpeg(&[&filled, &profile()]);
    assert_eq!(cleaned(&photo, Kind::Jpeg), jpeg(&[&jfif(), &profile()]));
}

#[test]
fn a_jpeg_without_its_end_can_still_be_seen() {
    let whole = jpeg(&[&exif_segment(&notes(1))]);
    let cut = &whole[..whole.len() - 2];
    let wanted = jpeg(&[]);
    assert_eq!(cleaned(cut, Kind::Jpeg), wanted[..wanted.len() - 2]);
}

#[test]
fn a_photo_still_shines() {
    let sent = cleaned(&shining(), Kind::Jpeg);
    let map = jpeg(&[&exif_segment(&fresh(6))]);
    let text = String::from_utf8_lossy(&sent);
    // It says twice where the second picture is, and nothing of the third is left.
    let tables = place(&sent, b"MPF\0") + 4;
    let entry = tables + 50 + 16;
    let (size, start) = (number(&sent, entry + 4), tables + number(&sent, entry + 8));
    assert_eq!(number(&sent, tables + 50 + 4), start);
    assert_eq!(start + size, sent.len());
    assert!(size > map.len());
    assert!(text.contains(&format!("Item:Length=\"{size}\"")), "{text}");
    let second = &sent[start..];
    assert!(second.starts_with(&map[..map.len() - drawing().len()]));
    assert!(second.ends_with(&drawing()));
    assert!(holds(second, b"hdrgm:GainMapMax=\"2.5\""));
    assert_eq!(
        sent.windows(3)
            .filter(|at| *at == [0xff, 0xd8, 0xff])
            .count(),
        2
    );
}

#[test]
fn a_png_keeps_only_what_is_drawn() {
    let wanted = png(&[&chunk(b"gAMA", &[0, 0, 1, 0]), &chunk(b"eXIf", &fresh(3))]);
    assert_eq!(cleaned(&all()[2], Kind::Png), wanted);

    let strange = png(&[&chunk(b"NEWs", SECRET)]);
    let why = Outcome::Uncleanable(Kind::Png, Why::Unsupported);
    assert_eq!(look(&strange), why);
}

#[test]
fn a_webp_keeps_its_colours_and_its_frames() {
    let wanted = webp(&[
        &riff(b"VP8X", &[0x28, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        &riff(b"ICCP", b"colours"),
        &riff(b"VP8L", b"pixels"),
        &riff(b"EXIF", &fresh(8)),
    ]);
    assert_eq!(cleaned(&all()[3], Kind::Webp), wanted);

    let frame = joined(&[&[0; 16], &riff(b"VP8L", b"one")]);
    let wanted = webp(&[
        &riff(b"VP8X", &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        &riff(b"ANIM", &[0; 6]),
        &riff(b"ANMF", &frame),
        &riff(b"ANMF", &frame),
    ]);
    assert_eq!(cleaned(&all()[4], Kind::Webp), wanted);
}

#[test]
fn a_gif_still_repeats() {
    let wanted = gif(&[&added(b"NETSCAPE2.0", &[1, 0, 0])]);
    assert_eq!(cleaned(&all()[5], Kind::Gif), wanted);
}

#[test]
fn a_film_keeps_every_picture_where_it_was() {
    for (first, wide) in [(true, false), (true, true), (false, false), (false, true)] {
        let film = film(b"meta", SECRET, first, wide);
        let sent = cleaned(&film.file, Kind::Film);
        assert_eq!(sent.len(), film.file.len());
        let pictures = film.pictures;
        assert_eq!(sent[pictures.clone()], film.file[pictures]);
        assert!(holds(&sent, b"every sound of it"));
        assert!(holds(&sent, b"how to draw"));
        // Neither its dates, nor the names that phones give to these.
        for gone in [&b"\xda\x7e\xda\x7e"[..], b"\xa9xyz", b"loci", b"com.apple"] {
            assert!(holds(&film.file, gone) && !holds(&sent, gone), "{gone:?}");
        }
    }
}

#[test]
fn subtitles_stay_unless_a_drone_wrote_its_place_there() {
    let said = b"Where did you leave my GPS?";
    let film = film(b"text", said, true, false);
    assert!(holds(&cleaned(&film.file, Kind::Film), said));
    let sent = cleaned(&all()[8], Kind::Film);
    assert!(!holds(&sent, b"5.1214"));
}

#[test]
fn a_film_that_is_sent_while_it_is_made() {
    let sent = cleaned(&live(b"vide"), Kind::Film);
    assert!(holds(&sent, b"every picture so far"));
    // Where the camera's own data is stands nowhere in one table.
    let why = Outcome::Uncleanable(Kind::Film, Why::Unsupported);
    assert_eq!(look(&live(b"meta")), why);
}

/// Found by the fuzzer. The handler of the pictures ended before the word that says so, which
/// then became zeros with the rest behind it. The film would have been without pictures.
#[test]
fn a_track_that_does_not_say_what_it_is_keeps_its_film() {
    let mut film = film(b"meta", SECRET, false, true).file;
    let handler = place(&film, b"hdlr");
    assert_eq!(&film[handler + 12..handler + 16], b"vide");
    film[handler - 1] = 12;
    let damaged = Outcome::Uncleanable(Kind::Film, Why::Damaged);
    assert_eq!(look(&film), damaged);
    assert_eq!(checked(&film), None);
}

#[test]
fn a_film_loses_what_stands_behind_it_but_not_its_end() {
    let film = film(b"vide", b"more pictures", true, false).file;
    let more = joined(&[&film, SECRET]);
    assert_eq!(cleaned(&more, Kind::Film), cleaned(&film, Kind::Film));
    let why = Outcome::Uncleanable(Kind::Film, Why::Damaged);
    assert_eq!(look(&film[..film.len() - 1]), why);
}

#[test]
fn a_film_for_the_web_keeps_every_picture_where_it_was() {
    for open in [false, true] {
        let film = webm(open);
        let sent = cleaned(&film, Kind::Film);
        assert_eq!(sent.len(), film.len());
        for kept in [&b"the first picture"[..], b"the second picture", b"V_VP9"] {
            assert_eq!(place(&sent, kept), place(&film, kept));
        }
        assert!(holds(&sent, b"\x0f\x42\x40") && !holds(&sent, b"some day"));
        // Its end is missing, and it can still be seen up to there.
        let cut = place(&film, b"second picture");
        assert!(holds(
            &cleaned(&film[..cut], Kind::Film),
            b"the first picture"
        ));
    }
}

#[test]
fn a_photo_of_a_phone_keeps_its_pixels_where_they_were() {
    for (brand, picture) in [(b"heic", b"hvc1"), (b"avif", b"av01"), (b"mif1", b"hvc1")] {
        let photo = heic(brand, picture);
        let sent = cleaned(&photo, Kind::Heif);
        assert_eq!(sent.len(), photo.len());
        let pixels = b"every pixel of the photo";
        assert_eq!(place(&sent, pixels), place(&photo, pixels));
        // The orientation, and notes that a program can still read.
        assert!(holds(&sent, b"irot\x01"));
        assert!(holds(&sent, b"\0\0\0\0MM\0*\0\0\0\x08\0\0"));
        assert!(!holds(&sent, b"moov"));
    }
    let why = Outcome::Uncleanable(Kind::Heif, Why::Unsupported);
    assert_eq!(look(&heic(b"mif1", b"jpeg")), why);
}

#[test]
fn a_voice_loses_its_place_and_a_song_keeps_its_name() {
    let voice = cleaned(&sound(b"3gp4", b""), Kind::Sound);
    assert!(holds(&voice, b"every sound of it") && !holds(&voice, b"Domplein"));
    assert_eq!(
        cleaned(&sound(b"M4A ", b""), Kind::Sound)[20..],
        voice[20..]
    );

    let song = sound(b"M4A ", &boxed(b"\xa9ART", &[&value(b"A band")]));
    let sent = cleaned(&song, Kind::Sound);
    assert_eq!(place(&sent, b"every sound"), place(&song, b"every sound"));
    // The song in this test has the name of a street.
    assert!(holds(&sent, b"Domplein 4") && holds(&sent, b"A band"));
    assert!(holds(&song, b"apID") && !holds(&sent, b"apID"));
}

#[test]
fn music_keeps_everything_but_a_place() {
    let gone = [0; SECRET.len()];
    assert_eq!(cleaned(&mp3(SECRET), Kind::Sound), mp3(&gone));

    let sent = cleaned(&wav(SECRET), Kind::Sound);
    assert_eq!(sent.len(), wav(SECRET).len());
    assert!(holds(&sent, b"<PROJECT>A film</PROJECT>") && holds(&sent, &id3(&gone)));

    // The checksums of the pages are right again too.
    let gone = vec![b' '; far().len()];
    assert_eq!(cleaned(&flac(&far()), Kind::Sound), flac(&gone));
    assert_eq!(cleaned(&ogg(&far()), Kind::Sound), ogg(&gone));
}

#[test]
fn what_is_no_picture_is_left_alone() {
    // Nobody is asked about a voice that can't be read either.
    let voice = joined(&[&ftyp(b"M4A "), &boxed(b"moov", &[SECRET])]);
    let text = joined(&[b"Get free coffee at ", SECRET]);
    let page = joined(&[b"%PDF-1.7\n", SECRET]);
    for file in [&voice[..], &text, &page, b"", b"GIF", b"\xff\xd8", SECRET] {
        assert_eq!(look(file), Outcome::Other);
    }
}

#[test]
fn what_nobody_can_clean_is_said() {
    let raw = Outcome::Uncleanable(Kind::Raw, Why::Unsupported);
    assert_eq!(look(&notes(1)), raw);
    assert_eq!(look(&ftyp(b"crx ")), raw);
    let rare = Outcome::Uncleanable(Kind::Rare, Why::Unsupported);
    assert_eq!(look(b"\0\0\0\x0cJXL \r\n\x87\n and more"), rare);
    for start in [&b"8BPS\0\x01"[..], b"RIFF\x10\0\0\0AVI LIST", &[0x47; 1000]] {
        assert_eq!(look(start), rare);
    }
    let damaged = Outcome::Uncleanable(Kind::Jpeg, Why::Damaged);
    assert_eq!(look(b"\xff\xd8\xff\xe1\0\x02"), damaged);
}

#[test]
fn a_large_file_is_read_in_parts() {
    let data = [7_u8; 40].repeat(20_000);
    let film = film(b"vide", &data, false, false);
    assert!(film.file.len() as u64 > 3 * MAX_READ);
    assert!(holds(&cleaned(&film.file, Kind::Film), &data[..100]));

    // A marker lies on the border of two parts, wherever that is.
    for more in 0..2 {
        let mut photo = jpeg(&[&exif_segment(&notes(1))]);
        let at = photo.len() - 11;
        let mut pixels = vec![1_u8; more];
        pixels.extend([0xff_u8, 0].repeat(300_000));
        photo.splice(at..at, pixels.iter().copied());
        let mut wanted = jpeg(&[]);
        let at = wanted.len() - 11;
        wanted.splice(at..at, pixels);
        photo.extend(SECRET);
        assert!(cleaned(&photo, Kind::Jpeg) == wanted);
    }
}

#[test]
fn any_part_can_be_read_alone() {
    let photo = &all()[0];
    let whole = checked(photo).unwrap();
    let mut file = Cursor::new(photo);
    let Outcome::Cleaned(plan) = plan(&mut file).unwrap() else {
        panic!();
    };
    assert_eq!(Outcome::Cleaned(plan.clone()), look(photo));
    let size: u64 = plan.pieces().iter().map(Piece::size).sum();
    assert_eq!(size, plan.size());
    for from in 0..whole.len() {
        for to in (from..whole.len() + 9).step_by(7) {
            let part = plan.read(&mut file, from as u64..to as u64).unwrap();
            assert_eq!(part, whole[from..to.min(whole.len())]);
        }
    }
}

#[test]
fn a_file_that_cannot_be_read_is_never_half_cleaned() {
    for given in [0, 5, 1000] {
        let mut cleaner = Cleaner::new(500);
        assert_eq!(cleaner.step(), Step::Read(0..500));
        assert_eq!(cleaner.step(), Step::Read(0..500));
        cleaner.give(vec![0; given]);
        let why = Outcome::Uncleanable(Kind::Rare, Why::Unread);
        assert_eq!(cleaner.step(), Step::Done(why));
    }
}

#[test]
fn apps_can_keep_a_plan_and_hand_it_to_another_thread() {
    fn shared<T: Send + Sync + Clone + PartialEq>(_: Option<T>) {}
    fn sent<T: Send>(_: Option<T>) {}
    shared(None::<Plan>);
    sent(None::<Cleaner>);
}

#[test]
fn a_file_that_is_cut_off_anywhere_is_no_danger() {
    for file in all() {
        for end in 0..file.len() {
            checked(&file[..end]);
        }
    }
}

#[test]
fn a_damaged_file_is_no_danger() {
    // The same numbers each time, so that a failure can be found again.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 16) as usize % below
    };
    for file in all() {
        for _ in 0..3000 {
            let mut file = file.clone();
            for _ in 0..=random(4) {
                let at = random(file.len());
                file[at] = match random(4) {
                    0 => 0,
                    1 => 0xff,
                    2 => file[at].wrapping_add(1),
                    _ => random(256) as u8,
                };
            }
            checked(&file);
        }
    }
}

fn told(file: &[u8]) -> (bool, bool) {
    let Outcome::Cleaned(plan) = look(file) else {
        panic!("{:?}", look(file));
    };
    (plan.tells().place, plan.tells().camera)
}

#[test]
fn the_notes_of_a_camera_are_told_apart() {
    for wanted in [(false, false), (false, true), (true, false), (true, true)] {
        let notes = telling(wanted.0, wanted.1);
        assert_eq!(told(&jpeg(&[&exif_segment(&notes)])), wanted);
        assert_eq!(told(&png(&[&chunk(b"eXIf", &notes)])), wanted);
        let parts = [riff(b"VP8L", b"pixels"), riff(b"EXIF", &notes)];
        assert_eq!(told(&webp(&[&parts.concat()])), wanted);
    }
}

#[test]
fn a_place_in_words_is_found() {
    // The city, as Photoshop writes it.
    assert_eq!(told(&jpeg(&[&words_segment("")])), (true, false));
    let agency = segment(0xed, b"Photoshop 3.0\0 8BIM \x1c\x02\x5a\0\x06Venlo ");
    assert_eq!(told(&jpeg(&[&agency])), (true, false));
    let made = chunk(b"tEXt", b"Creation Time\0some day");
    assert_eq!(told(&png(&[&made])), (false, true));
    // Nobody can read what is packed there, so it counts.
    let packed = chunk(b"zTXt", b"Raw profile type exif\0\0packed");
    assert_eq!(told(&png(&[&packed])), (true, true));
}

#[test]
fn films_and_voices_say_when_and_where() {
    assert_eq!(told(&all()[6]), (true, true));
    assert_eq!(told(&sound(b"3gp4", b"")), (true, true));
    assert_eq!(told(&webm(false)), (false, true));
    assert_eq!(told(&heic(b"heic", b"hvc1")), (true, true));
    assert_eq!(told(&mp3(SECRET)), (true, false));
}

#[test]
fn a_comment_alone_is_nothing_to_ask_about() {
    assert_eq!(told(&all()[5]), (false, false));
    let saved = png(&[&chunk(b"tIME", &[7; 7]), &chunk(b"tEXt", b"Software\0GIMP")]);
    assert_eq!(told(&saved), (false, false));
}
