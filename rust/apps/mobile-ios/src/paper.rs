//! A screen on which someone writes a text that stays, such as a note or the title of a card:
//! its fields, its buttons, and rows below them. Others can change the same text meanwhile.
//! `aulora-screens` puts both together, and says when a field needs another text.
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use aulora_screens::aim;
use aulora_screens::input::Fill;
use aulora_screens::naming::Offer;
use aulora_screens::paper::{self, FORMATS, Format, Page, Paper, Typing};
use aulora_screens::view::{Action, Button, Row, Typed, View};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::{action, weakly};
use aulora_ui_uikit::theme::{color, font, label, string};
use aulora_ui_uikit::{input, speech, turn};
use block2::StackBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSIndexPath, NSIndexSet, NSInteger, NSPoint, NSRange, NSRect, NSSize, NSString,
    ns_string,
};
use objc2_ui_kit::{
    NSIndexPathUIKitAdditions, NSLayoutConstraint, NSObjectUIAccessibility, UIButton, UIButtonType,
    UIContentSizeCategoryAdjusting, UIContextMenuConfiguration, UIFontTextStyleBody,
    UIFontTextStyleSubheadline, UIKeyboardType, UILabel, UILayoutConstraintAxis, UIReturnKeyType,
    UIScrollView, UIScrollViewContentInsetAdjustmentBehavior, UIScrollViewDelegate, UIStackView,
    UITableView, UITableViewCell, UITableViewCellSelectionStyle, UITableViewController,
    UITableViewDataSource, UITableViewDelegate, UITableViewRowAnimation, UITableViewStyle,
    UITextView, UITextViewDelegate, UITraitCollection, UIView,
};

use crate::app;
use crate::form;
use crate::list;
use crate::screen::{self, Place};
use crate::talk::{Line, names};
use crate::touches::{self, Aimed, Instead, Touches};

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
/// The fields and the buttons are one cell, which the table never takes away. The rows follow.
const FIELDS: NSInteger = 0;
const ROWS: NSInteger = 1;
/// A text with more UTF-16 units than this always scrolls by itself, in the room there is. UIKit
/// then only lays out what is in view. Otherwise it would lay out all of it with every letter,
/// which takes a quarter of a second in a note of 500 paragraphs.
const LONG: usize = 2_000;
/// It stops with fewer than these, so that nobody who writes around the border meets both.
const SHORT: usize = 1_500;

struct Field {
    text: Retained<UITextView>,
    state: Retained<UILabel>,
    theirs: Line,
    /// Names for what someone is typing, in one line that scrolls sideways.
    names: Retained<UIScrollView>,
    names_row: Retained<UIStackView>,
    offers: RefCell<Vec<Offer>>,
    is_long: bool,
    /// Whether the buttons for Markdown are above the keyboard.
    has_marks: Cell<bool>,
    /// How high it was at the last look.
    height: Cell<f64>,
    /// Whether it scrolls by itself, and how high it is then.
    scrolls: Cell<bool>,
    room: Retained<NSLayoutConstraint>,
    /// It has another text, and UIKit was too busy to forget what was changed in the old one.
    remembers: Cell<bool>,
}

struct Parts {
    status: Line,
    fields: Vec<Field>,
    bar: Retained<UIStackView>,
    buttons: RefCell<Vec<(Button, Retained<UIButton>)>>,
}

impl Parts {
    /// Everything that is there now, from the top down.
    fn in_view(&self) -> Vec<&UIView> {
        let status: &UIView = &self.status.frame;
        let mut all = vec![status];
        for field in &self.fields {
            let own: [&UIView; 4] = [&field.text, &field.names, &field.state, &field.theirs.frame];
            all.extend(own);
        }
        all.push(&self.bar);
        all.retain(|part| !part.isHidden());
        all
    }
}

pub struct PageIvars {
    account: u64,
    paper: Paper,
    place: Place,
    /// Never borrowed across a call to UIKit, like the next one.
    view: RefCell<View>,
    /// The first row. What someone writes in is in it, as soon as that is there.
    fields: OnceCell<Retained<UITableViewCell>>,
    /// Built again only if it has other fields, such as when the text came late.
    parts: RefCell<Option<Rc<Parts>>>,
    /// Whether the keyboard was in the middle of a word when a field was reported last.
    composes: Cell<bool>,
    /// Whether it has been on the screen.
    was_seen: Cell<bool>,
    /// Whether the keyboard came by itself. It does that once, and not again when someone comes
    /// back.
    has_begun: Cell<bool>,
    /// How much of the page is in view, at the last look.
    seen: Cell<f64>,
    /// Once the table is there.
    touches: OnceCell<Touches>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UITableViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraPage"]
    #[ivars = PageIvars]
    pub struct PageScreen;

