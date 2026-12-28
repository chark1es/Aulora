//! A board: the names of its columns, and below them the cards of the one in view. A swipe or
//! a tap on a name goes to another one. Everything that can be done with a card is in its menu,
//! behind a long press and a button.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use aulora_api::{Id, board::MAX_COLUMNS};
use aulora_screens::{
    aim::Meant,
    board::{Wall as Shown, Walled},
    view::{self, Action, Typed},
};
use aulora_tokens::{Color, Size};
use aulora_ui_android::{Base, Goes, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jfloat, jint, jlong},
};

use super::{FIRST_BUTTON, parts::Buttons, say_status, status_line, touches::Touches};
use crate::{android::*, app::App};

/// Every card, the button at its end, and the one that makes a card.
const CARD: jint = 99;
const MORE: jint = 98;
const ADD: jint = 97;
const FIRST_NAME: jint = 200;

/// Values of `MotionEvent.ACTION_*`.
const DOWN: jint = 0;
const MOVE: jint = 2;
/// How far a finger goes across before that means another column.
const SWIPE: f32 = 48.;

/// What a card differs by.
type Key = (jlong, (u64, u64, i64));

pub struct Wall {
    app: Rc<App>,
    number: jint,
    base: Base,
    account: u64,
    board: Id,
    list: List,
    touches: Touches,
    status: Global<TextView<'static>>,
    /// What the filter leaves out.
    sifted: Global<TextView<'static>>,
    strip: Global<HorizontalScrollView<'static>>,
    names: Vec<Global<Button<'static>>>,
    add: Global<Button<'static>>,
    buttons: Buttons,
    shown: RefCell<Option<Shown>>,
    /// The column that the list shows, and its cards.
    column: RefCell<String>,
    keys: RefCell<Vec<Key>>,
    /// Where the finger came down. Nothing once this touch has done something.
    touch: Cell<Option<(jfloat, jfloat)>>,
}

/// Whether a finger that went so far wants the next column, or the one before. Nothing while
/// it goes up or down, or not far enough.
fn swiped((x, y): (f32, f32), far: f32, right_to_left: bool) -> Option<bool> {
    (x.abs() > far && x.abs() > 2. * y.abs()).then_some((x < 0.) != right_to_left)
}

