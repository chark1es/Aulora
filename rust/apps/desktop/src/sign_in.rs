//! The page for adding a server and signing in to it. It covers a window, and always while
//! nobody is signed in. `aulora-account` decides on the steps, and this draws them.
use crate::{
    past::{On, PastView, TITLE as PAST},
    people::People,
};
use aulora_account::{Accounts, Act, Enter, Problem};
use aulora_api_client::sign_in::{NewOwner, Step};
use aulora_ui_gpui::{
    Field, Shell,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Modifiers,
    SharedString, Stateful, Subscription, WeakEntity, Window, div, prelude::*,
};

/// Which step is on screen. Another one starts at its first field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// The saved sign-ins are on their way.
    Opening,
    /// They are there and can't be opened now.
    Stuck,
    Address,
    Asking,
    Ways,
    Claim,
    Register,
    Code,
    Forgot,
    LinkSent,
    Browser,
}

fn place(accounts: &Accounts) -> Place {
    if accounts.is_stuck() {
        return Place::Stuck;
    }
    let Some(enter) = accounts.enter() else {
        return Place::Opening;
    };
    match enter.rules().map(|rules| rules.step()) {
        None => Place::Address,
        Some(Step::Asking) => Place::Asking,
        // The next frame no longer has this page.
        Some(Step::Ways | Step::Done) => Place::Ways,
        Some(Step::Claim) => Place::Claim,
        Some(Step::Register) => Place::Register,
        Some(Step::Verify { .. } | Step::Factor) => Place::Code,
        Some(Step::Forgot) => Place::Forgot,
        Some(Step::LinkSent { .. }) => Place::LinkSent,
        Some(Step::Browser) => Place::Browser,
    }
}

/// What a button does.
#[derive(Clone)]
enum Press {
    Submit,
    Retry,
    Resend,
    Register,
    Forgot,
    Provider(String),
    Back,
    /// Tries the key store again.
    Recall,
    /// Signs in anew without what the key store has.
    StartOver,
    Diagnostics,
    /// The server wants a newer app.
    Updates,
    /// One that somebody had in the 1.x app.
    Workspace(String),
    /// What they wrote there and never sent.
    Past,
}

struct Button {
    id: &'static str,
    words: SharedString,
    kind: Kind,
    press: Press,
}

/// One step, as it is drawn.
struct Page {
    title: &'static str,
    text: Vec<SharedString>,
    buttons: Vec<Button>,
}

impl Page {
    fn new(title: &'static str) -> Self {
        Self {
            title,
            text: vec![],
            buttons: vec![],
        }
    }

    fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text.push(text.into());
        self
    }

    fn button(
        mut self,
        id: &'static str,
        words: impl Into<SharedString>,
        kind: Kind,
        press: Press,
    ) -> Self {
        self.buttons.push(Button {
            id,
            words: words.into(),
            kind,
            press,
        });
        self
    }
}

pub struct SignIn {
    people: Entity<People>,
    shell: WeakEntity<Shell>,
    focus: FocusHandle,
    place: Place,
    address: Field,
    token: Field,
    workspace: Field,
    name: Field,
    email: Field,
    password: Field,
    new_password: Field,
    code: Field,
    /// In place of the step.
    past: Option<Entity<PastView>>,
    _follows: Subscription,
}

impl SignIn {
    pub fn new(
        people: Entity<People>,
        shell: WeakEntity<Shell>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let place = place(people.read(cx).accounts());
        Self {
            _follows: cx.observe_in(&people, w, |this, _, w, cx| this.follow(w, cx)),
            people,
            shell,
            focus: cx.focus_handle(),
            place,
            address: Field::line("sign-in.address", "Server address", cx)
                .placeholder("chat.example.com", cx),
            token: Field::line("sign-in.token", "Setup token", cx),
            workspace: Field::line("sign-in.workspace", "Name of the workspace", cx),
            name: Field::line("sign-in.name", "Your name", cx),
            email: Field::line("sign-in.email", "Email", cx),
            password: Field::password("sign-in.password", "Password", cx),
            new_password: Field::password("sign-in.new-password", "New password", cx),
            code: Field::line("sign-in.code", "Code", cx),
            past: None,
        }
    }

    /// Where the keyboard goes first. Without a field that is the page, and Tab leads to the first
    /// button from there.
    pub fn first(&self, cx: &App) -> FocusHandle {
        match self.shown_fields(cx).first() {
            Some(field) => field.focus_handle(cx),
            None => self.focus.clone(),
        }
    }

