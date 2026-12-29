//! What a picture says before others can read it, and a copy that says nothing.
use super::*;
use aulora_api::{
    Query as _,
    files::{Content as Address, CopyClean, Delete, Finding, GetTells, Move, Person, Share, Told},
};
use aulora_backend::query;

/// Synthetic photos and films.
#[path = "../../../crates/client-clean/tests/files/mod.rs"]
mod made;

const PLACE: Finding = Finding {
    place: true,
    camera: false,
    unsure: false,
};
const NOTHING: Finding = Finding {
    place: false,
    camera: false,
    unsure: false,
};

fn checksum(bytes: &[u8]) -> u32 {
    let step = |sum: u32, byte: &u8| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg())
        })
    };
    !bytes.iter().fold(!0, step)
}

/// The two pixels, with a camera's notes that say where: 52 degrees north, and nothing else.
fn taken_somewhere() -> Vec<u8> {
    let mut notes = b"MM\0*\0\0\0\x08\0\x01".to_vec();
    // The first list only leads to that of the place, at 26.
    notes.extend(b"\x88\x25\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0");
    notes.extend(b"\0\x02");
    notes.extend(b"\0\x01\0\x02\0\0\0\x02N\0\0\0");
    notes.extend(b"\0\x02\0\x05\0\0\0\x03\0\0\0\x38\0\0\0\0");
    for (value, of) in [(52_u32, 1_u32), (5, 1), (14, 1)] {
        notes.extend(value.to_be_bytes());
        notes.extend(of.to_be_bytes());
    }
    let mut chunk = b"eXIf".to_vec();
    chunk.extend(&notes);
    // Behind the head, which ends at 33.
    let mut file = PNG[..33].to_vec();
    file.extend((notes.len() as u32).to_be_bytes());
    file.extend(&chunk);
    file.extend(checksum(&chunk).to_be_bytes());
    file.extend(&PNG[33..]);
    file
}

impl World {
    async fn tells(&self, user: &str, n: u32) -> Result<Told, Failure> {
        self.act(user, &GetTells { file: file(n) }).await
    }

    fn copy(&self, n: u32, revision: i64, to: u32, place: FilePlace) -> CopyClean {
        CopyClean {
            file: file(n),
            revision,
            copy: file(to),
            once: self.once("copy"),
            name: "Walk.png".into(),
            place,
            seen: vec![],
            people: vec![],
        }
    }

    async fn private(&self, n: u32, name: &str, format: Format, bytes: &[u8]) -> Saved {
        let create = Create {
            place: FilePlace::Private,
            file: file(n),
            once: self.once("new"),
            name: name.into(),
            format,
            people: vec![],
            upload: self.upload("mira", bytes).await,
        };
        self.act("mira", &create).await.unwrap()
    }

