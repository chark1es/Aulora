//! Rows that scroll, some of them headings, and perhaps with a search above them.
use std::cell::{Cell, OnceCell, RefCell};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use aulora_screens::prose::{self, Prose};
use aulora_screens::text::{Look, Mark};
use aulora_screens::view::{Action, Kind, Row, Sign, Typed, View};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::rows::{Meant, Moves, Place as Stood};
use aulora_ui_uikit::theme::{Role, color, hex, label, string, text};
use aulora_ui_uikit::{speech, turn};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_foundation::{
    NSArray, NSIndexPath, NSInteger, NSMutableAttributedString, NSPoint, NSRect, NSSize, NSString,
    ns_string,
};
use objc2_ui_kit::{
    NSDirectionalEdgeInsets, NSIndexPathUIKitAdditions, NSObjectUIAccessibility,
    NSObjectUIAccessibilityAction, UIAccessibilityCustomAction, UIAccessibilityTraitButton,
    UIAccessibilityTraitHeader, UIAccessibilityTraitNone, UIAccessibilityTraitSelected,
    UIAccessibilityTraitToggleButton, UIButton, UIButtonType, UIColor, UIContextMenuConfiguration,
    UIEdgeInsets, UIFontTextStyleBody, UIFontTextStyleHeadline, UIFontTextStyleSubheadline,
    UIFontTextStyleTitle2, UIFontTextStyleTitle3, UIGestureRecognizer, UIGestureRecognizerDelegate,
    UIGestureRecognizerState, UIImage, UIImageView, UIListContentConfiguration,
    UILongPressGestureRecognizer, UINavigationItemSearchBarPlacement, UIScrollView,
    UIScrollViewDelegate, UISearchController, UISearchResultsUpdating, UIStackView,
    UIStackViewAlignment, UISwitch, UITableView, UITableViewCell, UITableViewCellSelectionStyle,
    UITableViewController, UITableViewDataSource, UITableViewDelegate, UITableViewStyle,
    UITraitCollection, UIView,
};

use crate::app;
use crate::leaf;
use crate::message::{rich, when};
use crate::screen::{self, Place};

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
/// How large a person or a workspace is in a row, and how far one row is indented under another.
const FACE: f64 = 36.;
const STEP: f64 = 20.;
/// Moves a line out of the screen.
const FAR: f64 = 10_000.;
/// UIKit chooses a row a moment after the finger is gone, so the rows stay for that long.
const AFTER: Duration = Duration::from_millis(150);

/// What a touch counts for if the rows moved right before it: that row, or nothing if it is gone.
struct Instead(Option<Row>);

thread_local! {
    /// Nothing while a touch counts for what it hits. There is one finger at a time.
    static INSTEAD: RefCell<Option<Instead>> = const { RefCell::new(None) };
    /// Counts the touches.
    static TOUCH: Cell<u64> = const { Cell::new(0) };
    /// A list has other rows by now, and keeps the old ones for a finger.
    static WAITS: Cell<bool> = const { Cell::new(false) };
}

/// This touch is over, and whatever it chose is chosen.
fn over(touch: u64) {
    if TOUCH.get() == touch {
        INSTEAD.take();
    }
    if WAITS.take() {
        app::draw();
    }
}

pub struct ListIvars {
    /// What each row shows and means. Rows and taps both read it, and it only changes just
    /// before the table loads them again. Never borrowed across a call to UIKit.
    view: RefCell<View>,
    place: Place,
    /// Whether it was on the screen before.
    was_seen: Cell<bool>,
    /// Sees every finger on the list, and changes nothing for anything else.
    finger: OnceCell<Retained<UILongPressGestureRecognizer>>,
    /// When the last one went, until its row is chosen.
    ended: Cell<Option<Instant>>,
    moves: RefCell<Moves>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UITableViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraList"]
    #[ivars = ListIvars]
    pub struct List;

    impl List {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            if let Some(table) = self.tableView() {
                table.setBackgroundColor(Some(&color(|p| p.surface_1)));
                table.setSeparatorColor(Some(&color(|p| p.border)));
                register(&table);
                self.watch(&table);
            }
            if let Some(kind) = self.search() {
                self.add_search(kind);
            }
        }

