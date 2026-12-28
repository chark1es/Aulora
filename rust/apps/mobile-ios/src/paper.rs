//! A screen on which someone writes a text that stays, such as a note or the title of a card:
//! its fields, its buttons, and rows below them. Others can change the same text meanwhile.
//! `aulora-screens` puts both together, and says when a field needs another text.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aulora_screens::input::Fill;
use aulora_screens::naming::Offer;
use aulora_screens::paper::{self, Page, Paper, Typing};
use aulora_screens::view::{Action, Button, Row, Typed, View};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::{action, weakly};
use aulora_ui_uikit::theme::{color, font, label, string};
use aulora_ui_uikit::{input, speech};
use block2::StackBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSIndexPath, NSIndexSet, NSInteger, NSPoint, NSRange, NSSize, NSString, ns_string,
};
use objc2_ui_kit::{
    NSIndexPathUIKitAdditions, NSLayoutConstraint, NSObjectUIAccessibility, UIButton, UIButtonType,
    UIContentSizeCategoryAdjusting, UIContextMenuConfiguration, UIFontTextStyleBody,
    UIFontTextStyleSubheadline, UIKeyboardType, UILabel, UILayoutConstraintAxis, UIReturnKeyType,
    UIScrollView, UIScrollViewDelegate, UIStackView, UITableView, UITableViewCell,
    UITableViewCellSelectionStyle, UITableViewController, UITableViewDataSource,
    UITableViewDelegate, UITableViewRowAnimation, UITableViewStyle, UITextView, UITextViewDelegate,
    UITraitCollection, UIView,
};

use crate::app;
use crate::form;
use crate::list;
use crate::screen::{self, Place};
use crate::talk::{Line, names};

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
/// The fields and the buttons are one cell, which the table never takes away. The rows follow.
const FIELDS: NSInteger = 0;
const ROWS: NSInteger = 1;

struct Field {
    text: Retained<UITextView>,
    state: Retained<UILabel>,
    theirs: Line,
    /// Names for what someone is typing, in one line that scrolls sideways.
    names: Retained<UIScrollView>,
    names_row: Retained<UIStackView>,
    offers: RefCell<Vec<Offer>>,
    is_long: bool,
    /// How high its text was at the last look.
    height: Cell<f64>,
}

struct Parts {
    cell: Retained<UITableViewCell>,
    status: Line,
    fields: Vec<Field>,
    bar: Retained<UIStackView>,
    buttons: RefCell<Vec<(Button, Retained<UIButton>)>>,
}

