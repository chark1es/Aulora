//! An open file: what it is, whether what was typed is saved, its versions, and what it holds.

use std::collections::BTreeMap;

use aulora_account::Account;
use aulora_api::{
    Id,
    documents::{Content, Edits},
    files::{Decision, File, Side},
};
use aulora_client_chat::merge;
use aulora_client_edit::{
    find::Phrase,
    look::{typed_change, with_plain_breaks},
    told::{did, fits_anywhere},
};
use aulora_client_files::{
    conflict::{Compared, Standing},
    history,
    rights::Rights,
    session::{State, Stop},
    viewer::{Pdf, Shown, Viewer},
    words::{clean, size},
};
use aulora_drive::{Drive, Fresh, How, PutOver, Say, Sheet, Take, UNREADABLE, typed};
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, PathPromptOptions, Role, ScrollStrategy, SharedString, Stateful, Subscription,
    Window, div, prelude::*, px, rgba, uniform_list,
};
use jiff::tz::TimeZone;

use self::{
    both::Both,
    drawn::Drawn,
    frame::Frame,
    link::Supplying,
    marks::Sheets,
    play::{Playing, is_media},
    zoom::Zoom,
};
use crate::{
    adding::{Adding, LEFT},
    album::Album,
    browser::save_as,
    find::{Finding, Finds, Hit},
    managing::{Manages, Managing, readers},
    model::{Files, Heard, MOST_SHOWN, Picture},
    paper::{Held, Paper, Shows, Works},
    region, route_to,
    section::{age, moment},
};

mod both;
mod drawn;
mod frame;
mod link;
mod marks;
mod play;
mod undo;
mod zoom;

/// Longer texts are shown, and changed elsewhere.
const MOST_TYPED: usize = 200_000;
/// So many lines of a text are in view.
const LINES: usize = 40;

const SIGNED_OUT: &str = "You aren’t signed in here any more.";
const ON_ITS_WAY: &str = "The new version is on its way. It is shown here once it is saved.";
const NOT_OVER: &str = "Nothing has changed: somebody has saved again, or your text doesn’t fit. Look at it once more.";
const TOO_LONG: &str = "This text is too long to be changed here.";
const ODD_LINES: &str = "This text has line ends that can’t be changed here yet.";
const APPROXIMATE: &str =
    "Lines and pages can break elsewhere than in the program it was made with.";
const CHARTS: &str = "Charts in this file show the old numbers until Excel opens it.";
const TOO_LARGE: &str = "This picture is too large to be shown. You can still save it.";
pub const RESCUED: &str = "What you typed couldn’t be saved. It is in your clipboard.";
/// Nothing is sent that a restart wouldn't know of.
pub const UNKEPT: &str = "This computer can’t keep your changes right now, so they aren’t sent either. Is its disk full? \
                          Aulora tries again by itself.";
/// So many changes are named that aren't saved. Copying takes the words of all.
const MOST_NAMED: usize = 10;
const MOVED: &str =
    "Somebody has saved since you opened this. Look at the versions again before you decide.";
const BROKEN: &str = "This can’t be shown. You can still save the file.";

/// What somebody has changed while this computer can't keep it. It is nowhere but here, and a line
/// can show its old words again, so they can be copied.
pub fn held_back<V: Shows>(view: &V, edits: &Edits, cx: &Context<V>, copied: fn(&mut V)) -> Div {
    let own = typed(edits);
    let changes = did(edits).into_iter().take(MOST_NAMED).enumerate();
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_2()
        .px_6()
        .py_3()
        .child(kit::note(
            view.at().colors(cx),
            view.part("held"),
            "This isn’t saved yet:",
        ))
        .children(changes.map(|(at, words)| {
            kit::paragraph(view.part(&format!("held.{at}")), words).line_clamp(4)
        }))
        .children((!own.is_empty()).then(|| {
            let copy = view.press(
                "held.copy",
                "Copy what I typed",
                true,
                cx,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(own.clone()));
                    copied(this);
                    cx.notify();
                },
            );
            div().flex().child(copy)
        }))
}

/// Nobody can say what was typed here before a restart. Nothing takes its place before somebody has
/// chosen that.
pub fn unknown<V: Shows>(
    view: &V,
    cx: &Context<V>,
    start: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> Div {
    let words = kit::status(view.at().colors(cx), view.part("unknown"), UNREADABLE, true);
    let button = view.press(
        "without",
        "Start without the earlier draft",
        true,
        cx,
        move |this, _, cx| start(this, cx),
    );
    div()
        .flex()
        .flex_col()
        .flex_none()
        .items_start()
        .gap_2()
        .px_6()
        .py_3()
        .child(words)
        .child(button)
}

/// What is beside the content.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Beside {
    History,
    Conflicts,
    /// Those of a PDF.
    Comments,
}

/// Someone types into a text.
struct Writing {
    field: Field,
    /// What the shared state knows of it, with the line breaks of the file. The field has only
    /// one kind.
    known: String,
    /// Somebody else has saved while an input method was composing here.
    waits: bool,
    _follows: Subscription,
}

pub struct FileView {
    files: Entity<Files>,
    /// The two versions of each conflict as somebody has them before them. Others can save while
    /// they decide.
    compared: BTreeMap<i64, Compared>,
    host: Host,
    id: Id,
    /// The title that the tab has.
    named: SharedString,
    beside: Option<Beside>,
    /// An older version that is shown instead of the current one.
    looking: Option<i64>,
    paper: Paper,
    writing: Option<Writing>,
    /// The content was shown before it was known what somebody had typed there.
    early: bool,
    /// What is on screen is this person's own text, and not that of the version.
    own: bool,
    /// Somebody looks for words in it.
    finding: Option<Finding>,
    /// The version of a picture that somebody wants to turn, until its size is here.
    framing: Option<i64>,
    frame: Option<Frame>,
    /// The picture's version, and its number in the model.
    picture: Option<(i64, u64)>,
    /// The pictures of a presentation.
    album: Option<(Entity<Album>, Subscription)>,
    zoom: Zoom,
    /// A film or a sound that somebody plays.
    play: Option<Playing>,
    /// The button that begins it, and whatever takes its place.
    play_focus: FocusHandle,
    /// The pages of a PDF, and what is marked on them.
    pdf: Option<Sheets>,
    /// A new version that waits for an answer.
    asking: Option<Adding>,
    /// The bytes of a version that Google Drive has lost.
    supplying: Option<Supplying>,
    /// Somebody is asked whether a link to Google Drive is to end.
    ending: Option<link::EndingLink>,
    /// Both versions of a conflict, side by side.
    both: Option<Both>,
    /// Another name, place or reader.
    managing: Managing,
    /// What can be done with the file as a whole is shown.
    options: bool,
    /// A new version was chosen here, so what is told next is about that.
    replacing: bool,
    /// Somebody wants to take a change back, and others have written since.
    asks_back: bool,
    /// Where the question is.
    asks: FocusHandle,
    /// What gets the keyboard once it is drawn.
    next: Option<FocusHandle>,
    said: Option<(SharedString, bool)>,
    acts: Vec<u64>,
    drawn: Drawn,
    zone: TimeZone,
    focus: FocusHandle,
    _follows: [Subscription; 3],
}

