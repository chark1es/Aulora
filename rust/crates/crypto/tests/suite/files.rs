use crate::support::ring;
use aulora_crypto::{
    ChunkOpener, ChunkSealer, ChunkedHead, Context, Error, FileHead, Keyring, WholeHead,
    WholeOpener, WholeVerifier,
};

const CHUNK: usize = 64 * 1024;
const SEALED_CHUNK: usize = CHUNK + 16;
const MIB: usize = 1024 * 1024;

fn data(length: usize) -> Vec<u8> {
    (0..length).map(|i| (i * 31 % 251) as u8).collect()
}

fn seal(ring: &Keyring, context: &Context, plaintext: &[u8], step: usize) -> Vec<u8> {
    let mut sealed = Vec::new();
    let mut sealer = ChunkSealer::new(ring, context, &mut sealed).unwrap();
    for part in plaintext.chunks(step) {
        sealer.update(part, &mut sealed).unwrap();
    }
    sealer.finish(&mut sealed).unwrap();
    sealed
}

fn chunked(sealed: &[u8]) -> (ChunkedHead, usize) {
    match FileHead::parse(sealed).unwrap().unwrap() {
        (FileHead::Chunked(head), start) => (head, start),
        (FileHead::Whole(_), _) => panic!("1.x file"),
    }
}

/// Returns what was released together with the outcome.
fn open(
    ring: &Keyring,
    context: &Context,
    sealed: &[u8],
    step: usize,
) -> (Vec<u8>, Result<(), Error>) {
    let (head, start) = chunked(sealed);
    let mut released = Vec::new();
    let mut opener = ChunkOpener::new(ring, context, head).unwrap();
    for part in sealed[start..].chunks(step) {
        if let Err(error) = opener.update(part, &mut released) {
            // Nothing more may come out, whatever is fed next.
            let before = released.len();
            assert!(opener.update(&sealed[start..], &mut released).is_err());
            assert!(opener.finish(&mut released).is_err());
            assert_eq!(released.len(), before);
            return (released, Err(error));
        }
    }
    let result = opener.finish(&mut released);
    (released, result)
}

fn rejected(result: &Result<(), Error>) -> bool {
    matches!(result, Err(Error::Unauthentic { .. }))
}

#[tokio::test]
async fn chunked_files_round_trip_at_every_boundary() {
    let ring = ring().await;
    let context = Context::file("u1");
    for length in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 3 * CHUNK + 5] {
        let plaintext = data(length);
        for step in [1000, CHUNK, 5 * CHUNK] {
            let sealed = seal(&ring, &context, &plaintext, step);
            let chunks = length.div_ceil(CHUNK).max(1);
            let (_, start) = chunked(&sealed);
            assert_eq!(sealed.len(), start + length + 16 * chunks);
            for step in [777, SEALED_CHUNK, sealed.len()] {
                let (released, result) = open(&ring, &context, &sealed, step);
                assert_eq!(result, Ok(()), "{length}");
                assert!(released == plaintext, "{length}");
            }
            assert!(ring.open_bytes(&context, &sealed).unwrap() == plaintext);
        }
    }
}