    impl PageScreen {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            if let Some(table) = self.tableView() {
                table.setBackgroundColor(Some(&color(|p| p.surface_1)));
                table.setSeparatorColor(Some(&color(|p| p.border)));
                list::register(&table);
                let touches = Touches::on(self, &table, self.mtm());
                let _ = self.ivars().touches.set(touches);
            }
            self.has_rows();
            self.refresh();
        }

        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            let ivars = self.ivars();
            ivars.was_seen.set(true);
            if let Some(page) = app::page(ivars.account, &ivars.paper) {
                self.begin(&page);
            }
        }

        /// The phone was turned, or the text size is another.
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            if let Some(parts) = self.parts() {
                for field in parts.fields.iter().filter(|own| !own.scrolls.get()) {
                    field.height.set(field.wanted());
                }
            }
            // This also runs while someone scrolls.
            let seen = self.seen();
            if self.ivars().seen.replace(seen) != seen {
                turn::wake(app::draw);
            }
        }

        /// Light or dark, among others. The pictures of people are drawn for one of them.
        #[unsafe(method(traitCollectionDidChange:))]
        fn looks_changed(&self, old: Option<&UITraitCollection>) {
            // SAFETY: matches UITraitEnvironment's declaration, with the argument that came.
            let _: () = unsafe { msg_send![super(self), traitCollectionDidChange: old] };
            if let Some(table) = self.tableView() {
                list::repaint(&table);
            }
        }
    }

    unsafe impl NSObjectProtocol for PageScreen {}
    unsafe impl UIScrollViewDelegate for PageScreen {
        /// The keyboard came or went, or the phone was turned. This can be in the middle of
        /// UIKit's own work, so the fields get their new height soon.
        #[unsafe(method(scrollViewDidChangeAdjustedContentInset:))]
        fn room_changed(&self, scrolls: &UIScrollView) {
            if self.is_table(scrolls) {
                turn::wake(app::draw);
            }
        }

        #[unsafe(method(scrollViewWillBeginDragging:))]
        fn scrolls(&self, what: &UIScrollView) {
            self.has_gone(what);
        }

        #[unsafe(method(scrollViewDidEndDragging:willDecelerate:))]
        fn let_go(&self, what: &UIScrollView, _: bool) {
            self.has_gone(what);
        }

        #[unsafe(method(scrollViewDidEndDecelerating:))]
        fn rests(&self, what: &UIScrollView) {
            self.has_gone(what);
        }
    }

    unsafe impl UITextViewDelegate for PageScreen {
        #[unsafe(method(textViewDidChange:))]
        fn typed(&self, text: &UITextView) {
            let Some(at) = self.at(text) else { return };
            self.fit(false);
            let ivars = self.ivars();
            let typing = typing(text);
            ivars.composes.set(typing.is_composing);
            app::wrote_page((ivars.account, &ivars.paper, at), typing);
            self.follow(text);
        }

        #[unsafe(method(textViewDidChangeSelection:))]
        fn moved(&self, text: &UITextView) {
            // A word can end as it is. Then UIKit says nothing of another text.
            if self.ivars().composes.get()
                && !input::is_composing(text)
                && let Some(at) = self.at(text)
            {
                let ivars = self.ivars();
                ivars.composes.set(false);
                // This can be in the middle of drawing.
                app::filled_page((ivars.account, &ivars.paper, at), typing(text));
                return turn::wake(app::draw);
            }
            if let Some((at, chosen)) = self.at(text).zip(input::chosen(text)) {
                let ivars = self.ivars();
                app::chose((ivars.account, &ivars.paper, at), chosen);
            }
        }

        /// In a field of one line, the last key goes on instead.
        #[unsafe(method(textView:shouldChangeTextInRange:replacementText:))]
        fn may_change(&self, text: &UITextView, _: NSRange, new: &NSString) -> bool {
            !(new.isEqualToString(ns_string!("\n")) && self.goes_on(text))
        }
    }

    unsafe impl UITableViewDataSource for PageScreen {
        #[unsafe(method(numberOfSectionsInTableView:))]
        fn sections(&self, _: &UITableView) -> NSInteger {
            2
        }

        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn rows(&self, _: &UITableView, section: NSInteger) -> NSInteger {
            let count = if section == FIELDS {
                1
            } else {
                self.ivars().view.borrow().rows.len()
            };
            count as NSInteger
        }

        #[unsafe(method_id(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
            self.cell_at(table, path)
        }
    }

    unsafe impl UITableViewDelegate for PageScreen {
        /// UIKit makes a cell before it is in view, and what it waited for can have come since.
        #[unsafe(method(tableView:willDisplayCell:forRowAtIndexPath:))]
        fn appears(&self, _: &UITableView, cell: &UITableViewCell, path: &NSIndexPath) {
            if cell.tag() == 1
                && let Some(row) = self.row(path)
            {
                list::fill(cell, &row, self.mtm());
            }
        }

        #[unsafe(method_id(tableView:contextMenuConfigurationForRowAtIndexPath:point:))]
        fn held(
            &self,
            _: &UITableView,
            path: &NSIndexPath,
            _: NSPoint,
        ) -> Option<Retained<UIContextMenuConfiguration>> {
            let more = self.row(path).and_then(|row| row.more);
            if let Some(more) = touches::more(more) {
                app::act(&more, &Typed::default());
            }
            None
        }

        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn selected(&self, table: &UITableView, path: &NSIndexPath) {
            table.deselectRowAtIndexPath_animated(path, true);
            let tap = self.row(path).and_then(|row| row.tap);
            if let Some(action) = touches::tap(tap.map(|(action, _)| action)) {
                app::act(&action, &Typed::default());
            }
        }
    }
);

