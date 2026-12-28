//! Rows in a RecyclerView, some of them headings.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use aulora_screens::{
    aim::{Aim, Place},
    view::{self, Action, Row, Spot, Typed},
};
use aulora_ui_android::{Base, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jfloat, jint, jlong},
};

use super::{
    FIRST_BUTTON,
    parts::Buttons,
    row::{self, Faces, Ids},
    say_status, status_line,
};
use crate::{android::*, app::App};

/// Every row that can be tapped.
const ROW: jint = 99;
/// The button at the end of a row.
const MORE: jint = 98;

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
    /// What was searched for when the field last followed that.
    searched: RefCell<String>,
    buttons: Buttons,
    spot: Option<Spot>,
    /// What the list shows now. It asks for one row at a time.
    rows: RefCell<Vec<Row>>,
    faces: Faces,
    /// Lines above the list come and go, and rows too. A tap counts for the row that was there
    /// when somebody aimed.
    aim: RefCell<Aim>,
    /// The rows have moved, and nobody has looked where they are.
    has_moved: Cell<bool>,
    /// With the screen, for whoever came here to type.
    opens_keyboard: bool,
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
        let buttons = Buttons::in_header(env, host, number, (&frame, &heading), FIRST_BUTTON)?;
        buttons.show(env, host, &shape.buttons)?;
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
        list.watch_touches(env, host, number)?;
        let searched = RefCell::new(app.searched());
        Ok(Self {
            app,
            number,
            list,
            status: env.new_global_ref(&status)?,
            field,
            searched,
            buttons,
            spot: shape.spot,
            rows: RefCell::new(view.rows.clone()),
            faces: Faces::default(),
            aim: RefCell::default(),
            has_moved: Cell::new(false),
            opens_keyboard: search.is_some_and(|kind| kind.opens_keyboard()),
            base: Base::new(env, frame)?,
        })
    }
}

impl Rows {
    fn place(&self, id: jlong) -> Option<usize> {
        self.rows.borrow().iter().position(|row| row.id == id)
    }

    /// Someone can take an earlier search, and then the words come without the keyboard. While
    /// they type, the field has the right ones already, and a word that is being composed stays.
    /// Without any new words the field is left alone, whatever is in it.
    fn follow_search(&self, env: &mut Env) -> Result<()> {
        let Some(field) = &self.field else {
            return Ok(());
        };
        let words = self.app.searched();
        let is_old = self.searched.replace(words.clone()) == words;
        if is_old || text_of(env, field.as_ref())? == words {
            return Ok(());
        }
        set_text(env, field.as_ref(), &words)?;
        field.set_selection(env, units(&words))
    }

    /// Where the rows are on the screen now.
    fn places(&self, env: &mut Env) -> Result<Vec<Place>> {
        let stands = self.list.stands(env)?;
        let places = stands.into_iter().map(|(at, top, bottom)| Place {
            id: self.row_id(at),
            top: top.into(),
            bottom: bottom.into(),
        });
        Ok(places.collect())
    }

    /// The row that somebody meant who touched this view, which can be another one if the rows
    /// have just moved.
    fn meant(&self, env: &mut Env, view: &View) -> Result<Option<Row>> {
        let hit = self.row(env, view)?;
        let meant = self.aim.borrow().meant();
        Ok(meant.row(hit.as_ref(), &self.rows.borrow()))
    }

    /// The row that a view is in. Asked at once, because the list reuses its rows for others.
    fn row(&self, env: &mut Env, view: &View) -> Result<Option<Row>> {
        let position = self.list.position(env, view)?;
        let rows = self.rows.borrow();
        Ok(position.and_then(|position| rows.get(position).cloned()))
    }
}

fn numbered(rows: &[Row]) -> Vec<(jlong, Row)> {
    rows.iter().map(|row| (row.id, row.clone())).collect()
}

impl Screen for Rows {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn base(&self) -> Option<&Base> {
        Some(&self.base)
    }

