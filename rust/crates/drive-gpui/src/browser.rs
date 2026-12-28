//! The first page of the files: search, what was used last, what others shared, the channels,
//! and the files of whatever is chosen there, with everything that can be done with each.

use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
};

use aulora_account::Account;
use aulora_api::{
    Id,
    connections::State,
    files::{File, FilePlace, Format, Person, Picked},
};
use aulora_client_files::{
    making,
    rights::{Allowed, Rights},
    shelf::{Badge, badge},
    words::clean,
};
use aulora_drive::{Batch, Change, Drive, Fresh, Say, Stage, Take, To};
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind, Row},
};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, ExternalPaths, FocusHandle,
    Focusable, KeyDownEvent, Modifiers, PathPromptOptions, Role, SharedString, Stateful,
    Subscription, Window, div, prelude::*,
};
use jiff::tz::TimeZone;

use crate::{
    adding::{Adding, LEFT},
    model::{Files, Heard, downloads},
    paper::Works,
    route_to,
    section::{Section, age, detail},
};

mod google;

const NO_DIALOG: &str = "The window for choosing a file couldn’t be opened.";
const LOOKING: &str = "Looking at the files…";
const SEARCH: &str = "Search files by name";
/// People that are offered at once.
const OFFERED: usize = 8;

type Colors = &'static aulora_tokens::Palette;

/// Something that takes more than one click.
enum Form {
    Rename(Id, Field),
    Move(Id),
    Share(Id, Vec<Person>, Field),
    New(Format, Field),
    /// A file that was picked in Google Drive, and where it goes once that is chosen.
    Link(Picked, Option<FilePlace>),
}

/// A file under the pointer, on its way to another place.
struct Dragged {
    name: SharedString,
    colors: Colors,
}
impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .p_2()
            .rounded(kit::space(1))
            .bg(kit::color(self.colors.surface_3))
            .child(self.name.clone())
    }
}
/// What a row carries while it is dragged.
#[derive(Clone)]
struct Carried(Id, SharedString);

pub struct Browser {
    files: Entity<Files>,
    host: Host,
    section: Section,
    /// Names this view's search.
    view: u64,
    search: Field,
    /// The words that were looked for last.
    looked: SharedString,
    /// The file whose options are open.
    chosen: Option<Id>,
    form: Option<Form>,
    /// Files that wait for an answer, the first ones first.
    asking: VecDeque<Adding>,
    /// Where the question is.
    asks: FocusHandle,
    /// What gets the keyboard once it is drawn.
    next: Option<FocusHandle>,
    /// Where a form is.
    forms: FocusHandle,
    /// What came of the last thing, and whether it is a problem.
    said: Option<(SharedString, bool)>,
    /// A file that was just deleted, to bring it back.
    deleted: Option<Id>,
    /// A file that is being made here. It opens once it is there.
    making: Option<u64>,
    /// A file of Google Drive that is being linked.
    linking: Option<u64>,
    /// What was picked in Google Drive has been asked for.
    has_picks: bool,
    /// Changes that were made here.
    acts: Vec<u64>,
    /// Names that were asked for.
    met: HashSet<Id>,
    zone: TimeZone,
    focus: FocusHandle,
    _follows: [Subscription; 3],
}

impl Browser {
    pub fn new(files: Entity<Files>, host: Host, section: Section, cx: &mut Context<Self>) -> Self {
        let search = Field::line(host.control_id("drive.search"), SEARCH, cx)
            .placeholder("Name of a file", cx);
        let first = section.clone();
        let view = files.update(cx, |files, cx| {
            enter(files, &first, cx);
            files.new_view()
        });
        let follows = [
            cx.observe(&files, |this, _, cx| {
                this.meet(cx);
                this.look_for_picks(cx);
                cx.notify();
            }),
            cx.subscribe(&files, |this, _, heard: &Heard, cx| this.hear(&heard.0, cx)),
            cx.on_release(|this, cx| {
                let (section, view) = (this.section.clone(), this.view);
                this.files.update(cx, |files, cx| {
                    leave(files, &section, cx);
                    files.call(cx, |drive, now| {
                        drive.end_search(view);
                        drive.tick(now)
                    });
                });
            }),
        ];
        Self {
            files,
            host,
            section,
            view,
            search,
            looked: SharedString::default(),
            chosen: None,
            form: None,
            asking: VecDeque::new(),
            asks: cx.focus_handle(),
            next: None,
            forms: cx.focus_handle(),
            said: None,
            deleted: None,
            making: None,
            linking: None,
            has_picks: false,
            acts: vec![],
            met: HashSet::new(),
            zone: TimeZone::system(),
            focus: cx.focus_handle().tab_stop(true),
            _follows: follows,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("drive.{name}"))
    }

