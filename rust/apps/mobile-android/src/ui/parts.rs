//! What several screens have: a line that says something, the buttons, and the names that are
//! offered while someone types.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::{DefaultHasher, Hash as _, Hasher as _},
};

use aulora_screens::{aim::Place, naming::Offer, pictures::Key, text, view};
use aulora_tokens::{Palette, space};
use aulora_ui_android::{Host, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use super::page::place_in;
use crate::{android::*, app::App};

/// A line that takes no room while it has nothing to say. Setting the same text again would
/// lay out the whole screen, and have it read out again.
pub struct Line {
    view: Global<TextView<'static>>,
    text: RefCell<Option<String>>,
}

impl Line {
    pub fn new(env: &mut Env, view: &TextView) -> Result<Self> {
        show_if(env, view.as_ref(), false)?;
        Ok(Self {
            view: env.new_global_ref(view)?,
            text: RefCell::new(None),
        })
    }

    /// Whether that was new.
    pub fn say(&self, env: &mut Env, text: Option<&str>) -> Result<bool> {
        if self.text.borrow().as_deref() == text {
            return Ok(false);
        }
        self.text.replace(text.map(str::to_owned));
        if let Some(text) = text {
            set_text(env, &self.view, text)?;
        }
        show_if(env, self.view.as_ref(), text.is_some())?;
        Ok(true)
    }

    pub fn is_shown(&self) -> bool {
        self.text.borrow().is_some()
    }

    pub fn view(&self) -> &TextView<'static> {
        &self.view
    }
}

/// Pictures that aren't there yet, by the rows that wait for them.
///
/// A row that has scrolled away can come back as it was, without being filled again. So it
/// goes on waiting until its picture has come, or until its view shows another row.
#[derive(Default)]
pub struct Waiting(RefCell<HashMap<jlong, Wait>>);

struct Wait {
    key: Key,
    view: Global<ImageView<'static>>,
    /// Behind a page, for what is to be said if it doesn't come.
    words: Option<Global<TextView<'static>>>,
}

/// What stands where a page would be.
pub const NO_PAGE: &str = "This page didn’t load.";

impl Waiting {
    pub fn forget(&self, row: jlong) {
        let old = self.0.borrow_mut().remove(&row);
        drop(old);
    }

    /// The view shows something else from now on.
    pub fn release(&self, env: &mut Env, view: &ImageView) -> Result<()> {
        // Not while it is borrowed, because these call Android.
        let mut waiting = self.0.take();
        let mut gone = Vec::new();
        for (row, own) in &waiting {
            if env.is_same_object(&*own.view, view)? {
                gone.push(*row);
            }
        }
        waiting.retain(|row, _| !gone.contains(row));
        self.0.replace(waiting);
        Ok(())
    }

    pub fn wait(&self, env: &mut Env, row: jlong, key: Key, view: &ImageView) -> Result<()> {
        self.wait_with(env, row, key, (view, None))
    }

    /// The same with a text that says so if the picture doesn't come.
    pub fn wait_with(
        &self,
        env: &mut Env,
        row: jlong,
        key: Key,
        (view, words): (&ImageView, Option<&TextView>),
    ) -> Result<()> {
        let view = env.new_global_ref(view)?;
        let words = match words {
            Some(words) => Some(env.new_global_ref(words)?),
            None => None,
        };
        let old = self.0.borrow_mut().insert(row, Wait { key, view, words });
        drop(old);
        Ok(())
    }

    /// Puts those in place that have come. The rows stay as they are.
    pub fn arrive(&self, env: &mut Env, app: &App) -> Result<()> {
        let mut waiting = self.0.take();
        let mut shown = Vec::new();
        for (row, Wait { key, view, words }) in &waiting {
            if let Some(picture) = app.picture(key) {
                view.set_image_bitmap(env, &**picture)?;
                show_if(env, view.as_ref(), true)?;
                shown.push(*row);
            } else if let Some(words) = words.as_ref().filter(|_| app.has_no_picture(key)) {
                set_text(env, words, NO_PAGE)?;
                shown.push(*row);
            }
        }
        waiting.retain(|row, _| !shown.contains(row));
        self.0.replace(waiting);
        Ok(())
    }
}

