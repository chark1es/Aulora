//! The messages of a conversation or a thread, with the field below them.
//!
//! The client knows the messages, and the table only their names. While someone scrolls, the
//! table keeps its rows as they are, and takes the new ones when it rests.
use std::cell::{Cell, OnceCell, RefCell};

use aulora_screens::{
    aim,
    chat::{Does, Field, Hint, Key, Room},
    naming::Offer,
    view::{Action, Button, Typed, View},
};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::{action, weakly};
use aulora_ui_uikit::rows::changes;
use aulora_ui_uikit::theme::{Role, color, font, label, letter, string};
use aulora_ui_uikit::{input, speech};
use block2::StackBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_foundation::{
    NSArray, NSIndexPath, NSInteger, NSItemProvider, NSPoint, NSRect, NSSize, NSString, ns_string,
};
use objc2_ui_kit::{
    NSDirectionalEdgeInsets, NSIndexPathUIKitAdditions, NSLayoutConstraint,
    NSObjectUIAccessibility, UIButton, UIButtonConfiguration, UIContentSizeCategoryAdjusting,
    UIContentSizeCategoryIsAccessibilityCategory, UIControlEvents, UIDragDropSession as _,
    UIDropInteraction, UIDropInteractionDelegate, UIDropOperation, UIDropProposal, UIDropSession,
    UIFontTextStyleBody, UIFontTextStyleFootnote, UIImage, UILabel, UILayoutConstraintAxis, UIMenu,
    UIMenuElement, UIScrollView, UIScrollViewDelegate, UIScrollViewKeyboardDismissMode,
    UIStackView, UIStackViewAlignment, UISwipeGestureRecognizer, UISwipeGestureRecognizerDirection,
    UISwitch, UITableView, UITableViewCell, UITableViewCellSeparatorStyle, UITableViewDataSource,
    UITableViewDelegate, UITableViewRowAnimation, UITableViewScrollPosition, UITableViewStyle,
    UITextView, UITextViewDelegate, UITraitEnvironment, UIUserInterfaceLayoutDirection, UIView,
    UIViewController,
};

use crate::app;
use crate::entry::Entry;
use crate::going::List;
use crate::message::Message;
use crate::pick::{self, Goal, Origin};
use crate::screen::{self, Place};
use crate::touches::{self, Aimed, Instead, Touches};

/// The least that a finger hits, and the field's height with one line, in points.
pub const TARGET: f64 = 44.;
/// The field grows to this many lines, then scrolls.
const LINES: f64 = 5.;
/// How much of the height between the title and the keyboard it takes at most, so that very large
/// letters leave some for the messages.
const SHARE: f64 = 0.4;
const ALSO: &str = "Also send to channel";
/// Rows from the start of the list at which older ones are loaded.
const NEAR: usize = 10;

/// A line of text that takes no room while it has nothing to say.
pub struct Line {
    pub frame: Retained<UIStackView>,
    text: Retained<UILabel>,
}

impl Line {
    pub fn new(ink: Role, lines: NSInteger, mtm: MainThreadMarker) -> Self {
        // SAFETY: a constant on every iOS.
        let small = unsafe { UIFontTextStyleFootnote };
        let text = label(ns_string!(""), small, lines, ink, mtm);
        let frame = UIStackView::new(mtm);
        frame.setAlignment(UIStackViewAlignment::Center);
        let (edge, gap) = (f64::from(tokens::space(4)), f64::from(tokens::space(1)));
        frame.setLayoutMarginsRelativeArrangement(true);
        frame.setDirectionalLayoutMargins(NSDirectionalEdgeInsets {
            top: gap,
            leading: edge,
            bottom: gap,
            trailing: edge,
        });
        frame.addArrangedSubview(&text);
        frame.setHidden(true);
        Self { frame, text }
    }

    /// Whether that was new.
    pub fn say(&self, words: Option<&str>) -> bool {
        let old = self.text.text().map(|text| text.to_string());
        let old = old.filter(|_| !self.frame.isHidden());
        if old.as_deref() == words {
            return false;
        }
        self.text.setText(words.map(string).as_deref());
        self.frame.setHidden(words.is_none());
        true
    }
}

struct Parts {
    status: Line,
    table: Retained<UITableView>,
    touches: Touches,
    typing: Line,
    /// Why nobody can write here, in place of the field.
    refusal: Line,
    problem: Line,
    /// What the text is for, with a button that gives it up.
    cue: Line,
    /// Names for what someone is typing, in one line that scrolls sideways.
    names: Retained<UIScrollView>,
    names_row: Retained<UIStackView>,
    /// What goes with the message.
    files: List,
    /// Whether a reply goes to the channel too.
    also: Line,
    also_switch: Retained<UISwitch>,
    /// Over the list, at its end.
    jumps: Retained<UIStackView>,
    /// Adds files. It isn't there while nobody can.
    add: Retained<UIButton>,
    /// The field and its buttons.
    bar: Retained<UIStackView>,
    /// Under the field, for the buttons while the letters are very large. Hidden otherwise.
    foot: Retained<UIStackView>,
    field: Retained<Entry>,
    hint: Retained<UILabel>,
    height: Retained<NSLayoutConstraint>,
    send: Retained<UIButton>,
}

/// The first row in view, and how much of it is above the list. Nothing means the end.
type Reading = Option<(i64, f64)>;