impl FileView {
    pub fn new(files: Entity<Files>, host: Host, id: Id, cx: &mut Context<Self>) -> Self {
        files.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.open_file(&id, now));
        });
        let follows = [
            cx.observe(&files, |this, _, cx| {
                this.follow(cx);
                cx.notify();
            }),
            cx.subscribe(&files, |this, _, heard: &Heard, cx| this.hear(&heard.0, cx)),
            cx.on_release(|this, cx| {
                this.forget_frame(cx);
                this.close_both(cx);
                this.end_play(cx);
                this.give_up(cx);
                let (id, picture) = (this.id.clone(), this.picture);
                this.files.update(cx, |files, cx| {
                    if let Some((_, view)) = picture {
                        files.close_picture(view, cx);
                    }
                    files.call(cx, |drive, now| drive.close_file(&id, now));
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
            compared: BTreeMap::new(),
            host,
            id,
            named: SharedString::default(),
            beside: None,
            looking: None,
            paper: Paper::new(),
            writing: None,
            early: false,
            own: false,
            finding: None,
            framing: None,
            frame: None,
            picture: None,
            album: None,
            zoom: Zoom::default(),
            play: None,
            play_focus: cx.focus_handle(),
            pdf: None,
            asking: None,
            supplying: None,
            ending: None,
            both: None,
            managing: Managing::new(cx),
            options: false,
            replacing: false,
            asks_back: false,
            asks: cx.focus_handle(),
            next: None,
            said: None,
            acts: vec![],
            drawn: Drawn::default(),
            zone: TimeZone::system(),
            focus: cx.focus_handle().tab_stop(true),
            _follows: follows,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("file.{name}"))
    }

    fn sheet<'a>(&self, cx: &'a App) -> Option<&'a Sheet> {
        self.files.read(cx).drive(cx)?.file(&self.id)
    }

    fn name(&self, cx: &App) -> String {
        let name = self.sheet(cx).and_then(|sheet| sheet.file()?.name.clone());
        clean(&name.unwrap_or_default())
    }

    fn call(
        &self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Drive, aulora_drive::Now) -> aulora_drive::Out,
    ) {
        self.files.update(cx, |files, cx| files.call(cx, call));
    }

    fn act(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Drive, aulora_drive::Now) -> (u64, aulora_drive::Out),
    ) {
        let act = self.files.update(cx, |files, cx| files.with(cx, call));
        self.acts.extend(act);
        self.said = None;
        cx.notify();
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        if self.managed(say, cx) {
            return;
        }
        match say {
            _ if self.hear_drawn(say) => {}
            Say::Acted { act, result } if self.acts.contains(act) => {
                self.acts.retain(|own| own != act);
                if let Err(why) = result {
                    self.said = Some((why.clone().into(), true));
                }
                self.has_ended(*act, result.is_ok());
            }
            Say::Saved { act, .. } if self.acts.contains(act) => {
                self.acts.retain(|own| own != act);
                self.close_both(cx);
                (self.looking, self.beside) = (None, None);
                self.said = Some(("Done.".into(), false));
            }
            Say::Speak(words) => self.said = Some((words.clone().into(), false)),
            Say::Tell(why) if std::mem::take(&mut self.replacing) => {
                self.said = Some((why.clone().into(), true));
            }
            // Others' changes are in it. What is on screen is no longer what is saved.
            Say::Reread(file) if *file == self.id => {
                // Without its text the field would go too, in the middle of a word.
                if !self.is_composing(cx) {
                    self.paper.grows_old(cx);
                }
            }
            // The words are nowhere else any more. They stay on screen until someone took them.
            Say::Rescue(all) => {
                let own = all.iter().find(|one| one.file == self.id);
                let Some(own) = own else { return };
                let typed = self.paper.typed(cx);
                self.paper.clear();
                let all = [Some(own.text.clone()), typed].into_iter().flatten();
                let all: Vec<String> = all.chain(self.close_pdf(cx)).collect();
                cx.write_to_clipboard(ClipboardItem::new_string(all.join("\n")));
                self.said = Some((RESCUED.into(), true));
            }
            _ => return,
        }
        cx.notify();
    }

    /// Takes over what the shared state has: the title, and the content once it is whole.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let composes = self.is_composing(cx);
        let writing = self.writing.as_mut();
        if !composes && writing.is_some_and(|own| std::mem::take(&mut own.waits)) {
            return self.join_texts(cx);
        }
        let Some(sheet) = self.sheet(cx) else {
            // Nobody is signed in there any more.
            self.paper.clear();
            self.writing = None;
            self.album = None;
            self.forget_frame(cx);
            self.close_pdf(cx);
            self.close_both(cx);
            self.end_play(cx);
            return;
        };
        if sheet.fresh().is_gone() {
            // `Say::Rescue` has taken it along if there was more.
            let typed: Vec<String> = self
                .paper
                .typed(cx)
                .into_iter()
                .chain(self.close_pdf(cx))
                .collect();
            self.paper.clear();
            self.writing = None;
            self.album = None;
            self.forget_frame(cx);
            self.close_both(cx);
            self.end_play(cx);
            if !typed.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(typed.join("\n")));
                self.said = Some((RESCUED.into(), true));
            }
            cx.notify();
            return;
        }
        let revision = self
            .looking
            .or(sheet.content().map(|(revision, _)| revision));
        let content = revision.and_then(|revision| {
            let (there, all) = sheet.progress(revision);
            let whole = all == Some(there);
            // Of a picture and a PDF something else is shown than what can be read.
            let shown = |content: &&Content| {
                whole && !matches!(content, Content::Picture(_) | Content::Pdf(_))
            };
            Some((revision, sheet.content_of(revision).filter(shown)?))
        });
        let known = self.paper.held.as_ref().map(|held| held.version.clone());
        // Nothing is on screen, and nothing may be on its way.
        let misses = known.is_none() && content.is_none() && self.looking.is_none();
        let misses = misses && sheet.content().is_none() && sheet.can_read();
        // Whoever types has more on screen than the server. That comes with a later version.
        let types = sheet.unsaved().is_some() && sheet.stop().is_none() && known.is_some();
        // What was typed before a restart can come after the text, which is the same version then.
        // Nobody could type before that, so all of it is taken once more.
        let unread = sheet.is_unread();
        let late = self.early && !unread;
        let types = (types || self.paper.is_changing(cx)) && !late;
        // Their own text stays on screen until how the file is now has to be seen instead.
        let own = sheet.own_text().filter(|_| self.looking.is_none());
        let types = types || (own.is_some() && known.is_some());
        let turns = self.own && sheet.is_apart();
        let new = content.map(|(revision, content)| (revision.to_string(), content));
        let is_new = |version: &String| late || turns || known.as_ref() != Some(version);
        let new = new.filter(|(version, _)| is_new(version) && !types);
        let is_shown =
            |own: &&str| (self.writing.as_ref()).is_some_and(|writing| writing.known == **own);
        let own = own.filter(|own| (known.is_some() || new.is_some()) && !is_shown(own));
        // A field that is composing takes no other text.
        let waits = composes && (new.is_some() || own.is_some());
        let new = new.filter(|_| !composes);
        let own = own.filter(|_| !composes).map(str::to_owned);
        let may = sheet.shown().is_some_and(|shown| shown.edit);
        let picture = self.wanted_picture(sheet);
        if let Some((version, content)) = new {
            let held = Held::new(version, content, region(cx));
            self.early = unread;
            let looks = self.looking.is_some();
            if let Content::Text(text) = &held.content
                && own.is_none()
            {
                self.write(text.text.concat(), may && !looks, cx);
                self.own = false;
            }
            self.paper.take(held);
            self.count_hits(cx);
        }
        if let Some(own) = own {
            self.write(own, may, cx);
            (self.own, self.early) = (true, unread);
            self.count_hits(cx);
        }
        if let Some(revision) = picture {
            let id = self.id.clone();
            let old = self.picture.take();
            let view = self.files.update(cx, |files, cx| {
                if let Some((_, old)) = old {
                    files.close_picture(old, cx);
                }
                files.open_picture(&id, revision, cx)
            });
            self.picture = Some((revision, view));
            self.zoom = Zoom::default();
        }
        if waits && let Some(writing) = &mut self.writing {
            writing.waits = true;
        }
        if misses {
            let id = self.id.clone();
            self.call(cx, |drive, now| drive.read_current(&id, now));
        }
        self.look_at_slide(cx);
        self.follow_frame(cx);
        self.follow_pdf(cx);
        self.follow_play(cx);
        self.follow_conflicts(cx);
        self.follow_links(cx);
        self.follow_both(cx);
        let name: SharedString = self.name(cx).into();
        if name != self.named {
            self.named = name.clone();
            self.host.set_title(name, cx);
        }
    }

    /// Has the pictures loaded that the slide on screen shows. An older version has others.
    fn look_at_slide(&mut self, cx: &mut Context<Self>) {
        // Between two versions there is nothing for a moment, and the pictures stay for the next.
        let Some(held) = &self.paper.held else { return };
        let revision = held.version.parse().ok();
        let (Some(images), Some(revision)) = (self.paper.images(), revision) else {
            self.album = None;
            return;
        };
        if self.album.is_none() {
            if images.is_empty() {
                return;
            }
            let (files, id) = (self.files.clone(), self.id.clone());
            let album = files.update(cx, |files, cx| files.album(&id, revision, cx));
            let hears = cx.observe(&album, |_, _, cx| cx.notify());
            self.album = Some((album, hears));
        }
        if let Some((album, _)) = &self.album {
            album.update(cx, |album, cx| album.look(revision, &images, cx));
        }
    }

    /// Remembers which versions are shown for each conflict. It doesn't follow when one of them moves
    /// on: a decision counts only for what somebody saw.
    fn follow_conflicts(&mut self, cx: &App) {
        let mut open = vec![];
        if self.beside == Some(Beside::Conflicts)
            && let Some(sheet) = self.sheet(cx)
        {
            let all = sheet.conflicts().iter();
            open.extend(all.filter_map(|one| sheet.compare(one.id)));
        }
        let is_open = |id: &i64| open.iter().any(|one: &Compared| one.conflict.id == *id);
        self.compared.retain(|id, _| is_open(id));
        for one in open {
            self.compared.entry(one.conflict.id).or_insert(one);
        }
    }

    /// The version whose picture has to be loaded, if it is another one than before.
    fn wanted_picture(&self, sheet: &Sheet) -> Option<i64> {
        // Whoever turns a picture goes on with the one that they see.
        if self.frame.is_some() || self.framing.is_some() {
            return None;
        }
        let (file, shown) = (sheet.file()?, sheet.shown()?);
        let wanted = self.looking.unwrap_or(file.revision);
        let is_new = self.picture.is_none_or(|(revision, _)| revision != wanted);
        let fits = file.size <= MOST_SHOWN;
        (shown.viewer == Viewer::Picture && shown.bytes && is_new && fits).then_some(wanted)
    }

    // Typing into a text.

    /// Shows a text in a field. A field that changes the text by itself isn't used for typing.
    fn write(&mut self, known: String, may: bool, cx: &mut Context<Self>) {
        let fits = may && known.len() <= MOST_TYPED;
        if !fits {
            self.writing = None;
            return;
        }
        let shown = with_plain_breaks(&known);
        let field = match &self.writing {
            Some(writing) => writing.field.clone(),
            None => {
                // Enter begins a new line, unlike in a message.
                let field = Field::editor(self.id("text"), "Text of the file", cx);
                field.set_rows(LINES, cx);
                field
            }
        };
        // Known first, so that this isn't taken for typing.
        if let Some(writing) = &mut self.writing {
            writing.known.clone_from(&known);
        }
        if *field.value(cx) != *shown {
            field.set_value(shown.clone(), cx);
        }
        if *field.value(cx) != *shown {
            self.writing = None;
            return;
        }
        if self.writing.is_none() {
            let follows = field.observe(cx, Self::typed);
            self.writing = Some(Writing {
                field,
                known,
                waits: false,
                _follows: follows,
            });
        }
    }

    /// Whether an input method is composing a word in the text.
    fn is_composing(&self, cx: &App) -> bool {
        let writing = self.writing.as_ref();
        writing.is_some_and(|own| own.field.is_composing(cx))
    }

    /// An input method is done with its word, and somebody else has saved meanwhile. Their
    /// version comes into the field, with what was written here.
    fn join_texts(&mut self, cx: &mut Context<Self>) {
        if self.own && self.sheet(cx).is_some_and(Sheet::is_apart) {
            // Their word still belongs into their own text, which stands beside the new one.
            self.keep_word(cx);
            return self.follow(cx);
        }
        let Some(writing) = &self.writing else {
            return;
        };
        let field = writing.field.clone();
        let had = with_plain_breaks(&writing.known);
        let (mine, chosen) = (field.value(cx), field.selection(cx).unwrap_or_default());
        self.follow(cx);
        let Some(writing) = &self.writing else {
            return;
        };
        let both = merge::carry(&had, &mine, &with_plain_breaks(&writing.known));
        if *field.value(cx) != *both {
            let chosen = merge::follow(&mine, &both, chosen);
            field.set_value_at(both, chosen, cx);
        }
        self.typed(cx);
    }

    /// The word that an input method has just finished in one's own text.
    fn keep_word(&mut self, cx: &mut Context<Self>) {
        let Some(writing) = &mut self.writing else {
            return;
        };
        let value = writing.field.value(cx);
        let edits = match typed_change(&writing.known, &value) {
            Ok(None) => return,
            Ok(Some((edits, after))) => {
                writing.known = after;
                edits
            }
            Err(why) => {
                self.said = Some((why.into(), true));
                return;
            }
        };
        let id = self.id.clone();
        let kept = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.edit_own(&id, edits, now))
        });
        if let Some(Err(why)) = kept {
            self.said = Some((why.into(), true));
        }
    }

    /// Someone typed, or only the caret moved. A word that they are still choosing stays here,
    /// because what is typed is saved for everybody.
    fn typed(&mut self, cx: &mut Context<Self>) {
        if self.is_composing(cx) {
            return;
        }
        let Some(writing) = &mut self.writing else {
            return;
        };
        if std::mem::take(&mut writing.waits) {
            return self.join_texts(cx);
        }
        let value = writing.field.value(cx);
        let before = writing.known.clone();
        let sent = match typed_change(&before, &value) {
            Ok(None) => return,
            Ok(Some((edits, after))) => {
                writing.known = after;
                self.own = true;
                self.edit(edits, cx)
            }
            Err(why) => Err(why.to_owned()),
        };
        if let Err(why) = sent {
            // It can't be kept, so it must not look as if it were.
            if let Some(writing) = &mut self.writing {
                let shown = with_plain_breaks(&before);
                writing.known = before;
                let field = writing.field.clone();
                field.set_value(shown, cx);
            }
            self.said = Some((why.into(), true));
        }
        self.count_hits(cx);
        cx.notify();
    }

    fn edit(&self, edits: Edits, cx: &mut Context<Self>) -> Result<(), String> {
        let id = self.id.clone();
        let result = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.edit(&id, edits, now))
        });
        result.unwrap_or_else(|| Err(SIGNED_OUT.into()))
    }

    // What someone does beside that.

    fn replace(&mut self, cx: &mut Context<Self>) {
        // The one that they have before them now. Others can save while they choose.
        let seen = self
            .sheet(cx)
            .and_then(|sheet| Some(sheet.file()?.revision));
        let Some(seen) = seen else { return };
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Upload".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let begun = this.update(cx, |this, cx| {
                (this.replacing, this.said) = (true, None);
                let id = this.id.clone();
                this.files
                    .update(cx, |files, cx| files.replace((id, seen), path, cx))
            });
            let Ok(begun) = begun else { return };
            let asks = begun.await;
            let _ = this.update(cx, |this, cx| {
                if asks.is_some() {
                    this.asking = asks;
                    this.next = Some(this.asks.clone());
                } else if this.replacing {
                    this.said = Some((ON_ITS_WAY.into(), false));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Someone answers the question about a new version that says where it was taken.
    fn answer(&mut self, take: Option<Take>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(mut adding) = self.asking.take() else {
            return;
        };
        match take {
            Some(take) => {
                adding.answer(take);
                let files = self.files.clone();
                self.asking = files.update(cx, |files, cx| files.send(adding, cx));
                if self.asking.is_none() && take != Take::Leave {
                    self.said = Some((ON_ITS_WAY.into(), false));
                }
            }
            None => self.said = Some((LEFT.into(), false)),
        }
        self.next = Some(self.focus.clone());
        cx.notify();
    }

    fn open_side(&mut self, side: Beside, cx: &mut Context<Self>) {
        self.close_both(cx);
        self.beside = (self.beside != Some(side)).then_some(side);
        if self.looking.take().is_some() {
            self.paper.clear();
        }
        if self.beside == Some(Beside::History) {
            let id = self.id.clone();
            self.call(cx, |drive, now| drive.history(&id, now));
        }
        self.follow(cx);
        cx.notify();
    }

    /// Shows an older version, or the current one again.
    fn look_at(&mut self, revision: Option<i64>, cx: &mut Context<Self>) {
        if self.is_busy(cx) || self.has_marks(cx) {
            return;
        }
        self.close_both(cx);
        self.end_play(cx);
        self.looking = revision;
        // Of a picture and the like the bytes are loaded, as soon as another version is wanted.
        let can_read = self.sheet(cx).is_some_and(Sheet::can_read);
        if let Some(revision) = revision.filter(|_| can_read) {
            let id = self.id.clone();
            self.call(cx, |drive, now| drive.read_version(&id, revision, now));
        }
        let shown = self.sheet(cx).and_then(Sheet::shown);
        if revision.is_some() && shown.is_some_and(|it| is_media(it.viewer)) {
            // Only the history says how large an older one is.
            let id = self.id.clone();
            self.call(cx, |drive, now| drive.history(&id, now));
        }
        self.paper.clear();
        self.follow(cx);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let plain = stroke.modifiers == Modifiers::default() && !event.is_held;
        if self.manage_key(event, w, cx) || self.find_key(event, w, cx) || self.undo_key(event, cx)
        {
            // It was for a form, for the search, or for the last change.
        } else if plain && stroke.key == "escape" && self.asks.contains_focused(w, cx) {
            self.answer(None, w, cx);
        } else if plain && stroke.key == "escape" && self.asks_to_end(w, cx) {
            self.keep_link(cx);
        } else if self.both_key(event, w, cx) {
            // It was for the comparison.
        } else if self.both.is_some() {
            // What is behind it can't be changed.
            return;
        } else if plain && self.marks_key(event, w, cx) {
            // It was for a mark.
        } else if self.is_looking(w, cx) {
            return;
        } else if !self.managing.has_form() && self.zoom_key(event, cx) {
            // It was for a picture.
        } else {
            // The field of a text has its own way of scrolling.
            let writes = self.writing.is_some() && self.looking.is_none();
            if writes || !self.paper_key(event, w, cx) {
                return;
            }
        }
        cx.stop_propagation();
    }

    fn decide(&mut self, conflict: i64, keep: Option<Side>, cx: &mut Context<Self>) {
        let file = self.sheet(cx).and_then(|sheet| sheet.file().cloned());
        let (Some(compared), Some(file)) = (self.compared.get(&conflict).cloned(), file) else {
            return;
        };
        self.act(cx, |drive, now| {
            let decision = match (keep, drive.new_id()) {
                (Some(side), _) => Decision::Keep { side },
                (None, Some(new)) => {
                    let name = file.name.clone().unwrap_or_default();
                    let name = aulora_client_files::conflict::name_beside(&name, "other version");
                    compared.keep_both(Side::Current, new, name, &file)
                }
                (None, None) => return (0, drive.tick(now)),
            };
            drive.decide(&compared, decision, now)
        });
    }

    /// Somebody else was faster, and this person puts their own text over the version that is shown
    /// now.
    fn put_over(&mut self, offered: PutOver, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        let id = self.id.clone();
        let apart = self.sheet(cx).is_some_and(Sheet::is_apart);
        let done = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.put_over(&id, offered, now))
        });
        if done != Some(true) {
            self.said = Some((NOT_OVER.into(), true));
        } else if apart {
            self.paper.clear();
        }
        self.follow(cx);
        cx.notify();
    }

    /// They give up what isn't saved yet, or have seen that all of it is saved beside the current
    /// version.
    fn give_up_mine(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        let id = self.id.clone();
        self.call(cx, |drive, now| drive.go_on(&id, None, now));
        self.paper.clear();
        self.follow(cx);
        cx.notify();
    }
}

