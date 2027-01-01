//! One tab: the list of pages at the left, and one of them beside it.

use std::{collections::BTreeMap, rc::Rc};

use aulora_account::{Accounts, Now, Status};
use aulora_api::Id;
use aulora_api_client::Secret;
use aulora_desktop_people::Model as Known;
use aulora_feature::HostAccount as _;
use aulora_settings::{Area, Field, Filter, How, Page, Say, Settings, Step};
use aulora_ui_gpui::{
    Field as Input,
    features::{Host, Screen},
    kit::{self, Kind, Row},
};
use gpui::{
    AnyElement, AnyView, App, ClipboardItem, Context, Entity, EntityId, FocusHandle, Focusable,
    KeyDownEvent, Modifiers, PromptButton, PromptLevel, ScrollHandle, SharedString, Subscription,
    Window, div, prelude::*,
};

use crate::{
    ACCOUNT,
    form::Form,
    listed,
    model::Model,
    page_at,
    pages::{self, Compared},
};

const NOBODY: &str = "Nobody is signed in here.";
/// The field of the dialog that asks whether it's really this person.
const PROOF: &str = "proof";

/// What something on the page does.
pub(crate) type Act = Rc<dyn Fn(&mut View, &mut Window, &mut Context<View>)>;

/// A field on this page, from its first frame until the page is left.
struct Typed {
    input: Input,
    /// The text of the settings that it shows. The others are for this tab alone.
    bound: Option<Field>,
    /// What was in it last, to tell a new text from a caret that moved.
    last: SharedString,
    /// What Enter does.
    enter: Option<Act>,
    _follows: Subscription,
}

pub(crate) struct View {
    pub host: Host,
    feature: &'static str,
    pub model: Option<Entity<Model>>,
    /// The people of the account, for their pictures.
    pub known: Option<Entity<Known>>,
    /// Whom this frame shows with a picture, and whom the last one showed.
    pub faces: Vec<Id>,
    looks: Vec<Id>,
    own: EntityId,
    /// Nothing until it is known what this person may see.
    page: Option<Page>,
    /// Where Back goes, for a page about one thing.
    behind: Option<Page>,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    typed: BTreeMap<String, Typed>,
    /// Choices of this tab, such as the kind of a new channel.
    picked: BTreeMap<&'static str, String>,
    /// What a revision of a bot changes.
    pub compared: Option<Rc<Compared>>,
    /// What came of the last change, if there is more to say than that it's saved.
    notice: Option<SharedString>,
    /// What screen readers say next.
    spoken: SharedString,
    /// The keyboard goes there with the next frame.
    wanted: Option<Wanted>,
    /// The dialog for a password is there instead of the page.
    proves: bool,
    /// From another window, until the settings are here.
    moved: Option<SharedString>,
    follows: Vec<Subscription>,
    _sign_ins: Option<Subscription>,
}

enum Wanted {
    Page,
    Proof,
}