    fn drive<'a>(&self, cx: &'a App) -> Option<&'a Drive> {
        self.files.read(cx).drive(cx)
    }

    fn go(&mut self, section: Section, cx: &mut Context<Self>) {
        if section == self.section {
            return;
        }
        let old = std::mem::replace(&mut self.section, section.clone());
        self.files.update(cx, |files, cx| {
            enter(files, &section, cx);
            leave(files, &old, cx);
        });
        (self.chosen, self.form, self.said) = (None, None, None);
        self.has_picks = false;
        self.look_for_picks(cx);
        cx.notify();
    }

    /// Everyone in the list needs a name.
    fn meet(&mut self, cx: &mut Context<Self>) {
        let people: Vec<Id> = self.shown(cx).map(|file| file.saved_by.clone()).collect();
        let people: Vec<Id> = people
            .into_iter()
            .filter(|person| self.met.insert(person.clone()))
            .collect();
        if !people.is_empty() {
            self.files.update(cx, |files, cx| files.meet(people, cx));
        }
    }

    /// The files on screen: those of the search, or of the section.
    fn shown<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a File> + 'a {
        let drive = self.drive(cx);
        let search = drive.and_then(|drive| drive.found(self.view));
        let found = search.map(|search| search.files());
        let list = || {
            let shelf = self.section.shelf()?;
            Some(drive?.list(&shelf)?.files())
        };
        let is_search = found.is_some();
        let files = found.or_else(list).unwrap_or_default();
        let me = drive.map(Drive::me);
        files
            .iter()
            .filter(move |file| is_search || me.is_some_and(|me| self.section.has(file, me)))
    }

    fn file<'a>(&'a self, id: &Id, cx: &'a App) -> Option<&'a File> {
        self.shown(cx).find(|file| file.id == *id)
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        match say {
            Say::Acted { act, result } if self.acts.contains(act) => {
                self.acts.retain(|own| own != act);
                if let Err(why) = result {
                    self.say(why.clone(), true);
                }
            }
            Say::Acted { act, result } if self.linking == Some(*act) => {
                self.linking = None;
                match result {
                    Ok(()) => self.say("Linked. Both sides are kept the same from now on.", false),
                    Err(why) => self.say(why.clone(), true),
                }
            }
            Say::Saved { act, file, .. } if self.making == Some(*act) => {
                self.making = None;
                self.say("The file is there.", false);
                self.chosen = Some(file.clone());
            }
            Say::Acted {
                act,
                result: Err(why),
            } if self.making == Some(*act) => {
                self.making = None;
                self.say(why.clone(), true);
            }
            Say::Tell(why) => self.say(why.clone(), true),
            Say::Speak(words) => self.say(words.clone(), false),
            _ => return,
        }
        cx.notify();
    }

    fn say(&mut self, words: impl Into<SharedString>, problem: bool) {
        (self.said, self.deleted) = (Some((words.into(), problem)), None);
    }

    // What someone does.

    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.search.value(cx);
        self.looked = words.trim().to_owned().into();
        let (view, words) = (self.view, self.looked.clone());
        self.files.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.search(view, &words, now));
        });
        (self.chosen, self.form) = (None, None);
        cx.notify();
    }

    fn change(&mut self, file: &Id, change: Change, cx: &mut Context<Self>) {
        let deletes = change == Change::Delete;
        let act = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.change(file, change, now))
        });
        self.acts.extend(act);
        self.close_form();
        if deletes {
            self.say("Deleted. You can bring it back for 30 days.", false);
            self.deleted = Some(file.clone());
        } else {
            self.said = None;
        }
        cx.notify();
    }

    fn add(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let place = self.section.place();
        self.said = None;
        if place != FilePlace::Private {
            self.say(LOOKING, false);
        }
        let files = self.files.clone();
        let adds = files.update(cx, |files, cx| files.add(paths, place, vec![], cx));
        cx.spawn(async move |this, cx| {
            let asks = adds.await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .said
                    .as_ref()
                    .is_some_and(|(words, _)| **words == *LOOKING)
                {
                    this.said = None;
                }
                if let Some(asks) = asks {
                    this.asking.push_back(asks);
                    this.next = Some(this.asks.clone());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Someone answers the question about files that say where they were taken.
    fn answer(&mut self, take: Option<Take>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(mut adding) = self.asking.pop_front() else {
            return;
        };
        match take {
            Some(take) => {
                adding.answer(take);
                let files = self.files.clone();
                let asks = files.update(cx, |files, cx| files.send(adding, cx));
                if let Some(asks) = asks {
                    self.asking.push_front(asks);
                }
            }
            None => self.say(LEFT, false),
        }
        // The button that was pressed is gone.
        self.next = Some(if self.asking.is_empty() {
            self.focus.clone()
        } else {
            self.asks.clone()
        });
        cx.notify();
    }

    fn choose(&mut self, folders: bool, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(paths))) => this.add(paths, cx),
                Ok(Err(_)) => {
                    this.say(NO_DIALOG, true);
                    cx.notify();
                }
                // Nobody chose anything.
                Ok(Ok(None)) | Err(_) => {}
            });
        })
        .detach();
    }

    fn save(&mut self, file: &Id, cx: &mut Context<Self>) {
        let name = self.file(file, cx).and_then(|file| file.name.clone());
        let name = clean(&name.unwrap_or_default());
        save_as(&self.files, file.clone(), None, &name, cx);
    }

    /// Everything of the section, into a folder of this computer.
    fn save_all(&mut self, cx: &mut Context<Self>) {
        let Some(shelf) = self.section.shelf() else {
            return;
        };
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save here".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(folder) = paths.first().and_then(|path| path.to_str()) else {
                return;
            };
            let folder = folder.to_owned();
            let _ = this.update(cx, |this, cx| {
                this.files.update(cx, |files, cx| {
                    files.with(cx, |drive, now| drive.load_list(&shelf, folder, now));
                });
            });
        })
        .detach();
    }

    fn rename(&mut self, file: &Id, cx: &mut Context<Self>) {
        let name = self.file(file, cx).and_then(|file| file.name.clone());
        let field = Field::line(self.id("rename"), "New name", cx);
        field.set_value(name.unwrap_or_default(), cx);
        self.next = Some(field.focus_handle(cx));
        self.form = Some(Form::Rename(file.clone(), field));
        cx.notify();
    }

    fn share(&mut self, file: &Id, cx: &mut Context<Self>) {
        let people = self.file(file, cx).map(|file| file.people.clone());
        let field = Field::line(self.id("people"), "Find people", cx);
        self.next = Some(field.focus_handle(cx));
        self.form = Some(Form::Share(file.clone(), people.unwrap_or_default(), field));
        cx.notify();
    }

    fn new_file(&mut self, format: Format, cx: &mut Context<Self>) {
        let field = Field::line(self.id("new-name"), "Name of the new file", cx);
        let ending = making::NEW.iter().find(|(own, ..)| *own == format);
        let ending = ending.map(|(_, _, ending)| *ending).unwrap_or_default();
        field.set_value(format!("New.{ending}"), cx);
        self.next = Some(field.focus_handle(cx));
        self.form = Some(Form::New(format, field));
        cx.notify();
    }

    /// Whether there was one. The keyboard goes back to the page.
    fn close_form(&mut self) -> bool {
        let was = self.form.take().is_some();
        if was {
            self.next = Some(self.focus.clone());
        }
        was
    }

    /// Enter in the field of a form, or its button.
    fn send(&mut self, cx: &mut Context<Self>) {
        match &self.form {
            Some(Form::Rename(file, field)) => {
                let (file, name) = (file.clone(), field.value(cx).to_string());
                self.change(&file, Change::Rename(name), cx);
            }
            Some(Form::Share(file, people, _)) => {
                let (file, people) = (file.clone(), people.clone());
                self.change(&file, Change::Share(people), cx);
            }
            Some(Form::New(format, field)) => {
                let (format, name) = (*format, field.value(cx));
                let place = self.section.place();
                self.making = self.files.update(cx, |files, cx| {
                    files.with(cx, |drive, now| {
                        drive.new_file(&name, format, &place, &[], now)
                    })
                });
                self.close_form();
                self.say("Making the file…", false);
                cx.notify();
            }
            Some(Form::Move(_) | Form::Link(..)) | None => {}
        }
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers != Modifiers::default() || event.is_held {
            return;
        }
        let in_field =
            |field: &Field| field.focus_handle(cx).is_focused(w) && !field.is_composing(cx);
        match stroke.key.as_str() {
            "enter" if in_field(&self.search) => self.look(cx),
            "enter" => {
                let own = match &self.form {
                    Some(Form::Rename(_, field) | Form::New(_, field)) => in_field(field),
                    _ => false,
                };
                if !own {
                    return;
                }
                self.send(cx);
            }
            "escape" if self.asks.contains_focused(w, cx) => self.answer(None, w, cx),
            "escape" if self.form.is_some() || self.chosen.is_some() => {
                if !self.close_form() {
                    self.chosen = None;
                }
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // What is drawn.

    fn side(&self, account: &Account, colors: Colors, cx: &Context<Self>) -> Stateful<Div> {
        let fixed = [
            Section::Recent,
            Section::Mine,
            Section::Shared,
            Section::Google,
            Section::Deleted,
        ];
        // Also before it is connected, or nobody would find out that it can be.
        let google = self.drive(cx).is_some_and(|drive| {
            let google = drive.google();
            let state = google.connection().map(|it| it.state);
            state.is_some_and(|it| it != State::Unavailable) || !google.files().is_empty()
        });
        let fixed = fixed
            .into_iter()
            .filter(|section| *section != Section::Google || google);
        let entry = |section: Section, words: String| {
            let look = Row {
                chosen: section == self.section && self.looked.is_empty(),
                ..Row::default()
            };
            let id = self.id(&format!("section.{}", key(&section)));
            let place = section.clone();
            kit::row(colors, id, words.clone(), words, look)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.looked.is_empty() {
                        this.search.set_value("", cx);
                        this.look(cx);
                    }
                    this.go(section.clone(), cx);
                }))
                .map(|x| match place {
                    // A file that is dropped on a place goes there.
                    Section::Channel(_) | Section::Mine => x
                        .drag_over::<Carried>(move |x, _, _, _| x.bg(kit::color(colors.surface_3)))
                        .on_drop(cx.listener(move |this, dragged: &Carried, _, cx| {
                            this.change(&dragged.0, Change::Move(place.place()), cx);
                        })),
                    _ => x,
                })
        };
        let channels = account
            .lists
            .groups()
            .into_iter()
            .flat_map(|it| it.channels);
        let channels = channels.filter(|one| {
            let channel = account.lists.channel(&one.id);
            channel.is_some_and(|channel| !channel.kind.is_direct())
        });
        let channels: Vec<_> = channels
            .map(|one| entry(Section::Channel(one.id), one.title))
            .collect();
        kit::side_list(colors, self.id("places"), "Places for files")
            .children(fixed.map(|section| {
                let name = section.name().to_owned();
                entry(section, name)
            }))
            .child(kit::section(self.id("channels"), "Channels").mt_3().px_2())
            .children(channels)
    }

    fn button(
        &self,
        name: &str,
        words: &'static str,
        enabled: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        kit::button(colors, self.id(name), words, Kind::Other, enabled).when(enabled, |x| {
            x.on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
        })
    }

    /// A file, and below it what can be done with it if it is chosen.
    fn row(&self, file: &File, account: &Account, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let files = self.files.read(cx);
        let name = file
            .name
            .clone()
            .unwrap_or_else(|| "Unreadable name".into());
        let by = if file.saved_by == account.kept.user {
            "You"
        } else {
            account.lists.called(&file.saved_by)
        };
        let now = files.server_time(cx);
        let mut words = detail(file, by, now, &self.zone);
        let drive = files.drive(cx);
        let changing = drive.is_some_and(|drive| drive.changing(&file.id).next().is_some());
        for more in [
            badge(file).map(badge_words),
            changing.then(|| "being changed…".to_owned()),
            drive
                .and_then(|drive| drive.kept(&file.id))
                .filter(|chosen| *chosen)
                .map(|_| "kept on this device".to_owned()),
        ]
        .into_iter()
        .flatten()
        {
            words = format!("{words} · {more}");
        }
        let chosen = self.chosen.as_ref() == Some(&file.id);
        let (id, host) = (file.id.clone(), self.host.clone());
        let deleted = file.deleted_at.is_some();
        let own = self.id(&format!("file.{}", file.id));
        let shown: SharedString = name.clone().into();
        let carried = Carried(file.id.clone(), shown.clone());
        let entry = kit::entry(colors, own, format!("{name}, {words}"))
            .flex_1()
            .min_w_0()
            .child(div().w_full().truncate().child(shown))
            .child(kit::muted(colors, words))
            .when(!deleted, |x| {
                x.on_click(move |event: &ClickEvent, w, cx| {
                    if let Some(route) = route_to("file", &id) {
                        host.open(&route, place_of(event, cx), w, cx);
                    }
                })
                .on_drag(carried, move |carried: &Carried, _, _, cx| {
                    let name = carried.1.clone();
                    cx.new(|_| Dragged { name, colors })
                })
            });
        let id = file.id.clone();
        let more = kit::button(
            colors,
            self.id(&format!("options.{}", file.id)),
            "Options",
            Kind::Quiet,
            true,
        )
        .aria_label(format!("Options for {name}"))
        .aria_expanded(chosen)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.chosen = (this.chosen.as_ref() != Some(&id)).then(|| id.clone());
            this.form = None;
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(entry)
                    .child(more),
            )
            .when(chosen, |x| x.child(self.options(file, account, cx)))
    }

    fn options(&self, file: &File, account: &Account, cx: &Context<Self>) -> Div {
        let rights = Rights {
            file,
            user: &account.kept.user,
        };
        let id = file.id.clone();
        let act =
            |name: &str, words, allowed: Allowed, act: fn(&mut Self, &Id, &mut Context<Self>)| {
                let id = id.clone();
                self.button(name, words, allowed.is_ok(), cx, move |this, cx| {
                    act(this, &id, cx);
                })
            };
        let kept = self.drive(cx).and_then(|drive| drive.kept(&file.id));
        let keep = kept != Some(true);
        let keep_id = file.id.clone();
        let keeps = if keep {
            "Keep offline"
        } else {
            "Don’t keep offline"
        };
        let bar = if file.deleted_at.is_some() {
            vec![act(
                "undelete",
                "Bring back",
                rights.undelete(),
                |this, id, cx| {
                    this.change(id, Change::Undelete, cx);
                },
            )]
        } else {
            vec![
                act("save", "Save to this computer", rights.read(), Self::save),
                act("rename-it", "Rename", rights.rename(), Self::rename),
                act("move", "Move", rights.delete(), |this, id, cx| {
                    this.form = Some(Form::Move(id.clone()));
                    this.next = Some(this.forms.clone());
                    cx.notify();
                }),
                act("share", "Share", rights.share(), Self::share),
                self.button("keep", keeps, rights.read().is_ok(), cx, move |this, cx| {
                    let result = this.files.update(cx, |files, cx| {
                        files.with(cx, |drive, now| drive.keep(&keep_id, keep, now))
                    });
                    if let Some(Err(why)) = result {
                        this.say(why, true);
                    }
                    cx.notify();
                }),
                act("delete", "Delete", rights.delete(), |this, id, cx| {
                    this.change(id, Change::Delete, cx);
                }),
            ]
        };
        // Why most of it can't be done, said once.
        let why = rights.rename().err().filter(|_| file.deleted_at.is_none());
        let colors = self.host.colors(cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_2()
            .child(div().flex().flex_wrap().gap_2().children(bar))
            .children(why.map(|why| kit::note(colors, self.id("why-not"), why.message())))
    }

    fn form(&self, account: &Account, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = self.host.colors(cx);
        let title = |words: &'static str| kit::section(self.id("form-title"), words);
        let done = |words| self.button("form-send", words, true, cx, Self::send);
        let cancel = self.button("form-cancel", "Cancel", true, cx, |this, cx| {
            this.close_form();
            cx.notify();
        });
        let frame = |words: &'static str| {
            let id = self.id("form");
            div()
                .id(id.clone())
                .accessibility_id(id)
                .role(Role::Group)
                .aria_label(words)
                .track_focus(&self.forms)
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .mx_4()
                .my_2()
                .p_3()
                .rounded(kit::space(1))
                .bg(kit::color(colors.surface_2))
        };
        let ends = |done: Option<Stateful<Div>>| div().flex().gap_2().children(done).child(cancel);
        Some(match self.form.as_ref()? {
            Form::Rename(_, field) => frame("Rename")
                .child(title("Rename"))
                .child(field.show(colors, w, cx))
                .child(ends(Some(done("Rename"))))
                .into_any_element(),
            Form::New(_, field) => frame("New file")
                .child(title("New file"))
                .child(field.show(colors, w, cx))
                .child(ends(Some(done("Make it"))))
                .into_any_element(),
            Form::Move(file) => {
                let of = self.file(file, cx)?;
                let rights = Rights {
                    file: of,
                    user: &account.kept.user,
                };
                let places = places(account).into_iter();
                let places = places.filter(|(place, _)| *place != of.place);
                let places: Vec<_> = places
                    .map(|(place, words)| {
                        let name = match &place {
                            FilePlace::Private => "to.private".to_owned(),
                            FilePlace::Channel(id) => format!("to.{id}"),
                        };
                        let allowed = rights.move_to(&place).is_ok();
                        let file = file.clone();
                        kit::button(colors, self.id(&name), words, Kind::Other, allowed).when(
                            allowed,
                            |x| {
                                x.on_click(cx.listener(move |this, _, _, cx| {
                                    this.change(&file, Change::Move(place.clone()), cx);
                                }))
                            },
                        )
                    })
                    .collect();
                frame("Move to")
                    .child(title("Move to"))
                    .child(kit::note(
                        colors,
                        self.id("form-note"),
                        "In a channel, everybody who sees it can read the file.",
                    ))
                    .child(div().flex().flex_wrap().gap_2().children(places))
                    .child(ends(None))
                    .into_any_element()
            }
            Form::Link(pick, to) => frame("Link a file")
                .child(self.link_form(pick, to.as_ref(), account, cx))
                .child(ends(None))
                .into_any_element(),
            Form::Share(_, people, field) => {
                let words = field.value(cx).trim().to_lowercase();
                let me = &account.kept.user;
                let has = |id: &Id| people.iter().find(|person| person.user == *id);
                let known = account.lists.people().filter(|(id, name)| {
                    **id != *me && (has(id).is_some() || name.to_lowercase().contains(&words))
                });
                let mut known: Vec<(&Id, &str)> = known.collect();
                // Those who have it already come first.
                known.sort_by_key(|(id, name)| (has(id).is_none(), name.to_lowercase()));
                let offered = known.iter().take(OFFERED.max(people.len()));
                let rows: Vec<_> = offered
                    .map(|(id, name)| self.sharer(id, name, has(id), cx))
                    .collect();
                frame("Share with")
                    .child(title("Share with"))
                    .child(field.show(colors, w, cx))
                    .children(rows)
                    .child(ends(Some(done("Share"))))
                    .into_any_element()
            }
        })
    }

    /// Somebody who may read a file by name, or could.
    fn sharer(&self, id: &Id, name: &str, has: Option<&Person>, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let ways = [
            ("no", "No access", None),
            ("read", "Can read", Some(false)),
            ("edit", "Can edit", Some(true)),
        ];
        let ways = ways.map(|(key, words, edit)| {
            let is = has.map(|person| person.edit) == edit;
            let own = id.clone();
            kit::button(
                colors,
                self.id(&format!("share.{id}.{key}")),
                words,
                if is { Kind::Main } else { Kind::Other },
                true,
            )
            .aria_label(format!("{name}: {words}"))
            .aria_selected(is)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Form::Share(_, people, _)) = &mut this.form {
                    people.retain(|person| person.user != own);
                    if let Some(edit) = edit {
                        people.push(Person {
                            user: own.clone(),
                            edit,
                        });
                    }
                }
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().child(name.to_owned()))
            .children(ways)
    }

    /// What is on its way in either direction.
    fn moving(&self, drive: &Drive, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let line = |number: u64, words: String, problem: bool, can_retry: bool| {
            let id = format!("moving.{number}");
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(kit::status(colors, self.id(&id), words, problem).flex_1())
                .when(can_retry, |x| {
                    x.child(self.button(
                        &format!("{id}.again"),
                        "Try again",
                        true,
                        cx,
                        move |this, cx| {
                            this.files.update(cx, |files, cx| {
                                files.call(cx, |drive, now| drive.upload_again(number, None, now));
                                files.call(cx, |drive, now| drive.load_again(number, now));
                            });
                        },
                    ))
                })
                .child(self.button(
                    &format!("{id}.cancel"),
                    if problem { "Remove" } else { "Stop" },
                    true,
                    cx,
                    move |this, cx| {
                        this.files.update(cx, |files, cx| {
                            files.call(cx, |drive, now| drive.cancel(number, now));
                        });
                    },
                ))
        };
        let uploads = drive.uploads();
        let why = |batch: &Batch| {
            let failed = uploads.iter().find_map(|one| match &one.stage {
                Stage::Failed(why) if one.batch == batch.number => {
                    Some(format!("{}: {why}", one.name))
                }
                _ => None,
            });
            failed.unwrap_or_default()
        };
        let up = drive.batches().into_iter().filter_map(|batch| {
            if batch.failed > 0 {
                return Some(line(batch.number, why(&batch), true, true));
            }
            if batch.done == batch.files {
                return None;
            }
            let what = batch.folder.clone().unwrap_or_else(|| "Files".into());
            let words = format!("Adding {what}: {}", batch.words());
            Some(line(batch.number, words, false, false))
        });
        let down = drive.loads().into_iter().filter_map(|load| {
            if load.done || matches!(load.to, To::View(_)) {
                return None;
            }
            if let Some(why) = load.failed {
                let words = format!("{}: {why}", load.name);
                return Some(line(load.number, words, true, true));
            }
            let part = (load.got * 100).checked_div(load.size).unwrap_or(0);
            let words = format!("Saving {}: {part} %", load.name);
            Some(line(load.number, words, false, false))
        });
        up.chain(down).collect()
    }

    fn head(&self, title: String, drive: &Drive, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let adds = !matches!(
            self.section,
            Section::Deleted | Section::Google | Section::Shared
        );
        let news = making::NEW.into_iter().map(|(format, words, ending)| {
            self.button(
                &format!("new.{ending}"),
                words,
                true,
                cx,
                move |this, cx| {
                    this.new_file(format, cx);
                },
            )
            .aria_label(format!("New file: {words}"))
        });
        let ways = adds.then(|| {
            [
                self.button("add", "Add files", true, cx, |this, cx| {
                    this.choose(false, cx)
                }),
                self.button("add-folder", "Add a folder", true, cx, |this, cx| {
                    this.choose(true, cx);
                }),
            ]
        });
        let all = self.section.shelf().is_some() && drive.is_online();
        let all = (all && self.section != Section::Deleted)
            .then(|| self.button("save-all", "Save all", true, cx, Self::save_all));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(self.search.show_bare(colors, w, cx))
            .child(kit::title(self.id("title"), title))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(ways.into_iter().flatten())
                    .children(all),
            )
            .when(adds, |x| {
                x.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(kit::muted(colors, "New:").w_auto())
                        .children(news),
                )
            })
    }

    /// What the search or the list says about itself, and whether there is more.
    fn standing(&self, drive: &Drive, cx: &App) -> (Option<String>, bool, bool) {
        if let Some(search) = drive.found(self.view) {
            let count = search.files().len();
            let words = if let Some(problem) = search.problem() {
                problem.to_owned()
            } else if search.is_busy() {
                "Searching…".into()
            } else if search.is_offline() {
                format!("{count} on this device. Aulora is offline.")
            } else if count == 0 {
                "No file has all of these words in its name.".into()
            } else {
                format!("{count} found")
            };
            return (Some(words), search.has_more(), search.is_busy());
        }
        let shelf = self.section.shelf();
        let Some(list) = shelf.and_then(|shelf| drive.list(&shelf)) else {
            return (None, false, false);
        };
        let now = self.files.read(cx).server_time(cx);
        let mut words = age(list.fresh(), now, &self.zone);
        if words.is_none() && self.shown(cx).next().is_none() && !list.has_more() {
            words = Some(self.section.empty().into());
        }
        (words, list.has_more(), list.is_paging())
    }
}