        /// The keyboard comes by itself for a search without words, but not again when
        /// someone comes back from a result.
        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            let opens = self.search().is_some_and(Kind::opens_keyboard);
            if self.ivars().was_seen.replace(true) || !opens || !app::searched().is_empty() {
                return;
            }
            if let Some(search) = self.navigationItem().searchController() {
                search.searchBar().searchTextField().becomeFirstResponder();
            }
        }

        #[unsafe(method(touched:))]
        fn touched(&self, finger: &UILongPressGestureRecognizer) {
            match state(finger) {
                UIGestureRecognizerState::Began => {
                    let Some(table) = self.tableView() else { return };
                    let height = finger.locationInView(Some(&table)).y - table.contentOffset().y;
                    TOUCH.set(TOUCH.get() + 1);
                    INSTEAD.set(self.instead(height));
                }
                UIGestureRecognizerState::Changed => {}
                // What has waited for it comes after the row that it was for.
                _ => {
                    self.ivars().ended.set(Some(Instant::now()));
                    turn::pause(AFTER.as_millis() as u64 + 10, TOUCH.get(), over);
                }
            }
        }

        /// Light or dark, among others. The pictures of people are drawn for one of them.
        #[unsafe(method(traitCollectionDidChange:))]
        fn looks_changed(&self, old: Option<&UITraitCollection>) {
            // SAFETY: matches UITraitEnvironment's declaration, with the argument that came.
            let _: () = unsafe { msg_send![super(self), traitCollectionDidChange: old] };
            if let Some(table) = self.tableView() {
                repaint(&table);
            }
        }
    }

    unsafe impl NSObjectProtocol for List {}

    unsafe impl UISearchResultsUpdating for List {
        /// Runs when the search opens or closes, and with every change of its text.
        #[unsafe(method(updateSearchResultsForSearchController:))]
        fn search_changed(&self, search: &UISearchController) {
            let words = search.searchBar().text();
            app::search(&words.map_or_else(String::new, |words| words.to_string()));
        }
    }
    unsafe impl UIScrollViewDelegate for List {
        #[unsafe(method(scrollViewWillBeginDragging:))]
        fn scrolls(&self, _: &UIScrollView) {
            self.ivars().moves.borrow_mut().forget();
        }
    }

    unsafe impl UIGestureRecognizerDelegate for List {
        #[unsafe(method(gestureRecognizer:shouldRecognizeSimultaneouslyWithGestureRecognizer:))]
        fn lets_others(&self, _: &UIGestureRecognizer, _: &UIGestureRecognizer) -> bool {
            true
        }
    }

    unsafe impl UITableViewDataSource for List {
        /// The first one says what is happening, if anything is.
        #[unsafe(method(numberOfSectionsInTableView:))]
        fn sections(&self, _: &UITableView) -> NSInteger {
            2
        }

        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn rows(&self, _: &UITableView, section: NSInteger) -> NSInteger {
            let view = self.ivars().view.borrow();
            let count = if section == 0 {
                usize::from(view.status.is_some())
            } else {
                view.rows.len()
            };
            count as NSInteger
        }

        #[unsafe(method_id(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
            let row = self.row(path);
            let id = row.as_ref().map_or(ns_string!("row"), kind);
            let cell = table.dequeueReusableCellWithIdentifier_forIndexPath(id, path);
            match row {
                Some(row) => fill(&cell, &row, self.mtm()),
                None => {
                    let status = self.ivars().view.borrow().status.clone();
                    say(&cell, &status.unwrap_or_default(), self.mtm());
                }
            }
            cell
        }
    }

    unsafe impl UITableViewDelegate for List {
        /// UIKit makes a cell before it is in view, and what it waited for can have come since.
        #[unsafe(method(tableView:willDisplayCell:forRowAtIndexPath:))]
        fn appears(&self, _: &UITableView, cell: &UITableViewCell, path: &NSIndexPath) {
            if cell.tag() == 1
                && let Some(row) = self.row(path)
            {
                fill(cell, &row, self.mtm());
            }
        }

        /// UIKit asks for a menu once someone has held a row for long enough. What a row has for
        /// that is a screen, so there is no menu.
        #[unsafe(method_id(tableView:contextMenuConfigurationForRowAtIndexPath:point:))]
        fn held(
            &self,
            _: &UITableView,
            path: &NSIndexPath,
            _: NSPoint,
        ) -> Option<Retained<UIContextMenuConfiguration>> {
            let row = meant(|| self.row(path));
            if let Some(more) = row.and_then(|row| row.more) {
                app::act(&more, &Typed::default());
            }
            None
        }

        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn selected(&self, table: &UITableView, path: &NSIndexPath) {
            table.deselectRowAtIndexPath_animated(path, true);
            let row = meant(|| self.row(path));
            // What comes of it is shown at once.
            self.ivars().ended.set(None);
            if let Some((action, _)) = row.and_then(|row| row.tap) {
                app::act(&action, &Typed::default());
            }
        }
    }
);

