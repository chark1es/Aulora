//! A board: the names of its columns, and below them the cards of the one in view. A swipe or
//! a tap on a name goes to another one. Everything that can be done with a card is in its menu,
//! behind a long press and a button.
//!
//! A long press also lifts a card. If the finger goes on, it carries a copy of the card, and a
//! gap in the column shows where that would land. At the left or right edge the next column
//! comes. If the finger only lets go, the menu opens. A screen reader has no finger there, so for
//! it the long press is the menu at once. `aulora_screens::board::drag` decides what a finger
//! means.
//!
//! While a card is lifted, the rows stay as they are for it, whatever others do.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use aulora_api::{Id, board::MAX_COLUMNS};
use aulora_screens::{
    aim::Meant,
    board::{
        Wall as Shown, Walled,
        drag::{self, Edge, Side},
    },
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
pub(super) const DOWN: jint = 0;
const UP: jint = 1;
pub(super) const MOVE: jint = 2;
const CANCEL: jint = 3;
/// One of several fingers. The place after that can be the one of another finger.
const ONE_UP: jint = 6;
/// How far a finger goes across before that means another column, or what lies beside a list.
pub(super) const SWIPE: f32 = 48.;

/// So far a finger has to go before it carries what it has lifted.
const STILL: f32 = 8.;
/// Near the top or the bottom the cards scroll, at most so far with each step.
const SCROLL: f32 = 12.;
const STEP: Duration = Duration::from_millis(16);
/// Android counts in whole milliseconds, so something can come this much too early.
const SOON: Duration = Duration::from_millis(2);

/// What a card differs by.
type Differs = (u64, u64, i64);
type Key = (jlong, Differs);

/// How the gap looks. No card does.
const GAP: Differs = (u64::MAX, 0, 0);

/// What a finger has lifted.
struct Hand {
    id: jlong,
    card: Id,
    row: Walled,
    height: jint,
    /// Where the finger was when it lifted the card, and where it is, from the corner of the list.
    from: (jfloat, jfloat),
    at: (jfloat, jfloat),
    /// How far below the top of the card it holds that.
    grip: jfloat,
    /// The copy, once the finger carries it. The row itself is a gap then.
    float: Option<Rc<Floating>>,
}

/// The sizes that a finger is measured with, in pixels.
#[derive(Clone, Copy)]
struct Sizes {
    edge: f32,
    still: f32,
    scroll: f32,
    right_to_left: bool,
}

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
    /// Where a finger is now. Nothing without one.
    finger: Cell<Option<(jfloat, jfloat)>>,
    hand: RefCell<Option<Hand>>,
    edge: RefCell<Edge>,
    sizes: Sizes,
    /// When to look again, also if the finger rests.
    next: Cell<Option<Instant>>,
}

/// How far the cards scroll now for a finger at this height, down or up.
fn scrolled(y: f32, height: f32, sizes: Sizes) -> jint {
    let into = |far: f32| (far / sizes.edge).clamp(0., 1.);
    let down = into(y - (height - sizes.edge)) - into(sizes.edge - y);
    (down * sizes.scroll).round() as jint
}

