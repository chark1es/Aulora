//! What went wrong in this page, to look at, copy or save. It is in the settings and on the
//! page for signing in, because signing in can be what fails. Nothing is sent anywhere.
use aulora_client_log::redact;
use aulora_web_client::{Link, log};
use aulora_web_shell::{Shell, Storage};
use aulora_web_ui::{Show, TextArea};
use leptos::{prelude::*, task::spawn_local};
use std::time::Duration;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, Url};

const LOOK: Duration = Duration::from_secs(1);
const NAME: &str = "aulora-error-log.txt";

/// The entries, oldest first, without what could identify somebody.
fn entries() -> String {
    log::read(|log| {
        let mut text = match log.dropped() {
            0 => String::new(),
            count => format!("{count} older entries dropped\n"),
        };
        for entry in log.entries() {
            text.push_str(&entry.line());
            text.push('\n');
        }
        redact(&text)
    })
}

/// The browser and the state of the client. Nothing here names anybody.
fn about(shell: Shell) -> String {
    let window = window();
    let size = |value: Result<JsValue, JsValue>| value.ok().and_then(|v| v.as_f64()).unwrap_or(0.);
    let (width, height) = (size(window.inner_width()), size(window.inner_height()));
    let browser = window.navigator().user_agent().unwrap_or_default();
    let link = match shell.link().get() {
        Link::Online => "connected",
        Link::Connecting => "connecting",
        Link::Offline => "not connected",
        Link::SignedOut => "signed out",
        Link::Suspended => "another account",
    };
    let stored = match shell.storage().get() {
        Storage::Opening => "not open",
        Storage::Ready => "ready",
        Storage::MemoryOnly => "only until a reload",
        Storage::Unreadable => "not readable",
    };
    format!(
        "Aulora error log\nVersion {} on the web\nBrowser: {browser}\nPage: {} × {}\n\
         Server: {link}\nStored data: {stored}\n",
        env!("CARGO_PKG_VERSION"),
        width as u32,
        height as u32,
    )
}

/// Has the browser save a text as a file.
fn save(text: &str) -> Option<()> {
    let options = BlobPropertyBag::new();
    options.set_type("text/plain");
    let parts = js_sys::Array::of1(&JsValue::from_str(text));
    let blob = Blob::new_with_str_sequence_and_options(&parts, &options).ok()?;
    let address = Url::create_object_url_with_blob(&blob).ok()?;
    let link = document().create_element("a").ok()?;
    let link: HtmlAnchorElement = link.dyn_into().ok()?;
    link.set_href(&address);
    link.set_download(NAME);
    link.click();
    // The browser reads it after the click.
    set_timeout(
        move || {
            let _ = Url::revoke_object_url(&address);
        },
        Duration::from_secs(60),
    );
    Some(())
}

/// Only for the part: the page of a server that can't be used.
pub fn error_log(shell: Shell) -> AnyView {
    view! { <ErrorLog shell /> }.into_any()
}

#[component]
pub(crate) fn ErrorLog(shell: Shell) -> impl IntoView {
    let steps = RwSignal::new(String::new());
    let version = RwSignal::new(log::version());
    let timer = set_interval_with_handle(
        move || {
            let now = log::version();
            if version.get_untracked() != now {
                version.set(now);
            }
        },
        LOOK,
    )
    .ok();
    on_cleanup(move || {
        if let Some(timer) = timer {
            timer.clear();
        }
    });
    let found = Memo::new(move |_| {
        version.track();
        entries()
    });
    let empty = move || found.with(String::is_empty);
    let report = Memo::new(move |_| {
        let mut text = about(shell);
        let steps = steps.get();
        if !steps.trim().is_empty() {
            text.push_str(&format!("\nWhat happened:\n{}\n", redact(steps.trim())));
        }
        text.push('\n');
        found.with(|found| match found.as_str() {
            "" => text.push_str("Nothing went wrong on this page.\n"),
            found => text.push_str(found),
        });
        text
    });
    let copy = move |_| {
        let done = window().navigator().clipboard();
        let done = done.write_text(&report.get_untracked());
        spawn_local(async move {
            if JsFuture::from(done).await.is_ok() {
                shell.say("Copied");
            } else {
                shell.tell("This browser didn't allow copying.");
            }
        });
    };
    view! {
        <section class="stack" aria-label="Error log">
            <p>
                "What went wrong since this page was opened. It stays in this tab until you copy or save it, \
                 and is gone after a reload."
            </p>
            <TextArea label="What did you do, and what happened? (optional)" value=steps />
            <p class="hint">
                "This is all that is copied or saved. Addresses, links, IDs and passwords are taken out \
                 where Aulora recognizes them. Read it before you give it to anybody."
            </p>
            <pre class="source" tabindex="0" role="group" aria-label="Report">
                {move || report.get()}
            </pre>
            <div class="actions">
                <button class="button primary" type="button" on:click=copy>
                    "Copy"
                </button>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        if report.with_untracked(|report| save(report)).is_none() {
                            shell.tell("This browser couldn't save the file.");
                        }
                    }
                >
                    "Save as a file"
                </button>
                <Show when=move || !empty()>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            log::clear();
                            version.set(log::version());
                            shell.say("The error log is empty");
                        }
                    >
                        "Clear"
                    </button>
                </Show>
            </div>
        </section>
    }
}
