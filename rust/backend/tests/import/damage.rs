//! Every kind of doubt stops an import before its first write.
use crate::{
    content::{self, workspace},
    export::{Export, FROZEN, Package, Root, sha256},
    support::KEY,
    world::{World, real},
};
use aulora_backend::{Env, modules};
use serde_json::{Value, json};

type Edit = fn(&mut Package, &mut Value);

/// What the check says about an export. It must leave the database alone.
async fn refusal(world: &World, digest: &str) -> String {
    let result = world.import(&real(digest)).await;
    let error = result.expect_err("no refusal");
    assert!(world.untouched().await, "{error:#}");
    error.to_string()
}

fn entry(bytes: &[u8]) -> Value {
    let text = String::from_utf8_lossy(bytes);
    json!({"rows": text.lines().count(), "bytes": bytes.len(), "sha256": sha256(bytes)})
}

/// Replaces a table and what the manifest says about it, as a careful forger
/// or another version of the bridge would.
fn replace(package: &mut Package, manifest: &mut Value, table: &str, text: &str) {
    manifest["tables"][table] = entry(text.as_bytes());
    package.tables.insert(table.into(), text.into());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_kind_of_damage_is_found_before_the_first_write() {
    let Some(world) = World::new().await else {
        return;
    };
    let cases: [(&str, Edit); 22] = [
        ("isn't an export", |_, m| m["format"] = "something".into()),
        ("isn't an export", |_, m| m["formatVersion"] = 2.into()),
        ("is incomplete", |_, m| {
            m.as_object_mut().unwrap().remove("freeze");
        }),
        ("never released", |_, m| {
            m["source"]["released"] = false.into();
        }),
        ("only imports 1.12.0", |_, m| {
            m["source"]["version"] = "1.11.0".into();
        }),
        ("only imports 1.12.0", |_, m| {
            m["source"]["revision"] = "f".repeat(40).into();
        }),
        ("only imports 1.12.0", |_, m| {
            m["source"]["revision"] = Value::Null;
        }),
        ("the upgrade step memberRoles", |_, m| {
            m["migrations"]["backfills"]["memberRoles"] = false.into();
        }),
        ("the upgrade step ownerIds", |_, m| {
            let steps = m["migrations"]["backfills"].as_object_mut().unwrap();
            steps.remove("ownerIds");
        }),
        ("the upgrade step brandNew", |_, m| {
            m["migrations"]["backfills"]["brandNew"] = false.into();
        }),
        ("1 stored files are outside", |_, m| {
            m["externalObjects"] = json!([{"id": "x"}]);
        }),
        ("table roles doesn't match", |_, m| {
            m["tables"]["roles"]["sha256"] = "0".repeat(64).into();
        }),
        ("table roles doesn't match", |p, _| {
            // The last row is gone.
            let roles = p.tables.get_mut("roles").unwrap();
            let end = roles.len() - 1;
            let cut = roles[..end].iter().rposition(|b| *b == b'\n').unwrap();
            roles.truncate(cut + 1);
        }),
        ("a table roles that the manifest doesn't list", |_, m| {
            m["tables"].as_object_mut().unwrap().remove("roles");
        }),
        ("table roles is missing from the archive", |p, _| {
            p.tables.remove("roles");
        }),
        ("doesn't know the table surprises", |p, m| {
            replace(
                p,
                m,
                "surprises",
                "{\"_id\":\"s1\",\"_creationTime\":1.0}\n",
            );
        }),
        ("stored file object1 is damaged", |p, _| {
            p.objects.get_mut("object1").unwrap()[20] ^= 1;
        }),
        ("stored file object1 is missing", |p, _| {
            p.objects.clear();
        }),
        ("a stored file extra that its list", |p, _| {
            p.objects.insert("extra".into(), vec![1]);
        }),
        ("list of stored files doesn't match", |_, m| {
            m["storage"]["objects"] = 9.into();
        }),
        ("wasn't taken while the old server was frozen", |_, m| {
            m["freeze"]["frozenAt"] = (FROZEN + 1).into();
        }),
        ("sign in with \"myspace\"", |_, m| {
            m["identity"]["accounts"]["myspace"] = 3.into();
        }),
    ];
    for (expected, edit) in cases {
        let digest = workspace().write_with(&world.directory, edit);
        let said = refusal(&world, &digest).await;
        assert!(said.contains(expected), "{expected}\n{said}");
    }

    // The files themselves, after everything was right.
    let digest = workspace().write(&world.directory);
    for wrong in ["", "1234", &digest[1..], &sha256(b"another")] {
        let said = refusal(&world, wrong).await;
        assert!(said.contains("digest"), "{wrong}\n{said}");
    }
    let archive = world.directory.join("convex.zip");
    let good = std::fs::read(&archive).unwrap();
    let mut flipped = good.clone();
    flipped[good.len() / 2] ^= 1;
    for damaged in [flipped, good[..good.len() - 1].to_vec(), Vec::new()] {
        std::fs::write(&archive, damaged).unwrap();
        let said = refusal(&world, &digest).await;
        assert!(said.contains("convex.zip is damaged"), "{said}");
    }
    std::fs::remove_file(&archive).unwrap();
    let said = refusal(&world, &digest).await;
    assert!(said.contains("can't open"), "{said}");
    std::fs::remove_file(world.directory.join("manifest.json")).unwrap();
    let said = refusal(&world, &digest).await;
    assert!(said.contains("can't read"), "{said}");

    // Nothing of all that is in the way of the real one.
    workspace().write(&world.directory);
    world.import(&real(&digest.to_uppercase())).await.unwrap();
    world.close().await;
}

/// With rows it is one of the reasons above.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_table_that_nobody_knows_stops_no_move() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write_with(&world.directory, |package, manifest| {
        replace(package, manifest, "surprises", "");
    });
    let report = world.import(&real(&digest)).await.unwrap();
    assert_eq!(report.unknown, ["surprises"]);
    assert!(report.to_string().contains("doesn't know\n  surprises\n"));
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_problem_is_named_at_once() {
    let Some(mut world) = World::new().await else {
        return;
    };
    world.settings.env = Env::default();
    let digest = workspace().write_with(&world.directory, |package, manifest| {
        manifest["source"]["released"] = false.into();
        manifest["migrations"]["backfills"]["memberCount"] = false.into();
        manifest["tables"]["roles"]["sha256"] = "0".repeat(64).into();
        package.objects.clear();
    });
    let said = refusal(&world, &digest).await;
    for part in [
        "never released",
        "memberCount",
        "AULORA_ENCRYPTION_KEY isn't set",
        "BETTER_AUTH_SECRET isn't set",
        "table roles",
        "object1",
    ] {
        assert!(said.contains(part), "{part}\n{said}");
    }
    world.close().await;
}

