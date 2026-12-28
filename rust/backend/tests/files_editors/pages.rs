//! Pages that the server draws, with the real PDFium. `AULORA_PDFIUM` names its library.
use super::{scripted::Gate, *};
use aulora_api::files::{GetPageText, GetPages, Pages, Person, Share};
use aulora_backend::examine_pages;
use image::RgbImage;
use reqwest::StatusCode;

#[path = "../../../pdf-pages/src/synthetic.rs"]
mod synthetic;
use synthetic::{hostile, report, simple};

/// The world with PDFium, if there are both a database and PDFium.
async fn drawing(env: &[(&str, &str)]) -> Option<World> {
    let library = std::env::var("AULORA_PDFIUM").unwrap_or_default();
    let mut all = vec![("PDFIUM_LIBRARY", library.as_str())];
    all.extend(env);
    let world = world(&all).await?;
    if library.is_empty() {
        // CI always has it, so nothing passes there without having run.
        assert!(std::env::var_os("CI").is_none(), "AULORA_PDFIUM isn't set");
        eprintln!("skipped: AULORA_PDFIUM isn't set");
        return None;
    }
    Some(world)
}

impl World {
    async fn pages(&self, user: &str, n: u32, revision: i64) -> Result<Pages, Failure> {
        let file = file(n);
        self.act(user, &GetPages { file, revision }).await
    }

    /// As a picture in a page of the web client asks for it: with the address alone.
    async fn page(&self, pages: &Pages, page: u32, width: u32) -> (StatusCode, String, Vec<u8>) {
        let path = format!("{}/{page}/{width}", pages.url);
        let url = format!("http://{}{path}", self.server.address);
        let answer = self.http.get(url).send().await.unwrap();
        let mime = answer.headers()["content-type"]
            .to_str()
            .unwrap()
            .to_owned();
        let status = answer.status();
        (status, mime, answer.bytes().await.unwrap().to_vec())
    }

    async fn drawn(&self, pages: &Pages, page: u32, width: u32) -> RgbImage {
        let (status, mime, bytes) = self.page(pages, page, width).await;
        assert_eq!((status, mime.as_str()), (StatusCode::OK, "image/webp"));
        image::load_from_memory(&bytes).unwrap().to_rgb8()
    }

