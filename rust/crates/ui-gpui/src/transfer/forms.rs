//! Move unfinished fields along with the tab, without saving their contents
//! in the window layout or reusing a text field bound to the source window.
use super::*;

#[derive(Clone, PartialEq, Hash)]
pub(crate) enum Form {
    Board {
        adding: Option<aulora_board::Column>,
        fields: [SharedString; 2],
    },
    Notes([SharedString; 2]),
    Schedule {
        day: aulora_schedule::Date,
        open: Option<aulora_schedule::EntryId>,
        past: bool,
        adding: bool,
        length: usize,
        meeting: bool,
        defaults: (SharedString, usize, bool),
        fields: [SharedString; 4],
    },
    /// Message edits, also in conversations the tab has left.
    Messages(Vec<(drafts::DraftKey, chat::Unfinished)>),
    /// Unsent input of a registered feature's screen.
    Screen(SharedString),
}

impl Form {
    /// Whether there is anything to lose. A filter or an open day isn't work.
    pub(crate) fn unfinished(&self) -> bool {
        let filled = |text: &SharedString| !text.trim().is_empty();
        match self {
            Self::Board { fields, .. } => filled(&fields[1]),
            Self::Notes(fields) => fields.iter().any(filled),
            Self::Schedule {
                length,
                meeting,
                defaults,
                fields: [_, title, place, start],
                ..
            } => {
                filled(title)
                    || filled(place)
                    || (start, length, meeting) != (&defaults.0, &defaults.1, &defaults.2)
            }
            Self::Messages(edits) => edits.iter().any(|(_, edit)| edit.changed()),
            Self::Screen(draft) => filled(draft),
        }
    }

    /// What someone wrote in it, to copy.
    fn in_words(&self) -> SharedString {
        let join = |texts: &[SharedString]| {
            let texts = texts.iter().map(|text| text.trim());
            let texts: Vec<_> = texts.filter(|text| !text.is_empty()).collect();
            SharedString::from(texts.join("\n"))
        };
        match self {
            Self::Board { fields, .. } => join(&fields[1..]),
            Self::Notes(fields) => join(fields),
            Self::Schedule {
                day,
                length,
                meeting,
                fields: [_, title, place, start],
                ..
            } => {
                let kind = if *meeting { "Meeting" } else { "Event" };
                let length = schedule::LENGTHS[*length].0;
                let when = [&format!("{kind} on {day}"), start.trim(), length];
                let when = when.into_iter().filter(|part| !part.is_empty());
                let when = when.collect::<Vec<_>>().join(", ");
                join(&[title.clone(), when.into(), place.clone()])
            }
            Self::Messages(edits) => {
                let edits = edits.iter().map(|(_, edit)| edit.body().into());
                join(&edits.collect::<Vec<SharedString>>())
            }
            Self::Screen(draft) => draft.clone(),
        }
    }
}

impl Shell {
    /// The unsaved work of a tab, to copy.
    pub(super) fn work_in_words(&self, tab: Tab, cx: &App) -> Option<SharedString> {
        match self.views.screens.get(&tab) {
            Some(screen) => screen.draft_in_words(cx),
            None => Some(self.form(tab, cx)?.in_words()),
        }
    }

    pub(crate) fn composing_in(&self, tab: Tab, cx: &App) -> bool {
        self.views
            .editors
            .get(&tab)
            .map(|e| &e.field)
            .into_iter()
            .chain(self.edit_fields(tab))
            .chain(
                self.views
                    .boards
                    .get(&tab)
                    .into_iter()
                    .flat_map(board::View::fields),
            )
            .chain(
                self.views
                    .notes
                    .get(&tab)
                    .into_iter()
                    .flat_map(notes::View::fields),
            )
            .chain(
                self.views
                    .schedules
                    .get(&tab)
                    .into_iter()
                    .flat_map(schedule::View::fields),
            )
            .any(|f| f.read(cx).marked_range.is_some())
    }

    pub(crate) fn form(&self, tab: Tab, cx: &App) -> Option<Form> {
        if let Some(screen) = self.views.screens.get(&tab) {
            return screen.draft(cx).map(Form::Screen);
        }
        let text = |f: &Entity<input::TextInput>| f.read(cx).content.clone();
        Some(match self.views.routes[&tab] {
            BOARD => {
                let v = &self.views.boards[&tab];
                Form::Board {
                    adding: v.adding,
                    fields: v.fields().map(text),
                }
            }
            NOTES => {
                // Existing rows have already committed their edits to the shared note.
                let [a, b, _] = self.views.notes[&tab].fields();
                Form::Notes([text(a), text(b)])
            }
            CALENDAR | MEETINGS => {
                let v = &self.views.schedules[&tab];
                Form::Schedule {
                    day: v.day,
                    open: v.open,
                    past: v.past,
                    adding: v.adding,
                    length: v.length,
                    meeting: v.meeting,
                    defaults: v.defaults.clone(),
                    fields: v.fields().map(text),
                }
            }
            _ => {
                let edits = self.unfinished_edits(tab, cx);
                if edits.is_empty() {
                    return None;
                }
                Form::Messages(edits)
            }
        })
    }

    pub(crate) fn apply_form(&mut self, tab: Tab, form: &Form, cx: &mut Context<Self>) {
        let mut fill = |field: &Entity<input::TextInput>, value: &SharedString| {
            field.update(cx, |f, cx| f.restore(value.clone(), cx));
        };
        match form {
            Form::Board { adding, fields } => {
                let v = self.views.boards.get_mut(&tab).unwrap();
                v.adding = *adding;
                for (field, text) in v.fields().into_iter().zip(fields) {
                    fill(field, text);
                }
                if let Some(column) = adding {
                    v.fields()[1].update(cx, |f, _| {
                        f.placeholder = format!("New card in {}", column.title()).into()
                    });
                }
            }
            Form::Notes(fields) => {
                for (field, text) in self.views.notes[&tab].fields().into_iter().zip(fields) {
                    fill(field, text);
                }
            }
            Form::Schedule {
                day,
                open,
                past,
                adding,
                length,
                meeting,
                defaults,
                fields,
            } => {
                let v = self.views.schedules.get_mut(&tab).unwrap();
                v.day = *day;
                v.open = *open;
                v.past = *past;
                v.adding = *adding;
                v.length = *length;
                v.meeting = *meeting;
                v.defaults = defaults.clone();
                for (field, text) in v.fields().into_iter().zip(fields) {
                    fill(field, text);
                }
            }
            Form::Screen(draft) => {
                if let Some(screen) = self.views.screens.get(&tab).cloned() {
                    let route = self.views.routes[&tab];
                    let _lent = self.lend(route, "Screen::restore_draft", cx);
                    screen.restore_draft(draft, cx);
                }
            }
            Form::Messages(edits) => {
                for (key, unfinished) in edits {
                    let edit = chat::Edit::new(tab, unfinished.clone(), cx);
                    self.views.edits.insert((tab, *key), edit);
                }
            }
        }
    }
}
