//! Drives the client's parts from browser tests, without any view. It is never
//! part of a release.
#![cfg(target_family = "wasm")]
use aulora_api::{Command, Id};
use aulora_storage::{
    Account, Change, Collection, DraftSave, Edge, Record, Saved, SearchText, Store, Submission,
};
use aulora_web_client::{Http, Live, StreamUpdate, Subscription, check, notice_crashes};
use aulora_web_storage::Local;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};

const STREAM: &str = "demo:room";

#[derive(Default)]
struct Followed {
    messages: Vec<i64>,
    updates: Vec<&'static str>,
    news: Vec<String>,
}

thread_local! {
    static LOCAL: RefCell<Option<Local>> = const { RefCell::new(None) };
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    static FOLLOWED: Rc<RefCell<Followed>> = Rc::default();
    static SUBSCRIPTION: RefCell<Option<Subscription>> = const { RefCell::new(None) };
}

fn now() -> f64 {
    js_sys::Date::now()
}

fn error(error: impl std::fmt::Display) -> JsValue {
    js_sys::Error::new(&error.to_string()).into()
}

fn local() -> Local {
    LOCAL.with_borrow(Clone::clone).expect("an open account")
}

fn live() -> Live {
    LIVE.with_borrow_mut(|live| live.get_or_insert_with(Live::new).clone())
}

fn wasm_bytes() -> f64 {
    let memory: js_sys::WebAssembly::Memory = wasm_bindgen::memory().unchecked_into();
    let buffer: js_sys::ArrayBuffer = memory.buffer().unchecked_into();
    f64::from(buffer.byte_length())
}

#[wasm_bindgen]
pub async fn gate(version: String) -> String {
    format!("{:?}", check(&Http::session(), &version).await)
}

#[wasm_bindgen]
pub async fn open_account(name: String) -> Result<String, JsValue> {
    let started = now();
    let account = Account::new("https://fixture.test", &name).map_err(error)?;
    let local = Local::open(account).await.map_err(error)?;
    let report = json!({
        "ms": now() - started,
        "memoryOnly": local.memory_only().map(ToString::to_string),
        "denied": local.with(|s| s.denied()),
        "wasmBytes": wasm_bytes(),
    });
    LOCAL.set(Some(local));
    Ok(report.to_string())
}

#[wasm_bindgen]
pub fn close_account() {
    LOCAL.set(None);
}

#[wasm_bindgen]
pub fn authorize() -> Result<(), JsValue> {
    local().with(Store::authorize).map_err(error)
}

#[wasm_bindgen]
pub fn save_draft(text: &str) -> Result<bool, JsValue> {
    local()
        .with(|s| {
            let base = s.draft(STREAM, "")?.revision;
            s.save_draft(STREAM, "", base, text)
        })
        .map(|saved| matches!(saved, DraftSave::Saved(_)))
        .map_err(error)
}

#[wasm_bindgen]
pub fn draft() -> Result<String, JsValue> {
    local()
        .with(|s| s.draft(STREAM, ""))
        .map(|d| d.text)
        .map_err(error)
}

/// Whether a search for `sought` finds a message with this text.
#[wasm_bindgen]
pub fn finds(text: &str, sought: &str) -> Result<bool, JsValue> {
    let change = Change::Put {
        collection: Collection::MESSAGES,
        record: Record {
            key: "one".into(),
            revision: 1,
            position: 1,
            body: vec![],
        },
        search: Some(SearchText {
            text: text.into(),
            order: 1,
            thread: None,
        }),
    };
    local()
        .with(|s| {
            s.snapshot("search", 1, &[change])?;
            s.search(sought, &["search"], None, 1)
        })
        .map(|found| !found.hits.is_empty())
        .map_err(error)
}

/// How many messages of that stream are in the index.
#[wasm_bindgen]
pub fn indexed(sought: &str) -> Result<usize, JsValue> {
    local()
        .with(|s| s.search(sought, &["search"], None, 9))
        .map(|found| found.hits.len())
        .map_err(error)
}

#[wasm_bindgen]
pub fn enqueue(id: &str) -> Result<String, JsValue> {
    let submission = Submission {
        id,
        stream: STREAM,
        payload: b"fixture",
        replaces: None,
        draft: None,
    };
    local()
        .with(|s| s.enqueue(&submission))
        .map(|saved| match saved {
            Saved::Durable => "durable".into(),
            Saved::MemoryOnly => "memory".into(),
            Saved::Uncertain => "uncertain".into(),
        })
        .map_err(error)
}

/// How many operations may be sent, or -1 while something isn't stored yet.
#[wasm_bindgen]
pub fn due() -> Result<i32, JsValue> {
    local()
        .with(|s| {
            // Harmless when nothing is uncertain.
            let _ = s.confirm_save();
            s.due(1)
        })
        .map(|due| due.map_or(-1, |d| d.len() as i32))
        .map_err(error)
}

#[wasm_bindgen]
pub fn operations() -> Result<usize, JsValue> {
    local()
        .with(|s| s.operations())
        .map(|o| o.len())
        .map_err(error)
}