/// Where a file can go: to the person's own ones, or into a channel.
pub fn places(account: &Account) -> Vec<(FilePlace, String)> {
    let groups = account.lists.groups().into_iter();
    let channels = groups.flat_map(|group| group.channels);
    let channels = channels.filter(|one| {
        let channel = account.lists.channel(&one.id);
        channel.is_some_and(|it| !it.kind.is_direct() && !it.archived)
    });
    let places = channels.map(|one| (FilePlace::Channel(one.id), one.title));
    let private = (FilePlace::Private, "Private".to_owned());
    std::iter::once(private).chain(places).collect()
}

fn enter(files: &mut Files, section: &Section, cx: &mut Context<Files>) {
    files.call(cx, |drive, now| match section.shelf() {
        Some(shelf) => drive.open_list(&shelf, now),
        None => drive.open_google(now),
    });
}

fn leave(files: &mut Files, section: &Section, cx: &mut Context<Files>) {
    files.call(cx, |drive, now| match section.shelf() {
        Some(shelf) => drive.close_list(&shelf, now),
        None => drive.close_google(now),
    });
}

fn key(section: &Section) -> String {
    match section {
        Section::Recent => "recent".into(),
        Section::Mine => "mine".into(),
        Section::Shared => "shared".into(),
        Section::Channel(id) => format!("channel.{id}"),
        Section::Google => "google".into(),
        Section::Deleted => "deleted".into(),
    }
}