    fn line_pressed(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.open_call(env)
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some(field) = &self.field {
            let listener = SearchListener::new(env, host.id, self.number)?;
            let text: &TextView = field.as_ref();
            text.add_text_changed_listener(env, &listener)?;
            if self.opens_keyboard {
                let view: &View = field.as_ref();
                view.request_focus(env)?;
                // Not when someone comes back from a result.
                host.open_keyboard_at_start(env, self.app.searched().is_empty())?;
            }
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
        let action = match id {
            ROW => {
                let row = self.meant(env, view)?;
                row.and_then(|row| row.tap).map(|(action, _)| action)
            }
            MORE => self.meant(env, view)?.and_then(|row| row.more),
            _ => self.buttons.action(id),
        };
        self.aim.borrow_mut().take();
        match action {
            Some(action) => self.app.act(env, &action, &Typed::default()),
            None => Ok(()),
        }
    }

    fn hold(&self, env: &mut Env, _: &Host, view: &View) -> Result<bool> {
        match self.meant(env, view)?.and_then(|row| row.more) {
            Some(action) => {
                self.aim.borrow_mut().take();
                self.app.act(env, &action, &Typed::default())?;
                Ok(true)
            }
            // The finger goes later, and that is a tap.
            None => Ok(false),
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
        let ids = Ids {
            row: ROW,
            more: MORE,
        };
        row::build(env, host, self.number, ids)
    }

    /// Sets everything each time, because a recycled row may have been of another kind.
    fn fill_row(&self, env: &mut Env, host: &Host, row: &View, at: usize) -> Result<()> {
        let Some(content) = self.rows.borrow().get(at).cloned() else {
            return Ok(());
        };
        let content = (row, content.id, &content);
        row::fill(env, host, &self.app, self.number, content, &self.faces)
    }

    fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        // A value of `RecyclerView`.
        const SCROLL_STATE_IDLE: jint = 0;
        if state == SCROLL_STATE_IDLE {
            let places = self.places(env)?;
            self.aim.borrow_mut().settled(places);
        } else {
            self.aim.borrow_mut().scrolls();
        }
        self.list.scroll_state(env, state)
    }

    /// Every touch on the list, before its rows get it. They get all of it.
    fn touched(
        &self,
        env: &mut Env,
        _: &Host,
        action: jint,
        (_, y): (jfloat, jfloat),
    ) -> Result<bool> {
        // A value of `MotionEvent`.
        const ACTION_DOWN: jint = 0;
        if action == ACTION_DOWN {
            let height = f64::from(self.list.top(env)?) + f64::from(y);
            self.aim.borrow_mut().touched(height, Instant::now());
        }
        Ok(false)
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        let rows = self.rows();
        self.list
            .laid_out(env, &host.style, rows, |id| self.place(id))?;
        let places = self.places(env)?;
        self.aim.borrow_mut().laid_out(places, Instant::now());
        self.list.soon(env)
    }

    fn scrolled(&self, env: &mut Env) -> Result<()> {
        self.has_moved.set(true);
        self.list.scrolled(env, false)?;
        self.list.soon(env)
    }

    /// Rows ask for pictures while they are laid out, and nothing may change then.
    fn later(&self, env: &mut Env) -> Result<()> {
        self.list.ready();
        if self.has_moved.take() {
            let places = self.places(env)?;
            self.aim.borrow_mut().went(places);
        }
        self.app.load_pictures(env)
    }

    fn refresh(&self, env: &mut Env, host: &Host) -> Result<()> {
        let Some(view) = self.app.view() else {
            return Ok(());
        };
        say_status(env, &self.status, view.status.as_deref())?;
        self.buttons.show(env, host, &view.shape.buttons)?;
        self.faces.arrive(env, &self.app)?;
        // Not while it is borrowed, because the list asks for its rows again.
        let new = numbered(&view.rows);
        let old = numbered(&self.rows.replace(view.rows));
        self.list.update(env, &old, &new)?;
        // Last, because it reports the new text, which draws once more.
        self.follow_search(env)
    }
}
