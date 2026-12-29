//! What somebody changes about a file: its name, its place, who may use it, and whether it is
//! there. The list and an open file share it, with the question that comes before others can
//! read a picture that says where it was taken.

use aulora_account::Account;
use aulora_api::{
    Id,
    files::{File, FilePlace, Person},
};
use aulora_client_files::rights::{Allowed, Rights};
use aulora_drive::{Ask, Change, Say, Take};
use aulora_ui_gpui::{
    Field,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable as _, KeyDownEvent, Role,
    SharedString, Stateful, Window, div, prelude::*,
};

use crate::{adding::question, browser::places, model::Files};

type Colors = &'static aulora_tokens::Palette;

/// People that are offered at once.
const OFFERED: usize = 8;
const LOOKING: &str = "Looking at the file first…";
const COPYING: &str = "Making a copy for the others…";
const COPIED: &str = "The others have a copy now. Your own file stays as it is, so there are two.";
const DELETED: &str = "Deleted. You can bring it back for 30 days.";
const KEPT: &str = "Nothing was shared.";

/// Something that takes more than one click.
pub enum Form {
    Rename(Id, Field),
    Move(Id),
    /// Who has it by name now as far as somebody sees, and who should.
    Share(Id, (Vec<Person>, Vec<Person>), Field),
}

/// What a view has of it.
pub struct Managing {
    form: Option<Form>,
    /// Changes that were made here and aren't over.
    acts: Vec<u64>,
    /// [`LOOKING`] stands there.
    looks: bool,
    /// A file that was just deleted, to bring it back.
    deleted: Option<Id>,
    /// Where a form is.
    forms: FocusHandle,
    /// Where the question is.
    asks: FocusHandle,
}

impl Managing {
    pub fn new(cx: &App) -> Self {
        Self {
            form: None,
            acts: vec![],
            looks: false,
            deleted: None,
            forms: cx.focus_handle(),
            asks: cx.focus_handle(),
        }
    }

    /// Something else is said now, or shown.
    pub fn forget_deleted(&mut self) {
        self.deleted = None;
    }

    pub fn close(&mut self) {
        self.form = None;
    }

    pub fn has_form(&self) -> bool {
        self.form.is_some()
    }
}

/// The frame of a form, which takes the keyboard.
pub fn frame(
    colors: Colors,
    id: SharedString,
    words: &'static str,
    focus: &FocusHandle,
) -> Stateful<Div> {
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Group)
        .aria_label(words)
        .track_focus(focus)
        .flex()
        .flex_col()
        .flex_none()
        .gap_2()
        .mx_4()
        .my_2()
        .p_3()
        .rounded(kit::space(1))
        .bg(kit::color(colors.surface_2))
}

