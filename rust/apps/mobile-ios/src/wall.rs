//! A board: the names of its columns, and below them the cards of the one in view. A swipe or
//! a tap on a name goes to another one.
//!
//! A long press lifts a card. If the finger goes on, it carries a copy of the card, and a gap in the
//! column shows where that would land. At the left or right edge the next column comes. If the
//! finger only lets go, the menu of the card opens, which has the same moves for whoever doesn't
//! carry. `aulora_screens::board::drag` decides what a finger means, as on Android. This isn't
//! UIKit's own drag: that one never told the table where the finger was.
//!
//! While a card is lifted, the rows stay as they are for the finger, whatever others do.
use std::cell::{Cell, OnceCell, RefCell};
use std::time::{Duration, Instant};

use aulora_api::Id;
use aulora_screens::{
    aim,
    board::{
        Detail, Tile, Wall as Shown, Walled,
        drag::{self, Edge, Side},
    },
    view::{Typed, View},
};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::{action, weakly};
use aulora_ui_uikit::rows::{Key, changes};
use aulora_ui_uikit::speech;
use aulora_ui_uikit::theme::{color, fixed, string, text};
use aulora_ui_uikit::turn;
use block2::StackBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    sel,
};
use objc2_core_foundation::CGFloat;
use objc2_foundation::{
    NSArray, NSAttributedString, NSIndexPath, NSInteger, NSMutableAttributedString, NSPoint,
    NSRange, NSRect, NSSize, ns_string,
};
use objc2_ui_kit::{
    NSForegroundColorAttributeName, NSIndexPathUIKitAdditions, NSLayoutConstraint,
    NSObjectUIAccessibility, UIAccessibilityTraitButton, UIAccessibilityTraitNone,
    UIAccessibilityTraitSelected, UIButton, UIButtonConfiguration, UIFontTextStyleBody,
    UIFontTextStyleSubheadline, UIGestureRecognizerState, UIImage, UILayoutConstraintAxis,
    UIListContentConfiguration, UILongPressGestureRecognizer, UIMenu, UIMenuElement, UIScrollView,
    UIScrollViewDelegate, UISelectionFeedbackGenerator, UIStackView, UISwipeGestureRecognizer,
    UISwipeGestureRecognizerDirection, UITableView, UITableViewAutomaticDimension, UITableViewCell,
    UITableViewDataSource, UITableViewDelegate, UITableViewRowAnimation, UITableViewScrollPosition,
    UITableViewStyle, UIUserInterfaceLayoutDirection, UIView, UIViewController,
};

use crate::app;
use crate::list;
use crate::screen::{self, Place};
use crate::talk::{Line, TARGET, names, path, paths};
use crate::touches::{self, Aimed, Instead, Touches};

/// What a row differs by.
type Look = (u64, u64, i64);

struct Parts {
    status: Line,
    /// What the filter leaves out.
    sifted: Line,
    strip: Retained<UIScrollView>,
    heads: Retained<UIStackView>,
    table: Retained<UITableView>,
    touches: Touches,
    /// Makes a card in the column in view.
    add: Retained<UIButton>,
    /// Nobody sees it. It lies behind everything, and opens the menu of a card.
    menu: Retained<UIButton>,
}

/// How the gap looks. No card does.
const GAP: Look = (u64::MAX, 0, 0);
/// So long a finger stays on a card before it lifts that, in seconds.
const LIFTS: f64 = 0.4;
/// So far it has to go then before it carries the card, in points.
const STILL: f64 = 8.;
/// Near the top or the bottom the cards scroll, at most so many points with each step.
const SCROLL: f64 = 12.;
const STEP: Duration = Duration::from_millis(16);
/// iOS counts in whole milliseconds, so something can come this much too early.
const SOON: Duration = Duration::from_millis(2);

/// What a finger has lifted. Its places are those of the whole screen.
struct Hand {
    id: i64,
    card: Id,
    height: f64,
    /// Where the finger was when it lifted the card, and where it is.
    from: NSPoint,
    at: NSPoint,
    /// How far it is from the middle of the card.
    grip: NSPoint,
    /// The rows have just moved, and this isn't the card that lies under the finger. It has a menu,
    /// and nobody carries it.
    stays: bool,
    /// The copy, once the finger carries it. The row itself is a gap then.
    copy: Option<Retained<UIView>>,
}

thread_local! {
    /// The board that a finger carries a card over. There is one at a time.
    static WAITS: RefCell<Option<Weak<Wall>>> = const { RefCell::new(None) };
}