/// The row that somebody meant who touched this one.
fn meant(now: impl FnOnce() -> Option<Row>) -> Option<Row> {
    match INSTEAD.take() {
        Some(Instead(row)) => row,
        None => now(),
    }
}

/// There is no binding for it.
fn state(finger: &UIGestureRecognizer) -> UIGestureRecognizerState {
    // SAFETY: a property that every recognizer has, of this type.
    unsafe { msg_send![finger, state] }
}

/// A row is of one of these kinds, and a cell stays with its kind.
pub fn kind(row: &Row) -> &'static NSString {
    if row.wide.is_some() {
        ns_string!("page")
    } else if row.cells.is_some() {
        ns_string!("cells")
    } else if row.prose.is_some() {
        ns_string!("piece")
    } else {
        ns_string!("row")
    }
}

/// Lets a table make all kinds of cells.
pub fn register(table: &UITableView) {
    let kinds = [
        ns_string!("row"),
        ns_string!("piece"),
        ns_string!("page"),
        ns_string!("cells"),
    ];
    for kind in kinds {
        // SAFETY: a UITableViewCell class, as required.
        unsafe {
            table.registerClass_forCellReuseIdentifier(Some(UITableViewCell::class()), kind);
        }
    }
}

/// Sets everything each time, because the cell may have been another row.
pub fn fill(cell: &UITableViewCell, row: &Row, mtm: MainThreadMarker) {
    let does = row.tap.as_ref().map(|(_, does)| string(does));
    let is_leaf = row.wide.is_some() || row.cells.is_some();
    if is_leaf {
        let is_coming = row.wide.as_ref().is_some_and(|w| leaf::page(cell, w, mtm));
        if let Some(cells) = &row.cells {
            leaf::cells(cell, cells, mtm);
        }
        cell.setTag(NSInteger::from(is_coming));
        dress(cell, does.is_some());
        // Otherwise VoiceOver would read each part of it by itself.
        cell.setIsAccessibilityElement(true, mtm);
        speak(cell, row, None, mtm);
        cell.setAccessibilityHint(does.as_deref(), mtm);
        return;
    }
    let content = UIListContentConfiguration::subtitleCellConfiguration(mtm);
    let when = row.at.map(when);
    match &row.prose {
        Some(prose) => {
            content.setAttributedText(Some(&piece(&row.detail, prose)));
            // The pieces of a text belong together, so no lines are between them.
            cell.setSeparatorInset(UIEdgeInsets {
                top: 0.,
                left: FAR,
                bottom: 0.,
                right: 0.,
            });
        }
        None => name(&content, row, when.as_deref()),
    }
    let margins = content.directionalLayoutMargins();
    let goes_on = row.prose.as_ref().is_some_and(|prose| prose.goes_on);
    content.setDirectionalLayoutMargins(NSDirectionalEdgeInsets {
        top: if goes_on { 0. } else { margins.top },
        leading: margins.leading + f64::from(row.depth) * STEP,
        ..margins
    });
    let is_coming = lead(&content, row);
    // Such a row is drawn again when the picture is there.
    cell.setTag(NSInteger::from(is_coming));
    cell.setAccessoryView(beside(row, mtm).as_deref());
    finish(cell, &content, does.is_some());
    speak(cell, row, when.as_deref(), mtm);
    cell.setAccessibilityHint(does.as_deref(), mtm);
}