    fn fields(&self) -> Vec<&Field> {
        if self.past.is_some() {
            return vec![];
        }
        match self.place {
            Place::Address => vec![&self.address],
            Place::Claim => vec![
                &self.token,
                &self.workspace,
                &self.name,
                &self.email,
                &self.new_password,
            ],
            Place::Register => vec![&self.name, &self.email, &self.new_password],
            Place::Code => vec![&self.code],
            Place::Forgot => vec![&self.email],
            Place::Ways => vec![&self.email, &self.password],
            _ => vec![],
        }
    }

    fn follow(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let now = place(self.people.read(cx).accounts());
        if now != self.place {
            self.place = now;
            self.past = None;
            // Neither is of any use at another step.
            for field in [&self.token, &self.password, &self.new_password, &self.code] {
                field.clear(w, cx);
            }
            w.focus(&self.first(cx), cx);
        }
        cx.notify();
    }

    fn press(&mut self, press: Press, w: &mut Window, cx: &mut Context<Self>) {
        let people = self.people.clone();
        match press {
            Press::Submit => self.submit(cx),
            Press::Retry => people.update(cx, |people, cx| people.act(Act::Retry, cx)),
            Press::Resend => people.update(cx, |people, cx| people.act(Act::Resend, cx)),
            Press::Register => people.update(cx, |people, cx| people.act(Act::ShowRegister, cx)),
            Press::Forgot => people.update(cx, |people, cx| people.act(Act::ShowForgot, cx)),
            Press::Provider(id) => {
                people.update(cx, |people, cx| people.act(Act::Provider(&id), cx));
            }
            Press::Back if self.past.take().is_some() => {
                w.focus(&self.first(cx), cx);
                cx.notify();
            }
            Press::Workspace(address) => {
                self.address.set_value(address, cx);
                self.submit(cx);
            }
            Press::Past => {
                let on = On::Cover(self.shell.clone());
                let past = cx.new(|cx| PastView::new(people, on, cx));
                w.focus(&past.focus_handle(cx), cx);
                self.past = Some(past);
                cx.notify();
            }
            Press::Back => people.update(cx, |people, cx| people.back(cx)),
            Press::Recall => people.update(cx, |people, cx| {
                people.run(|accounts, _| accounts.recall_again(), cx);
            }),
            Press::StartOver => people.update(cx, |people, cx| {
                people.run(Accounts::start_over, cx);
            }),
            Press::Diagnostics | Press::Updates => {
                let screen = match press {
                    Press::Updates => "updates",
                    _ => "diagnostics",
                };
                let (window, shell) = (w.window_handle(), self.shell.clone());
                people.update(cx, |people, cx| {
                    // Beside other servers this page goes away by itself.
                    if people.has_others() {
                        people.back(cx);
                    } else {
                        people.lift(window.window_id(), cx);
                    }
                });
                // Once the page has gone.
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, w, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.set_cover(None, w, cx);
                            shell.run_command(screen, w, cx);
                        })
                    });
                });
            }
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let get = |field: &Field| field.value(cx);
        let (address, name, email) = (get(&self.address), get(&self.name), get(&self.email));
        let (password, new_password) = (get(&self.password), get(&self.new_password));
        let (code, token) = (get(&self.code), get(&self.token));
        let workspace = get(&self.workspace);
        let act = match self.place {
            Place::Address => Act::Address(&address),
            Place::Ways => Act::Password {
                email: &email,
                password: &password,
            },
            Place::Claim => Act::Claim(NewOwner {
                token: &token,
                workspace: &workspace,
                name: &name,
                email: &email,
                password: &new_password,
            }),
            Place::Register => Act::Register {
                name: &name,
                email: &email,
                password: &new_password,
            },
            Place::Code => Act::Code(&code),
            Place::Forgot => Act::Forgot(&email),
            _ => return,
        };
        let people = self.people.clone();
        people.update(cx, |people, cx| people.act(act, cx));
    }

    /// Enter in a field does what the main button does. On a button it is that button's.
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers != Modifiers::default() || event.is_held {
            return;
        }
        let typing = self.shown_fields(cx).into_iter();
        let typing = typing.map(|field| field.focus_handle(cx));
        let typing = typing.collect::<Vec<_>>().iter().any(|it| it.is_focused(w));
        match stroke.key.as_str() {
            "enter" if typing && !self.is_busy(cx) => self.submit(cx),
            "escape" if self.goes_back(cx) => self.press(Press::Back, w, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn is_busy(&self, cx: &App) -> bool {
        let accounts = self.people.read(cx).accounts();
        accounts.enter().is_some_and(Enter::is_busy)
    }

    fn goes_back(&self, cx: &App) -> bool {
        if self.past.is_some() {
            return true;
        }
        match self.place {
            Place::Opening | Place::Stuck => false,
            Place::Address => self.people.read(cx).has_others(),
            _ => true,
        }
    }

    /// The server's address, for every step after it was chosen.
    fn host(&self, cx: &App) -> Option<SharedString> {
        let origin = self.people.read(cx).accounts().enter()?.rules()?.origin();
        let origin = origin.as_str();
        let host = origin.split_once("://").map_or(origin, |(_, host)| host);
        Some(host.to_owned().into())
    }

    /// The way in, with what the 1.x app has left.
    fn first_page(&self, cx: &App) -> Page {
        let people = self.people.read(cx);
        let mut page = Page::new("Add a workspace")
            .text("Enter the address of your workspace’s server.")
            .button("go", "Continue", Kind::Main, Press::Submit);
        let Some(past) = people.past() else {
            return page;
        };
        if !past.workspaces().is_empty() {
            page = page.text("Or choose one that you had in the earlier app, and sign in again.");
        } else if past.is_unlisted() {
            page = page.text(
                "This computer had an earlier Aulora, and it left no list of your workspaces. Use \
                 the address that you open in a browser.",
            );
        }
        if past.is_older() {
            page = page.text(aulora_from_1x::OLDER);
        }
        for one in past.elsewhere() {
            page = page.text(one.words());
        }
        if past.is_unreadable() {
            page = page.text(aulora_from_1x::UNREADABLE);
        }
        for one in past.workspaces() {
            let host = one.address.split_once("://");
            let host = host.map_or(&*one.address, |(_, host)| host);
            let press = Press::Workspace(one.address.clone());
            page = page.button(
                "workspace",
                format!("{} ({host})", one.name),
                Kind::Other,
                press,
            );
        }
        match past.work().count() {
            0 => page,
            many => page.button("past", format!("{PAST} ({many})"), Kind::Quiet, Press::Past),
        }
    }

    fn page(&self, cx: &App) -> Page {
        let accounts = self.people.read(cx).accounts();
        let rules = accounts.enter().and_then(Enter::rules);
        let methods = rules.and_then(|rules| rules.methods());
        let busy = self.is_busy(cx);
        match self.place {
            Place::Opening => Page::new("Aulora").text("One moment…"),
            Place::Stuck => Page::new("Aulora")
                .text(
                    "This computer’s key store doesn’t answer, so your sign-ins can’t be opened \
                     now. They’re still there.",
                )
                .button("retry", "Try again", Kind::Main, Press::Recall)
                .button(
                    "anew",
                    "Sign in again instead",
                    Kind::Quiet,
                    Press::StartOver,
                ),
            Place::Address => self.first_page(cx),
            Place::Asking if busy => Page::new("Sign in"),
            Place::Asking => {
                Page::new("Sign in").button("retry", "Try again", Kind::Main, Press::Retry)
            }
            Place::Ways => {
                let mut page = Page::new("Sign in");
                let Some(methods) = methods else { return page };
                if methods.local {
                    page = page
                        .button("go", "Sign in", Kind::Main, Press::Submit)
                        .button(
                            "forgot",
                            "Forgot your password?",
                            Kind::Quiet,
                            Press::Forgot,
                        );
                }
                if methods.register {
                    let words = "Create an account";
                    page = page.button("register", words, Kind::Quiet, Press::Register);
                }
                for provider in &methods.providers {
                    let words = format!("Continue with {}", provider.name);
                    let press = Press::Provider(provider.id.clone());
                    page = page.button("provider", words, Kind::Other, press);
                }
                if page.buttons.is_empty() {
                    page = page.text("This server has no way to sign in. Ask its operator.");
                }
                page
            }
            Place::Claim => {
                let least = methods.map_or(0, |methods| methods.min_password_length);
                Page::new("Set up this server")
                    .text(
                        "Nobody owns this server yet. You’ll be its first owner, and can invite \
                         everyone else afterwards. Its installer has printed the setup token.",
                    )
                    .text(format!("The password needs at least {least} characters."))
                    .button("go", "Set up", Kind::Main, Press::Submit)
            }
            Place::Register => {
                let least = methods.map_or(0, |methods| methods.min_password_length);
                Page::new("Create an account")
                    .text(format!("The password needs at least {least} characters."))
                    .button("go", "Create account", Kind::Main, Press::Submit)
            }
            Place::Code => match rules.map(|rules| rules.step()) {
                Some(Step::Verify { email }) => Page::new("Confirm your address")
                    .text(format!("Enter the code that was mailed to {email}."))
                    .button("go", "Confirm", Kind::Main, Press::Submit)
                    .button("resend", "Send it again", Kind::Quiet, Press::Resend),
                _ => Page::new("Second step")
                    .text("Enter the code from your authenticator app, or a backup code.")
                    .button("go", "Continue", Kind::Main, Press::Submit),
            },
            Place::Forgot => Page::new("Forgot your password?")
                .text("You’ll get a link to choose a new password.")
                .button("go", "Send the link", Kind::Main, Press::Submit),
            Place::LinkSent => {
                let email = match rules.map(|rules| rules.step()) {
                    Some(Step::LinkSent { email }) => email.as_str(),
                    _ => "this address",
                };
                Page::new("Check your mail").text(format!(
                    "If {email} has an account, a link is on its way. Choose a new password \
                     there, and then sign in here."
                ))
            }
            Place::Browser => {
                Page::new("Sign in").text("Go on in your browser. It leads back here.")
            }
        }
    }

    /// Only the ways that the server has are shown, also of the fields.
    fn shown_fields(&self, cx: &App) -> Vec<&Field> {
        let accounts = self.people.read(cx).accounts();
        let rules = accounts.enter().and_then(Enter::rules);
        let methods = rules.and_then(|rules| rules.methods());
        if self.place == Place::Ways && !methods.is_some_and(|methods| methods.local) {
            return vec![];
        }
        self.fields()
    }

    fn button(&self, at: usize, button: Button, busy: bool, cx: &Context<Self>) -> Stateful<Div> {
        let Button {
            id,
            words,
            kind,
            press,
        } = button;
        // Several providers have the same kind of button.
        let id = format!("sign-in.{id}.{at}");
        let colors = self.colors(cx);
        // Going to a browser can take long, and nobody has to wait for it.
        let enabled = !busy;
        kit::button(colors, id, words, kind, enabled).when(enabled, |x| {
            x.on_click(cx.listener(move |this, _, w, cx| this.press(press.clone(), w, cx)))
        })
    }

    fn colors(&self, cx: &App) -> &'static aulora_tokens::Palette {
        let shell = self.shell.read_with(cx, |shell, _| shell.cover_colors());
        shell.unwrap_or(aulora_tokens::Scheme::Dark.palette())
    }

    fn status(&self, cx: &App) -> Option<AnyElement> {
        let colors = self.colors(cx);
        let (words, problem): (SharedString, bool) = if self.is_busy(cx) {
            ("One moment…".into(), false)
        } else {
            let accounts = self.people.read(cx).accounts();
            let problem = accounts.enter()?.problem()?;
            (problem.message().to_owned().into(), true)
        };
        Some(kit::status(colors, "sign-in.status", words, problem).into_any_element())
    }
}