/// Something may be due, also if the finger rests.
fn look_again(_: u64) {
    let wall = WAITS.with_borrow(|wall| wall.as_ref().and_then(Weak::load));
    if let Some(wall) = wall {
        wall.is_due();
    }
}

/// Tells iOS's own log how far a card is that somebody carries, for a check that finds it elsewhere.
/// Only in a build for checks, and nothing about the card.
#[cfg(debug_assertions)]
fn trace(step: &str) {
    use objc2_foundation::NSString;

    unsafe extern "C-unwind" {
        fn NSLog(format: &NSString, ...);
    }
    let step = string(&format!("aulora drag: {step}"));
    // SAFETY: a format without any `%`, so there is nothing more to give.
    unsafe { NSLog(&step) };
}

#[cfg(not(debug_assertions))]
fn trace(_: &str) {}

pub struct WallIvars {
    account: u64,
    board: Id,
    /// Never borrowed across a call to UIKit, like everything else here.
    view: RefCell<View>,
    parts: OnceCell<Parts>,
    wall: RefCell<Option<Shown>>,
    /// The column that the table shows, and its rows.
    column: RefCell<String>,
    keys: RefCell<Vec<Key<Look>>>,
    /// The name of the column in view still has to be brought there.
    follows: Cell<bool>,
    hand: RefCell<Option<Hand>>,
    edge: RefCell<Edge>,
    /// When to look again, also if the finger rests.
    next: Cell<Option<Instant>>,
    /// The finger has just let go, so the rows don't stay for it any more.
    lands: Cell<bool>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraWall"]
    #[ivars = WallIvars]
    pub struct Wall;

    impl Wall {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            self.build();
            self.refresh();
        }

        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            self.follow_head();
        }

        #[unsafe(method(swiped:))]
        fn swiped(&self, swipe: &UISwipeGestureRecognizer) {
            trace("a swipe");
            let left = swipe.direction() == UISwipeGestureRecognizerDirection::Left;
            let view = self.view().expect("someone swiped on it");
            let mirrored = view.effectiveUserInterfaceLayoutDirection()
                == UIUserInterfaceLayoutDirection::RightToLeft;
            self.go(left != mirrored);
        }

        /// The finger that stays on a card, and then goes on or lets go.
        #[unsafe(method(held:))]
        fn held(&self, press: &UILongPressGestureRecognizer) {
            let at = press.locationInView(self.view().as_deref());
            match touches::state(press) {
                UIGestureRecognizerState::Began => self.lift(at),
                UIGestureRecognizerState::Changed => self.carry(at),
                UIGestureRecognizerState::Ended => self.let_go_of_card(),
                // iOS has taken the finger away. Nothing moves.
                _ => self.put_back(),
            }
        }
    }

    unsafe impl NSObjectProtocol for Wall {}

    unsafe impl UIScrollViewDelegate for Wall {
        #[unsafe(method(scrollViewWillBeginDragging:))]
        fn scrolls(&self, _: &UIScrollView) {
            self.has_gone();
        }

        #[unsafe(method(scrollViewDidEndDragging:willDecelerate:))]
        fn let_go(&self, _: &UIScrollView, _: bool) {
            self.has_gone();
        }

        #[unsafe(method(scrollViewDidEndDecelerating:))]
        fn rests(&self, _: &UIScrollView) {
            self.has_gone();
        }
    }

    unsafe impl UITableViewDataSource for Wall {
        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn rows(&self, _: &UITableView, _: NSInteger) -> NSInteger {
            self.ivars().keys.borrow().len() as NSInteger
        }

        #[unsafe(method_id(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
            let id = ns_string!("card");
            let cell = table.dequeueReusableCellWithIdentifier_forIndexPath(id, path);
            let card = self.card(path).filter(|_| self.gap_at(path).is_none());
            fill(&cell, card.as_ref(), self.mtm());
            cell
        }
    }

    unsafe impl UITableViewDelegate for Wall {
        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn selected(&self, table: &UITableView, path: &NSIndexPath) {
            table.deselectRowAtIndexPath_animated(path, true);
            if let Some(tap) = touches::tap(self.card(path).and_then(|card| card.tap)) {
                app::act(&tap, &Typed::default());
            }
        }

        /// The gap is as high as the card.
        #[unsafe(method(tableView:heightForRowAtIndexPath:))]
        fn height(&self, _: &UITableView, path: &NSIndexPath) -> CGFloat {
            // SAFETY: a constant on every iOS.
            let usual = unsafe { UITableViewAutomaticDimension };
            self.gap_at(path).unwrap_or(usual)
        }
    }

);

