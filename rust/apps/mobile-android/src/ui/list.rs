//! Rows in a RecyclerView, some of them headings.

use std::{cell::RefCell, rc::Rc};

use aulora_screens::view::{self, Action, Row, Spot, Typed};
use aulora_tokens::Size;
use aulora_ui_android::{Base, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use super::{FIRST_BUTTON, add_buttons, say_status, status_line, written};
use crate::{android::*, app::App};

/// Every row that can be tapped.
const ROW: jint = 99;

/// One line of text that filters a list.
const SEARCH_INPUT: jint = 0x1 | 0xb0;
/// Results come while someone types, so the keyboard's action key only closes the keyboard.
/// The list stays visible in landscape: no full-screen editor.
const IME_OPTIONS: jint = 0x1000_0000 | 0x0200_0000 | 6;

pub struct Rows {
    app: Rc<App>,
    number: jint,
    base: Base,
    list: List,
    status: Global<TextView<'static>>,
    /// Only above a list that is searched.
    field: Option<Global<EditText<'static>>>,
    buttons: Vec<Action>,
    spot: Option<Spot>,
    /// What the list shows now. It asks for one row at a time.
    rows: RefCell<Vec<Row>>,
}

impl Rows {
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        number: jint,
    ) -> Result<Self> {
        let shape = &view.shape;
        let heading = Heading {
            title: &shape.title,
            note: None,
            goes_back: shape.goes_back,
        };
        let frame = Frame::new(env, host, number, &heading, host.style.palette.bg)?;
        add_buttons(env, host, &frame.header, &frame.click, &shape.buttons)?;
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let search = shape.fields.iter().find(|kind| kind.is_search());
        let field = if let Some(search) = search {
            let bar = LinearLayout::new(env, context)?;
            style.pad(env, bar.as_ref(), 2, 1)?;
            let (label, words) = (search.label(), app.searched());
            let field = style.field(env, context, label, &words, SEARCH_INPUT, IME_OPTIONS)?;
            add(env, &bar, &field, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            add(env, &frame.root, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            Some(env.new_global_ref(&field)?)
        } else {
            None
        };
        let status = status_line(env, host)?;
        host.style.pad(env, status.as_ref(), 4, 2)?;
        add(env, &frame.root, &status, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let list = List::new(env, host, number, &frame.root, &shape.title, false)?;
        Ok(Self {
            app,
            number,
            list,
            status: env.new_global_ref(&status)?,
            field,
            buttons: shape.buttons.iter().map(|b| b.action.clone()).collect(),
            spot: shape.spot,
            rows: RefCell::new(view.rows.clone()),
            base: Base::new(env, frame)?,
        })
    }
}

impl Rows {
    fn place(&self, id: jlong) -> Option<usize> {
        self.rows.borrow().iter().position(|row| row.id == id)
    }
}

fn numbered(rows: &[Row]) -> Vec<(jlong, Row)> {
    rows.iter().map(|row| (row.id, row.clone())).collect()
}

impl Screen for Rows {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some(field) = &self.field {
            let listener = SearchListener::new(env, host.id, self.number)?;
            let text: &TextView = field.as_ref();
            text.add_text_changed_listener(env, &listener)?;
            let view: &View = field.as_ref();
            view.request_focus(env)?;
            // Not when someone comes back from a result.
            host.open_keyboard_at_start(env, self.app.searched().is_empty())?;
        }
        self.list.fill(env)?;
        self.refresh(env, host)?;
        match self.spot.and_then(|spot| self.app.spot(spot)) {
            Some(top) => {
                let place = self.place(top.0);
                self.list.hold_inside(env, &host.style, top, place)
            }
            None => Ok(()),
        }
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some(spot) = self.spot {
            // Also before a rotation, which builds the same list anew.
            let top = self.list.place(env)?;
            let top = top.map(|top| (self.row_id(top.row), top.above));
            self.app.leave_spot(spot, top);
        }
        self.base.close(env, host)?;
        self.list.close(env)
    }

    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, _: &Host, id: jint, view: &View) -> Result<()> {
        let action = if id == ROW {
            let position = self.list.position(env, view)?;
            let rows = self.rows.borrow();
            let row = position.and_then(|position| rows.get(position));
            row.and_then(|row| row.tap.as_ref())
                .map(|(action, _)| action.clone())
        } else {
            let index = usize::try_from(id - FIRST_BUTTON).ok();
            index.and_then(|index| self.buttons.get(index)).cloned()
        };
        match action {
            Some(action) => self.app.act(env, &action, &Typed::default()),
            None => Ok(()),
        }
    }

    fn text_changed(&self, env: &mut Env, _: &Host, text: String) -> Result<()> {
        self.app.search(env, &text)
    }

    fn rows(&self) -> usize {
        self.rows.borrow().len()
    }

    fn row_id(&self, position: usize) -> jlong {
        self.rows.borrow().get(position).map_or(-1, |row| row.id)
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        host: &Host,
        _: &ViewGroup,
    ) -> Result<View<'local>> {
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let row = LinearLayout::new(env, context)?;
        row.set_orientation(env, VERTICAL)?;
        row.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        let view: &View = row.as_ref();
        full_width(env, view)?;
        style.pad(env, view, 4, 2)?;
        view.set_minimum_height(env, style.px(TARGET))?;
        view.set_id(env, ROW)?;
        let palette = style.palette;
        let title = style.text(env, context, Size::Copy, palette.text, &style.strong)?;
        let detail = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
        for text in [&title, &detail] {
            hide(env, text)?;
            add(env, &row, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        }
        Ok(row.into())
    }

    /// Sets everything each time, because a recycled row may have been of another kind.
    fn fill_row(&self, env: &mut Env, host: &Host, row: &View, at: usize) -> Result<()> {
        let Some(content) = self.rows.borrow().get(at).cloned() else {
            return Ok(());
        };
        let palette = host.style.palette;
        let texts = env.new_cast_local_ref::<ViewGroup>(row)?;
        // A dot for new messages, and a number if someone meant this person.
        let waits = content.badge.as_ref();
        let waits = waits.map(|badge| badge.count.as_deref().unwrap_or("•"));
        let title = match waits {
            Some(waits) => format!("{}  {waits}", content.title),
            None => content.title.clone(),
        };
        put(env, &texts, 0, &title)?;
        // Values of `DateUtils.FORMAT_*`: the time, the date, and short names.
        const WHEN: jint = 0x1 | 0x10 | 0x8_0000;
        let when = match content.at {
            Some(at) => Some(written(env, host, at, WHEN)?),
            None => None,
        };
        let detail = match &when {
            Some(when) => format!("{when} · {}", content.detail),
            None => content.detail.clone(),
        };
        put(env, &texts, 1, &detail)?;
        let under = texts.get_child_at(env, 1)?;
        show_if(env, &under, !detail.is_empty())?;
        let title = texts.get_child_at(env, 0)?;
        show_if(env, &title, !content.title.is_empty())?;
        let title = env.cast_local::<TextView>(title)?;
        let color = if content.is_heading {
            palette.text_muted
        } else {
            palette.text
        };
        title.set_text_color(env, argb(color))?;
        let spoken = content.spoken();
        name(
            env,
            row,
            &when.map_or(spoken.clone(), |when| format!("{spoken}, {when}")),
        )?;
        row.set_accessibility_heading(env, content.is_heading)?;
        match content.tap {
            Some((_, does)) => {
                let click = ButtonListener::new(env, host.id, self.number)?;
                row.set_on_click_listener(env, &click)?;
                describe(env, row, does, None)?;
                let touch = host.style.row_feedback(env)?;
                row.set_foreground(env, &touch)
            }
            None => {
                row.set_on_click_listener(env, OnClickListener::null())?;
                row.set_clickable(env, false)?;
                row.set_accessibility_delegate(env, AccessibilityDelegate::null())?;
                row.set_foreground(env, Drawable::null())
            }
        }
    }

    fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        self.list.scroll_state(env, state)
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        let rows = self.rows();
        self.list
            .laid_out(env, &host.style, rows, |id| self.place(id))
    }

    fn refresh(&self, env: &mut Env, _: &Host) -> Result<()> {
        let Some(view) = self.app.view() else {
            return Ok(());
        };
        say_status(env, &self.status, view.status.as_deref())?;
        // Not while it is borrowed, because the list asks for its rows again.
        let new = numbered(&view.rows);
        let old = numbered(&self.rows.replace(view.rows));
        self.list.update(env, &old, &new)
    }
}