fn symbol(format: Format) -> &'static str {
    match format {
        Format::Bold => "bold",
        Format::Italic => "italic",
        Format::Heading => "textformat.size",
        Format::List => "list.bullet",
        Format::Ticks => "checklist",
        Format::Quote => "text.quote",
        Format::Code => "chevron.left.forwardslash.chevron.right",
        Format::Numbers => "list.number",
        Format::Link => "link",
    }
}

/// What a field has now. A word that is still being composed counts too.
fn typing(text: &UITextView) -> Typing {
    let words = text.text();
    let end = words.len_utf16();
    Typing {
        text: words.to_string(),
        chosen: input::chosen(text).unwrap_or(end..end),
        is_composing: input::is_composing(text),
    }
}

impl Field {
    fn new(own: &paper::Field, is_last: bool, into: &UIStackView, mtm: MainThreadMarker) -> Self {
        // SAFETY: constants on every iOS.
        let (body, small) = unsafe { (UIFontTextStyleBody, UIFontTextStyleSubheadline) };
        let name = string(own.label);
        let above = label(&name, small, 0, |p| p.text_muted, mtm);
        // The field says it too.
        above.setIsAccessibilityElement(false, mtm);
        let text = UITextView::new(mtm);
        text.setFont(Some(&font(body)));
        text.setAdjustsFontForContentSizeCategory(true);
        text.setTextColor(Some(&color(|p| p.text)));
        text.setBackgroundColor(Some(&color(|p| p.surface_2)));
        text.setAccessibilityLabel(Some(&name), mtm);
        // As high as its text. The table scrolls.
        text.setScrollEnabled(false);
        if own.is_number {
            // The one with only digits has no key to go on.
            input::set_keyboard(&text, UIKeyboardType::NumbersAndPunctuation);
        }
        if !own.is_long {
            let key = if is_last {
                UIReturnKeyType::Done
            } else {
                UIReturnKeyType::Next
            };
            input::set_return_key(&text, key);
        }
        text.heightAnchor()
            .constraintGreaterThanOrEqualToConstant(TARGET)
            .setActive(true);
        let room = text.heightAnchor().constraintEqualToConstant(TARGET);
        // The cell keeps its old height until the table asks for the new one, and that comes first.
        room.setPriority(999.);
        // The page keeps clear of the bars. The text would jump if it did that too.
        text.setContentInsetAdjustmentBehavior(UIScrollViewContentInsetAdjustmentBehavior::Never);
        let state = label(ns_string!(""), small, 0, |p| p.text_muted, mtm);
        state.setHidden(true);
        let theirs = Line::new(|p| p.text, 0, mtm);
        let (scroll, row) = names(mtm);
        let parts: [&UIView; 5] = [&above, &text, &scroll, &state, &theirs.frame];
        for part in parts {
            into.addArrangedSubview(part);
        }
        into.setCustomSpacing_afterView(f64::from(tokens::space(1)), &above);
        Self {
            text,
            state,
            theirs,
            names: scroll,
            names_row: row,
            offers: RefCell::default(),
            is_long: own.is_long,
            has_marks: Cell::new(false),
            height: Cell::new(0.),
            scrolls: Cell::new(false),
            room,
            remembers: Cell::new(false),
        }
    }

    fn wanted(&self) -> f64 {
        let width = self.text.bounds().size.width;
        self.text.sizeThatFits(NSSize::new(width, f64::MAX)).height
    }

