//! Packages that two readers would take differently. All are synthetic.

mod common;

use aulora_files::{Actor, Error, Format};
use common::*;

const MAIN: &str = "word/document.xml";
const TYPES: &str = "<Types><Override PartName=\"/word/document.xml\" ContentType=\
    \"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>";

fn docx() -> Vec<u8> {
    office("wordprocessingml.document", MAIN, "synthetic")
}

fn find(bytes: &[u8], signature: &[u8]) -> usize {
    let found = bytes.windows(4).position(|w| w == signature);
    found.expect("signature")
}

fn add32(bytes: &mut [u8], at: usize, more: u32) {
    let value = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    bytes[at..at + 4].copy_from_slice(&(value + more).to_le_bytes());
}

async fn judge(cases: Vec<(&str, Vec<u8>, bool)>) {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let mut wrong = Vec::new();
    for (name, bytes, accepted) in cases {
        let got = offer(&env, &mira, &bytes).await;
        if got.is_none() != accepted {
            wrong.push(format!("{name}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    env.drop_database().await;
}

async fn offer(env: &Env, actor: &Actor, bytes: &[u8]) -> Option<&'static str> {
    let mut command = new_file(actor, &format!("{:032x}", rand::random::<u128>()));
    command.format = Format::Docx;
    match env.files.create(actor, command, bytes).await {
        Ok(_) => None,
        Err(Error::Invalid(why)) => Some(why),
        Err(other) => panic!("{other}"),
    }
}

/// A whole package in the archive comment, which a reader searching backwards
/// for the end record would take instead.
#[tokio::test]
async fn an_end_record_after_the_chosen_one_is_refused() {
    let mut outer = docx();
    let hidden = [&docx()[..], b"x"].concat();
    let length = outer.len();
    outer[length - 2..].copy_from_slice(&(hidden.len() as u16).to_le_bytes());
    outer.extend(hidden);
    judge(vec![("plain", docx(), true), ("hidden", outer, false)]).await;
}

/// Seen in real workbooks: the directory alone marks ASCII names as UTF-8. For
/// other names the two headers would decode differently.
#[tokio::test]
async fn the_utf8_flag_matters_only_to_names_beyond_ascii() {
    let marked = |mut bytes: Vec<u8>, nth: usize| {
        let records = bytes.windows(4).enumerate();
        let mut records = records.filter(|(_, w)| *w == b"PK\x01\x02");
        let at = records.nth(nth).expect("record").0;
        bytes[at + 9] ^= 8;
        bytes
    };
    let relationships = rels(MAIN);
    let with_name = zip(&[
        ("[Content_Types].xml", TYPES.as_bytes()),
        ("_rels/.rels", relationships.as_bytes()),
        (MAIN, b"x"),
        ("word/média.xml", b"x"),
    ]);
    // The zip writer marks the fourth name itself, so this removes the mark.
    judge(vec![
        ("ascii", marked(docx(), 0), true),
        ("beyond ascii", marked(with_name, 3), false),
    ])
    .await;
}

#[tokio::test]
async fn headers_that_disagree_without_a_descriptor_are_refused() {
    let central = find(&docx(), b"PK\x01\x02");
    let mut unpacked = docx();
    add32(&mut unpacked, central + 24, 1);
    let mut flagged = docx();
    flagged[central + 8] ^= 2;
    let mut local_size = docx();
    add32(&mut local_size, 22, 1);
    judge(vec![
        ("unpacked size", unpacked, false),
        ("flags", flagged, false),
        ("local size", local_size, false),
    ])
    .await;
}

fn with_part(name: &str, xml: &str) -> Vec<u8> {
    let relationships = rels(MAIN);
    let mut parts = [
        ("[Content_Types].xml", TYPES),
        ("_rels/.rels", relationships.as_str()),
        (MAIN, "x"),
    ];
    parts.iter_mut().find(|p| p.0 == name).unwrap().1 = xml;
    zip(&parts.map(|(name, text)| (name, text.as_bytes())))
}

#[tokio::test]
async fn each_part_read_must_be_one_complete_root() {
    let mut cases = Vec::new();
    for (name, whole) in [
        ("[Content_Types].xml", TYPES.to_owned()),
        ("_rels/.rels", rels(MAIN)),
    ] {
        let declared = format!("\u{feff}<?xml version=\"1.0\"?>\n<!-- c -->{whole}\n");
        cases.push((name, with_part(name, &declared), true));
        let unclosed = whole.rsplit_once("</").unwrap().0.to_owned();
        for broken in [
            unclosed,
            format!("{whole}{whole}"),
            format!("{whole}tail"),
            format!("lead{whole}"),
        ] {
            cases.push((name, with_part(name, &broken), false));
        }
    }
    judge(cases).await;
}

/// Bytes in front of an archive whose offsets were moved to match.
#[tokio::test]
async fn a_prefixed_archive_is_refused() {
    let plain = docx();
    let mut moved = [&b"prefix"[..], &plain].concat();
    let records: Vec<usize> = (0..moved.len() - 4)
        .filter(|&at| &moved[at..at + 4] == b"PK\x01\x02")
        .collect();
    for at in records {
        add32(&mut moved, at + 42, 6);
    }
    let end = moved.len() - 22;
    add32(&mut moved, end + 16, 6);
    judge(vec![("moved", moved, false)]).await;
}