#[tokio::test]
async fn chunked_files_reject_every_rearrangement() {
    let ring = ring().await;
    let context = Context::file("u1");
    let plaintext = data(3 * CHUNK + 5);
    let sealed = seal(&ring, &context, &plaintext, CHUNK);
    let (_, start) = chunked(&sealed);
    let chunk = |index: usize| {
        let from = start + index * SEALED_CHUNK;
        &sealed[from..sealed.len().min(from + SEALED_CHUNK)]
    };
    let join = |indexes: &[usize]| {
        let mut file = sealed[..start].to_vec();
        for index in indexes {
            file.extend_from_slice(chunk(*index));
        }
        file
    };
    assert!(join(&[0, 1, 2, 3]) == sealed);

    // The number is how many whole chunks may be released before the failure.
    for (order, released) in [
        (vec![1, 0, 2, 3], 0),
        (vec![0, 0, 1, 2, 3], 1),
        (vec![0, 2, 3], 1),
        (vec![0, 1, 3], 2),
        (vec![0, 1, 2, 3, 3], 3),
    ] {
        let (out, result) = open(&ring, &context, &join(&order), 1000);
        assert!(rejected(&result), "{order:?}: {result:?}");
        assert!(out == plaintext[..released * CHUNK], "{order:?}");
    }
    for kept in 1..=3 {
        let order: Vec<_> = (0..kept).collect();
        let (out, result) = open(&ring, &context, &join(&order), 1000);
        assert_eq!(result, Err(Error::Truncated));
        assert!(out == plaintext[..(kept - 1) * CHUNK]);
    }
    let (out, result) = open(&ring, &context, &sealed[..start], 1000);
    assert_eq!((out.len(), result), (0, Err(Error::Truncated)));
    let (_, result) = open(&ring, &context, &sealed[..sealed.len() - 1], 1000);
    assert!(rejected(&result));

    // A chunk of another file under the same key and context.
    let other = seal(&ring, &context, &plaintext, CHUNK);
    let mut mixed = sealed.clone();
    mixed[start..start + SEALED_CHUNK].copy_from_slice(&other[start..start + SEALED_CHUNK]);
    assert!(rejected(&open(&ring, &context, &mixed, 1000).1));
}

#[tokio::test]
async fn chunked_files_authenticate_header_and_context() {
    let ring = ring().await;
    let context = Context::file("u1");
    let sealed = seal(&ring, &context, &data(10), 10);
    for other in [
        Context::file("u2"),
        Context::thumbnail("u1"),
        Context::new("file.other").record("u1"),
        Context::file("u1").workspace("other"),
    ] {
        assert!(rejected(&open(&ring, &other, &sealed, 10).1), "{other:?}");
    }
    let (_, start) = chunked(&sealed);
    let header = std::str::from_utf8(&sealed[4..start]).unwrap();
    let rebuild = |header: &str| {
        let mut file = u32::try_from(header.len()).unwrap().to_be_bytes().to_vec();
        file.extend_from_slice(header.as_bytes());
        file.extend_from_slice(&sealed[start..]);
        file
    };
    assert!(rebuild(header) == sealed);
    let smaller = rebuild(&header.replace("65536", "32768"));
    assert!(rejected(&open(&ring, &context, &smaller, 10).1));
    // The same fields with other whitespace are not the same header.
    let spaced = rebuild(&header.replace(",\"c\"", ", \"c\""));
    assert!(rejected(&open(&ring, &context, &spaced, 10).1));

    let fails = |header: String| FileHead::parse(&rebuild(&header)).unwrap_err();
    assert_eq!(
        fails(header.replace("\"v\":2", "\"v\":3")),
        Error::UnknownFormat
    );
    for changed in [
        header.replace("65536", "16"),
        header.replace("65536", "999999999"),
        header.replace("AES-256-GCM", "AES-128-GCM"),
        header.replace("\"kv\":\"1\"", "\"kv\":\"\""),
        header.replace("\"s\":\"", "\"s\":\"AAAA"),
        "[]".into(),
        "{".into(),
    ] {
        assert!(matches!(fails(changed), Error::Malformed(_)));
    }
    assert!(matches!(FileHead::parse(&[0; 8]), Err(Error::Malformed(_))));
    assert!(matches!(
        FileHead::parse(&[255; 8]),
        Err(Error::Malformed(_))
    ));
    for incomplete in [0, 3, 4, start - 1] {
        assert!(FileHead::parse(&sealed[..incomplete]).unwrap().is_none());
    }
    assert!(matches!(
        ring.open_bytes(&context, &sealed[..3]),
        Err(Error::Malformed(_))
    ));
}

