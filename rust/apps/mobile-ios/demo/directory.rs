//! The conversation list and its search, at the root of the navigation stack.
use std::cell::RefCell;

use aulora_chat::SearchHit;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSIndexPath, NSInteger, NSString, ns_string,
};
use objc2_ui_kit::{
    NSForegroundColorAttributeName, NSIndexPathUIKitAdditions, NSObjectUIAccessibility,
    UIAccessibilityAnnouncementNotification, UIAccessibilityPostNotification,
    UIAccessibilityTraitButton, UIFontTextStyleHeadline, UIFontTextStyleSubheadline,
    UIListContentConfiguration, UINavigationItemBackButtonDisplayMode,
    UINavigationItemSearchBarPlacement, UIScrollViewDelegate, UIScrollViewKeyboardDismissMode,
    UISearchController, UISearchResultsUpdating, UITableView, UITableViewCell,
    UITableViewCellSelectionStyle, UITableViewController, UITableViewDataSource,
    UITableViewDelegate, UITableViewStyle,
};

use crate::app::{select, with_chat};
use crate::chat::ChatController;
use crate::header;
use aulora_ui_uikit::theme::{color, string, text};

pub struct DirectoryIvars {
    /// What each row shows and opens. Rows and taps both read it, and it only
    /// changes just before a reload, so they agree. Never hold a borrow across
    /// a UIKit call.
    rows: RefCell<Vec<SearchHit>>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UITableViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraDirectoryController"]
    #[ivars = DirectoryIvars]
    pub struct DirectoryController;

    impl DirectoryController {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            if let Some(table) = self.tableView() {
                table.setBackgroundColor(Some(&color(|p| p.surface_1)));
                table.setSeparatorColor(Some(&color(|p| p.border)));
                table.setKeyboardDismissMode(UIScrollViewKeyboardDismissMode::OnDrag);
                for id in [ns_string!("conversation"), ns_string!("empty")] {
                    // SAFETY: a UITableViewCell class, as required.
                    unsafe {
                        table.registerClass_forCellReuseIdentifier(
                            Some(UITableViewCell::class()),
                            id,
                        );
                    }
                }
            }
            self.add_search();
        }

        /// Coming back from a chat, whose draft is saved on every edit, so
        /// the rows and matches are already current while the list slides in.
        #[unsafe(method(viewWillAppear:))]
        fn view_will_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewWillAppear: animated] };
            self.refresh();
        }

        /// Runs once a pop finishes. A cancelled back swipe never gets here,
        /// so its conversation stays open.
        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            // A chat pushed in the meantime is already on top and stays open.
            let top = self.navigationController().and_then(|n| n.topViewController());
            if top.is_some_and(|top| top.isEqual(Some(self))) {
                with_chat(|chat| chat.back());
            }
        }
    }

    unsafe impl NSObjectProtocol for DirectoryController {}
    unsafe impl UIScrollViewDelegate for DirectoryController {}

    unsafe impl UISearchResultsUpdating for DirectoryController {
        /// Runs when search opens or closes, and on every edit, including the
        /// clear button.
        #[unsafe(method(updateSearchResultsForSearchController:))]
        fn search_changed(&self, _: &UISearchController) {
            if !self.refresh() {
                return;
            }
            let count = self.ivars().rows.borrow().len();
            let result = match count {
                0 => "No results".to_owned(),
                1 => "1 conversation".to_owned(),
                _ => format!("{count} conversations"),
            };
            // SAFETY: a constant, posted with the string argument it expects.
            unsafe {
                UIAccessibilityPostNotification(
                    UIAccessibilityAnnouncementNotification,
                    Some(&string(&result)),
                );
            }
        }
    }

    unsafe impl UITableViewDataSource for DirectoryController {
        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn rows(&self, _: &UITableView, _: NSInteger) -> NSInteger {
            // One row says so when nothing matches.
            self.ivars().rows.borrow().len().max(1) as NSInteger
        }

        #[unsafe(method_id(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
            match self.hit(path) {
                Some(hit) => self.conversation_cell(table, path, &hit),
                None => self.empty_cell(table, path),
            }
        }
    }

    unsafe impl UITableViewDelegate for DirectoryController {
        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn selected(&self, _: &UITableView, path: &NSIndexPath) {
            if let Some(hit) = self.hit(path)
                && let Some(navigation) = self.navigationController()
                && select(hit.conversation)
            {
                let (query, matches) = (self.query(), hit.matches());
                let chat = ChatController::new(hit.conversation, query, matches, self.mtm());
                navigation.pushViewController_animated(&chat, true);
            }
        }
    }
);

