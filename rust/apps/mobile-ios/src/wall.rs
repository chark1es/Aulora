//! A board: the names of its columns, and below them the cards of the one in view. A swipe or
//! a tap on a name goes to another one.
//!
//! A card can be dragged inside its column, and into another one: that comes if the finger stays
//! at the left or right edge, or on the name of a column. `aulora_screens::board::drag` decides
//! that. The menu of a card has the same moves, for whoever doesn't drag.
//!
//! While someone drags, the rows stay as they are for the finger, whatever others do.
use std::cell::{Cell, OnceCell, RefCell};
use std::ptr::{NonNull, null_mut};
use std::time::Instant;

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
use block2::{RcBlock, StackBlock};
use objc2::rc::{Retained, Weak};
#[cfg(debug_assertions)]
use objc2::runtime::AnyObject;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    sel,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSIndexPath, NSInteger, NSItemProvider, NSMutableAttributedString,
    NSPoint, NSRange, NSRect, NSSize, ns_string,
};
use objc2_ui_kit::{
    NSForegroundColorAttributeName, NSIndexPathUIKitAdditions, NSLayoutConstraint,
    NSObjectUIAccessibility, UIAccessibilityTraitButton, UIAccessibilityTraitNone,
    UIAccessibilityTraitSelected, UIButton, UIButtonConfiguration, UIContextMenuConfiguration,
    UIDragDropSession, UIDragItem, UIDragSession, UIDropOperation, UIDropSession, UIEvent,
    UIEventType, UIFontTextStyleBody, UIFontTextStyleSubheadline, UIGestureRecognizer,
    UIGestureRecognizerDelegate, UIImage, UILayoutConstraintAxis, UIListContentConfiguration,
    UIMenu, UIMenuElement, UIScrollView, UIScrollViewDelegate, UISpringLoadedInteractionSupporting,
    UIStackView, UISwipeGestureRecognizer, UISwipeGestureRecognizerDirection, UITableView,
    UITableViewCell, UITableViewDataSource, UITableViewDelegate, UITableViewDragDelegate,
    UITableViewDropCoordinator, UITableViewDropDelegate, UITableViewDropIntent,
    UITableViewDropItem, UITableViewDropProposal, UITableViewRowAnimation,
    UITableViewScrollPosition, UITableViewStyle, UIUserInterfaceLayoutDirection, UIView,
    UIViewController,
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
}

/// What somebody drags, or has dragged last.
#[derive(Clone)]
struct Carried {
    id: i64,
    card: Id,
}

thread_local! {
    /// The board that waits for a finger at its edge. There is one at a time.
    static WAITS: RefCell<Option<Weak<Wall>>> = const { RefCell::new(None) };
    /// Counts the pauses. Only the last one matters.
    static PAUSE: Cell<u64> = const { Cell::new(0) };
}

/// The pause is over, and the finger can still be where it was.
fn look_again(pause: u64) {
    if PAUSE.get() != pause {
        return;
    }
    let wall = WAITS.with_borrow(|wall| wall.as_ref().and_then(Weak::load));
    if let Some(wall) = wall {
        wall.look_around();
    }
}

/// Tells iOS's own log how far a drag is, for a check that finds a card elsewhere: nobody else sees
/// what UIKit has asked. Only in a build for checks, and nothing about the card.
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

/// Who listens to a finger on the table and how far each is, by the numbers of UIKit's states. The
/// names are those of classes.
#[cfg(debug_assertions)]
fn trace_listeners(table: &UITableView) {
    let all = table.gestureRecognizers().map(|all| all.to_vec());
    let each = all.unwrap_or_default().into_iter().map(|one| {
        let state = touches::state(&one).0;
        let object: &AnyObject = &one;
        format!("{}={state}", object.class().name().to_string_lossy())
    });
    trace(&each.collect::<Vec<_>>().join(" "));
}

