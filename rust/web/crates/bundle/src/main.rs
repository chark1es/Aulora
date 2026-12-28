//! Assembles what a server hands to browsers: content-addressed assets, the
//! pages, the service worker and `headers.json`, which says what to send
//! with each. Whoever serves the client applies that file.
mod licences;

use aulora_web_theme::icons::sprite;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

const WORKER: &str = include_str!("sw.js");
const BOOT: &str = include_str!("boot.js");
/// Runs beside the page, so it can't be a part of a program.
const VOICE: &str = include_str!("../../call/src/voice.js");
const COVER: &str = include_str!("../../call/src/cover.js");
const ICON: &[u8] = include_bytes!("../../../../crates/ui-gpui/assets/aulora.svg");
/// Home screens take no drawing. These are store-assets/app-store/icon, smaller.
const ICONS: [(&str, &[u8]); 3] = [
    ("180", include_bytes!("icons/icon-180.png")),
    ("192", include_bytes!("icons/icon-192.png")),
    ("512", include_bytes!("icons/icon-512.png")),
];
/// What `wasm-split-cli` writes to load the parts.
const LOADER: &str = "__wasm_split.js";
const LOADER_PATH: &str = "./__wasm_split.js";
/// Without an account and without a connection too.
const LICENCES: &str = "licences.html";
const FONTS: &str = "../crates/ui-gpui/assets/fonts";

/// `extra` is what one page needs and the other doesn't.
fn policy(extra: &str) -> String {
    [
        "default-src 'none'",
        // Wasm needs its own permission. Scripts still can't use `eval`.
        "script-src 'self' 'wasm-unsafe-eval'",
        "style-src 'self'",
        "font-src 'self'",
        "img-src 'self' blob:",
        "media-src 'self' blob:",
        "connect-src 'self'",
        extra,
        "base-uri 'none'",
        "form-action 'none'",
        "frame-ancestors 'none'",
    ]
    .iter()
    .filter(|p| !p.is_empty())
    .copied()
    .collect::<Vec<_>>()
    .join("; ")
}

type Headers = BTreeMap<&'static str, BTreeMap<&'static str, String>>;

fn headers() -> Headers {
    let page = |policy: String, screen: &str| {
        BTreeMap::from([
            ("content-security-policy", policy),
            ("cross-origin-opener-policy", "same-origin".into()),
            ("cross-origin-resource-policy", "same-origin".into()),
            ("referrer-policy", "no-referrer".into()),
            ("x-content-type-options", "nosniff".into()),
            ("cache-control", "no-cache".into()),
            (
                "permissions-policy",
                format!(
                    "camera=(self), microphone=(self), display-capture=({screen}), \
                     geolocation=(), payment=(), usb=()"
                ),
            ),
        ])
    };
    // Guests can't share their screen.
    let mut guest = page(policy(""), "");
    // A shared computer must not keep the guest's page.
    guest.insert("cache-control", "no-store".into());
    let plain = |cache: &str| {
        BTreeMap::from([
            ("cache-control", cache.to_owned()),
            ("x-content-type-options", "nosniff".to_owned()),
            ("cross-origin-resource-policy", "same-origin".to_owned()),
        ])
    };
    let index = page(policy("worker-src 'self'; manifest-src 'self'"), "self");
    BTreeMap::from([
        // It has no script. With the headers of the client, a server needs no rule for it.
        (LICENCES, index.clone()),
        ("index.html", index),
        ("guest.html", guest),
        // A stale worker would keep an old client alive.
        ("sw.js", {
            let mut worker = plain("no-cache");
            let policy = "default-src 'none'; connect-src 'self'; script-src 'self'";
            worker.insert("content-security-policy", policy.into());
            worker
        }),
        ("manifest.webmanifest", plain("no-cache")),
        ("icon.svg", plain("no-cache")),
        ("assets/", plain("public, max-age=31536000, immutable")),
    ])
}

/// Without names, relocations and other notes that a browser has no use for.
fn stripped(wasm: &[u8]) -> io::Result<Vec<u8>> {
    let bad = || io::Error::other("not a Wasm file");
    let (head, mut rest) = wasm.split_at_checked(8).ok_or_else(bad)?;
    let mut out = head.to_vec();
    while let Some((kind, body)) = rest.split_first() {
        let (mut length, mut used) = (0_usize, 0);
        loop {
            let byte = *body.get(used).ok_or_else(bad)?;
            length |= usize::from(byte & 127) << (7 * used);
            used += 1;
            if byte < 128 {
                break;
            }
            if used == 5 {
                return Err(bad());
            }
        }
        let end = 1 + used + length;
        let section = rest.get(..end).ok_or_else(bad)?;
        // Kind 0 is a custom section.
        if *kind != 0 {
            out.extend(section);
        }
        rest = &rest[end..];
    }
    Ok(out)
}

