//! The pictures have to be those of 1.x, down to the last digit.

use aulora_client_avatars::{person, svg};

/// Seeds and what Blobatar 2.7.0 draws from them: some of every shape, and a few texts that are
/// no ID.
const PICTURES: &str = include_str!("pictures.tsv");

#[test]
fn every_shape_is_drawn_as_in_1x() {
    let mut count = 0;
    for line in PICTURES.lines() {
        let (seed, picture) = line.split_once('\t').unwrap();
        assert_eq!(svg(seed), picture, "{seed:?}");
        count += 1;
    }
    assert_eq!(count, 37);
}

#[test]
fn thousands_of_people_have_the_picture_that_they_had() {
    // FNV-1a over all of them. The number is from Blobatar too.
    let mut sum = 0xcbf2_9ce4_8422_2325_u64;
    for number in 0..5_000 {
        for byte in svg(&person(&number.to_string())).bytes() {
            sum = (sum ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
    assert_eq!(sum, 0x094d_a86f_0f94_9a3b);
}

#[test]
fn a_seed_counts_the_same_however_it_is_written() {
    assert_eq!(svg(" Ridgeline "), svg("ridgeline"));
    assert_ne!(svg("ridgeline"), svg("ridgelina"));
    // An e with two dots, as one letter and as two.
    #[cfg(feature = "unicode")]
    assert_eq!(svg("ZOE\u{308}"), svg("zo\u{eb}"));
}

#[test]
fn nothing_of_a_seed_is_in_its_picture() {
    let picture = svg("\"><script>alert(1)</script>");
    assert!(!picture.contains("script") && picture.starts_with("<svg xmlns="));
}
