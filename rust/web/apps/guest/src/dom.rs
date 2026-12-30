//! Drawing without a renderer. Whatever a guest or anybody else has typed goes in as
//! text, never as markup.
use std::{
    cell::RefCell,
    collections::VecDeque,
    future::poll_fn,
    rc::Rc,
    task::{Poll, Waker},
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Document, Event, EventTarget, HtmlElement, Window};

pub fn window() -> Window {
    web_sys::window().expect("a page")
}

pub fn document() -> Document {
    window().document().expect("a page")
}

pub fn node(tag: &str, class: &str) -> HtmlElement {
    let node = document().create_element(tag).expect("a tag of HTML");
    node.set_class_name(class);
    node.unchecked_into()
}

pub fn text(tag: &str, class: &str, text: &str) -> HtmlElement {
    let node = node(tag, class);
    node.set_text_content(Some(text));
    node
}

/// Only for names and values of ours.
pub fn attribute(node: &HtmlElement, name: &str, value: &str) {
    let _ = node.set_attribute(name, value);
}

/// Changes a text only if it is another one, so that nothing is read out again.
pub fn say(node: &HtmlElement, text: &str) {
    if node.text_content().as_deref() != Some(text) {
        node.set_text_content(Some(text));
    }
}

pub fn put(parent: &HtmlElement, children: &[&HtmlElement]) {
    for child in children {
        let _ = parent.append_child(child);
    }
}

/// For as long as the page is there.
pub fn on(target: &EventTarget, kind: &str, act: impl FnMut(Event) + 'static) {
    let act = Closure::<dyn FnMut(Event)>::new(act);
    let _ = target.add_event_listener_with_callback(kind, act.as_ref().unchecked_ref());
    act.forget();
}

pub fn button(name: &str, class: &str, mut act: impl FnMut() + 'static) -> HtmlElement {
    let button = text("button", class, name);
    attribute(&button, "type", "button");
    on(&button, "click", move |_| act());
    button
}

pub fn every(milliseconds: i32, act: impl FnMut() + 'static) -> Interval {
    let act = Closure::<dyn FnMut()>::new(act);
    let handle = window().set_interval_with_callback_and_timeout_and_arguments_0(
        act.as_ref().unchecked_ref(),
        milliseconds,
    );
    Interval {
        handle: handle.unwrap_or_default(),
        _act: act,
    }
}

/// Ends when it is dropped.
pub struct Interval {
    handle: i32,
    _act: Closure<dyn FnMut()>,
}

impl Drop for Interval {
    fn drop(&mut self) {
        window().clear_interval_with_handle(self.handle);
    }
}

pub async fn pause(milliseconds: i32) {
    let promise = js_sys::Promise::new(&mut |done, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&done, milliseconds);
    });
    let _ = JsFuture::from(promise).await;
}

/// What happened, one after the other, for a task that waits for it.
pub struct Bell<T>(Rc<RefCell<(VecDeque<T>, Option<Waker>)>>);

impl<T> Clone for Bell<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> Bell<T> {
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new((VecDeque::new(), None))))
    }

    pub fn ring(&self, what: T) {
        let mut inner = self.0.borrow_mut();
        inner.0.push_back(what);
        if let Some(waker) = inner.1.take() {
            drop(inner);
            waker.wake();
        }
    }

    pub async fn next(&self) -> T {
        poll_fn(|context| {
            let mut inner = self.0.borrow_mut();
            if let Some(what) = inner.0.pop_front() {
                return Poll::Ready(what);
            }
            inner.1 = Some(context.waker().clone());
            Poll::Pending
        })
        .await
    }
}

/// All of the page: a heading, and what is under it.
pub struct Screen {
    pub main: HtmlElement,
    pub heading: HtmlElement,
}

impl Screen {
    pub fn new(title: &str) -> Self {
        let main = node("main", "page guest");
        let heading = text("h1", "", title);
        // The focus goes there, so that a screen reader says what has changed.
        attribute(&heading, "tabindex", "-1");
        put(&main, &[&heading]);
        Self { main, heading }
    }

    pub fn say(self, words: &str) -> Self {
        put(&self.main, &[&text("p", "", words)]);
        self
    }

    pub fn reload(self) -> Self {
        let again = button("Try again", "button primary", || {
            let _ = window().location().reload();
        });
        put(&self.main, &[&again]);
        self
    }

    /// Shows it with a button, and waits until somebody presses that.
    pub async fn ask(self, name: &str) {
        let bell = Bell::new();
        let pressed = bell.clone();
        let button = button(name, "button primary", move || pressed.ring(()));
        put(&self.main, &[&button]);
        self.show();
        bell.next().await;
    }

    /// Shows it with two buttons, and waits until somebody presses one. True for the first.
    pub async fn choose(self, first: &str, second: &str) -> bool {
        let bell = Bell::new();
        let (yes, no) = (bell.clone(), bell.clone());
        let first = button(first, "button primary", move || yes.ring(true));
        let second = button(second, "button", move || no.ring(false));
        put(&self.main, &[&first, &second]);
        self.show();
        bell.next().await
    }

    /// Takes the place of what was there.
    pub fn show(&self) {
        let Some(body) = document().body() else {
            return;
        };
        body.set_text_content(None);
        put(&body, &[&self.main]);
        let _ = self.heading.focus();
    }
}

/// A moment in the words of this browser, such as "Mon, 4 May, 14:00".
pub fn moment(at: i64, with_day: bool) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(at as f64));
    let options = js_sys::Object::new();
    let set = |name: &str, value: &str| {
        let _ = js_sys::Reflect::set(&options, &name.into(), &value.into());
    };
    set("hour", "2-digit");
    set("minute", "2-digit");
    set("timeZoneName", "short");
    if with_day {
        set("weekday", "short");
        set("day", "numeric");
        set("month", "short");
    }
    date.to_locale_string("default", &options).into()
}

/// Seconds as `2:03` or `1:02:03`.
pub fn duration(seconds: i64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
