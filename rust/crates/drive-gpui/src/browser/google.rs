//! Google Drive on the first page: whether it is connected, what was picked there and what can
//! become of it, the person's Google documents, and what the sync has to tell. Connecting,
//! picking and disconnecting open the browser, and belong to the page for connected accounts.

use aulora_api::{
    connections::State,
    files::{GoogleFile, Notice, Picked, PickedUse},
};
use aulora_client_files::link::depth;
use aulora_workspace::Route;

use super::*;

/// The page for connected accounts.
const CONNECTIONS: &str = "connections";
const COPIES: &str = "A copy goes to My files, and not into a channel yet: a picture can say where it was \
                      taken, and nobody has looked at it.";

/// How Google Drive stands, and what opens the page where that can change.
fn standing(state: State) -> (&'static str, Option<&'static str>) {
    match state {
        State::Unavailable => ("Google Drive isn’t set up on this server.", None),
        State::NotConnected => (
            "Connect Google Drive to link files with it and to open Google documents here. Aulora \
             sees only what you pick.",
            Some("Connect Google Drive"),
        ),
        State::Lost => (
            "Google has ended the connection. Connect again with the same account.",
            Some("Connect again"),
        ),
        State::Active => ("", Some("Pick files, or disconnect")),
    }
}

impl Browser {
    /// Looks up what was picked, once for each time that somebody comes here.
    pub(super) fn look_for_picks(&mut self, cx: &mut Context<Self>) {
        if !self.drive(cx).is_some_and(Drive::is_online) {
            // An answer that was on its way never comes.
            self.has_picks = false;
            return;
        }
        let connected = |drive: &Drive| drive.google().is_connected();
        let ready = self.section == Section::Google && self.drive(cx).is_some_and(connected);
        if ready && !std::mem::replace(&mut self.has_picks, true) {
            self.files.update(cx, |files, cx| {
                files.call(cx, |drive, now| drive.ask_picks(now));
            });
        }
    }

