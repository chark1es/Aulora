//! Calendar and Meetings. Both draw one server's schedule: Calendar a month
//! and the chosen day, Meetings a filtered agenda. Each view keeps its own
//! day, filter, new entry and scroll position.
use super::*;
use aulora_schedule::{Date, Entry, EntryId, Invalid, Kind, New, Schedule, TODAY};
use std::cell::{Cell, RefCell};

#[cfg(test)]
mod tests;

/// From here the chosen day sits beside the month instead of below it.
const WIDE: f32 = t::space(160);
const SIDE: f32 = t::space(72);
/// A narrower day shows a dot for each entry, not its title.
const TITLED_DAY: f32 = t::space(24);
const AGENDA_MAX: f32 = t::space(180);
pub(super) const LENGTHS: [(&str, Option<u16>); 4] = [
    ("30 min", Some(30)),
    ("1 h", Some(60)),
    ("2 h", Some(120)),
    ("All day", None),
];

pub(super) struct View {
    /// The chosen day. The month on screen is always the one it is in.
    pub(super) day: Date,
    /// The entry whose details are open.
    pub(super) open: Option<EntryId>,
    pub(super) past: bool,
    filter: Entity<input::TextInput>,
    title: Entity<input::TextInput>,
    place: Entity<input::TextInput>,
    start: Entity<input::TextInput>,
    /// The new entry form is open. Closing it keeps the text.
    pub(super) adding: bool,
    /// Index into [`LENGTHS`].
    pub(super) length: usize,
    /// A new Calendar entry is also a meeting.
    pub(super) meeting: bool,
    /// After adding, the form offers the same time, duration and kind again.
    /// Only departures from those defaults represent an unfinished change.
    pub(super) defaults: (SharedString, usize, bool),
    error: Option<Invalid>,
    opener: FocusHandle,
    form: FocusHandle,
    grid: FocusHandle,
    rows: RefCell<HashMap<EntryId, FocusHandle>>,
    scroll: ScrollHandle,
    /// The agenda part last scrolled to for the keyboard, and whether its
    /// details were open.
    revealed: Cell<Option<(usize, bool)>>,
    /// A new entry to scroll to, however it was added.
    reveal: Cell<Option<EntryId>>,
}

impl View {
    pub(super) fn new(tab: Tab, cx: &mut Context<Shell>) -> Self {
        let field = |cx: &mut Context<Shell>, id: &'static str, placeholder: &'static str| {
            let field = input::field(cx, id, placeholder);
            field.update(cx, |f, _| f.id = stable(tab, id));
            field
        };
        let filter = field(cx, "filter", "Filter meetings");
        cx.observe(&filter, |_, _, cx| cx.notify()).detach();
        let title = field(cx, "title", "Title");
        let place = field(cx, "place", "Place (optional)");
        let start = field(cx, "start", "Start time");
        start.update(cx, |f, cx| f.restore("9:00".into(), cx));
        for field in [&title, &start] {
            // Typing answers the complaint, so take it away.
            cx.observe(field, move |this, _, cx| {
                if let Some(view) = this.views.schedules.get_mut(&tab)
                    && view.error.take().is_some()
                {
                    cx.notify()
                }
            })
            .detach();
        }
        Self {
            day: TODAY,
            open: None,
            past: false,
            filter,
            title,
            place,
            start,
            adding: false,
            length: 0,
            meeting: false,
            defaults: ("9:00".into(), 0, false),
            error: None,
            opener: cx.focus_handle().tab_stop(true),
            form: cx.focus_handle(),
            grid: cx.focus_handle().tab_stop(true),
            rows: RefCell::default(),
            scroll: ScrollHandle::new(),
            revealed: Cell::default(),
            reveal: Cell::default(),
        }
    }

    /// The text fields, so that window shortcuts can leave a composition alone.
    pub(super) fn fields(&self) -> [&Entity<input::TextInput>; 4] {
        [&self.filter, &self.title, &self.place, &self.start]
    }

    fn options(&self, cx: &App) -> (SharedString, usize, bool) {
        (
            self.start.read(cx).content.clone(),
            self.length,
            self.meeting,
        )
    }

