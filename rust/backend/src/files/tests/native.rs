//! Google Docs, Sheets and Slides: a list of one's own, a look, and copies. The document in
//! Google is only ever read.
use super::{
    drive::{OneConnection, connected, google, picks},
    *,
};
use crate::{attachments::tests::world_with, files::engines::blank};
use aulora_api::files::{
    AddGoogle, Conflicts, CopyGoogle, GetGoogleFiles, GoogleFile, GoogleKind, OpenGoogle,
    RefreshCopy, Refreshed, RemoveGoogle, ViewGoogle,
};
use google::Google;

const PDF: &str = "application/pdf";
const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// Gives two parts for each file, and counts how often it was asked.
#[derive(Default)]
struct Looking(std::sync::atomic::AtomicUsize);

impl Editor for Looking {
    fn edits(&self, format: Format) -> bool {
        format == Format::Docx
    }
    fn view(&self, _: Format, _: TextKind, bytes: &[u8]) -> Result<Vec<Vec<u8>>, Refusal> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let part = |text: String| {
            let holds = Content::Text(aulora_api::documents::Text {
                text: vec![text],
                ..Default::default()
            });
            serde_json::to_vec(&holds).unwrap()
        };
        Ok(vec![part(bytes.len().to_string()), part("end".into())])
    }
    fn apply(&self, _: &Change) -> Result<Changed, Refusal> {
        Err(Refusal::No("nothing can be changed".into()))
    }
}

async fn world_of(google: &Google) -> Option<World> {
    let world = world_with(&[("AULORA_DRIVE_ENDPOINT", google.origin.as_str())]).await?;
    use_grants(&world.server.state, std::sync::Arc::new(OneConnection));
    connected(&world).await;
    google.create_native("plan", None, "document", "Harbour plan");
    google.write_native("plan", 1, PDF, &pdf("one"));
    Some(world)
}

async fn added(world: &World, drive_file: &str) -> GoogleFile {
    picks(world, &[drive_file]).await;
    world.act("mira", &add(drive_file)).await.unwrap()
}

fn add(drive_file: &str) -> AddGoogle {
    AddGoogle {
        connection: id("connection"),
        drive_file: drive_file.into(),
    }
}

fn copy(world: &World, google: &GoogleFile, n: u32, format: Format) -> CopyGoogle {
    CopyGoogle {
        google: google.id.clone(),
        format,
        file: file(n),
        once: once(world, "copy"),
        place: open_channel(),
        people: vec![],
    }
}

fn refresh(world: &World, save: &str) -> RefreshCopy {
    RefreshCopy {
        file: file(1),
        once: once(world, save),
    }
}