impl View {
    pub fn new(
        feature: &'static str,
        page: Option<Page>,
        host: Host,
        cx: &mut Context<Self>,
    ) -> Self {
        // The shell opens the screen, and can't be read until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, Self::begin);
        });
        Self {
            host,
            feature,
            model: None,
            known: None,
            faces: vec![],
            looks: vec![],
            own: cx.entity_id(),
            page,
            behind: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            typed: BTreeMap::new(),
            picked: BTreeMap::new(),
            compared: None,
            notice: None,
            spoken: "".into(),
            wanted: None,
            proves: false,
            moved: None,
            follows: vec![],
            _sign_ins: aulora_feature::hear_sign_ins(cx, |this, number, cx| {
                this.come_back(number, cx);
            }),
        }
    }

    /// Somebody has signed in. If that is the person of this tab, the same page goes on with the new
    /// session. Nothing that was typed comes along: what wasn't saved is offered for copying, because
    /// the server can have other settings by now.
    fn come_back(&mut self, number: u64, cx: &mut Context<Self>) {
        let own = self.host.account(cx);
        if own.is_none_or(|own| own.number() != number) {
            return;
        }
        let known = self.model.as_ref();
        if known.is_some_and(|model| model.read(cx).access.number() == number) {
            return;
        }
        let page = self.page.clone();
        self.leave(cx);
        self.page = page;
        self.typed.clear();
        self.picked.clear();
        self.looks.clear();
        self.compared = None;
        self.notice = None;
        self.proves = false;
        self.begin(cx);
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        let Some(access) = self.host.account(cx) else {
            return cx.notify();
        };
        let model = Model::of(&access, cx);
        let known = Known::of(&access, cx);
        self.follows = vec![
            cx.observe(&known, |_, _, cx| cx.notify()),
            cx.observe(&model, |this, _, cx| this.follow(cx)),
            cx.subscribe(&model, |this, _, say, cx| this.hear(say, cx)),
            cx.on_release(|this, cx| this.leave(cx)),
        ];
        model.update(cx, |model, _| model.views += 1);
        self.model = Some(model);
        self.known = Some(known);
        if let Some(moved) = self.moved.take() {
            self.take_over(&moved, cx);
        }
        if let Some(page) = self.page.clone() {
            self.drive(cx, |settings, accounts, now| {
                settings.open(accounts, &page, now)
            });
        }
        self.follow(cx);
    }

    /// The tab is gone.
    fn leave(&mut self, cx: &mut App) {
        // Or it would draw this again.
        self.follows.clear();
        if let Some(known) = self.known.take() {
            let own = self.own;
            known.update(cx, |known, cx| known.look_away(own, cx));
        }
        let (page, model) = (self.page.take(), self.model.take());
        if let Some(model) = model {
            model.update(cx, |model, cx| {
                model.views -= 1;
                if let Some(page) = page {
                    model.drive(cx, |settings, accounts, now| {
                        settings.close(accounts, &page, now)
                    });
                }
            });
        }
    }

    /// Has the pictures loaded of everybody who is on the page now.
    fn look(&mut self, cx: &mut Context<Self>) {
        let seen = std::mem::take(&mut self.faces);
        let Some(known) = self.known.clone().filter(|_| seen != self.looks) else {
            return;
        };
        self.looks.clone_from(&seen);
        let own = self.own;
        // Not while this draws, because the answer draws it again.
        cx.defer(move |cx| known.update(cx, |known, cx| known.look(own, seen, cx)));
    }

    pub fn page(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    /// Lets the settings do something, and carries it out.
    pub fn drive(
        &self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Settings, &mut Accounts, Now) -> Step,
    ) {
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| model.drive(cx, call));
        }
    }

    /// The pages of the list that this person may see.
    fn seen(&self, cx: &App) -> Vec<Page> {
        let Some(model) = &self.model else {
            return vec![];
        };
        let access = &model.read(cx).access;
        let Some(account) = access.workspace(cx) else {
            return vec![];
        };
        let now = access.server_time(cx);
        let all = listed(self.feature);
        all.filter(|page| page.seen_by(account, now).is_ok())
            .collect()
    }

    /// Something about the settings is different.
    fn follow(&mut self, cx: &mut Context<Self>) {
        if self.page.is_none()
            && let Some(first) = self.seen(cx).into_iter().next()
        {
            self.go(first, None, cx);
        }
        let texts: Vec<(String, SharedString)> = self
            .typed
            .iter()
            .filter_map(|(key, typed)| {
                let text = self.text_of(typed.bound.as_ref()?, cx)?;
                (typed.last != text).then(|| (key.clone(), text))
            })
            .collect();
        for (key, text) in texts {
            if let Some(typed) = self.typed.get_mut(&key)
                && !typed.input.is_composing(cx)
            {
                typed.last = text.clone();
                typed.input.set_value(text, cx);
            }
        }
        cx.notify();
    }

    fn text_of(&self, field: &Field, cx: &App) -> Option<SharedString> {
        let model = self.model.as_ref()?.read(cx);
        let account = model.access.workspace(cx)?;
        let written = model.settings.field(account, self.page.as_ref()?, field);
        Some(written.text.into())
    }

    /// Shows another page in this tab.
    pub fn go(&mut self, page: Page, behind: Option<Page>, cx: &mut Context<Self>) {
        let before = self.page.replace(page.clone());
        self.behind = behind;
        self.typed.clear();
        self.picked.clear();
        self.compared = None;
        self.notice = None;
        self.scroll.set_offset(gpui::Point::default());
        self.wanted = Some(Wanted::Page);
        self.host.set_title(page.title(), cx);
        self.drive(cx, |settings, accounts, now| {
            settings.open(accounts, &page, now)
        });
        if let Some(before) = before {
            self.drive(cx, |settings, accounts, now| {
                settings.close(accounts, &before, now)
            });
        }
        cx.notify();
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        match say {
            Say::Tell { page, text } if self.page.as_ref() == Some(page) => {
                self.notice = Some(text.clone().into());
            }
            Say::Done { page } if self.page.as_ref() == Some(page) => {
                self.spoken = "Saved.".into();
            }
            Say::Made { page } => {
                let from = self.page.clone();
                if from.as_ref().is_some_and(|from| is_made_on(page, from)) {
                    self.go(page.clone(), from, cx);
                }
            }
            Say::Reveal(page) if self.page.as_ref() == Some(page) => {
                self.spoken = "Something is here that is shown only once.".into();
            }
            // The model offers the words themselves, whoever shows what.
            Say::Lost { pages, .. } => {
                let own = self.page.as_ref();
                if pages.is_empty() || own.is_some_and(|own| pages.contains(own)) {
                    self.typed.clear();
                    self.wanted = Some(Wanted::Page);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    // Fields.

    /// The field with this name, made with its first frame. `bound` is the text of the
    /// settings that it changes.
    pub fn input(
        &mut self,
        key: String,
        bound: Option<Field>,
        enter: Option<Act>,
        make: impl FnOnce(SharedString, &mut App) -> Input,
        cx: &mut Context<Self>,
    ) -> Input {
        if let Some(typed) = self.typed.get_mut(&key) {
            typed.enter = enter;
            return typed.input.clone();
        }
        let id = self.host.control_id(&format!("settings.{key}"));
        let input = make(id, cx);
        let text = bound.as_ref().and_then(|field| self.text_of(field, cx));
        let last = text.unwrap_or_default();
        if !last.is_empty() {
            input.set_value(last.clone(), cx);
        }
        let own = key.clone();
        let follows = input.observe(cx, move |this, cx| this.changed(&own, cx));
        let typed = Typed {
            input: input.clone(),
            bound,
            last,
            enter,
            _follows: follows,
        };
        self.typed.insert(key, typed);
        input
    }

    /// The caret has moved in a field, or its text is another one.
    fn changed(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(typed) = self.typed.get_mut(key) else {
            return;
        };
        let now = typed.input.value(cx);
        if now == typed.last {
            return;
        }
        typed.last = now.clone();
        self.notice = None;
        let bound = typed.bound.clone();
        if let (Some(field), Some(page), Some(model)) = (bound, &self.page, &self.model) {
            let page = page.clone();
            model.update(cx, |model, cx| {
                model.write(&page, field, now.to_string(), cx);
            });
        } else if key == "search"
            && let Some(page) = self.page.clone()
        {
            self.drive(cx, |settings, accounts, at| {
                settings.search(accounts, &page, &now, at)
            });
        }
        cx.notify();
    }

    pub fn filter(&self, page: &Page, cx: &App) -> Filter {
        let model = self.model.as_ref();
        let filter = model.map(|model| model.read(cx).settings.filter(page));
        filter.unwrap_or_default()
    }

    pub fn choose(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if let Some(page) = self.page.clone() {
            self.drive(cx, |settings, accounts, now| {
                settings.choose(accounts, &page, filter, now)
            });
        }
    }

    /// Asks for everything on this page again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.page.clone() {
            self.drive(cx, |settings, accounts, now| {
                settings.refresh(accounts, &page, now)
            });
        }
    }

    /// Sends everything on this page that isn't saved, also a password that is only typed.
    pub fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.page.clone() {
            Some(Page::Mail) => pages::save_mail(self, w, cx),
            Some(Page::Transcripts) => pages::save_transcripts(self, w, cx),
            Some(page) => self.drive(cx, |settings, accounts, now| {
                settings.save(accounts, &page, now)
            }),
            None => {}
        }
    }

    /// The same, and it stays there.
    pub fn typed_secret(&self, key: &str, cx: &App) -> Option<Secret> {
        let typed = self.value(key, cx);
        (!typed.trim().is_empty()).then(|| Secret::new(typed))
    }

    /// What is typed in a field for a secret. It is gone from the field. Nothing if it is empty.
    pub fn take_typed(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Secret> {
        let typed = self.has_input(key) && !self.value(key, cx).trim().is_empty();
        typed.then(|| self.take_secret(key, w, cx))
    }

    pub fn write(&mut self, field: Field, text: String, cx: &mut Context<Self>) {
        if let (Some(page), Some(model)) = (self.page.clone(), &self.model) {
            model.update(cx, |model, cx| model.write(&page, field, text, cx));
        }
    }

    pub fn insist(&mut self, field: &Field, cx: &mut Context<Self>) {
        if let (Some(page), Some(model)) = (self.page.clone(), &self.model) {
            model.update(cx, |model, cx| model.insist(&page, field, cx));
        }
    }

    pub fn undo(&mut self, field: &Field, cx: &mut Context<Self>) {
        if let (Some(page), Some(model)) = (self.page.clone(), &self.model) {
            model.update(cx, |model, cx| {
                model.settings.undo(&page, field);
                cx.notify();
            });
        }
    }

    pub fn undo_all(&mut self, cx: &mut Context<Self>) {
        if let (Some(page), Some(model)) = (self.page.clone(), &self.model) {
            model.update(cx, |model, cx| {
                model.settings.undo_all(&page);
                cx.notify();
            });
        }
    }

    pub fn new_line(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let input = self.typed.get(key).map(|typed| typed.input.clone());
        if let Some((input, at)) = input.and_then(|input| Some((input.clone(), input.caret(cx)?))) {
            input.replace(at..at, "\n", w, cx);
        }
    }

    /// What someone typed for this tab alone.
    pub fn value(&self, key: &str, cx: &App) -> String {
        let typed = self.typed.get(key);
        typed.map_or(String::new(), |typed| typed.input.value(cx).to_string())
    }

    pub fn has_input(&self, key: &str) -> bool {
        self.typed.contains_key(key)
    }

    /// The server's time in Unix milliseconds.
    pub fn server_time(&self, cx: &App) -> i64 {
        let model = self.model.as_ref();
        model.map_or(0, |model| model.read(cx).access.server_time(cx))
    }

    /// The same, and it is gone from the field.
    pub fn take(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> String {
        let value = self.value(key, cx);
        self.empty(key, w, cx);
        value
    }

    pub fn take_secret(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> Secret {
        Secret::new(self.take(key, w, cx))
    }

    fn empty(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(typed) = self.typed.get_mut(key) {
            typed.last = "".into();
            let input = typed.input.clone();
            input.clear(w, cx);
        }
    }

    pub fn picked(&self, key: &str) -> Option<&str> {
        self.picked.get(key).map(String::as_str)
    }

    pub fn pick(&mut self, key: &'static str, value: String, cx: &mut Context<Self>) {
        self.picked.insert(key, value);
        self.notice = None;
        cx.notify();
    }

    pub fn unpick(&mut self, key: &str, cx: &mut Context<Self>) {
        self.picked.remove(key);
        cx.notify();
    }

    /// Whether this text was changed here and isn't saved.
    pub fn is_unsaved(&self, field: &Field, cx: &App) -> bool {
        let model = self.model.as_ref().zip(self.page());
        model.is_some_and(|(model, page)| {
            let changed = model.read(cx).settings.changed(page);
            changed.contains(field)
        })
    }

    /// For something new. Nothing if this computer has no chance to give.
    pub fn new_id(&self, cx: &App) -> Option<Id> {
        self.model.as_ref()?.read(cx).access.new_id(cx)
    }

    /// At the top of the page, until someone goes on.
    pub fn say(&mut self, words: &'static str, cx: &mut Context<Self>) {
        self.notice = Some(words.into());
        cx.notify();
    }

    pub fn copy(&mut self, text: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.spoken = "Copied.".into();
        cx.notify();
    }

    /// Asks before something that can't be undone.
    pub fn ask(
        &self,
        question: &str,
        detail: &str,
        answer: &str,
        act: Act,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new(answer)];
        let asked = w.prompt(PromptLevel::Warning, question, Some(detail), &answers, cx);
        cx.spawn_in(w, async move |this, cx| {
            if matches!(asked.await, Ok(1)) {
                let _ = this.update_in(cx, |this, w, cx| act(this, w, cx));
            }
        })
        .detach();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let plain = stroke.modifiers == Modifiers::default() && !event.is_held;
        if !plain || stroke.key != "enter" {
            return;
        }
        let mut all = self.typed.values();
        let here = all.find(|typed| typed.input.focus_handle(cx).is_focused(w));
        let act = here.filter(|typed| !typed.input.is_composing(cx));
        if let Some(act) = act.and_then(|typed| typed.enter.clone()) {
            act(self, w, cx);
            cx.stop_propagation();
        }
    }

    // Drawing.

    /// The pages at the left.
    fn list(&self, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(&format!("settings.{name}"));
        let shown = self.behind.as_ref().or(self.page.as_ref());
        let mut list = kit::side_list(colors, id("list"), "Pages");
        let mut area = None;
        for page in self.seen(cx) {
            // Two groups, where the first is the workspace.
            if area.is_some_and(|area| area != page.area()) {
                let gap = div().flex_none().h(kit::space(4));
                list = list.child(gap);
            }
            area = Some(page.area());
            let look = Row {
                chosen: shown == Some(&page),
                strong: self.is_changed(&page, cx),
                count: 0,
            };
            let words = page.title();
            let spoken = if look.strong {
                format!("{words}, not saved")
            } else {
                words.to_owned()
            };
            let row = kit::row(colors, id(&format!("page.{words}")), words, spoken, look);
            let to = page.clone();
            list = list.child(row.on_click(cx.listener(move |this, _, _, cx| {
                if this.page.as_ref() != Some(&to) {
                    this.go(to.clone(), None, cx);
                }
            })));
        }
        list.into_any_element()
    }

    fn is_changed(&self, page: &Page, cx: &App) -> bool {
        let model = self.model.as_ref();
        model.is_some_and(|model| model.read(cx).settings.is_changed(page))
    }

    /// The dialog that asks for the password again. It takes the place of the page.
    fn proof(&mut self, how: Option<How>, busy: bool, problem: Option<String>, form: &mut Form) {
        form.title("Confirm that it’s you");
        let Some(how) = how else {
            form.status("proof.how", "One moment…", false);
            return;
        };
        form.text(how.message());
        let confirm: Act = Rc::new(|this, w, cx| {
            let typed = this.take_secret(PROOF, w, cx);
            this.drive(cx, |settings, accounts, now| {
                settings.confirm(accounts, &typed, now)
            });
        });
        let label = match how {
            How::Password => Some("Password"),
            How::Code => Some("Code"),
            How::SignInAgain => None,
        };
        if let Some(problem) = problem {
            form.status("proof.problem", problem, true);
        }
        if let Some(label) = label {
            form.secret(self, PROOF, label, Some(confirm.clone()));
            form.main("proof.confirm", "Confirm", !busy, confirm);
        }
        form.button("proof.cancel", "Cancel", Kind::Other, |this, _, cx| {
            this.drive(cx, Settings::dismiss_proof);
        });
    }

    fn body(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut form = Form::new(self.host.clone(), w, cx);
        let Some(model) = self.model.clone() else {
            form.text(NOBODY);
            return form.done();
        };
        let access = model.read(form.cx).access.clone();
        let Some(account) = access.workspace(form.cx) else {
            form.text(NOBODY);
            return form.done();
        };
        let Some(page) = self.page.clone() else {
            let status = account.status().map(|status| status.message());
            form.status("status", status.unwrap_or("Loading…"), false);
            return form.done();
        };
        let settings = &model.read(form.cx).settings;
        // Only where the change was made, and not in every window.
        let proof = settings.proof().filter(|proof| proof.page == page);
        if let Some(proof) = proof {
            self.proof(proof.how, proof.is_busy, proof.problem, &mut form);
            return form.done();
        }
        let refused = settings.sees(account, &page, access.now(form.cx)).err();
        let problem = settings.problem(&page).map(str::to_owned);
        // Each answer says by itself that it's on its way.
        let trouble = account.status().filter(|it| *it != Status::Loading);
        let trouble = trouble.map(Status::message);
        let busy = settings.is_busy(&page);
        if let Some(behind) = self.behind.clone() {
            let words = format!("Back to {}", behind.title());
            form.button("back", words, Kind::Quiet, move |this, _, cx| {
                this.go(behind.clone(), None, cx);
            });
        }
        form.title(page.title());
        if let Some(why) = refused {
            // It can come in the middle of something, so screen readers say it at once.
            form.status("closed", why.message(), false);
            return form.done();
        }
        if let Some(trouble) = trouble {
            form.status("status", trouble, false);
        }
        // What didn't work is said once, and stays until the next change.
        let notice = self.notice.clone();
        if let Some(notice) = notice.filter(|notice| problem.as_deref() != Some(&**notice)) {
            form.status("notice", notice, false);
        }
        if let Some(problem) = problem {
            form.status("problem", problem, true);
        } else if busy {
            form.status("busy", "One moment…", false);
        }
        pages::draw(self, &page, &mut form);
        form.done()
    }

    fn put_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(wanted) = self.wanted.take() else {
            return;
        };
        // Another tab or window has the keyboard, and keeps it.
        if !self.focus_is_here(w, cx) {
            return;
        }
        let handle = match wanted {
            Wanted::Page => Some(self.focus.clone()),
            Wanted::Proof => {
                let typed = self.typed.get(PROOF);
                typed.map(|typed| typed.input.focus_handle(cx))
            }
        };
        match handle {
            Some(handle) => w.focus(&handle, cx),
            // It can take a moment until the server has said what it wants.
            None => self.wanted = Some(wanted),
        }
    }

    fn is_proving(&self, cx: &App) -> bool {
        let model = self.model.as_ref();
        let proof = model.and_then(|model| model.read(cx).settings.proof());
        proof.is_some_and(|proof| Some(&proof.page) == self.page.as_ref())
    }

    /// Whether the keyboard is in this tab, or was in something of it that is gone.
    fn focus_is_here(&self, w: &Window, cx: &App) -> bool {
        self.focus.contains_focused(w, cx) || w.focused(cx).is_none()
    }

    /// Everything on every page that isn't saved.
    fn unsaved(&self, cx: &App) -> Option<SharedString> {
        let model = self.model.as_ref()?.read(cx);
        let pages = model.settings.changed_pages();
        let kept = pages
            .iter()
            .filter_map(|page| Some((page, model.settings.keep(page)?)));
        let kept: Vec<_> = kept.collect();
        if kept.is_empty() {
            return None;
        }
        serde_json::to_string(&kept).ok().map(Into::into)
    }

    fn take_over(&mut self, moved: &str, cx: &mut Context<Self>) {
        let kept: Vec<(Page, String)> = serde_json::from_str(moved).unwrap_or_default();
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| {
                for (page, text) in &kept {
                    model.settings.restore(page, text);
                }
                cx.notify();
            });
        }
    }
}

