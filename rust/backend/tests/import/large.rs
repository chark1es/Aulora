//! How fast a large export moves, and that its files never fill the memory. It writes a
//! few GB, so `.github/workflows/rust-import.yml` runs it, and nothing else does.
use crate::{
    bucket::Bucket,
    content::workspace,
    export::{Root, sha256},
    files::row,
    support::KEY,
    world::{World, real},
};
use aulora_backend::{HttpClient, Outbound, Reply, Request, Sending, Unreachable};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const MIB: usize = 1024 * 1024;
const LARGEST: usize = 512 * MIB;
/// Far less than the largest file, and far more than the parts of one.
const ENOUGH: u64 = 256;

/// One very large file, and many that are only large: 2 GiB together.
fn files() -> Vec<(String, usize)> {
    let sizes = std::iter::once(LARGEST).chain(std::iter::repeat_n(64 * MIB, 24));
    let named = sizes.enumerate();
    named
        .map(|(i, size)| (format!("big{i:02}"), size))
        .collect()
}

/// The stored bytes of one file. They are made again when they are needed.
fn sealed(root: &Root, id: &str, size: usize) -> Vec<u8> {
    let mut content = vec![0; size];
    for (block, bytes) in content.chunks_mut(4096).enumerate() {
        bytes.fill((block % 251) as u8);
    }
    root.seal_file("2", &format!("u{id}"), &content)
}

/// The small workspace with these files. Never holds more than one of them.
fn write(directory: &Path) -> String {
    let root = Root::key(KEY);
    let mut export = workspace();
    for (id, size) in files() {
        let row = row(
            &root,
            &id,
            "2",
            "film.bin",
            "application/octet-stream",
            size,
        );
        export.row("files", &id, row);
    }
    export.write_with(directory, |package, manifest| {
        let small = package.objects.iter();
        let mut stored: BTreeMap<String, (String, usize)> = small
            .map(|(id, bytes)| (id.clone(), (sha256(bytes), bytes.len())))
            .collect();
        let table = package.tables.get_mut("_storage").unwrap();
        for (id, size) in files() {
            let (id, bytes) = (format!("o{id}"), sealed(&root, &id, size));
            let row = json!({
                "_id": id, "_creationTime": 1.0, "sha256": STANDARD.encode(Sha256::digest(&bytes)),
                "size": bytes.len() as f64, "contentType": "application/octet-stream",
            });
            table.extend(format!("{row}\n").into_bytes());
            stored.insert(id, (sha256(&bytes), bytes.len()));
        }
        manifest["tables"]["_storage"] = json!({
            "rows": stored.len(), "bytes": table.len(), "sha256": sha256(table),
        });
        let lines = stored.iter();
        let list: String = lines
            .map(|(id, (digest, size))| format!("{id} {digest} {size}\n"))
            .collect();
        manifest["storage"]["objects"] = stored.len().into();
        manifest["storage"]["bytes"] = stored.values().map(|(_, size)| size).sum::<usize>().into();
        manifest["storage"]["sha256"] = sha256(list.as_bytes()).into();
    });
    let path = directory.join("convex.zip");
    let archive = OpenOptions::new().read(true).write(true).open(&path);
    let mut zip = ZipWriter::new_append(archive.unwrap()).unwrap();
    // Sealed bytes don't get smaller.
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (id, size) in files() {
        zip.start_file(format!("_storage/o{id}.bin"), options)
            .unwrap();
        zip.write_all(&sealed(&root, &id, size)).unwrap();
    }
    zip.finish().unwrap();
    let mut hash = Sha256::new();
    let bytes = io::copy(&mut File::open(&path).unwrap(), &mut hash).unwrap();
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let path = directory.join("manifest.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["artifacts"]["snapshot"] = json!({
        "file": "convex.zip", "bytes": bytes, "sha256": digest,
    });
    let text = manifest.to_string();
    std::fs::write(&path, &text).unwrap();
    sha256(text.as_bytes())
}

/// The new server's storage in a folder, so that it takes no memory from the import.
struct Disk {
    folder: PathBuf,
    /// Answers whether the storage is there at all.
    empty: Bucket,
}

impl Disk {
    fn answer(&self, request: Request) -> Result<Reply, Unreachable> {
        let path = request.url.split('?').next().unwrap_or_default();
        let Some((_, name)) = path.split_once("/aulora/a/") else {
            return self.empty.answer(request);
        };
        let path = self.folder.join(name);
        let done = match request.method.as_str() {
            "PUT" if path.exists() => return Ok(reply(412, Vec::new())),
            "PUT" => std::fs::write(&path, &request.body).map(|()| Vec::new()),
            "GET" => std::fs::read(&path),
            "DELETE" => std::fs::remove_file(&path).map(|()| Vec::new()),
            _ => return Err(Unreachable),
        };
        match done {
            Ok(body) => Ok(reply(200, body)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(reply(404, Vec::new())),
            Err(_) => Err(Unreachable),
        }
    }
}

fn reply(status: u16, body: Vec<u8>) -> Reply {
    Reply {
        status,
        location: None,
        body,
    }
}

impl HttpClient for Disk {
    fn send(&self, request: Request) -> Sending<'_> {
        Box::pin(async move { self.answer(request) })
    }
}

/// The most memory since [`forget_peak`], in MiB.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let number = line.and_then(|line| line.split_whitespace().next());
    number.unwrap().parse::<u64>().unwrap() / 1024
}

fn forget_peak() {
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
}

fn tell(what: &str, bytes: usize, time: Duration) -> u64 {
    let (peak, seconds) = (peak(), time.as_secs_f64());
    let speed = bytes as f64 / 1e6 / seconds;
    println!("measured: {what}, {speed:.0} MB/s, {seconds:.0} s, at most {peak} MiB of memory");
    peak
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes 4 GB, see .github/workflows/rust-import.yml"]
async fn a_large_export_moves_within_little_memory() {
    // This one is asked for by name, so it must not pass without having run.
    let mut world = World::new().await.expect("set AULORA_TEST_DATABASE_URL");
    let digest = write(&world.directory);
    let folder = world.directory.join("bucket");
    std::fs::create_dir(&folder).unwrap();
    world.settings.outbound = Outbound::new(Arc::new(Disk {
        folder: folder.clone(),
        empty: Bucket::default(),
    }));
    let total: usize = files().iter().map(|(_, size)| size).sum();

    forget_peak();
    let started = Instant::now();
    world.import(&real(&digest)).await.unwrap();
    let importing = tell("import", total, started.elapsed());
    forget_peak();
    let started = Instant::now();
    let report = world.verify(0).await.unwrap();
    let verifying = tell("verification", total, started.elapsed());

    assert!(report.verified, "{report}");
    let parts = std::fs::read_dir(&folder).unwrap().count() as i64;
    assert_eq!(world.count("attachment_objects").await, parts);
    let kept = "attachments WHERE id LIKE 'big%' AND size = 67108864";
    assert_eq!(world.count(kept).await, 24);
    assert!(importing < ENOUGH && verifying < ENOUGH);
    world.close().await;
}
