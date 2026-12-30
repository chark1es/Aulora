//! An open Google Doc, Sheet or presentation. It stays in Google, and what someone changes here
//! is written there in their own name. What there is and when it is read, the shared state says.

use aulora_account::Account;
use aulora_api::{
    Id,
    documents::{Content, Edits},
    files::{FilePlace, Format, GoogleKind},
};
use aulora_client_edit::{look::Table, region::Region, told::did};
use aulora_client_files::{
    session::{State, Stop},
    view::Overview,
    words::clean,
};
use aulora_drive::{Doc, Drive, Fresh, Say, typed};
use aulora_ui_gpui::{
    features::{Host, Place},
    kit::{self, Row},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent,
    SharedString, Stateful, Subscription, Window, div, prelude::*,
};
use jiff::tz::TimeZone;

use self::beside::{Beside, area_of};
use crate::{
    browser::places,
    find::{Finding, Finds},
    grid::{Grids as _, Part},
    model::{Files, Heard},
    open::{RESCUED, UNKEPT, held_back, state_words, unknown},
    paper::{Held, Paper, Shows, Works},
    region, route_to,
    section::{age, moment},
};

mod beside;

const SAME_CELL: &str = "If you and somebody in Google Sheets change the same cell within the same second, only one \
                         of the two stays. The other is in Google’s version history.";
const NO_COPY: &str = "Its owner allows no copies, so none can be made here.";
const AS_A_WHOLE: &str = "This is all of it, the way Google writes it into an Office file. It can look different than \
                          in Google, and nothing can be changed in it.";
const OLD: &str = "The document has changed since then.";

pub struct DocView {
    files: Entity<Files>,
    host: Host,
    id: Id,
    /// The title that the tab has.
    named: SharedString,
    paper: Paper,
    /// What was typed beside how it is now, after the saving stopped.
    beside: Option<Beside>,
    beside_focus: FocusHandle,
    /// The comparison on which a pointer went down.
    pressed: Option<u64>,
    /// Somebody looks for words in it.
    finding: Option<Finding>,
    /// All of it is shown, to look at, and not the tab that can be changed.
    whole: bool,
    /// The sheet that was on screen before that.
    from: Option<String>,
    /// Someone chooses where a copy of this kind goes.
    copying: Option<Format>,
    /// A copy that is being made.
    making: Option<u64>,
    /// The one that was made last.
    made: Option<Id>,
    said: Option<(SharedString, bool)>,
    zone: TimeZone,
    focus: FocusHandle,
    _follows: [Subscription; 3],
}