/// Whether something with a page of its own is made on that one.
fn is_made_on(made: &Page, from: &Page) -> bool {
    matches!(
        (made, from),
        (Page::Channel(_), Page::Channels)
            | (Page::Role(_), Page::Roles)
            | (Page::Bot(_), Page::Bots)
    )
}

impl Render for View {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = |this: &Self, name: &str| this.host.control_id(&format!("settings.{name}"));
        let proves = self.is_proving(cx);
        if proves != self.proves {
            self.proves = proves;
            self.typed.remove(PROOF);
            self.wanted = Some(if proves { Wanted::Proof } else { Wanted::Page });
        }
        let body = self.body(w, cx);
        self.look(cx);
        self.put_focus(w, cx);
        let name = if self.feature == ACCOUNT {
            "Account"
        } else {
            "Administration"
        };
        let page = kit::page(id(self, "page"), name)
            .track_focus(&self.focus)
            .track_scroll(&self.scroll)
            .on_key_down(cx.listener(Self::key))
            .child(kit::column().max_w(kit::space(160)).children(body))
            .child(kit::spoken(id(self, "spoken"), self.spoken.clone()));
        div()
            .flex()
            .size_full()
            .child(self.list(cx))
            .child(div().flex_1().min_w_0().h_full().child(page))
    }
}