impl DirectoryController {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DirectoryIvars {
            rows: RefCell::new(with_chat(|chat| chat.search_hits(""))),
        });
        // SAFETY: UITableViewController's designated initializer.
        let this: Retained<Self> =
            unsafe { msg_send![super(this), initWithStyle: UITableViewStyle::Plain] };
        // Set before the view loads, because it also names the back button. The
        // chat needs the room, so only the arrow shows.
        this.setTitle(Some(ns_string!("Aulora")));
        let item = this.navigationItem();
        item.setBackButtonDisplayMode(UINavigationItemBackButtonDisplayMode::Minimal);
        header::show(&item, "Aulora", mtm);
        this
    }

    fn add_search(&self) {
        let mtm = self.mtm();
        let search = UISearchController::initWithSearchResultsController(mtm.alloc(), None);
        // This list shows its own matches, so they must stay clear and tappable.
        search.setObscuresBackgroundDuringPresentation(false);
        // Keeps the offline cue in view.
        search.setHidesNavigationBarDuringPresentation(false);
        // Held weakly. This controller's navigation item owns the search.
        search.setSearchResultsUpdater(Some(ProtocolObject::from_ref(self)));

        let hint = ns_string!("Search conversations");
        let bar = search.searchBar();
        bar.setPlaceholder(Some(hint));
        let field = bar.searchTextField();
        field.setTextColor(Some(&color(|p| p.text)));
        // The system's placeholder gray is too faint on the light bar.
        let muted = color(|p| p.text_muted);
        let ink: &AnyObject = &muted;
        // SAFETY: a constant key, with the UIColor value it expects.
        let hint = unsafe {
            let attributes = NSDictionary::from_slices(&[NSForegroundColorAttributeName], &[ink]);
            NSAttributedString::new_with_attributes(hint, &attributes)
        };
        field.setAttributedPlaceholder(Some(&hint));

        let item = self.navigationItem();
        item.setSearchController(Some(&search));
        item.setHidesSearchBarWhenScrolling(false);
        // Newer versions of iOS would otherwise move it to the bottom edge.
        item.setPreferredSearchBarPlacement(UINavigationItemSearchBarPlacement::Stacked);
        // Keeps an active search on this screen when a chat is pushed over it.
        self.setDefinesPresentationContext(true);
    }

    fn query(&self) -> String {
        self.navigationItem()
            .searchController()
            .and_then(|search| search.searchBar().text())
            .map(|query| query.to_string())
            .unwrap_or_default()
    }

    /// Searches again and redraws every row. Returns whether different
    /// conversations match, which a new preview alone doesn't change. An empty
    /// query matches every conversation.
    fn refresh(&self) -> bool {
        let query = self.query();
        let rows = with_chat(|chat| chat.search_hits(&query));
        let conversations = rows.iter().map(|hit| hit.conversation);
        let old = self.ivars().rows.borrow();
        let changed = !old.iter().map(|hit| hit.conversation).eq(conversations);
        drop(old);
        self.ivars().rows.replace(rows);
        if let Some(table) = self.tableView() {
            table.reloadData();
        }
        changed
    }

    /// The match at `path`, or `None` for the "No results" row.
    fn hit(&self, path: &NSIndexPath) -> Option<SearchHit> {
        self.ivars().rows.borrow().get(path.row() as usize).cloned()
    }

    fn conversation_cell(
        &self,
        table: &UITableView,
        path: &NSIndexPath,
        hit: &SearchHit,
    ) -> Retained<UITableViewCell> {
        let title = with_chat(|chat| chat.conversations()[hit.conversation].title);
        let id = ns_string!("conversation");
        let cell = self.row(table, path, id, title, hit.preview.as_deref());
        // SAFETY: a constant on every supported iOS.
        cell.setAccessibilityTraits(unsafe { UIAccessibilityTraitButton }, self.mtm());
        cell
    }

    /// A row, so it scrolls clear of the keyboard and VoiceOver can reach it.
    fn empty_cell(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
        let cell = self.row(table, path, ns_string!("empty"), "No results", None);
        cell.setSelectionStyle(UITableViewCellSelectionStyle::None);
        cell
    }

    fn row(
        &self,
        table: &UITableView,
        path: &NSIndexPath,
        id: &NSString,
        title: &str,
        detail: Option<&str>,
    ) -> Retained<UITableViewCell> {
        let cell = table.dequeueReusableCellWithIdentifier_forIndexPath(id, path);
        let content = UIListContentConfiguration::subtitleCellConfiguration(self.mtm());
        content.setText(Some(&string(title)));
        content.setSecondaryText(detail.map(string).as_deref());
        // SAFETY: both styles are constants on every supported iOS.
        let (headline, subheadline) =
            unsafe { (UIFontTextStyleHeadline, UIFontTextStyleSubheadline) };
        text(&content.textProperties(), headline, 0, |p| p.text);
        let detail = content.secondaryTextProperties();
        text(&detail, subheadline, 2, |p| p.text_muted);
        cell.setContentConfiguration(Some(ProtocolObject::from_ref(&*content)));
        cell.setBackgroundColor(Some(&color(|p| p.surface_1)));
        cell
    }
}