/// Until each feature brings its importer, only a rehearsal can go on.
#[tokio::test(flavor = "multi_thread")]
async fn a_real_move_needs_every_importer() {
    let Some(world) = World::new().await else {
        return;
    };
    let missing = aulora_backend::import::missing(&modules()).unwrap();
    if missing.is_empty() {
        return;
    }
    let digest = workspace().write(&world.directory);
    let result = aulora_backend::import::run(
        &world.pool,
        &world.settings,
        modules(),
        &world.directory,
        &real(&digest),
    )
    .await;
    let said = result.unwrap_err().to_string();
    for (feature, table) in missing {
        let line = said
            .lines()
            .find(|line| line.contains(&format!("can't import {feature} yet")))
            .unwrap_or_else(|| panic!("{feature}\n{said}"));
        assert!(line.contains(table), "{table}\n{line}");
    }
    assert!(world.untouched().await);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_keys_are_found_before_the_first_write() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    let right = world.settings.env.clone();
    // 32 bytes, but others.
    let other = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
    for (name, value, expected) in [
        (
            "AULORA_ENCRYPTION_KEY",
            other,
            "the key for version 1 opens none",
        ),
        (
            "AULORA_ENCRYPTION_KEY",
            other,
            "the key for version 2 opens none",
        ),
        ("AULORA_ENCRYPTION_KEY", "short", "aren't configured"),
        (
            "AULORA_ENCRYPTION_KEY_VERSION",
            "3",
            "is 3, but the old server used 2",
        ),
        (
            "BETTER_AUTH_SECRET",
            "another secret",
            "opens none of the second factors",
        ),
        ("BETTER_AUTH_SECRET", "", "BETTER_AUTH_SECRET isn't set"),
    ] {
        world.settings.env = right.with(name, value);
        let said = refusal(&world, &digest).await;
        assert!(said.contains(expected), "{name} {expected}\n{said}");
    }
    world.settings.env = right;
    // Content under a version that the old server never registered.
    let mut export = workspace();
    export.versions.retain(|(version, _)| *version != "1");
    let digest = export.write(&world.directory);
    let said = refusal(&world, &digest).await;
    assert!(said.contains("version 1, which the old"), "{said}");
    let digest = workspace().write_with(&world.directory, |_, manifest| {
        manifest["encryption"]["requiredSecrets"] = json!(["SOMETHING_NEW"]);
    });
    let said = refusal(&world, &digest).await;
    assert!(said.contains("SOMETHING_NEW"), "{said}");
    world.close().await;
}

