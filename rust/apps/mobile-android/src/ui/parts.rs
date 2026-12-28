//! What several screens have: a line that says something, the buttons, and the names that are
//! offered while someone types.

use std::cell::RefCell;

use aulora_screens::{naming::Offer, text, view};
use aulora_tokens::Palette;
use aulora_ui_android::{Host, widgets::*};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use crate::android::*;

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

/// The buttons of a screen. They can change while it is open, and whoever is there keeps the
/// focus and the keyboard.
pub struct Buttons {
    bar: Global<LinearLayout<'static>>,
    number: jint,
    /// The number of the first. The others follow in their order.
    first: jint,
    shown: RefCell<Vec<view::Button>>,
    views: RefCell<Vec<Global<Button<'static>>>>,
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
        })
    }

    pub fn show(&self, env: &mut Env, host: &Host, new: &[view::Button]) -> Result<()> {
        if *self.shown.borrow() == new {
            return Ok(());
        }
        let old = self.shown.replace(new.to_vec());
        let looks = |buttons: &[view::Button]| {
            let looks = buttons.iter().map(|button| (button.main, button.is_danger));
            looks.collect::<Vec<_>>()
        };
        if looks(&old) == looks(new) {
            for ((view, old), new) in self.views.borrow().iter().zip(&old).zip(new) {
                if old.label != new.label {
                    set_text(env, view.as_ref(), &new.label)?;
                }
            }
            return Ok(());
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
            if button.is_danger {
                let text: &TextView = built.as_ref();
                text.set_text_color(env, argb(style.palette.danger))?;
            }
            add(env, &self.bar, &built, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
            let built = env.new_global_ref(&built)?;
            self.views.borrow_mut().push(built);
        }
        Ok(())
    }

    /// What a tap on the control with this number does, if it is one of them.
    pub fn action(&self, id: jint) -> Option<view::Action> {
        let at = usize::try_from(id - self.first).ok()?;
        let shown = self.shown.borrow();
        shown.get(at).map(|button| button.action.clone())
    }

    /// Whether they wait for something. Nobody should have to wait for a way out.
    pub fn wait(&self, env: &mut Env, waits: bool) -> Result<()> {
        for (button, view) in self.shown.borrow().iter().zip(self.views.borrow().iter()) {
            let view: &View = view.as_ref();
            view.set_enabled(env, !waits || button.action == view::Action::Back)?;
        }
        Ok(())
    }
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
