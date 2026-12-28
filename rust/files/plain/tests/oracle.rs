//! Writes edited files to `AULORA_PLAIN_OUT` for `oracle/check.py`, which
//! shares no code with this crate.

use aulora_plain::{
    CsvEdit, CsvLimits, Grid, ImageEdit, ImageLimits, Picture, TextFile, TextLimits,
};
use rand::{Rng, SeedableRng, rngs::StdRng};
use serde_json::{Value, json};
use std::{io::Cursor, path::PathBuf};

fn put(name: &str, kind: &str, before: &[u8], after: &[u8], said: Value) {
    let root = std::env::var("AULORA_PLAIN_OUT").expect("AULORA_PLAIN_OUT");
    let folder = PathBuf::from(root).join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("before"), before).unwrap();
    std::fs::write(folder.join("after"), after).unwrap();
    let case = json!({"kind": kind, "said": said});
    std::fs::write(folder.join("case.json"), case.to_string()).unwrap();
}

fn png(image: &image::DynamicImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// Random turns and crops of random pixels, told as they were asked for.
#[test]
#[ignore = "writes cases for the oracle"]
fn pictures() {
    let mut random = StdRng::seed_from_u64(3);
    for case in 0..60 {
        let (width, height) = (random.random_range(5..40), random.random_range(5..40));
        let pixels = image::RgbImage::from_fn(width, height, |_, _| image::Rgb(random.random()));
        let before = png(&pixels.into());
        let mut picture = Picture::open(&before, ImageLimits::default()).unwrap();
        let mut said = Vec::new();
        for step in 0..4 {
            let now = picture.model();
            let edit = match random.random_range(0..3) {
                0 => ImageEdit::RotateRight,
                1 => ImageEdit::RotateLeft,
                _ => {
                    let (left, top) = (
                        random.random_range(0..now.width),
                        random.random_range(0..now.height),
                    );
                    ImageEdit::Crop {
                        left,
                        top,
                        width: random.random_range(1..=now.width - left),
                        height: random.random_range(1..=now.height - top),
                    }
                }
            };
            picture.apply(step, edit).unwrap();
            said.push(serde_json::to_value(edit).unwrap());
        }
        let after = picture.save().unwrap().bytes;
        put(
            &format!("png-{case:02}"),
            "png",
            &before,
            &after,
            said.into(),
        );
    }
}

#[test]
#[ignore = "writes cases for the oracle"]
fn tables() {
    let mut random = StdRng::seed_from_u64(5);
    let words = [
        "",
        "a",
        "b c",
        "1,5",
        "say \"hi\"",
        "two\r\nlines",
        "é",
        "=1",
    ];
    for case in 0..60 {
        let mut before = String::from("\u{feff}");
        for _ in 0..random.random_range(2..6) {
            let row: Vec<String> = (0..3)
                .map(|_| {
                    let word = words[random.random_range(0..words.len())];
                    let plain = !word.contains([',', '"', '\n']) && random.random();
                    if plain {
                        word.into()
                    } else {
                        format!("\"{}\"", word.replace('"', "\"\""))
                    }
                })
                .collect();
            before += &(row.join(",") + "\r\n");
        }
        let mut file = TextFile::open(before.as_bytes(), TextLimits::default()).unwrap();
        let grid = Grid::read(file.text(), Some(','), CsvLimits::default()).unwrap();
        let (row, column) = (
            random.random_range(0..grid.row_count()),
            random.random_range(0..3),
        );
        let edit = CsvEdit::Set {
            row,
            column,
            seen: grid.value(row, column).into(),
            value: format!("new, \"{case}\"\nline"),
        };
        file.apply_csv(1, &grid, &edit).unwrap();
        let said = serde_json::to_value(&edit).unwrap();
        let name = format!("csv-{case:02}");
        put(&name, "csv", before.as_bytes(), &file.to_bytes(), said);
    }
}