fn badge_words(badge: Badge) -> String {
    match badge {
        Badge::Conflicts(1) => "two versions wait for a decision".into(),
        Badge::Conflicts(count) => format!("{count} versions wait for a decision"),
        Badge::Broken(why) => why.message().to_lowercase(),
    }
}

/// Where a click opens something.
pub fn place_of(event: &ClickEvent, cx: &App) -> Place {
    let modifiers = event.modifiers();
    if modifiers.secondary(cx) {
        Place::NewTab
    } else if modifiers.shift {
        Place::OtherPane
    } else {
        Place::Here
    }
}

/// Asks where a file goes on this computer, and saves it there.
pub fn save_as<T: 'static>(
    files: &Entity<Files>,
    file: Id,
    revision: Option<i64>,
    name: &str,
    cx: &mut Context<T>,
) {
    let chosen = cx.prompt_for_new_path(&downloads(), Some(name));
    let files = files.downgrade();
    cx.spawn(async move |_, cx| {
        let Ok(Ok(Some(target))) = chosen.await else {
            return;
        };
        let _ = files.update(cx, |files, cx| {
            let Some(target) = target.to_str().map(str::to_owned) else {
                return cx.emit(Heard(Say::Tell(NO_DIALOG.into())));
            };
            let result = files.with(cx, |drive, now| {
                drive.load(&[file], revision, &To::File(target), now)
            });
            if let Some(Err(why)) = result {
                cx.emit(Heard(Say::Tell(why)));
            }
        });
    })
    .detach();
}

