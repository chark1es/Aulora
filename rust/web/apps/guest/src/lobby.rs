//! Asking to be let in, and waiting for it.
use crate::{
    choices::{self, Choices},
    dom::{self, Bell, Screen, attribute, button, moment, node, pause, put, say, text},
    part::{self, Entry, Part, Running},
    store,
};
use aulora_api::{
    Code, Failure,
    guests::{GuestStatus, Knock, LinkCode, Preview, Watch, path},
    read,
};
use aulora_client_calls::guest::{
    End, Opening, affiliation_problem, end, name_problem, opening, tidy, token,
};
use aulora_web_client::Http;
use serde::Deserialize;
use serde_json::Value;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlInputElement};

/// How often a page that waits for the start of a call looks again.
const LOOK: i32 = 15_000;
const RETRY: i32 = 3_000;

thread_local! {
    /// They hold for the call too, and for another try.
    static CHOICES: Rc<Choices> = Rc::default();
}

/// For a visit that goes on after the page was loaded again.
pub fn come_back() {
    CHOICES.with(|choices| choices.come_back(store::background()));
}

fn is_gone(failure: &Failure) -> bool {
    matches!(
        failure.code,
        Code::NotFound | Code::Denied | Code::SignInRequired
    )
}

struct Field {
    all: HtmlElement,
    input: HtmlInputElement,
    problem: HtmlElement,
}

impl Field {
    fn new(name: &str, id: &str, autocomplete: &str, hint: &str) -> Self {
        let all = node("div", "field");
        let label = text("label", "", name);
        attribute(&label, "for", id);
        let input = node("input", "");
        let (hint_id, problem_id) = (format!("{id}-hint"), format!("{id}-problem"));
        for (name, value) in [
            ("id", id),
            ("autocomplete", autocomplete),
            ("aria-describedby", &format!("{hint_id} {problem_id}")),
        ] {
            attribute(&input, name, value);
        }
        let hint = text("p", "hint", hint);
        attribute(&hint, "id", &hint_id);
        let problem = node("p", "problem");
        attribute(&problem, "id", &problem_id);
        put(&all, &[&label, &input, &hint, &problem]);
        Self {
            all,
            input: input.unchecked_into(),
            problem,
        }
    }

    fn value(&self) -> String {
        tidy(&self.input.value())
    }

    /// Says what is wrong. Returns whether anything is.
    fn check(&self, problem: Option<&str>) -> bool {
        say(&self.problem, problem.unwrap_or_default());
        attribute(
            &self.input,
            "aria-invalid",
            if problem.is_some() { "true" } else { "false" },
        );
        if problem.is_some() {
            let _ = self.input.focus();
        }
        problem.is_some()
    }
}

enum Said {
    Submit,
    Look,
}

async fn preview(http: Http, code: &str) -> Result<Preview, Failure> {
    let code = code.to_owned();
    http.call(path::PREVIEW, &LinkCode { code }).await
}

/// Whether a link still leads somewhere. Without an answer it may.
pub async fn still_works(http: Http, code: &str) -> bool {
    let answer = preview(http, code).await;
    !answer.is_err_and(|failure| is_gone(&failure))
}

fn random() -> [u8; 32] {
    let mut random = [0; 32];
    let crypto = dom::window().crypto().expect("a browser of our time");
    crypto
        .get_random_values_with_u8_array(&mut random)
        .expect("32 bytes");
    random
}

fn opening_words(preview: &Preview) -> String {
    match opening(preview, js_sys::Date::now() as i64) {
        Opening::Open => String::new(),
        Opening::Later {
            starts_at,
            opens_at,
        } => format!(
            "The call hasn't started yet. It starts {} and opens for guests at {}. You can leave this page open.",
            moment(starts_at, true),
            moment(opens_at, false)
        ),
        Opening::NotStarted => {
            "The call hasn't started yet. This page notices when somebody starts it.".into()
        }
    }
}