    async fn bytes(&self, user: &str, n: u32, revision: i64) -> Vec<u8> {
        let address = Address {
            file: file(n),
            revision,
        };
        let (caller, _) = self.server.sign_in(user).await;
        let args = serde_json::to_value(&address).unwrap();
        let answer = query(&self.server.state, &caller, Address::NAME, args).await;
        let path: String = serde_json::from_value(answer.unwrap()).unwrap();
        let url = format!("http://{}{path}", self.server.address);
        let answer = self.http.get(url).send().await.unwrap();
        assert!(answer.status().is_success());
        answer.bytes().await.unwrap().to_vec()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cleaned_copy_is_shared_and_the_original_stays() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let original = taken_somewhere();
    let first = world.private(1, "Walk.png", Format::Png, &original).await;
    let told = world.tells("mira", 1).await.unwrap();
    assert_eq!((told.revision, told.current), (first.head, PLACE));
    assert_eq!(told.older, NOTHING);
    // Whoever can't read the file doesn't learn whether it says something, or that it is there.
    let hidden = world.tells("theo", 1).await.unwrap_err();
    assert_eq!(hidden.code, Code::NotFound);

    let open = FilePlace::Channel(id("open"));
    let copy = world.copy(1, first.head, 2, open.clone());
    let stolen = world.act("theo", &copy).await.unwrap_err();
    assert_eq!(stolen.code, Code::NotFound);
    let made = world.act("mira", &copy).await.unwrap();
    let count = world.count().await;
    // The answer was lost, and it is asked again. There is still one copy.
    assert_eq!(world.act("mira", &copy).await.unwrap(), made);
    assert_eq!(world.count().await, count);

    // Theo gets the picture, and nothing in it or before it says where.
    let told = world.tells("theo", 2).await.unwrap();
    assert_eq!((told.current, told.older), (NOTHING, NOTHING));
    let shared = world.bytes("theo", 2, made.head).await;
    // 52 degrees and 5 minutes, as the notes have it.
    let degrees = b"\0\0\0\x34\0\0\0\x01\0\0\0\x05";
    let says = |bytes: &[u8]| bytes.windows(degrees.len()).any(|part| part == degrees);
    assert!(says(&original) && !says(&shared));
    assert!(
        shared.ends_with(&PNG[33..]),
        "the picture itself is the same"
    );
    assert_eq!(world.bytes("mira", 1, first.head).await, original);
    let hidden = world.tells("theo", 1).await.unwrap_err();
    assert_eq!(hidden.code, Code::NotFound);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_version_still_says_where_it_was() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let first = world
        .private(1, "Walk.png", Format::Png, &taken_somewhere())
        .await;
    // Drawn again on the server, the picture has nothing beside what is seen.
    let turned = Edits::Picture(vec![PictureEdit::RotateRight]);
    let second = world.edit("mira", 1, "turn", first.head, turned).await;
    let told = world.tells("mira", 1).await.unwrap();
    assert_eq!(told.revision, second.head);
    assert_eq!((told.current, told.older), (NOTHING, PLACE));
    // A copy has no older versions.
    let copy = world.copy(1, second.head, 2, FilePlace::Private);
    world.act("mira", &copy).await.unwrap();
    let told = world.tells("mira", 2).await.unwrap();
    assert_eq!((told.current, told.older), (NOTHING, NOTHING));
    world.server.close().await;
}

/// Somebody saves a photo with a place from another device, after the server has looked and before
/// the file is shared. It can lie beside the current version, which stays the same then.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_new_reads_a_version_that_came_after_the_look() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let first = world.private(1, "Walk.png", Format::Png, PNG).await;
    let turned = Edits::Picture(vec![PictureEdit::RotateRight]);
    let second = world.edit("mira", 1, "turn", first.head, turned).await;
    let told = world.tells("mira", 1).await.unwrap();
    assert_eq!((told.revision, told.versions), (second.head, 2));
    assert_eq!((told.current, told.older), (NOTHING, NOTHING));
    let late = Save {
        file: file(1),
        once: world.once("late"),
        base: first.head,
        upload: world.upload("mira", &taken_somewhere()).await,
    };
    let late = world.act("mira", &late).await.unwrap();
    assert!(late.conflict.is_some() && late.head == second.head);

    let theo = Person {
        user: id("theo"),
        edit: false,
    };
    let share = |looked| Share {
        file: file(1),
        seen: vec![],
        people: vec![theo.clone()],
        looked,
    };
    let into = |looked| Move {
        file: file(1),
        place: FilePlace::Channel(id("open")),
        looked,
    };
    // Also if nobody has looked at all.
    for looked in [Some(told.versions), None] {
        for refused in [
            world.refused("mira", share(looked)).await,
            world.refused("mira", into(looked)).await,
        ] {
            assert_eq!(refused.code, Code::Conflict, "{refused:?}");
        }
        assert!(world.tells("theo", 1).await.is_err());
    }
    // The next look finds it, and the person can decide.
    let told = world.tells("mira", 1).await.unwrap();
    assert_eq!((told.revision, told.versions), (second.head, 3));
    assert_eq!((told.current, told.older), (NOTHING, PLACE));
    world.run("mira", share(Some(told.versions))).await;
    assert!(world.tells("theo", 1).await.is_ok());
    // Taking access away, or changing what somebody may do, needs no look.
    let mut editor = theo.clone();
    editor.edit = true;
    let changed = Share {
        seen: vec![theo.clone()],
        people: vec![editor],
        ..share(None)
    };
    world.run("mira", changed).await;
    world.server.close().await;
}

