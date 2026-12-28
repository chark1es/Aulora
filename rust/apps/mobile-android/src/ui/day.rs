//! A day of a card, in the calendar of Android.

use std::rc::Rc;

use aulora_screens::view::{self, Action, Typed};
use aulora_ui_android::{Base, Host, Screen, widgets::*};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::FIRST_BUTTON;
use crate::{android::*, app::App};

pub struct Day {
    app: Rc<App>,
    base: Base,
    calendar: Global<DatePicker<'static>>,
}

/// `2026-12-28` as Android counts, whose first month is zero.
fn parts(day: &str) -> Option<(jint, jint, jint)> {
    let mut parts = day.splitn(3, '-').map(str::parse::<jint>);
    let mut next = || parts.next()?.ok();
    let (year, month, day) = (next()?, next()?, next()?);
    Some((year, month - 1, day))
}

fn written((year, month, day): (jint, jint, jint)) -> String {
    format!("{year:04}-{:02}-{day:02}", month + 1)
}

impl Day {
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        first: &str,
        number: jint,
    ) -> Result<Self> {
        let heading = Heading {
            title: &view.shape.title,
            note: None,
            goes_back: view.shape.goes_back,
        };
        let frame = Frame::new(env, host, number, &heading, host.style.palette.bg)?;
        let context: &Context = host.activity.as_ref();
        let done = host
            .style
            .button(env, context, FIRST_BUTTON, "Done", None, &frame.click)?;
        add(env, &frame.header, &done, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let calendar = DatePicker::new(env, context)?;
        if let Some((year, month, day)) = parts(first) {
            calendar.update_date(env, year, month, day)?;
        }
        // It is higher than a phone that lies on its side.
        let scroll = ScrollView::new(env, context)?;
        let layout = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
        let group: &ViewGroup = scroll.as_ref();
        let child: &View = calendar.as_ref();
        group.add_view(env, child, &layout)?;
        add(env, &frame.root, &scroll, MATCH_PARENT, 0, 1.)?;
        Ok(Self {
            app,
            calendar: env.new_global_ref(&calendar)?,
            base: Base::new(env, frame)?,
        })
    }
}

impl Screen for Day {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn base(&self) -> Option<&Base> {
        Some(&self.base)
    }

    fn line_pressed(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.open_call(env)
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.base.close(env, host)
    }

    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, _: &Host, id: jint, _: &View) -> Result<()> {
        if id != FIRST_BUTTON {
            return Ok(());
        }
        let calendar = &self.calendar;
        let day = (
            calendar.get_year(env)?,
            calendar.get_month(env)?,
            calendar.get_day_of_month(env)?,
        );
        self.app.choose_day(env, &written(day))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_goes_into_the_calendar_and_comes_back() {
        for day in ["2026-12-28", "2027-01-01"] {
            assert_eq!(written(parts(day).unwrap()), day);
        }
        assert_eq!(parts("2026-01-05"), Some((2026, 0, 5)));
        assert_eq!(parts("2026"), None);
    }
}