/// What stands beside the name, about what was typed.
pub fn state_words(state: State, online: bool) -> (&'static str, bool) {
    match state {
        State::Saved => ("Saved", false),
        State::Unsaved | State::Saving if online => ("Saving…", false),
        State::Unsaved | State::Saving | State::Waiting(_) => (
            "Not saved yet. It is kept on this computer and saved later.",
            false,
        ),
        State::SignIn => ("Not saved yet. Sign in again to save it.", true),
        State::Stopped => ("Not saved. Look at it below.", true),
    }
}

impl FileView {
    fn button(
        &self,
        name: &str,
        words: impl Into<SharedString>,
        enabled: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        kit::button(colors, self.id(name), words, Kind::Other, enabled).when(enabled, |x| {
            x.on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
        })
    }

    fn head(&self, sheet: &Sheet, account: &Account, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let files = self.files.read(cx);
        let now = files.server_time(cx);
        let online = files.drive(cx).is_some_and(Drive::is_online);
        let file = sheet.file();
        let rights = file.map(|file| Rights {
            file,
            user: &account.kept.user,
        });
        let may = |of: fn(&Rights<'_>) -> bool| rights.as_ref().is_some_and(of);
        let (state, problem) = state_words(sheet.saving(), online);
        let by = file.map(|file| {
            let by = if file.saved_by == account.kept.user {
                "you"
            } else {
                account.lists.called(&file.saved_by)
            };
            let bytes = size(u64::try_from(file.size).unwrap_or_default());
            format!(
                "Saved by {by}, {}, {bytes}",
                moment(file.saved_at, now, &self.zone)
            )
        });
        let shown = sheet.shown();
        let notes = [
            age(sheet.fresh(), now, &self.zone),
            shown.and_then(|shown| shown.why.as_ref().map(|why| why.message().to_owned())),
            shown
                .is_some_and(|it| it.approximate)
                .then(|| APPROXIMATE.into()),
            sheet.has_stale_charts().then(|| CHARTS.into()),
            files
                .drive(cx)
                .is_some_and(Drive::is_unkept)
                .then(|| UNKEPT.into()),
            sheet
                .is_behind()
                .then(|| "There is a newer version. It is being loaded.".into()),
            self.looking
                .map(|it| format!("You are looking at version {it}. It can’t be changed.")),
        ];
        let conflicts = sheet.conflicts().len();
        let conflicts = (conflicts > 0).then(|| {
            let words = format!("Decide between versions ({conflicts})");
            self.button("conflicts", words, true, cx, |this, cx| {
                this.open_side(Beside::Conflicts, cx);
            })
        });
        let is_pdf = shown.is_some_and(|it| matches!(it.viewer, Viewer::Pages(_)));
        let comments = is_pdf.then(|| {
            self.button("comments", "Marks and comments", true, cx, |this, cx| {
                this.open_side(Beside::Comments, cx);
            })
        });
        let turns = self
            .can_frame(sheet, online)
            .then(|| self.button("frame-begin", "Turn or crop", true, cx, Self::begin_frame));
        let back = self.looking.map(|_| {
            self.button(
                "current",
                "Back to the current version",
                true,
                cx,
                |this, cx| {
                    this.look_at(None, cx);
                },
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
            .children(by.map(|by| kit::note(colors, self.id("by"), by)))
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
                    .children(back)
                    .child(self.button(
                        "save",
                        "Save to this computer",
                        may(|it| it.read().is_ok()),
                        cx,
                        |this, cx| {
                            let name = this.name(cx);
                            save_as(&this.files, this.id.clone(), this.looking, &name, cx);
                        },
                    ))
                    .child(self.button(
                        "replace",
                        "Upload a new version",
                        may(|it| it.save().is_ok()) && online,
                        cx,
                        Self::replace,
                    ))
                    .child(
                        self.button("history", "Versions", file.is_some(), cx, |this, cx| {
                            this.open_side(Beside::History, cx);
                        }),
                    )
                    .children(self.zoom_buttons(cx))
                    .children(turns)
                    .children(comments)
                    .children(conflicts)
                    .children(self.undo_buttons(cx))
                    .children(file.map(|_| {
                        self.button("options", "Options", true, cx, |this, cx| {
                            this.options = !this.options;
                            this.managing.close();
                            cx.notify();
                        })
                        .aria_expanded(self.options)
                    })),
            )
            .children(file.filter(|_| self.options).map(|file| {
                let readers = kit::paragraph(self.id("readers"), readers(file, account));
                let tools = self.tools(file, account, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(readers)
                    .child(div().flex().flex_wrap().gap_2().children(tools))
            }))
            .children(self.links(sheet, account, cx))
    }

    /// Why nothing is saved, and what can be done about it.
    fn stopped(&self, stop: &Stop, sheet: &Sheet, cx: &Context<Self>) -> Option<Div> {
        let colors = self.host.colors(cx);
        let words: String = match stop {
            // It goes on by itself once the new version is here.
            Stop::Read { review } if review.is_empty() && sheet.unsaved().is_none() => return None,
            Stop::Read { .. } => {
                "Others have changed this file too. Look at it as it is now.".into()
            }
            Stop::Moved { why, .. } => format!("Somebody was faster. {why}"),
            Stop::Conflict(_) => "Your version is saved beside the current one.".into(),
            Stop::Unsure => "Nobody can say whether your change arrived.".into(),
            Stop::Refused(why) => why.clone(),
            Stop::Gone => return None,
        };
        let own = sheet
            .unsaved()
            .map(|edits| typed(&edits))
            .unwrap_or_default();
        let unsaved = sheet.unsaved();
        // It says so only if all of it is.
        let saved = unsaved.is_none();
        // Everything that isn't there is named, also what isn't a word, such as a turn.
        let done = unsaved.as_ref().map(did).unwrap_or_default();
        let again = unsaved.filter(fits_anywhere);
        let ways = [
            sheet.put_over().map(|offered| {
                let (name, words) = match offered.how {
                    How::Add => ("add-mine", "Add my text to it"),
                    How::Replace => ("put-mine", "Put my text over it"),
                    How::Again => ("try-mine", "Try again"),
                };
                // Another button for each version, so that a pointer that is down on this one takes
                // nothing that nobody has seen.
                let name = format!("{name}.{}", offered.revision);
                self.button(&name, words, true, cx, move |this, cx| {
                    this.put_over(offered, cx);
                })
                .debug_selector(|| "put-mine".into())
            }),
            again.map(|edits| {
                let seen = sheet.file().map(|file| file.revision);
                self.button(
                    &format!("again.{}", seen.unwrap_or_default()),
                    "Do it on this version",
                    true,
                    cx,
                    move |this, cx| {
                        let now = this.sheet(cx).and_then(Sheet::file);
                        if now.map(|file| file.revision) != seen {
                            return;
                        }
                        let (id, edits) = (this.id.clone(), edits.clone());
                        this.call(cx, |drive, now| drive.go_on(&id, Some(edits), now));
                        cx.notify();
                    },
                )
            }),
            matches!(stop, Stop::Moved { .. }).then(|| {
                self.button("beside", "Save mine beside it", true, cx, |this, cx| {
                    let id = this.id.clone();
                    this.files.update(cx, |files, cx| {
                        files.with(cx, |drive, now| drive.save_beside(&id, now));
                    });
                })
            }),
            (!own.is_empty()).then(|| {
                let words = own.clone();
                self.button("copy", "Copy what I typed", true, cx, move |this, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
                    this.said = Some(("Copied.".into(), false));
                    cx.notify();
                })
            }),
            // Two buttons, so that a pointer that is down on the first one never drops anything.
            Some(self.button(
                if saved { "go-on" } else { "drop-mine" },
                if saved { "Go on" } else { "Drop mine" },
                true,
                cx,
                |this, cx| this.give_up_mine(cx),
            )),
        ];
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .px_6()
                .py_3()
                .child(kit::status(colors, self.id("stop"), words, true))
                .children(done.into_iter().enumerate().map(|(at, words)| {
                    kit::note(colors, self.id(&format!("did.{at}")), words).line_clamp(4)
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(ways.into_iter().flatten()),
                ),
        )
    }

    fn side(&self, sheet: &Sheet, account: &Account, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let colors = self.host.colors(cx);
        let name = match self.beside? {
            Beside::History => "Versions",
            Beside::Conflicts => "Decide between versions",
            Beside::Comments => "Marks and comments",
        };
        let rows: Vec<Div> = match self.beside? {
            Beside::History => self.history(sheet, account, cx),
            Beside::Conflicts => self.conflicts(sheet, cx),
            Beside::Comments => {
                let copy = self.drawn_copy(cx).into_iter();
                copy.chain(self.comments(cx)).collect()
            }
        };
        let id = self.id("side");
        Some(
            div()
                .id(id)
                .role(Role::Group)
                .aria_label(name)
                .flex()
                .flex_col()
                .flex_none()
                .w(kit::space(80))
                .h_full()
                .overflow_y_scroll()
                .gap_3()
                .p_4()
                .border_l_1()
                .border_color(kit::color(colors.border))
                .child(kit::section(self.id("side-title"), name))
                .children(rows),
        )
    }

    fn history(&self, sheet: &Sheet, account: &Account, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let (Some(versions), Some(file)) = (sheet.versions(), sheet.file()) else {
            return vec![];
        };
        let now = self.files.read(cx).server_time(cx);
        let user = &account.kept.user;
        let is_picture = sheet.shown().is_some_and(|it| {
            matches!(it.viewer, Viewer::Picture | Viewer::Pages(_)) || is_media(it.viewer)
        });
        let has_content = is_picture || sheet.content().is_some() || self.paper.held.is_some();
        let row = |version: &aulora_api::files::Version| {
            let rights = Rights { file, user };
            let read = history::read(version, rights);
            let restore = history::restore(version, rights);
            let by = if version.author == *user {
                "You"
            } else {
                account.lists.called(&version.author)
            };
            let revision = version.revision;
            let when = moment(version.at, now, &self.zone);
            let words = format!("Version {revision}, {by}, {when}");
            let button = |name: &str,
                          words: &'static str,
                          enabled,
                          act: fn(&mut Self, i64, &mut Context<Self>)| {
                self.button(
                    &format!("{name}.{revision}"),
                    words,
                    enabled,
                    cx,
                    move |this, cx| {
                        act(this, revision, cx);
                    },
                )
                .aria_label(format!("{words}, version {revision}"))
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(words)
                .children(read.err().map(|why| {
                    let id = self.id(&format!("why.{revision}"));
                    kit::note(colors, id, why.message())
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .when(has_content, |x| {
                            x.child(button("look", "Look", read.is_ok(), |this, at, cx| {
                                this.look_at(Some(at), cx);
                            }))
                        })
                        .child(button("keep", "Save", read.is_ok(), |this, at, cx| {
                            let name = this.name(cx);
                            save_as(&this.files, this.id.clone(), Some(at), &name, cx);
                        }))
                        .child(button(
                            "restore",
                            "Make current",
                            restore.is_ok(),
                            |this, at, cx| {
                                let id = this.id.clone();
                                this.act(cx, |drive, now| drive.restore(&id, at, now));
                            },
                        )),
                )
        };
        versions.latest_first().map(row).collect()
    }

    fn conflicts(&self, sheet: &Sheet, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let may = sheet.file().is_some_and(|file| file.can_edit);
        let head = sheet.file().map_or(0, |file| file.revision);
        let row = |own: &Compared| {
            let conflict = &own.conflict;
            let (id, tip) = (conflict.id, conflict.tip);
            // Another version is there now than the one that they may have looked at.
            let moved = match own.standing(head, sheet.conflicts()) {
                Standing::Moved(now) => Some(now),
                Standing::Same | Standing::Decided => None,
            };
            let may = may && moved.is_none();
            let from = if conflict.from_drive {
                "It comes from Google Drive."
            } else {
                "Somebody saved it over an older version."
            };
            let keep = |name: &str, words: &'static str, side: Option<Side>| {
                self.button(&format!("{name}.{id}"), words, may, cx, move |this, cx| {
                    this.decide(id, side, cx);
                })
            };
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(kit::paragraph(
                    self.id(&format!("waits.{id}")),
                    format!(
                        "Version {tip} waits beside version {}, the current one.",
                        own.head
                    ),
                ))
                .child(kit::note(colors, self.id(&format!("from.{id}")), from))
                .child(self.button(
                    &format!("compare.{id}"),
                    "Compare both side by side",
                    moved.is_none(),
                    cx,
                    move |this, cx| this.look_at_both(id, cx),
                ))
                .child(self.button(
                    &format!("other.{id}"),
                    "Look at it",
                    true,
                    cx,
                    move |this, cx| {
                        this.look_at(Some(tip), cx);
                    },
                ))
                .child(keep("current", "Keep the current one", Some(Side::Current)))
                .child(keep("tip", "Keep the other one", Some(Side::Other)))
                .child(keep("both", "Keep both, as two files", None))
                .children(moved.map(|now| {
                    let again = self.button(
                        &format!("again.{id}"),
                        "Decide between the newest ones",
                        true,
                        cx,
                        move |this, cx| {
                            this.compared.insert(id, now.clone());
                            this.look_at(None, cx);
                        },
                    );
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_2()
                        .child(kit::status(
                            colors,
                            self.id(&format!("moved.{id}")),
                            MOVED,
                            true,
                        ))
                        .child(again)
                }))
        };
        self.compared.values().map(row).collect()
    }

    // The content.

    fn body(&self, sheet: &Sheet, w: &Window, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let say = |words: SharedString, problem| {
            let status = kit::status(colors, self.id("body"), words, problem);
            div().p_6().child(status).into_any_element()
        };
        if let Some(both) = &self.both {
            return self.drawn_both(both, sheet, cx);
        }
        let Some(shown) = sheet.shown() else {
            return say("Loading…".into(), false);
        };
        let revision = self.looking.or(sheet.file().map(|file| file.revision));
        let problem = revision.and_then(|revision| sheet.problem(revision));
        let by_itself = matches!(shown.viewer, Viewer::Picture | Viewer::Pages(_));
        if let Some(why) = problem.filter(|_| !by_itself) {
            return say(why.to_owned().into(), true);
        }
        match shown.viewer {
            Viewer::Picture => match &self.frame {
                Some(frame) => self.drawn_frame(frame, sheet, cx),
                None => self.drawn_picture(sheet, say, cx),
            },
            Viewer::Pages(Pdf::Server) => self.drawn_pdf(sheet, w, cx),
            Viewer::Film | Viewer::Sound => self.drawn_play(sheet, cx),
            Viewer::Pages(_) | Viewer::Nothing => say(BROKEN.into(), false),
            Viewer::Text(_) | Viewer::Grid | Viewer::Word | Viewer::Workbook | Viewer::Deck => {
                let Some(held) = &self.paper.held else {
                    return say("Loading…".into(), false);
                };
                match &held.content {
                    Content::Text(text) => self.drawn_text(text.text.concat(), shown, w, cx),
                    Content::Grid(_) | Content::Workbook(_) => self.drawn_table(held, w, cx),
                    _ => self.drawn_lines(held, w, cx),
                }
            }
        }
    }

    fn drawn_picture(
        &self,
        sheet: &Sheet,
        say: impl Fn(SharedString, bool) -> AnyElement,
        cx: &App,
    ) -> AnyElement {
        if sheet.file().is_some_and(|file| file.size > MOST_SHOWN) {
            return say(TOO_LARGE.into(), true);
        }
        let picture = self
            .picture
            .and_then(|(_, view)| self.files.read(cx).picture(view));
        match picture {
            Some(Picture::Here(picture)) => {
                self.zoomed(picture, format!("Picture {}", self.name(cx)))
            }
            Some(Picture::Loading) => say("Loading…".into(), false),
            Some(Picture::Failed) => say(BROKEN.into(), true),
            None => say(
                "This picture can’t be shown without a connection.".into(),
                false,
            ),
        }
    }

    fn drawn_text(
        &self,
        text: String,
        shown: &Shown,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        if let Some(writing) = self.writing.as_ref().filter(|_| self.looking.is_none()) {
            return div()
                .flex_1()
                .min_h_0()
                .p_4()
                .child(writing.field.show_bare(colors, w, cx))
                .into_any_element();
        }
        let why = if text.len() > MOST_TYPED {
            TOO_LONG
        } else {
            ODD_LINES
        };
        let why = (shown.edit && self.looking.is_none())
            .then(|| kit::note(colors, self.id("why-not"), why));
        // Only the lines in view are drawn.
        let lines: Vec<SharedString> = text.lines().map(|it| it.to_owned().into()).collect();
        let own = self.id("lines");
        let finding = self.finding.as_ref();
        let row = |hit: &Hit| match hit {
            Hit::Row(at) => Some(*at),
            Hit::Letters(_) | Hit::At(_) => None,
        };
        let found: Vec<usize> =
            finding.map_or_else(Vec::new, |own| own.hits.iter().filter_map(row).collect());
        let here = finding.and_then(|own| row(own.hits.get(own.at?)?));
        let list = uniform_list(own.clone(), lines.len(), move |range, _, _| {
            let shown = range.filter_map(|at| Some((at, lines.get(at)?.clone())));
            let line = |(at, line): (usize, SharedString)| {
                let id = SharedString::from(format!("{own}.{at}"));
                div()
                    .whitespace_nowrap()
                    // They are in the order of the lines.
                    .when(found.binary_search(&at).is_ok(), |x| {
                        x.bg(kit::color(colors.surface_2))
                    })
                    .when(here == Some(at), |x| x.bg(rgba(colors.field_selection.0)))
                    .child(kit::paragraph(id, line))
            };
            shown.map(line).collect::<Vec<_>>()
        })
        .track_scroll(self.paper.rows());
        div()
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_2()
            .children(why)
            .child(list.flex_1().w_full())
            .into_any_element()
    }
}

impl Shows for FileView {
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
        let shown = self.sheet(cx).and_then(Sheet::shown);
        let is_here = self.looking.is_none() && self.both.is_none();
        is_here && shown.is_some_and(|shown| shown.edit)
    }

    fn may_restructure(&self, cx: &App) -> bool {
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let held = self.paper.held.as_ref().map(|held| held.version.as_str());
        let newest = self.sheet(cx).is_some_and(|sheet| {
            let now = sheet.file().map(|file| file.revision.to_string());
            sheet.saving() == State::Saved && now.as_deref() == held
        });
        online && newest && self.may_change(cx)
    }

    fn send(&mut self, edits: Edits, cx: &mut Context<Self>) -> Result<(), String> {
        // The places in it are those of the version on screen, which others can have replaced.
        let held = self.paper.held.as_ref();
        let Some(seen) = held.and_then(|held| held.version.parse().ok()) else {
            return self.edit(edits, cx);
        };
        let id = self.id.clone();
        let result = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.edit_seen(&id, seen, edits, now))
        });
        result.unwrap_or_else(|| Err(SIGNED_OUT.into()))
    }

    fn complain(&mut self, why: String) {
        self.said = Some((why.into(), true));
    }

    fn caught_up(&mut self, cx: &mut Context<Self>) {
        self.follow(cx);
    }

    fn album(&self) -> Option<&Entity<Album>> {
        self.album.as_ref().map(|(album, _)| album)
    }

    fn rest(&self) -> FocusHandle {
        self.focus.clone()
    }
}

impl Manages for FileView {
    fn colors_of(&self, cx: &App) -> &'static aulora_tokens::Palette {
        self.host.colors(cx)
    }

    fn control(&self, name: &str) -> SharedString {
        self.id(name)
    }

    fn model(&self) -> &Entity<Files> {
        &self.files
    }

    fn managing(&self) -> &Managing {
        &self.managing
    }

    fn managing_mut(&mut self) -> &mut Managing {
        &mut self.managing
    }

    fn one<'a>(&'a self, id: &Id, cx: &'a App) -> Option<&'a File> {
        let file = self.sheet(cx)?.file()?;
        (file.id == *id).then_some(file)
    }

    fn tell(&mut self, words: Option<(SharedString, bool)>) {
        self.said = words;
    }

    fn focus_next(&mut self, to: FocusHandle) {
        self.next = Some(to);
    }

    fn home(&self) -> FocusHandle {
        self.focus.clone()
    }
}

impl FileView {
    /// The text that is shown, and whether somebody can write in it.
    fn text(&self) -> Option<(String, bool)> {
        if let Some(writing) = self.writing.as_ref().filter(|_| self.looking.is_none()) {
            return Some((with_plain_breaks(&writing.known), true));
        }
        match &self.paper.held.as_ref()?.content {
            Content::Text(text) => Some((text.text.concat(), false)),
            _ => None,
        }
    }
}

impl Finds for FileView {
    fn finding(&self) -> Option<&Finding> {
        self.finding.as_ref()
    }