    fn composing(&self, cx: &App) -> bool {
        self.fields()
            .iter()
            .any(|field| field.read(cx).marked_range.is_some())
    }

    fn row(&self, id: EntryId, cx: &App) -> FocusHandle {
        self.rows
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }
}

fn stable(tab: Tab, name: impl std::fmt::Display) -> SharedString {
    format!("schedule.{}.{name}", tab.0).into()
}

fn inset_ring(colors: Colors) -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(0.), c(colors.focus).into())
            .spread_radius(px(2.))
            .inset(),
    ]
}

/// Announces its own text when that changes.
fn live(text: Div, id: &'static str, stable: SharedString, words: SharedString) -> Control {
    text.id(id)
        .stable(stable)
        .role(Role::Status)
        // UIA and AT-SPI use the label, VoiceOver uses the value.
        .aria_label(words.clone())
        .aria_value(words)
        .a11y_synthetic_children(|builder| {
            let node = builder.parent_node();
            node.set_live(accesskit::Live::Polite);
            #[cfg(test)]
            {
                mirror_id(node);
                node.set_role_description(format!("{:?}", node.live().unwrap()));
            }
        })
}

/// A button that stays pressed.
fn toggle(colors: Colors, id: &'static str, on: bool) -> Control {
    control(colors, id, id)
        .aria_toggled(on.into())
        .h(s(7))
        .px_2()
        .text_color(c(colors.text_muted))
        .hover(|x| x.bg(c(colors.surface_2)).text_color(c(colors.text)))
        .when(on, |x| {
            x.bg(c(colors.surface_3))
                .border_color(c(colors.control))
                .text_color(c(colors.text))
        })
        .child(label(id))
}

fn dot(colors: Colors, kind: Kind) -> Div {
    div()
        .flex_none()
        .size(d(6.))
        .rounded_full()
        .bg(c(match kind {
            Kind::Meeting => colors.secondary,
            Kind::Event => colors.accent,
            Kind::Deadline => colors.danger,
        }))
}

/// Every detail a row doesn't already show, one per line.
fn details(entry: &Entry, meetings: bool) -> Vec<String> {
    let mut lines = vec![];
    if let Some(span) = entry.span {
        lines.push(format!(
            "{} – {} ({})",
            span.start,
            span.end(),
            span.length()
        ));
    }
    if !meetings {
        lines.push(entry.kind.name().into());
    }
    if !entry.place.is_empty() {
        lines.push(entry.place.clone());
    }
    if !entry.notes.is_empty() {
        lines.push(entry.notes.into());
    }
    if entry.added {
        lines.push("Added by you".into());
    }
    lines
}

/// What every part of one drawn schedule reads.
struct Frame<'a> {
    tab: Tab,
    colors: Colors,
    view: &'a View,
    schedule: &'a Schedule,
    meetings: bool,
    width: f32,
}

