//! Assembles what a server hands to browsers: content-addressed assets, the
//! two pages, the service worker and `headers.json`, which says what to send
//! with each. Whoever serves the client applies that file.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

const WORKER: &str = include_str!("sw.js");
const BOOT: &str = include_str!("boot.js");
const ICON: &[u8] = include_bytes!("../../../../crates/ui-gpui/assets/aulora.svg");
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
    let page = |policy: String| {
        BTreeMap::from([
            ("content-security-policy", policy),
            ("cross-origin-opener-policy", "same-origin".into()),
            ("cross-origin-resource-policy", "same-origin".into()),
            ("referrer-policy", "no-referrer".into()),
            ("x-content-type-options", "nosniff".into()),
            ("cache-control", "no-cache".into()),
            (
                "permissions-policy",
                "camera=(self), microphone=(self), display-capture=(self), geolocation=(), \
                 payment=(), usb=()"
                    .into(),
            ),
        ])
    };
    let mut guest = page(policy(""));
    // A shared computer must not keep the guest's page.
    guest.insert("cache-control", "no-store".into());
    let plain = |cache: &str| {
        BTreeMap::from([
            ("cache-control", cache.to_owned()),
            ("x-content-type-options", "nosniff".to_owned()),
            ("cross-origin-resource-policy", "same-origin".to_owned()),
        ])
    };
    BTreeMap::from([
        (
            "index.html",
            page(policy("worker-src 'self'; manifest-src 'self'")),
        ),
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
        let name = format!("{stem}.{}.{kind}", digest(body));
        fs::write(self.root.join("assets").join(&name), body)?;
        self.assets.push(name.clone());
        Ok(name)
    }

    /// Writes one entry's module and the script that starts it.
    fn entry(&mut self, name: &str, bindings: &Path) -> io::Result<(String, String)> {
        // Snippets would be extra files that these names can't cover.
        if bindings.join("snippets").exists() {
            return Err(io::Error::other(format!("{name} has inline JavaScript")));
        }
        let wasm = self.asset(name, "wasm", &fs::read(bindings.join("app_bg.wasm"))?)?;
        let script = self.asset(name, "js", &fs::read(bindings.join("app.js"))?)?;
        let boot = BOOT
            .replace("__SCRIPT__", &script)
            .replace("__WASM__", &wasm);
        let boot = self.asset(&format!("{name}-boot"), "js", boot.as_bytes())?;
        let head = format!(
            "<link rel=\"modulepreload\" href=\"/assets/{script}\" />\n    \
             <link rel=\"preload\" as=\"fetch\" type=\"application/wasm\" \
             crossorigin href=\"/assets/{wasm}\" />"
        );
        Ok((boot, head))
    }
}

fn page(title: &str, style: &str, boot: &str, head: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en" data-theme="dark">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1, interactive-widget=resizes-content" />
    <meta name="color-scheme" content="dark light" />
    <title>{title}</title>
    <link rel="icon" href="/icon.svg" type="image/svg+xml" />
    <link rel="stylesheet" href="/assets/{style}" />
    {head}
    <script type="module" src="/assets/{boot}"></script>
  </head>
  <body>
    <main class="starting" id="starting">
      <p role="status">Starting Aulora…</p>
      <noscript><p>Aulora needs JavaScript.</p></noscript>
    </main>
  </body>
</html>
"#
    )
}

fn build(app: &Path, guest: &Path, fonts: &Path, root: &Path) -> io::Result<()> {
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
    let (boot, head) = out.entry("app", app)?;
    let head = format!("{head}\n    <link rel=\"manifest\" href=\"/manifest.webmanifest\" />");
    let index = page("Aulora", &style, &boot, &head);
    fs::write(root.join("index.html"), &index)?;
    // The worker keeps only what the signed-in client needs.
    let kept: Vec<String> = out.assets.iter().map(|a| format!("/assets/{a}")).collect();
    let version = digest(index.as_bytes());
    let worker = WORKER
        .replace("__VERSION__", &version)
        .replace("__ASSETS__", &serde_json::to_string(&kept)?);
    fs::write(root.join("sw.js"), worker)?;
    let (boot, head) = out.entry("guest", guest)?;
    let guest = page("Join a call · Aulora", &style, &boot, &head);
    fs::write(root.join("guest.html"), guest)?;
    fs::write(root.join("icon.svg"), ICON)?;
    let manifest = serde_json::json!({
        "name": "Aulora", "short_name": "Aulora", "start_url": "/", "scope": "/",
        "display": "standalone", "background_color": "#17181a", "theme_color": "#17181a",
        "icons": [{"src": "/icon.svg", "sizes": "any", "type": "image/svg+xml"}],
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
    let [app, guest, root] = &args[..] else {
        return Err(io::Error::other(
            "usage: aulora-web-bundle <app bindings> <guest bindings> <output>, from rust/web",
        ));
    };
    build(app, guest, Path::new(FONTS), root)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_build_names_files_by_content_and_leaves_the_guest_out_of_the_worker() {
        let root = std::env::temp_dir().join(format!("aulora-bundle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bindings = |name: &str| {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("app.js"), format!("// {name}")).unwrap();
            fs::write(dir.join("app_bg.wasm"), name).unwrap();
            dir
        };
        let (app, guest) = (bindings("in-app"), bindings("in-guest"));
        let fonts = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../")
            .join(FONTS);
        let out = root.join("out");
        build(&app, &guest, &fonts, &out).unwrap();
        let read = |name: &str| fs::read_to_string(out.join(name)).unwrap();
        let wasm = format!("/assets/app.{}.wasm", digest(b"in-app"));
        assert!(read("index.html").contains(&wasm));
        assert!(out.join(&wasm[1..]).exists());
        let worker = read("sw.js");
        assert!(worker.contains(&wasm) && !worker.contains("/assets/guest"));
        assert!(!worker.contains("__"), "a placeholder is left");
        assert!(!read("guest.html").contains("manifest"));
        for page in ["index.html", "guest.html"] {
            assert!(!read(page).contains("<script>") && !read(page).contains("style="));
        }
        fs::create_dir(app.join("snippets")).unwrap();
        assert!(build(&app, &guest, &fonts, &out).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