impl Focusable for SignIn {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SignIn {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors(cx);
        if let Some(past) = &self.past {
            let back = kit::button(colors, "sign-in.back", "Back", Kind::Other, true)
                .on_click(cx.listener(|this, _, w, cx| this.press(Press::Back, w, cx)));
            return div()
                .id("sign-in.past")
                .on_key_down(cx.listener(Self::key))
                .flex()
                .flex_col()
                .size_full()
                .child(div().flex_none().p_4().child(back))
                .child(div().flex_1().min_h_0().child(past.clone()));
        }
        let busy = self.is_busy(cx);
        let page = self.page(cx);
        let fields = self.shown_fields(cx).into_iter();
        let fields: Vec<_> = fields
            .map(|field| field.show(colors, w, cx).into_any_element())
            .collect();
        let buttons = page.buttons.into_iter().enumerate();
        let buttons: Vec<_> = buttons
            .map(|(at, button)| self.button(at, button, busy, cx))
            .collect();
        let enter = self.people.read(cx).accounts().enter();
        let old = !busy && enter.is_some_and(|it| it.problem() == Some(Problem::OldApp));
        let update = old.then(|| {
            kit::button(colors, "sign-in.update", "Update Aulora", Kind::Other, true)
                .on_click(cx.listener(|this, _, w, cx| this.press(Press::Updates, w, cx)))
        });
        let back = self.goes_back(cx).then(|| {
            let words = match self.place {
                Place::Address | Place::Browser => "Cancel",
                _ => "Back",
            };
            kit::button(colors, "sign-in.back", words, Kind::Quiet, true)
                .on_click(cx.listener(|this, _, w, cx| this.press(Press::Back, w, cx)))
        });
        // Whoever can't sign in may have to send a report.
        let help = (!self.people.read(cx).has_others()).then(|| {
            kit::button(colors, "sign-in.help", "Diagnostics", Kind::Quiet, true)
                .on_click(cx.listener(|this, _, w, cx| this.press(Press::Diagnostics, w, cx)))
        });
        kit::page("sign-in", page.title)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                kit::column()
                    .child(kit::title("sign-in.title", page.title))
                    .children(
                        self.host(cx)
                            .map(|host| kit::paragraph("sign-in.host", host)),
                    )
                    .children(
                        page.text
                            .into_iter()
                            .enumerate()
                            .map(|(at, words)| kit::paragraph(format!("sign-in.text.{at}"), words)),
                    )
                    .children(self.status(cx))
                    .children(fields)
                    .children(buttons)
                    .children(update)
                    .children(back)
                    .children(help),
            )
    }
}