impl Frame<'_> {
    fn field(&self, field: &Entity<input::TextInput>, w: &Window, cx: &App) -> Div {
        let colors = self.colors;
        let handle = field.focus_handle(cx);
        row()
            .min_w_0()
            .h(s(8))
            .px_2()
            .gap_2()
            .rounded(s(1))
            .bg(c(colors.surface_1))
            .text_color(c(colors.text))
            .border_1()
            .border_color(c(colors.control))
            .when(handle.is_focused(w), |x| x.shadow(ring(colors)))
            // Mouse only: the field in it takes the keyboard itself.
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                w.focus(&handle, cx);
                w.prevent_default();
            })
    }

    fn text(&self, field: &Entity<input::TextInput>, cx: &App) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .child(input::themed(field, self.colors, cx))
    }

    /// Steps through months. The label is the only place that names one.
    fn month_bar(&self, cx: &Context<Shell>) -> Div {
        let (tab, colors) = (self.tab, self.colors);
        let step = |name: &'static str, key: &str, glyph: &str, months: i32| {
            muted_button(colors, name, glyph)
                .stable(stable(tab, key))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(view) = this.views.schedules.get(&tab) else {
                        return;
                    };
                    let day = view.day.plus_months(months);
                    this.choose_day(tab, day, cx)
                }))
        };
        let month: SharedString = self.view.day.month_name().into();
        row()
            .flex_none()
            .gap_1()
            .child(step("Previous month", "previous", "left", -1))
            .child(step("Next month", "next", "right", 1))
            .child(
                live(label(month.clone()), "month", stable(tab, "month"), month)
                    .mx_1()
                    .font_weight(weight(Weight::Semibold)),
            )
            // Today is where this leads, so it goes away there and hands
            // focus to the month.
            .when(self.view.day != TODAY, |x| {
                x.child(
                    control(colors, "Today", "Today")
                        .stable(stable(tab, "today"))
                        .h(s(7))
                        .px_2()
                        .text_color(c(colors.text_muted))
                        .hover(|x| x.bg(c(colors.surface_3)).text_color(c(colors.text)))
                        .child(label("Today"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(view) = this.views.schedules.get(&tab) {
                                w.focus(&view.grid, cx);
                                this.choose_day(tab, TODAY, cx)
                            }
                        })),
                )
            })
    }

    fn toolbar(&self, w: &Window, cx: &Context<Shell>) -> Div {
        let (tab, colors, view) = (self.tab, self.colors, self.view);
        row()
            .h(s(12))
            .flex_none()
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(c(colors.border))
            .map(|x| {
                if self.meetings {
                    x.child(self.meeting_filter(w, cx)).child(
                        toggle(colors, "Past", view.past)
                            .stable(stable(tab, "past"))
                            .aria_label("Show past meetings")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(view) = this.views.schedules.get_mut(&tab) {
                                    view.past = !view.past;
                                    cx.notify()
                                }
                            })),
                    )
                } else {
                    x.child(self.month_bar(cx))
                }
            })
            .child(
                muted_button(
                    colors,
                    if self.meetings {
                        "Add a meeting"
                    } else {
                        "Add an entry"
                    },
                    if view.adding { "x" } else { "plus" },
                )
                .stable(stable(tab, "add"))
                .ml_auto()
                .aria_expanded(view.adding)
                .track_focus(&view.opener)
                .on_click(cx.listener(move |this, _, w, cx| this.toggle_schedule_form(tab, w, cx))),
            )
    }

    fn meeting_filter(&self, w: &Window, cx: &Context<Shell>) -> Div {
        let (tab, colors) = (self.tab, self.colors);
        let filter = &self.view.filter;
        self.field(filter, w, cx)
            .flex_1()
            .max_w(s(72))
            .child(icon(colors, "search"))
            .child(self.text(filter, cx))
            .when(!filter.read(cx).content.is_empty(), |x| {
                x.child(
                    muted_button(colors, "Clear filter", "x")
                        .stable(stable(tab, "clear"))
                        .size(s(6))
                        .mr(-s(1))
                        .on_click(
                            cx.listener(move |this, _, w, cx| {
                                this.clear_meeting_filter(tab, w, cx)
                            }),
                        ),
                )
            })
    }

    /// One Tab stop. Arrow keys move the chosen day.
    fn month(&self, tall: bool, titles: bool, w: &Window, cx: &Context<Shell>) -> Control {
        let colors = self.colors;
        let first = self.view.day.month_start();
        let next = first.plus_months(1);
        let weeks = (0..6)
            .map(|week| first.week_start().plus(week * 7))
            .take_while(|day| *day < next);
        let focused = self.view.grid.is_focused(w) && w.last_input_was_keyboard();
        col()
            .id("days")
            .stable(stable(self.tab, "days"))
            .track_focus(&self.view.grid)
            .role(Role::Grid)
            .aria_label(first.month_name())
            .p_2()
            .child(row().h(s(6)).flex_none().children(
                ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].map(|day| {
                    tiny(day)
                        .flex_1()
                        .text_center()
                        .text_color(c(colors.text_muted))
                }),
            ))
            .children(weeks.enumerate().map(|(week, sunday)| {
                row()
                    .id(("week", week))
                    .role(Role::Row)
                    .items_stretch()
                    .map(|x| {
                        if tall {
                            x.flex_1().min_h(s(9))
                        } else {
                            x.flex_none().h(s(9))
                        }
                    })
                    .when(tall, |x| x.border_t_1().border_color(c(colors.border)))
                    .children((0..7).map(|i| {
                        let day = sunday.plus(i);
                        let outside = day < first || day >= next;
                        self.day(day, outside, titles, focused, cx)
                    }))
            }))
    }

    fn day(
        &self,
        day: Date,
        outside: bool,
        titles: bool,
        focused: bool,
        cx: &Context<Shell>,
    ) -> Control {
        let (tab, colors) = (self.tab, self.colors);
        let chosen = day == self.view.day;
        let entries = self.schedule.on(day);
        let mut name = day.to_string();
        if day == TODAY {
            name.push_str(", today");
        }
        match entries.len() {
            0 => {}
            1 => name.push_str(", 1 entry"),
            n => name.push_str(&format!(", {n} entries")),
        }
        // Days around the month never share a number with each other.
        let month = if outside { "day.outside" } else { "day" };
        let id = stable(tab, format_args!("{month}.{}", day.day()));
        col()
            .id(id.clone())
            .stable(id)
            .role(Role::GridCell)
            .aria_label(name)
            .aria_selected(chosen)
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .p(px(2.))
            .gap(px(2.))
            .rounded(s(1))
            .cursor_pointer()
            .when(!chosen, |x| x.hover(|x| x.bg(c(colors.surface_2))))
            .when(chosen, |x| {
                x.bg(c(colors.surface_3))
                    .aria_active_descendant()
                    .when(focused, |x| x.shadow(inset_ring(colors)))
            })
            .child(
                tiny(day.day().to_string())
                    .flex_none()
                    .size(s(5))
                    .rounded_full()
                    .text_center()
                    .when(outside, |x| x.text_color(c(colors.text_muted)))
                    .when(day == TODAY, |x| {
                        x.bg(c(colors.accent))
                            .text_color(c(colors.on_accent))
                            .font_weight(weight(Weight::Bold))
                    }),
            )
            .when(!titles, |x| {
                x.child(
                    row()
                        .gap(px(2.))
                        .children(entries.iter().take(4).map(|e| dot(colors, e.kind))),
                )
            })
            .when(titles, |x| {
                // Two lines fit the shortest window. Name one entry and count
                // the rest when there are more.
                let named = if entries.len() > 2 { 1 } else { 2 };
                x.children(entries.iter().take(named).map(|e| {
                    row()
                        .w_full()
                        .px_1()
                        .gap_1()
                        .child(dot(colors, e.kind))
                        .child(tiny(e.title.clone()).min_w_0().truncate().line_height(s(4)))
                }))
                .when(entries.len() > named, |x| {
                    x.child(
                        tiny(format!("{} more", entries.len() - named))
                            .line_height(s(4))
                            .text_color(c(colors.text_muted)),
                    )
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| this.choose_day(tab, day, cx)))
    }

    fn day_heading(&self, day: Date) -> Control {
        let mut name = day.to_string();
        if day == TODAY {
            name.push_str(" · Today");
        }
        label(name.clone())
            .id(name.clone())
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(name)
            .flex_none()
            .px_2()
            .py_1()
            .font_weight(weight(Weight::Semibold))
    }

    fn entry(&self, entry: &Entry, cx: &Context<Shell>) -> Control {
        let (tab, colors, id) = (self.tab, self.colors, entry.id);
        let open = self.view.open == Some(id);
        let time = entry
            .span
            .map_or("All day".into(), |span| span.start.to_string());
        let mut name = format!("{}, {}, {time}", entry.title, entry.date);
        if !self.meetings {
            name = format!("{name}, {}", entry.kind.name());
        }
        col()
            .id(("entry", id.0))
            .flex_none()
            .w_full()
            .max_w(d(AGENDA_MAX))
            .child(
                control(colors, "entry", name)
                    .stable(stable(tab, format_args!("entry.{}", id.0)))
                    .track_focus(&self.view.row(id, cx))
                    .aria_expanded(open)
                    .focus_visible(|x| x.shadow(inset_ring(colors)))
                    .w_full()
                    .min_h(s(9))
                    .px_2()
                    .py_1()
                    .gap_3()
                    .justify_start()
                    .hover(|x| x.bg(c(colors.surface_2)))
                    .child(
                        tiny(time)
                            .flex_none()
                            .w(s(12))
                            .text_color(c(colors.text_muted)),
                    )
                    .when(!self.meetings, |x| x.child(dot(colors, entry.kind)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(!open, |x| x.truncate())
                            .child(entry.title.clone()),
                    )
                    .child(
                        icon(colors, if open { "down" } else { "right" })
                            .size(s(3))
                            .text_color(c(colors.text_muted)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(view) = this.views.schedules.get_mut(&tab) {
                            view.open = (view.open != Some(id)).then_some(id);
                            cx.notify()
                        }
                    })),
            )
            .when(open, |x| x.child(self.details(entry)))
    }

    fn details(&self, entry: &Entry) -> Control {
        let (tab, colors) = (self.tab, self.colors);
        let lines = details(entry, self.meetings);
        let mut words = lines.join("; ");
        if !entry.people.is_empty() {
            words = format!("{words}; {}", entry.people.join(", "));
        }
        col()
            .id("details")
            .stable(stable(tab, "details"))
            .role(Role::Group)
            .aria_label(words)
            // Lines up with the title: the row's inset, time and gap.
            .pl(s(17))
            .pr_2()
            .pb_3()
            .gap_1()
            .text_color(c(colors.text_muted))
            .children(lines.into_iter().map(|line| div().w_full().child(line)))
            .when(!entry.people.is_empty(), |x| {
                x.child(
                    row()
                        .flex_wrap()
                        .gap_x_3()
                        .gap_y_1()
                        .children(entry.people.iter().map(|person| {
                            row()
                                .gap_1()
                                .children(
                                    chat::PEOPLE
                                        .iter()
                                        .find(|(_, name)| name == person)
                                        .map(|(image, _)| avatar(image, 5)),
                                )
                                .child(label(*person))
                        })),
                )
            })
    }

    fn form(&self, w: &Window, cx: &Context<Shell>) -> Control {
        let (tab, colors, view) = (self.tab, self.colors, self.view);
        let timed = LENGTHS[view.length].1.is_some();
        col()
            .id("form")
            .stable(stable(tab, "form"))
            .track_focus(&view.form)
            .role(Role::Form)
            .aria_label(if self.meetings {
                "New meeting"
            } else {
                "New entry"
            })
            .flex_none()
            .w_full()
            .max_w(s(90))
            .gap_2()
            .p_2()
            .mb_2()
            .rounded(s(2))
            .border_1()
            .border_color(c(colors.border))
            .bg(c(colors.surface_1))
            .child(
                self.field(&view.title, w, cx)
                    .child(self.text(&view.title, cx)),
            )
            .child(
                self.field(&view.place, w, cx)
                    .child(self.text(&view.place, cx)),
            )
            // Calendar's own month already picks the day.
            .when(self.meetings, |x| {
                x.child(self.month_bar(cx))
                    .child(self.month(false, false, w, cx).p_0())
            })
            .child(self.lengths(cx))
            .when(timed, |x| {
                x.child(
                    row()
                        .gap_2()
                        .child(label("Starts").text_color(c(colors.text_muted)))
                        .child(
                            self.field(&view.start, w, cx)
                                .w(s(24))
                                .child(self.text(&view.start, cx)),
                        ),
                )
            })
            .when(!self.meetings, |x| x.child(self.meeting_box(cx)))
            .when_some(view.error, |x, error| {
                let words = match error {
                    Invalid::Title => "Add a title",
                    Invalid::Start => "Enter a time such as 9:30 or 2 pm",
                    Invalid::Midnight => "It has to end by midnight",
                };
                x.child(
                    live(
                        div().child(words),
                        "error",
                        stable(tab, "error"),
                        words.into(),
                    )
                    .text_color(c(colors.danger)),
                )
            })
            .child(
                row()
                    .gap_2()
                    .child(
                        tiny("This session only. Nobody is invited.")
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .line_height(s(4))
                            .text_color(c(colors.text_muted)),
                    )
                    .child(
                        control(colors, "save", "Add")
                            .stable(stable(tab, "save"))
                            .h(s(8))
                            .px_3()
                            .bg(c(colors.accent))
                            .text_color(c(colors.on_accent))
                            .font_weight(weight(Weight::Semibold))
                            .child(label("Add"))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.add_schedule_entry(tab, w, cx)
                            })),
                    ),
            )
    }

    fn lengths(&self, cx: &Context<Shell>) -> Control {
        let (tab, colors) = (self.tab, self.colors);
        row()
            .id("length")
            .stable(stable(tab, "length"))
            .role(Role::Group)
            .aria_label("Length")
            .flex_wrap()
            .gap_1()
            .children(LENGTHS.into_iter().enumerate().map(|(i, (name, _))| {
                toggle(colors, name, i == self.view.length)
                    .stable(stable(tab, format_args!("length.{i}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(view) = this.views.schedules.get_mut(&tab) {
                            view.length = i;
                            view.error = view.error.filter(|e| *e == Invalid::Title);
                            cx.notify()
                        }
                    }))
            }))
    }

    fn meeting_box(&self, cx: &Context<Shell>) -> Control {
        let (tab, colors, on) = (self.tab, self.colors, self.view.meeting);
        control(colors, "meeting", "Show in Meetings")
            .stable(stable(tab, "meeting"))
            .role(Role::CheckBox)
            .aria_toggled(on.into())
            .h(s(7))
            .gap_2()
            .justify_start()
            .child(
                row()
                    .justify_center()
                    .size(s(4))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(c(colors.control))
                    .when(on, |x| {
                        x.bg(c(colors.accent)).border_color(c(colors.accent)).child(
                            icon(colors, "check")
                                .size(s(3))
                                .text_color(c(colors.on_accent)),
                        )
                    }),
            )
            .child(label("Show in Meetings"))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(view) = this.views.schedules.get_mut(&tab) {
                    view.meeting = !view.meeting;
                    cx.notify()
                }
            }))
    }

    fn empty(&self, query: &str) -> Control {
        let words = if !self.meetings {
            "Nothing scheduled"
        } else if query.trim().is_empty() {
            "No upcoming meetings"
        } else {
            "No meetings match"
        };
        live(
            label(words),
            "empty",
            stable(self.tab, "empty"),
            words.into(),
        )
        .flex_none()
        .px_2()
        .py_1()
        .text_color(c(self.colors.text_muted))
    }

    /// The chosen day in Calendar, and every matching meeting in Meetings.
    /// The form opens in place, below the day it is for.
    fn agenda(&self, w: &Window, cx: &Context<Shell>) -> Control {
        let view = self.view;
        let query = &view.filter.read(cx).content;
        let entries: Vec<&Entry> = if self.meetings {
            self.schedule.meetings(query, view.past).collect()
        } else {
            self.schedule.on(view.day).iter().collect()
        };
        // A press must not scroll the row away from under the pointer, so
        // only keyboard focus is followed.
        let keyboard = w.last_input_was_keyboard();
        let mut focus = None;
        let mut parts: Vec<AnyElement> = vec![];
        let mut day = None;
        if !self.meetings {
            day = Some(view.day);
            parts.push(self.day_heading(view.day).into_any_element());
        }
        if view.adding {
            if keyboard && view.form.contains_focused(w, cx) {
                focus = Some((parts.len(), true));
            }
            parts.push(self.form(w, cx).into_any_element());
        } else if entries.is_empty() {
            parts.push(self.empty(query).into_any_element());
        }
        for entry in entries {
            if day != Some(entry.date) {
                day = Some(entry.date);
                parts.push(self.day_heading(entry.date).mt_2().into_any_element());
            }
            if keyboard && view.row(entry.id, cx).is_focused(w) {
                focus = Some((parts.len(), view.open == Some(entry.id)));
            }
            if view.reveal.get() == Some(entry.id) {
                view.reveal.set(None);
                view.scroll.scroll_to_item(parts.len());
            }
            parts.push(self.entry(entry, cx).into_any_element());
        }
        if focus != view.revealed.replace(focus)
            && let Some((index, _)) = focus
        {
            view.scroll.scroll_to_item(index);
        }
        col()
            .id("agenda")
            .stable(stable(self.tab, "agenda"))
            .role(Role::Group)
            .aria_label(if self.meetings {
                "Meetings by day"
            } else {
                "Chosen day"
            })
            .p_2()
            .overflow_y_scroll()
            .track_scroll(&view.scroll)
            .children(parts)
    }

    fn body(&self, w: &Window, cx: &Context<Shell>) -> Div {
        let colors = self.colors;
        let agenda = self.agenda(w, cx).min_h_0();
        if self.meetings {
            return col().flex_1().min_h_0().child(agenda.flex_1());
        }
        if self.width < WIDE {
            return col()
                .flex_1()
                .min_h_0()
                .child(self.month(false, false, w, cx).flex_none())
                .child(agenda.flex_1().border_t_1().border_color(c(colors.border)));
        }
        let titles = (self.width - SIDE) / 7. >= TITLED_DAY;
        row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(self.month(true, titles, w, cx).flex_1().min_w_0())
            .child(
                agenda
                    .flex_none()
                    .w(d(SIDE))
                    .border_l_1()
                    .border_color(c(colors.border)),
            )
    }
}