/// The oldest servers derived their key from `INSTANCE_SECRET`. This one has
/// sealed nothing but a file, so only the file can prove the key.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_a_key_of_its_own_moves_too() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let secret = "synthetic-instance-secret-é";
    let root = Root::instance_secret(secret);
    let mut export = Export::empty();
    content::user(&mut export, "owner", "owner@example.com", json!({}));
    content::account(&mut export, "a1", "owner", "credential", "owner");
    content::server(&mut export, &["owner"]);
    content::role(&mut export, "r0", Some("@everyone"), 0, 1);
    content::keys(&mut export);
    // More than one piece of the reader's.
    let bytes = root.seal_file("1", "upload1", &vec![7; 200_000]);
    export.objects.insert("object1".into(), bytes);
    export.row(
        "files",
        "f1",
        json!({
            "storageId": "object1", "sealedStorageId": "upload1", "uploaderId": "owner",
            "sizeBytes": 200_000.0, "keyVersion": "1",
        }),
    );
    let digest = export.write(&world.directory);
    world.settings.env = Env::new([("INSTANCE_SECRET", "another secret")]);
    let said = refusal(&world, &digest).await;
    assert!(said.contains("INSTANCE_SECRET"), "{said}");

    world.set("INSTANCE_SECRET", secret);
    let bucket = world.bucket.clone();
    bucket.configure(&mut world.settings);
    world.import(&real(&digest)).await.unwrap();
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    // Nobody said how long the log is kept, so nothing is deleted.
    let unset = "workspace WHERE settings->>'auditDays' IS NULL";
    assert_eq!(world.count(unset).await, 1);
    let noted = report.of_kind("noted").any(|note| note.id == "server1");
    assert!(noted, "{report}");
    world.serve().await.unwrap();
    world.close().await;
}

/// The key was changed just before the freeze, and has sealed nothing yet.
#[tokio::test(flavor = "multi_thread")]
async fn an_active_key_without_any_content_is_registered_as_new() {
    let Some(world) = World::new().await else {
        return;
    };
    let root = Root::key(KEY);
    let mut export = Export::empty();
    export.versions = vec![("1", "retired"), ("2", "active")];
    export.active = "2";
    content::user(
        &mut export,
        "owner",
        "owner@example.com",
        json!({"twoFactorEnabled": true}),
    );
    content::account(&mut export, "a1", "owner", "credential", "owner");
    content::factor(&mut export, "t1", "owner", json!({"verified": null}));
    content::server(&mut export, &["owner"]);
    content::role(&mut export, "r0", Some("@everyone"), 0, 1);
    content::keys(&mut export);
    export.row(
        "channels",
        "c1",
        json!({
            "kind": "text", "overrides": [], "archived": false,
            "nameCiphertext": root.seal("1", "channel.name", "", "general"),
        }),
    );
    let digest = export.write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    // Safe to repeat, although the registry has the new version by now.
    world.import(&real(&digest)).await.unwrap();
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    for expected in [
        "encryption_keys WHERE version = '2' AND status = 'active' AND key_check IS NOT NULL",
        "encryption_keys WHERE version = '1' AND status = 'retired' AND key_check IS NOT NULL",
        // Sealed under the new key.
        "factors WHERE state = 'verified' AND totp_secret LIKE 'aulora-sse-v1.2.%'",
    ] {
        assert_eq!(world.count(expected).await, 1, "{expected}");
    }
    world.close().await;
}
