//! Holds the network to what MediaPipe itself found in the same pictures. `data/record.py`
//! wrote both, and says where the pictures are from.
use aulora_person::{Finder, SIZE};

const PICTURES: [(&str, &[u8], &[u8]); 4] = [
    (
        "a drawn figure",
        include_bytes!("pictures/figure.rgb"),
        include_bytes!("pictures/figure.mask"),
    ),
    (
        "one face, close",
        include_bytes!("pictures/gogh.rgb"),
        include_bytes!("pictures/gogh.mask"),
    ),
    (
        "two people",
        include_bytes!("pictures/holbein.rgb"),
        include_bytes!("pictures/holbein.mask"),
    ),
    (
        "one person before a landscape",
        include_bytes!("pictures/leonardo.rgb"),
        include_bytes!("pictures/leonardo.mask"),
    ),
];

/// Sums in another order end in other last digits, which can round to the next step.
const FURTHEST: u8 = 1;
/// So few pixels of a picture may be that one step away.
const MOST: usize = SIZE / 1000;

#[test]
fn every_mask_is_that_of_the_original() {
    let finder = Finder::default();
    for (name, picture, original) in PICTURES {
        let mut mask = vec![0; SIZE];
        assert!(finder.find(picture, &mut mask), "{name}");
        let pairs = mask.iter().zip(original);
        let off: Vec<u8> = pairs.map(|(ours, theirs)| ours.abs_diff(*theirs)).collect();
        let furthest = off.iter().max().copied().unwrap_or_default();
        let different = off.iter().filter(|off| **off > 0).count();
        println!("{name}: {different} pixels differ, by {furthest} of 255 at most");
        assert!(
            furthest <= FURTHEST,
            "{name}: a pixel is {furthest} steps off"
        );
        assert!(different <= MOST, "{name}: {different} pixels differ");
        // A mask that says the same everywhere would be easy to get right.
        let sure = original.iter().filter(|value| **value > 191).count();
        assert!((SIZE / 10..SIZE * 9 / 10).contains(&sure), "{name}: {sure}");
    }
}

#[test]
fn a_picture_of_another_size_changes_nothing() {
    let finder = Finder::default();
    let mut mask = vec![7; SIZE];
    assert!(!finder.find(&[0; 3], &mut mask));
    assert!(mask.iter().all(|value| *value == 7));
    assert!(!finder.find(PICTURES[0].1, &mut mask[1..]));
}
