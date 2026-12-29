//! The screen of the call that someone is in: what is happening, the pictures of others, who is
//! there, and the buttons.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use aulora_screens::{
    calling::{Act, Call, Person},
    fitting::{self, Band, Room},
    view::{self, Action, Typed},
};
use aulora_tokens::{Size, space};
use aulora_ui_android::{Base, Host, Screen, widgets::*};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::{
    FIRST_BUTTON,
    parts::{Buttons, Line},
    stage::Stage,
};
use crate::{android::*, app::App, call, small};

/// How much larger than usual the letters of the sentences about a transcript are at most.
const LARGEST_NOTICE: f32 = 1.5;
/// As many buttons as there ever are, except for the one of the output: one to talk, two for one's
/// own camera, one for one's own screen and two about a poor connection are among them. The last
/// one leaves the call, so one too few would keep people in it.
const BUTTONS: jint = 9;
const OUTPUT_BUTTON: jint = 110;
/// The first of those that scroll, because there is no room for them below.
const MORE_BUTTON: jint = 130;
/// The first of those beside the title.
const HEADER_BUTTON: jint = 120;

// Values of `MotionEvent`.
const ACTION_DOWN: jint = 0;
const ACTION_UP: jint = 1;
const ACTION_CANCEL: jint = 3;
/// One of several fingers goes up, and others stay.
const ACTION_POINTER_UP: jint = 6;
/// Android turns a finger that goes up into a click, a moment later. That is no second press.
const CLICK_COMES: Duration = Duration::from_millis(500);

/// The button of push-to-talk that is on the screen, and the finger on it.
#[derive(Default)]
struct Talk {
    button: RefCell<Option<Global<Button<'static>>>>,
    /// By Android's number for it. Only this one counts, whatever others do.
    finger: Cell<Option<jint>>,
    let_go: Cell<Option<Instant>>,
}

thread_local! {
    static TALK: Talk = Talk::default();
}

/// Which finger holds the button after this, and whether that begins or ends the talking. `is_on`
/// says whether one that comes down does so on the button.
fn held(
    old: Option<jint>,
    (action, finger): (jint, jint),
    is_on: bool,
) -> (Option<jint>, Option<bool>) {
    let ends = old.map(|_| false);
    match action {
        ACTION_DOWN if is_on => (Some(finger), Some(true)),
        // The last touch is over, also if nobody has said so.
        ACTION_DOWN | ACTION_UP | ACTION_CANCEL => (None, ends),
        ACTION_POINTER_UP if old == Some(finger) => (None, ends),
        _ => (old, None),
    }
}

/// A touch of the window, which goes on to the views afterwards. Android has no click for a finger
/// that stays, so whoever holds the button to talk is found by its place.
pub fn touched(env: &mut Env, app: &Rc<App>, touch: &MotionEvent) -> Result<()> {
    let action = touch.get_action_masked(env)?;
    let index = touch.get_action_index(env)?;
    let finger = touch.get_pointer_id(env, index)?;
    let is_on = action == ACTION_DOWN && is_on_button(env, touch)?;
    let old = TALK.with(|talk| talk.finger.get());
    let (new, talks) = held(old, (action, finger), is_on);
    TALK.with(|talk| talk.finger.set(new));
    let Some(talks) = talks else { return Ok(()) };
    if !talks {
        TALK.with(|talk| talk.let_go.set(Some(Instant::now())));
    }
    app.act_in_call(env, Act::Talk(talks))
}

/// Whether a finger comes down on the button to talk.
fn is_on_button(env: &mut Env, touch: &MotionEvent) -> Result<bool> {
    let button = TALK.with(|talk| {
        let button = talk.button.borrow();
        button
            .as_ref()
            .map(|own| env.new_local_ref(own))
            .transpose()
    })?;
    let Some(button) = button else {
        return Ok(false);
    };
    let view: &View = button.as_ref();
    let (left, top) = place_of(env, view)?;
    let (wide, high) = (view.get_width(env)?, view.get_height(env)?);
    let (x, y) = (touch.get_x(env)? as jint, touch.get_y(env)? as jint);
    Ok((left..left + wide).contains(&x) && (top..top + high).contains(&y))
}

