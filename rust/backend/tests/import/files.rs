//! Files on messages and cards, profile pictures and the logo, with their bytes.
use crate::{
    bucket::Fault,
    content::workspace,
    export::{Export, FROZEN, Root},
    support::KEY,
    world::{Server, World, real},
};
use aulora_api::attachments::PART;
use aulora_backend::{
    import::{Interrupted, Options, Report},
    query, run_next,
};
use serde_json::{Value, json};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic picture";
const LOGO: &[u8] = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"
    viewBox="0 0 20 10"><circle cx="5" cy="5" r="4" fill="#0a7"/></svg>"##;
const NAMED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40">
    <text x="4" y="24" font-family="Corporate Sans">Ridgeline</text></svg>"#;
/// 1.x showed it. Our font doesn't have these letters, so it isn't drawn.
const WORDS: &[u8] =
    "<svg xmlns='http://www.w3.org/2000/svg'><text y='9'>山脊</text></svg>".as_bytes();

/// Width and height, if this is a PNG.
fn size(png: &[u8]) -> Option<(u32, u32)> {
    let side = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    let ours = png.starts_with(&PNG[..8]);
    ours.then(|| Some((side(16)?, side(20)?))).flatten()
}

/// A picture of this length. No two of its parts are the same.
fn picture(length: u64) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..length).map(|i| (i / 999 % 251) as u8).collect();
    bytes[..PNG.len()].copy_from_slice(PNG);
    bytes
}

/// The row of a sealed file in a channel. Its bytes are the object `o<id>`, sealed for
/// the upload `u<id>`.
pub fn row(root: &Root, id: &str, version: &str, name: &str, mime: &str, size: usize) -> Value {
    let text = |scope: &str, text: &str| root.seal(version, scope, "", text);
    json!({
        "storageId": format!("o{id}"), "sealedStorageId": format!("u{id}"), "uploaderId": "mira",
        "sizeBytes": size as f64, "keyVersion": version, "channelId": "c1",
        "nameCiphertext": text("file.name", name), "mimeCiphertext": text("file.mime", mime),
        "dimensionsCiphertext": text("file.dimensions", "2x2"),
    })
}

struct Old<'a> {
    export: &'a mut Export,
    root: Root,
}

impl Old<'_> {
    /// A sealed file with everything that 1.x could know about it.
    fn file(&mut self, id: &str, version: &str, name: &str, mime: &str, bytes: &[u8]) {
        let (object, upload) = (format!("o{id}"), format!("u{id}"));
        let sealed = self.root.seal_file(version, &upload, bytes);
        self.export.objects.insert(object.clone(), sealed);
        let row = row(&self.root, id, version, name, mime, bytes.len());
        self.export.row("files", id, row);
    }

    fn message(&mut self, id: &str, files: &[&str], extra: Value) {
        let mut row = json!({
            "channelId": "c1", "authorId": "mira", "attachmentIds": files, "mentionUserIds": [],
            "ciphertext": self.root.seal("2", "message", "c1", "look"),
        });
        let extra = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(extra);
        self.export.row("messages", id, row);
    }
}

/// The small workspace, with a file for every way in which 1.x had one.
fn with_files(photo: &[u8]) -> Export {
    let mut export = workspace();
    let root = Root::key(KEY);
    let mut old = Old {
        export: &mut export,
        root,
    };
    old.file("photo", "1", "Harbour é.png", "image/png", photo);
    old.file("page", "2", "page.png", "image/png", b"<script>");
    old.file("empty", "2", "empty.txt", "text/plain", b"");
    old.file("card", "2", "card.pdf", "application/pdf", b"%PDF-1.7");
    old.file("own", "2", "own.txt", "text/plain", b"mine");
    old.file("broken", "2", "broken.txt", "text/plain", b"unreadable");
    old.file(
        "withdrawn",
        "2",
        "withdrawn.txt",
        "text/plain",
        b"never mind",
    );
    old.message(
        "with",
        &["page", "photo", "never-there", "empty"],
        json!({}),
    );
    old.message("without", &["withdrawn"], json!({"deletedAt": 5.0}));
    old.message("torn", &["broken"], json!({}));
    let preview = old.root.seal_file("1", "uphoto:thumb", PNG);
    export.objects.insert("opreview".into(), preview);
    // 1.x couldn't open this one either. The export is what the old server had.
    let broken = export.objects.get_mut("obroken").unwrap();
    *broken.last_mut().unwrap() ^= 1;
    export.change("files", "photo", |row| {
        row["thumbnailStorageId"] = "opreview".into();
    });
    export.change("files", "card", |row| {
        row["kanbanBoardId"] = "kb1".into();
        row.as_object_mut().unwrap().remove("channelId");
    });
    export.change("files", "own", |row| {
        row["uploaderId"] = "deleted".into();
        row.as_object_mut().unwrap().remove("channelId");
    });
    for (id, bytes) in [
        ("face", PNG),
        ("sketch", LOGO),
        ("words", WORDS),
        ("logo", NAMED),
        ("unused", b"left over"),
        ("ghost", PNG),
    ] {
        export.objects.insert(id.into(), bytes.to_vec());
    }
    for (member, picture) in [
        ("m1", "sketch"),
        ("m2", "face"),
        ("m3", "words"),
        ("m5", "ghost"),
    ] {
        export.change("members", member, |row| {
            row["avatarStorageId"] = picture.into();
        });
    }
    export.change("server", "server1", |row| {
        row["logoStorageId"] = "logo".into();
    });
    export
}