fn digest(body: &[u8]) -> String {
    let hash = Sha256::digest(body);
    hash.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

struct Output {
    root: PathBuf,
    assets: Vec<String>,
}

impl Output {
    /// Names the file after its content, so that it can be cached for good.
    fn asset(&mut self, stem: &str, kind: &str, body: &[u8]) -> io::Result<String> {
        self.named(format!("{stem}.{}.{kind}", digest(body)), body)
    }

    fn named(&mut self, name: String, body: &[u8]) -> io::Result<String> {
        fs::write(self.root.join("assets").join(&name), body)?;
        self.assets.push(name.clone());
        Ok(name)
    }

    /// A program that runs beside the page, if the build has it, and how the client finds
    /// it: by `named`.
    fn beside(&mut self, bindings: &Path, name: &str, named: &str) -> io::Result<String> {
        let file = bindings.join(format!("beside/{name}.wasm"));
        if !file.exists() {
            return Ok(String::new());
        }
        let program = self.asset(name, "wasm", &stripped(&fs::read(file)?)?)?;
        Ok(format!(
            "\n    <meta name=\"{named}\" content=\"/assets/{program}\" />"
        ))
    }

    /// Writes one entry's module and the script that starts it.
    fn entry(&mut self, name: &str, bindings: &Path) -> io::Result<(String, String)> {
        // Snippets would be extra files that these names can't cover.
        if bindings.join("snippets").exists() {
            return Err(io::Error::other(format!("{name} has inline JavaScript")));
        }
        let wasm = stripped(&fs::read(bindings.join("app_bg.wasm"))?)?;
        let wasm = self.asset(name, "wasm", &wasm)?;
        let script = fs::read_to_string(bindings.join("app.js"))?;
        let (script, loader) = if bindings.join(LOADER).exists() {
            let (script, loader) = self.parts(name, bindings, &script)?;
            (script, Some(loader))
        } else {
            (self.asset(name, "js", script.as_bytes())?, None)
        };
        let boot = BOOT
            .replace("__SCRIPT__", &script)
            .replace("__WASM__", &wasm);
        let boot = self.asset(&format!("{name}-boot"), "js", boot.as_bytes())?;
        let loader = loader.map_or(String::new(), |loader| {
            format!("<link rel=\"modulepreload\" href=\"/assets/{loader}\" />\n    ")
        });
        let head = format!(
            "{loader}<link rel=\"modulepreload\" href=\"/assets/{script}\" />\n    \
             <link rel=\"preload\" as=\"fetch\" type=\"application/wasm\" \
             crossorigin href=\"/assets/{wasm}\" />"
        );
        Ok((boot, head))
    }

    /// Writes what is loaded later, and the two scripts that belong to it. Each
    /// of those names the other, so both get the name of what they say together.
    fn parts(&mut self, name: &str, bindings: &Path, script: &str) -> io::Result<(String, String)> {
        let mut loader = fs::read_to_string(bindings.join(LOADER))?;
        let mut files: Vec<String> = vec![];
        for entry in fs::read_dir(bindings)? {
            let file = entry?.file_name().to_string_lossy().into_owned();
            if file.ends_with(".wasm") && file != "app_bg.wasm" {
                files.push(file);
            }
        }
        // The client's own are kept by its worker, and those of the guest page aren't.
        let prefix = if name == "app" {
            "part".into()
        } else {
            format!("{name}-part")
        };
        // The same build has the same list of files.
        files.sort();
        for file in files {
            let stem = file.trim_end_matches(".wasm").trim_start_matches("split_");
            let body = stripped(&fs::read(bindings.join(&file))?)?;
            let part = self.asset(&format!("{prefix}-{stem}"), "wasm", &body)?;
            loader = replaced(&loader, &format!("\"./{file}\""), &format!("\"./{part}\""))?;
        }
        let key = digest(format!("{script}{loader}").as_bytes());
        let (main, later) = (format!("{name}.{key}.js"), format!("{name}-parts.{key}.js"));
        // Only where it is imported. The same words elsewhere are the name that
        // the Wasm file has for it.
        let quote = if script.contains(&format!("from '{LOADER_PATH}'")) {
            '\''
        } else {
            '"'
        };
        let script = replaced(
            script,
            &format!("from {quote}{LOADER_PATH}{quote}"),
            &format!("from {quote}./{later}{quote}"),
        )?;
        let loader = replaced(&loader, "from \"./app.js\"", &format!("from \"./{main}\""))?;
        self.named(later.clone(), loader.as_bytes())?;
        Ok((self.named(main, script.as_bytes())?, later))
    }
}

/// Fails if there is nothing to replace, because the tools then write something
/// else than this knows.
fn replaced(text: &str, from: &str, to: &str) -> io::Result<String> {
    if text.contains(from) {
        Ok(text.replace(from, to))
    } else {
        Err(io::Error::other(format!("nothing says {from}")))
    }
}

/// The style sheet shows `late` after a while, so that it also works if no
/// script could be loaded. An empty link leads to the page itself. `icons` is the
/// drawing that every icon points into.
fn page(title: &str, style: &str, boot: &str, head: &str, icons: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en" data-theme="dark">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <meta name="color-scheme" content="dark light" />
    <title>{title}</title>
    <link rel="icon" href="/icon.svg" type="image/svg+xml" />
    <link rel="stylesheet" href="/assets/{style}" />
    {head}
    <script type="module" src="/assets/{boot}"></script>
  </head>
  <body>
    {icons}
    <main class="starting" id="starting">
      <p role="status">Starting Aulora…</p>
      <div class="late">
        <p>This is taking long. Reload the page if nothing happens.</p>
        <a class="button" href="">Reload</a>
      </div>
      <noscript><p>Aulora needs JavaScript.</p></noscript>
    </main>
  </body>
</html>
"#
    )
}