impl Shell {
    pub(super) fn schedule(&self, tab: Tab, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let route = self.views.routes[&tab];
        let frame = Frame {
            tab,
            colors,
            view: &self.views.schedules[&tab],
            schedule: &self.schedules.read(cx)[self.server],
            meetings: route == MEETINGS,
            width,
        };
        col().flex_1().min_h_0().child(
            col()
                .id("schedule")
                .stable(format!("preview.{}", tab.0))
                .track_focus(&self.views.previews[&tab])
                .role(Role::Article)
                .aria_label(navigation::title(route))
                .flex_1()
                .min_h_0()
                .bg(c(colors.chat))
                .focus_visible(|x| x.shadow(inset_ring(colors)))
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                    if this.schedule_key(tab, &e.keystroke, w, cx) {
                        cx.stop_propagation()
                    }
                }))
                .child(frame.toolbar(w, cx))
                .child(frame.body(w, cx)),
        )
    }

    fn schedule_key(
        &mut self,
        tab: Tab,
        stroke: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.views.schedules.get(&tab) else {
            return false;
        };
        if view.composing(cx) {
            return false;
        }
        let key = stroke.key.as_str();
        if stroke.modifiers != Modifiers::default() {
            return false;
        }
        if view.grid.is_focused(w) {
            let day = view.day;
            let next = match key {
                "left" => Some(day.plus(-1)),
                "right" => Some(day.plus(1)),
                "up" => Some(day.plus(-7)),
                "down" => Some(day.plus(7)),
                "home" => Some(day.week_start()),
                "end" => Some(day.week_start().plus(6)),
                "pageup" => Some(day.plus_months(-1)),
                "pagedown" => Some(day.plus_months(1)),
                _ => None,
            };
            if let Some(next) = next {
                self.choose_day(tab, next, cx);
                return true;
            }
        }
        let typing = [&view.title, &view.place, &view.start]
            .iter()
            .any(|field| field.focus_handle(cx).is_focused(w));
        let filtering =
            view.filter.focus_handle(cx).is_focused(w) && !view.filter.read(cx).content.is_empty();
        match key {
            "enter" if typing => self.add_schedule_entry(tab, w, cx),
            "escape" if view.adding && view.form.contains_focused(w, cx) => {
                self.toggle_schedule_form(tab, w, cx)
            }
            "escape" if filtering => self.clear_meeting_filter(tab, w, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn reveal_schedule_entry(
        &mut self,
        tab: Tab,
        id: EntryId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.schedules.read(cx)[self.server].entry(id) else {
            return;
        };
        let date = entry.date;
        let Some(view) = self.views.schedules.get(&tab) else {
            return;
        };
        let tab = if self.views.routes[&tab] == MEETINGS {
            if !entry.matches(&view.filter.read(cx).content) {
                view.filter.update(cx, |f, cx| f.reset(w, cx));
            }
            tab
        } else if date != view.day
            && (view.adding
                || view.options(cx) != view.defaults
                || !view.title.read(cx).content.is_empty()
                || !view.place.read(cx).content.is_empty())
        {
            // The form keeps its draft when closed, including the day.
            self.visit(CALENDAR, false, true, false, w, cx);
            self.workspace.current().active()
        } else {
            tab
        };
        let Some(view) = self.views.schedules.get_mut(&tab) else {
            return;
        };
        if self.views.routes[&tab] == MEETINGS {
            view.past |= date < TODAY;
        } else {
            view.day = date;
        }
        view.open = Some(id);
        view.reveal.set(Some(id));
        w.focus(&view.row(id, cx), cx);
        cx.notify();
    }

    fn choose_day(&mut self, tab: Tab, day: Date, cx: &mut Context<Self>) {
        if let Some(view) = self.views.schedules.get_mut(&tab)
            && view.day != day
        {
            view.day = day;
            if self.views.routes[&tab] != MEETINGS {
                view.scroll.set_offset(Point::default());
            }
            cx.notify()
        }
    }

    fn clear_meeting_filter(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.views.schedules.get(&tab) else {
            return;
        };
        let filter = view.filter.clone();
        filter.update(cx, |f, cx| f.reset(w, cx));
        w.focus(&filter.focus_handle(cx), cx);
    }

    fn toggle_schedule_form(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.views.schedules.get_mut(&tab) else {
            return;
        };
        view.adding = !view.adding;
        view.error = None;
        if view.adding {
            view.scroll.set_offset(Point::default());
            w.focus(&view.title.focus_handle(cx), cx);
        } else {
            w.focus(&view.opener, cx);
        }
        cx.notify()
    }

    /// Adds the typed entry to the shared schedule, then shows it here.
    fn add_schedule_entry(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.views.schedules.get_mut(&tab) else {
            return;
        };
        if view.composing(cx) {
            return;
        }
        let meetings = self.views.routes[&tab] == MEETINGS;
        let text = |field: &Entity<input::TextInput>| field.read(cx).content.clone();
        let (title, place, start) = (text(&view.title), text(&view.place), text(&view.start));
        let new = New {
            kind: if meetings || view.meeting {
                Kind::Meeting
            } else {
                Kind::Event
            },
            title: &title,
            place: &place,
            date: view.day,
            start: &start,
            minutes: LENGTHS[view.length].1,
        };
        let server = self.server;
        let added = self.schedules.update(cx, |schedules, cx| {
            let added = schedules[server].add(new);
            if added.is_ok() {
                cx.notify()
            }
            added
        });
        let id = match added {
            Ok(id) => id,
            Err(error) => {
                let field = if error == Invalid::Title {
                    &view.title
                } else {
                    &view.start
                };
                w.focus(&field.focus_handle(cx), cx);
                view.error = Some(error);
                return cx.notify();
            }
        };
        view.adding = false;
        view.defaults = view.options(cx);
        view.error = None;
        view.open = Some(id);
        view.reveal.set(Some(id));
        if meetings {
            // Don't let a filter hide the new meeting. It would look lost.
            view.past |= view.day < TODAY;
            let entry = self.schedules.read(cx)[server].entry(id);
            if !entry.is_some_and(|e| e.matches(&view.filter.read(cx).content)) {
                view.filter.update(cx, |f, cx| f.reset(w, cx));
            }
        }
        for field in [&view.title, &view.place] {
            field.update(cx, |f, cx| f.reset(w, cx));
        }
        w.focus(&view.row(id, cx), cx);
        self.speak("Entry added", cx);
    }
}