const INTERRUPTED: &str = "Something else has the sound now.";

/// Someone in the call. The lines stay, so that a screen reader keeps its place while others
/// come, go and speak.
struct Seat {
    row: Global<LinearLayout<'static>>,
    name: Global<TextView<'static>>,
    detail: Global<TextView<'static>>,
}

type Acts = Vec<(Act, &'static str)>;

pub struct CallScreen {
    app: Rc<App>,
    /// It is the small window over other apps. That has one picture, and Android's own buttons.
    is_small: bool,
    base: Base,
    /// The sentences about a transcript. They stand above everything that scrolls, because
    /// nobody hears this person before they could be read.
    notice: Line,
    state: Line,
    /// The first one stands out. What they do changes, and they stay.
    buttons: Vec<Global<Button<'static>>>,
    acts: RefCell<Acts>,
    /// The same for those that scroll.
    rest: Vec<Global<Button<'static>>>,
    rest_acts: RefCell<Acts>,
    /// Where the output's button stands: below, or with those.
    bar: Global<LinearLayout<'static>>,
    scrolled: Global<LinearLayout<'static>>,
    is_output_scrolled: Cell<bool>,
    /// What a screen reader has heard about the button to talk.
    talks: Cell<Option<bool>>,
    /// Beside the title.
    more: Buttons,
    output: Line,
    /// What scrolls. Its height is as much as someone sees at once.
    scroll: Global<ScrollView<'static>>,
    stage: Stage,
    people: Global<LinearLayout<'static>>,
    seats: RefCell<Vec<Seat>>,
    /// Who is in those.
    shown: RefCell<Vec<Person>>,
    /// Says when the notice has its place on the screen.
    layout: Global<LayoutListener<'static>>,
}

impl CallScreen {
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        (number, is_small): (jint, bool),
    ) -> Result<Self> {
        let style = &host.style;
        let palette = style.palette;
        let context: &Context = host.activity.as_ref();
        let heading = Heading {
            title: &view.shape.title,
            note: None,
            goes_back: view.shape.goes_back,
        };
        let frame = Frame::new(env, host, number, &heading, palette.bg)?;
        show_if(env, frame.header.as_ref(), !is_small)?;
        let more = Buttons::in_header(env, host, number, (&frame, &heading), HEADER_BUTTON)?;
        more.show(env, host, &view.shape.buttons)?;
        let notice = style.text(env, context, Size::Copy, palette.text, &style.body)?;
        let view: &View = notice.as_ref();
        view.set_background_color(env, argb(palette.accent_soft))?;
        style.pad(env, view, 4, 2)?;
        announce_changes(env, view)?;
        // Larger ones would fill a small phone, and then nobody could ever read all of it.
        let letters = Size::Copy as i32 as f32 * (LARGEST_NOTICE / style.letters).min(1.);
        notice.set_text_size(env, letters)?;
        add(env, &frame.root, &notice, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let scroll = ScrollView::new(env, context)?;
        add(env, &frame.root, &scroll, MATCH_PARENT, 0, 1.)?;
        let column = LinearLayout::new(env, context)?;
        column.set_orientation(env, VERTICAL)?;
        if is_small {
            notice.set_max_lines(env, small::LINES)?;
        } else {
            style.pad(env, column.as_ref(), 4, 2)?;
        }
        let layout = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
        let group: &ViewGroup = scroll.as_ref();
        let child: &View = column.as_ref();
        group.add_view(env, child, &layout)?;

        let state = style.text(env, context, Size::Copy, palette.accent_text, &style.body)?;
        style.pad(env, state.as_ref(), 0, 2)?;
        announce_changes(env, state.as_ref())?;
        add(env, &column, &state, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let stage = Stage::new(env, host, &column, &frame.click)?;
        let people = LinearLayout::new(env, context)?;
        people.set_orientation(env, VERTICAL)?;
        add(env, &column, &people, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        show_if(env, people.as_ref(), !is_small)?;
        let scrolled = LinearLayout::new(env, context)?;
        scrolled.set_orientation(env, VERTICAL)?;
        add(env, &column, &scrolled, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        show_if(env, scrolled.as_ref(), !is_small)?;

        // Below what scrolls, so that nobody has to scroll past a full call to leave it. On a
        // phone that is held sideways they would take most of the height one below the other.
        let bar = LinearLayout::new(env, context)?;
        let (width, weight) = if style.is_wide {
            bar.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
            (0, 1.)
        } else {
            bar.set_orientation(env, VERTICAL)?;
            (MATCH_PARENT, 0.)
        };
        style.pad(env, bar.as_ref(), 4, 1)?;
        add(env, &frame.root, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        show_if(env, bar.as_ref(), !is_small)?;
        let mut buttons = Vec::new();
        for at in 0..BUTTONS {
            let fill = (at == 0).then_some(palette.accent);
            let button = style.button(env, context, FIRST_BUTTON + at, "", fill, &frame.click)?;
            show_if(env, button.as_ref(), false)?;
            add(env, &bar, &button, width, WRAP_CONTENT, weight)?;
            buttons.push(env.new_global_ref(&button)?);
        }
        let mut rest = Vec::new();
        for at in 0..BUTTONS {
            let button = style.button(env, context, MORE_BUTTON + at, "", None, &frame.click)?;
            show_if(env, button.as_ref(), false)?;
            add(env, &scrolled, &button, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            rest.push(env.new_global_ref(&button)?);
        }
        let output = style.button(env, context, OUTPUT_BUTTON, "", None, &frame.click)?;
        add(env, &bar, &output, width, WRAP_CONTENT, weight)?;

        let listener = LayoutListener::new(env, host.id, number)?;
        let root: &View = frame.root.as_ref();
        root.get_view_tree_observer(env)?
            .add_on_global_layout_listener(env, &listener)?;
        Ok(Self {
            app,
            is_small,
            notice: Line::new(env, &notice)?,
            state: Line::new(env, &state)?,
            buttons,
            acts: RefCell::default(),
            rest,
            rest_acts: RefCell::default(),
            bar: env.new_global_ref(&bar)?,
            scrolled: env.new_global_ref(&scrolled)?,
            is_output_scrolled: Cell::new(false),
            talks: Cell::new(None),
            more,
            output: Line::new(env, output.as_ref())?,
            scroll: env.new_global_ref(&scroll)?,
            stage,
            people: env.new_global_ref(&people)?,
            seats: RefCell::default(),
            shown: RefCell::default(),
            layout: env.new_global_ref(&listener)?,
            base: Base::new(env, frame)?,
        })
    }

    fn new_seat(&self, env: &mut Env, host: &Host) -> Result<Seat> {
        let style = &host.style;
        let palette = style.palette;
        let context: &Context = host.activity.as_ref();
        let row = LinearLayout::new(env, context)?;
        row.set_orientation(env, VERTICAL)?;
        style.pad(env, row.as_ref(), 0, 2)?;
        let who = style.text(env, context, Size::Copy, palette.text, &style.body)?;
        let detail = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
        for text in [&who, &detail] {
            hide(env, text)?;
            add(env, &row, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        }
        add(env, &self.people, &row, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Seat {
            row: env.new_global_ref(&row)?,
            name: env.new_global_ref(&who)?,
            detail: env.new_global_ref(&detail)?,
        })
    }

    fn show_pictures(&self, env: &mut Env, host: &Host, call: &Call) -> Result<()> {
        let view: &View = self.scroll.as_ref();
        let tallest = view.get_height(env)?;
        if self.is_small {
            let one: Vec<_> = small::one(&call.stage).cloned().into_iter().collect();
            return self.stage.refresh(env, host, &self.app, &one, tallest);
        }
        self.stage
            .refresh(env, host, &self.app, &call.stage, tallest)
    }

    fn show_people(&self, env: &mut Env, host: &Host, new: &[Person]) -> Result<()> {
        while self.seats.borrow().len() < new.len() {
            let seat = self.new_seat(env, host)?;
            self.seats.borrow_mut().push(seat);
        }
        let style = &host.style;
        let old = self.shown.replace(new.to_vec());
        for (at, seat) in self.seats.borrow().iter().enumerate() {
            let person = new.get(at);
            if person == old.get(at) {
                continue;
            }
            show_if(env, seat.row.as_ref(), person.is_some())?;
            let Some(person) = person else { continue };
            // Whoever speaks has stronger letters, and not only another color.
            let (font, color): (&Typeface, _) = if person.is_speaking {
                (&style.strong, style.palette.accent_text)
            } else {
                (&style.body, style.palette.text)
            };
            seat.name.set_typeface(env, font)?;
            seat.name.set_text_color(env, argb(color))?;
            let guest = if person.is_guest { " (guest)" } else { "" };
            set_text(env, &seat.name, &format!("{}{guest}", person.name))?;
            set_text(env, &seat.detail, &person.detail)?;
            show_if(env, seat.detail.as_ref(), !person.detail.is_empty())?;
            name(env, seat.row.as_ref(), &person.spoken())?;
        }
        Ok(())
    }

    fn show_buttons(&self, env: &mut Env, host: &Host, call: &Call) -> Result<()> {
        let (new, rest) = call.placed_buttons(room(&host.style));
        if *self.rest_acts.borrow() != rest {
            for (at, button) in self.rest.iter().enumerate() {
                let found = rest.get(at);
                show_if(env, button.as_ref(), found.is_some())?;
                if let Some((_, words)) = found {
                    set_text(env, button.as_ref(), words)?;
                }
            }
            self.place_output(env, host, !rest.is_empty())?;
            self.rest_acts.replace(rest);
        }
        if *self.acts.borrow() == new {
            return Ok(());
        }
        let palette = host.style.palette;
        for (at, button) in self.buttons.iter().enumerate() {
            let found = new.get(at);
            show_if(env, button.as_ref(), found.is_some())?;
            let Some((act, words)) = found else { continue };
            let text: &TextView = button.as_ref();
            set_text(env, text, words)?;
            let view: &View = button.as_ref();
            view.set_filter_touches_when_obscured(env, act.is_costly())?;
            // The first one has a color behind it.
            if at > 0 {
                let color = if *act == Act::Leave {
                    palette.danger
                } else {
                    palette.accent_text
                };
                text.set_text_color(env, argb(color))?;
            }
        }
        // The small window has none, and the screen below it may still be there.
        if !self.is_small {
            let first = new.first().map(|(act, _)| act.clone());
            let holds = matches!(first, Some(Act::Talk(_)));
            let button = self.buttons.first().filter(|_| holds);
            let button = button.map(|own| env.new_global_ref(own)).transpose()?;
            TALK.with(|talk| talk.button.replace(button));
        }
        self.acts.replace(new);
        Ok(())
    }

    /// Where the sound goes belongs to the buttons that nobody needs in a hurry.
    fn place_output(&self, env: &mut Env, host: &Host, scrolled: bool) -> Result<()> {
        if self.is_output_scrolled.replace(scrolled) == scrolled {
            return Ok(());
        }
        let (from, to) = if scrolled {
            (&self.bar, &self.scrolled)
        } else {
            (&self.scrolled, &self.bar)
        };
        let output = self.output.view();
        let own: &View = output.as_ref();
        let group: &ViewGroup = (**from).as_ref();
        group.remove_view(env, own)?;
        let is_beside = host.style.is_wide && !scrolled;
        let (width, weight) = if is_beside {
            (0, 1.)
        } else {
            (MATCH_PARENT, 0.)
        };
        add(env, to, own, width, WRAP_CONTENT, weight)
    }

    /// A screen reader says whether they are heard now. Nobody else needs the words, because the
    /// button is under their finger.
    fn show_talking(&self, env: &mut Env, call: &Call) -> Result<()> {
        let now = call.holds.then_some(call.is_talking);
        if self.talks.replace(now) == now {
            return Ok(());
        }
        let Some(button) = self.buttons.first() else {
            return Ok(());
        };
        let words = match now {
            Some(true) => "Hold to talk, on",
            Some(false) => "Hold to talk, off",
            // It is another button now, and called what stands on it.
            None => "",
        };
        name(env, button.as_ref(), words)
    }

    /// Whether all of the notice is on the screen. Large letters on a small phone can take more
    /// room than there is, and a line that is cut off counts as not shown.
    fn can_be_read(&self, env: &mut Env, host: &Host) -> Result<bool> {
        let style = &host.style;
        if !self.notice.is_shown() {
            return Ok(false);
        }
        let text = self.notice.view();
        let own: &View = text.as_ref();
        // Android has no lines before it has laid them out.
        let lines = text.get_line_count(env)?;
        let needed = lines * text.get_line_height(env)? + 2 * style.px(space(2));
        if lines <= 0 {
            return Ok(false);
        }
        let (_, top) = place_of(env, own)?;
        let bottom = top + own.get_height(env)?;
        // The card of a call that rings can lie on it.
        let covered = host.over_place(env)?.map_or(0, |(_, bottom)| bottom);
        let window = self.base.root.get_height(env)?;
        let band = |top: jint, bottom: jint| Band {
            top: top as f32,
            bottom: bottom as f32,
        };
        let seen = band(covered, window);
        Ok(fitting::can_be_read(band(top, bottom), needed as f32, seen))
    }

    fn tell_notice(&self, env: &mut Env, host: &Host) -> Result<()> {
        // Two lines in a small window don't tell anybody all of it.
        let is_shown = !self.is_small && self.can_be_read(env, host)?;
        self.app.notice_shown(is_shown);
        Ok(())
    }
}

/// What stands above the buttons, the most important first.
fn state(call: &Call, status: Option<String>) -> Option<String> {
    let question = call.question.as_ref().map(|one| one.text.clone());
    let ended = question.or_else(|| call.ended.clone());
    // Somebody has just tried to get the sound back.
    let tried = status.clone().filter(|_| call.is_interrupted);
    let interrupted = call.is_interrupted.then_some(INTERRUPTED);
    let now = interrupted.or(call.state).map(str::to_owned);
    ended.or(tried).or(now).or(status)
}

/// How much there is between the title and the end of the window, and what a button needs of it.
fn room(style: &Style) -> Room {
    /// The bar with the title, and what the system has at the bottom.
    const BARS: f32 = 112.;
    /// The height of a line, by the size of its letters.
    const LINE: f32 = 1.3;
    /// From here on one below the other fills most phones.
    const LARGE: f32 = 1.5;
    let words = Size::Copy as i32 as f32 * style.letters * LINE;
    Room {
        height: style.dp(style.height) - BARS,
        button: (words + 2. * space(2)).max(TARGET),
        is_wide: style.is_wide,
        is_large: style.letters >= LARGE,
    }
}

impl Screen for CallScreen {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.refresh(env, host)
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.app.notice_shown(false);
        if !self.is_small {
            TALK.with(|talk| talk.button.take());
        }
        self.base
            .root
            .get_view_tree_observer(env)?
            .remove_on_global_layout_listener(env, &self.layout)?;
        self.base.close(env, host)
    }

    /// The call goes on.
    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, _: &Host, id: jint, _: &View) -> Result<()> {
        if id == OUTPUT_BUTTON {
            return call::switch_output(env);
        }
        if let Some(action) = self.more.action(id) {
            return self.app.act(env, &action, &Typed::default());
        }
        let at = usize::try_from(id - FIRST_BUTTON).ok();
        let act = at.and_then(|at| self.acts.borrow().get(at).map(|(act, _)| act.clone()));
        let act = act.or_else(|| {
            let at = usize::try_from(id - MORE_BUTTON).ok()?;
            let rest = self.rest_acts.borrow();
            rest.get(at).map(|(act, _)| act.clone())
        });
        let act = act.or_else(|| self.stage.act(id));
        match act {
            // From a screen reader or a keyboard, which can't hold it. A finger has been here.
            Some(Act::Talk(_)) => {
                let let_go = TALK.with(|talk| talk.let_go.take());
                if let_go.is_some_and(|then| then.elapsed() < CLICK_COMES) {
                    return Ok(());
                }
                let talks = self.app.call().is_some_and(|call| call.is_talking);
                self.app.act_in_call(env, Act::Talk(!talks))
            }
            Some(act) => self.app.act_in_call(env, act),
            None => Ok(()),
        }
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some(call) = self.app.call() {
            self.show_pictures(env, host, &call)?;
        }
        self.tell_notice(env, host)
    }

    fn refresh(&self, env: &mut Env, host: &Host) -> Result<()> {
        let Some(call) = self.app.call() else {
            return Ok(());
        };
        let view = self.app.view();
        if let Some(view) = view.as_ref().filter(|view| view.shape.call) {
            self.more.show(env, host, &view.shape.buttons)?;
        }
        let status = view.and_then(|view| view.status);
        // Nobody is left to be seen in the small window, so it says at least where they are.
        let is_empty = self.is_small && small::one(&call.stage).is_none();
        let said = state(&call, status).or_else(|| is_empty.then(|| call.title.clone()));
        self.state.say(env, said.as_deref())?;
        let notice = call.transcript.map(|about| {
            let sentences = [Some(about.sentence), about.own_voice, about.unheard];
            sentences
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
        });
        let is_new = self.notice.say(env, notice.as_deref())?;
        self.show_buttons(env, host, &call)?;
        self.show_talking(env, &call)?;
        // One is no choice.
        let output = call
            .outputs
            .iter()
            .find(|output| Some(output.id) == call.output)
            .filter(|_| call.is_on() && call.outputs.len() > 1);
        let output = output.map(|output| format!("Sound: {}", output.name));
        self.output.say(env, output.as_deref())?;
        self.show_pictures(env, host, &call)?;
        self.show_people(env, host, &call.people)?;
        if is_new && notice.is_some() {
            // Its place comes with the next layout.
            return Ok(());
        }
        self.tell_notice(env, host)
    }
}

#[cfg(test)]
mod tests {
    use aulora_screens::calling::Question;

    use super::*;

    #[test]
    fn the_button_to_talk_belongs_to_the_finger_that_holds_it() {
        const ACTION_POINTER_DOWN: jint = 5;
        const ACTION_MOVE: jint = 2;
        let (began, talks) = held(None, (ACTION_DOWN, 0), true);
        assert_eq!((began, talks), (Some(0), Some(true)));
        // Another one comes down somewhere else, and both move.
        assert_eq!(held(began, (ACTION_POINTER_DOWN, 1), false), (began, None));
        assert_eq!(held(began, (ACTION_MOVE, 0), false), (began, None));
        // That one goes, and changes nothing.
        assert_eq!(held(began, (ACTION_POINTER_UP, 1), false), (began, None));
        // The first one goes while the other stays.
        let ended = (None, Some(false));
        assert_eq!(held(began, (ACTION_POINTER_UP, 0), false), ended);
        assert_eq!(held(None, (ACTION_UP, 1), false), (None, None));
        for action in [ACTION_UP, ACTION_CANCEL, ACTION_DOWN] {
            assert_eq!(held(began, (action, 0), false), ended);
        }
        assert_eq!(held(None, (ACTION_DOWN, 0), false), (None, None));
    }

    #[test]
    fn a_question_comes_before_everything_else() {
        let mut call = Call {
            account: 1,
            turn: 1,
            title: "general".into(),
            state: Some("Joining…"),
            since: None,
            people: vec![],
            stage: vec![],
            is_muted: true,
            is_deafened: false,
            holds: false,
            is_talking: false,
            is_reduced: false,
            camera: None,
            can_float: false,
            screen: None,
            is_interrupted: false,
            wants_microphone: false,
            transcript: None,
            question: None,
            ended: None,
            goes_on: false,
            outputs: vec![],
            output: None,
        };
        let status = || Some("Offline".to_owned());
        assert_eq!(state(&call, status()).as_deref(), Some("Joining…"));
        call.is_interrupted = true;
        assert_eq!(state(&call, None).as_deref(), Some(INTERRUPTED));
        // Such as that something else still has the sound.
        assert_eq!(state(&call, status()).as_deref(), Some("Offline"));
        call.question = Some(Question {
            text: "Move it here?".into(),
            yes: (Act::TakeOver, "Move it here"),
            no: "Leave it there",
        });
        assert_eq!(state(&call, status()).as_deref(), Some("Move it here?"));
        call = Call {
            state: None,
            is_interrupted: false,
            question: None,
            ..call
        };
        assert_eq!(state(&call, status()).as_deref(), Some("Offline"));
    }
}