/// The words of a row that isn't a piece of a text.
fn name(content: &UIListContentConfiguration, row: &Row, when: Option<&str>) {
    // A paragraph has no title.
    let filled = |text: &str| (!text.is_empty()).then(|| string(text));
    content.setText(filled(&row.title).as_deref());
    let detail = match when {
        Some(when) => format!("{when} · {}", row.detail),
        None => row.detail.clone(),
    };
    if row.marks.is_empty() {
        content.setSecondaryText(filled(&detail).as_deref());
    }
    // SAFETY: constants on every iOS.
    let (body, headline, small) = unsafe {
        (
            UIFontTextStyleBody,
            UIFontTextStyleHeadline,
            UIFontTextStyleSubheadline,
        )
    };
    let title = content.textProperties();
    let style = if row.is_heading || row.badge.is_some() {
        headline
    } else {
        body
    };
    let ink: Role = match (row.is_heading, row.is_danger) {
        (true, _) => |p| p.text_muted,
        (false, true) => |p| p.danger,
        (false, false) => |p| p.text,
    };
    text(&title, style, 0, ink);
    if !row.marks.is_empty() {
        // What stands before the detail moves them.
        let before = detail.encode_utf16().count() - row.detail.encode_utf16().count();
        let marks: Vec<Mark> = row.marks.iter().map(|mark| mark.after(before)).collect();
        let words = rich(&detail, &marks, |p| p.text_muted, small);
        content.setSecondaryAttributedText(Some(&words));
    }
    text(&content.secondaryTextProperties(), small, 0, |p| {
        p.text_muted
    });
}

/// A piece of a longer text.
fn piece(words: &str, prose: &Prose) -> Retained<NSMutableAttributedString> {
    // SAFETY: constants on every iOS.
    let (body, first, second, other) = unsafe {
        (
            UIFontTextStyleBody,
            UIFontTextStyleTitle2,
            UIFontTextStyleTitle3,
            UIFontTextStyleHeadline,
        )
    };
    let mut style = body;
    let mut ink: Role = |p| p.text;
    let mut sign = String::new();
    let mut whole = None;
    match &prose.kind {
        prose::Kind::Heading(level) => {
            whole = Some(Look::Bold);
            style = match level {
                1 => first,
                2 => second,
                _ => other,
            };
        }
        prose::Kind::Paragraph => {}
        prose::Kind::Code => whole = Some(Look::Code),
        prose::Kind::Item(dot) if dot.is_empty() => {}
        prose::Kind::Item(dot) => sign = format!("{dot} "),
        prose::Kind::Quote => {
            sign = "│ ".into();
            ink = |p| p.text_muted;
        }
        prose::Kind::Divider => {
            sign = "⸻".into();
            ink = |p| p.text_muted;
        }
        // A sign too, because a color alone doesn't tell everyone.
        prose::Kind::Added => {
            sign = "+ ".into();
            ink = |p| p.success;
        }
        prose::Kind::Removed => {
            sign = "− ".into();
            ink = |p| p.danger;
        }
    }
    let after = sign.encode_utf16().count();
    let all = format!("{sign}{words}");
    let to = all.encode_utf16().count();
    // An outer one comes before those inside it.
    let whole = whole.map(|look| Mark {
        from: after,
        to,
        look,
    });
    let inner = prose.marks.iter().map(|mark| mark.after(after));
    let marks: Vec<Mark> = whole.into_iter().chain(inner).collect();
    rich(&all, &marks, ink, style)
}

fn symbol(name: &NSString) -> Option<Retained<UIImage>> {
    UIImage::systemImageNamed(name)
}