impl DocView {
    pub fn new(files: Entity<Files>, host: Host, id: Id, cx: &mut Context<Self>) -> Self {
        files.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.open_doc(&id, now));
        });
        let follows = [
            cx.observe(&files, |this, _, cx| {
                this.follow(cx);
                cx.notify();
            }),
            cx.subscribe(&files, |this, _, heard: &Heard, cx| this.hear(&heard.0, cx)),
            cx.on_release(|this, cx| {
                let id = this.id.clone();
                this.files.update(cx, |files, cx| {
                    files.call(cx, |drive, now| drive.close_doc(&id, now));
                });
            }),
        ];
        // The shell opens the screen, and can't be asked until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, Self::follow);
        });
        Self {
            files,
            host,
            id,
            named: SharedString::default(),
            paper: Paper::new(),
            beside: None,
            beside_focus: cx.focus_handle().tab_stop(true),
            pressed: None,
            finding: None,
            whole: false,
            from: None,
            copying: None,
            making: None,
            made: None,
            said: None,
            zone: TimeZone::system(),
            focus: cx.focus_handle().tab_stop(true),
            _follows: follows,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("google.{name}"))
    }

    fn doc<'a>(&self, cx: &'a App) -> Option<&'a Doc> {
        self.files.read(cx).drive(cx)?.doc(&self.id)
    }

    fn call(
        &self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Drive, aulora_drive::Now) -> aulora_drive::Out,
    ) {
        self.files.update(cx, |files, cx| files.call(cx, call));
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        match say {
            Say::Reread(doc) if *doc == self.id => {
                let types = self
                    .doc(cx)
                    .is_some_and(|doc| doc.unsaved().is_some() && doc.stop().is_none());
                // It is read once more after that is saved.
                if !types && !self.whole {
                    self.paper.grows_old(cx);
                }
                self.follow(cx);
            }
            Say::Saved { act, file, .. } if self.making == Some(*act) => {
                self.making = None;
                self.made = Some(file.clone());
                self.said = Some(("The copy is there.".into(), false));
            }
            Say::Acted {
                act,
                result: Err(why),
            } if self.making == Some(*act) => {
                self.making = None;
                self.said = Some((why.clone().into(), true));
            }
            // The words are nowhere else any more. They stay on screen until someone took them.
            Say::Rescue(all) => {
                let own = all.iter().find(|one| one.file == self.id);
                let Some(own) = own else { return };
                let typed = self.paper.typed(cx);
                self.paper.clear();
                let all: Vec<String> = [Some(own.text.clone()), typed]
                    .into_iter()
                    .flatten()
                    .collect();
                cx.write_to_clipboard(ClipboardItem::new_string(all.join("\n")));
                self.said = Some((RESCUED.into(), true));
            }
            _ => return,
        }
        cx.notify();
    }

    /// Takes over what the shared state has.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc(cx) else {
            // Nobody is signed in there any more.
            self.beside = None;
            return self.paper.clear();
        };
        if doc.fresh().is_gone() {
            self.beside = None;
            let typed = self.paper.typed(cx);
            self.paper.clear();
            if let Some(typed) = typed {
                cx.write_to_clipboard(ClipboardItem::new_string(typed));
                self.said = Some((RESCUED.into(), true));
            }
            return;
        }
        self.compare(doc, region(cx));
        if self.whole {
            if self.take_all(doc, region(cx)) {
                self.count_hits(cx);
            }
        } else if self.paper.held.is_none()
            && doc.is_whole()
            && let Some(content) = doc.content()
        {
            let mut held = Held::new(
                doc.revision().unwrap_or_default().to_owned(),
                content,
                region(cx),
            );
            held.tab = doc.tab().map(str::to_owned);
            let part = doc.cells().map(|(cells, size)| {
                let tab = doc.tab().unwrap_or_default();
                held.tables.retain(|table| table.name == tab);
                if held.tables.is_empty() {
                    held.tables.push(Table::new(tab.to_owned(), region(cx)));
                }
                Part {
                    areas: vec![area_of((cells, size))],
                    size: (size.0 as usize, size.1 as usize),
                }
            });
            self.paper.take_part(held, part);
            // Somebody can have scrolled on since these cells were asked for.
            self.rest_at(cx);
            self.count_hits(cx);
        }
        let name: SharedString = self.name(cx).into();
        if name != self.named {
            self.named = name.clone();
            self.host.set_title(name, cx);
        }
    }

    fn name(&self, cx: &App) -> String {
        let opened = self.doc(cx).and_then(Doc::opened);
        let name = opened.and_then(|opened| opened.file.name.clone());
        clean(&name.unwrap_or_default())
    }

    /// Takes the newest that is here of the document as a whole. False if that is shown already.
    fn take_all(&mut self, doc: &Doc, region: Region) -> bool {
        let all = doc.overview();
        let (Some(at), Some(content)) = (
            all.and_then(Overview::modified_at),
            all.and_then(Overview::content),
        ) else {
            return false;
        };
        let version = at.to_string();
        let held = self.paper.held.as_ref();
        if held.is_some_and(|held| held.version == version) {
            return false;
        }
        let held = Held::new(version, content, region);
        if let Some(from) = self.from.take()
            && let Some(at) = held.tables.iter().position(|table| table.name == from)
        {
            self.paper.table = at;
        }
        self.paper.take(held);
        true
    }

    /// All of the document to look at, or the tab again that can be changed.
    fn show_all(&mut self, whole: bool, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        if self.whole != whole {
            self.from = self.doc(cx).and_then(Doc::tab).map(str::to_owned);
            self.paper.clear();
            self.paper.grid.begin();
            self.whole = whole;
        }
        if whole {
            let id = self.id.clone();
            self.call(cx, |drive, now| drive.show_all(&id, now));
        }
        self.follow(cx);
        cx.notify();
    }

    fn show_tab(&mut self, tab: &str, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        self.paper.clear();
        self.paper.grid.begin();
        let (id, tab) = (self.id.clone(), tab.to_owned());
        self.call(cx, |drive, now| drive.show_tab(&id, tab, now));
        cx.notify();
    }

    fn copy(&mut self, place: &FilePlace, cx: &mut Context<Self>) {
        let Some(format) = self.copying.take() else {
            return;
        };
        let id = self.id.clone();
        self.making = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| {
                drive.copy_doc(&id, format, place, &[], now)
            })
        });
        self.said = Some(("Google is writing the copy…".into(), false));
        cx.notify();
    }

    /// Somebody has looked at what stopped the saving. Only these steps are left of what they typed.
    fn end(&mut self, steps: Option<Edits>, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.call(cx, |drive, now| drive.go_on_doc(&id, steps, now));
        self.paper.grows_old(cx);
        self.follow(cx);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let looks = self.is_looking(w, cx);
        let used = self.find_key(event, w, cx) || self.beside_key(event, w, cx);
        if used || (!looks && self.paper_key(event, w, cx)) {
            cx.stop_propagation();
        }
    }

    // What is drawn.

    fn head(&self, doc: &Doc, account: &Account, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let files = self.files.read(cx);
        let now = files.server_time(cx);
        let online = files.drive(cx).is_some_and(Drive::is_online);
        let opened = doc.opened();
        let (state, problem) = state_words(doc.saving(), online);
        let is_sheet = opened.is_some_and(|it| it.file.kind == GoogleKind::Spreadsheet);
        let formats = opened.map(|it| it.formats.clone()).unwrap_or_default();
        // One in the trash can't be copied either, and says so itself.
        let no_copy = opened.is_some_and(|it| !it.trashed) && formats.is_empty();
        let can_show = !formats.is_empty();
        let notes = [
            age(doc.fresh(), now, &self.zone),
            doc.problem().map(str::to_owned),
            no_copy.then(|| NO_COPY.to_owned()),
            files
                .drive(cx)
                .is_some_and(Drive::is_unkept)
                .then(|| UNKEPT.to_owned()),
            opened.map(|it| {
                let changed = moment(it.file.modified_at, now, &self.zone);
                format!("In Google Drive, changed {changed}")
            }),
            (is_sheet && doc.can_edit() && !self.whole).then(|| SAME_CELL.to_owned()),
        ];
        // It is one button, so it keeps the keyboard.
        let all = match self.whole {
            true => self.press("all", "Back to the document", true, cx, |this, _, cx| {
                this.show_all(false, cx);
            }),
            false => self.press(
                "all",
                "Show all of it",
                can_show && online,
                cx,
                |this, _, cx| {
                    this.show_all(true, cx);
                },
            ),
        };
        let copies = formats.into_iter().map(|format| {
            let words = format!("Copy as {}", format_name(format));
            let id = format!("copy.{}", format_name(format));
            self.press(&id, words, online, cx, move |this, _, cx| {
                this.copying = Some(format);
                cx.notify();
            })
        });
        let copies: Vec<_> = copies.collect();
        let made = self.made.clone().map(|file| {
            let host = self.host.clone();
            self.press("made", "Open the copy", true, cx, move |_, w, cx| {
                if let Some(route) = route_to("file", &file) {
                    host.open(&route, Place::Here, w, cx);
                }
            })
        });
        let form = self.copying.map(|_| {
            let places = places(account).into_iter().map(|(place, words)| {
                let name = match &place {
                    FilePlace::Private => "to.private".to_owned(),
                    FilePlace::Channel(id) => format!("to.{id}"),
                };
                self.press(&name, words, true, cx, move |this, _, cx| {
                    this.copy(&place, cx);
                })
            });
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(kit::space(1))
                .bg(kit::color(colors.surface_2))
                .child(kit::section(
                    self.id("copy-title"),
                    "Where does the copy go?",
                ))
                .child(kit::note(
                    colors,
                    self.id("copy-note"),
                    "In a channel, everybody who sees it can read the copy.",
                ))
                .child(div().flex().flex_wrap().gap_2().children(places))
                .child(
                    self.press("copy-cancel", "Cancel", true, cx, |this, _, cx| {
                        this.copying = None;
                        cx.notify();
                    }),
                )
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(kit::title(self.id("title"), self.name(cx)))
            .child(kit::status(colors, self.id("state"), state, problem))
            .children(
                notes
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(at, words)| kit::note(colors, self.id(&format!("note.{at}")), words)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(all)
                    .children(copies)
                    .children(made),
            )
            .children(form)
    }

    /// What somebody has to know about the document as a whole, and a way to a newer one.
    fn about_all(&self, doc: &Doc, cx: &Context<Self>) -> Option<Div> {
        if !self.whole {
            return None;
        }
        let colors = self.host.colors(cx);
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let (reads, problem) = doc.overview_state();
        let here = doc.overview().is_some();
        let is_old = here && doc.is_overview_old();
        let state = match (reads, problem) {
            (true, _) => Some(("Google is writing it…".to_owned(), false)),
            (false, Some(why)) => Some((why.to_owned(), true)),
            (false, None) => is_old.then(|| (OLD.to_owned(), false)),
        };
        let again = !reads && (is_old || problem.is_some());
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .px_6()
                .py_3()
                .child(kit::note(colors, self.id("all-note"), AS_A_WHOLE))
                .children(doc.unsaved().map(|_| {
                    let words = "What you typed and isn’t saved yet isn’t in it.";
                    kit::note(colors, self.id("all-unsaved"), words)
                }))
                .children(state.map(|(words, problem)| {
                    kit::status(colors, self.id("all-state"), words, problem)
                }))
                .children(again.then(|| {
                    self.press("all-again", "Read it again", online, cx, |this, _, cx| {
                        this.show_all(true, cx);
                    })
                })),
        )
    }

    /// Why nothing is saved, or what others changed at the same time.
    fn stopped(&self, stop: &Stop, doc: &Doc, cx: &Context<Self>) -> Option<Div> {
        let colors = self.host.colors(cx);
        let mut both = vec![];
        let words: String = match stop {
            Stop::Read { review } if review.is_empty() && doc.unsaved().is_none() => return None,
            Stop::Read { review } => {
                both.extend(review.iter().map(|one| {
                    let now = one.now.as_deref().unwrap_or("It isn’t there any more.");
                    format!("You wrote: {} · Now it reads: {now}", one.yours)
                }));
                "Others changed the same thing at the same time.".into()
            }
            Stop::Moved { why, .. } => format!("Your change isn’t in the document. {why}"),
            Stop::Unsure => {
                "Google never said whether your change arrived. Look at the document below.".into()
            }
            Stop::Refused(why) => why.clone(),
            // Google documents have no versions here.
            Stop::Conflict(_) | Stop::Gone => return None,
        };
        let own = doc.unsaved().map(|edits| typed(&edits));
        let mut own = own.unwrap_or_default();
        if let Stop::Read { review } = stop {
            let yours = review.iter().map(|one| one.yours.as_str());
            let all: Vec<&str> = yours.chain([own.as_str()]).collect();
            own = all.join("\n").trim_end().to_owned();
        }
        both.extend(doc.unsaved().iter().flat_map(did));
        // It says all of that, and better.
        let beside = self.drawn_beside(doc, cx);
        if beside.is_some() {
            both.clear();
        }
        let copy = (!own.is_empty()).then(|| {
            self.press("own", "Copy what I typed", true, cx, move |this, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(own.clone()));
                this.said = Some(("Copied.".into(), false));
                cx.notify();
            })
        });
        // Two buttons, so that a pointer that is down on the first one never drops anything.
        let (name, words_on) = match doc.unsaved() {
            Some(_) if copy.is_some() && !self.is_there() => ("drop-mine", "Drop mine"),
            _ => ("go-on", "Go on"),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .px_6()
                .py_3()
                .child(kit::status(colors, self.id("stop"), words, true))
                .children(both.into_iter().enumerate().map(|(at, words)| {
                    kit::paragraph(self.id(&format!("both.{at}")), words).line_clamp(4)
                }))
                .children(beside)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(copy)
                        .child(self.press(name, words_on, true, cx, |this, _, cx| {
                            this.end(None, cx);
                        })),
                ),
        )
    }

    fn tabs(&self, doc: &Doc, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let tabs = doc.tabs();
        if tabs.len() < 2 {
            return None;
        }
        let colors = self.host.colors(cx);
        // Another view can have gone on while somebody changes a line in this one.
        let held = self.paper.held.as_ref();
        let shown = held.and_then(|held| held.tab.as_deref()).or(doc.tab());
        let rows = tabs.iter().enumerate().map(|(at, tab)| {
            let look = Row {
                chosen: shown == Some(tab.id.as_str()),
                ..Row::default()
            };
            let (id, title) = (tab.id.clone(), tab.title.clone());
            let own = self.id(&format!("tab.{at}"));
            kit::row(colors, own, title.clone(), title, look)
                .pl(kit::space(2 + 3 * tab.level.min(5) as u16))
                .on_click(cx.listener(move |this, _, _, cx| this.show_tab(&id, cx)))
        });
        Some(kit::side_list(colors, self.id("tabs"), "Tabs of the document").children(rows))
    }

    fn body(&self, doc: &Doc, w: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(held) = &self.paper.held else {
            if self.whole {
                // What is said above it is enough.
                return div().into_any_element();
            }
            let words = match doc.fresh() {
                Fresh::Old(_) => "Google documents can only be read with a connection.",
                _ => "Loading…",
            };
            let status = kit::status(self.host.colors(cx), self.id("body"), words, false);
            return div().p_6().child(status).into_any_element();
        };
        let in_cells = match self.whole {
            true => matches!(held.content, Content::Grid(_) | Content::Workbook(_)),
            false => doc.cells().is_some(),
        };
        if in_cells {
            self.drawn_table(held, w, cx)
        } else {
            self.drawn_lines(held, w, cx)
        }
    }
}

