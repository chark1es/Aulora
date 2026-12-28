//! Rows that scroll, some of them headings, and perhaps with a search above them.
use std::cell::{Cell, RefCell};

use aulora_screens::view::{Kind, Row, Typed, View};
use aulora_ui_uikit::speech;
use aulora_ui_uikit::theme::{color, label, string, text};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSIndexPath, NSInteger, ns_string};
use objc2_ui_kit::{
    NSIndexPathUIKitAdditions, NSObjectUIAccessibility, UIAccessibilityTraitButton,
    UIAccessibilityTraitHeader, UIAccessibilityTraitNone, UIFontTextStyleBody,
    UIFontTextStyleHeadline, UIFontTextStyleSubheadline, UIListContentConfiguration,
    UINavigationItemSearchBarPlacement, UIScrollViewDelegate, UISearchController,
    UISearchResultsUpdating, UITableView, UITableViewCell, UITableViewCellSelectionStyle,
    UITableViewController, UITableViewDataSource, UITableViewDelegate, UITableViewStyle, UIView,
};

use crate::app;
use crate::message::when;
use crate::screen::{self, Place};

pub struct ListIvars {
    /// What each row shows and means. Rows and taps both read it, and it only changes just
    /// before the table loads them again. Never borrowed across a call to UIKit.
    view: RefCell<View>,
    place: Place,
    /// Whether it was on the screen before.
    was_seen: Cell<bool>,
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
                // SAFETY: a UITableViewCell class, as required.
                unsafe {
                    table.registerClass_forCellReuseIdentifier(
                        Some(UITableViewCell::class()),
                        ns_string!("row"),
                    );
                }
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
            if self.ivars().was_seen.replace(true) || !app::searched().is_empty() {
                return;
            }
            if let Some(search) = self.navigationItem().searchController() {
                search.searchBar().searchTextField().becomeFirstResponder();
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
    unsafe impl UIScrollViewDelegate for List {}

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
            let cell =
                table.dequeueReusableCellWithIdentifier_forIndexPath(ns_string!("row"), path);
            match self.row(path) {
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
        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn selected(&self, table: &UITableView, path: &NSIndexPath) {
            table.deselectRowAtIndexPath_animated(path, true);
            if let Some((action, _)) = self.row(path).and_then(|row| row.tap) {
                app::act(&action, &Typed::default());
            }
        }
    }
);

/// Sets everything each time, because the cell may have been a row of another kind.
pub fn fill(cell: &UITableViewCell, row: &Row, mtm: MainThreadMarker) {
    let content = UIListContentConfiguration::subtitleCellConfiguration(mtm);
    // A paragraph of a longer text has no title.
    let filled = |text: &str| (!text.is_empty()).then(|| string(text));
    content.setText(filled(&row.title).as_deref());
    let when = row.at.map(when);
    let detail = match &when {
        Some(when) => format!("{when} · {}", row.detail),
        None => row.detail.clone(),
    };
    content.setSecondaryText(filled(&detail).as_deref());
    // SAFETY: constants on every iOS.
    let (body, headline, small) = unsafe {
        (
            UIFontTextStyleBody,
            UIFontTextStyleHeadline,
            UIFontTextStyleSubheadline,
        )
    };
    let title = content.textProperties();
    if row.is_heading {
        text(&title, headline, 0, |p| p.text_muted);
    } else {
        let style = if row.badge.is_some() { headline } else { body };
        text(&title, style, 0, |p| p.text);
    }
    let badge = row.badge.as_ref().map(|badge| {
        // Only new messages are a dot, and what is for this person has a number.
        let words = string(badge.count.as_deref().unwrap_or("•"));
        let label = label(&words, headline, 1, |p| p.accent_text, mtm);
        label.sizeToFit();
        label
    });
    cell.setAccessoryView(badge.as_deref().map(|badge| badge as &UIView));
    // The badge is only a number to look at.
    let spoken = row.spoken();
    let spoken = when.map_or(spoken.clone(), |when| format!("{spoken}, {when}"));
    cell.setAccessibilityLabel(Some(&string(&spoken)), mtm);
    text(&content.secondaryTextProperties(), small, 0, |p| {
        p.text_muted
    });
    // SAFETY: constants on every iOS.
    let traits = unsafe {
        match (&row.tap, row.is_heading) {
            (Some(_), _) => UIAccessibilityTraitButton,
            (None, true) => UIAccessibilityTraitHeader,
            (None, false) => UIAccessibilityTraitNone,
        }
    };
    let does = row.tap.as_ref().map(|(_, does)| string(does));
    finish(cell, &content, does.is_some());
    cell.setAccessibilityTraits(traits, mtm);
    cell.setAccessibilityHint(does.as_deref(), mtm);
}

/// The row that says what is happening.
fn say(cell: &UITableViewCell, status: &str, mtm: MainThreadMarker) {
    let content = UIListContentConfiguration::cellConfiguration(mtm);
    content.setText(Some(&string(status)));
    // SAFETY: a constant on every iOS.
    let body = unsafe { UIFontTextStyleBody };
    text(&content.textProperties(), body, 0, |p| p.accent_text);
    cell.setAccessoryView(None);
    cell.setAccessibilityLabel(None, mtm);
    finish(cell, &content, false);
    // SAFETY: a constant on every iOS.
    cell.setAccessibilityTraits(unsafe { UIAccessibilityTraitNone }, mtm);
    cell.setAccessibilityHint(None, mtm);
}

fn finish(cell: &UITableViewCell, content: &UIListContentConfiguration, can_tap: bool) {
    cell.setContentConfiguration(Some(ProtocolObject::from_ref(content)));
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

    fn row(&self, path: &NSIndexPath) -> Option<Row> {
        let at = usize::try_from(path.row()).ok()?;
        let view = self.ivars().view.borrow();
        view.rows.get(at).filter(|_| path.section() == 1).cloned()
    }

    /// False if `view` is another screen.
    pub fn show(&self, view: &View) -> bool {
        let old = self.ivars().view.borrow().clone();
        if !screen::is_same(&old.shape, &view.shape, self.ivars().place) {
            return false;
        }
        if old == *view {
            return true;
        }
        self.ivars().view.replace(view.clone());
        if old.shape != view.shape {
            self.dress();
        }
        if !self.isViewLoaded() {
            return true;
        }
        let Some(table) = self.tableView() else {
            return true;
        };
        if old.rows != view.rows || old.status != view.status {
            // It keeps its place.
            table.reloadData();
        }
        let is_new = old.status != view.status && table.window().is_some();
        if let Some(status) = view.status.as_ref().filter(|_| is_new) {
            speech::say(status, self.mtm());
        }
        true
    }
}