impl Wall {
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        (account, board): (u64, &Id),
        number: jint,
    ) -> Result<Self> {
        let shape = &view.shape;
        let heading = Heading {
            title: &shape.title,
            note: None,
            goes_back: shape.goes_back,
        };
        let frame = Frame::new(env, host, number, &heading, host.style.palette.bg)?;
        let buttons = Buttons::new(env, host, number, &frame.header, (FIRST_BUTTON, false))?;
        buttons.show(env, host, &shape.buttons)?;
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let status = status_line(env, host)?;
        style.pad(env, status.as_ref(), 4, 2)?;
        add(env, &frame.root, &status, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let strip = HorizontalScrollView::new(env, context)?;
        let line = LinearLayout::new(env, context)?;
        // Android would line up their letters. The dot of the one in view comes from another
        // font, so all others would stand a pixel lower, and be cut off there.
        line.set_baseline_aligned(env, false)?;
        let mut names = Vec::new();
        for id in (FIRST_NAME..).take(MAX_COLUMNS) {
            let button = style.button(env, context, id, "", None, &frame.click)?;
            show_if(env, button.as_ref(), false)?;
            add(env, &line, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
            names.push(env.new_global_ref(&button)?);
        }
        let layout = LayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT)?;
        let group: &ViewGroup = strip.as_ref();
        let child: &View = line.as_ref();
        group.add_view(env, child, &layout)?;
        add(env, &frame.root, &strip, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let color = style.palette.text_muted;
        let sifted = style.text(env, context, Size::Ui, color, &style.body)?;
        style.pad(env, sifted.as_ref(), 4, 1)?;
        show_if(env, sifted.as_ref(), false)?;
        add(env, &frame.root, &sifted, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let list = List::new(env, host, number, &frame.root, &shape.title, false)?;
        let touches = Touches::on(env, host, number, &list)?;
        let button = style.button(env, context, ADD, "Add a card", None, &frame.click)?;
        show_if(env, button.as_ref(), false)?;
        add(env, &frame.root, &button, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            app,
            number,
            account,
            board: board.clone(),
            list,
            touches,
            status: env.new_global_ref(&status)?,
            sifted: env.new_global_ref(&sifted)?,
            strip: env.new_global_ref(&strip)?,
            names,
            add: env.new_global_ref(&button)?,
            buttons,
            shown: RefCell::new(None),
            column: RefCell::default(),
            keys: RefCell::default(),
            touch: Cell::new(None),
            base: Base::new(env, frame)?,
        })
    }

    fn card(&self, at: usize) -> Option<Walled> {
        let column = self.column.borrow();
        self.app.walled(self.account, &self.board, &column, at)
    }

    /// The card that somebody meant who touched this view: the one that it is, or is in, or
    /// another one if they have just moved. Nothing if that one is gone.
    fn card_of(&self, env: &mut Env, view: &View) -> Result<Option<Walled>> {
        let at = match self.touches.meant() {
            Meant::Now => self.list.position(env, view)?,
            Meant::Row(id) => self.place(id),
        };
        Ok(at.and_then(|at| self.card(at)))
    }

    fn place(&self, id: jlong) -> Option<usize> {
        self.keys.borrow().iter().position(|key| key.0 == id)
    }

    fn act(&self, env: &mut Env, action: Option<Action>) -> Result<()> {
        match action {
            Some(action) => self.app.act(env, &action, &Typed::default()),
            None => Ok(()),
        }
    }

    fn go_to(&self, env: &mut Env, at: usize) -> Result<()> {
        let head = {
            let shown = self.shown.borrow();
            shown.as_ref().and_then(|wall| wall.heads.get(at)).cloned()
        };
        let Some(head) = head else {
            return Ok(());
        };
        self.app
            .show_column(env, (self.account, &self.board), &head.column)?;
        self.touches.begin_anew();
        say(env, self.list.view(), &head.spoken)
    }

    /// The names of the columns, and which one is in view.
    fn name_columns(&self, env: &mut Env, wall: Option<&Shown>) -> Result<()> {
        let heads = wall.map(|wall| wall.heads.as_slice()).unwrap_or_default();
        for (at, button) in self.names.iter().enumerate() {
            let head = heads.get(at);
            show_if(env, button.as_ref(), head.is_some())?;
            let Some(head) = head else { continue };
            let is_here = wall.is_some_and(|wall| wall.at == at);
            let text: &TextView = button.as_ref();
            // The one in view stands out by more than its color.
            let words = if is_here {
                format!("● {}  {}", head.name, head.count)
            } else {
                format!("{}  {}", head.name, head.count)
            };
            set_text(env, text, &words)?;
            let spoken = if is_here {
                format!("{}, in view", head.spoken)
            } else {
                head.spoken.clone()
            };
            name(env, button.as_ref(), &spoken)?;
        }
        Ok(())
    }

    /// Brings the name of the column in view into view.
    fn follow_name(&self, env: &mut Env) -> Result<()> {
        let at = self.shown.borrow().as_ref().map(|wall| wall.at);
        let Some(button) = at.and_then(|at| self.names.get(at)) else {
            return Ok(());
        };
        let view: &View = button.as_ref();
        let left = view.get_left(env)?;
        self.strip.smooth_scroll_to(env, left, 0)
    }
}

impl Screen for Wall {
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
        self.list.fill(env)?;
        self.refresh(env, host)
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.base.close(env, host)?;
        self.list.close(env)
    }

    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, _: &Host, id: jint, view: &View) -> Result<()> {
        let action = match id {
            CARD => self.card_of(env, view)?.and_then(|card| card.tap),
            MORE => self.card_of(env, view)?.and_then(|card| card.more),
            ADD => {
                let shown = self.shown.borrow();
                let own = shown.as_ref().and_then(|wall| wall.columns.get(wall.at));
                own.and_then(|own| own.add.clone())
            }
            _ if id >= FIRST_NAME => return self.go_to(env, (id - FIRST_NAME) as usize),
            _ => self.buttons.action(id),
        };
        self.touches.take();
        self.act(env, action)
    }

    fn hold(&self, env: &mut Env, _: &Host, view: &View) -> Result<bool> {
        let more = self.card_of(env, view)?.and_then(|card| card.more);
        let does = more.is_some();
        if does {
            self.touches.take();
        }
        self.act(env, more)?;
        Ok(does)
    }

    fn touched(
        &self,
        env: &mut Env,
        host: &Host,
        action: jint,
        (x, y): (jfloat, jfloat),
    ) -> Result<Goes> {
        let goes = self.touches.touched(env, &self.list, action, y)?;
        match (action, self.touch.get()) {
            (DOWN, _) => self.touch.set(Some((x, y))),
            (MOVE, Some((from_x, from_y))) => {
                let style = &host.style;
                let (far, went) = (style.px(SWIPE) as f32, (x - from_x, y - from_y));
                if let Some(on) = swiped(went, far, style.right_to_left) {
                    // Once for each touch, however far it goes on.
                    self.touch.set(None);
                    let at = self.shown.borrow().as_ref().map(|wall| wall.at);
                    let to = at.and_then(|at| if on { Some(at + 1) } else { at.checked_sub(1) });
                    if let Some(to) = to {
                        self.go_to(env, to)?;
                    }
                    return Ok(Goes::Nowhere);
                }
            }
            _ => {}
        }
        Ok(goes)
    }

    fn rows(&self) -> usize {
        self.keys.borrow().len()
    }

    fn row_id(&self, position: usize) -> jlong {
        self.keys.borrow().get(position).map_or(-1, |key| key.0)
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
        row.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        let view: &View = row.as_ref();
        full_width(env, view)?;
        style.pad(env, view, 2, 1)?;
        view.set_minimum_height(env, style.px(TARGET))?;
        view.set_id(env, CARD)?;
        let texts = LinearLayout::new(env, context)?;
        texts.set_orientation(env, VERTICAL)?;
        style.pad(env, texts.as_ref(), 2, 1)?;
        let palette = style.palette;
        let title = style.text(env, context, Size::Copy, palette.text, &style.strong)?;
        let detail = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
        for text in [&title, &detail] {
            hide(env, text)?;
            add(env, &texts, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        }
        add(env, &row, &texts, 0, WRAP_CONTENT, 1.)?;
        let click = ButtonListener::new(env, host.id, self.number)?;
        let more = style.button(env, context, MORE, "⋯", None, &click)?;
        add(env, &row, &more, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        view.set_on_click_listener(env, &click)?;
        let hold = CopyListener::new(env, host.id, self.number)?;
        view.set_on_long_click_listener(env, &hold)?;
        let touch = style.row_feedback(env)?;
        view.set_foreground(env, &touch)?;
        Ok(row.into())
    }

    fn fill_row(&self, env: &mut Env, host: &Host, row: &View, at: usize) -> Result<()> {
        let Some(card) = self.card(at) else {
            return Ok(());
        };
        let parts = env.new_cast_local_ref::<ViewGroup>(row)?;
        let texts = parts.get_child_at(env, 0)?;
        let texts = env.cast_local::<ViewGroup>(texts)?;
        put(env, &texts, 0, &card.tile.title)?;
        let detail = card.tile.detail();
        let under = texts.get_child_at(env, 1)?;
        show_if(env, &under, !detail.text.is_empty())?;
        let under = env.cast_local::<TextView>(under)?;
        let dots = detail.dots.iter().map(|(at, rgb)| Mark {
            from: *at as jint,
            to: *at as jint + 1,
            look: Look::Colored(Color(*rgb), None),
        });
        let dots: Vec<Mark<'_>> = dots.collect();
        set_rich_text(env, &host.style, &under, &detail.text, &dots)?;
        let more = parts.get_child_at(env, 1)?;
        show_if(env, &more, card.more.is_some())?;
        name(env, &more, &format!("Actions for {}", card.tile.title))?;
        name(env, row, &card.tile.spoken())?;
        let hold = card.more.as_ref().map(|_| "Show what you can do");
        describe(env, row, "Open", hold)
    }

    fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        let id = |at| self.row_id(at);
        self.touches.scroll_state(env, &self.list, state, id)?;
        self.list.scroll_state(env, state)
    }

    fn scrolled(&self, env: &mut Env) -> Result<()> {
        self.touches.scrolled();
        self.list.scrolled(env, false)?;
        self.list.soon(env)
    }

    fn later(&self, env: &mut Env) -> Result<()> {
        self.list.ready();
        self.touches.later(env, &self.list, |at| self.row_id(at))
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        let rows = self.rows();
        self.list
            .laid_out(env, &host.style, rows, |id| self.place(id))?;
        self.touches.laid_out(env, &self.list, |at| self.row_id(at))
    }

    fn refresh(&self, env: &mut Env, host: &Host) -> Result<()> {
        let Some(view) = self.app.view() else {
            return Ok(());
        };
        self.buttons.show(env, host, &view.shape.buttons)?;
        say_status(env, &self.status, view.status.as_deref())?;
        let new = self.app.wall(self.account, &self.board);
        let old = self.shown.replace(new.clone());
        let sifted = new.as_ref().and_then(|wall| wall.sifted.as_deref());
        say_status(env, &self.sifted, sifted)?;
        show_if(env, self.strip.as_ref(), new.is_some())?;
        let heads = |wall: &Option<Shown>| wall.as_ref().map(|w| (w.heads.clone(), w.at));
        if heads(&old) != heads(&new) {
            self.name_columns(env, new.as_ref())?;
            self.follow_name(env)?;
        }
        let own = new.as_ref().and_then(|wall| wall.columns.get(wall.at));
        show_if(
            env,
            self.add.as_ref(),
            own.is_some_and(|own| own.add.is_some()),
        )?;
        let (column, keys) = own.map_or_else(
            || (String::new(), Vec::new()),
            |own| (own.column.clone(), own.keys.clone()),
        );
        // Not while it is borrowed, because the list asks for its rows again.
        let is_other = self.column.replace(column.clone()) != column;
        let before = self.keys.replace(keys.clone());
        if is_other {
            self.list.changed(env)
        } else {
            self.list.update(env, &before, &keys)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_finger_that_goes_across_leads_to_another_column() {
        assert_eq!(swiped((-60., 10.), 48., false), Some(true));
        assert_eq!(swiped((60., -10.), 48., false), Some(false));
        // Scrolling, and a finger that isn't quite still.
        assert_eq!(swiped((-60., 40.), 48., false), None);
        assert_eq!(swiped((-20., 0.), 48., false), None);
        // Everything is mirrored in Arabic and Hebrew.
        assert_eq!(swiped((60., 0.), 48., true), Some(true));
    }
}