    /// How high it is now, if so much of the page is `seen`. A long text that doesn't fit scrolls
    /// by itself, so that what is said below it stays in view, such as whether it is saved.
    fn measure(&self, seen: f64) -> f64 {
        let width = self.text.bounds().size.width;
        let state = self.state.sizeThatFits(NSSize::new(width, f64::MAX)).height;
        // A finger scrolls the page there, so it is never less than one hits.
        let below = TARGET.max(state + 2. * f64::from(tokens::space(3)));
        let room = (seen - below).max(3. * TARGET);
        let most = if self.scrolls.get() { SHORT } else { LONG };
        // Laying out one with more than that would take too long.
        let is_long = self.is_long && self.text.text().len_utf16() > most;
        let wanted = if is_long { f64::MAX } else { self.wanted() };
        let scrolls = self.is_long && wanted > room;
        if scrolls && self.room.constant() != room {
            self.room.setConstant(room);
        }
        if self.scrolls.replace(scrolls) != scrolls {
            self.text.setScrollEnabled(scrolls);
            self.room.setActive(scrolls);
        }
        if scrolls { room } else { wanted }
    }

    /// Nobody takes back what somebody else wrote. False if UIKit is still too busy for that.
    fn forget(&self) -> bool {
        if self.remembers.get() && input::forget_changes(&self.text) {
            self.remembers.set(false);
        }
        !self.remembers.get()
    }

    fn put(&self, fill: &Fill) {
        self.text.setText(Some(&string(&fill.text)));
        self.remembers.set(true);
        self.forget();
        // Whoever comes here first goes on at the end. UIKit can leave the caret in front of the
        // text, and a tap behind it would find it there.
        let end = fill.text.encode_utf16().count();
        let chosen = fill.chosen.clone().unwrap_or(end..end);
        input::choose(&self.text, chosen);
    }

    /// What is below the text now, and has a height of its own there.
    fn below(&self) -> (Option<String>, bool, bool) {
        let state = self.state.text().filter(|_| !self.state.isHidden());
        (
            state.map(|state| state.to_string()),
            self.theirs.frame.isHidden(),
            self.names.isHidden(),
        )
    }

    /// Everything but the text itself. Returns what someone has to hear.
    fn show(&self, new: &paper::Field) -> Vec<String> {
        let mut says = vec![];
        if self.text.isEditable() == new.is_locked {
            self.text.setEditable(!new.is_locked);
        }
        let old = self.state.text().map(|old| old.to_string());
        let state = new.state.as_ref().map(|(words, _)| words);
        if old.filter(|old| !old.is_empty()).as_ref() != state {
            self.state
                .setText(state.map(|words| string(words)).as_deref());
            self.state.setHidden(state.is_none());
            says.extend(state.cloned());
        }
        if let Some((_, needs)) = &new.state {
            let ink = if *needs {
                color(|p| p.danger)
            } else {
                color(|p| p.text_muted)
            };
            // SAFETY: a plain setter, and a label takes any color.
            unsafe { self.state.setTextColor(Some(&ink)) };
        }
        if self.theirs.say(new.theirs.as_deref()) {
            let theirs = new.theirs.iter();
            says.extend(theirs.map(|theirs| format!("Somebody else wrote: {theirs}")));
        }
        says
    }
}

impl Aimed for PageScreen {
    /// The buttons below the fields are among them. One can replace what somebody else wrote, and
    /// they move with every line that comes above them.
    fn stands(&self) -> Vec<aim::Place> {
        let table = self.isViewLoaded().then(|| self.tableView()).flatten();
        let Some(table) = table.filter(|table| table.window().is_some()) else {
            return vec![];
        };
        let name = |at: usize| self.ivars().view.borrow().rows.get(at).map(|row| row.id);
        let mut all = touches::places(&table, ROWS, name);
        if let Some(parts) = self.parts() {
            let buttons = parts.buttons.borrow().clone();
            all.extend(touches::page(self.fields_cell(), &buttons));
        }
        all
    }

    fn instead(&self, id: i64) -> Instead {
        let row = {
            let view = self.ivars().view.borrow();
            view.rows.iter().find(|row| row.id == id).cloned()
        };
        if let Some(row) = row {
            return Instead {
                tap: row.tap.map(|(action, _)| action),
                more: row.more,
                ..Instead::default()
            };
        }
        let buttons = self.parts().map(|parts| parts.buttons.borrow().clone());
        Instead {
            tap: buttons.and_then(|buttons| touches::button(id, &buttons)),
            ..Instead::default()
        }
    }
}