/// Everything that someone can do with a card, in the parts that the list of it has too.
fn card_menu(account: u64, card: &Id, mtm: MainThreadMarker) -> Option<Retained<UIMenu>> {
    let mut parts: Vec<(String, Vec<Retained<UIMenuElement>>)> = vec![(String::new(), vec![])];
    for row in app::card_menu(account, card) {
        if row.is_heading {
            parts.push((row.title, vec![]));
            continue;
        }
        let Some((act, _)) = row.tap else { continue };
        let run = move || app::act(&act, &Typed::default());
        if let Some((_, own)) = parts.last_mut() {
            own.push(Retained::into_super(action(&row.title, None, run, mtm)));
        }
    }
    let parts = parts.into_iter().filter(|(_, own)| !own.is_empty());
    let menus = parts.map(|(title, own)| {
        let own = NSArray::from_retained_slice(&own);
        // Each part under its name.
        let menu = UIMenu::menuWithTitle_children(&string(&title), &own, mtm);
        Retained::into_super(menu)
    });
    let menus: Vec<Retained<UIMenuElement>> = menus.collect();
    (!menus.is_empty())
        .then(|| UIMenu::menuWithChildren(&NSArray::from_retained_slice(&menus), mtm))
}

/// Whether the cards could go on, up or down by so many points.
fn scroll_by(table: &UITableView, far: f64) -> bool {
    let (now, room) = (table.contentOffset(), table.adjustedContentInset());
    let first = -room.top;
    let last = table.contentSize().height + room.bottom - table.bounds().size.height;
    let to = (now.y + far).clamp(first, last.max(first));
    if to == now.y {
        return false;
    }
    table.setContentOffset(NSPoint::new(now.x, to));
    true
}

/// The line below the title. Everything but the dots looks as the cell says.
fn dotted(detail: Detail) -> Retained<NSMutableAttributedString> {
    let text = NSMutableAttributedString::from_nsstring(&string(&detail.text));
    for (at, rgb) in detail.dots {
        let color = fixed(tokens::Color(rgb));
        // SAFETY: a constant on every iOS, with the kind of value that it wants, for a unit that
        // the text has.
        unsafe {
            let name = NSForegroundColorAttributeName;
            text.addAttribute_value_range(name, &color, NSRange::new(at, 1));
        }
    }
    text
}

/// Sets everything each time, because the cell may have been of another card.
fn fill(cell: &UITableViewCell, card: Option<&Walled>, mtm: MainThreadMarker) {
    // SAFETY: constants on every iOS.
    let (body, small, plain, button) = unsafe {
        (
            UIFontTextStyleBody,
            UIFontTextStyleSubheadline,
            UIAccessibilityTraitNone,
            UIAccessibilityTraitButton,
        )
    };
    let content = UIListContentConfiguration::subtitleCellConfiguration(mtm);
    let tile = card.map(|card| &card.tile);
    content.setText(tile.map(|tile| string(&tile.title)).as_deref());
    let detail = tile.map(Tile::detail);
    let detail = detail.filter(|detail| !detail.text.is_empty()).map(dotted);
    content.setSecondaryAttributedText(detail.as_deref().map(|text| text as &NSAttributedString));
    text(&content.textProperties(), body, 0, |p| p.text);
    text(&content.secondaryTextProperties(), small, 0, |p| {
        p.text_muted
    });
    cell.setContentConfiguration(Some(ProtocolObject::from_ref(&*content)));
    cell.setBackgroundColor(Some(&color(|p| p.surface_1)));
    let more = card.and_then(|card| card.more.clone()).map(|more| {
        let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
        look.setBaseForegroundColor(Some(&color(|p| p.text_muted)));
        look.setImage(UIImage::systemImageNamed(ns_string!("ellipsis")).as_deref());
        let run = move || {
            if let Some(more) = touches::more(Some(more.clone())) {
                app::act(&more, &Typed::default());
            }
        };
        let tap = action("", None, run, mtm);
        let button = UIButton::buttonWithConfiguration_primaryAction(&look, Some(&tap));
        button.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(TARGET, TARGET)));
        // The row says it, and offers the same.
        button.setAccessibilityElementsHidden(true, mtm);
        button
    });
    let offered = card.and_then(|card| card.more.as_ref());
    list::offer(cell, offered, mtm);
    cell.setAccessoryView(more.as_deref().map(|more| more as &UIView));
    let spoken = tile.map(|tile| string(&tile.spoken()));
    cell.setAccessibilityLabel(spoken.as_deref(), mtm);
    let can_tap = card.is_some_and(|card| card.tap.is_some());
    cell.setAccessibilityTraits(if can_tap { button } else { plain }, mtm);
}