/// Whatever was done, the document is as people in Google left it.
fn only_read(google: &Google) {
    let state = google.state();
    assert!(state.violations.is_empty(), "{:?}", state.violations);
    let wrote = state.seen.iter().find(|request| request.method != "GET");
    assert!(wrote.is_none(), "{wrote:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_of_google_documents_is_its_owner_s_alone() {
    let google = Google::start().await;
    let Some(world) = world_of(&google).await else {
        return;
    };
    google.create_native("form", None, "form", "Survey");
    google.create("file", None, &pdf("one"));
    let unpicked = world.act("mira", &add("plan")).await.unwrap_err();
    assert_eq!(unpicked.code, Code::Invalid);
    let first = added(&world, "plan").await;
    assert_eq!(
        (first.name.as_deref(), first.kind, first.connected),
        (Some("Harbour plan"), GoogleKind::Document, true)
    );
    // Added again, also by two at once, it is the same one.
    let (one, two) = (add("plan"), add("plan"));
    let (one, two) = tokio::join!(world.act("mira", &one), world.act("mira", &two));
    assert_eq!(
        (one.unwrap().id, two.unwrap().id),
        (first.id.clone(), first.id.clone())
    );
    picks(&world, &["form", "file"]).await;
    for other in ["form", "file", "../plan"] {
        let refused = world.act("mira", &add(other)).await.unwrap_err();
        assert_eq!(refused.code, Code::Invalid, "{other}");
    }
    // The name isn't readable in the database.
    let names = "SELECT count(*) FROM google_files WHERE name LIKE '%Harbour%' OR name = ''";
    assert_eq!(world.count(names).await, 0);

    let open = OpenGoogle {
        google: first.id.clone(),
    };
    let view = ViewGoogle {
        google: first.id.clone(),
        modified_at: None,
        part: 0,
    };
    for other in ["theo", "owner"] {
        let list = world.question(other, GetGoogleFiles {}).await.unwrap();
        assert!(list.is_empty(), "{other}");
        assert_eq!(
            world.act(other, &open).await.unwrap_err().code,
            Code::NotFound
        );
        assert_eq!(
            world.act(other, &view).await.unwrap_err().code,
            Code::NotFound
        );
        let mut theirs = copy(&world, &first, 1, Format::Pdf);
        theirs.place = FilePlace::Private;
        let refused = world.act(other, &theirs).await.unwrap_err();
        assert_eq!(refused.code, Code::NotFound);
        // Taking it off the list takes nothing from anybody else.
        let remove = RemoveGoogle {
            google: first.id.clone(),
        };
        world.run(other, remove).await.unwrap();
    }
    // It has another name by now, and is in the trash.
    {
        let mut state = google.state();
        let plan = state.files.get_mut("plan").unwrap();
        (plan.name, plan.trashed) = ("Old plan".into(), true);
    }
    let opened = world.act("mira", &open).await.unwrap();
    assert!(opened.trashed && opened.formats.is_empty());
    let list = world.question("mira", GetGoogleFiles {}).await.unwrap();
    assert_eq!(list[0].name.as_deref(), Some("Old plan"));
    google.state().files.get_mut("plan").unwrap().trashed = false;

    // Without the connection it stays in the list, and nothing is asked in its name.
    world.sql("DELETE FROM connections").await;
    let list = world.question("mira", GetGoogleFiles {}).await.unwrap();
    assert!(!list[0].connected);
    let before = google.state().seen.len();
    assert_eq!(
        world.act("mira", &open).await.unwrap_err().code,
        Code::Invalid
    );
    assert_eq!(google.state().seen.len(), before);
    connected(&world).await;
    let again = added(&world, "plan").await;
    assert_eq!((again.id, again.connected), (first.id, true));

    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    ctx.account_ended(&id("mira")).await.unwrap();
    ctx.commit().await.unwrap();
    assert_eq!(world.count("SELECT count(*) FROM google_files").await, 0);
    only_read(&google);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_keeps_nothing_and_starts_again_when_the_document_changes() {
    let google = Google::start().await;
    let Some(world) = world_of(&google).await else {
        return;
    };
    let looking = std::sync::Arc::new(Looking::default());
    use_editors(&world.server.state, vec![looking.clone()]);
    let asked = || looking.0.load(std::sync::atomic::Ordering::SeqCst);
    google.write_native("plan", 2, DOCX, b"12345");
    let plan = added(&world, "plan").await;
    let view = |modified_at, part| ViewGoogle {
        google: plan.id.clone(),
        modified_at,
        part,
    };
    let text = |content: Content| match content {
        Content::Text(text) => text.text.concat(),
        other => panic!("{other:?}"),
    };
    let first = world.act("mira", &view(None, 0)).await.unwrap();
    assert_eq!((first.parts, text(first.content)), (2, "5".into()));
    let at = Some(first.modified_at);
    let second = world.act("mira", &view(at, 1)).await.unwrap();
    assert_eq!(
        (second.modified_at, text(second.content)),
        (first.modified_at, "end".into())
    );
    assert_eq!((asked(), google.seen("/export").len()), (1, 1));
    let past = world.act("mira", &view(at, 2)).await.unwrap_err();
    assert_eq!(past.code, Code::Invalid);
    // A few minutes later it has changed. The answer says so by its time.
    google.write_native("plan", 3, DOCX, b"1234567");
    world.server.advance(6 * 60 * 1000);
    let third = world.act("mira", &view(at, 0)).await.unwrap();
    assert!(third.modified_at > first.modified_at);
    assert_eq!(text(third.content), "7");
    // Its owner allows no copies any more.
    google.write_native("plan", 4, DOCX, b"1");
    google.state().natives.get_mut("plan").unwrap().locked = true;
    let refused = world.act("mira", &view(None, 0)).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    assert!(refused.message.contains("owner"), "{}", refused.message);
    assert_eq!(world.count("SELECT count(*) FROM files").await, 0);
    only_read(&google);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_is_a_file_that_google_can_write_again() {
    let google = Google::start().await;
    let Some(world) = world_of(&google).await else {
        return;
    };
    let office = blank(Format::Docx).unwrap();
    google.write_native("plan", 1, DOCX, &office);
    let plan = added(&world, "plan").await;
    let wrong = world
        .act("mira", &copy(&world, &plan, 1, Format::Xlsx))
        .await;
    assert_eq!(wrong.unwrap_err().code, Code::Invalid);
    let wanted = copy(&world, &plan, 1, Format::Pdf);
    let (one, two) = tokio::join!(world.act("mira", &wanted), world.act("mira", &wanted));
    let made = one.unwrap();
    assert_eq!(two.unwrap(), made);
    let docx = world
        .act("mira", &copy(&world, &plan, 2, Format::Docx))
        .await;
    docx.unwrap();
    assert_eq!(world.read("theo", 2).await, office);

    // Who may read it learns that it is a copy, and not of what.
    let theirs = world.open("theo", 1).await.unwrap();
    assert_eq!(theirs.file.name.as_deref(), Some("Harbour plan.pdf"));
    assert!(theirs.links.is_empty());
    assert_eq!(theirs.copy_of.unwrap().google, None);
    let own = world.open("mira", 1).await.unwrap().copy_of.unwrap();
    assert_eq!(own.google.as_ref(), Some(&plan.id));
    let open = OpenGoogle {
        google: plan.id.clone(),
    };
    let opened = world.act("mira", &open).await.unwrap();
    assert_eq!(opened.copies.len(), 2);
    assert_eq!(opened.formats, [Format::Docx, Format::Pdf]);

    let unchanged = refresh(&world, "a");
    let same = world.act("mira", &unchanged).await.unwrap();
    assert!(matches!(same, Refreshed::Unchanged { .. }));
    // Changed in Google: a new version of the same file, once, however often it is asked.
    google.write_native("plan", 2, PDF, &pdf("two"));
    // The first request again, because its answer was lost: it was done, and stays so.
    let repeated = world.act("mira", &unchanged).await.unwrap();
    assert_eq!(repeated, same);
    assert_eq!(world.read("theo", 1).await, pdf("one"));
    let again = refresh(&world, "b");
    let first = world.act("mira", &again).await.unwrap();
    let Refreshed::Saved { saved } = &first else {
        panic!("{first:?}");
    };
    assert_eq!((saved.head, saved.conflict), (saved.revision, None));
    google.write_native("plan", 3, PDF, &pdf("three"));
    assert_eq!(world.act("mira", &again).await.unwrap(), first);
    assert_eq!(world.read("theo", 1).await, pdf("two"));

    // Theo may edit the file here, and still has no access to the document.
    let refused = world.act("theo", &refresh(&world, "c")).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    // Off the list, the copy stays as it is.
    let remove = RemoveGoogle {
        google: plan.id.clone(),
    };
    world.run("mira", remove).await.unwrap();
    let refused = world.act("mira", &refresh(&world, "d")).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    assert_eq!(world.read("theo", 1).await, pdf("two"));
    only_read(&google);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_changed_in_the_copy_is_never_overwritten() {
    let google = Google::start().await;
    let Some(world) = world_of(&google).await else {
        return;
    };
    let plan = added(&world, "plan").await;
    let made = world
        .act("mira", &copy(&world, &plan, 1, Format::Pdf))
        .await;
    let made = made.unwrap();
    let bytes = pdf("theo's");
    let theirs = world.save_as("theo", 1, "a", made.head, &bytes).await;
    let theirs = theirs.unwrap();
    google.write_native("plan", 2, PDF, &pdf("two"));
    let fetched = world.act("mira", &refresh(&world, "b")).await.unwrap();
    let Refreshed::Saved { saved } = fetched else {
        panic!("{fetched:?}");
    };
    assert_eq!(saved.head, theirs.head, "the copy stays as Theo left it");
    assert_eq!(world.read("vera", 1).await, pdf("theo's"));
    let waiting = Conflicts { file: file(1) };
    let waiting = world.question("mira", waiting).await.unwrap();
    assert_eq!((waiting.len(), Some(waiting[0].id)), (1, saved.conflict));
    // One question at a time.
    google.write_native("plan", 3, PDF, &pdf("three"));
    let early = world.act("mira", &refresh(&world, "c")).await.unwrap_err();
    assert_eq!(early.code, Code::Conflict);
    let decide = Resolve {
        file: file(1),
        once: once(&world, "d"),
        conflict: waiting[0].id,
        head: saved.head,
        tip: saved.revision,
        decision: Decision::Keep { side: Side::Other },
    };
    world.act("theo", &decide).await.unwrap();
    assert_eq!(world.read("vera", 1).await, pdf("two"));
    // It is what Google wrote again, so the next one goes over it without a question.
    let next = world.act("mira", &refresh(&world, "e")).await.unwrap();
    assert!(matches!(next, Refreshed::Saved { saved } if saved.conflict.is_none()));
    assert_eq!(world.read("vera", 1).await, pdf("three"));
    only_read(&google);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_servers_that_fetch_at_once_make_no_conflict() {
    let google = Google::start().await;
    let Some(world) = world_of(&google).await else {
        return;
    };
    let plan = added(&world, "plan").await;
    let made = world
        .act("mira", &copy(&world, &plan, 1, Format::Pdf))
        .await;
    made.unwrap();
    let (pool, settings) = (
        world.server.state.pool().clone(),
        world.server.state.settings().clone(),
    );
    let (_, second) = crate::start(pool, settings, crate::modules())
        .await
        .unwrap();
    use_grants(&second, std::sync::Arc::new(OneConnection));
    let (caller, _) = world.server.sign_in("mira").await;
    for (round, second_of) in [("a", 2), ("b", 3), ("c", 4)] {
        let bytes = pdf(round);
        google.write_native("plan", second_of, PDF, &bytes);
        let here = refresh(&world, &format!("{round}1"));
        let there = refresh(&world, &format!("{round}2"));
        let (one, two) = tokio::join!(
            super::super::act::Act::act(here, &world.server.state, &caller),
            super::super::act::Act::act(there, &second, &caller)
        );
        assert!(one.is_ok() || two.is_ok(), "{round}");
        assert_eq!(world.read("vera", 1).await, bytes, "{round}");
    }
    assert_eq!(world.count("SELECT count(*) FROM file_conflicts").await, 0);
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 4);
    world.server.close().await;
}