impl PageScreen {
    pub fn new(
        view: &View,
        place: Place,
        (account, paper): (u64, &Paper),
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PageIvars {
            account,
            paper: paper.clone(),
            place,
            view: RefCell::new(view.clone()),
            fields: OnceCell::new(),
            parts: RefCell::new(None),
            composes: Cell::new(false),
            was_seen: Cell::new(false),
            has_begun: Cell::new(false),
            seen: Cell::new(0.),
            touches: OnceCell::new(),
        });
        // SAFETY: UITableViewController's designated initializer.
        let this: Retained<Self> =
            unsafe { msg_send![super(this), initWithStyle: UITableViewStyle::Plain] };
        this.dress();
        this
    }

    fn dress(&self) {
        let shape = self.ivars().view.borrow().shape.clone();
        self.setTitle(Some(&string(&shape.title)));
        let item = self.navigationItem();
        screen::dress(&item, &shape, self.ivars().place, self.mtm());
    }

    fn parts(&self) -> Option<Rc<Parts>> {
        self.ivars().parts.borrow().clone()
    }

    /// Which field this is.
    fn at(&self, text: &UITextView) -> Option<usize> {
        let parts = self.parts()?;
        let mut fields = parts.fields.iter();
        fields.position(|own| own.text.isEqual(Some(text)))
    }

    /// A long text scrolls by itself, and reports here too.
    fn is_table(&self, what: &UIScrollView) -> bool {
        let table = self.tableView();
        table.is_some_and(|table| table.isEqual(Some(what)))
    }

    /// Somebody scrolls the page, or has.
    fn has_gone(&self, what: &UIScrollView) {
        if let Some(touches) = self.ivars().touches.get()
            && self.is_table(what)
        {
            touches.moved();
        }
    }

    /// Something changes that can move what is below it.
    fn before(&self) {
        if let Some(touches) = self.ivars().touches.get() {
            touches.before();
        }
    }

    /// Whether everything that can be tapped has to stay for a finger.
    fn holds(&self) -> bool {
        self.ivars().touches.get().is_some_and(Touches::holds)
    }

    fn row(&self, path: &NSIndexPath) -> Option<Row> {
        let at = usize::try_from(path.row()).ok()?;
        let view = self.ivars().view.borrow();
        view.rows
            .get(at)
            .filter(|_| path.section() == ROWS)
            .cloned()
    }

    /// False if `view` is another screen.
    pub fn show(&self, view: &View) -> bool {
        let old = self.ivars().view.borrow().clone();
        if !screen::is_same(&old.shape, &view.shape, self.ivars().place) {
            return false;
        }
        self.before();
        let mut view = view.clone();
        // The rest can go on: a finger may be moving the caret in a text.
        if old.rows != view.rows && self.holds() {
            view.rows.clone_from(&old.rows);
        }
        self.ivars().view.replace(view.clone());
        if old.shape != view.shape {
            self.dress();
        }
        if !self.isViewLoaded() {
            return true;
        }
        if let Some(table) = self.tableView() {
            if old.rows == view.rows {
                list::paint(&table);
            } else {
                // Nothing happens to the field that someone writes in.
                let rows = NSIndexSet::indexSetWithIndex(ROWS as usize);
                table.reloadSections_withRowAnimation(&rows, UITableViewRowAnimation::None);
                self.has_rows();
            }
        }
        self.refresh();
        true
    }

    fn cell_at(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
        if path.section() == FIELDS {
            return self.fields_cell().clone();
        }
        let row = self.row(path);
        let id = row.as_ref().map_or(ns_string!("row"), list::kind);
        let cell = table.dequeueReusableCellWithIdentifier_forIndexPath(id, path);
        if let Some(row) = row {
            list::fill(&cell, &row, self.mtm());
        }
        cell
    }

    /// The last key was pressed. False in a field with several lines, which gets a new one.
    fn goes_on(&self, text: &UITextView) -> bool {
        let found = self.parts().zip(self.at(text));
        let one_line = found.filter(|(parts, at)| !parts.fields[*at].is_long);
        if let Some((parts, at)) = &one_line {
            self.go_on(parts, *at);
        }
        one_line.is_some()
    }

    /// Someone is done with a field of one line.
    fn go_on(&self, parts: &Parts, at: usize) {
        if let Some(next) = parts.fields.get(at + 1) {
            next.text.becomeFirstResponder();
            return;
        }
        parts.fields[at].text.resignFirstResponder();
        let buttons = parts.buttons.borrow().clone();
        let main = buttons.into_iter().find(|(own, _)| own.main);
        if let Some((own, _)) = main.filter(|(_, button)| button.isEnabled()) {
            app::act(&own.action, &Typed::default());
        }
    }

    /// The cell of the fields counts only once there is something in it, because a text can come
    /// from the disk after the page is on the screen.
    fn has_rows(&self) {
        let ivars = self.ivars();
        let has = ivars.parts.borrow().is_some() || !ivars.view.borrow().rows.is_empty();
        if let Some(table) = self.tableView() {
            speech::has_rows(&table, has, self.mtm());
        }
    }

    /// The table has it from the beginning, also while it is empty.
    fn fields_cell(&self) -> &Retained<UITableViewCell> {
        self.ivars().fields.get_or_init(|| {
            let cell = UITableViewCell::new(self.mtm());
            cell.setSelectionStyle(UITableViewCellSelectionStyle::None);
            cell.setBackgroundColor(Some(&color(|p| p.surface_1)));
            speech::parts_are(&cell, &[]);
            cell
        })
    }

    /// Puts the fields of this page into their cell, in place of those before.
    fn build(&self, page: &Page) -> Parts {
        let mtm = self.mtm();
        let content = self.fields_cell().contentView();
        for old in content.subviews().to_vec() {
            old.removeFromSuperview();
        }
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        column.setSpacing(f64::from(tokens::space(3)));
        column.setTranslatesAutoresizingMaskIntoConstraints(false);
        content.addSubview(&column);
        let edge = f64::from(tokens::space(4));
        let limits = [
            column
                .topAnchor()
                .constraintEqualToAnchor_constant(&content.topAnchor(), edge),
            column
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&content.bottomAnchor(), -edge),
            column
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&content.leadingAnchor(), edge),
            column
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&content.trailingAnchor(), -edge),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        let status = Line::new(|p| p.accent_text, 0, mtm);
        column.addArrangedSubview(&status.frame);
        let count = page.fields.len();
        let fields = page.fields.iter().enumerate();
        let fields = fields.map(|(at, own)| {
            let field = Field::new(own, at + 1 == count, &column, mtm);
            let delegate = ProtocolObject::from_ref(self);
            // SAFETY: UIKit holds it weakly, and this controller owns the field.
            unsafe { field.text.setDelegate(Some(delegate)) };
            field
        });
        let fields = fields.collect();
        let bar = UIStackView::new(mtm);
        bar.setAxis(UILayoutConstraintAxis::Vertical);
        bar.setSpacing(f64::from(tokens::space(2)));
        column.addArrangedSubview(&bar);
        Parts {
            status,
            fields,
            bar,
            buttons: RefCell::default(),
        }
    }

    /// Shows what the client has now.
    fn refresh(&self) {
        self.before();
        let ivars = self.ivars();
        let find = || app::page(ivars.account, &ivars.paper);
        let Some(mut page) = find() else { return };
        let mut parts = self.parts();
        let mut is_new = false;
        if parts
            .as_ref()
            .is_none_or(|parts| parts.fields.len() != page.fields.len())
        {
            is_new = true;
            let new = Rc::new(self.build(&page));
            ivars.parts.replace(Some(new.clone()));
            parts = Some(new);
            // On the screen, `fit` gives the row its height. A new row would be another one for
            // VoiceOver.
            if let Some(table) = self.tableView().filter(|table| table.window().is_none()) {
                table.reloadData();
            }
            app::page_is_new(ivars.account, &ivars.paper);
            let Some(filled) = find() else { return };
            page = filled;
        }
        let Some(parts) = parts else { return };
        let status = ivars.view.borrow().status.clone();
        let mut says = vec![];
        let mut are_others = false;
        let mut is_other = parts.status.say(status.as_deref());
        if is_other {
            says.extend(status);
        }
        for (at, (field, new)) in parts.fields.iter().zip(&page.fields).enumerate() {
            field.forget();
            if let Some(fill) = &new.fill {
                field.put(fill);
                app::filled_page((ivars.account, &ivars.paper, at), typing(&field.text));
            }
            let below = field.below();
            let said = says.len();
            says.extend(field.show(new));
            are_others |= self.offer(at, field, &new.offers, &mut says);
            is_other |= field.below() != below || says.len() != said;
        }
        if let Some(last) = parts.fields.last() {
            self.show_marks(last, page.has_marks);
        }
        are_others |= self.show_buttons(&parts, &page.buttons);
        let has_other_parts = is_new || is_other || are_others;
        self.fit(has_other_parts);
        if has_other_parts {
            speech::parts_are(self.fields_cell(), &parts.in_view());
        }
        self.has_rows();
        self.begin(&page);
        let is_seen = self.view().is_some_and(|own| own.window().is_some());
        if (is_new || are_others) && is_seen {
            // First, because it can cut off what is being said.
            speech::parts_changed(self.mtm());
        }
        for words in says.iter().filter(|_| is_seen) {
            speech::say(words, self.mtm());
        }
    }

    /// Opens the keyboard where someone begins, which can be known only after a while.
    fn begin(&self, page: &Page) {
        let ivars = self.ivars();
        let Some(at) = page.starts_in.filter(|_| ivars.was_seen.get()) else {
            return;
        };
        if ivars.has_begun.replace(true) {
            return;
        }
        let parts = self.parts();
        if let Some(field) = parts.as_ref().and_then(|parts| parts.fields.get(at)) {
            input::set_caret(&field.text, field.text.text().len_utf16());
            field.text.becomeFirstResponder();
        }
    }

    /// Shows the names that fit what someone types. Says whether they are others than before.
    fn offer(&self, at: usize, field: &Field, new: &[Offer], says: &mut Vec<String>) -> bool {
        let old = field.offers.replace(new.to_vec());
        if old == new {
            return false;
        }
        let mtm = self.mtm();
        for button in field.names_row.arrangedSubviews().to_vec() {
            button.removeFromSuperview();
        }
        for offer in new {
            let name = offer.name.clone();
            let take = weakly(self, move |page: &Self| {
                if let Some(parts) = page.parts() {
                    // The name takes the place of what a keyboard still composes.
                    input::end_composition(&parts.fields[at].text);
                }
                let ivars = page.ivars();
                app::take_offer((ivars.account, &ivars.paper, at), &name);
            });
            let tap = action(&offer.name, None, take, mtm);
            let button =
                UIButton::buttonWithType_primaryAction(UIButtonType::System, Some(&tap), mtm);
            // The letters of such a button are small, whatever size is chosen.
            if let Some(label) = button.titleLabel() {
                // SAFETY: a constant on every iOS, and the property accepts
                // any font.
                unsafe { label.setFont(Some(&font(UIFontTextStyleBody))) };
                label.setAdjustsFontForContentSizeCategory(true);
            }
            let spoken = string(&format!("{}, {}", offer.name, offer.kind));
            button.setAccessibilityLabel(Some(&spoken), mtm);
            for side in [button.widthAnchor(), button.heightAnchor()] {
                side.constraintGreaterThanOrEqualToConstant(TARGET)
                    .setActive(true);
            }
            field.names_row.addArrangedSubview(&button);
        }
        field.names.setHidden(new.is_empty());
        if let Some(best) = new.first().filter(|_| old.is_empty()) {
            // Someone who can't see them has to know that they are there.
            let count = new.len();
            says.push(format!(
                "{count} names below the field, first {}",
                best.name
            ));
        }
        true
    }

    /// Puts the buttons for Markdown above the keyboard, or takes them away.
    fn show_marks(&self, field: &Field, has: bool) {
        if field.has_marks.replace(has) == has {
            return;
        }
        let bar = has.then(|| self.marks());
        field.text.setInputAccessoryView(bar.as_deref());
        if field.text.isFirstResponder() {
            // UIKit only looks for them when the keyboard comes.
            field.text.reloadInputViews();
        }
    }

    fn marks(&self) -> Retained<UIView> {
        let mtm = self.mtm();
        let (scroll, row) = names(mtm);
        for (name, symbol, again) in [
            ("Undo", "arrow.uturn.backward", false),
            ("Redo", "arrow.uturn.forward", true),
        ] {
            let undo = move |page: &Self| page.undo(again);
            row.addArrangedSubview(&self.key(name, symbol, undo));
        }
        for (format, name) in FORMATS {
            let mark = move |page: &Self| page.mark(format);
            row.addArrangedSubview(&self.key(name, symbol(format), mark));
        }
        scroll.setHidden(false);
        scroll.setBackgroundColor(Some(&color(|p| p.surface_2)));
        // The keyboard makes it as wide as itself, and leaves the height.
        let size = NSSize::new(TARGET, TARGET);
        scroll.setFrame(NSRect::new(NSPoint::new(0., 0.), size));
        Retained::into_super(scroll)
    }

    /// One of the buttons above the keyboard.
    fn key(
        &self,
        name: &str,
        symbol: &'static str,
        run: impl Fn(&Self) + 'static,
    ) -> Retained<UIButton> {
        let mtm = self.mtm();
        let tap = action("", Some(symbol), weakly(self, run), mtm);
        let button = UIButton::buttonWithType_primaryAction(UIButtonType::System, Some(&tap), mtm);
        button.setAccessibilityLabel(Some(&string(name)), mtm);
        button
            .widthAnchor()
            .constraintGreaterThanOrEqualToConstant(TARGET)
            .setActive(true);
        button
    }

    /// Takes back the last change in the last field, or makes it again.
    fn undo(&self, again: bool) {
        let Some(parts) = self.parts() else { return };
        let Some((last, field)) = parts.fields.iter().enumerate().next_back() else {
            return;
        };
        if !(field.forget() && input::undo(&field.text, again)) {
            let words = if again {
                "There is nothing to do again"
            } else {
                "There is nothing to undo"
            };
            return speech::say(words, self.mtm());
        }
        self.fit(false);
        let ivars = self.ivars();
        app::wrote_page((ivars.account, &ivars.paper, last), typing(&field.text));
        self.follow(&field.text);
    }

    /// Puts a mark around what is selected in the last field, or in front of its lines.
    fn mark(&self, format: Format) {
        let Some(parts) = self.parts() else { return };
        let Some((last, field)) = parts.fields.iter().enumerate().next_back() else {
            return;
        };
        let ivars = self.ivars();
        let at = (ivars.account, &ivars.paper, last);
        let Some(change) = app::mark(at, format) else {
            return;
        };
        // UIKit counts this as typing, so "Undo" takes it back.
        input::replace(&field.text, change.place, &string(&change.with));
        input::choose(&field.text, change.chosen);
        self.fit(false);
        app::wrote_page(at, typing(&field.text));
        self.follow(&field.text);
    }

    /// Says whether they are others than before.
    fn show_buttons(&self, parts: &Parts, new: &[Button]) -> bool {
        let mut is_other = false;
        let have = parts.buttons.borrow().clone();
        if !have.iter().map(|(own, _)| own).eq(new) && !self.holds() {
            for (_, old) in have {
                old.removeFromSuperview();
            }
            let made = new.iter().map(|own| {
                let means = own.action.clone();
                let tap = move || {
                    if let Some(means) = touches::tap(Some(means.clone())) {
                        app::act(&means, &Typed::default());
                    }
                };
                (own.clone(), form::button(own, tap, self.mtm()))
            });
            let made: Vec<_> = made.collect();
            for (_, button) in &made {
                parts.bar.addArrangedSubview(button);
            }
            parts.buttons.replace(made);
            is_other = true;
        }
        let busy = self.ivars().view.borrow().busy;
        for (own, button) in parts.buttons.borrow().clone() {
            // Nobody should have to wait for a way out.
            button.setEnabled(!busy || own.action == Action::Back);
        }
        is_other
    }

    /// How much of the page is in view, between the bars and above the keyboard.
    fn seen(&self) -> f64 {
        self.tableView().map_or(0., |table| {
            let edges = table.adjustedContentInset();
            table.bounds().size.height - edges.top - edges.bottom
        })
    }

    /// Lets the cell grow or shrink with its texts, or if something else in it `is_other`. The
    /// table keeps the old height otherwise, and squeezes everything into it. The keyboard stays.
    fn fit(&self, is_other: bool) {
        let (Some(parts), Some(table)) = (self.parts(), self.tableView()) else {
            return;
        };
        self.before();
        let seen = self.seen();
        self.ivars().seen.set(seen);
        let mut has_grown = false;
        for field in &parts.fields {
            let height = field.measure(seen);
            has_grown |= field.height.replace(height) != height;
        }
        if (is_other || has_grown) && table.window().is_some() {
            let again = StackBlock::new(|| {
                table.beginUpdates();
                table.endUpdates();
            });
            UIView::performWithoutAnimation(&again, self.mtm());
            // Not for "Saved": nobody who has scrolled away to read is taken back by that.
            let mut fields = parts.fields.iter().filter(|_| has_grown);
            if let Some(field) = fields.find(|own| own.text.isFirstResponder()) {
                self.follow(&field.text);
            }
        }
    }

    /// Keeps the caret in view, above the keyboard.
    fn follow(&self, text: &UITextView) {
        if text.isScrollEnabled() {
            if let Some(chosen) = input::chosen(text) {
                text.scrollRangeToVisible(NSRange::new(chosen.start, chosen.len()));
            }
            // The caret is in view then. So is the line below, if the page shows it with the text.
            let parts = self.parts().zip(self.at(text));
            if let Some(((parts, at), table)) = parts.zip(self.tableView()) {
                let state = &parts.fields[at].state;
                let place = state.convertRect_toView(state.bounds(), Some(&table));
                table.scrollRectToVisible_animated(place, false);
            }
            return;
        }
        if let Some((table, caret)) = self.tableView().zip(input::caret_place(text)) {
            let place = text.convertRect_toView(caret, Some(&table));
            table.scrollRectToVisible_animated(place, false);
        }
    }
}