/// `licences` is what `release.py licences` wrote.
fn build(app: &Path, guest: &Path, licences: &Path, fonts: &Path, root: &Path) -> io::Result<()> {
    fs::create_dir_all(root.join("assets"))?;
    let mut out = Output {
        root: root.into(),
        assets: vec![],
    };
    let mut style = aulora_web_theme::stylesheet();
    for font in aulora_web_theme::FONTS {
        let file = format!("{font}.ttf");
        let name = out.asset(font, "ttf", &fs::read(fonts.join(&file))?)?;
        style = style.replace(&format!("fonts/{file}"), &name);
    }
    let style = out.asset("style", "css", style.as_bytes())?;
    // For members and guests, who find it by this name.
    let voice = out.asset("voice", "js", VOICE.as_bytes())?;
    let voice = format!("<meta name=\"voice\" content=\"/assets/{voice}\" />");
    let (boot, head) = out.entry("app", app)?;
    // Noise out of a voice, which guests don't have, and something in front of a room.
    let quiet = out.beside(app, "quiet", "quiet")?;
    let program = out.beside(app, "cover", "cover-program")?;
    let cover = out.asset("cover", "js", COVER.as_bytes())?;
    let cover = format!("\n    <meta name=\"cover\" content=\"/assets/{cover}\" />{program}");
    // The worker doesn't keep these. Only an installation asks for them.
    let mut icons = Output {
        root: root.into(),
        assets: vec![],
    };
    for (size, icon) in ICONS {
        icons.asset(&format!("icon-{size}"), "png", icon)?;
    }
    let [touch, small, large] = &icons.assets[..] else {
        return Err(io::Error::other("there are three icons"));
    };
    let head = format!(
        "{head}\n    {voice}{quiet}{cover}\n    \
         <link rel=\"manifest\" href=\"/manifest.webmanifest\" />\n    \
         <link rel=\"apple-touch-icon\" href=\"/assets/{touch}\" />"
    );
    let index = page("Aulora", &style, &boot, &head, &sprite());
    fs::write(root.join("index.html"), &index)?;
    // The worker keeps only what the signed-in client needs. Few people choose what runs
    // beside the page, and the browser keeps it for them.
    let is_beside = |name: &str| name.starts_with("quiet") || name.starts_with("cover");
    let kept = out.assets.iter().filter(|name| !is_beside(name));
    let mut kept: Vec<String> = kept.map(|name| format!("/assets/{name}")).collect();
    let licences = licences::page(&fs::read_to_string(licences)?, &style)?;
    fs::write(root.join(LICENCES), &licences)?;
    kept.push(format!("/{LICENCES}"));
    let version = digest(format!("{index}{licences}").as_bytes());
    let worker = WORKER
        .replace("__VERSION__", &version)
        .replace("__ASSETS__", &serde_json::to_string(&kept)?);
    fs::write(root.join("sw.js"), worker)?;
    let (boot, head) = out.entry("guest", guest)?;
    let head = format!("{head}\n    {voice}{cover}");
    let guest = page("Join a call · Aulora", &style, &boot, &head, "");
    fs::write(root.join("guest.html"), guest)?;
    fs::write(root.join("icon.svg"), ICON)?;
    let manifest = serde_json::json!({
        "name": "Aulora", "short_name": "Aulora", "start_url": "/", "scope": "/",
        "display": "standalone", "background_color": "#17181a", "theme_color": "#17181a",
        "icons": [
            {"src": "/icon.svg", "sizes": "any", "type": "image/svg+xml"},
            {"src": format!("/assets/{small}"), "sizes": "192x192", "type": "image/png"},
            {"src": format!("/assets/{large}"), "sizes": "512x512", "type": "image/png"},
            {
                "src": format!("/assets/{large}"), "sizes": "512x512", "type": "image/png",
                "purpose": "maskable",
            },
        ],
    });
    fs::write(
        root.join("manifest.webmanifest"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    fs::write(
        root.join("headers.json"),
        serde_json::to_vec_pretty(&headers())?,
    )
}

fn main() -> io::Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [app, guest, licences, root] = &args[..] else {
        return Err(io::Error::other(
            "usage: aulora-web-bundle <app bindings> <guest bindings> <licences.json> <output>, \
             from rust/web",
        ));
    };
    build(app, guest, licences, Path::new(FONTS), root)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One real section with this text, between two custom ones.
    fn wasm(text: &str) -> Vec<u8> {
        let length = u8::try_from(text.len()).unwrap();
        let mut file = b"\0asm\x01\0\0\0\0\x02\x01n".to_vec();
        file.extend([11, length]);
        file.extend(text.as_bytes());
        file.extend(b"\0\x03\x01no");
        file
    }

    #[test]
    fn a_wasm_file_loses_its_notes_and_nothing_else() {
        let found = stripped(&wasm("data")).unwrap();
        assert_eq!(found, b"\0asm\x01\0\0\0\x0b\x04data");
        assert_eq!(stripped(&found).unwrap(), found);
        for bad in [&b"\0asm"[..], b"\0asm\x01\0\0\0\x0b\x09data"] {
            assert!(stripped(bad).is_err());
        }
    }

    #[test]
    fn parts_are_found_by_scripts_that_name_each_other() {
        let root = std::env::temp_dir().join(format!("aulora-parts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bindings = root.join("in");
        fs::create_dir_all(&bindings).unwrap();
        fs::create_dir_all(root.join("assets")).unwrap();
        let write = |name: &str, body: &[u8]| fs::write(bindings.join(name), body).unwrap();
        let script = "import * as star from './__wasm_split.js'\n\
                      imports['./__wasm_split.js'] = star;";
        write("app.js", script.as_bytes());
        write("app_bg.wasm", &wasm("main"));
        write("split_admin.wasm", &wasm("admin"));
        write("chunk_3.wasm", &wasm("shared"));
        let loader = "import { initSync } from \"./app.js\";\n\
                      fetch(\"./split_admin.wasm\", \"./chunk_3.wasm\")";
        write(LOADER, loader.as_bytes());
        let mut out = Output {
            root: root.clone(),
            assets: vec![],
        };
        let (_, head) = out.entry("app", &bindings).unwrap();
        let find = |start: &str, end: &str| {
            let is = |a: &&String| a.starts_with(start) && a.ends_with(end);
            out.assets.iter().find(is).unwrap().clone()
        };
        let read = |name: &str| fs::read_to_string(root.join("assets").join(name)).unwrap();
        let (main, later) = (find("app.", ".js"), find("app-parts.", ".js"));
        assert!(head.contains(&main) && head.contains(&later));
        assert!(!head.contains("part-"), "a part must not be loaded at once");
        // The name inside the Wasm file stays.
        assert!(read(&main).contains(&format!("from './{later}'")));
        assert!(read(&main).contains("imports['./__wasm_split.js']"));
        assert!(read(&later).contains(&format!("from \"./{main}\"")));
        for part in ["part-admin.", "part-chunk_3."] {
            let part = find(part, ".wasm");
            assert!(read(&later).contains(&format!("\"./{part}\"")));
        }
        // A tool that writes something else is noticed here.
        write(LOADER, b"import x from \"./other.js\"");
        assert!(out.entry("app", &bindings).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_policy_allows_inline_code_or_another_origin() {
        for (name, headers) in headers() {
            let Some(policy) = headers.get("content-security-policy") else {
                assert!(!name.ends_with(".html"), "{name} has no policy");
                continue;
            };
            assert!(policy.starts_with("default-src 'none'"), "{name}");
            for bad in ["unsafe-inline", "'unsafe-eval'", "http", "*", "data:"] {
                assert!(!policy.contains(bad), "{name} allows {bad}");
            }
        }
    }

    #[test]
    fn only_people_with_an_account_can_share_the_screen() {
        let headers = headers();
        let allowed = |page: &str| headers[page]["permissions-policy"].clone();
        assert!(allowed("index.html").contains("display-capture=(self)"));
        assert!(allowed("guest.html").contains("display-capture=()"));
        assert!(allowed("guest.html").contains("camera=(self), microphone=(self)"));
    }

    #[test]
    fn a_build_names_files_by_content_and_leaves_the_guest_out_of_the_worker() {
        let root = std::env::temp_dir().join(format!("aulora-bundle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bindings = |name: &str| {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("app.js"), format!("// {name}")).unwrap();
            fs::write(dir.join("app_bg.wasm"), wasm(name)).unwrap();
            dir
        };
        let (app, guest) = (bindings("in-app"), bindings("in-guest"));
        let fonts = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../")
            .join(FONTS);
        let out = root.join("out");
        let list = root.join("licences.json");
        let licences = |version: &str| {
            let part = serde_json::json!({
                "name": "ring", "version": version, "license": "ISC", "texts": [0],
            });
            let data = serde_json::json!({"parts": [part], "texts": ["Copyright of ring"]});
            fs::write(&list, data.to_string()).unwrap();
            build(&app, &guest, &list, &fonts, &out).unwrap();
            fs::read_to_string(out.join("sw.js")).unwrap()
        };
        let before = licences("1");
        assert_ne!(before, licences("2"), "browsers would keep the old page");
        let has_quiet = |page: &str| {
            let page = fs::read_to_string(out.join(page)).unwrap();
            page.contains("name=\"quiet\"")
        };
        assert!(!has_quiet("index.html"));
        fs::create_dir(app.join("beside")).unwrap();
        fs::write(app.join("beside/quiet.wasm"), wasm("network")).unwrap();
        build(&app, &guest, &list, &fonts, &out).unwrap();
        assert!(has_quiet("index.html") && !has_quiet("guest.html"));
        let index = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(index.contains("name=\"cover\"") && !index.contains("cover-program"));
        fs::write(app.join("beside/cover.wasm"), wasm("finds")).unwrap();
        build(&app, &guest, &list, &fonts, &out).unwrap();
        let index = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(index.contains("name=\"cover-program\" content=\"/assets/cover."));
        let guests = fs::read_to_string(out.join("guest.html")).unwrap();
        // A guest can hide their room too.
        assert!(guests.contains("name=\"cover\"") && guests.contains("name=\"cover-program\""));
        assert!(
            !fs::read_to_string(out.join("sw.js"))
                .unwrap()
                .contains("/cover.")
        );
        let network = format!(
            "quiet.{}.wasm",
            digest(&stripped(&wasm("network")).unwrap())
        );
        assert!(out.join("assets").join(&network).exists());
        assert!(
            !fs::read_to_string(out.join("sw.js"))
                .unwrap()
                .contains(&network)
        );
        let read = |name: &str| fs::read_to_string(out.join(name)).unwrap();
        let voice = read("index.html");
        let voice = voice
            .split("<meta name=\"voice\" content=\"/")
            .nth(1)
            .unwrap();
        let voice = voice.split('"').next().unwrap();
        assert!(read(voice).contains("registerProcessor"));
        assert!(read("guest.html").contains(voice));
        assert!(
            read("sw.js").contains(voice),
            "it works without a connection too"
        );
        let kept = stripped(&wasm("in-app")).unwrap();
        let wasm = format!("/assets/app.{}.wasm", digest(&kept));
        assert!(read("index.html").contains(&wasm));
        assert!(out.join(&wasm[1..]).exists());
        assert!(read("index.html").contains("id=\"icon-chat\""));
        assert!(!read("guest.html").contains("<symbol"), "it uses none");
        let worker = read("sw.js");
        assert!(worker.contains(&wasm) && !worker.contains("/assets/guest"));
        assert!(!worker.contains("__"), "a placeholder is left");
        assert!(worker.contains("\"/licences.html\""));
        assert!(read("licences.html").contains("Copyright of ring"));
        assert!(!read("guest.html").contains("manifest"));
        for page in ["index.html", "guest.html"] {
            assert!(!read(page).contains("<script>") && !read(page).contains("style="));
            assert!(read(page).contains("<a class=\"button\" href=\"\">Reload</a>"));
        }
        fs::create_dir(app.join("snippets")).unwrap();
        assert!(build(&app, &guest, &list, &fonts, &out).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