pub fn format_name(format: Format) -> &'static str {
    match format {
        Format::Docx => "Word",
        Format::Xlsx => "Excel",
        Format::Pptx => "PowerPoint",
        Format::Pdf => "PDF",
        Format::Png => "PNG",
        Format::Jpeg => "JPEG",
        Format::Gif => "GIF",
        Format::Webp => "WebP",
        Format::Text => "text",
        // Google writes none of these, but a newer server can know more.
        Format::Film | Format::Sound | Format::Other => "a file",
    }
}

impl Shows for DocView {
    fn at(&self) -> &Host {
        &self.host
    }

    fn part(&self, name: &str) -> SharedString {
        self.id(name)
    }

    fn paper(&self) -> &Paper {
        &self.paper
    }

    fn paper_mut(&mut self) -> &mut Paper {
        &mut self.paper
    }

    fn title(&self, cx: &App) -> String {
        self.name(cx)
    }

    fn may_change(&self, cx: &App) -> bool {
        let doc = self.doc(cx).filter(|_| !self.whole);
        doc.is_some_and(|doc| doc.can_edit() && !doc.fresh().is_gone())
    }

    fn may_restructure(&self, cx: &App) -> bool {
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let held = self.paper.held.as_ref().map(|held| held.version.as_str());
        let newest = self
            .doc(cx)
            .is_some_and(|doc| doc.saving() == State::Saved && doc.revision() == held);
        online && newest && self.may_change(cx)
    }