#[cfg(not(debug_assertions))]
fn trace_listeners(_: &UITableView) {}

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
    carried: RefCell<Option<Carried>>,
    edge: RefCell<Edge>,
    /// The edge that a finger with a card is near.
    side: Cell<Option<Side>>,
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
            fill(&cell, self.card(path).as_ref(), self.mtm());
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

        /// A long press. VoiceOver offers it too.
        #[unsafe(method_id(tableView:contextMenuConfigurationForRowAtIndexPath:point:))]
        fn menu(
            &self,
            _: &UITableView,
            path: &NSIndexPath,
            _: NSPoint,
        ) -> Option<Retained<UIContextMenuConfiguration>> {
            self.menu_at(path)
        }
    }

    unsafe impl UIGestureRecognizerDelegate for Wall {
        /// A card that somebody carries is no swipe.
        #[unsafe(method(gestureRecognizer:shouldReceiveEvent:))]
        fn hears(&self, _: &UIGestureRecognizer, event: &UIEvent) -> bool {
            event.r#type() == UIEventType::Touches
        }
    }

    unsafe impl UITableViewDragDelegate for Wall {
        #[unsafe(method_id(tableView:itemsForBeginningDragSession:atIndexPath:))]
        fn lifted(
            &self,
            _: &UITableView,
            _: &ProtocolObject<dyn UIDragSession>,
            path: &NSIndexPath,
        ) -> Retained<NSArray<UIDragItem>> {
            self.lift(path)
        }

        /// Nothing of a board leaves Aulora by accident.
        #[unsafe(method(tableView:dragSessionIsRestrictedToDraggingApplication:))]
        fn stays(&self, _: &UITableView, _: &ProtocolObject<dyn UIDragSession>) -> bool {
            true
        }

        /// Whatever came of it. The rows can be what they are again.
        #[unsafe(method(tableView:dragSessionDidEnd:))]
        fn ended(&self, table: &UITableView, _: &ProtocolObject<dyn UIDragSession>) {
            trace("ended");
            trace_listeners(table);
            self.is_near(None);
            self.has_gone();
            // UIKit can count the drag as active until this returns.
            turn::pause(0, 0, |_| app::draw());
        }
    }

    unsafe impl UITableViewDropDelegate for Wall {
        /// UIKit asks this at the very start, and doesn't have to ask again before the drag ends.
        /// So it is always yes, and [`Self::goes_over`] decides with every movement.
        #[unsafe(method(tableView:canHandleDropSession:))]
        fn takes(&self, table: &UITableView, _: &ProtocolObject<dyn UIDropSession>) -> bool {
            trace("asked");
            trace_listeners(table);
            true
        }

        #[unsafe(method(tableView:dropSessionDidEnter:))]
        fn enters(&self, _: &UITableView, _: &ProtocolObject<dyn UIDropSession>) {
            trace("entered");
        }

        /// The finger is there now, and the table opens a gap. Nothing but a card of this table can
        /// become one.
        #[unsafe(method_id(tableView:dropSessionDidUpdate:withDestinationIndexPath:))]
        fn goes_over(
            &self,
            table: &UITableView,
            session: &ProtocolObject<dyn UIDropSession>,
            _: Option<&NSIndexPath>,
        ) -> Retained<UITableViewDropProposal> {
            let is_own = table.hasActiveDrag();
            trace(if is_own { "over" } else { "over, of another" });
            let mirrored = table.effectiveUserInterfaceLayoutDirection()
                == UIUserInterfaceLayoutDirection::RightToLeft;
            let (x, width) = (session.locationInView(table).x, table.bounds().size.width);
            let side = drag::side(x, width, f64::from(drag::EDGE), mirrored);
            self.is_near(side.filter(|_| is_own));
            let (operation, intent) = if is_own {
                let insert = UITableViewDropIntent::InsertAtDestinationIndexPath;
                (UIDropOperation::Move, insert)
            } else {
                (UIDropOperation::Cancel, UITableViewDropIntent::Unspecified)
            };
            UITableViewDropProposal::initWithDropOperation_intent(
                self.mtm().alloc(),
                operation,
                intent,
            )
        }

        #[unsafe(method(tableView:dropSessionDidExit:))]
        fn leaves(&self, _: &UITableView, _: &ProtocolObject<dyn UIDropSession>) {
            trace("left");
            self.is_near(None);
        }

        #[unsafe(method(tableView:performDropWithCoordinator:))]
        fn dropped(
            &self,
            table: &UITableView,
            coordinator: &ProtocolObject<dyn UITableViewDropCoordinator>,
        ) {
            trace("dropped");
            self.is_near(None);
            self.land(table, coordinator);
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
            carried: RefCell::default(),
            edge: RefCell::default(),
            side: Cell::new(None),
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

    /// What a long press on this row opens. Nothing on a card that is only being made.
    fn menu_at(&self, path: &NSIndexPath) -> Option<Retained<UIContextMenuConfiguration>> {
        // It goes on as a tap if there is none, so the touch isn't over.
        let card = match touches::meant() {
            Some(id) => self.named(id),
            None => self.card(path),
        };
        let card = card?.card?;
        let mtm = self.mtm();
        let account = self.ivars().account;
        let build = RcBlock::new(move |_: NonNull<NSArray<UIMenuElement>>| -> *mut UIMenu {
            let menu = card_menu(account, &card, mtm);
            menu.map_or(null_mut(), Retained::autorelease_return)
        });
        // SAFETY: a valid block, which UIKit copies and calls on the main thread.
        Some(unsafe {
            UIContextMenuConfiguration::configurationWithIdentifier_previewProvider_actionProvider(
                None,
                null_mut(),
                RcBlock::as_ptr(&build),
                mtm,
            )
        })
    }

    /// What a finger takes along from this row.
    fn lift(&self, path: &NSIndexPath) -> Retained<NSArray<UIDragItem>> {
        // The table can only lift the one that lies there.
        let is_meant = touches::meant().is_none();
        let at = usize::try_from(path.row()).ok();
        let id = at.and_then(|at| self.ivars().keys.borrow().get(at).map(|(id, _)| *id));
        let Some((id, card)) = id.filter(|_| is_meant).zip(self.card(path)) else {
            return NSArray::new();
        };
        let Some(own) = card.card else {
            return NSArray::new();
        };
        trace("lifted");
        let carried = Carried { id, card: own };
        self.ivars().carried.replace(Some(carried));
        let title = string(&card.tile.title);
        let title = ProtocolObject::from_ref(&*title);
        let provider = NSItemProvider::initWithObject(NSItemProvider::alloc(), title);
        let item = UIDragItem::initWithItemProvider(self.mtm().alloc(), &provider);
        NSArray::from_retained_slice(&[item])
    }

    /// Whether a finger with a card is near an edge.
    fn is_near(&self, side: Option<Side>) {
        let was = self.ivars().side.replace(side);
        // A finger that rests is heard of again and again, and the pause goes on.
        if was != side {
            trace(if side.is_some() {
                "at an edge"
            } else {
                "away from the edge"
            });
            self.look_around();
        }
    }

    /// Brings the next column into view, if the finger has been at the edge for long enough.
    fn look_around(&self) {
        let ivars = self.ivars();
        let now = Instant::now();
        let goes = ivars.edge.borrow_mut().at(ivars.side.get(), now);
        if let Some(side) = goes {
            trace("to another column");
            self.go(side == Side::Next);
        }
        let wait = ivars.edge.borrow().wait(now);
        let pause = PAUSE.get() + 1;
        PAUSE.set(pause);
        if let Some(wait) = wait {
            WAITS.set(Some(Weak::new(self)));
            let wait = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX - 1) + 1;
            turn::pause(wait, pause, look_again);
        }
    }

    /// Someone let a card go over the column in view.
    fn land(
        &self,
        table: &UITableView,
        coordinator: &ProtocolObject<dyn UITableViewDropCoordinator>,
    ) {
        let ivars = self.ivars();
        let Some(Carried { id, card }) = ivars.carried.borrow().clone() else {
            return;
        };
        let old = ivars.keys.borrow().clone();
        let from = old.iter().position(|(own, _)| *own == id);
        let others = old.len() - usize::from(from.is_some());
        // Below all of them if it isn't over any row.
        let to = coordinator.destinationIndexPath();
        let to = to.and_then(|path| usize::try_from(path.row()).ok());
        let to = to.unwrap_or(others).min(others);
        let below = drag::below(old.iter().map(|(id, _)| *id), id, to);
        let column = ivars.column.borrow().clone();
        app::drop_card(ivars.account, &ivars.board, &card, (&column, &below));
        if self.named(id).is_none() {
            // It couldn't go there, and the screen says why. The card goes back.
            return;
        }
        // The table waits with its rows for the end of the drag, so it still has the old ones.
        if *ivars.keys.borrow() == old {
            let mut new = old;
            let look = from.map_or((0, 0, 0), |from| new.remove(from).1);
            new.insert(to, (id, look));
            ivars.keys.replace(new);
            let update = StackBlock::new(|| {
                let none = UITableViewRowAnimation::None;
                if let Some(from) = from {
                    table.deleteRowsAtIndexPaths_withRowAnimation(&paths(&[from]), none);
                }
                table.insertRowsAtIndexPaths_withRowAnimation(&paths(&[to]), none);
            });
            table.performBatchUpdates_completion(Some(&update), None);
            speech::has_rows(table, true, self.mtm());
        }
        let mut keys = ivars.keys.borrow().clone().into_iter();
        let Some(at) = keys.position(|(own, _)| own == id) else {
            return;
        };
        for item in coordinator.items().to_vec() {
            let _ = coordinator.dropItem_toRowAtIndexPath(&item.dragItem(), &path(at));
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
        table.setDragDelegate(Some(ProtocolObject::from_ref(self)));
        table.setDropDelegate(Some(ProtocolObject::from_ref(self)));
        // On an iPhone it is off otherwise.
        table.setDragInteractionEnabled(true);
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
            swipe.setDelegate(Some(ProtocolObject::from_ref(self)));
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
            // A finger that stays on it with a card brings the column into view too.
            name.setSpringLoaded(true);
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

    /// Gives the table the cards of the column in view, unless someone drags one over it.
    fn take_rows(&self, parts: &Parts, column: String, mut new: Vec<Key<Look>>) {
        let ivars = self.ivars();
        let table = &parts.table;
        let is_other = *ivars.column.borrow() != column;
        if table.hasActiveDrag() {
            if !is_other {
                return;
            }
            // Its own column is in view again, and the card is still under the finger.
            let carried = ivars.carried.borrow().as_ref().map(|own| own.id);
            new.retain(|(id, _)| Some(*id) != carried);
        }
        // Another column is what somebody has just chosen.
        if !is_other && *ivars.keys.borrow() != new && parts.touches.holds() {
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