fn whole(sealed: &[u8]) -> (WholeHead, usize) {
    match FileHead::parse(sealed).unwrap().unwrap() {
        (FileHead::Whole(head), start) => (head, start),
        (FileHead::Chunked(_), _) => panic!("2.0 file"),
    }
}

fn verify(ring: &Keyring, context: &Context, sealed: &[u8]) -> Result<WholeOpener, Error> {
    let (head, start) = whole(sealed);
    let mut verifier = WholeVerifier::new(ring, context, &head)?;
    for part in sealed[start..].chunks(100_000) {
        verifier.update(part)?;
    }
    verifier.finish()
}

/// `seal_bytes` is checked against 1.x output by the vectors, so it stands in
/// for files that are too large to check in.
#[tokio::test]
async fn large_1x_files_stream_after_verification() {
    let ring = ring().await;
    let context = Context::file("u1");
    for length in [MIB - 1, MIB, MIB + 1, 2 * MIB + 16, 3 * MIB + 77] {
        let plaintext = data(length);
        let sealed = ring.seal_bytes(&context, &plaintext).unwrap();
        let (_, start) = whole(&sealed);
        let mut opener = verify(&ring, &context, &sealed).unwrap();
        assert_eq!(opener.plaintext_bytes(), length as u64);
        let mut out = Vec::new();
        for part in sealed[start..].chunks(33_333) {
            opener.update(part, &mut out).unwrap();
        }
        opener.finish(&mut out).unwrap();
        assert!(out == plaintext, "{length}");
    }
}

#[tokio::test]
async fn a_1x_file_that_changes_between_reads_releases_nothing_changed() {
    let ring = ring().await;
    let context = Context::file("u1");
    let plaintext = data(2 * MIB + 77);
    let sealed = ring.seal_bytes(&context, &plaintext).unwrap();
    let (_, start) = whole(&sealed);
    let mut changed = sealed.clone();
    changed[start + MIB + 5] ^= 1;
    assert!(matches!(
        verify(&ring, &context, &changed),
        Err(Error::Unauthentic { .. })
    ));

    let mut opener = verify(&ring, &context, &sealed).unwrap();
    let mut out = Vec::new();
    assert_eq!(
        opener.update(&changed[start..], &mut out),
        Err(Error::Changed)
    );
    assert!(out == plaintext[..MIB]);
    assert_eq!(opener.finish(&mut out), Err(Error::Changed));
    assert_eq!(out.len(), MIB);

    for shorter in [start, start + MIB + 16, sealed.len() - 1] {
        let mut opener = verify(&ring, &context, &sealed).unwrap();
        let mut out = Vec::new();
        opener.update(&sealed[start..shorter], &mut out).unwrap();
        assert_eq!(opener.finish(&mut out), Err(Error::Changed));
        assert!(plaintext.starts_with(&out));
    }
}

/// The importer's path from the old format to the new one.
#[tokio::test]
async fn a_1x_file_converts_to_chunks() {
    let ring = ring().await;
    let context = Context::file("u1");
    let plaintext = data(MIB + 5);
    let old = ring.seal_bytes(&context, &plaintext).unwrap();
    let (_, start) = whole(&old);
    let mut opener = verify(&ring, &context, &old).unwrap();
    let mut new = Vec::new();
    let mut sealer = ChunkSealer::new(&ring, &context, &mut new).unwrap();
    let mut clear = Vec::new();
    for part in old[start..].chunks(CHUNK) {
        opener.update(part, &mut clear).unwrap();
        sealer.update(&clear, &mut new).unwrap();
        clear.clear();
    }
    opener.finish(&mut clear).unwrap();
    sealer.update(&clear, &mut new).unwrap();
    sealer.finish(&mut new).unwrap();
    let (out, result) = open(&ring, &context, &new, CHUNK);
    assert_eq!(result, Ok(()));
    assert!(out == plaintext);
}