/// The history is listed from the oldest on, and not to its end if it is very long.
#[tokio::test(flavor = "multi_thread")]
async fn the_current_version_is_looked_at_behind_any_number_of_others() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let first = world
        .private(1, "Walk.png", Format::Png, &taken_somewhere())
        .await;
    let turned = Edits::Picture(vec![PictureEdit::RotateRight]);
    let second = world.edit("mira", 1, "turn", first.head, turned).await;
    // 1,200 more that say nothing, and then the first picture again as the current one.
    for (like, count) in [(second.head, 1_200_i32), (first.head, 1)] {
        sqlx::query(
            "WITH made AS (
                INSERT INTO file_revisions
                    (file_id, author, save_id, object_key, digest, length, created_at)
                SELECT file_id, author, save_id, object_key, digest, length, created_at
                FROM file_revisions, generate_series(1, $2) WHERE id = $1
                RETURNING id, file_id, object_key
            )
            INSERT INTO file_object_refs (revision_id, file_id, object_key)
            SELECT id, file_id, object_key FROM made",
        )
        .bind(like)
        .bind(count)
        .execute(world.server.state.pool())
        .await
        .unwrap();
    }
    let head: i64 = sqlx::query_scalar(
        "UPDATE file_heads SET revision_id = (
            SELECT max(id) FROM file_revisions WHERE file_id = $1
        ) WHERE file_id = $1 RETURNING revision_id",
    )
    .bind(file(1).as_str())
    .fetch_one(world.server.state.pool())
    .await
    .unwrap();
    let told = world.tells("mira", 1).await.unwrap();
    assert_eq!((told.revision, told.current), (head, PLACE));
    // Not all of the others were seen, so nobody is told that they say nothing.
    assert!(told.older.unsure, "{told:?}");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_looked_at_is_not_passed_off_as_clean() {
    let Some(world) = world(&[]).await else {
        return;
    };
    // It begins like a picture, and nobody can say what is in the rest.
    let odd = [&PNG[..33], b"\xff\xff\xff\xffeXIf".as_slice()].concat();
    let made = world.private(1, "Odd.png", Format::Png, &odd).await;
    let told = world.tells("mira", 1).await.unwrap();
    assert!(told.current.unsure, "{told:?}");
    let copy = world.copy(1, made.head, 2, FilePlace::Private);
    let refused = world.act("mira", &copy).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    // Nobody is asked about a text, and there is no cleaned copy that would promise too much.
    let text = world
        .private(3, "Notes.txt", Format::Text, b"52.09, 5.12")
        .await;
    let told = world.tells("mira", 3).await.unwrap();
    assert!(told.current.is_empty() && told.older.is_empty());
    let copy = world.copy(3, text.head, 4, FilePlace::Private);
    let refused = world.act("mira", &copy).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_film_and_a_photo_that_nobody_can_show_say_where_they_were_taken() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let film = made::film(b"meta", made::SECRET, true, false).file;
    let photo = made::heic(b"heic", b"hvc1");
    for (n, name, format, original) in [
        (1, "Lake.mp4", Format::Film, &film),
        (3, "Lake.heic", Format::Other, &photo),
    ] {
        let saved = world.private(n, name, format, original).await;
        let told = world.tells("mira", n).await.unwrap();
        assert!(told.current.place && !told.current.unsure, "{told:?}");
        assert!(made::holds(original, made::SECRET));
        let copy = world.copy(n, saved.head, n + 1, FilePlace::Private);
        let copied = world.act("mira", &copy).await.unwrap();
        let bytes = world.bytes("mira", n + 1, copied.head).await;
        assert!(!made::holds(&bytes, made::SECRET), "{name}");
        let told = world.tells("mira", n + 1).await.unwrap();
        assert!(told.current.is_empty(), "{told:?}");
    }
    // An archive says nothing of the kind, and nobody is asked about it.
    let archive = b"PK\x05\x06 52.0907N".as_slice();
    world.private(5, "Lake.zip", Format::Other, archive).await;
    let told = world.tells("mira", 5).await.unwrap();
    assert!(told.current.is_empty() && told.older.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_needs_the_right_to_add_files_where_it_goes() {
    let Some(world) = world(&[]).await else {
        return;
    };
    sqlx::raw_sql(
        "INSERT INTO channels (id, kind, name, private, created_at)
            VALUES ('closed', 'text', '', true, 1);",
    )
    .execute(world.server.state.pool())
    .await
    .unwrap();
    let made = world
        .private(1, "Walk.png", Format::Png, &taken_somewhere())
        .await;
    let closed = FilePlace::Channel(id("closed"));
    let copy = world.copy(1, made.head, 2, closed);
    let before = world.count().await;
    world.act("mira", &copy).await.unwrap_err();
    assert_eq!(world.count().await, before);
    // A deleted file says nothing any more, not even to its owner.
    world.run("mira", Delete { file: file(1) }).await;
    let gone = world.tells("mira", 1).await.unwrap_err();
    assert_eq!(gone.code, Code::NotFound);
    world.server.close().await;
}