pub struct TalkIvars {
    room: Room,
    /// Never borrowed across a call to UIKit, like everything else here.
    view: RefCell<View>,
    parts: OnceCell<Parts>,
    /// The rows that the table has.
    keys: RefCell<Vec<Key>>,
    /// The rows that it should have. They differ while someone scrolls.
    latest: RefCell<Vec<Key>>,
    is_edit: Cell<bool>,
    offers: RefCell<Vec<Offer>>,
    /// The buttons over the list.
    jumps: RefCell<Vec<Button>>,
    /// Where the caret was, as it was said.
    caret: Cell<Option<usize>>,
    /// Newer messages exist that aren't in the list, so its end isn't where new ones come.
    behind: Cell<bool>,
    reading: Cell<Reading>,
    /// The table's size at the last layout.
    size: Cell<(f64, f64)>,
    /// The last row whose end was in view, as it was said.
    looked: Cell<Option<Option<i64>>>,
    /// Someone wants to write, once the screen stands still.
    writes: Cell<bool>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraTalk"]
    #[ivars = TalkIvars]
    pub struct Talk;

    impl Talk {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            self.build();
            self.refresh();
        }

        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            app::soon();
        }

        #[unsafe(method(viewWillDisappear:))]
        fn view_will_disappear(&self, animated: bool) {
            self.leave();
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewWillDisappear: animated] };
        }

        /// Also after the letters got another size, because UIKit notes what is asked here.
        #[unsafe(method(viewWillLayoutSubviews))]
        fn view_will_layout_subviews(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewWillLayoutSubviews] };
            self.arrange();
        }

        /// The keyboard came or went, the phone was turned, or the field grew.
        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            let Some(parts) = self.parts() else { return };
            self.fit();
            let size = parts.table.bounds().size;
            let size = (size.width, size.height);
            if self.ivars().size.replace(size) != size && !self.is_scrolling() {
                self.go(self.ivars().reading.get());
            }
        }

        /// To whoever can read along here.
        #[unsafe(method(swiped:))]
        fn swiped(&self, _: &UISwipeGestureRecognizer) {
            let room = &self.ivars().room;
            let members = Action::OpenMembers(room.account, room.channel.clone());
            app::act(&members, &Typed::default());
        }
    }

    unsafe impl NSObjectProtocol for Talk {}

    /// The field scrolls too, and reports here as well.
    unsafe impl UIScrollViewDelegate for Talk {
        // UIKit also calls this in the middle of changes to the list, so nothing is done yet.
        #[unsafe(method(scrollViewDidScroll:))]
        fn scrolled(&self, _: &UIScrollView) {
            app::soon();
        }

        #[unsafe(method(scrollViewWillBeginDragging:))]
        fn scrolls(&self, what: &UIScrollView) {
            self.moved(what);
        }

        #[unsafe(method(scrollViewDidEndDragging:willDecelerate:))]
        fn let_go(&self, what: &UIScrollView, _: bool) {
            self.moved(what);
            app::soon();
        }

        #[unsafe(method(scrollViewDidEndDecelerating:))]
        fn rests(&self, what: &UIScrollView) {
            self.moved(what);
            app::soon();
        }
    }

    unsafe impl UITextViewDelegate for Talk {
        /// Text that is still being composed counts too, so that nothing of it is lost. The
        /// client doesn't touch the field as long as both have the same text.
        #[unsafe(method(textViewDidChange:))]
        fn typed(&self, field: &UITextView) {
            self.fit();
            app::write(&self.ivars().room, field.text().to_string());
        }

        #[unsafe(method(textViewDidChangeSelection:))]
        fn selected_text(&self, _: &UITextView) {
            app::soon();
        }
    }

    /// Files of another app can be dropped anywhere in the conversation. Words go to the field,
    /// which takes them by itself.
    unsafe impl UIDropInteractionDelegate for Talk {
        #[unsafe(method(dropInteraction:canHandleSession:))]
        fn may_drop(
            &self,
            _: &UIDropInteraction,
            session: &ProtocolObject<dyn UIDropSession>,
        ) -> bool {
            let takes = |parts: &Parts| parts.field.takes_files();
            self.parts().is_some_and(takes) && !dropped(session).is_empty()
        }

        /// UIKit drops nothing without an answer to this.
        #[unsafe(method_id(dropInteraction:sessionDidUpdate:))]
        fn hovers(
            &self,
            _: &UIDropInteraction,
            _: &ProtocolObject<dyn UIDropSession>,
        ) -> Retained<UIDropProposal> {
            UIDropProposal::initWithDropOperation(self.mtm().alloc(), UIDropOperation::Copy)
        }

        #[unsafe(method(dropInteraction:performDrop:))]
        fn drops(&self, _: &UIDropInteraction, session: &ProtocolObject<dyn UIDropSession>) {
            let goal = Goal::Message(self.ivars().room.clone());
            app::photos(&goal, dropped(session));
        }
    }

    unsafe impl UITableViewDataSource for Talk {
        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn rows(&self, _: &UITableView, _: NSInteger) -> NSInteger {
            self.ivars().keys.borrow().len() as NSInteger
        }

        #[unsafe(method_id(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
            let id = ns_string!("message");
            let cell = table.dequeueReusableCellWithIdentifier_forIndexPath(id, path);
            if let Some(message) = cell.downcast_ref::<Message>() {
                let place = self.key(path).and_then(|id| self.now_at(id));
                let said = place.and_then(|at| app::said(&self.ivars().room, at));
                message.show(&self.ivars().room, said.as_ref());
            }
            cell
        }
    }

    unsafe impl UITableViewDelegate for Talk {
        /// UIKit makes a cell before it is in view, and what it waited for can have come since.
        #[unsafe(method(tableView:willDisplayCell:forRowAtIndexPath:))]
        fn appears(&self, _: &UITableView, cell: &UITableViewCell, _: &NSIndexPath) {
            if let Some(message) = cell.downcast_ref::<Message>() {
                message.paint();
            }
        }

        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn selected(&self, table: &UITableView, path: &NSIndexPath) {
            table.deselectRowAtIndexPath_animated(path, false);
            let choose = self.key(path).and_then(|id| self.choose(id));
            if let Some(choose) = touches::tap(choose) {
                app::act(&choose, &Typed::default());
            }
        }
    }
);