/// What stands before the words. True if a picture of it is still coming.
fn lead(content: &UIListContentConfiguration, row: &Row) -> bool {
    let look = content.imageProperties();
    if let Some(face) = &row.face {
        let (image, is_coming) = app::face(face, FACE);
        content.setImage(Some(&image));
        look.setReservedLayoutSize(NSSize::new(FACE, FACE));
        return is_coming;
    }
    match (row.check, row.sign) {
        (Some(true), Sign::Tick) => {
            content.setImage(symbol(ns_string!("checkmark.square.fill")).as_deref());
            look.setTintColor(Some(&color(|p| p.accent_text)));
        }
        (Some(false), Sign::Tick) => {
            content.setImage(symbol(ns_string!("square")).as_deref());
            look.setTintColor(Some(&color(|p| p.text_muted)));
        }
        _ => {
            if let Some(own) = row.color.as_deref().and_then(hex) {
                content.setImage(symbol(ns_string!("circle.fill")).as_deref());
                look.setTintColor(Some(&own));
            }
        }
    }
    false
}

/// What stands at the end of a row. None of it is an element of its own for VoiceOver, because
/// the row says it, and does it.
fn beside(row: &Row, mtm: MainThreadMarker) -> Option<Retained<UIView>> {
    let mut all: Vec<Retained<UIView>> = vec![];
    // SAFETY: a constant on every iOS.
    let headline = unsafe { UIFontTextStyleHeadline };
    let is_ticked = row.check.is_some() && row.sign == Sign::Tick;
    // Its place at the front can be taken.
    let own = row
        .color
        .as_deref()
        .filter(|_| row.face.is_some() || is_ticked);
    if let Some(own) = own.and_then(hex) {
        all.push(glyph(ns_string!("circle.fill"), &own, mtm));
    }
    if let Some(badge) = &row.badge {
        // Only new messages are a dot, and what is for this person has a number.
        let words = string(badge.count.as_deref().unwrap_or("•"));
        let badge = label(&words, headline, 1, |p| p.accent_text, mtm);
        all.push(Retained::into_super(badge));
    }
    match (row.check, row.sign) {
        (Some(true), Sign::One) => {
            let ink = color(|p| p.accent_text);
            all.push(glyph(ns_string!("checkmark"), &ink, mtm));
        }
        (Some(is_on), Sign::Switch) => {
            let switch = UISwitch::new(mtm);
            switch.setOn(is_on);
            switch.setOnTintColor(Some(&color(|p| p.accent)));
            // A tap goes to the row, which comes back with the new value.
            switch.setUserInteractionEnabled(false);
            all.push(Retained::into_super(Retained::into_super(switch)));
        }
        _ => {}
    }
    if row.more.is_some() {
        let row = row.clone();
        let run = move || {
            if let Some(more) = meant(|| Some(row.clone())).and_then(|row| row.more) {
                app::act(&more, &Typed::default());
            }
        };
        let tap = action("", Some("ellipsis"), run, mtm);
        let button = UIButton::buttonWithType_primaryAction(UIButtonType::System, Some(&tap), mtm);
        for side in [button.widthAnchor(), button.heightAnchor()] {
            side.constraintGreaterThanOrEqualToConstant(TARGET)
                .setActive(true);
        }
        all.push(Retained::into_super(Retained::into_super(button)));
    }
    if all.is_empty() {
        return None;
    }
    let bar = UIStackView::new(mtm);
    bar.setAlignment(UIStackViewAlignment::Center);
    bar.setSpacing(f64::from(tokens::space(2)));
    for one in &all {
        bar.addArrangedSubview(one);
    }
    // A cell takes the size that this has, and doesn't ask for one.
    let size = bar.systemLayoutSizeFittingSize(NSSize::new(0., 0.));
    bar.setFrame(NSRect::new(NSPoint::new(0., 0.), size));
    bar.setAccessibilityElementsHidden(true, mtm);
    Some(Retained::into_super(bar))
}

fn glyph(name: &NSString, ink: &UIColor, mtm: MainThreadMarker) -> Retained<UIView> {
    let image = UIImageView::new(mtm);
    image.setImage(symbol(name).as_deref());
    // SAFETY: a plain setter, and an image view takes any color.
    unsafe { image.setTintColor(Some(ink)) };
    Retained::into_super(image)
}

