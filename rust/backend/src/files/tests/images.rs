//! One picture out of a presentation, over its own address.
use super::*;
use crate::seats::STALLED;
use aulora_api::files::GetImages;

/// Has one picture in every presentation, and something that only looks like one by its name.
struct Pictures;

const PICTURE: &str = "ppt/media/harbour plan.png";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nand so on";
/// So long that no connection takes all of it before somebody reads.
const LARGE: &str = "ppt/media/large.png";
const LENGTH: usize = 16 * 1024 * 1024;

impl Editor for Pictures {
    fn edits(&self, _: Format) -> bool {
        true
    }
    fn view(&self, _: Format, _: TextKind, _: &[u8]) -> Result<Vec<Vec<u8>>, Refusal> {
        Err(Refusal::No("nobody asks for that here".into()))
    }
    fn apply(&self, _: &Change) -> Result<Changed, Refusal> {
        Err(Refusal::No("nothing can be changed".into()))
    }
    fn image(&self, format: Format, part: &str, _: &[u8]) -> Result<Vec<u8>, Refusal> {
        assert_eq!(format, Format::Pptx);
        match part {
            PICTURE => Ok(PNG.to_vec()),
            LARGE => {
                let mut large = PNG.to_vec();
                large.resize(LENGTH, 0);
                Ok(large)
            }
            "ppt/media/page.png" => Ok(b"<html><script>alert(1)</script>".to_vec()),
            _ => Err(Refusal::No("there is no such picture in the file".into())),
        }
    }
}

fn images(n: u32, revision: i64) -> GetImages {
    GetImages {
        file: file(n),
        revision,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_of_a_presentation_follows_the_rights_of_its_file() {
    let Some(world) = world().await else { return };
    use_editors(&world.server.state, vec![std::sync::Arc::new(Pictures)]);
    let bytes = crate::files::engines::blank(Format::Pptx).unwrap();
    let create = Create {
        file: file(1),
        once: once(&world, "make"),
        name: "Harbour.pptx".into(),
        format: Format::Pptx,
        place: FilePlace::Private,
        people: vec![person("theo", false)],
        upload: world.upload_own("mira", &bytes).await,
    };
    let made: Saved = world.act("mira", &create).await.unwrap();
    let own = world.act("theo", &images(1, made.revision)).await.unwrap();
    let picture = own.of(PICTURE);
    let got = world.get(&picture, None).await;
    assert_eq!((got.status, got.body.as_slice()), (200, PNG));
    assert_eq!(got.headers["content-type"], "image/png");
    assert_eq!(got.headers["x-content-type-options"], "nosniff");
    let part = world.get(&picture, Some("bytes=1-3")).await;
    assert_eq!((part.status, part.body.as_slice()), (206, &b"PNG"[..]));

    // What the file doesn't have, what isn't a picture, and a name that no part has.
    for (name, status) in [
        ("ppt/media/image9.png", 400),
        ("../../etc/passwd", 400),
        ("ppt/media/page.png", 404),
        ("x".repeat(600).as_str(), 404),
    ] {
        let got = world.get(&own.of(name), None).await;
        assert_eq!(got.status, status, "{name}");
        assert_ne!(got.headers["content-type"], "text/html", "{name}");
    }

    // Nobody else gets an address, and nobody gets one for another version or kind of file.
    let refused = world.act("vera", &images(1, made.revision)).await;
    assert_eq!(refused.unwrap_err().code, Code::NotFound);
    let refused = world.act("theo", &images(1, made.revision + 1)).await;
    assert_eq!(refused.unwrap_err().code, Code::NotFound);
    let other = world.make("mira", 2, FilePlace::Private, vec![]).await;
    let refused = world.act("mira", &images(2, other.revision)).await;
    assert_eq!(refused.unwrap_err().code, Code::Invalid);

    // An address that somebody has ends with their access.
    let nobody = Share {
        file: file(1),
        people: vec![],
    };
    world.run("mira", nobody).await.unwrap();
    assert_eq!(world.get(&picture, None).await.status, 404);
    world.server.close().await;
}

/// Each picture is in memory for as long as somebody takes it.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_takes_nothing_of_a_picture_keeps_only_their_own_places() {
    let Some(world) = world().await else { return };
    use_editors(&world.server.state, vec![std::sync::Arc::new(Pictures)]);
    let bytes = crate::files::engines::blank(Format::Pptx).unwrap();
    let create = Create {
        file: file(1),
        once: once(&world, "make"),
        name: "Harbour.pptx".into(),
        format: Format::Pptx,
        place: FilePlace::Private,
        people: vec![person("theo", false)],
        upload: world.upload_own("mira", &bytes).await,
    };
    let made: Saved = world.act("mira", &create).await.unwrap();
    let own = world.act("mira", &images(1, made.revision)).await.unwrap();
    let theirs = world.act("theo", &images(1, made.revision)).await.unwrap();
    let begun = std::time::Instant::now();
    let _stalled = stall(&world, &own.of(LARGE), IMAGES_EACH).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let got = world.get(&theirs.of(LARGE), None).await;
    assert_eq!((got.status, got.body.len()), (200, LENGTH));
    assert!(begun.elapsed() < STALLED, "it waited for the others");
    // Their own next one comes once they have lost the places.
    assert_eq!(world.get(&own.of(PICTURE), None).await.body, PNG);
    assert!(begun.elapsed() >= STALLED, "nothing kept a place");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_takes_pictures_without_an_end() {
    let Some(world) = world().await else { return };
    use_editors(&world.server.state, vec![std::sync::Arc::new(Pictures)]);
    let bytes = crate::files::engines::blank(Format::Pptx).unwrap();
    let create = Create {
        file: file(1),
        once: once(&world, "make"),
        name: "Harbour.pptx".into(),
        format: Format::Pptx,
        place: FilePlace::Private,
        people: vec![],
        upload: world.upload_own("mira", &bytes).await,
    };
    let made: Saved = world.act("mira", &create).await.unwrap();
    let own = world.act("mira", &images(1, made.revision)).await.unwrap();
    let picture = own.of(PICTURE);
    // Some places come back while this runs, so nobody knows after how many it is.
    let mut taken = 0;
    while world.get(&picture, None).await.status == 200 {
        taken += 1;
        assert!(taken < 2_000);
    }
    assert!(taken >= 120, "{taken}");
    assert_eq!(world.get(&picture, None).await.status, 429);
    world.server.close().await;
}