    async fn pdf(&self, n: u32, bytes: &[u8]) -> i64 {
        self.create(n, "a.pdf", Format::Pdf, bytes).await.head
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_without_a_renderer_gets_pictures_and_text() {
    let Some(world) = drawing(&[]).await else {
        return;
    };
    let (level, said) = examine_pages(&world.server.state).await;
    // Only Linux has everything that keeps the process in.
    #[cfg(target_os = "linux")]
    assert_eq!(level, WorkerHealth::Ok, "{said}");
    assert_ne!(level, WorkerHealth::Broken, "{said}");
    // A red square in the top left corner of a page of 200 by 100 points.
    let small = world.pdf(1, &simple("")).await;
    let pages = world.pages("theo", 1, small).await.unwrap();
    assert_eq!(pages.sizes, [(200.0, 100.0)]);
    let drawn = world.drawn(&pages, 0, 300).await;
    // The next width that there is.
    assert_eq!(drawn.dimensions(), (320, 160));
    assert_eq!(drawn.get_pixel(10, 10).0, [255, 0, 0]);
    assert_eq!(drawn.get_pixel(300, 10).0, [255; 3]);
    // The same again, from memory.
    assert_eq!(world.drawn(&pages, 0, 320).await, drawn);
    assert_eq!(world.drawn(&pages, 0, 1).await.width(), 160);

    let long = world.pdf(2, &report(3)).await;
    let pages = world.pages("theo", 2, long).await.unwrap();
    assert_eq!(pages.sizes, [(595.0, 842.0); 3]);
    // Higher than one tile, and nothing is missing where two meet.
    let drawn = world.drawn(&pages, 1, 2048).await;
    assert_eq!(drawn.dimensions(), (2048, 2898));
    let dark = |y: u32| (0..2048).any(|x| drawn.get_pixel(x, y).0[0] < 128);
    assert!((0..2048).any(dark) && (2048..2898).any(dark));
    let ask = |page| GetPageText {
        file: file(2),
        revision: long,
        page,
    };
    let text = world.act("theo", &ask(1)).await.unwrap();
    assert!(text.complete && text.text.contains("Page 1, line 47"));
    assert_eq!(text.boxes.len(), text.text.chars().count());
    let first = text.text.chars().position(|c| c == 'P').unwrap();
    let [left, top, right, bottom] = text.boxes[first];
    assert!(
        (45.0..60.0).contains(&left) && right > left,
        "{left} {right}"
    );
    assert!(
        (35.0..60.0).contains(&top) && bottom > top,
        "{top} {bottom}"
    );

    // What isn't there, and what has no pages.
    for (page, width, expected) in [
        (3, 320, StatusCode::BAD_REQUEST),
        (0, 2049, StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(
            world.page(&pages, page, width).await.0,
            expected,
            "{page} {width}"
        );
    }
    let refused = world.act("theo", &ask(3)).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    let word = world.document(3, &["one"]).await;
    let refused = world.pages("theo", 3, word.head).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_breaks_its_process_breaks_nothing_else() {
    let Some(world) = drawing(&[]).await else {
        return;
    };
    let good = world.pdf(1, &simple("")).await;
    let fan = hostile()
        .into_iter()
        .find(|(name, _)| name.contains("3^28"));
    let bad = world.pdf(2, &fan.unwrap().1).await;
    let pages = world.pages("mira", 2, bad).await.unwrap();
    for _ in 0..2 {
        let (status, _, said) = world.page(&pages, 0, 320).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(String::from_utf8(said).unwrap().contains("can't be shown"));
        let pages = world.pages("mira", 1, good).await.unwrap();
        world.drawn(&pages, 0, 640).await;
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_loses_access_gets_no_more_pages() {
    let (gate, program) = Gate::new();
    let Some(world) = drawing(&[("DOCUMENT_WORKER", program.as_str())]).await else {
        return;
    };
    let theo = Person {
        user: id("theo"),
        edit: false,
    };
    let create = Create {
        file: file(1),
        once: world.once("new"),
        name: "a.pdf".into(),
        format: Format::Pdf,
        place: FilePlace::Private,
        people: vec![theo.clone()],
        upload: world.upload("mira", &simple("")).await,
    };
    let head = world.act("mira", &create).await.unwrap().head;
    let share = |people| Share {
        file: file(1),
        people,
    };
    let refused = world.pages("owner", 1, head).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
    let ask = GetPageText {
        file: file(1),
        revision: head,
        page: 0,
    };
    // The process has the file when the right to read it ends.
    gate.shut();
    let (refused, ()) = tokio::join!(world.pages("theo", 1, head), async {
        gate.reached().await;
        world.run("mira", share(Vec::new())).await;
        gate.open();
    });
    assert_eq!(refused.unwrap_err().code, Code::NotFound);

    // An address from before opens nothing either, also if the picture is still at hand.
    world.run("mira", share(vec![theo])).await;
    let pages = world.pages("theo", 1, head).await.unwrap();
    world.drawn(&pages, 0, 320).await;
    world.run("mira", share(Vec::new())).await;
    assert_eq!(world.page(&pages, 0, 320).await.0, StatusCode::NOT_FOUND);
    assert_eq!(world.page(&pages, 0, 640).await.0, StatusCode::NOT_FOUND);
    let refused = world.act("theo", &ask).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
    // Mira's go on, until she signs out.
    let pages = world.pages("mira", 1, head).await.unwrap();
    world.drawn(&pages, 0, 320).await;
    sqlx::query("UPDATE sessions SET revoked_at = 1 WHERE user_id = 'mira'")
        .execute(world.server.state.pool())
        .await
        .unwrap();
    let (status, ..) = world.page(&pages, 0, 320).await;
    assert!(status.is_client_error(), "{status}");
    world.server.close().await;
    std::fs::remove_dir_all(gate.0).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_pdfium_says_so() {
    let Some(world) = world(&[("PDFIUM_LIBRARY", "/nonexistent/libpdfium.so")]).await else {
        return;
    };
    let head = world.pdf(1, &simple("")).await;
    let refused = world.pages("mira", 1, head).await.unwrap_err();
    assert_eq!(refused.code, Code::Unavailable);
    let (level, said) = examine_pages(&world.server.state).await;
    assert_eq!(level, WorkerHealth::Warning);
    assert!(said.contains("PDFIUM_LIBRARY"));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operator_can_turn_it_off() {
    let Some(world) = drawing(&[("PDF_PREVIEWS", "false")]).await else {
        return;
    };
    let head = world.pdf(1, &simple("")).await;
    let refused = world.pages("mira", 1, head).await.unwrap_err();
    assert_eq!(refused.code, Code::Unavailable);
    let (level, said) = examine_pages(&world.server.state).await;
    assert_eq!(level, WorkerHealth::Ok);
    assert!(said.contains("PDF_PREVIEWS"));
    world.server.close().await;
}