/// What VoiceOver says and does for a whole row.
fn speak(cell: &UITableViewCell, row: &Row, when: Option<&str>, mtm: MainThreadMarker) {
    let spoken = row.spoken();
    // A mere line between others is passed over.
    cell.setAccessibilityElementsHidden(spoken.is_empty(), mtm);
    let spoken = when.map_or(spoken.clone(), |when| format!("{spoken}, {when}"));
    cell.setAccessibilityLabel(Some(&string(&spoken)), mtm);
    // SAFETY: constants on every iOS.
    let (button, header, none, turns, chosen) = unsafe {
        (
            UIAccessibilityTraitButton,
            UIAccessibilityTraitHeader,
            UIAccessibilityTraitNone,
            UIAccessibilityTraitToggleButton,
            UIAccessibilityTraitSelected,
        )
    };
    let mut traits = match (&row.tap, row.is_heading) {
        (Some(_), _) => button,
        (None, true) => header,
        (None, false) => none,
    };
    let mut value = None;
    match (row.check, row.sign) {
        (Some(true), Sign::One) => traits |= chosen,
        // VoiceOver makes "on" and "off" of these.
        (Some(is_on), Sign::Switch) => {
            traits |= turns;
            value = Some(if is_on { "1" } else { "0" });
        }
        (Some(is_ticked), Sign::Tick) => {
            value = Some(if is_ticked { "ticked" } else { "not ticked" });
        }
        (Some(false), Sign::One) | (None, _) => {}
    }
    cell.setAccessibilityTraits(traits, mtm);
    cell.setAccessibilityValue(value.map(string).as_deref(), mtm);
    offer(cell, row.more.as_ref(), mtm);
}

/// Has VoiceOver offer what the button at the end of a row does, which it can't reach.
pub fn offer(cell: &UITableViewCell, more: Option<&Action>, mtm: MainThreadMarker) {
    let more = more.map(|more| {
        let more = more.clone();
        let run = RcBlock::new(move |_: NonNull<UIAccessibilityCustomAction>| {
            app::act(&more, &Typed::default());
            Bool::YES
        });
        // SAFETY: a valid block, which UIKit copies and calls on the main thread.
        let more = unsafe {
            UIAccessibilityCustomAction::initWithName_actionHandler(
                mtm.alloc(),
                ns_string!("More"),
                RcBlock::as_ptr(&run),
            )
        };
        NSArray::from_retained_slice(&[more])
    });
    cell.setAccessibilityCustomActions(more.as_deref(), mtm);
}

/// Has all rows in view drawn again.
pub fn repaint(table: &UITableView) {
    // The one with the fields of a page has no name, and stays as it is.
    again(table, |cell| cell.reuseIdentifier().is_some());
}

/// Has the rows drawn again that still waited for a picture.
pub fn paint(table: &UITableView) {
    again(table, |cell| cell.tag() == 1);
}

fn again(table: &UITableView, which: impl Fn(&UITableViewCell) -> bool) {
    let Some(seen) = table.indexPathsForVisibleRows() else {
        return;
    };
    let waits = |path: &Retained<NSIndexPath>| {
        let cell = table.cellForRowAtIndexPath(path);
        cell.is_some_and(|cell| which(&cell))
    };
    let paths: Vec<_> = seen.to_vec().into_iter().filter(waits).collect();
    if !paths.is_empty() {
        table.reconfigureRowsAtIndexPaths(&NSArray::from_retained_slice(&paths));
    }
}

/// Draws the rows again that differ, of two lists with the same ones.
fn change(table: &UITableView, old: &[Row], new: &[Row]) {
    let each = old.iter().zip(new).enumerate();
    let changed = each.filter(|(_, (old, new))| old != new);
    let paths = changed.map(|(at, _)| NSIndexPath::indexPathForRow_inSection(at as NSInteger, 1));
    let paths: Vec<_> = paths.collect();
    if !paths.is_empty() {
        table.reconfigureRowsAtIndexPaths(&NSArray::from_retained_slice(&paths));
    }
}