/// Whether a finger that went so far wants what comes next, or what was before. Nothing while
/// it goes up or down, or not far enough.
pub(super) fn swiped((x, y): (f32, f32), far: f32, right_to_left: bool) -> Option<bool> {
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
            finger: Cell::new(None),
            hand: RefCell::default(),
            edge: RefCell::default(),
            sizes: Sizes {
                edge: style.px(drag::EDGE) as f32,
                still: style.px(STILL) as f32,
                scroll: style.px(SCROLL) as f32,
                right_to_left: style.right_to_left,
            },
            next: Cell::new(None),
            base: Base::new(env, frame)?,
        })
    }

    /// The card with this name in the column of the list. The list can be behind the client
    /// while a finger has lifted a card.
    fn card(&self, id: jlong) -> Option<Walled> {
        let column = self.column.borrow().clone();
        let at = {
            let shown = self.shown.borrow();
            let mut columns = shown.as_ref()?.columns.iter();
            let own = columns.find(|own| own.column == column)?;
            own.keys.iter().position(|(own, _)| *own == id)?
        };
        self.app.walled(self.account, &self.board, &column, at)
    }

    /// The card that somebody meant who touched this view: the one that it is, or is in, or
    /// another one if they have just moved. Nothing if that one is gone.
    fn card_of(&self, env: &mut Env, view: &View) -> Result<Option<Walled>> {
        let id = match self.touches.meant() {
            Meant::Now => self.list.position(env, view)?.map(|at| self.row_id(at)),
            Meant::Row(id) => Some(id),
        };
        Ok(id.and_then(|id| self.card(id)))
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

    /// The finger has the card of this row from now on. False if the row is gone.
    fn lift(&self, env: &mut Env, view: &View, row: &Walled, card: &Id) -> Result<bool> {
        let (Some(at), Some(finger)) = (self.list.position(env, view)?, self.finger.get()) else {
            return Ok(false);
        };
        let list = self.list.top(env)?;
        let stands = self.list.stands(env)?;
        let stand = stands.into_iter().find(|(place, ..)| *place == at);
        let Some((_, top, bottom)) = stand else {
            return Ok(false);
        };
        // It isn't on its way to another column any more.
        self.touch.set(None);
        self.edge.take();
        self.hand.replace(Some(Hand {
            id: self.row_id(at),
            card: card.clone(),
            row: row.clone(),
            height: bottom - top,
            from: finger,
            at: finger,
            grip: finger.1 - (top - list) as jfloat,
            float: None,
        }));
        Ok(true)
    }

    /// The finger that has lifted a card is there now.
    fn carry(&self, env: &mut Env, host: &Host, (x, y): (jfloat, jfloat)) -> Result<()> {
        let begins = {
            let mut hand = self.hand.borrow_mut();
            let Some(hand) = hand.as_mut() else {
                return Ok(());
            };
            hand.at = (x, y);
            let far = (x - hand.from.0).hypot(y - hand.from.1);
            if hand.float.is_none() && far < self.sizes.still {
                return Ok(());
            }
            hand.float.is_none()
        };
        if begins {
            self.pick_up(env, host)?;
        }
        self.move_copy(env)?;
        self.open_gap(env)?;
        self.look_around(env, false)
    }

    /// Makes the copy that the finger carries, and a gap of the row.
    fn pick_up(&self, env: &mut Env, host: &Host) -> Result<()> {
        let (id, row, height) = match self.hand.borrow().as_ref() {
            Some(hand) => (hand.id, hand.row.clone(), hand.height),
            None => return Ok(()),
        };
        let view = self.make_row(env, host)?;
        self.dress(env, host, &view, &row)?;
        view.set_background_color(env, argb(host.style.palette.surface_2))?;
        let width = self.list.view().get_width(env)?;
        let float = Floating::new(env, host, &view, (width, height))?;
        if let Some(hand) = self.hand.borrow_mut().as_mut() {
            hand.float = Some(Rc::new(float));
        }
        let before = self.keys.borrow().clone();
        let mut after = before.clone();
        for key in after.iter_mut().filter(|key| key.0 == id) {
            key.1 = GAP;
        }
        self.keys.replace(after.clone());
        self.list.update(env, &before, &after)
    }

    fn move_copy(&self, env: &mut Env) -> Result<()> {
        let (float, across, down) = match self.hand.borrow().as_ref() {
            Some(Hand {
                float: Some(float),
                from,
                at,
                grip,
                ..
            }) => (float.clone(), at.0 - from.0, at.1 - grip),
            _ => return Ok(()),
        };
        let (left, top) = place_of(env, self.list.view())?;
        float.move_to(env, left as jfloat + across, top as jfloat + down)
    }

    /// Brings the gap to where the card would land.
    fn open_gap(&self, env: &mut Env) -> Result<()> {
        let (id, middle) = match self.hand.borrow().as_ref() {
            Some(hand) if hand.float.is_some() => {
                let top = f64::from(hand.at.1 - hand.grip);
                (hand.id, top + f64::from(hand.height) / 2.)
            }
            _ => return Ok(()),
        };
        let Some(at) = self.place(id) else {
            return Ok(());
        };
        let list = self.list.top(env)?;
        let stands = self.list.stands(env)?.into_iter();
        let stands = stands
            .map(|(place, top, bottom)| (place, f64::from(top - list), f64::from(bottom - list)));
        let stands: Vec<drag::Stand> = stands.collect();
        let to = drag::gap(&stands, at, middle);
        {
            let mut keys = self.keys.borrow_mut();
            if to == at || to >= keys.len() {
                return Ok(());
            }
            let gap = keys.remove(at);
            keys.insert(to, gap);
        }
        self.list.carried(env, at, to)
    }

    /// What follows from where the finger is, and how long: another column, or other cards.
    /// `is_due` once for each step of scrolling, however often the finger moves.
    fn look_around(&self, env: &mut Env, is_due: bool) -> Result<()> {
        let (x, y) = match self.hand.borrow().as_ref() {
            Some(hand) if hand.float.is_some() => hand.at,
            _ => return Ok(()),
        };
        let now = Instant::now();
        let view = self.list.view();
        let (width, height) = (view.get_width(env)?, view.get_height(env)?);
        let sizes = self.sizes;
        let near = f64::from(sizes.edge);
        let side = drag::side(x.into(), width.into(), near, sizes.right_to_left);
        let goes = self.edge.borrow_mut().at(side, now);
        if let Some(side) = goes {
            let at = self.shown.borrow().as_ref().map(|wall| wall.at);
            let to = at.and_then(|at| match side {
                Side::Before => at.checked_sub(1),
                Side::Next => Some(at + 1),
            });
            if let Some(to) = to {
                self.go_to(env, to)?;
            }
        }
        let far = scrolled(y, height as f32, sizes);
        let mut scrolls = far != 0;
        if is_due && scrolls {
            scrolls = self.list.scroll_by(env, far)?;
            self.open_gap(env)?;
        }
        let wait = if scrolls {
            Some(STEP)
        } else {
            self.edge.borrow().wait(now)
        };
        match wait {
            Some(wait) => self.look_again(env, now + wait, wait),
            None => Ok(()),
        }
    }

    fn look_again(&self, env: &mut Env, at: Instant, wait: Duration) -> Result<()> {
        if self.next.get().is_some_and(|next| next <= at) {
            return Ok(());
        }
        self.next.set(Some(at));
        self.list.after(env, wait)
    }

    /// The finger is gone. The card lands where the gap is, or its menu opens if nobody has
    /// carried it.
    fn let_go(&self, env: &mut Env, host: &Host) -> Result<()> {
        let Some(hand) = self.hand.take() else {
            return Ok(());
        };
        let Some(float) = hand.float else {
            self.refresh(env, host)?;
            return host.act(|| self.act(env, hand.row.more));
        };
        float.remove(env)?;
        let gap = self.place(hand.id).unwrap_or_default();
        let keys = self.keys.borrow().clone();
        let below = drag::below(keys.into_iter().map(|key| key.0), hand.id, gap);
        let column = self.column.borrow().clone();
        self.app.drop_card(
            env,
            (self.account, &self.board),
            &hand.card,
            (&column, &below),
        )?;
        self.touches.begin_anew();
        // Also if nothing has come of it.
        self.refresh(env, host)
    }

    /// Android has taken the finger away, such as for a gesture of its own. Nothing moves.
    fn put_back(&self, env: &mut Env, host: &Host) -> Result<()> {
        let was_there = self.hand.borrow().is_some();
        self.lose(env)?;
        if was_there {
            self.touches.begin_anew();
            self.refresh(env, host)?;
        }
        Ok(())
    }

    fn lose(&self, env: &mut Env) -> Result<()> {
        let hand = self.hand.take();
        match hand.and_then(|hand| hand.float) {
            Some(float) => float.remove(env),
            None => Ok(()),
        }
    }

    fn make_row<'local>(&self, env: &mut Env<'local>, host: &Host) -> Result<View<'local>> {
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

    fn dress(&self, env: &mut Env, host: &Host, row: &View, card: &Walled) -> Result<()> {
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
        self.lose(env)?;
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
        let found = self.card_of(env, view)?;
        // The finger can only lift the card that lies there, and not one that has just moved.
        let is_there = self.touches.meant() == Meant::Now;
        if let Some(row) = found.as_ref().filter(|_| is_there)
            && let Some(card) = &row.card
            && self.lift(env, view, row, card)?
        {
            self.touches.take();
            return Ok(true);
        }
        let more = found.and_then(|card| card.more);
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
        if action == DOWN {
            // Its last touch had no end.
            self.put_back(env, host)?;
        }
        let goes = self.touches.touched(env, &self.list, action, y)?;
        self.finger
            .set((!matches!(action, UP | CANCEL)).then_some((x, y)));
        if self.hand.borrow().is_some() {
            self.follows(env, host, action, (x, y))?;
            // The list would scroll otherwise. The rest of the touch comes to `follows` then.
            return Ok(if action == MOVE { Goes::Nowhere } else { goes });
        }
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

    fn follows(
        &self,
        env: &mut Env,
        host: &Host,
        action: jint,
        place: (jfloat, jfloat),
    ) -> Result<()> {
        match action {
            MOVE => self.carry(env, host, place),
            UP | ONE_UP => {
                self.finger.set(None);
                self.let_go(env, host)
            }
            CANCEL => {
                self.finger.set(None);
                self.put_back(env, host)
            }
            _ => Ok(()),
        }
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
        self.make_row(env, host)
    }

    fn fill_row(&self, env: &mut Env, host: &Host, row: &View, at: usize) -> Result<()> {
        let id = self.row_id(at);
        let gap = {
            let hand = self.hand.borrow();
            let own = hand.as_ref().filter(|hand| hand.id == id);
            let own = own.filter(|hand| hand.float.is_some());
            own.map(|hand| hand.row.clone())
        };
        let is_gap = gap.is_some();
        // The gap is as high as the card. One that somebody has deleted meanwhile is empty until
        // the rows may change.
        let card = gap.or_else(|| self.card(id));
        let is_seen = card.is_some() && !is_gap;
        row.set_alpha(env, if is_seen { 1. } else { 0. })?;
        match card {
            Some(card) => self.dress(env, host, row, &card),
            None => Ok(()),
        }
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
        self.touches.later(env, &self.list, |at| self.row_id(at))?;
        // Something else can have been put off too.
        let is_due = |next: Instant| next <= Instant::now() + SOON;
        if self.next.get().is_some_and(is_due) {
            self.next.set(None);
            self.look_around(env, true)?;
        }
        Ok(())
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        let rows = self.rows();
        self.list
            .laid_out(env, &host.style, rows, |id| self.place(id))?;
        self.touches
            .laid_out(env, &self.list, |at| self.row_id(at))?;
        // The rows of another column have only now their places.
        self.open_gap(env)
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
        if own.is_none() {
            // The board is gone, and so is what somebody carries over it.
            self.lose(env)?;
        }
        show_if(
            env,
            self.add.as_ref(),
            own.is_some_and(|own| own.add.is_some()),
        )?;
        let (column, mut keys) = own.map_or_else(
            || (String::new(), Vec::new()),
            |own| (own.column.clone(), own.keys.clone()),
        );
        let is_same = *self.column.borrow() == column;
        let hand = self.hand.borrow().as_ref().map(|hand| {
            let id = hand.id;
            (id, hand.float.is_some())
        });
        match hand {
            // No card goes away from under the finger. All of it comes once that is gone.
            Some(_) if is_same => return Ok(()),
            Some((id, true)) => {
                // The gap goes along, and to its place with the next layout.
                keys.retain(|key| key.0 != id);
                keys.insert(0, (id, GAP));
            }
            // Its column is gone before anybody has carried it.
            Some((_, false)) => self.lose(env)?,
            None => {}
        }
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
    fn the_cards_scroll_only_near_the_top_and_the_bottom() {
        let sizes = Sizes {
            edge: 40.,
            still: 8.,
            scroll: 12.,
            right_to_left: false,
        };
        assert_eq!(scrolled(300., 600., sizes), 0);
        assert_eq!(scrolled(40., 600., sizes), 0);
        assert_eq!(scrolled(20., 600., sizes), -6);
        assert_eq!(scrolled(-100., 600., sizes), -12);
        assert_eq!(scrolled(580., 600., sizes), 6);
        assert_eq!(scrolled(900., 600., sizes), 12);
    }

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