/// A view that lets somebody do it.
pub trait Manages: Sized + 'static {
    fn colors_of(&self, cx: &App) -> Colors;
    /// The ID of a control.
    fn control(&self, name: &str) -> SharedString;
    fn model(&self) -> &Entity<Files>;
    fn managing(&self) -> &Managing;
    fn managing_mut(&mut self) -> &mut Managing;
    /// The file, if this view shows it.
    fn one<'a>(&'a self, id: &Id, cx: &'a App) -> Option<&'a File>;
    /// Says what came of it, and whether it is a problem. Nothing takes the last words away.
    fn tell(&mut self, words: Option<(SharedString, bool)>);
    /// This gets the keyboard once it is drawn.
    fn focus_next(&mut self, to: FocusHandle);
    /// What has the keyboard while nothing on the page has it.
    fn home(&self) -> FocusHandle;

    fn tap(
        &self,
        name: &str,
        words: &'static str,
        enabled: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let colors = self.colors_of(cx);
        kit::button(colors, self.control(name), words, Kind::Other, enabled).when(enabled, |x| {
            x.on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
        })
    }

    // What someone does.

    fn begin(&mut self, form: Form, cx: &mut Context<Self>) {
        let to = match &form {
            Form::Rename(_, field) | Form::Share(_, _, field) => field.focus_handle(cx),
            Form::Move(_) => self.managing().forms.clone(),
        };
        self.managing_mut().form = Some(form);
        self.focus_next(to);
        cx.notify();
    }

    fn begin_rename(&mut self, file: &Id, cx: &mut Context<Self>) {
        let name = self.one(file, cx).and_then(|file| file.name.clone());
        let field = Field::line(self.control("rename"), "New name", cx);
        field.set_value(name.unwrap_or_default(), cx);
        self.begin(Form::Rename(file.clone(), field), cx);
    }

    fn begin_move(&mut self, file: &Id, cx: &mut Context<Self>) {
        self.begin(Form::Move(file.clone()), cx);
    }

    fn begin_share(&mut self, file: &Id, cx: &mut Context<Self>) {
        let people = self.one(file, cx).map(|file| file.people.clone());
        let field = Field::line(self.control("people"), "Find people", cx);
        let people = people.unwrap_or_default();
        let form = Form::Share(file.clone(), (people.clone(), people), field);
        self.begin(form, cx);
    }

    /// Whether there was a form. The keyboard goes back to the page.
    fn end_form(&mut self) -> bool {
        let was = self.managing_mut().form.take().is_some();
        if was {
            let home = self.home();
            self.focus_next(home);
        }
        was
    }

    /// Enter in the field of a form, or its button.
    fn send_form(&mut self, cx: &mut Context<Self>) {
        let (file, change) = match &self.managing().form {
            Some(Form::Rename(file, field)) => {
                (file.clone(), Change::Rename(field.value(cx).to_string()))
            }
            Some(Form::Share(file, (seen, people), _)) => {
                let (seen, people) = (seen.clone(), people.clone());
                (file.clone(), Change::Share { seen, people })
            }
            // Each place is a button of its own.
            Some(Form::Move(_)) | None => return,
        };
        self.change(&file, change, cx);
    }

    fn change(&mut self, file: &Id, change: Change, cx: &mut Context<Self>) {
        let deletes = change == Change::Delete;
        let model = self.model().clone();
        let act = model.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.change(file, change, now))
        });
        self.end_form();
        self.managing_mut().acts.extend(act);
        self.say_looking(act, cx);
        if deletes {
            self.tell(Some((DELETED.into(), false)));
            self.managing_mut().deleted = Some(file.clone());
        }
        cx.notify();
    }

    /// Says so while the server looks at a picture, and nothing else.
    fn say_looking(&mut self, act: Option<u64>, cx: &App) {
        let drive = self.model().read(cx).drive(cx);
        let looks = act.is_some_and(|act| drive.is_some_and(|drive| drive.is_looking(act)));
        self.tell(looks.then(|| (LOOKING.into(), false)));
        self.managing_mut().looks = looks;
    }

    /// The question that waits longest, with the number of its change.
    fn asked(&self, cx: &App) -> Option<(u64, Ask)> {
        let drive = self.model().read(cx).drive(cx)?;
        let mut acts = self.managing().acts.iter();
        let (act, mut ask) = acts.find_map(|act| Some((*act, drive.asks(*act)?)))?;
        ask.name = drive.changed_file(act).and_then(|file| {
            let name = self.one(file, cx)?.name.clone();
            name.map(|name| aulora_client_files::words::clean(&name))
        });
        Some((act, ask))
    }

    /// So many changes wait for a look or for an answer. They are given up with the view.
    fn waiting(&self, cx: &App) -> u64 {
        let drive = self.model().read(cx).drive(cx);
        let waits = |act: &&u64| {
            drive.is_some_and(|drive| drive.is_looking(**act) || drive.asks(**act).is_some())
        };
        self.managing().acts.iter().filter(waits).count() as u64
    }

    /// The view goes, and nobody would answer any more.
    fn give_up(&self, cx: &mut App) {
        let acts = self.managing().acts.clone();
        self.model().update(cx, |files, cx| {
            for act in acts {
                files.call(cx, |drive, now| drive.answer(act, Take::Leave, now));
            }
        });
    }

    /// Someone answers the question. `None` is Escape.
    fn reply(&mut self, take: Option<Take>, _: &mut Window, cx: &mut Context<Self>) {
        let Some((act, _)) = self.asked(cx) else {
            return;
        };
        let take = take.unwrap_or(Take::Leave);
        let model = self.model().clone();
        model.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.answer(act, take, now));
        });
        if take == Take::Leave {
            self.managing_mut().acts.retain(|own| *own != act);
        }
        // There can be a newer version, and then it is looked at once more.
        self.say_looking(Some(act), cx);
        if !self.managing().looks {
            let words = match take {
                Take::Leave => Some(KEPT),
                Take::Clean => Some(COPYING),
                Take::AsItIs => None,
            };
            self.tell(words.map(|words| (words.into(), false)));
        }
        // The button that was pressed is gone.
        let next = if self.asked(cx).is_some() {
            self.managing().asks.clone()
        } else {
            self.home()
        };
        self.focus_next(next);
        cx.notify();
    }

    /// Whether this was about a change from here.
    fn managed(&mut self, say: &Say, cx: &mut Context<Self>) -> bool {
        let own = |act: &u64| self.managing().acts.contains(act);
        match say {
            Say::Asks(act) if own(act) => {
                self.managing_mut().looks = false;
                self.tell(None);
                let asks = self.managing().asks.clone();
                self.focus_next(asks);
            }
            Say::Acted { act, result } if own(act) => {
                self.managing_mut().acts.retain(|own| own != act);
                let looked = std::mem::take(&mut self.managing_mut().looks);
                match result {
                    Err(why) => self.tell(Some((why.clone().into(), true))),
                    Ok(()) if looked => self.tell(None),
                    Ok(()) => {}
                }
            }
            Say::Saved { act, .. } if own(act) => {
                self.managing_mut().acts.retain(|own| own != act);
                self.tell(Some((COPIED.into(), false)));
            }
            // An answer that couldn't be taken. The question is still there.
            Say::Tell(why) if self.asked(cx).is_some() => {
                self.tell(Some((why.clone().into(), true)));
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Whether a key was for a form or the question. Ask it first.
    fn manage_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let stroke = &event.keystroke;
        if stroke.modifiers.modified() || event.is_held {
            return false;
        }
        match stroke.key.as_str() {
            "escape" if self.managing().asks.contains_focused(w, cx) => self.reply(None, w, cx),
            "escape" if self.managing().has_form() => {
                self.end_form();
                cx.notify();
            }
            "enter" => {
                let Some(Form::Rename(_, field)) = &self.managing().form else {
                    return false;
                };
                if !field.focus_handle(cx).is_focused(w) || field.is_composing(cx) {
                    return false;
                }
                self.send_form(cx);
            }
            _ => return false,
        }
        true
    }

    // What is drawn.

    /// Rename, Move, Share and Delete, in this order.
    fn tools(&self, file: &File, account: &Account, cx: &Context<Self>) -> [Stateful<Div>; 4] {
        let rights = Rights {
            file,
            user: &account.kept.user,
        };
        let tool = |name: &str,
                    words: &'static str,
                    allowed: Allowed,
                    act: fn(&mut Self, &Id, &mut Context<Self>)| {
            let id = file.id.clone();
            self.tap(name, words, allowed.is_ok(), cx, move |this, cx| {
                act(this, &id, cx);
            })
        };
        [
            tool("rename-it", "Rename", rights.rename(), Self::begin_rename),
            tool("move", "Move", rights.delete(), Self::begin_move),
            tool("share", "Share", rights.share(), Self::begin_share),
            tool("delete", "Delete", rights.delete(), |this, id, cx| {
                this.change(id, Change::Delete, cx);
            }),
        ]
    }

    /// Brings back what was just deleted.
    fn drawn_undo(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let file = self.managing().deleted.clone()?;
        Some(
            self.tap("undo", "Bring it back", true, cx, move |this, cx| {
                this.managing_mut().deleted = None;
                this.change(&file, Change::Undelete, cx);
            }),
        )
    }

    fn drawn_question(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let (_, ask) = self.asked(cx)?;
        let (colors, focus) = (self.colors_of(cx), &self.managing().asks);
        let id = |name: &str| self.control(&format!("share-{name}"));
        Some(question(&ask, colors, id, focus, cx, Self::reply))
    }

    fn drawn_form(&self, account: &Account, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = self.colors_of(cx);
        let framed = |words: &'static str| {
            let focus = &self.managing().forms;
            frame(colors, self.control("manage"), words, focus)
                .child(kit::section(self.control("manage-title"), words))
        };
        let ends = |done: Option<&'static str>| {
            let done = done.map(|words| self.tap("manage-send", words, true, cx, Self::send_form));
            let cancel = self.tap("manage-cancel", "Cancel", true, cx, |this, cx| {
                this.end_form();
                cx.notify();
            });
            div().flex().gap_2().children(done).child(cancel)
        };
        Some(match self.managing().form.as_ref()? {
            Form::Rename(_, field) => framed("Rename")
                .child(field.show(colors, w, cx))
                .child(ends(Some("Rename")))
                .into_any_element(),
            Form::Move(file) => {
                let of = self.one(file, cx)?;
                framed("Move to")
                    .child(kit::note(
                        colors,
                        self.control("manage-note"),
                        "In a channel, everybody who sees it can read the file.",
                    ))
                    .child(self.drawn_places(of, account, cx))
                    .child(ends(None))
                    .into_any_element()
            }
            Form::Share(_, (_, people), field) => {
                let words = field.value(cx).trim().to_lowercase();
                framed("Share with")
                    .child(field.show(colors, w, cx))
                    .children(self.drawn_people(people, &words, account, cx))
                    .child(ends(Some("Share")))
                    .into_any_element()
            }
        })
    }

    fn drawn_places(&self, file: &File, account: &Account, cx: &Context<Self>) -> Div {
        let colors = self.colors_of(cx);
        let rights = Rights {
            file,
            user: &account.kept.user,
        };
        let places = places(account).into_iter();
        let places = places.filter(|(place, _)| *place != file.place);
        let places = places.map(|(place, words)| {
            let name = match &place {
                FilePlace::Private => "to.private".to_owned(),
                FilePlace::Channel(id) => format!("to.{id}"),
            };
            let allowed = rights.move_to(&place).is_ok();
            let id = file.id.clone();
            kit::button(colors, self.control(&name), words, Kind::Other, allowed).when(
                allowed,
                |x| {
                    x.on_click(cx.listener(move |this, _, _, cx| {
                        this.change(&id, Change::Move(place.clone()), cx);
                    }))
                },
            )
        });
        div().flex().flex_wrap().gap_2().children(places)
    }

    /// Those who have it already come first, and then whoever is called like this.
    fn drawn_people(
        &self,
        people: &[Person],
        words: &str,
        account: &Account,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let me = &account.kept.user;
        let has = |id: &Id| people.iter().find(|person| person.user == *id);
        let known = account.lists.people().filter(|(id, name)| {
            **id != *me && (has(id).is_some() || name.to_lowercase().contains(words))
        });
        let mut known: Vec<(&Id, &str)> = known.collect();
        // Whoever has left the workspace is no longer among its people. They have nothing from
        // the file, and can be taken off its list.
        let listed = |id: &Id| known.iter().any(|(own, _)| *own == id);
        let gone = people
            .iter()
            .filter(|one| one.user != *me && !listed(&one.user));
        let gone: Vec<_> = gone.map(|one| (&one.user, "Former member")).collect();
        known.extend(gone);
        known.sort_by_key(|(id, name)| (has(id).is_none(), name.to_lowercase()));
        let offered = known.iter().take(OFFERED.max(people.len()));
        offered
            .map(|(id, name)| self.sharer(id, name, has(id), cx))
            .collect()
    }

    /// Somebody who may read a file by name, or could.
    fn sharer(&self, id: &Id, name: &str, has: Option<&Person>, cx: &Context<Self>) -> Div {
        let colors = self.colors_of(cx);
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
                self.control(&format!("share.{id}.{key}")),
                words,
                if is { Kind::Main } else { Kind::Other },
                true,
            )
            .aria_label(format!("{name}: {words}"))
            .aria_selected(is)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Form::Share(_, (_, people), _)) = &mut this.managing_mut().form {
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
}

/// Who can use a file now, in one sentence.
pub fn readers(file: &File, account: &Account) -> String {
    let place = match &file.place {
        FilePlace::Private => None,
        FilePlace::Channel(id) => {
            let title = account.lists.channel(id).map(|it| account.lists.title(it));
            let title = title.unwrap_or_else(|| "a channel".into());
            Some(format!("everybody in {title}"))
        }
    };
    let owner = std::iter::once(&file.owner).chain(file.people.iter().map(|it| &it.user));
    let people = owner.map(|id| account.lists.called(id).to_owned());
    let all: Vec<String> = people.chain(place).collect();
    format!("These can use it now: {}.", all.join(", "))
}