/// The row that says what is happening.
fn say(cell: &UITableViewCell, status: &str, mtm: MainThreadMarker) {
    let content = UIListContentConfiguration::cellConfiguration(mtm);
    content.setText(Some(&string(status)));
    // SAFETY: a constant on every iOS.
    let body = unsafe { UIFontTextStyleBody };
    text(&content.textProperties(), body, 0, |p| p.accent_text);
    cell.setAccessoryView(None);
    cell.setTag(0);
    cell.setAccessibilityElementsHidden(false, mtm);
    cell.setAccessibilityLabel(None, mtm);
    cell.setAccessibilityValue(None, mtm);
    cell.setAccessibilityCustomActions(None, mtm);
    finish(cell, &content, false);
    // SAFETY: a constant on every iOS.
    cell.setAccessibilityTraits(unsafe { UIAccessibilityTraitNone }, mtm);
    cell.setAccessibilityHint(None, mtm);
}

fn finish(cell: &UITableViewCell, content: &UIListContentConfiguration, can_tap: bool) {
    cell.setContentConfiguration(Some(ProtocolObject::from_ref(content)));
    dress(cell, can_tap);
}

fn dress(cell: &UITableViewCell, can_tap: bool) {
    cell.setBackgroundColor(Some(&color(|p| p.surface_1)));
    cell.setSelectionStyle(if can_tap {
        UITableViewCellSelectionStyle::Default
    } else {
        UITableViewCellSelectionStyle::None
    });
}