#[wasm_bindgen]
pub fn saving() -> String {
    format!("{:?}", local().saving())
}

#[wasm_bindgen]
pub async fn settle(limit: u32) -> bool {
    let local = local();
    local.settle(limit).await
}

#[wasm_bindgen]
pub async fn sign_out() -> bool {
    let local = local();
    LOCAL.set(None);
    local.sign_out().await
}

fn stream(number: u32) -> String {
    format!("fill:{number}")
}

/// Caches synthetic messages in one stream, searchable like real ones.
#[wasm_bindgen]
pub fn fill(number: u32, messages: u32) -> Result<(), JsValue> {
    const WORDS: [&str; 16] = [
        "route",
        "legend",
        "map",
        "contour",
        "trail",
        "battery",
        "northern",
        "loop",
        "release",
        "review",
        "schedule",
        "photo",
        "lake",
        "switchback",
        "sign",
        "guide",
    ];
    let mut seed = number.wrapping_mul(2_654_435_761).wrapping_add(7);
    let changes: Vec<Change> = (0..messages)
        .map(|i| {
            let text: Vec<&str> = (0..12)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    WORDS[(seed >> 20) as usize % WORDS.len()]
                })
                .collect();
            let text = text.join(" ");
            let body = json!({"id": i, "author": "u1", "at": 1_800_000_000_000_u64, "body": text});
            Change::Put {
                collection: Collection::MESSAGES,
                record: Record {
                    key: format!("m{number}-{i}"),
                    revision: i64::from(i),
                    position: i64::from(i),
                    body: body.to_string().into_bytes(),
                },
                search: Some(SearchText {
                    text,
                    order: i64::from(i),
                    thread: None,
                }),
            }
        })
        .collect();
    let head = i64::from(messages);
    local()
        .with(|s| s.snapshot(&stream(number), head, &changes))
        .map_err(error)
}

/// Reads one page and loads one channel's index, as opening a channel does.
#[wasm_bindgen]
pub fn visit(number: u32) -> Result<String, JsValue> {
    let started = now();
    let local = local();
    let name = stream(number);
    let page = local
        .with(|s| s.records(&name, Collection::MESSAGES, Edge::Newest, 100))
        .map_err(error)?;
    let read = now() - started;
    local.with(|s| s.load_index(&name)).map_err(error)?;
    let report = json!({
        "records": page.len(), "pageMs": read, "indexMs": now() - started - read,
        "wasmBytes": wasm_bytes(),
    });
    Ok(report.to_string())
}

/// The fake's own command. It isn't a product type.
#[derive(Serialize, Deserialize)]
struct Say {
    body: String,
}
impl Command for Say {
    const NAME: &'static str = "demo.send";
    type Output = i64;
}

#[wasm_bindgen]
pub fn connect() {
    let news = FOLLOWED.with(Rc::clone);
    live().watch(move |n| {
        if let aulora_web_client::News::Link(link) = n {
            news.borrow_mut().news.push(format!("{link:?}"));
        }
    });
    live().start();
}

#[wasm_bindgen]
pub fn signed_in() {
    live().signed_in();
}

#[wasm_bindgen]
pub fn follow() {
    let followed = FOLLOWED.with(Rc::clone);
    let seq = |m: &Value| m["seq"].as_i64().unwrap_or(-1);
    let subscription = live().subscribe(STREAM, move |update| {
        let mut followed = followed.borrow_mut();
        let kind = match update {
            StreamUpdate::Snapshot { data, .. } => {
                let messages = data["messages"].as_array().cloned().unwrap_or_default();
                followed.messages = messages.iter().map(seq).collect();
                "snapshot"
            }
            StreamUpdate::Event { data, .. } => {
                followed.messages.extend(data.as_ref().map(seq));
                "event"
            }
            StreamUpdate::Ready => "ready",
            StreamUpdate::Delayed => "delayed",
            StreamUpdate::Signal { .. } => "signal",
            StreamUpdate::Closed(_) => "closed",
        };
        followed.updates.push(kind);
    });
    SUBSCRIPTION.set(Some(subscription));
}

#[wasm_bindgen]
pub fn unfollow() {
    SUBSCRIPTION.set(None);
}

#[wasm_bindgen]
pub fn followed() -> String {
    FOLLOWED.with(|f| {
        let f = f.borrow();
        json!({
            "messages": f.messages, "updates": f.updates, "links": f.news,
            "link": format!("{:?}", live().link()),
        })
        .to_string()
    })
}

#[wasm_bindgen]
pub async fn say(body: String) -> String {
    let live = live();
    match live.run(&Say { body }).await {
        Ok(seq) => json!({"seq": seq}).to_string(),
        Err(failure) => json!({"code": failure.code}).to_string(),
    }
}

/// Proves that an ID from the page is one that the server accepts.
#[wasm_bindgen]
pub fn id_is_valid() -> bool {
    Id::new(aulora_web_client::new_id().as_str()).is_some()
}

/// Fails as the client's own code would.
#[wasm_bindgen]
pub fn crash() {
    notice_crashes();
    panic!("words that nobody may see");
}