/// The files in what someone drags.
fn dropped(session: &ProtocolObject<dyn UIDropSession>) -> Vec<Retained<NSItemProvider>> {
    let items = session.items().to_vec();
    let all = items.iter().map(|item| item.itemProvider());
    all.filter(|one| pick::kind(one).is_some()).collect()
}

pub fn path(row: usize) -> Retained<NSIndexPath> {
    NSIndexPath::indexPathForRow_inSection(row as NSInteger, 0)
}

pub fn paths(rows: &[usize]) -> Retained<NSArray<NSIndexPath>> {
    let paths: Vec<_> = rows.iter().map(|row| path(*row)).collect();
    NSArray::from_retained_slice(&paths)
}

/// A line of buttons that scrolls sideways, and what the buttons go into.
pub fn names(mtm: MainThreadMarker) -> (Retained<UIScrollView>, Retained<UIStackView>) {
    let scroll = UIScrollView::new(mtm);
    scroll.setShowsHorizontalScrollIndicator(false);
    scroll.setHidden(true);
    let row = UIStackView::new(mtm);
    row.setTranslatesAutoresizingMaskIntoConstraints(false);
    scroll.addSubview(&row);
    let (content, frame) = (scroll.contentLayoutGuide(), scroll.frameLayoutGuide());
    let edge = f64::from(tokens::space(2));
    let limits = [
        row.topAnchor()
            .constraintEqualToAnchor(&content.topAnchor()),
        row.bottomAnchor()
            .constraintEqualToAnchor(&content.bottomAnchor()),
        row.leadingAnchor()
            .constraintEqualToAnchor_constant(&content.leadingAnchor(), edge),
        row.trailingAnchor()
            .constraintEqualToAnchor_constant(&content.trailingAnchor(), -edge),
        // As high as its buttons, so that it only scrolls sideways.
        row.heightAnchor()
            .constraintEqualToAnchor(&frame.heightAnchor()),
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
    (scroll, row)
}

impl Aimed for Talk {
    fn stands(&self) -> Vec<aim::Place> {
        let Some(parts) = self.parts() else {
            return vec![];
        };
        let name = |at: usize| self.ivars().keys.borrow().get(at).map(|(id, _)| *id);
        touches::places(&parts.table, 0, name)
    }

    fn instead(&self, id: i64) -> Instead {
        Instead {
            tap: self.choose(id),
            ..Instead::default()
        }
    }
}

impl Talk {
    pub fn new(view: &View, room: &Room, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TalkIvars {
            room: room.clone(),
            view: RefCell::new(view.clone()),
            parts: OnceCell::new(),
            keys: RefCell::default(),
            latest: RefCell::default(),
            is_edit: Cell::new(false),
            offers: RefCell::default(),
            jumps: RefCell::default(),
            caret: Cell::new(None),
            behind: Cell::new(false),
            reading: Cell::new(None),
            size: Cell::new((0., 0.)),
            looked: Cell::new(None),
            writes: Cell::new(false),
        });
        // SAFETY: UIViewController's plain initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.dress();
        this
    }

    fn dress(&self) {
        let shape = self.ivars().view.borrow().shape.clone();
        self.setTitle(Some(&string(&shape.title)));
        screen::dress(&self.navigationItem(), &shape, Place::Above, self.mtm());
    }

    fn parts(&self) -> Option<&Parts> {
        self.ivars().parts.get()
    }

    /// The name of the table's row.
    fn key(&self, path: &NSIndexPath) -> Option<i64> {
        let at = usize::try_from(path.row()).ok()?;
        self.ivars().keys.borrow().get(at).map(|(id, _)| *id)
    }

    /// Where the client has this row now.
    fn now_at(&self, id: i64) -> Option<usize> {
        let latest = self.ivars().latest.borrow();
        latest.iter().position(|(own, _)| *own == id)
    }

    /// Where the table has it.
    fn row(&self, id: i64) -> Option<usize> {
        let keys = self.ivars().keys.borrow();
        keys.iter().position(|(own, _)| *own == id)
    }

    /// What a tap on the message with this name does. Nothing if it is gone.
    fn choose(&self, id: i64) -> Option<Action> {
        let room = &self.ivars().room;
        let said = self.now_at(id).and_then(|at| app::said(room, at))?;
        Some(Action::Message(room.clone(), said.message, Does::Choose))
    }

    /// Somebody scrolls the messages, or has. The field scrolls too.
    fn moved(&self, what: &UIScrollView) {
        if let Some(parts) = self.parts()
            && what.downcast_ref::<UITableView>().is_some()
        {
            parts.touches.moved();
        }
    }

    fn is_scrolling(&self) -> bool {
        let moves = |parts: &Parts| {
            let table = &parts.table;
            table.isTracking() || table.isDragging() || table.isDecelerating()
        };
        self.parts().is_some_and(moves)
    }

    /// False if `view` is another screen.
    pub fn show(&self, view: &View) -> bool {
        if view.shape.room.as_ref() != Some(&self.ivars().room) {
            return false;
        }
        let old = self.ivars().view.replace(view.clone());
        if old.shape != view.shape {
            self.dress();
        }
        self.refresh();
        true
    }

    fn build(&self) {
        let mtm = self.mtm();
        // SAFETY: a constant on every iOS.
        let body = unsafe { UIFontTextStyleBody };
        let table =
            UITableView::initWithFrame_style(mtm.alloc(), NSRect::ZERO, UITableViewStyle::Plain);
        table.setBackgroundColor(Some(&color(|p| p.chat)));
        table.setSeparatorStyle(UITableViewCellSeparatorStyle::None);
        table.setKeyboardDismissMode(UIScrollViewKeyboardDismissMode::Interactive);
        table.setEstimatedRowHeight(72.);
        table.setAccessibilityLabel(Some(ns_string!("Messages")), mtm);
        speech::has_rows(&table, false, mtm);
        // SAFETY: the class is a UITableViewCell. UIKit holds the data source and the delegate
        // weakly, and this controller owns the table.
        unsafe {
            table.registerClass_forCellReuseIdentifier(
                Some(Message::class()),
                ns_string!("message"),
            );
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        table.setDataSource(Some(ProtocolObject::from_ref(self)));
        self.lead_to_members(&table);

        let gap = f64::from(tokens::space(2));
        let field = Entry::new(&self.ivars().room, mtm);
        field.setFont(Some(&font(body)));
        field.setAdjustsFontForContentSizeCategory(true);
        field.setTextColor(Some(&color(|p| p.text)));
        field.setBackgroundColor(Some(&color(|p| p.surface_2)));
        field.setAccessibilityLabel(Some(ns_string!("Message")), mtm);
        // SAFETY: the delegate is held weakly, and this controller owns the field.
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(self))) };
        let height = field.heightAnchor().constraintEqualToConstant(TARGET);
        // The field's label says it already.
        let hint = label(ns_string!("Message"), body, 1, |p| p.text_muted, mtm);
        hint.setIsAccessibilityElement(false, mtm);
        hint.setTranslatesAutoresizingMaskIntoConstraints(false);
        field.addSubview(&hint);

        let send = self.button("Send", true, Self::send);
        let across = UILayoutConstraintAxis::Horizontal;
        send.setContentHuggingPriority_forAxis(1000., across);
        send.setContentCompressionResistancePriority_forAxis(1000., across);
        let bar = UIStackView::new(mtm);
        bar.setAlignment(UIStackViewAlignment::Bottom);
        bar.setSpacing(gap);
        bar.setLayoutMarginsRelativeArrangement(true);
        let edge = f64::from(tokens::space(4));
        bar.setDirectionalLayoutMargins(NSDirectionalEdgeInsets {
            top: gap,
            leading: edge,
            bottom: gap,
            trailing: edge,
        });
        let add = self.adder();
        add.setContentHuggingPriority_forAxis(1000., across);
        add.setContentCompressionResistancePriority_forAxis(1000., across);
        bar.addArrangedSubview(&add);
        bar.addArrangedSubview(&field);
        bar.addArrangedSubview(&send);
        let foot = UIStackView::new(mtm);
        // It takes the room between the two buttons.
        foot.addArrangedSubview(&UIView::new(mtm));
        foot.setHidden(true);
        bar.addArrangedSubview(&foot);

        let cue = Line::new(|p| p.text, 2, mtm);
        let cancel = self.button("Cancel", false, |talk: &Self| {
            app::cancel(&talk.ivars().room)
        });
        cancel.setContentHuggingPriority_forAxis(1000., across);
        cancel.setContentCompressionResistancePriority_forAxis(1000., across);
        cue.frame.addArrangedSubview(&cancel);
        let also = Line::new(|p| p.text, 0, mtm);
        let also_switch = UISwitch::new(mtm);
        also_switch.setOnTintColor(Some(&color(|p| p.accent)));
        also_switch.setAccessibilityLabel(Some(&string(ALSO)), mtm);
        let turned = weakly(self, |talk: &Self| {
            if let Some(parts) = talk.parts() {
                app::also(&talk.ivars().room, parts.also_switch.isOn());
            }
        });
        also_switch.addAction_forControlEvents(
            &action("", None, turned, mtm),
            UIControlEvents::ValueChanged,
        );
        also.frame.addArrangedSubview(&also_switch);
        let jumps = UIStackView::new(mtm);
        jumps.setAxis(UILayoutConstraintAxis::Vertical);
        jumps.setSpacing(f64::from(tokens::space(1)));
        jumps.setTranslatesAutoresizingMaskIntoConstraints(false);
        let (names, names_row) = names(mtm);
        let parts = Parts {
            status: Line::new(|p| p.accent_text, 0, mtm),
            touches: Touches::on(self, &table, mtm),
            table,
            typing: Line::new(|p| p.text_muted, 1, mtm),
            refusal: Line::new(|p| p.text_muted, 0, mtm),
            problem: Line::new(|p| p.danger, 0, mtm),
            cue,
            names,
            names_row,
            files: List::new(mtm),
            also,
            also_switch,
            jumps,
            add,
            bar,
            foot,
            field,
            hint,
            height,
            send,
        };
        self.place(&parts);
        self.place_jumps(&parts);
        let is_first = self.ivars().parts.set(parts).is_ok();
        assert!(is_first, "viewDidLoad runs once");
    }

    /// A swipe the other way than the one that goes back. A thread has no members of its own.
    fn lead_to_members(&self, table: &UITableView) {
        if self.ivars().room.thread.is_some() {
            return;
        }
        // SAFETY: this has the method, and UIKit holds it weakly.
        let swipe = unsafe {
            UISwipeGestureRecognizer::initWithTarget_action(
                self.mtm().alloc(),
                Some(self),
                Some(sel!(swiped:)),
            )
        };
        let mirrored = table.effectiveUserInterfaceLayoutDirection()
            == UIUserInterfaceLayoutDirection::RightToLeft;
        swipe.setDirection(if mirrored {
            UISwipeGestureRecognizerDirection::Right
        } else {
            UISwipeGestureRecognizerDirection::Left
        });
        table.addGestureRecognizer(&swipe);
    }

    fn place(&self, parts: &Parts) {
        let mtm = self.mtm();
        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.surface_1)));
        // The view keeps it, and it holds its delegate weakly.
        let new = mtm.alloc();
        let drops = UIDropInteraction::initWithDelegate(new, ProtocolObject::from_ref(self));
        root.addInteraction(ProtocolObject::from_ref(&*drops));
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        let rows: [&UIView; 10] = [
            &parts.status.frame,
            &parts.table,
            &parts.typing.frame,
            &parts.refusal.frame,
            &parts.problem.frame,
            &parts.also.frame,
            &parts.cue.frame,
            &parts.files.frame,
            &parts.names,
            &parts.bar,
        ];
        for row in rows {
            column.addArrangedSubview(row);
        }
        column.setTranslatesAutoresizingMaskIntoConstraints(false);
        root.addSubview(&column);
        let safe = root.safeAreaLayoutGuide();
        // It follows the keyboard, and rests on the safe area without one.
        let keyboard = root.keyboardLayoutGuide();
        let (field, hint) = (&parts.field, &parts.hint);
        let limits = [
            column
                .topAnchor()
                .constraintEqualToAnchor(&safe.topAnchor()),
            column
                .leadingAnchor()
                .constraintEqualToAnchor(&safe.leadingAnchor()),
            column
                .trailingAnchor()
                .constraintEqualToAnchor(&safe.trailingAnchor()),
            column
                .bottomAnchor()
                .constraintEqualToAnchor(&keyboard.topAnchor()),
            parts.height.clone(),
            // UITextView pads its text by 8 above and 5 beside.
            hint.topAnchor()
                .constraintEqualToAnchor_constant(&field.topAnchor(), 8.),
            hint.leadingAnchor()
                .constraintEqualToAnchor_constant(&field.leadingAnchor(), 5.),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
    }

    /// A button that asks where the files come from.
    fn adder(&self) -> Retained<UIButton> {
        let mtm = self.mtm();
        let choose = |from| {
            weakly(self, move |talk: &Self| {
                let has = talk.parts().map_or(0, |parts| parts.files.count());
                let goal = Goal::Message(talk.ivars().room.clone());
                app::choose(&goal, from, has);
            })
        };
        let photos = action("Photos", Some("photo"), choose(Origin::Photos), mtm);
        let documents = action("Files", Some("folder"), choose(Origin::Documents), mtm);
        let camera = action("Camera", Some("camera"), choose(Origin::Camera), mtm);
        let mut all: Vec<Retained<UIMenuElement>> = vec![Retained::into_super(photos)];
        if pick::has_camera(mtm) {
            all.push(Retained::into_super(camera));
        }
        all.push(Retained::into_super(documents));
        let menu = UIMenu::menuWithChildren(&NSArray::from_retained_slice(&all), mtm);
        let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
        look.setBaseForegroundColor(Some(&color(|p| p.accent_text)));
        look.setImage(UIImage::systemImageNamed(ns_string!("plus")).as_deref());
        let button = UIButton::buttonWithConfiguration_primaryAction(&look, None);
        button.setMenu(Some(&menu));
        button.setShowsMenuAsPrimaryAction(true);
        button.setAccessibilityLabel(Some(ns_string!("Add files")), mtm);
        let limits = [
            button
                .heightAnchor()
                .constraintGreaterThanOrEqualToConstant(TARGET),
            button
                .widthAnchor()
                .constraintGreaterThanOrEqualToConstant(TARGET),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        button
    }

    pub fn button(
        &self,
        title: &str,
        main: bool,
        run: impl Fn(&Self) + 'static,
    ) -> Retained<UIButton> {
        let mtm = self.mtm();
        let look = if main {
            let look = UIButtonConfiguration::filledButtonConfiguration(mtm);
            look.setBaseBackgroundColor(Some(&color(|p| p.accent)));
            look.setBaseForegroundColor(Some(&color(|p| p.on_accent)));
            look
        } else {
            let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
            look.setBaseForegroundColor(Some(&color(|p| p.accent_text)));
            look
        };
        letter(&look);
        let tap = action(title, None, weakly(self, run), mtm);
        let button = UIButton::buttonWithConfiguration_primaryAction(&look, Some(&tap));
        let height = button.heightAnchor();
        let height = height.constraintGreaterThanOrEqualToConstant(TARGET);
        height.setActive(true);
        button
    }

    fn send(&self) {
        let Some(parts) = self.parts() else { return };
        // A keyboard that is composing is done with that, which can change the text.
        input::end_composition(&parts.field);
        let room = &self.ivars().room;
        app::write(room, parts.field.text().to_string());
        app::send(room);
    }

    /// They lie over the messages, so that no row moves when they come.
    fn place_jumps(&self, parts: &Parts) {
        let root = self.view().expect("viewDidLoad has a view");
        root.addSubview(&parts.jumps);
        let gap = f64::from(tokens::space(3));
        let limits = [
            parts
                .jumps
                .centerXAnchor()
                .constraintEqualToAnchor(&parts.table.centerXAnchor()),
            parts
                .jumps
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&parts.table.bottomAnchor(), -gap),
        ];
        let limits = NSArray::from_retained_slice(&limits);
        NSLayoutConstraint::activateConstraints(&limits, self.mtm());
    }

    fn show_jumps(&self, parts: &Parts, new: Vec<Button>) {
        let old = self.ivars().jumps.replace(new.clone());
        if old == new {
            return;
        }
        for button in parts.jumps.arrangedSubviews().to_vec() {
            button.removeFromSuperview();
        }
        for own in new {
            let go = move |_: &Self| app::act(&own.action, &Typed::default());
            parts
                .jumps
                .addArrangedSubview(&self.button(&own.label, true, go));
        }
    }

    /// Shows the names that fit what someone types.
    fn offer(&self, new: Vec<Offer>) {
        let Some(parts) = self.parts() else { return };
        let old = self.ivars().offers.replace(new.clone());
        if old == new {
            return;
        }
        for button in parts.names_row.arrangedSubviews().to_vec() {
            button.removeFromSuperview();
        }
        for (at, offer) in new.iter().enumerate() {
            let take = move |talk: &Self| {
                if let Some(parts) = talk.parts() {
                    // The name takes the place of what a keyboard still composes.
                    input::end_composition(&parts.field);
                }
                app::complete(&talk.ivars().room, at);
            };
            let button = self.button(&offer.name, false, take);
            let spoken = string(&format!("{}, {}", offer.name, offer.kind));
            button.setAccessibilityLabel(Some(&spoken), self.mtm());
            parts.names_row.addArrangedSubview(&button);
        }
        parts.names.setHidden(new.is_empty());
        parts.names.setContentOffset(NSPoint::new(0., 0.));
        if let Some(best) = new.first().filter(|_| old.is_empty()) {
            // Someone who can't see them has to know that they are there.
            let count = new.len();
            let words = format!("{count} names above the field, first {}", best.name);
            speech::say(&words, self.mtm());
        }
    }

    /// The caret, in UTF-16 units. Nothing is completed in a selection.
    fn caret(&self) -> Option<usize> {
        let field = &self.parts()?.field;
        input::caret(field).filter(|_| field.isFirstResponder())
    }

    /// Puts the buttons under the field while the letters are very large. Beside it they would
    /// leave it no room for a single word.
    fn arrange(&self) {
        let Some(parts) = self.parts() else { return };
        // SAFETY: a plain getter, on the main thread.
        let size = unsafe { self.traitCollection().preferredContentSizeCategory() };
        let is_large = UIContentSizeCategoryIsAccessibilityCategory(&size);
        let (bar, foot) = (&parts.bar, &parts.foot);
        if foot.isHidden() != is_large {
            return;
        }
        // The field stays where it is, because it would lose the keyboard on the way.
        if is_large {
            foot.insertArrangedSubview_atIndex(&parts.add, 0);
            foot.addArrangedSubview(&parts.send);
            bar.setAxis(UILayoutConstraintAxis::Vertical);
            bar.setAlignment(UIStackViewAlignment::Fill);
        } else {
            bar.insertArrangedSubview_atIndex(&parts.add, 0);
            bar.insertArrangedSubview_atIndex(&parts.send, 2);
            bar.setAxis(UILayoutConstraintAxis::Horizontal);
            bar.setAlignment(UIStackViewAlignment::Bottom);
        }
        foot.setHidden(!is_large);
    }

    /// Makes the field as high as its text, within bounds.
    fn fit(&self) {
        let Some(parts) = self.parts() else { return };
        let field = &parts.field;
        parts.hint.setHidden(field.text().len_utf16() > 0);
        let width = field.bounds().size.width;
        if width == 0. {
            return;
        }
        let wanted = field.sizeThatFits(NSSize::new(width, f64::MAX)).height;
        // SAFETY: a plain getter.
        let line = field.font().map_or(0., |font| unsafe { font.lineHeight() });
        let inset = field.textContainerInset();
        let high = |lines: f64| line * lines + inset.top + inset.bottom;
        let column = parts.bar.superview();
        let share = column.map_or(0., |column| column.bounds().size.height * SHARE);
        let most = high(LINES).min(share).max(high(1.)).max(TARGET);
        let height = wanted.clamp(TARGET, most).ceil();
        if parts.height.constant() != height {
            parts.height.setConstant(height);
        }
    }

    /// Shows what the client has now.
    fn refresh(&self) {
        let Some(parts) = self.parts() else { return };
        let ivars = self.ivars();
        let is_seen = parts.table.window().is_some();
        let say = |words: Option<&String>, is_new: bool| {
            if let Some(words) = words.filter(|_| is_new && is_seen) {
                speech::say(words, self.mtm());
            }
        };
        // A line above them can come or go too.
        parts.touches.before();
        let status = ivars.view.borrow().status.clone();
        let is_new = parts.status.say(status.as_deref());
        say(status.as_ref(), is_new);
        let Some(board) = app::board(&ivars.room) else {
            return;
        };
        let changed = *ivars.latest.borrow() != board.keys;
        ivars.latest.replace(board.keys);
        self.take_rows();
        self.follow_hints();
        parts.typing.say(board.typing.as_deref());
        let Field {
            fill,
            cue,
            is_edit,
            refusal,
            problem,
            can_send,
            caret,
            offers,
            files,
            may_attach,
            also,
        } = board.field;
        parts.also.say(also.map(|_| ALSO));
        if let Some(on) = also.filter(|on| *on != parts.also_switch.isOn()) {
            parts.also_switch.setOn(on);
        }
        self.show_jumps(parts, board.jumps);
        let is_new = parts.problem.say(problem.as_deref());
        say(problem.as_ref(), is_new);
        let is_new = parts.cue.say(cue.as_deref());
        say(cue.as_ref(), is_new);
        if ivars.is_edit.replace(is_edit) != is_edit
            && let Some(look) = parts.send.configuration()
        {
            let title = if is_edit { "Save" } else { "Send" };
            look.setTitle(Some(&string(title)));
            parts.send.setConfiguration(Some(&look));
        }
        if parts.send.isEnabled() != can_send {
            // UIKit also shows it, and has VoiceOver say so.
            parts.send.setEnabled(can_send);
        }
        let is_new = parts.refusal.say(refusal.as_deref());
        say(refusal.as_ref(), is_new);
        parts.bar.setHidden(refusal.is_some());
        parts.add.setHidden(!may_attach);
        parts.field.take_files(may_attach);
        parts
            .files
            .show(self, ivars.room.account, files, self.mtm());
        // Pictures can have come for rows that stay as they are.
        for cell in parts.table.visibleCells().to_vec() {
            if let Some(message) = cell.downcast_ref::<Message>() {
                message.paint();
            }
        }
        self.offer(offers);
        if let Some(text) = fill {
            let words = NSString::from_str(&text);
            parts.field.setText(Some(&words));
            let end = words.len_utf16();
            let caret = caret.map_or(end, |caret| caret.min(end));
            input::set_caret(&parts.field, caret);
            self.fit();
            app::wrote(&ivars.room, text);
        }
        if changed || app::wants_look(&ivars.room) {
            app::soon();
        }
    }

    /// Gives the table the client's rows, unless someone scrolls. The place stays, or the
    /// end if someone was there.
    fn take_rows(&self) {
        let ivars = self.ivars();
        let Some(parts) = self.parts() else { return };
        let (old, new) = (ivars.keys.borrow().clone(), ivars.latest.borrow().clone());
        if old == new || parts.touches.holds() || self.is_scrolling() {
            return;
        }
        parts.touches.before();
        let was_behind = ivars.behind.replace(app::has_newer(&ivars.room));
        let reading = if old.is_empty() {
            let place = app::reading(&ivars.room);
            place.map(|(id, above)| (id, f64::from(above)))
        } else {
            match ivars.reading.get() {
                // Its end isn't the end of the conversation, so new rows don't pull along.
                None if was_behind => self.first_in_view(),
                reading => reading,
            }
        };
        let table = &parts.table;
        let has = table.numberOfRowsInSection(0) as usize;
        let changes = changes(&old, &new).filter(|_| has == old.len() && !old.is_empty());
        ivars.keys.replace(new);
        match changes {
            Some(changes) => {
                let update = StackBlock::new(|| {
                    let none = UITableViewRowAnimation::None;
                    // UIKit takes these by the old list, and the new ones by the new.
                    table.deleteRowsAtIndexPaths_withRowAnimation(&paths(&changes.gone), none);
                    table.insertRowsAtIndexPaths_withRowAnimation(&paths(&changes.new), none);
                });
                let still = StackBlock::new(|| {
                    table.performBatchUpdates_completion(Some(&update), None);
                    if !changes.changed.is_empty() {
                        table.reconfigureRowsAtIndexPaths(&paths(&changes.changed));
                    }
                });
                UIView::performWithoutAnimation(&still, self.mtm());
            }
            None => table.reloadData(),
        }
        let has = !ivars.keys.borrow().is_empty();
        speech::has_rows(table, has, self.mtm());
        self.go(reading);
    }

    /// Brings a place into view, and stays there. Nothing means the end.
    fn go(&self, reading: Reading) {
        let Some(parts) = self.parts() else { return };
        let table = &parts.table;
        self.ivars().reading.set(reading);
        let rows = self.ivars().keys.borrow().len();
        // UIKit throws on a row that isn't there.
        if rows == 0 || table.numberOfRowsInSection(0) as usize != rows {
            return;
        }
        let found = reading.and_then(|(id, above)| Some((self.row(id)?, above)));
        // Rows that weren't in view yet only have a guessed height. The first pass measures
        // those around the place, and the second one hits it.
        for _ in 0..2 {
            match found {
                Some((row, above)) => {
                    let top = table.rectForRowAtIndexPath(&path(row)).origin.y + above;
                    let inset = table.adjustedContentInset();
                    let room = table.bounds().size.height - inset.top - inset.bottom;
                    let most = (table.contentSize().height - room).max(0.);
                    let y = top.min(most) - inset.top;
                    table.setContentOffset(NSPoint::new(table.contentOffset().x, y));
                }
                None => table.scrollToRowAtIndexPath_atScrollPosition_animated(
                    &path(rows - 1),
                    UITableViewScrollPosition::Bottom,
                    false,
                ),
            }
            table.layoutIfNeeded();
        }
    }

    /// The part of the table's content that someone sees, from the top.
    fn seen(&self) -> Option<(f64, f64)> {
        let table = &self.parts()?.table;
        let inset = table.adjustedContentInset();
        let top = table.contentOffset().y + inset.top;
        let room = table.bounds().size.height - inset.top - inset.bottom;
        (room > 0.).then_some((top, top + room))
    }

    /// The table's rows in view, each with its top and its end.
    fn in_view(&self) -> Vec<(usize, f64, f64)> {
        let Some(parts) = self.parts() else {
            return vec![];
        };
        let Some(found) = parts.table.indexPathsForVisibleRows() else {
            return vec![];
        };
        let rows = found.to_vec().into_iter().map(|path| {
            let rect = parts.table.rectForRowAtIndexPath(&path);
            let top = rect.origin.y;
            (path.row() as usize, top, top + rect.size.height)
        });
        rows.collect()
    }

    fn first_in_view(&self) -> Reading {
        let (top, _) = self.seen()?;
        let rows = self.in_view();
        let (row, start, _) = rows.into_iter().find(|(_, _, end)| *end > top)?;
        let id = self.ivars().keys.borrow().get(row)?.0;
        Some((id, (top - start).max(0.)))
    }

    fn is_at_end(&self) -> bool {
        let Some(parts) = self.parts() else {
            return true;
        };
        let end = parts.table.contentSize().height;
        self.seen().is_none_or(|(_, bottom)| end - bottom < TARGET)
    }

    /// They wanted to go there themselves.
    fn has_gone(&self) {
        if let Some(parts) = self.parts() {
            parts.touches.moved();
        }
    }

    fn follow_hints(&self) {
        for hint in app::moves(&self.ivars().room) {
            match hint {
                Hint::Show(_, id) => {
                    self.go(Some((id, 0.)));
                    self.has_gone();
                    self.focus(id);
                }
                Hint::End(_) => {
                    self.go(None);
                    self.has_gone();
                }
                Hint::Write(_) => {
                    self.ivars().writes.set(true);
                    app::soon();
                }
                Hint::Ask(_, file) => {
                    if let Some(parts) = self.parts() {
                        parts.files.focus(file);
                    }
                }
                // `App::draw` has done these itself: it opens the store's page, and has 1.x's
                // files and sign-ins removed.
                Hint::Store | Hint::Leave1x { .. } | Hint::Forget1x { .. } => {}
                Hint::Say(_)
                | Hint::Copy(_)
                | Hint::CopySecret(_)
                | Hint::Share(_)
                | Hint::Authenticator(_)
                | Hint::Picture(_)
                | Hint::Files(..)
                | Hint::Open(_)
                | Hint::Save { .. }
                | Hint::OpenSaved(..)
                | Hint::Shared(_)
                | Hint::Choose(..)
                | Hint::Microphone
                | Hint::Camera
                | Hint::TakeSound
                | Hint::Float
                | Hint::Screen
                | Hint::Cue(..)
                | Hint::Tick
                | Hint::KeepCalls(_)
                | Hint::KeepHiding(_)
                | Hint::Rested => {}
            }
        }
    }

    /// VoiceOver goes to this message, if it is in view.
    fn focus(&self, id: i64) {
        let Some(parts) = self.parts() else { return };
        let cell = self.row(id);
        let cell = cell.and_then(|row| parts.table.cellForRowAtIndexPath(&path(row)));
        if let Some(cell) = cell.filter(|cell| cell.window().is_some()) {
            speech::screen_changed(&cell);
        }
    }

    /// The list rests, or has moved. Loads more where someone is near an end, and says up to
    /// where they can have read.
    pub fn later(&self) {
        let ivars = self.ivars();
        let Some(parts) = self.parts() else { return };
        let is_moving = self
            .navigationController()
            .is_some_and(|stack| stack.transitionCoordinator().is_some());
        if parts.table.window().is_none() || is_moving {
            // It comes again once the screen has appeared.
            return;
        }
        self.take_rows();
        let at_end = self.is_at_end();
        ivars
            .reading
            .set((!at_end).then(|| self.first_in_view()).flatten());
        let rows = self.in_view();
        if let Some((first, ..)) = rows.first() {
            app::near(&ivars.room, *first < NEAR, at_end);
        }
        let ended = self.seen().and_then(|(_, bottom)| {
            // Half a point, because sizes are rounded.
            let ended = rows.iter().rev().find(|(.., end)| *end <= bottom + 0.5)?;
            ivars.keys.borrow().get(ended.0).map(|(id, _)| *id)
        });
        if ivars.looked.replace(Some(ended)) != Some(ended) || app::wants_look(&ivars.room) {
            app::look(&ivars.room, ended);
        }
        if ivars.writes.take() {
            parts.field.becomeFirstResponder();
        }
        let caret = self.caret();
        if ivars.caret.replace(caret) != caret {
            app::caret(&ivars.room, caret);
        }
    }

    /// Someone goes away, and may come back after this screen is gone.
    pub fn leave(&self) {
        let ivars = self.ivars();
        if ivars.keys.borrow().is_empty() {
            return;
        }
        let reading = ivars.reading.get();
        let reading = reading.map(|(id, above)| (id, above as f32));
        app::leave_reading(&ivars.room, reading);
    }
}