/// The buttons of a screen. They can change while it is open, and whoever is there keeps the
/// focus and the keyboard.
pub struct Buttons {
    bar: Global<LinearLayout<'static>>,
    number: jint,
    /// The number of the first. The others follow in their order.
    first: jint,
    shown: RefCell<Vec<view::Button>>,
    views: RefCell<Vec<Global<Button<'static>>>>,
    title: Option<Title>,
    /// All but the way out.
    wait: Cell<bool>,
}

/// The title that the buttons stand beside, or below if they would leave it no room.
struct Title {
    header: Global<LinearLayout<'static>>,
    under: Global<HorizontalScrollView<'static>>,
    text: Global<TextView<'static>>,
    words: String,
    goes_back: bool,
    are_below: Cell<bool>,
}

/// How wide a title is, in one line.
#[derive(Clone, Copy)]
struct Words {
    all: f32,
    /// The longest part of it that a line isn't broken in.
    longest: f32,
}

/// Whether buttons can stand beside a title, with `rest` of the window for both. A title in one
/// line needs nothing more. In two, all of it has to be there without a broken word, and it keeps
/// two fifths of the window. Otherwise the line that the buttons get costs little: with large
/// letters, two lines of a title are as high as one with the buttons below it.
fn fit_beside(window: f32, rest: f32, buttons: f32, title: Words) -> bool {
    /// How much of two lines is filled, because words don't end where the first line does.
    const FILLED: f32 = 1.6;
    let room = rest - buttons;
    let in_two = title.longest <= room && title.all <= room * FILLED && room >= window * 0.4;
    title.all <= room || in_two
}

impl Buttons {
    /// Adds a place for them to `parent`: one below the other, or in a line.
    pub fn new(
        env: &mut Env,
        host: &Host,
        number: jint,
        parent: &LinearLayout,
        (first, is_column): (jint, bool),
    ) -> Result<Self> {
        let context: &Context = host.activity.as_ref();
        let bar = LinearLayout::new(env, context)?;
        let mut width = WRAP_CONTENT;
        if is_column {
            bar.set_orientation(env, VERTICAL)?;
            width = MATCH_PARENT;
        }
        add(env, parent, &bar, width, WRAP_CONTENT, 0.)?;
        Ok(Self {
            bar: env.new_global_ref(&bar)?,
            number,
            first,
            shown: RefCell::default(),
            views: RefCell::default(),
            title: None,
            wait: Cell::new(false),
        })
    }

    /// Beside the title of a screen. The first has the number `first`.
    pub fn in_header(
        env: &mut Env,
        host: &Host,
        number: jint,
        (frame, heading): (&Frame, &Heading),
        first: jint,
    ) -> Result<Self> {
        let title = Title {
            header: env.new_global_ref(&frame.header)?,
            under: env.new_global_ref(&frame.under)?,
            text: env.new_global_ref(&frame.title)?,
            words: heading.title.to_owned(),
            goes_back: heading.goes_back,
            are_below: Cell::new(false),
        };
        Ok(Self {
            title: Some(title),
            ..Self::new(env, host, number, &frame.header, (first, false))?
        })
    }

    /// Large letters and a narrow phone can leave no room for the title.
    fn arrange(&self, env: &mut Env, host: &Host) -> Result<()> {
        let Some(title) = &self.title else {
            return Ok(());
        };
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let resources = context.get_resources(env)?;
        let window = resources.get_display_metrics(env)?.width_pixels(env)?;
        // What the header and the title have at their sides, and the way back.
        let mut taken = 4 * style.px(space(2));
        if title.goes_back {
            taken += style.px(TARGET);
        }
        let mut buttons = 0.;
        for button in self.views.borrow().iter() {
            // Android has a least width of its own for a button, which is more than a short label
            // needs. So the button says it itself.
            const UNSPECIFIED: jint = 0;
            let view: &View = button.as_ref();
            view.measure(env, UNSPECIFIED, UNSPECIFIED)?;
            buttons += view.get_measured_width(env)? as f32;
        }
        let mut words = Words {
            all: width_of(env, &title.text, &title.words)?,
            longest: 0.,
        };
        // Android goes on in the next line after a hyphen too.
        for part in title.words.split_inclusive([' ', '-']) {
            let width = width_of(env, &title.text, part.trim_end())?;
            words.longest = words.longest.max(width);
        }
        let below =
            buttons > 0. && !fit_beside(window as f32, (window - taken) as f32, buttons, words);
        if title.are_below.replace(below) == below {
            return Ok(());
        }
        let bar: &View = self.bar.as_ref();
        let header: &ViewGroup = title.header.as_ref();
        let under: &ViewGroup = title.under.as_ref();
        let (from, to) = if below {
            (header, under)
        } else {
            (under, header)
        };
        from.remove_view(env, bar)?;
        if below {
            let layout = LayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT)?;
            to.add_view(env, bar, &layout)?;
        } else {
            add(env, &title.header, bar, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        }
        show_if(env, title.under.as_ref(), below)?;
        host.set_under(below);
        // Both lines give way to a keyboard together.
        bar.request_apply_insets(env)
    }