impl Works for Browser {
    /// Files that wait for an answer have to be chosen again if nobody gives it.
    fn revision(&self, _: &App) -> u64 {
        self.asking.len() as u64
    }
}

impl Focusable for Browser {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for Browser {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Whoever types elsewhere meanwhile goes on there.
        if let Some(next) = self
            .next
            .take()
            .filter(|_| self.focus.contains_focused(w, cx))
        {
            w.focus(&next, cx);
        }
        let cx = &*cx;
        let colors = self.host.colors(cx);
        let page = div()
            .id(self.id("page"))
            .track_focus(&self.focus)
            .flex()
            .size_full()
            .bg(kit::color(colors.chat))
            .on_key_down(cx.listener(Self::key))
            .drag_over::<ExternalPaths>(move |x, _, _, _| x.bg(kit::color(colors.surface_2)))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                this.add(files.paths().to_vec(), cx);
            }));
        let files = self.files.read(cx);
        let (Some(account), Some(drive)) = (files.account(cx), files.drive(cx)) else {
            return page;
        };
        let title = match &self.section {
            _ if !self.looked.is_empty() => format!("Files with “{}”", self.looked),
            Section::Channel(id) => {
                let channel = account.lists.channel(id);
                channel.map_or("Channel".into(), |channel| account.lists.title(channel))
            }
            section => section.name().into(),
        };
        let (words, has_more, busy) = self.standing(drive, cx);
        let is_google = self.section == Section::Google && self.looked.is_empty();
        let rows: Vec<AnyElement> = if is_google {
            self.google(drive, cx)
        } else {
            let rows = self.shown(cx).map(|file| self.row(file, account, cx));
            rows.map(IntoElement::into_any_element).collect()
        };
        let gone = self.section.shelf().and_then(|it| drive.list(&it));
        let gone = gone.is_some_and(|list| matches!(list.fresh(), Fresh::Gone(_)));
        let more = has_more.then(|| {
            self.button("more", "Show more", !busy, cx, |this, cx| {
                let (view, shelf) = (this.view, this.section.shelf());
                let is_search = !this.looked.is_empty();
                this.files.update(cx, |files, cx| {
                    files.call(cx, |drive, now| match shelf {
                        Some(shelf) if !is_search => drive.more(&shelf, now),
                        _ => drive.find_more(view, now),
                    });
                });
            })
        });
        let said = self.said.clone().map(|(words, problem)| {
            let undo = self.deleted.clone().map(|file| {
                self.button("undo", "Bring it back", true, cx, move |this, cx| {
                    this.change(&file, Change::Undelete, cx);
                })
            });
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_6()
                .py_2()
                .child(kit::status(colors, self.id("said"), words, problem).flex_1())
                .children(undo)
        });
        let moving = self.moving(drive, cx);
        page.child(self.side(account, colors, cx)).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(self.head(title, drive, w, cx))
                .children(said)
                .when(!moving.is_empty(), |x| {
                    x.child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .gap_1()
                            .px_6()
                            .py_2()
                            .children(moving),
                    )
                })
                .children(self.asking.front().and_then(|asking| {
                    asking.draw(colors, |name| self.id(name), &self.asks, cx, Self::answer)
                }))
                .children(self.form(account, w, cx))
                .children(words.map(|words| {
                    let status = kit::status(colors, self.id("standing"), words, gone);
                    div().px_6().py_2().child(status)
                }))
                .child(
                    div()
                        .id(self.id("files"))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px_4()
                        .py_2()
                        .gap_1()
                        .children(rows)
                        .children(more),
                ),
        )
    }
}