    fn finding_mut(&mut self) -> &mut Option<Finding> {
        &mut self.finding
    }

    fn places(&self, phrase: &Phrase) -> Vec<Hit> {
        match self.text() {
            Some((text, true)) => phrase
                .in_text(&text)
                .into_iter()
                .map(Hit::Letters)
                .collect(),
            Some((text, false)) => phrase
                .in_rows(text.lines())
                .into_iter()
                .map(Hit::Row)
                .collect(),
            None => self.places_on_paper(phrase),
        }
    }

    fn reveal(&mut self, hit: &Hit, w: &mut Window, cx: &mut Context<Self>) {
        match hit {
            Hit::Letters(part) => {
                if let Some(writing) = &self.writing {
                    writing.field.select(part.clone(), w, cx);
                }
            }
            Hit::Row(at) => self
                .paper
                .rows()
                .scroll_to_item(*at, ScrollStrategy::Center),
            Hit::At(place) => self.go_to(*place, cx),
        }
    }

    fn after_find(&self, cx: &Context<Self>) -> FocusHandle {
        Focusable::focus_handle(self, cx)
    }
}

impl Works for FileView {
    fn revision(&self, cx: &App) -> u64 {
        // A new version that waits for an answer is nowhere else either.
        let waits = self.asking.is_some() || self.frame.as_ref().is_some_and(Frame::is_changed);
        self.paper.revision(cx)
            + u64::from(waits)
            + self.marks_revision(cx)
            + self.waiting(cx)
            + self.both_revision()
    }