    pub fn show(&self, env: &mut Env, host: &Host, new: &[view::Button]) -> Result<()> {
        if *self.shown.borrow() == new {
            return Ok(());
        }
        let old = self.shown.replace(new.to_vec());
        let looks = |buttons: &[view::Button]| {
            let looks = buttons.iter();
            let looks = looks.map(|own| (own.main, own.is_danger, own.is_costly()));
            looks.collect::<Vec<_>>()
        };
        if looks(&old) == looks(new) {
            for ((view, old), new) in self.views.borrow().iter().zip(&old).zip(new) {
                if old.label != new.label {
                    set_text(env, view.as_ref(), &new.label)?;
                }
            }
            return self.arrange(env, host);
        }
        let group: &ViewGroup = self.bar.as_ref();
        group.remove_all_views(env)?;
        self.views.borrow_mut().clear();
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let click = ButtonListener::new(env, host.id, self.number)?;
        for (id, button) in (self.first..).zip(new) {
            let fill = button.main.then_some(style.palette.accent);
            let built = style.button(env, context, id, &button.label, fill, &click)?;
            let view: &View = built.as_ref();
            view.set_filter_touches_when_obscured(env, button.is_costly())?;
            if button.is_danger {
                let text: &TextView = built.as_ref();
                text.set_text_color(env, argb(style.palette.danger))?;
            }
            add(env, &self.bar, &built, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
            let built = env.new_global_ref(&built)?;
            self.views.borrow_mut().push(built);
        }
        self.arrange(env, host)
    }

    /// What a tap on the control with this number does, if it is one of them.
    pub fn action(&self, id: jint) -> Option<view::Action> {
        let at = usize::try_from(id - self.first).ok()?;
        let shown = self.shown.borrow();
        shown.get(at).map(|button| button.action.clone())
    }

    /// Where they begin on the screen, and where each of them is, by its name. Only for a column.
    pub fn stand(&self, env: &mut Env) -> Result<(jint, Vec<Place>)> {
        let (_, top) = place_of(env, self.bar.as_ref())?;
        let mut places = Vec::new();
        for (button, view) in self.shown.borrow().iter().zip(self.views.borrow().iter()) {
            places.push(place_in(env, top, named(button), view.as_ref())?);
        }
        Ok((top, places))
    }

    /// What the button with this name does, wherever it is now, for a finger that is so far from
    /// the left of the window. Nobody aimed at a button beside it.
    pub fn named(&self, env: &mut Env, name: i64, across: jint) -> Result<Option<view::Action>> {
        let shown = self.shown.borrow();
        let views = self.views.borrow();
        let mut all = shown.iter().zip(views.iter());
        let Some((button, view)) = all.find(|(button, _)| named(button) == name) else {
            return Ok(None);
        };
        if self.wait.get() && button.action != view::Action::Back {
            return Ok(None);
        }
        let view: &View = view.as_ref();
        let (left, _) = place_of(env, view)?;
        let is_on_it = (left..left + view.get_width(env)?).contains(&across);
        Ok(is_on_it.then(|| button.action.clone()))
    }

    /// Whether they wait for something. Nobody should have to wait for a way out.
    pub fn wait(&self, env: &mut Env, waits: bool) -> Result<()> {
        self.wait.set(waits);
        for (button, view) in self.shown.borrow().iter().zip(self.views.borrow().iter()) {
            let view: &View = view.as_ref();
            view.set_enabled(env, !waits || button.action == view::Action::Back)?;
        }
        Ok(())
    }
}

/// A button has no name of its own but its words.
fn named(button: &view::Button) -> i64 {
    let mut hash = DefaultHasher::new();
    button.label.hash(&mut hash);
    hash.finish().cast_signed()
}

/// How wide a text is in one line, as this view writes it.
fn width_of(env: &mut Env, view: &TextView, text: &str) -> Result<f32> {
    let text = env.new_string(text)?;
    view.get_paint(env)?.measure_text(env, &text)
}

/// As many names as there ever are.
pub const NAMES: jint = 8;

/// Names for what someone is typing, in one line that scrolls sideways.
pub struct Names {
    line: Global<HorizontalScrollView<'static>>,
    buttons: Vec<Global<Button<'static>>>,
    offers: RefCell<Vec<Offer>>,
}

impl Names {
    /// Adds the line to `column`. The buttons have the numbers from `first` on.
    pub fn new(
        env: &mut Env,
        host: &Host,
        column: &LinearLayout,
        first: jint,
        click: &ButtonListener,
    ) -> Result<Self> {
        let context: &Context = host.activity.as_ref();
        let scroll = HorizontalScrollView::new(env, context)?;
        let line = LinearLayout::new(env, context)?;
        // Android would line up their letters. A name or an emoji can have some from another
        // font, and then the others would lose a pixel at the bottom.
        line.set_baseline_aligned(env, false)?;
        let mut buttons = Vec::new();
        for id in (first..).take(NAMES as usize) {
            let button = host.style.button(env, context, id, "", None, click)?;
            show_if(env, button.as_ref(), false)?;
            add(env, &line, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
            buttons.push(env.new_global_ref(&button)?);
        }
        let layout = LayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT)?;
        let group: &ViewGroup = scroll.as_ref();
        let child: &View = line.as_ref();
        group.add_view(env, child, &layout)?;
        show_if(env, scroll.as_ref(), false)?;
        add(env, column, &scroll, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            line: env.new_global_ref(&scroll)?,
            buttons,
            offers: RefCell::default(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.offers.borrow().is_empty()
    }

    /// The name of one of them, by its place.
    pub fn name(&self, at: usize) -> Option<String> {
        self.offers.borrow().get(at).map(|offer| offer.name.clone())
    }

    /// Whether that takes more or less room than before. `field` is the one that they are for.
    pub fn show(&self, env: &mut Env, field: &View, new: Vec<Offer>) -> Result<bool> {
        if *self.offers.borrow() == new {
            return Ok(false);
        }
        for (at, button) in self.buttons.iter().enumerate() {
            let offer = new.get(at);
            if let Some(offer) = offer {
                set_text(env, button.as_ref(), &offer.name)?;
                let spoken = format!("{}, {}", offer.name, offer.kind);
                name(env, button.as_ref(), &spoken)?;
            }
            show_if(env, button.as_ref(), offer.is_some())?;
        }
        let was_empty = self.is_empty();
        show_if(env, self.line.as_ref(), !new.is_empty())?;
        if let Some(best) = new.first().filter(|_| was_empty) {
            // Someone who can't see them has to know that they are there.
            let count = new.len();
            let spoken = format!("{count} names above the field, first {}", best.name);
            say(env, field, &spoken)?;
        }
        let changed = was_empty != new.is_empty();
        self.offers.replace(new);
        Ok(changed)
    }
}

/// How a mark looks here.
pub fn mark<'a>(palette: &Palette, one: &'a text::Mark) -> Mark<'a> {
    Mark {
        from: one.from as jint,
        to: one.to as jint,
        look: match &one.look {
            text::Look::Bold => Look::Strong,
            text::Look::Italic => Look::Slanted,
            text::Look::Code => Look::Code,
            text::Look::Link(address) => Look::Link(address),
            text::Look::Name { mine } => {
                Look::Colored(palette.accent_text, mine.then_some(palette.accent_soft))
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phone of 360 dp, with 80 of them taken by the way back and the edges. In dp.
    #[test]
    fn buttons_go_below_a_title_that_they_would_push_out() {
        let fits = |buttons, all, longest| fit_beside(360., 280., buttons, Words { all, longest });
        // “Join call” and “More”, in ordinary letters and in letters twice as large.
        assert!(fits(132., 220., 90.));
        assert!(!fits(232., 440., 180.));
        // A short one needs no more than it has.
        assert!(fits(232., 40., 40.));
        // “Call” and “More” leave a name two lines in letters twice as large. With them below, it
        // needs only one.
        assert!(!fits(144., 150., 80.));
        // In ordinary letters: a word that would be broken, and a title that would be cut off.
        assert!(!fits(100., 200., 190.));
        assert!(!fits(100., 330., 90.));
    }
}
