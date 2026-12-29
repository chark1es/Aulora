//! Pages that the server draws, with the real PDFium. `AULORA_PDFIUM` names its library.
use super::{scripted::Gate, *};
use aulora_api::{
    board::CreateBoard,
    chat::{Delete as DeleteMessage, Mentions, SendMessage},
    files::{GetPageText, GetPages, PageSource, PageText, Pages, Person, Share},
};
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

fn version(n: u32, revision: i64) -> PageSource {
    PageSource::File {
        file: file(n),
        revision,
    }
}

impl World {
    async fn pages(&self, user: &str, n: u32, revision: i64) -> Result<Pages, Failure> {
        let of = version(n, revision);
        self.act(user, &GetPages { of }).await
    }

    async fn attached(&self, user: &str, attachment: &Id) -> Result<Pages, Failure> {
        let of = PageSource::Attachment {
            attachment: attachment.clone(),
        };
        self.act(user, &GetPages { of }).await
    }

    async fn attached_text(&self, user: &str, attachment: &Id) -> Result<PageText, Failure> {
        let of = PageSource::Attachment {
            attachment: attachment.clone(),
        };
        self.act(user, &GetPageText { of, page: 0 }).await
    }

    /// Mira's message in the channel, with this file.
    async fn send(&self, attachment: &Id) -> Id {
        let message = SendMessage {
            channel: id("open"),
            body: "Look".into(),
            thread: None,
            reply_to: None,
            attachments: vec![attachment.clone()],
            mentions: Mentions::default(),
        };
        self.run("mira", message).await.id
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

/// There is room for one process with a PDF and one engine, or for two engines. A PDF stays open
/// for a minute after its last page, and nobody waits that long for its memory.
#[tokio::test(flavor = "multi_thread")]
async fn drawing_and_editing_share_the_memory_of_a_small_server() {
    let Some(world) = drawing(&[("DOCUMENT_MEMORY_MB", "520")]).await else {
        return;
    };
    let head = world.pdf(1, &simple("")).await;
    let pages = world.pages("theo", 1, head).await.unwrap();
    let begun = std::time::Instant::now();
    for (round, widths) in [(0, [160, 320]), (1, [640, 960])] {
        let _ = world.drawn(&pages, 0, widths[0]).await;
        let (one, two, _) = tokio::join!(
            world.document(10 + 2 * round, &["one"]),
            world.document(11 + 2 * round, &["two"]),
            world.drawn(&pages, 0, widths[1])
        );
        assert_eq!(world.paragraphs(10 + 2 * round, one.head).await, ["one"]);
        assert_eq!(world.paragraphs(11 + 2 * round, two.head).await, ["two"]);
    }
    assert!(begun.elapsed() < std::time::Duration::from_secs(50));
    world.server.close().await;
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
        of: version(2, long),
        page,
    };
    let text = world.act("theo", &ask(1)).await.unwrap();
    assert!(text.complete && !text.missing && text.text.contains("Page 1, line 47"));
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
async fn one_person_never_has_every_process() {
    let (gate, program) = Gate::new();
    let Some(world) = drawing(&[("DOCUMENT_WORKER", program.as_str())]).await else {
        return;
    };
    let first = world.pdf(1, &simple("")).await;
    let second = world.pdf(2, &simple("")).await;
    let theirs = world.pdf(3, &simple("")).await;
    let pages = world.pages("theo", 3, theirs).await.unwrap();
    // Two files of Mira's take their time.
    gate.shut();
    let (one, two, ()) = tokio::join!(
        world.pages("mira", 1, first),
        world.pages("mira", 2, second),
        async {
            gate.reached().await;
            // The other one has taken what it could get by then.
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let drawn = world.drawn(&pages, 0, 640);
            let drawn = tokio::time::timeout(std::time::Duration::from_secs(10), drawn);
            drawn.await.expect("it waited for Mira's files");
            gate.open();
        }
    );
    assert!(one.is_ok() && two.is_ok());
    world.server.close().await;
    std::fs::remove_dir_all(gate.0).unwrap();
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
    let share = |seen, people| Share {
        file: file(1),
        seen,
        people,
        looked: None,
    };
    let only = || vec![theo.clone()];
    let refused = world.pages("owner", 1, head).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
    let ask = GetPageText {
        of: version(1, head),
        page: 0,
    };
    // The process has the file when the right to read it ends.
    gate.shut();
    let (refused, ()) = tokio::join!(world.pages("theo", 1, head), async {
        gate.reached().await;
        world.run("mira", share(only(), Vec::new())).await;
        gate.open();
    });
    assert_eq!(refused.unwrap_err().code, Code::NotFound);

    // An address from before opens nothing either, also if the picture is still at hand.
    world.run("mira", share(Vec::new(), only())).await;
    let pages = world.pages("theo", 1, head).await.unwrap();
    world.drawn(&pages, 0, 320).await;
    world.run("mira", share(only(), Vec::new())).await;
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

#[tokio::test(flavor = "multi_thread")]
async fn a_pdf_in_a_message_has_pages_until_it_is_deleted() {
    let (gate, program) = Gate::new();
    let Some(world) = drawing(&[("DOCUMENT_WORKER", program.as_str())]).await else {
        return;
    };
    let sent = world.upload("mira", &simple("")).await;
    // Before it is sent it is only hers.
    let refused = world.attached("theo", &sent).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
    assert!(world.attached("mira", &sent).await.is_ok());

    let message = world.send(&sent).await;
    let pages = world.attached("theo", &sent).await.unwrap();
    assert_eq!(pages.sizes, [(200.0, 100.0)]);
    let drawn = world.drawn(&pages, 0, 320).await;
    assert_eq!(drawn.get_pixel(10, 10).0, [255, 0, 0]);
    let text = world.attached_text("theo", &sent).await.unwrap();
    assert!(text.text.contains("Hi you") && !text.missing);

    // While its pages are open: neither those at hand nor new ones, nor the text.
    world.run("mira", DeleteMessage { message }).await;
    assert_eq!(world.page(&pages, 0, 320).await.0, StatusCode::NOT_FOUND);
    assert_eq!(world.page(&pages, 0, 640).await.0, StatusCode::NOT_FOUND);
    let refused = world.attached_text("theo", &sent).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
    // It is only hers again.
    assert!(world.attached("mira", &sent).await.is_ok());

    // In the very moment that the process reads it.
    let sent = world.upload("mira", &simple("")).await;
    let message = world.send(&sent).await;
    gate.shut();
    let (refused, ()) = tokio::join!(world.attached("theo", &sent), async {
        gate.reached().await;
        world.run("mira", DeleteMessage { message }).await;
        gate.open();
    });
    assert_eq!(refused.unwrap_err().code, Code::NotFound);

    // And whoever may not see the channel any more.
    let sent = world.upload("mira", &simple("")).await;
    world.send(&sent).await;
    let pages = world.attached("theo", &sent).await.unwrap();
    world.drawn(&pages, 0, 320).await;
    sqlx::query("UPDATE channels SET private = true WHERE id = 'open'")
        .execute(world.server.state.pool())
        .await
        .unwrap();
    assert_eq!(world.page(&pages, 0, 320).await.0, StatusCode::NOT_FOUND);
    let refused = world.attached("theo", &sent).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
    world.server.close().await;
    std::fs::remove_dir_all(gate.0).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_pdf_has_pages_and_cards_carry_some_too() {
    let Some(world) = drawing(&[]).await else {
        return;
    };
    // By what it is, and not by its name or by what the uploader said.
    let picture = world.upload("mira", PNG).await;
    world.send(&picture).await;
    let refused = world.attached("theo", &picture).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    let refused = world.attached("theo", &id("nowhere")).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound);

    sqlx::query("UPDATE workspace SET settings = '{\"addons\":[\"kanban\"]}'")
        .execute(world.server.state.pool())
        .await
        .unwrap();
    let board = CreateBoard {
        name: "Trail".into(),
        private: true,
        members: Vec::new(),
    };
    let board = world.run("owner", board).await;
    let place = Place::Board(board);
    let on_card = world.upload_to("owner", place, &simple("")).await;
    let pages = world.attached("owner", &on_card).await.unwrap();
    world.drawn(&pages, 0, 320).await;
    let refused = world.attached("theo", &on_card).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn turned_off_it_is_off_for_messages_too() {
    let Some(world) = drawing(&[("PDF_PREVIEWS", "false")]).await else {
        return;
    };
    let sent = world.upload("mira", &simple("")).await;
    world.send(&sent).await;
    let refused = world.attached("theo", &sent).await.unwrap_err();
    assert_eq!(refused.code, Code::Unavailable);
    world.server.close().await;
}