    fn send(&mut self, edits: Edits, cx: &mut Context<Self>) -> Result<(), String> {
        let id = self.id.clone();
        let held = self.paper.held.as_ref();
        let seen = held.map(|held| held.version.clone()).unwrap_or_default();
        // Another view can have gone on to another tab.
        let tab = held.and_then(|held| held.tab.clone());
        let result = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| {
                drive.edit_doc(&id, &seen, tab.as_deref(), edits, now)
            })
        });
        result.unwrap_or_else(|| Err("You aren’t signed in here any more.".into()))
    }

    fn complain(&mut self, why: String) {
        self.said = Some((why.into(), true));
    }

    fn caught_up(&mut self, cx: &mut Context<Self>) {
        self.follow(cx);
    }

    fn read_cells(&mut self, at: (u32, u32), count: (u32, u32), cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.call(cx, |drive, now| drive.show_cells(&id, at, count, now));
    }

    fn rest(&self) -> FocusHandle {
        self.focus.clone()
    }
}

impl Finds for DocView {
    fn finding(&self) -> Option<&Finding> {
        self.finding.as_ref()
    }

    fn finding_mut(&mut self) -> &mut Option<Finding> {
        &mut self.finding
    }

    fn after_find(&self, _: &Context<Self>) -> FocusHandle {
        self.focus.clone()
    }