impl List {
    pub fn new(view: &View, place: Place, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ListIvars {
            view: RefCell::new(view.clone()),
            place,
            was_seen: Cell::new(false),
            finger: OnceCell::new(),
            ended: Cell::new(None),
            moves: RefCell::default(),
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
        screen::dress(
            &self.navigationItem(),
            &shape,
            self.ivars().place,
            self.mtm(),
        );
    }

    fn search(&self) -> Option<Kind> {
        let view = self.ivars().view.borrow();
        let mut fields = view.shape.fields.iter().copied();
        fields.find(|kind| kind.is_search())
    }

    fn add_search(&self, kind: Kind) {
        let mtm = self.mtm();
        let search = UISearchController::initWithSearchResultsController(mtm.alloc(), None);
        // This list shows the results itself, so they must stay clear and tappable.
        search.setObscuresBackgroundDuringPresentation(false);
        search.setHidesNavigationBarDuringPresentation(false);
        let bar = search.searchBar();
        let label = string(kind.label());
        bar.setPlaceholder(Some(&label));
        bar.setText(Some(&string(&app::searched())));
        let field = bar.searchTextField();
        field.setTextColor(Some(&color(|p| p.text)));
        field.setAccessibilityLabel(Some(&label), mtm);
        // UIKit holds it weakly, and this controller's navigation item owns the search. After
        // the text, which would be reported otherwise.
        search.setSearchResultsUpdater(Some(ProtocolObject::from_ref(self)));
        let item = self.navigationItem();
        item.setSearchController(Some(&search));
        item.setHidesSearchBarWhenScrolling(false);
        // Newer versions of iOS would otherwise move it to the bottom edge.
        item.setPreferredSearchBarPlacement(UINavigationItemSearchBarPlacement::Stacked);
        // Keeps the search on this screen when a result is opened over it.
        self.setDefinesPresentationContext(true);
    }

    /// The words can be others than those that someone typed, such as an earlier search.
    fn follow_search(&self) {
        let is_front = self.view().is_some_and(|view| view.window().is_some());
        let search = self.navigationItem().searchController();
        let Some(search) = search.filter(|_| is_front) else {
            return;
        };
        let (bar, words) = (search.searchBar(), app::searched());
        if bar.text().is_none_or(|text| text.to_string() != words) {
            bar.setText(Some(&string(&words)));
        }
    }

    fn row(&self, path: &NSIndexPath) -> Option<Row> {
        let at = usize::try_from(path.row()).ok()?;
        let view = self.ivars().view.borrow();
        view.rows.get(at).filter(|_| path.section() == 1).cloned()
    }

    fn watch(&self, table: &UITableView) {
        // SAFETY: this has the method, and UIKit holds it weakly.
        let finger = unsafe {
            UILongPressGestureRecognizer::initWithTarget_action(
                self.mtm().alloc(),
                Some(self),
                Some(sel!(touched:)),
            )
        };
        finger.setMinimumPressDuration(0.);
        finger.setCancelsTouchesInView(false);
        finger.setDelaysTouchesEnded(false);
        finger.setDelegate(Some(ProtocolObject::from_ref(self)));
        table.addGestureRecognizer(&finger);
        let _ = self.ivars().finger.set(finger);
    }

    /// Whether a finger is on the list now, or its row isn't chosen yet. UIKit is asked, because a
    /// list that goes away under a finger doesn't hear of its end.
    fn is_touched(&self) -> bool {
        let finger = self.ivars().finger.get();
        let is_down = finger.is_some_and(|finger| {
            matches!(
                state(finger),
                UIGestureRecognizerState::Began | UIGestureRecognizerState::Changed
            )
        });
        let ended = self.ivars().ended.get();
        is_down || ended.is_some_and(|ended| ended.elapsed() < AFTER)
    }

    /// For a finger that comes down now, that far below the top of the list.
    fn instead(&self, height: f64) -> Option<Instead> {
        let meant = self.ivars().moves.borrow().meant(height, Instant::now());
        match meant {
            Meant::Now => None,
            Meant::Row(id) => {
                let view = self.ivars().view.borrow();
                let row = view.rows.iter().find(|row| row.id == id);
                Some(Instead(row.cloned()))
            }
        }
    }

    /// Where the rows of `old` are on the screen.
    fn places(table: &UITableView, old: &[Row]) -> Vec<Stood> {
        let top = table.contentOffset().y;
        let seen = table.indexPathsForVisibleRows();
        let seen = seen.map_or_else(Vec::new, |seen| seen.to_vec());
        let seen = seen.into_iter().filter(|path| path.section() == 1);
        let places = seen.filter_map(|path| {
            let row = old.get(usize::try_from(path.row()).ok()?)?;
            let place = table.rectForRowAtIndexPath(&path);
            Some(Stood {
                id: row.id,
                top: place.origin.y - top,
                bottom: place.origin.y + place.size.height - top,
            })
        });
        places.collect()
    }

    /// False if `view` is another screen.
    pub fn show(&self, view: &View) -> bool {
        let old = self.ivars().view.borrow().clone();
        if !screen::is_same(&old.shape, &view.shape, self.ivars().place) {
            return false;
        }
        if old == *view {
            if let Some(table) = self.tableView().filter(|_| self.isViewLoaded()) {
                paint(&table);
            }
            return true;
        }
        let kinds = |view: &View| {
            let each = view.rows.iter().map(|row| (row.id, kind(row)));
            each.collect::<Vec<_>>()
        };
        let is_other = old.status != view.status || kinds(&old) != kinds(view);
        // UIKit forgets a touch when it loads the rows again, and until then both the rows and
        // what they do stay as they are. `over` brings this back.
        if is_other && self.is_touched() {
            WAITS.set(true);
            return true;
        }
        // Before the rows are others: UIKit may ask for them to tell where they are.
        let table = self.isViewLoaded().then(|| self.tableView()).flatten();
        if let Some(table) = table.as_ref().filter(|_| is_other) {
            let were = Self::places(table, &old.rows);
            let mut moves = self.ivars().moves.borrow_mut();
            moves.moved(were, Instant::now());
        }
        self.ivars().view.replace(view.clone());
        if old.shape != view.shape {
            self.dress();
        }
        let Some(table) = table else {
            return true;
        };
        self.follow_search();
        if is_other {
            // It keeps its place.
            table.reloadData();
        } else {
            // The cells stay, and with them a finger that is just pressing one. Loading them all
            // again could lose that whenever somebody comes or goes.
            change(&table, &old.rows, &view.rows);
        }
        let is_new = old.status != view.status && table.window().is_some();
        if let Some(status) = view.status.as_ref().filter(|_| is_new) {
            speech::say(status, self.mtm());
        }
        true
    }
}