impl Parts {
    /// Everything that is there now, from the top down.
    fn in_view(&self) -> Vec<&UIView> {
        let mut all: Vec<&UIView> = vec![&self.status.frame];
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
    /// Built again only if it has other fields, such as when the text came late.
    parts: RefCell<Option<Rc<Parts>>>,
    /// Whether it was on the screen before.
    was_seen: Cell<bool>,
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
            }
            self.refresh();
        }

        /// The keyboard comes by itself where nothing is written yet, but not again when
        /// someone comes back.
        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            if self.ivars().was_seen.replace(true) {
                return;
            }
            let parts = self.parts();
            let first = parts.as_ref().and_then(|parts| parts.fields.first());
            if let Some(first) = first.filter(|own| own.text.text().len_utf16() == 0) {
                first.text.becomeFirstResponder();
            }
        }

        /// The phone was turned, or the text size is another.
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            if let Some(parts) = self.parts() {
                for field in &parts.fields {
                    field.height.set(field.wanted());
                }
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
    unsafe impl UIScrollViewDelegate for PageScreen {}

    unsafe impl UITextViewDelegate for PageScreen {
        #[unsafe(method(textViewDidChange:))]
        fn typed(&self, text: &UITextView) {
            let Some(at) = self.at(text) else { return };
            self.fit(false);
            let ivars = self.ivars();
            app::wrote_page((ivars.account, &ivars.paper, at), typing(text));
            self.follow(text);
        }

        #[unsafe(method(textViewDidChangeSelection:))]
        fn moved(&self, text: &UITextView) {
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
                usize::from(self.ivars().parts.borrow().is_some())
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
            if let Some(more) = self.row(path).and_then(|row| row.more) {
                app::act(&more, &Typed::default());
            }
            None
        }

        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn selected(&self, table: &UITableView, path: &NSIndexPath) {
            table.deselectRowAtIndexPath_animated(path, true);
            if let Some((action, _)) = self.row(path).and_then(|row| row.tap) {
                app::act(&action, &Typed::default());
            }
        }
    }
);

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
            height: Cell::new(0.),
        }
    }

    fn wanted(&self) -> f64 {
        let width = self.text.bounds().size.width;
        self.text.sizeThatFits(NSSize::new(width, f64::MAX)).height
    }

    fn put(&self, fill: &Fill) {
        self.text.setText(Some(&string(&fill.text)));
        // Whoever comes here first goes on at the end.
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

impl PageScreen {
    // There is no text of any kind before the first section brings one.
    #[allow(
        unreachable_code,
        unused_variables,
        reason = "`Paper` can still be empty"
    )]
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
            parts: RefCell::new(None),
            was_seen: Cell::new(false),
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
            }
        }
        self.refresh();
        true
    }

    fn cell_at(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
        let parts = self.parts().filter(|_| path.section() == FIELDS);
        if let Some(parts) = parts {
            return parts.cell.clone();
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

    fn build(&self, page: &Page) -> Parts {
        let mtm = self.mtm();
        let cell = UITableViewCell::new(mtm);
        cell.setSelectionStyle(UITableViewCellSelectionStyle::None);
        cell.setBackgroundColor(Some(&color(|p| p.surface_1)));
        let content = cell.contentView();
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
            cell,
            status,
            fields,
            bar,
            buttons: RefCell::default(),
        }
    }

    /// Shows what the client has now.
    fn refresh(&self) {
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
            if let Some(table) = self.tableView() {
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
        are_others |= self.show_buttons(&parts, &page.buttons);
        self.fit(is_other || are_others);
        if is_new || is_other || are_others {
            speech::parts_are(&parts.cell, &parts.in_view());
        }
        let is_seen = self.view().is_some_and(|own| own.window().is_some());
        if are_others && is_seen {
            // First, because it can cut off what is being said.
            speech::parts_changed(self.mtm());
        }
        for words in says.iter().filter(|_| is_seen) {
            speech::say(words, self.mtm());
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

    /// Says whether they are others than before.
    fn show_buttons(&self, parts: &Parts, new: &[Button]) -> bool {
        let mut is_other = false;
        let have = parts.buttons.borrow().clone();
        if !have.iter().map(|(own, _)| own).eq(new) {
            for (_, old) in have {
                old.removeFromSuperview();
            }
            let made = new.iter().map(|own| {
                let means = own.action.clone();
                let tap = move || app::act(&means, &Typed::default());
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

    /// Lets the cell grow or shrink with its texts, or if something else in it `is_other`. The
    /// table keeps the old height otherwise, and squeezes everything into it. The keyboard stays.
    fn fit(&self, mut is_other: bool) {
        let (Some(parts), Some(table)) = (self.parts(), self.tableView()) else {
            return;
        };
        for field in &parts.fields {
            let height = field.wanted();
            is_other |= field.height.replace(height) != height;
        }
        if is_other && table.window().is_some() {
            let again = StackBlock::new(|| {
                table.beginUpdates();
                table.endUpdates();
            });
            UIView::performWithoutAnimation(&again, self.mtm());
        }
    }

    /// Keeps the caret in view, above the keyboard.
    fn follow(&self, text: &UITextView) {
        if let Some((table, caret)) = self.tableView().zip(input::caret_place(text)) {
            let place = text.convertRect_toView(caret, Some(&table));
            table.scrollRectToVisible_animated(place, false);
        }
    }
}