    fn can_show_all(&self, cx: &Context<Self>) -> bool {
        let opened = self.doc(cx).and_then(Doc::opened);
        opened.is_some_and(|opened| !opened.formats.is_empty())
    }
}

impl Works for DocView {
    fn revision(&self, cx: &App) -> u64 {
        let chosen = self.beside.as_ref().map_or(0, Beside::revision);
        self.paper.revision(cx).wrapping_add(chosen)
    }

    fn find(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.begin_find(w, cx)
    }
}

impl Focusable for DocView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DocView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cx = &*cx;
        let colors = self.host.colors(cx);
        let page = div()
            .id(self.id("page"))
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(kit::color(colors.chat))
            .on_key_down(cx.listener(Self::key));
        let files = self.files.read(cx);
        let (Some(account), Some(doc)) = (files.account(cx), self.doc(cx)) else {
            return page;
        };
        let said = self.said.clone().map(|(words, problem)| {
            let status = kit::status(colors, self.id("said"), words, problem);
            div().px_6().py_2().child(status)
        });
        if let Fresh::Gone(why) = doc.fresh() {
            let status = kit::status(colors, self.id("gone"), why.clone(), true);
            return page.children(said).child(div().p_6().child(status));
        }
        let unkept = files.drive(cx).is_some_and(Drive::is_unkept);
        let stop = match doc.stop() {
            Some(stop) => self.stopped(stop, doc, cx),
            None => doc.unsaved().filter(|_| unkept).map(|edits| {
                held_back(self, &edits, cx, |this| {
                    this.said = Some(("Copied.".into(), false));
                })
            }),
        };
        page.child(self.head(doc, account, cx))
            .children(said)
            .children(doc.is_unknown().then(|| {
                unknown(self, cx, |this, cx| {
                    let id = this.id.clone();
                    this.call(cx, |drive, now| drive.start_doc_without_draft(&id, now));
                })
            }))
            .children(stop)
            .children(self.about_all(doc, cx))
            .children(self.drawn_find(w, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(self.tabs(doc, cx).filter(|_| !self.whole))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.body(doc, w, cx)),
                    ),
            )
    }
}