/// Shows the form until the server has taken the request. Returns the secret of the
/// visit.
pub async fn ask(http: Http, code: &str) -> Result<String, End> {
    let status = text("p", "", "Opening your invitation…");
    attribute(&status, "role", "status");
    let screen = Screen::new("Join a call");
    put(&screen.main, &[&status]);
    screen.show();
    let mut known = loop {
        match preview(http, code).await {
            Ok(found) => break found,
            Err(failure) if is_gone(&failure) => return Err(End::Unusable),
            Err(failure) => say(&status, &failure.message),
        }
        pause(RETRY).await;
    };

    let title = known.title.clone().unwrap_or_else(|| "Join a call".into());
    let screen = Screen::new(&title);
    let words = "You've been invited as a guest. Someone in the call has to let you in.";
    let opens = node("p", "notice");
    attribute(&opens, "role", "status");
    let form = node("form", "");
    attribute(&form, "novalidate", "");
    let name = Field::new(
        "Your name",
        "name",
        "name",
        "Everyone in the call sees it, marked as a guest's.",
    );
    let company = Field::new(
        "Company or role (optional)",
        "company",
        "organization",
        "Only those who can let you in see it.",
    );
    let problem = node("p", "problem");
    attribute(&problem, "role", "alert");
    let submit = text("button", "button primary", "Ask to join");
    let privacy = text(
        "p",
        "hint",
        "People in the call see your name, and hear and see you if you turn that on. Calls can be transcribed. You are told if so, and can keep your voice out.",
    );
    // In a tab of its own, so that the form keeps what was typed.
    let licences = text("a", "", "Licences");
    attribute(&licences, "href", "/licences.html");
    attribute(&licences, "target", "_blank");
    let below = node("p", "hint");
    put(&below, &[&licences]);
    put(
        &form,
        &[&name.all, &company.all, &problem, &submit, &privacy, &below],
    );
    let check = node("section", "");
    attribute(&check, "aria-label", "Camera and microphone");
    put(
        &screen.main,
        &[&text("p", "", words), &opens, &form, &check],
    );
    screen.show();

    let bell = Bell::new();
    let said = bell.clone();
    dom::on(&form, "submit", move |event| {
        event.prevent_default();
        said.ring(Said::Submit);
    });
    let said = bell.clone();
    let _looks = dom::every(LOOK, move || said.ring(Said::Look));
    let devices = Devices::begin(check);
    // The same secret for every try of this request, so that a lost answer does no
    // harm.
    let secret = token(random());
    loop {
        let is_open = known.open;
        let words = opening_words(&known);
        say(&opens, &words);
        opens.set_hidden(words.is_empty());
        attribute(
            &submit,
            "aria-disabled",
            if is_open { "false" } else { "true" },
        );
        match bell.next().await {
            Said::Look => match preview(http, code).await {
                Ok(found) => known = found,
                Err(failure) if is_gone(&failure) => return Err(End::Unusable),
                Err(_) => {}
            },
            Said::Submit => {
                let (who, from) = (name.value(), company.value());
                if name.check(name_problem(&who)) || company.check(affiliation_problem(&from)) {
                    continue;
                }
                if !is_open {
                    say(&problem, "The call hasn't started yet.");
                    continue;
                }
                say(&problem, "");
                say(&submit, "Asking…");
                let knock = Knock {
                    code: code.to_owned(),
                    name: who,
                    affiliation: (!from.is_empty()).then_some(from),
                    client: store::browser(),
                    decodes: aulora_web_call::decodes(),
                };
                store::keep_token(&secret, code);
                CHOICES.with(|all| store::keep_background(choices::id(&all.background.borrow())));
                let answer = http.call_as::<()>(&secret, path::KNOCK, &knock).await;
                match answer {
                    Ok(()) => {
                        drop(devices);
                        return Ok(secret);
                    }
                    Err(failure) if is_gone(&failure) => {
                        store::forget_token();
                        return Err(End::Unusable);
                    }
                    Err(failure) => say(&problem, &failure.message),
                }
                say(&submit, "Ask to join");
            }
        }
    }
}

/// The check of the devices, once its file is here.
struct Devices(Kept);

/// Nothing until the check runs.
type Kept = Rc<RefCell<Option<part::End>>>;

impl Devices {
    fn begin(place: HtmlElement) -> Self {
        let end = Kept::default();
        let kept = Rc::downgrade(&end);
        spawn_local(async move {
            let part = part::load().await;
            // The form can be gone by now.
            let Some(end) = kept.upgrade() else { return };
            if let Some(part) = part {
                *end.borrow_mut() = Some((part.check)(&place, &CHOICES.with(Rc::clone)));
            }
        });
        Self(end)
    }
}

impl Drop for Devices {
    /// So that the call begins with free devices, and the browser's mark is off.
    fn drop(&mut self) {
        if let Some(end) = self.0.borrow_mut().take() {
            end();
        }
    }
}

/// What the lobby reads of an answer. The room in it belongs to the other file.
#[derive(Deserialize)]
struct Seen {
    version: String,
    status: GuestStatus,
    name: String,
}

/// Whether somebody still waits with this secret, or is in a call. Without an answer they may.
pub async fn goes_on(http: Http, token: &str) -> bool {
    let watch = Watch { known: None };
    let answer = http.call_as::<Value>(token, path::WATCH, &watch).await;
    match answer {
        Ok(view) => read::<Seen>(&view).is_none_or(|seen| end(seen.status, false).is_none()),
        Err(failure) => !is_gone(&failure),
    }
}

/// Gives a visit up that began in this tab before.
pub async fn give_up(http: Http, token: &str) {
    let _ = http.call_as::<()>(token, path::LEAVE, &()).await;
    store::forget_token();
}