fn said(report: &Report, kind: &str, id: &str, part: &str) -> bool {
    let mut notes = report.of_kind(kind);
    notes.any(|note| note.id == id && note.message.contains(part))
}

/// What someone sees of these files, each with its bytes.
async fn seen(server: &Server, user: &str, ids: &[&str]) -> Vec<(Value, Vec<u8>)> {
    let caller = server.caller(user).await;
    let found = query(
        &server.state,
        &caller,
        "attachments.get",
        json!({"ids": ids}),
    )
    .await;
    let mut seen = Vec::new();
    for file in found.unwrap().as_array().unwrap() {
        let bytes = get(server, file["url"].as_str().unwrap()).await.1;
        seen.push((file.clone(), bytes));
    }
    seen
}

async fn get(server: &Server, path: &str) -> (u16, Vec<u8>) {
    let answer = reqwest::get(format!("http://{}{path}", server.address)).await;
    let answer = answer.unwrap();
    let status = answer.status().as_u16();
    (status, answer.bytes().await.unwrap().to_vec())
}

#[tokio::test(flavor = "multi_thread")]
async fn every_file_moves_with_its_bytes_and_its_id() {
    let Some(world) = World::new().await else {
        return;
    };
    let photo_bytes = picture(PART * 5 / 2);
    let digest = with_files(&photo_bytes).write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    assert!(said(&report, "left", "unused", "nothing"), "{report}");
    assert!(said(&report, "left", "m5", "gone"), "{report}");
    assert!(said(&report, "left", "ghost", "nothing"), "{report}");
    assert!(
        said(&report, "unresolved", "with", "never-there"),
        "{report}"
    );
    assert!(said(&report, "noted", "obroken", "as in 1.x"), "{report}");
    for drawn in ["sketch", "logo"] {
        assert!(said(&report, "noted", drawn, "is a PNG now"), "{report}");
        assert!(!said(&report, "noted", drawn, "browsers"), "{report}");
    }
    assert!(
        said(&report, "noted", "logo", "a replacement font"),
        "{report}"
    );
    assert!(!said(&report, "noted", "sketch", "font"), "{report}");
    for part in ["couldn't be drawn as a PNG: it has letters", "browsers"] {
        assert!(said(&report, "noted", "words", part), "{report}");
    }
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");

    // Nothing can be read in the bucket, and no object is larger than a part.
    let keys = world.bucket.keys();
    assert_eq!(world.count("attachment_objects").await, keys.len() as i64);
    for key in &keys {
        let object = world.bucket.object(key).unwrap();
        assert!(object.len() < PART as usize + 1024, "{key}");
        for plain in [
            &b"synthetic"[..],
            b"<svg xmlns",
            b"\x89PNG\r\n",
            b"<script>",
        ] {
            assert!(!object.windows(plain.len()).any(|part| part == plain));
        }
    }

    let server = world.serve().await.unwrap();
    let files = ["photo", "page", "empty", "face", "words", "sketch"];
    let found = seen(&server, "sam", &files).await;
    let ids: Vec<&str> = found.iter().map(|f| f.0["id"].as_str().unwrap()).collect();
    assert_eq!(ids, files);
    let (photo, bytes) = &found[0];
    assert!(*bytes == photo_bytes, "{} bytes", bytes.len());
    assert_eq!(photo["name"], "Harbour é.png");
    assert_eq!(
        (&photo["mime"], &photo["dimensions"]),
        (&json!("image/png"), &json!("2x2"))
    );
    assert_eq!(photo["uploader"], "mira");
    let preview = get(&server, photo["thumbnailUrl"].as_str().unwrap()).await;
    assert_eq!(preview, (200, PNG.to_vec()));
    // What only says that it is a picture is saved and not shown, as after an upload.
    assert_eq!(found[1].0["mime"], "application/octet-stream");
    assert_eq!(found[1].1, b"<script>");
    assert!(found[2].1.is_empty());
    assert_eq!(found[3].1, PNG);
    assert_eq!(found[3].0["mime"], "image/png");
    // As before: it is there, and is saved and not shown.
    assert_eq!(found[4].1, WORDS);
    assert_eq!(found[5].0["mime"], "image/png");
    assert_eq!(size(&found[5].1), Some((512, 256)));
    let shows = "profiles WHERE (user_id, avatar) IN
        (('owner', 'sketch'), ('mira', 'face'), ('sam', 'words'))";
    assert_eq!(world.count(shows).await, 3);
    let (status, logo) = get(&server, "/v2/workspace/logo").await;
    assert_eq!((status, size(&logo)), (200, Some((1024, 512))));

    // The file of a deleted message, and someone else's own.
    let hidden = ["withdrawn", "own"];
    assert!(seen(&server, "sam", &hidden).await.is_empty());
    // Who may see a board counts, and not who uploaded the file.
    assert!(seen(&server, "mira", &["card"]).await.is_empty());
    let card = seen(&server, "sam", &["card"]).await;
    assert_eq!(card.len(), 1);
    assert_eq!(card[0].1, b"%PDF-1.7");
    let place = "attachments WHERE id = 'card' AND place = 'board' AND place_id = 'kb1'";
    assert_eq!(world.count(place).await, 1);
    // One that 1.x couldn't open is still named, and gives nothing.
    let caller = server.caller("sam").await;
    let broken = json!({"ids": ["broken"]});
    let broken = query(&server.state, &caller, "attachments.get", broken).await;
    let broken = broken.unwrap();
    assert_eq!(broken[0]["name"], "broken.txt");
    assert_eq!(
        get(&server, broken[0]["url"].as_str().unwrap()).await.0,
        404
    );
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_stops_goes_on_with_the_next_file_and_leaves_nothing_behind() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = with_files(&picture(PART + 100)).write(&world.directory);
    let mut kept: Vec<String> = Vec::new();
    let mut runs = 0;
    loop {
        let copying = runs > 0
            && world.count("import_rows WHERE source = '_storage'").await > 0
            && world
                .count("import_steps WHERE source = '_storage' AND NOT finished")
                .await
                > 0;
        // An answer that is lost now and then: the object is there, and nobody knows.
        if copying && runs % 5 == 0 {
            world.bucket.fault("PUT", Fault::Lost);
        }
        let options = Options {
            // Among the files, just before the first or just after the second commit of a
            // run. Everything else has a test of its own.
            interrupt: Some(match (copying, runs % 2) {
                (false, _) => 11,
                (true, 0) => 0,
                (true, _) => 3,
            }),
            ..real(&digest)
        };
        let result = world.import(&options).await;
        let stored: Vec<String> = sqlx::query_scalar("SELECT key FROM attachment_objects")
            .fetch_all(&world.pool)
            .await
            .unwrap();
        // What was committed is never written again.
        assert!(kept.iter().all(|key| stored.contains(key)));
        kept = stored;
        match result {
            Ok(_) => break,
            Err(e) => assert!(e.is::<Interrupted>(), "{e:#}"),
        }
        runs += 1;
    }
    let mut objects = world.bucket.keys();
    objects.sort();
    kept.sort();
    assert_eq!(objects, kept, "the bucket has what no row names");
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn verification_reads_every_byte_again() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = with_files(&picture(PART + 100)).write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    let key: String = sqlx::query_scalar(
        "SELECT key FROM attachment_parts WHERE attachment_id = 'photo' AND idx = 1",
    )
    .fetch_one(&world.pool)
    .await
    .unwrap();
    let good = world.bucket.object(&key).unwrap();
    let mut flipped = good.clone();
    flipped[good.len() / 2] ^= 1;
    world.bucket.change(&key, flipped);
    let report = world.verify(0).await.unwrap();
    assert!(!report.verified);
    assert!(said(&report, "difference", "ophoto", "changed"), "{report}");
    world.bucket.lose(&key);
    let report = world.verify(0).await.unwrap();
    assert!(
        said(&report, "difference", "ophoto", "isn't in"),
        "{report}"
    );
    world.bucket.change(&key, good);

    // What was drawn isn't in the export, and is still checked.
    let key: String =
        sqlx::query_scalar("SELECT key FROM attachment_parts WHERE attachment_id = 'logo'")
            .fetch_one(&world.pool)
            .await
            .unwrap();
    let good = world.bucket.object(&key).unwrap();
    let mut flipped = good.clone();
    flipped[good.len() / 2] ^= 1;
    world.bucket.change(&key, flipped);
    let report = world.verify(0).await.unwrap();
    assert!(said(&report, "difference", "logo", "changed"), "{report}");
    world.bucket.change(&key, good);

    let face = format!(
        "UPDATE attachments SET size = {} WHERE id = 'face'",
        PNG.len()
    );
    for (change, back, table, id) in [
        (
            "UPDATE attachments SET place_id = 'c2' WHERE id = 'photo'",
            "UPDATE attachments SET place_id = 'c1' WHERE id = 'photo'",
            "files",
            "photo",
        ),
        (
            "UPDATE attachment_uses SET position = 9 WHERE attachment_id = 'page'",
            "UPDATE attachment_uses SET position = 0 WHERE attachment_id = 'page'",
            "messages",
            "with",
        ),
        (
            "UPDATE attachments SET size = 1 WHERE id = 'face'",
            face.as_str(),
            "_storage",
            "face",
        ),
        (
            "UPDATE attachments SET size = size + 1 WHERE id = 'sketch'",
            "UPDATE attachments SET size = size - 1 WHERE id = 'sketch'",
            "_storage",
            "sketch",
        ),
        (
            "UPDATE profiles SET avatar = NULL WHERE user_id = 'mira'",
            "UPDATE profiles SET avatar = 'face' WHERE user_id = 'mira'",
            "members",
            "m2",
        ),
        (
            "UPDATE workspace SET logo = NULL",
            "UPDATE workspace SET logo = 'logo'",
            "server",
            "server1",
        ),
    ] {
        world.sql(change).await;
        let report = world.verify(0).await.unwrap();
        let mut notes = report.of_kind("difference");
        let found = notes.any(|note| note.table == table && note.id == id);
        assert!(found && !report.verified, "{change}\n{report}");
        world.sql(back).await;
    }
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pictures_that_are_shown_stay_when_the_server_cleans_up() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = with_files(PNG).write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    assert!(world.verify(0).await.unwrap().verified);
    let server = world.serve().await.unwrap();
    let before = world.bucket.keys().len();
    // Unused files go after a day, and their bytes a week later.
    for days in [2, 4, 12] {
        world.at(FROZEN + days * 24 * 60 * 60 * 1000);
        while run_next(&server.state).await.unwrap() {}
    }
    assert_eq!(world.count("attachments WHERE id = 'own'").await, 0);
    assert!(world.bucket.keys().len() < before);
    let found = seen(&server, "sam", &["face", "sketch", "words", "photo"]).await;
    let ids: Vec<&str> = found.iter().map(|f| f.0["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["face", "sketch", "words", "photo"]);
    assert_eq!(found[0].1, PNG);
    assert_eq!(size(&found[1].1), Some((512, 256)));
    let (status, logo) = get(&server, "/v2/workspace/logo").await;
    assert_eq!((status, size(&logo)), (200, Some((1024, 512))));
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_storage_nothing_is_written() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let digest = with_files(PNG).write(&world.directory);
    let right = world.settings.env.clone();
    world.set("S3_ENDPOINT_URL", "");
    let refused = world.import(&real(&digest)).await.unwrap_err().to_string();
    assert!(refused.contains("S3_ENDPOINT_URL"), "{refused}");
    world.settings.env = right;
    world.bucket.fault("GET", Fault::Down);
    let refused = world.import(&real(&digest)).await.unwrap_err().to_string();
    assert!(refused.contains("doesn't answer"), "{refused}");
    assert!(world.untouched().await);
    assert!(world.bucket.keys().is_empty());
    world.import(&real(&digest)).await.unwrap();
    world.close().await;
}

/// The bytes are looked for by these rows, so without one nobody would miss them.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_whose_stored_file_is_unknown_is_noticed() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = with_files(&picture(100)).write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    let rows = "SELECT attachment_id FROM attachment_imports ORDER BY attachment_id, variant";
    let known: Vec<String> = sqlx::query_scalar(rows)
        .fetch_all(&world.pool)
        .await
        .unwrap();
    assert!(known.len() > 3);
    world
        .sql("CREATE TABLE kept AS TABLE attachment_imports")
        .await;
    for (id, table) in [("photo", "files"), ("logo", "server"), ("face", "members")] {
        world
            .sql(&format!(
                "DELETE FROM attachment_imports WHERE attachment_id = '{id}'"
            ))
            .await;
        let report = world.verify(0).await.unwrap();
        let mut notes = report.of_kind("difference");
        assert!(
            notes.any(|note| note.table == table && note.message.contains("which stored file")),
            "{id}: {report}"
        );
        world
            .sql(&format!(
                "INSERT INTO attachment_imports SELECT * FROM kept WHERE attachment_id = '{id}'"
            ))
            .await;
    }
    assert!(world.verify(0).await.unwrap().verified);
    world.close().await;
}