    fn find(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        // What it would look through is behind the comparison.
        self.both.is_none() && (self.find_in_pdf(w, cx) || self.begin_find(w, cx))
    }
}

impl Focusable for FileView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let writing = self.writing.as_ref();
        let own = writing.map(|it| it.field.focus_handle(cx));
        own.or_else(|| self.pdf_focus(cx))
            .unwrap_or_else(|| self.focus.clone())
    }
}

impl Render for FileView {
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
            .flex_col()
            .size_full()
            .bg(kit::color(colors.chat))
            .on_key_down(cx.listener(Self::key));
        let files = self.files.read(cx);
        let (Some(account), Some(sheet)) = (files.account(cx), self.sheet(cx)) else {
            return page;
        };
        let said = self.said.clone().map(|(words, problem)| {
            let status = kit::status(colors, self.id("said"), words, problem);
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_6()
                .py_2()
                .child(status.flex_1())
                .children(self.drawn_undo(cx))
        });
        if let Fresh::Gone(why) = sheet.fresh() {
            let status = kit::status(colors, self.id("gone"), why.clone(), true);
            return page.children(said).child(div().p_6().child(status));
        }
        let unkept = files.drive(cx).is_some_and(Drive::is_unkept);
        let stop = match sheet.stop() {
            Some(stop) => self.stopped(stop, sheet, cx),
            // In a text that somebody writes, all of it is on screen.
            None => sheet
                .unsaved()
                .filter(|_| unkept && self.writing.is_none())
                .map(|edits| {
                    held_back(self, &edits, cx, |this| {
                        this.said = Some(("Copied.".into(), false));
                    })
                }),
        };
        page.child(self.head(sheet, account, cx))
            .children(said)
            .children(self.asking.as_ref().and_then(|asking| {
                asking.draw(colors, |name| self.id(name), &self.asks, cx, Self::answer)
            }))
            .children(self.drawn_question(cx))
            .children(self.drawn_form(account, w, cx))
            .children(sheet.is_unknown().then(|| {
                unknown(self, cx, |this, cx| {
                    let id = this.id.clone();
                    this.call(cx, |drive, now| drive.start_without_draft(&id, now));
                })
            }))
            .children(stop)
            .children(self.undo_question(cx))
            .children(self.drawn_find(w, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.body(sheet, w, cx)),
                    )
                    .children(self.side(sheet, account, cx)),
            )
    }
}