enum News {
    Answer(Result<Value, Failure>),
    Leave,
    /// The part of this page for the call is here.
    Loaded(Part),
}

fn watch(http: Http, token: &str, known: Option<String>, wait: i32, bell: &Bell<News>) {
    let (token, bell) = (token.to_owned(), bell.clone());
    spawn_local(async move {
        if wait > 0 {
            pause(wait).await;
        }
        let answer = http.call_as(&token, path::WATCH, &Watch { known }).await;
        bell.ring(News::Answer(answer));
    });
}

/// Waits to be let in, and then for the end of the call. `None` if the guest didn't
/// want to wait any longer.
pub async fn wait(http: Http, token: String) -> Option<End> {
    let bell = Bell::new();
    let mut shown = None::<GuestStatus>;
    let mut call = None::<Rc<dyn Running>>;
    // They were let in, and the part for the call is on its way. Whatever else happens is still
    // heard meanwhile.
    let mut coming = None::<(Value, Loading)>;
    let mut was_admitted = false;
    let mut known = None;
    watch(http, &token, None, 0, &bell);
    let screen = Screen::new("Join a call").say("Looking for your request…");
    screen.show();
    loop {
        let view = match bell.next().await {
            News::Leave => {
                if let Some(call) = call.take() {
                    call.end();
                }
                let _ = http.call_as::<()>(&token, path::LEAVE, &()).await;
                return was_admitted.then_some(End::Left);
            }
            News::Loaded(part) => {
                if let Some((view, _)) = coming.take() {
                    call = enter(http, &token, &view, part, &bell);
                }
                continue;
            }
            News::Answer(Ok(view)) => view,
            News::Answer(Err(failure)) => {
                if is_gone(&failure) {
                    if let Some(call) = call.take() {
                        call.end();
                    }
                    return Some(if was_admitted {
                        End::Left
                    } else {
                        End::Unusable
                    });
                }
                watch(http, &token, known.clone(), RETRY, &bell);
                continue;
            }
        };
        let Some(seen) = read::<Seen>(&view) else {
            watch(http, &token, None, RETRY, &bell);
            continue;
        };
        if let Some(end) = end(seen.status, was_admitted) {
            if let Some(call) = call.take() {
                call.end();
            }
            return Some(end);
        }
        known = Some(seen.version);
        watch(http, &token, known.clone(), 0, &bell);
        match (&call, seen.status) {
            (Some(call), _) => call.hear(&view),
            (None, GuestStatus::Admitted) => {
                was_admitted = true;
                let loading = coming.take().map(|(_, loading)| loading);
                coming = Some((view, loading.unwrap_or_else(|| joining(&bell))));
            }
            (None, status) if shown != Some(status) => {
                waiting(&seen.name, &bell);
            }
            _ => {}
        }
        shown = Some(seen.status);
    }
}

fn waiting(name: &str, bell: &Bell<News>) {
    let screen = Screen::new("Waiting to be let in");
    let words = format!("{name}, someone in the call will let you in. Keep this page open.");
    let status = text("p", "", &words);
    attribute(&status, "role", "status");
    let bell = bell.clone();
    let cancel = button("Stop waiting", "button", move || bell.ring(News::Leave));
    put(&screen.main, &[&status, &cancel]);
    screen.show();
}

/// The part for the call is loaded for as long as somebody holds this.
type Loading = Rc<()>;

/// Says that they are let in, with a way out, and begins to load what the call needs. It is tried
/// again and again, and [`News::Loaded`] says when it is here.
fn joining(bell: &Bell<News>) -> Loading {
    let screen = Screen::new("You were let in");
    let status = text("p", "", "Joining the call…");
    attribute(&status, "role", "status");
    let leaves = bell.clone();
    let leave = button("Leave", "button", move || leaves.ring(News::Leave));
    put(&screen.main, &[&status, &leave]);
    screen.show();
    let held = Rc::new(());
    let (wanted, bell) = (Rc::downgrade(&held), bell.clone());
    spawn_local(async move {
        while wanted.strong_count() > 0 {
            if let Some(part) = part::load().await {
                // Nobody may wait for it any more.
                if wanted.strong_count() > 0 {
                    bell.ring(News::Loaded(part));
                }
                return;
            }
            say(
                &status,
                "A part of this page couldn't be loaded. It's tried again in a moment. Check your connection.",
            );
            pause(RETRY).await;
        }
    });
    held
}

fn enter(
    http: Http,
    token: &str,
    view: &Value,
    part: Part,
    bell: &Bell<News>,
) -> Option<Rc<dyn Running>> {
    let bell = bell.clone();
    let entry = Entry {
        http,
        token: token.to_owned(),
        choices: CHOICES.with(Rc::clone),
        left: Box::new(move || bell.ring(News::Leave)),
    };
    (part.enter)(entry, view)
}