    fn begin_link(&mut self, pick: &Picked, cx: &mut Context<Self>) {
        self.files.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.ask_terms(pick, now));
        });
        self.form = Some(Form::Link(pick.clone(), None));
        self.next = Some(self.forms.clone());
        cx.notify();
    }

    /// Google Drive didn't answer. The place that was chosen stays.
    fn ask_again(&mut self, cx: &mut Context<Self>) {
        let Some(Form::Link(pick, _)) = &self.form else {
            return;
        };
        let pick = pick.clone();
        self.files.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.ask_terms(&pick, now));
        });
        self.next = Some(self.forms.clone());
        cx.notify();
    }

    fn link(&mut self, cx: &mut Context<Self>) {
        let Some(Form::Link(pick, Some(place))) = self.form.take() else {
            return;
        };
        self.next = Some(self.focus.clone());
        self.linking = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.link_pick(&pick, &place, &[], now))
        });
        self.say("Linking the file…", false);
        cx.notify();
    }

    fn import(&mut self, pick: &Picked, cx: &mut Context<Self>) {
        // Where others can read it, a picture could tell them its place, and nobody has looked.
        let place = FilePlace::Private;
        self.making = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.import_pick(pick, &place, &[], now))
        });
        self.say("Copying the file from Google Drive…", false);
        cx.notify();
    }

    fn act_on(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Drive, aulora_drive::Now) -> (u64, aulora_drive::Out),
    ) {
        let act = self.files.update(cx, |files, cx| files.with(cx, call));
        self.acts.extend(act);
        self.said = None;
        cx.notify();
    }

    fn opens(
        &self,
        name: &str,
        words: &str,
        spoken: String,
        route: Option<Route>,
        cx: &App,
    ) -> Stateful<Div> {
        let host = self.host.clone();
        kit::button(
            self.host.colors(cx),
            self.id(name),
            words.to_owned(),
            Kind::Other,
            true,
        )
        .aria_label(spoken)
        .on_click(move |event: &ClickEvent, w, cx| {
            if let Some(route) = &route {
                host.open(route, place_of(event, cx), w, cx);
            }
        })
    }

    pub(super) fn google(&self, drive: &Drive, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let google = drive.google();
        let mut all: Vec<AnyElement> = vec![];
        let Some(connection) = google.connection() else {
            let words = if drive.is_online() {
                "Loading…"
            } else {
                "Google Drive needs a connection."
            };
            all.push(kit::status(colors, self.id("google"), words, false).into_any_element());
            return all;
        };
        let (words, way) = standing(connection.state);
        let who = connection.account.as_ref().map(|account| &account.name);
        let words = match who.filter(|_| connection.state == State::Active) {
            Some(who) => format!("Connected as {who}."),
            None => words.to_owned(),
        };
        let lost = connection.state == State::Lost;
        all.push(kit::status(colors, self.id("google"), words, lost).into_any_element());
        all.extend(way.map(|words| {
            let route = Route::home(CONNECTIONS).ok();
            let button = self.opens("google.connect", words, words.to_owned(), route, cx);
            div().flex().py_2().child(button).into_any_element()
        }));
        if google.is_connected() {
            all.push(self.heading("picks", "Picked in Google Drive"));
            match google.picks() {
                None => all.push(self.note("picks", "Loading…")),
                Some([]) => {
                    let words = "Nothing yet. What you pick stays here for a day.";
                    all.push(self.note("picks", words));
                }
                Some(picks) => {
                    all.push(self.note("picks", COPIES));
                    let rows = picks.iter().enumerate();
                    all.extend(rows.map(|(at, pick)| self.pick(at, pick, cx).into_any_element()));
                }
            }
        }
        all.push(self.heading("documents", "Google documents"));
        if google.files().is_empty() {
            all.push(self.note("documents", Section::Google.empty()));
        }
        let docs = google.files().iter();
        all.extend(docs.map(|one| self.google_doc(one, cx).into_any_element()));
        if !google.notices().is_empty() {
            all.push(self.heading("notices", "What happened to linked files"));
            let notices = google.notices().iter().enumerate();
            all.extend(notices.map(|(at, one)| self.notice(at, one, cx).into_any_element()));
        }
        all
    }

    fn heading(&self, name: &str, words: &'static str) -> AnyElement {
        kit::section(self.id(&format!("google.{name}")), words)
            .pt_4()
            .into_any_element()
    }

    fn note(&self, name: &str, words: &'static str) -> AnyElement {
        let id = self.id(&format!("google.{name}.note"));
        div()
            .text_size(kit::small())
            .child(kit::paragraph(id, words))
            .into_any_element()
    }

    fn pick(&self, at: usize, pick: &Picked, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let seen = pick.seen.as_ref();
        let name = seen.and_then(|seen| seen.name.clone());
        let name = name.map_or("A file without a name".to_owned(), |name| clean(&name));
        let can = seen.map_or(PickedUse::Nothing, |seen| seen.can);
        let why = match seen {
            Some(seen) => seen.why.clone(),
            None => Some("Google Drive doesn’t answer for this file right now.".into()),
        };
        let button =
            |key: &str, words: &'static str, act: fn(&mut Self, &Picked, &mut Context<Self>)| {
                let own = pick.clone();
                let id = format!("pick.{at}.{key}");
                self.button(&id, words, true, cx, move |this, cx| act(this, &own, cx))
                    .aria_label(format!("{words}: {name}"))
            };
        let linked = pick.linked.as_ref().map(|file| {
            let spoken = format!("Open {name}");
            let route = route_to("file", file);
            self.opens(&format!("pick.{at}.open"), "Open", spoken, route, cx)
        });
        let link = (can == PickedUse::Link && linked.is_none())
            .then(|| button("link", "Keep linked", Self::begin_link));
        let copy = matches!(can, PickedUse::Link | PickedUse::Copy)
            .then(|| button("copy", "Copy to My files", Self::import));
        let add = (can == PickedUse::Google).then(|| {
            button("add", "Add to my documents", |this, pick, cx| {
                this.act_on(cx, |drive, now| drive.add_pick(pick, now));
            })
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_2()
            .py_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(kit::paragraph(self.id(&format!("pick.{at}")), name.clone()))
                    .children(
                        why.map(|why| kit::note(colors, self.id(&format!("pick.{at}.why")), why)),
                    ),
            )
            .children(linked)
            .children(link)
            .children(copy)
            .children(add)
    }

    fn google_doc(&self, one: &GoogleFile, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let now = self.files.read(cx).server_time(cx);
        let name = one.name.clone().unwrap_or_else(|| "Unreadable name".into());
        let words = if one.connected {
            let changed = crate::section::moment(one.modified_at, now, &self.zone);
            let doc = self.drive(cx).and_then(|drive| drive.doc(&one.id));
            let waits = doc.is_some_and(|doc| doc.stop().is_some());
            let waits = if waits {
                ". Something that you wrote waits for you"
            } else {
                ""
            };
            format!("Changed {changed}{waits}")
        } else {
            "Pick it in Google Drive again to open it".into()
        };
        let (own, id) = (self.id(&format!("google.{}", one.id)), one.id.clone());
        let line = |x: Div| {
            x.child(div().w_full().truncate().child(name.clone()))
                .child(kit::muted(colors, words.clone()))
        };
        let entry = if one.connected {
            let (host, id) = (self.host.clone(), id.clone());
            kit::entry(colors, own.clone(), format!("{name}, {words}"))
                .child(line(div().w_full()))
                .on_click(move |event: &ClickEvent, w, cx| {
                    if let Some(route) = route_to("google", &id) {
                        host.open(&route, place_of(event, cx), w, cx);
                    }
                })
                .into_any_element()
        } else {
            div()
                .px_2()
                .py_2()
                .child(kit::paragraph(own.clone(), name.clone()))
                .child(kit::note(colors, format!("{own}.why"), words.clone()))
                .into_any_element()
        };
        let remove = self
            .button(
                &format!("google.{id}.remove"),
                "Take off the list",
                true,
                cx,
                move |this, cx| {
                    this.act_on(cx, |drive, now| drive.remove_doc(&id, now));
                },
            )
            .aria_label(format!(
                "Take {name} off the list. It stays in Google Drive."
            ));
        div()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .child(div().flex_1().min_w_0().child(entry))
            .child(remove)
    }

    fn notice(&self, at: usize, one: &Notice, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let now = self.files.read(cx).server_time(cx);
        let when = crate::section::moment(one.at, now, &self.zone);
        let spoken = format!("Open the file. {}", one.lines.join(" "));
        let route = route_to("file", &one.file);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_2()
            .py_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(one.lines.iter().enumerate().map(|(row, line)| {
                        kit::paragraph(self.id(&format!("notice.{at}.{row}")), line.clone())
                    }))
                    .child(kit::note(
                        colors,
                        self.id(&format!("notice.{at}.when")),
                        when,
                    )),
            )
            .child(self.opens(&format!("notice.{at}"), "Open the file", spoken, route, cx))
    }

    /// What linking means, in full, and where the file goes. Nothing is linked before somebody
    /// has seen the words and has chosen a place.
    pub(super) fn link_form(
        &self,
        pick: &Picked,
        chosen: Option<&FilePlace>,
        account: &Account,
        cx: &Context<Self>,
    ) -> Div {
        let colors = self.host.colors(cx);
        let terms = self.drive(cx).and_then(|drive| drive.google().terms());
        let name = pick.seen.as_ref().and_then(|seen| seen.name.clone());
        let name = clean(&name.unwrap_or_default());
        let places = places(account).into_iter().map(|(place, words)| {
            let key = match &place {
                FilePlace::Private => "link.private".to_owned(),
                FilePlace::Channel(id) => format!("link.{id}"),
            };
            let is = chosen == Some(&place);
            let kind = if is { Kind::Main } else { Kind::Other };
            kit::button(colors, self.id(&key), words, kind, true)
                .aria_selected(is)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Form::Link(_, to)) = &mut this.form {
                        *to = Some(place.clone());
                    }
                    cx.notify();
                }))
        });
        let history = self.drive(cx);
        let history = history.and_then(|drive| drive.google().history(&pick.drive_file));
        let ready = terms.is_some() && matches!(history, Some(Ok(_))) && chosen.is_some();
        let failed = matches!(history, Some(Err(_)));
        let history = history.map(|known| match known {
            Ok(known) => depth(known),
            Err(why) => format!(
                "Google Drive doesn’t say right now how many versions of this file it has. \
                 The file can be linked once that is known. {why}"
            ),
        });
        let words = "I have read this. Link the file";
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(kit::section(
                self.id("form-title"),
                format!("Keep {name} linked with Google Drive"),
            ))
            .children(
                terms
                    .is_none()
                    .then(|| kit::note(colors, self.id("terms"), "Loading…")),
            )
            .children(
                terms
                    .into_iter()
                    .flat_map(|terms| terms.text.iter().enumerate())
                    .map(|(at, text)| {
                        kit::paragraph(self.id(&format!("terms.{at}")), text.clone())
                    }),
            )
            .children(history.map(|words| kit::paragraph(self.id("link.history"), words)))
            .children(failed.then(|| {
                let again = self.button("link.again", "Try again", true, cx, Self::ask_again);
                div().flex().child(again)
            }))
            .child(kit::note(
                colors,
                self.id("form-note"),
                "Where does it go? In a channel, everybody who sees it can read the file.",
            ))
            .child(div().flex().flex_wrap().gap_2().children(places))
            .child(
                div()
                    .flex()
                    .child(self.button("link.send", words, ready, cx, Self::link)),
            )
    }
}