pub(crate) struct SettingsScreen(pub Entity<View>);

impl Screen for SettingsScreen {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }

    /// The page, because a tab can have gone to another one.
    fn anchor(&self, cx: &App) -> Option<String> {
        let page = self.0.read(cx).page.as_ref()?;
        crate::route_to(page).map(|route| route.to_string().replace('/', "~"))
    }

    fn show(&self, anchor: &str, cx: &mut App) {
        let route = anchor.replace('~', "/").parse().ok();
        let page = route.as_ref().and_then(page_at);
        self.0.update(cx, |view, cx| {
            let own = |page: &Page| (page.area() == Area::Account) == (view.feature == ACCOUNT);
            let Some(page) = page.filter(own) else { return };
            if view.page.as_ref() == Some(&page) {
                return;
            }
            if view.model.is_some() {
                // The shell is being updated, and gets another title from this.
                let view = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = view.update(cx, |view, cx| view.go(page, None, cx));
                });
            } else {
                view.page = Some(page);
            }
        });
    }

    fn draft(&self, cx: &App) -> Option<SharedString> {
        let view = self.0.read(cx);
        view.moved.clone().or_else(|| view.unsaved(cx))
    }

    fn restore_draft(&self, draft: &SharedString, cx: &mut App) {
        self.0.update(cx, |view, cx| {
            if view.model.is_some() {
                view.take_over(draft, cx);
            } else {
                view.moved = Some(draft.clone());
            }
        });
    }

    fn draft_in_words(&self, cx: &App) -> Option<SharedString> {
        let kept: Vec<(Page, String)> = serde_json::from_str(&self.draft(cx)?).ok()?;
        let texts = kept.iter().map(|(page, kept)| {
            let texts = aulora_settings::words_in(kept).join("\n");
            format!("{}\n{texts}", page.title())
        });
        Some(texts.collect::<Vec<_>>().join("\n\n").into())
    }

    /// [`Screen::draft`] has all of it.
    fn revision(&self, _: &App) -> u64 {
        0
    }

    /// Another tab with settings of this account still has it all.
    fn unsaved(&self, cx: &App) -> bool {
        let view = self.0.read(cx);
        let last = view.model.as_ref().map(|model| model.read(cx).views);
        last.is_none_or(|views| views <= 1) && self.draft(cx).is_some()
    }

    fn shared(&self, cx: &App) -> Option<(EntityId, usize)> {
        let model = self.0.read(cx).model.as_ref()?;
        let views = model.read(cx).views;
        (views > 1 && self.draft(cx).is_some()).then(|| (model.entity_id(), views))
    }
}