impl Aimed for Wall {
    fn stands(&self) -> Vec<aim::Place> {
        let Some(parts) = self.ivars().parts.get() else {
            return vec![];
        };
        let name = |at: usize| self.ivars().keys.borrow().get(at).map(|(id, _)| *id);
        touches::places(&parts.table, 0, name)
    }

    fn instead(&self, id: i64) -> Instead {
        let card = self.named(id);
        card.map_or_else(Instead::default, |card| Instead {
            tap: card.tap,
            more: card.more,
            ..Instead::default()
        })
    }
}

impl Wall {
    pub fn new(view: &View, account: u64, board: &Id, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(WallIvars {
            account,
            board: board.clone(),
            view: RefCell::new(view.clone()),
            parts: OnceCell::new(),
            wall: RefCell::default(),
            column: RefCell::default(),
            keys: RefCell::default(),
            follows: Cell::new(false),
            hand: RefCell::default(),
            edge: RefCell::default(),
            next: Cell::new(None),
            lands: Cell::new(false),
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

    /// The card of a row. The table can be behind the client while someone drags.
    fn card(&self, path: &NSIndexPath) -> Option<Walled> {
        let ivars = self.ivars();
        let at = usize::try_from(path.row()).ok()?;
        let id = ivars.keys.borrow().get(at)?.0;
        self.named(id)
    }

    /// The card with this name in the column in view.
    fn named(&self, id: i64) -> Option<Walled> {
        let ivars = self.ivars();
        let column = ivars.column.borrow().clone();
        let now = {
            let wall = ivars.wall.borrow();
            let mut columns = wall.as_ref()?.columns.iter();
            let own = columns.find(|own| own.column == column)?;
            own.keys.iter().position(|(own, _)| *own == id)?
        };
        app::walled(ivars.account, &ivars.board, &column, now)
    }

    /// Where the row with this name is.
    fn place(&self, id: i64) -> Option<usize> {
        let keys = self.ivars().keys.borrow();
        keys.iter().position(|(own, _)| *own == id)
    }

    /// The name of the card that a finger carries.
    fn carried(&self) -> Option<i64> {
        let hand = self.ivars().hand.borrow();
        let hand = hand.as_ref().filter(|hand| hand.copy.is_some());
        hand.map(|hand| hand.id)
    }

    /// How high the gap is, if this row is that.
    fn gap_at(&self, path: &NSIndexPath) -> Option<f64> {
        let at = usize::try_from(path.row()).ok()?;
        let is_it = self.carried().is_some_and(|id| self.place(id) == Some(at));
        let hand = self.ivars().hand.borrow();
        hand.as_ref().filter(|_| is_it).map(|hand| hand.height)
    }

    /// The finger has the card under it from now on, if there is one that somebody can move.
    fn lift(&self, at: NSPoint) {
        let ivars = self.ivars();
        let Some((parts, root)) = ivars.parts.get().zip(self.view()) else {
            return;
        };
        let table = &parts.table;
        let spot = root.convertPoint_toView(at, Some(table));
        let under = table.indexPathForRowAtPoint(spot).and_then(|path| {
            let row = usize::try_from(path.row()).ok()?;
            let id = ivars.keys.borrow().get(row)?.0;
            Some(id)
        });
        let meant = touches::meant();
        let Some(id) = meant.or(under) else { return };
        // Nothing on a card that is only being made.
        let card = self.named(id).and_then(|row| row.card);
        let Some((card, row)) = card.zip(self.place(id)) else {
            return;
        };
        let rect = table.convertRect_toView(table.rectForRowAtIndexPath(&path(row)), Some(&root));
        let middle = (
            rect.origin.x + rect.size.width / 2.,
            rect.origin.y + rect.size.height / 2.,
        );
        trace("lifted");
        ivars.edge.take();
        ivars.hand.replace(Some(Hand {
            id,
            card,
            height: rect.size.height,
            from: at,
            at,
            grip: NSPoint::new(at.x - middle.0, at.y - middle.1),
            stays: meant.is_some(),
            copy: None,
        }));
        UISelectionFeedbackGenerator::new(self.mtm()).selectionChanged();
    }

    /// The finger that has lifted a card is there now.
    fn carry(&self, at: NSPoint) {
        let begins = {
            let mut hand = self.ivars().hand.borrow_mut();
            let Some(hand) = hand.as_mut().filter(|hand| !hand.stays) else {
                return;
            };
            hand.at = at;
            let far = (at.x - hand.from.x).hypot(at.y - hand.from.y);
            if hand.copy.is_none() && far < STILL {
                return;
            }
            hand.copy.is_none()
        };
        if begins {
            self.pick_up();
        }
        self.move_copy();
        self.open_gap();
        self.look_around(false);
    }

    /// Makes the copy that the finger carries, and a gap of the row.
    fn pick_up(&self) {
        let ivars = self.ivars();
        let Some((parts, root)) = ivars.parts.get().zip(self.view()) else {
            return;
        };
        let id = ivars.hand.borrow().as_ref().map(|hand| hand.id);
        let Some((id, row)) = id.and_then(|id| Some((id, self.place(id)?))) else {
            return;
        };
        let Some(cell) = parts.table.cellForRowAtIndexPath(&path(row)) else {
            return;
        };
        let Some(copy) = cell.snapshotViewAfterScreenUpdates(false) else {
            return;
        };
        trace("carried");
        copy.setUserInteractionEnabled(false);
        // Whoever carries it sees what lies below.
        copy.setAlpha(0.9);
        root.addSubview(&copy);
        if let Some(hand) = ivars.hand.borrow_mut().as_mut() {
            hand.copy = Some(copy);
        }
        // So it is drawn again once it is a card again.
        for key in ivars.keys.borrow_mut().iter_mut().filter(|key| key.0 == id) {
            key.1 = GAP;
        }
        fill(&cell, None, self.mtm());
    }

    fn move_copy(&self) {
        let found = {
            let hand = self.ivars().hand.borrow();
            hand.as_ref()
                .and_then(|hand| Some((hand.copy.clone()?, hand.at, hand.grip)))
        };
        if let Some((copy, at, grip)) = found {
            copy.setCenter(NSPoint::new(at.x - grip.x, at.y - grip.y));
        }
    }

    /// Brings the gap to where the card would land.
    fn open_gap(&self) {
        let ivars = self.ivars();
        let Some((parts, root)) = ivars.parts.get().zip(self.view()) else {
            return;
        };
        let table = &parts.table;
        let middle = {
            let hand = ivars.hand.borrow();
            let hand = hand.as_ref().filter(|hand| hand.copy.is_some());
            hand.map(|hand| (hand.id, hand.at.y - hand.grip.y))
        };
        let Some((id, middle)) = middle else { return };
        let Some(at) = self.place(id) else { return };
        let middle = root.convertPoint_toView(NSPoint::new(0., middle), Some(table));
        let seen = table.indexPathsForVisibleRows();
        let seen = seen.map(|seen| seen.to_vec()).unwrap_or_default();
        let stands = seen.iter().filter_map(|path| {
            let rect = table.rectForRowAtIndexPath(path);
            let row = usize::try_from(path.row()).ok()?;
            Some((row, rect.origin.y, rect.origin.y + rect.size.height))
        });
        let stands: Vec<drag::Stand> = stands.collect();
        let to = drag::gap(&stands, at, middle.y);
        {
            let mut keys = ivars.keys.borrow_mut();
            if to == at || to >= keys.len() {
                return;
            }
            let gap = keys.remove(at);
            keys.insert(to, gap);
        }
        table.moveRowAtIndexPath_toIndexPath(&path(at), &path(to));
    }

    /// What follows from where the finger is, and how long: another column, or other cards.
    /// `is_due` once for each step of scrolling, however often the finger moves.
    fn look_around(&self, is_due: bool) {
        let ivars = self.ivars();
        let Some((parts, root)) = ivars.parts.get().zip(self.view()) else {
            return;
        };
        let at = {
            let hand = ivars.hand.borrow();
            let hand = hand.as_ref().filter(|hand| hand.copy.is_some());
            hand.map(|hand| hand.at)
        };
        let Some(at) = at else { return };
        let (table, now) = (&parts.table, Instant::now());
        // It counts from the corner of what is in view, wherever the cards have scrolled.
        let (spot, seen) = (root.convertPoint_toView(at, Some(table)), table.bounds());
        let (x, y) = (spot.x - seen.origin.x, spot.y - seen.origin.y);
        let mirrored = table.effectiveUserInterfaceLayoutDirection()
            == UIUserInterfaceLayoutDirection::RightToLeft;
        let near = f64::from(drag::EDGE);
        let side = drag::side(x, seen.size.width, near, mirrored);
        let goes = ivars.edge.borrow_mut().at(side, now);
        if let Some(side) = goes {
            trace("to another column");
            self.go(side == Side::Next);
        }
        let far = drag::scrolled(y, seen.size.height, near, SCROLL);
        let mut scrolls = far != 0.;
        if is_due && scrolls {
            scrolls = scroll_by(table, far);
            self.open_gap();
        }
        let wait = if scrolls {
            Some(STEP)
        } else {
            ivars.edge.borrow().wait(now)
        };
        if let Some(wait) = wait {
            self.look_later(now + wait, wait);
        }
    }

    fn look_later(&self, at: Instant, wait: Duration) {
        let next = &self.ivars().next;
        if next.get().is_some_and(|next| next <= at) {
            return;
        }
        next.set(Some(at));
        WAITS.set(Some(Weak::new(self)));
        let wait = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX - 1) + 1;
        turn::pause(wait, 0, look_again);
    }

    fn is_due(&self) {
        let next = &self.ivars().next;
        if next.get().is_some_and(|at| at <= Instant::now() + SOON) {
            next.set(None);
            self.look_around(true);
        }
    }

    /// Takes the copy away, and gives back what the finger had.
    fn put_down(&self) -> Option<Hand> {
        let ivars = self.ivars();
        ivars.next.set(None);
        let hand = ivars.hand.take()?;
        if let Some(copy) = &hand.copy {
            copy.removeFromSuperview();
        }
        Some(hand)
    }

    /// The finger is gone. The card lands where the gap is, or its menu opens if nobody has carried
    /// it.
    fn let_go_of_card(&self) {
        let ivars = self.ivars();
        let Some(hand) = self.put_down() else { return };
        if hand.copy.is_none() {
            // What others did meanwhile has waited for the finger.
            self.refresh();
            return self.open_menu(&hand);
        }
        trace("dropped");
        let gap = self.place(hand.id).unwrap_or_default();
        let keys: Vec<i64> = ivars.keys.borrow().iter().map(|(id, _)| *id).collect();
        let below = drag::below(keys, hand.id, gap);
        let column = ivars.column.borrow().clone();
        self.has_gone();
        ivars.lands.set(true);
        app::drop_card(ivars.account, &ivars.board, &hand.card, (&column, &below));
        // Also if nothing has come of it.
        self.refresh();
        ivars.lands.set(false);
    }

    fn put_back(&self) {
        if self.put_down().is_some() {
            trace("put back");
            self.has_gone();
            self.ivars().lands.set(true);
            self.refresh();
            self.ivars().lands.set(false);
        }
    }

    /// At the finger that has just let go.
    fn open_menu(&self, hand: &Hand) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let menu = card_menu(self.ivars().account, &hand.card, self.mtm());
        parts
            .menu
            .setFrame(NSRect::new(hand.at, NSSize::new(1., 1.)));
        parts.menu.setMenu(menu.as_deref());
        if menu.is_some() {
            parts.menu.performPrimaryAction();
        }
    }

    /// False if `view` is another screen.
    pub fn show(&self, view: &View) -> bool {
        let ivars = self.ivars();
        let own = (ivars.account, ivars.board.clone());
        if view.shape.wall.as_ref() != Some(&own) {
            return false;
        }
        let old = ivars.view.replace(view.clone());
        if old.shape != view.shape {
            self.dress();
        }
        self.refresh();
        true
    }

    fn build(&self) {
        let mtm = self.mtm();
        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.surface_1)));
        let table =
            UITableView::initWithFrame_style(mtm.alloc(), NSRect::ZERO, UITableViewStyle::Plain);
        table.setBackgroundColor(Some(&color(|p| p.surface_1)));
        table.setSeparatorColor(Some(&color(|p| p.border)));
        table.setEstimatedRowHeight(72.);
        // SAFETY: the class is a UITableViewCell. UIKit holds all three weakly, and this
        // controller owns the table.
        unsafe {
            table.registerClass_forCellReuseIdentifier(
                Some(UITableViewCell::class()),
                ns_string!("card"),
            );
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        table.setDataSource(Some(ProtocolObject::from_ref(self)));
        // SAFETY: this has the method, and UIKit holds it weakly.
        let press = unsafe {
            UILongPressGestureRecognizer::initWithTarget_action(
                mtm.alloc(),
                Some(self),
                Some(sel!(held:)),
            )
        };
        press.setMinimumPressDuration(LIFTS);
        table.addGestureRecognizer(&press);
        for direction in [
            UISwipeGestureRecognizerDirection::Left,
            UISwipeGestureRecognizerDirection::Right,
        ] {
            // SAFETY: this has the method, and UIKit holds it weakly.
            let swipe = unsafe {
                UISwipeGestureRecognizer::initWithTarget_action(
                    mtm.alloc(),
                    Some(self),
                    Some(sel!(swiped:)),
                )
            };
            swipe.setDirection(direction);
            table.addGestureRecognizer(&swipe);
        }
        let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
        look.setBaseForegroundColor(Some(&color(|p| p.accent_text)));
        look.setTitle(Some(ns_string!("Add a card")));
        let tap = action("Add a card", None, weakly(self, Self::add), mtm);
        let add = UIButton::buttonWithConfiguration_primaryAction(&look, Some(&tap));
        let height = add.heightAnchor();
        height
            .constraintGreaterThanOrEqualToConstant(TARGET)
            .setActive(true);

        let menu = UIButton::new(mtm);
        menu.setShowsMenuAsPrimaryAction(true);
        menu.setAccessibilityElementsHidden(true, mtm);
        root.addSubview(&menu);

        speech::has_rows(&table, false, mtm);
        let (strip, heads) = names(mtm);
        strip.setHidden(false);
        heads.setSpacing(f64::from(tokens::space(1)));
        let parts = Parts {
            status: Line::new(|p| p.accent_text, 0, mtm),
            sifted: Line::new(|p| p.text_muted, 0, mtm),
            strip,
            heads,
            touches: Touches::on(self, &table, mtm),
            table,
            add,
            menu,
        };
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        let rows: [&UIView; 5] = [
            &parts.status.frame,
            &parts.strip,
            &parts.sifted.frame,
            &parts.table,
            &parts.add,
        ];
        for row in rows {
            column.addArrangedSubview(row);
        }
        column.setTranslatesAutoresizingMaskIntoConstraints(false);
        root.addSubview(&column);
        let safe = root.safeAreaLayoutGuide();
        let limits = [
            column
                .topAnchor()
                .constraintEqualToAnchor(&safe.topAnchor()),
            column
                .bottomAnchor()
                .constraintEqualToAnchor(&safe.bottomAnchor()),
            column
                .leadingAnchor()
                .constraintEqualToAnchor(&safe.leadingAnchor()),
            column
                .trailingAnchor()
                .constraintEqualToAnchor(&safe.trailingAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        let is_first = self.ivars().parts.set(parts).is_ok();
        assert!(is_first, "viewDidLoad runs once");
    }

    /// Somebody has scrolled the cards.
    fn has_gone(&self) {
        if let Some(parts) = self.ivars().parts.get() {
            parts.touches.moved();
        }
    }

    fn add(&self) {
        let add = {
            let wall = self.ivars().wall.borrow();
            let own = wall.as_ref().and_then(|wall| wall.columns.get(wall.at));
            own.and_then(|own| own.add.clone())
        };
        if let Some(add) = add {
            app::act(&add, &Typed::default());
        }
    }

    /// To the next column, or to the one before.
    fn go(&self, on: bool) {
        let at = self.ivars().wall.borrow().as_ref().map(|wall| wall.at);
        let to = at.and_then(|at| if on { Some(at + 1) } else { at.checked_sub(1) });
        if let Some(to) = to {
            self.go_to(to);
        }
    }

    fn go_to(&self, at: usize) {
        let ivars = self.ivars();
        let head = {
            let wall = ivars.wall.borrow();
            wall.as_ref().and_then(|wall| wall.heads.get(at)).cloned()
        };
        if let Some(head) = head {
            app::show_column(ivars.account, &ivars.board, &head.column);
            speech::say(&head.spoken, self.mtm());
        }
    }

    fn refresh(&self) {
        let ivars = self.ivars();
        let Some(parts) = ivars.parts.get() else {
            return;
        };
        // A line above them can come or go too.
        parts.touches.before();
        let status = ivars.view.borrow().status.clone();
        let is_new = parts.status.say(status.as_deref());
        let is_seen = parts.table.window().is_some();
        if let Some(status) = status.filter(|_| is_new && is_seen) {
            speech::say(&status, self.mtm());
        }
        let new = app::wall(ivars.account, &ivars.board);
        let old = ivars.wall.replace(new.clone());
        parts.strip.setHidden(new.is_none());
        parts
            .sifted
            .say(new.as_ref().and_then(|wall| wall.sifted.as_deref()));
        let same = |old: &Shown, new: &Shown| old.heads == new.heads && old.at == new.at;
        let is_same = old.as_ref().zip(new.as_ref());
        if is_same.is_none_or(|(old, new)| !same(old, new)) {
            self.name_columns(parts, new.as_ref());
        }
        let own = new.as_ref().and_then(|wall| wall.columns.get(wall.at));
        parts.add.setHidden(own.is_none_or(|own| own.add.is_none()));
        let (column, keys) = own.map_or_else(
            || (String::new(), vec![]),
            |own| (own.column.clone(), own.keys.clone()),
        );
        if own.is_none() {
            // The board is gone, and so is what somebody carries over it.
            self.put_down();
        }
        self.take_rows(parts, column, keys);
    }

    /// The buttons with the names of the columns.
    fn name_columns(&self, parts: &Parts, wall: Option<&Shown>) {
        let mtm = self.mtm();
        for old in parts.heads.arrangedSubviews().to_vec() {
            old.removeFromSuperview();
        }
        // SAFETY: constants on every iOS.
        let (button, chosen) =
            unsafe { (UIAccessibilityTraitButton, UIAccessibilityTraitSelected) };
        for (at, head) in wall.iter().flat_map(|wall| wall.heads.iter().enumerate()) {
            let is_here = wall.is_some_and(|wall| wall.at == at);
            let look = if is_here {
                UIButtonConfiguration::grayButtonConfiguration(mtm)
            } else {
                UIButtonConfiguration::plainButtonConfiguration(mtm)
            };
            let ink = if is_here {
                color(|p| p.text)
            } else {
                color(|p| p.text_muted)
            };
            look.setBaseForegroundColor(Some(&ink));
            look.setTitle(Some(&string(&format!("{}  {}", head.name, head.count))));
            let run = weakly(self, move |wall: &Self| wall.go_to(at));
            let tap = action(&head.name, None, run, mtm);
            let name = UIButton::buttonWithConfiguration_primaryAction(&look, Some(&tap));
            name.setAccessibilityLabel(Some(&string(&head.spoken)), mtm);
            let traits = if is_here { button | chosen } else { button };
            name.setAccessibilityTraits(traits, mtm);
            let height = name.heightAnchor();
            height
                .constraintGreaterThanOrEqualToConstant(TARGET)
                .setActive(true);
            parts.heads.addArrangedSubview(&name);
        }
        self.ivars().follows.set(true);
        parts.strip.setNeedsLayout();
    }

    /// Brings the name of the column in view into view, once it has its place.
    fn follow_head(&self) {
        let ivars = self.ivars();
        let Some(parts) = ivars.parts.get().filter(|_| ivars.follows.get()) else {
            return;
        };
        let at = ivars.wall.borrow().as_ref().map(|wall| wall.at);
        parts.strip.layoutIfNeeded();
        let names = parts.heads.arrangedSubviews();
        if let Some(name) = at.and_then(|at| names.to_vec().into_iter().nth(at)) {
            let place = parts
                .heads
                .convertRect_toView(name.frame(), Some(&parts.strip));
            parts.strip.scrollRectToVisible_animated(place, false);
            ivars.follows.set(false);
        }
    }

    /// Gives the table the cards of the column in view, unless a finger has lifted one.
    fn take_rows(&self, parts: &Parts, column: String, mut new: Vec<Key<Look>>) {
        let ivars = self.ivars();
        let table = &parts.table;
        let is_other = *ivars.column.borrow() != column;
        let hand = ivars.hand.borrow().as_ref().map(|hand| hand.id);
        match hand {
            // No card goes away from under the finger. All of it comes once that is gone.
            Some(_) if !is_other => return,
            Some(id) if self.carried().is_some() => {
                // The gap goes along, and to its place once the others have theirs.
                new.retain(|(own, _)| *own != id);
                new.insert(0, (id, GAP));
            }
            // Its column is gone before anybody has carried it.
            Some(_) => drop(self.put_down()),
            None => {}
        }
        // Another column is what somebody has just chosen.
        let holds = !ivars.lands.get() && !is_other && *ivars.keys.borrow() != new;
        if holds && parts.touches.holds() {
            return;
        }
        ivars.column.replace(column);
        let old = ivars.keys.replace(new.clone());
        if !is_other && old == new {
            return;
        }
        let has = table.numberOfRowsInSection(0) as usize;
        let found = changes(&old, &new).filter(|_| !is_other && has == old.len());
        let Some(found) = found else {
            table.reloadData();
            speech::has_rows(table, !new.is_empty(), self.mtm());
            if is_other && !new.is_empty() {
                let top = UITableViewScrollPosition::Top;
                table.scrollToRowAtIndexPath_atScrollPosition_animated(&path(0), top, false);
            }
            if is_other {
                parts.touches.moved();
                table.layoutIfNeeded();
                self.open_gap();
            }
            return;
        };
        let update = StackBlock::new(|| {
            let fade = UITableViewRowAnimation::Fade;
            table.deleteRowsAtIndexPaths_withRowAnimation(&paths(&found.gone), fade);
            table.insertRowsAtIndexPaths_withRowAnimation(&paths(&found.new), fade);
        });
        table.performBatchUpdates_completion(Some(&update), None);
        if !found.changed.is_empty() {
            table.reconfigureRowsAtIndexPaths(&paths(&found.changed));
        }
        speech::has_rows(table, !new.is_empty(), self.mtm());
    }
}
