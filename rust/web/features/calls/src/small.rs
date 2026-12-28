//! The call in a small window above everything else on the computer. Chrome and Edge give
//! one that can have buttons. Safari only floats a video, so there it is the picture alone,
//! or a still with a name while there is no picture. Other browsers have neither.
//!
//! It is a part of its own, and what it draws in the bar is its button.
use crate::{
    desk::{Desk, Picture, begun, on_change},
    text,
};
use aulora_client_calls::{
    Session,
    focus::Focus,
    stage::{Kind, Tile},
};
use aulora_web_ui::Show;
use js_sys::{Array, Function, JSON, Promise, Reflect};
use leptos::{html, mount::mount_to, prelude::*, task::spawn_local};
use std::any::Any;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    CanvasRenderingContext2d, HtmlCanvasElement, HtmlElement, HtmlVideoElement, MediaStream, Window,
};

/// How large the window begins. People can change it.
const BEGIN: &str = r#"{"width":360,"height":280}"#;
/// The size of a still, and of what Safari floats.
const STILL: (u32, u32) = (640, 360);
/// Somebody closed the floating video.
const LEFT: &str = "onleavepictureinpicture";

fn get(target: &JsValue, name: &str) -> JsValue {
    Reflect::get(target, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

/// Calls something that `web-sys` doesn't know, if it is there.
fn call(target: &JsValue, name: &str, with: &Array) -> Option<JsValue> {
    let function: Function = get(target, name).dyn_into().ok()?;
    function.apply(target, with).ok()
}

/// Waits for a promise that nobody needs, so that no error of it is left over.
fn settle(promise: Option<JsValue>) {
    if let Some(Ok(promise)) = promise.map(JsCast::dyn_into::<Promise>) {
        spawn_local(async move {
            let _ = JsFuture::from(promise).await;
        });
    }
}

fn windows() -> Option<JsValue> {
    let api = get(&window(), "documentPictureInPicture");
    get(&api, "requestWindow").is_function().then_some(api)
}

fn floats_video() -> bool {
    get(&document(), "pictureInPictureEnabled").is_truthy()
}

/// What is there while it is open. Dropping it closes it.
enum Open {
    Window {
        window: Window,
        /// Dropping it takes everything out of the window.
        _view: Box<dyn Any>,
        _gone: Closure<dyn FnMut()>,
    },
    Video {
        video: HtmlVideoElement,
        still: Option<Still>,
        _gone: Closure<dyn FnMut()>,
    },
}

impl Drop for Open {
    fn drop(&mut self) {
        match self {
            Self::Window { window, .. } => {
                window.set_onpagehide(None);
                let _ = window.close();
            }
            Self::Video { video, .. } => {
                let _ = Reflect::set(video, &LEFT.into(), &JsValue::NULL);
                let own: &JsValue = video.as_ref();
                if get(&document(), "pictureInPictureElement") == *own {
                    // It says no if somebody closed it just now.
                    settle(call(&document(), "exitPictureInPicture", &Array::new()));
                }
                video.set_src_object(None);
                video.remove();
            }
        }
    }
}

/// A letter and a name in place of a picture.
struct Still {
    canvas: HtmlCanvasElement,
    stream: MediaStream,
}

impl Still {
    fn new() -> Option<Self> {
        let canvas: HtmlCanvasElement =
            document().create_element("canvas").ok()?.dyn_into().ok()?;
        canvas.set_width(STILL.0);
        canvas.set_height(STILL.1);
        // Some browsers only give what is drawn after this.
        let stream = canvas.capture_stream().ok()?;
        Some(Self { canvas, stream })
    }

    /// Again every second: a stream of a single picture never begins to play.
    fn draw(&self, name: &str) -> Option<()> {
        let pen = self.canvas.get_context("2d").ok()??;
        let pen: CanvasRenderingContext2d = pen.dyn_into().ok()?;
        let style = window().get_computed_style(&body()?.into()).ok()??;
        let of = |name: &str| style.get_property_value(name).unwrap_or_default();
        let (width, height) = (f64::from(STILL.0), f64::from(STILL.1));
        pen.set_fill_style_str(&of("background-color"));
        pen.fill_rect(0.0, 0.0, width, height);
        pen.set_fill_style_str(&of("color"));
        pen.set_text_align("center");
        let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        let font = of("font-family");
        pen.set_font(&format!("600 120px {font}"));
        pen.fill_text(&letter, width / 2.0, height / 2.0).ok()?;
        pen.set_font(&format!("28px {font}"));
        pen.fill_text(name, width / 2.0, height - 60.0).ok()
    }
}

fn body() -> Option<HtmlElement> {
    document().body()
}

/// The way in and out of it. A copy means the same one.
#[derive(Clone, Copy)]
struct Small {
    desk: Desk,
    shown: Memo<Option<Tile>>,
    open: StoredValue<Option<Open>, LocalStorage>,
    is_open: RwSignal<bool>,
    /// The browser asked for it when the page was left, so it goes when the page is back.
    by_itself: StoredValue<bool>,
}

fn picture(tile: &Tile) -> Picture {
    (tile.identity.clone(), tile.kind == Kind::Share)
}

/// Whose picture it is.
fn name(desk: Desk, tile: Option<&Tile>) -> String {
    let Some(tile) = tile else {
        return "Nobody else is here".to_owned();
    };
    let row = desk.read(|session| {
        let rows = &session.call()?.participants;
        rows.iter()
            .find(|row| row.identity == tile.identity)
            .cloned()
    });
    let name = row
        .flatten()
        .map(|row| text::name(desk, &row.user, row.guest.as_ref()));
    let name = name.unwrap_or_default();
    if tile.kind == Kind::Share {
        format!("{name}'s screen")
    } else {
        name
    }
}

impl Small {
    fn stream(self) -> Option<MediaStream> {
        let shown = self.shown.get()?;
        self.desk.stream(&picture(&shown))
    }

    /// While a click is handled, or when the browser asks for it.
    fn begin(self, by_itself: bool) {
        // The browser can still ask for it where the workspace has turned it off.
        if self.is_open.get_untracked() || !untrack(|| (self.desk.facts.floats)()) {
            return;
        }
        self.by_itself.set_value(by_itself);
        if let Some(api) = windows() {
            let size = JSON::parse(BEGIN).unwrap_or(JsValue::UNDEFINED);
            let asked = call(&api, "requestWindow", &Array::of1(&size));
            let Some(asked) = asked.and_then(|asked| asked.dyn_into::<Promise>().ok()) else {
                return;
            };
            spawn_local(async move {
                if let Ok(window) = JsFuture::from(asked).await {
                    self.furnish(window.unchecked_into());
                }
            });
        } else if floats_video() {
            self.float_video();
        }
    }

    fn end(self) {
        self.is_open.try_set(false);
        let open = self.open.try_update_value(Option::take).flatten();
        drop(open);
        self.desk.float(None);
    }

    /// Gives it the page's own style and theme, and draws the call into it.
    fn furnish(self, window: Window) {
        // The call can be over by now, or the workspace has turned it off.
        let is_over = self.open.try_with_value(|_| ()).is_none();
        if is_over || !untrack(|| (self.desk.facts.floats)()) {
            let _ = window.close();
            return;
        }
        let Some(target) = window.document() else {
            return;
        };
        let (from, to) = (document().document_element(), target.document_element());
        if let (Some(from), Some(to)) = (from, to) {
            for name in from.get_attribute_names() {
                let name = name.as_string().unwrap_or_default();
                if let Some(value) = from.get_attribute(&name) {
                    let _ = to.set_attribute(&name, &value);
                }
            }
        }
        target.set_title("Aulora call");
        let sheet = document()
            .query_selector("link[rel=stylesheet]")
            .ok()
            .flatten();
        if let (Some(sheet), Some(head)) = (sheet, target.head())
            && let Ok(link) = target.create_element("link")
        {
            let _ = link.set_attribute("rel", "stylesheet");
            // Whole, because the window has no address of its own.
            let address = get(&sheet, "href").as_string().unwrap_or_default();
            let _ = link.set_attribute("href", &address);
            let _ = head.append_child(&link);
        }
        let Some(body) = target.body() else { return };
        let inside = window.clone();
        let view = mount_to(body, move || self.view(inside));
        let gone = Closure::<dyn FnMut()>::new(move || {
            // Not from within itself, because this is dropped then.
            spawn_local(async move { self.end() });
        });
        window.set_onpagehide(Some(gone.as_ref().unchecked_ref()));
        self.open.set_value(Some(Open::Window {
            window,
            _view: Box::new(view),
            _gone: gone,
        }));
        self.is_open.set(true);
    }

    /// What is in the window. Nothing here is delegated to the page, which hears nothing of
    /// another window.
    fn view(self, inside: Window) -> AnyView {
        let Self { desk, shown, .. } = self;
        let node = NodeRef::<html::Video>::new();
        on_change(move || {
            let stream = self.stream();
            let Some(node) = node.get() else { return };
            node.set_muted(true);
            if node.src_object() != stream {
                node.set_src_object(stream.as_ref());
            }
        });
        let own = StoredValue::new_local(inside);
        on_change(move || {
            desk.clock.track();
            let Some(tile) = shown.get() else {
                desk.float(None);
                return;
            };
            let side = |side: Result<JsValue, JsValue>| {
                side.ok().and_then(|side| side.as_f64()).unwrap_or_default()
            };
            let size = own.with_value(|own| {
                let ratio = own.device_pixel_ratio();
                let real = |length: f64| (length * ratio) as u32;
                (
                    real(side(own.inner_width())),
                    real(side(own.inner_height())),
                )
            });
            desk.float(Some((picture(&tile), size)));
        });
        let has_picture = move || self.stream().is_some();
        let quiet = move || {
            desk.read(|session| session.media().muted || session.media().deafened) == Some(true)
        };
        let speaks = move || desk.read(|s| s.rights().speak && !s.is_silenced()) == Some(true);
        let called = move || shown.with(|tile| name(desk, tile.as_ref()));
        view! {
            <main class="floating">
                <Show
                    when=has_picture
                    fallback=move || {
                        view! {
                            <span class="letter" aria-hidden="true">
                                {move || called().chars().take(1).collect::<String>()}
                            </span>
                        }
                    }
                >
                    <video node_ref=node autoplay playsinline aria-hidden="true"></video>
                </Show>
                <p>{called}</p>
                <div class="actions">
                    <Show when=speaks>
                        <button
                            class="button"
                            type="button"
                            aria-pressed=move || quiet().to_string()
                            on:click=move |_| desk.mute(!quiet())
                        >
                            "Mute"
                        </button>
                    </Show>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            let _ = window().focus();
                            // It takes this button away, so not while it is pressed.
                            spawn_local(async move { self.end() });
                        }
                    >
                        "Back to Aulora"
                    </button>
                    <button
                        class="button danger"
                        type="button"
                        on:click=move |_| desk.act(|session, _| session.leave())
                    >
                        "Leave"
                    </button>
                </div>
            </main>
        }
        .into_any()
    }

    fn float_video(self) {
        let made = document().create_element("video").ok();
        let Some(video) = made.and_then(|made| made.dyn_into::<HtmlVideoElement>().ok()) else {
            return;
        };
        video.set_muted(true);
        // Some browsers float only what is on the page.
        video.set_class_name("floats");
        let _ = video.set_attribute("playsinline", "");
        let _ = video.set_attribute("aria-hidden", "true");
        if let Some(body) = body() {
            let _ = body.append_child(&video);
        }
        let gone = Closure::<dyn FnMut()>::new(move || {
            spawn_local(async move { self.end() });
        });
        let _ = Reflect::set(&video, &LEFT.into(), gone.as_ref());
        self.open.set_value(Some(Open::Video {
            video: video.clone(),
            still: Still::new(),
            _gone: gone,
        }));
        untrack(|| self.show_video());
        let plays = video.play();
        spawn_local(async move {
            if let Ok(plays) = plays {
                let _ = JsFuture::from(plays).await;
            }
            let asked = call(&video, "requestPictureInPicture", &Array::new());
            let asked = asked.and_then(|asked| asked.dyn_into::<Promise>().ok());
            let is_there = match asked {
                Some(asked) => JsFuture::from(asked).await.is_ok(),
                None => false,
            };
            if is_there {
                self.is_open.try_set(true);
            } else {
                self.end();
            }
        });
    }

    /// What the floating video shows now.
    fn show_video(self) {
        let (stream, tile) = (self.stream(), self.shown.get());
        let called = name(self.desk, tile.as_ref());
        let is_video = self.open.with_value(|open| {
            let Some(Open::Video { video, still, .. }) = open else {
                return false;
            };
            let still = still.as_ref();
            if let Some(still) = still.filter(|_| stream.is_none()) {
                still.draw(&called);
            }
            let stream = stream.or_else(|| still.map(|still| Clone::clone(&still.stream)));
            if video.src_object() != stream {
                video.set_src_object(stream.as_ref());
                // It goes on by itself in most browsers, and an error says nothing new.
                settle(call(video, "play", &Array::new()));
            }
            true
        });
        if is_video {
            self.desk.float(tile.map(|tile| (picture(&tile), STILL)));
        }
    }
}

type Handler = (&'static str, Closure<dyn FnMut()>);

/// Tells the browser that this page is a call. Then the keys for it work, and Chrome opens
/// the small window by itself when somebody goes to another tab, if they allow that.
fn register(small: Small) -> Vec<Handler> {
    let desk = small.desk;
    let handler = |name, act: Box<dyn Fn()>| -> Handler { (name, Closure::new(act)) };
    let of = move |what: fn(&Session) -> bool| untrack(|| desk.read(what)) == Some(true);
    let session = get(&window().navigator(), "mediaSession");
    let handlers = [
        handler("enterpictureinpicture", Box::new(move || small.begin(true))),
        handler(
            "togglemicrophone",
            Box::new(move || {
                desk.mute(!of(|session| session.media().muted));
            }),
        ),
        handler(
            "togglecamera",
            Box::new(move || {
                if of(|session| session.rights().camera) {
                    desk.turn_camera(!of(|session| session.media().camera));
                }
            }),
        ),
        handler(
            "hangup",
            Box::new(move || desk.act(|session, _| session.leave())),
        ),
    ];
    // Each browser knows some of them, and says no to the others.
    let known = handlers.into_iter().filter(|(name, act)| {
        let with = Array::of2(&(*name).into(), act.as_ref());
        call(&session, "setActionHandler", &with).is_some()
    });
    known.collect()
}

fn unregister(handlers: &[Handler]) {
    let session = get(&window().navigator(), "mediaSession");
    for (name, _) in handlers {
        let with = Array::of2(&(*name).into(), &JsValue::NULL);
        let _ = call(&session, "setActionHandler", &with);
    }
}

/// Its button, for as long as somebody is in a call. Reach it only from its part.
pub fn small() -> AnyView {
    if windows().is_none() && !floats_video() {
        return ().into_any();
    }
    let Some(desk) = begun() else {
        return ().into_any();
    };
    let focus = StoredValue::new(Focus::default());
    let shown = Memo::new(move |_| {
        let voices = desk.voices.get();
        let found = desk.read(|session| {
            let speaks = |who: &str| voices.contains_key(who);
            focus
                .try_update_value(|focus| focus.look(session.call(), session.me(), speaks).cloned())
        });
        found.flatten().flatten()
    });
    let small = Small {
        desk,
        shown,
        open: StoredValue::new_local(None),
        is_open: RwSignal::new(false),
        by_itself: StoredValue::new(false),
    };
    on_change(move || {
        // The clock also draws the still again.
        desk.clock.track();
        small.show_video();
        if small.by_itself.get_value() && small.is_open.get_untracked() && !document().hidden() {
            small.end();
        }
    });
    let floats = Memo::new(move |_| (desk.facts.floats)());
    on_change(move || {
        if !floats.get() {
            small.end();
        }
    });
    let handlers = StoredValue::new_local(register(small));
    on_cleanup(move || {
        handlers.with_value(|handlers| unregister(handlers));
        small.end();
    });
    view! {
        <Show when=move || floats.get()>
            <button
                class="button"
                type="button"
                aria-pressed=move || small.is_open.get().to_string()
                on:click=move |_| if small.is_open.get_untracked() { small.end() } else { small.begin(false) }
            >
                "Small window"
            </button>
        </Show>
    }
    .into_any()
}
