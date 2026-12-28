//! All emojis, to react with one: a field for a search, a button for each group, and rows that
//! scroll. `aulora-screens` says what is in them.
use std::cell::{Cell, OnceCell, RefCell};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::ptr::NonNull;

use aulora_screens::aim;
use aulora_screens::reacting::{Cell as Emoji, Row, SEARCH, Section, Tone};
use aulora_screens::view::{Row as Line, View};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::{action, weakly};
use aulora_ui_uikit::speech;
use aulora_ui_uikit::theme::{color, font, string};
use block2::{DynBlock, RcBlock};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSArray, NSIndexPath, NSInteger, NSRect, NSString, ns_string};
use objc2_ui_kit::{
    NSIndexPathUIKitAdditions, NSLayoutConstraint, NSObjectUIAccessibility, UIBarButtonItem,
    UIBarPositioningDelegate, UIButton, UIButtonType, UIContentSizeCategoryAdjusting,
    UIControlState, UIDeferredMenuElement, UIFontTextStyleBody, UIFontTextStyleTitle1,
    UILayoutConstraintAxis, UIMenu, UIMenuElement, UIScrollView, UIScrollViewDelegate,
    UIScrollViewKeyboardDismissMode, UISearchBar, UISearchBarDelegate, UISearchBarStyle,
    UIStackView, UIStackViewDistribution, UITableView, UITableViewCell,
    UITableViewCellSelectionStyle, UITableViewCellSeparatorStyle, UITableViewCellStyle,
    UITableViewDataSource, UITableViewDelegate, UITableViewScrollPosition, UITableViewStyle,
    UIView, UIViewController,
};

use crate::app;
use crate::list;
use crate::screen::{self, Place};
use crate::touches::{self, Aimed, Instead, Touches};

/// The least that a finger hits, in points. It grows with the text size.
const TARGET: f64 = 44.;
/// Shows the skin tone on a button.
const HAND: &str = "✋";

#[derive(Default)]
struct LineIvars {
    row: OnceCell<Retained<UIStackView>>,
    buttons: RefCell<Vec<Retained<UIButton>>>,
    /// Never borrowed across a call to UIKit.
    emojis: RefCell<Vec<Emoji>>,
}

define_class!(
    // SAFETY: UITableViewCell can be subclassed, and its designated initializer is
    // overridden with a call to super. No Drop.
    #[unsafe(super(UITableViewCell))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraEmojiLine"]
    #[ivars = LineIvars]
    struct EmojiLine;

    impl EmojiLine {
        /// The table creates its cells itself.
        #[unsafe(method_id(initWithStyle:reuseIdentifier:))]
        fn init_with_style(
            this: Allocated<Self>,
            style: UITableViewCellStyle,
            id: Option<&NSString>,
        ) -> Retained<Self> {
            let this = this.set_ivars(LineIvars::default());
            // SAFETY: the designated initializer, with the arguments that came.
            let this: Retained<Self> =
                unsafe { msg_send![super(this), initWithStyle: style, reuseIdentifier: id] };
            this.build();
            this
        }
    }
);

/// A menu whose choices are only made when someone opens it.
fn later(
    make: impl Fn() -> Vec<Retained<UIMenuElement>> + 'static,
    mtm: MainThreadMarker,
) -> Retained<UIMenu> {
    type Take = DynBlock<dyn Fn(NonNull<NSArray<UIMenuElement>>)>;
    let provider = RcBlock::new(move |take: NonNull<Take>| {
        let all = NSArray::from_retained_slice(&make());
        // SAFETY: UIKit passes a valid block, and wants to hear from it once.
        unsafe { take.as_ref() }.call((NonNull::from(&*all),));
    });
    // SAFETY: a valid block, which UIKit copies and calls on the main thread.
    let element = unsafe { UIDeferredMenuElement::elementWithUncachedProvider(&provider, mtm) };
    UIMenu::menuWithChildren(
        &NSArray::from_retained_slice(&[Retained::into_super(element)]),
        mtm,
    )
}

impl EmojiLine {
    fn build(&self) {
        let mtm = self.mtm();
        let row = UIStackView::new(mtm);
        row.setDistribution(UIStackViewDistribution::FillEqually);
        row.setTranslatesAutoresizingMaskIntoConstraints(false);
        let content = self.contentView();
        content.addSubview(&row);
        let edge = f64::from(tokens::space(2));
        let height = row
            .heightAnchor()
            .constraintGreaterThanOrEqualToConstant(TARGET);
        // It can give way while the table still guesses the row's height.
        height.setPriority(999.);
        let limits = [
            row.topAnchor()
                .constraintEqualToAnchor(&content.topAnchor()),
            row.bottomAnchor()
                .constraintEqualToAnchor(&content.bottomAnchor()),
            row.leadingAnchor()
                .constraintEqualToAnchor_constant(&content.leadingAnchor(), edge),
            row.trailingAnchor()
                .constraintEqualToAnchor_constant(&content.trailingAnchor(), -edge),
            height,
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        self.setSelectionStyle(UITableViewCellSelectionStyle::None);
        self.setBackgroundColor(Some(&color(|p| p.surface_1)));
        let is_first = self.ivars().row.set(row).is_ok();
        assert!(is_first, "a cell is built once");
    }

    fn emoji(&self, at: usize) -> Option<Emoji> {
        self.ivars().emojis.borrow().get(at).cloned()
    }

    fn add_button(&self, at: usize) -> Retained<UIButton> {
        let mtm = self.mtm();
        let choose = weakly(self, move |line: &Self| {
            let now = line.emoji(at).map(|emoji| emoji.text);
            if let Some(emoji) = touches::emoji(at, now) {
                app::pick_emoji(&emoji);
            }
        });
        let tap = action("", None, choose, mtm);
        let button = UIButton::buttonWithType_primaryAction(UIButtonType::Custom, Some(&tap), mtm);
        if let Some(label) = button.titleLabel() {
            // SAFETY: a constant on every iOS, and the property accepts any font.
            unsafe { label.setFont(Some(&font(UIFontTextStyleTitle1))) };
            label.setAdjustsFontForContentSizeCategory(true);
        }
        button
    }

    /// Shows these, of which there are at most `columns`.
    fn show(&self, emojis: &[Emoji], columns: usize) {
        let mtm = self.mtm();
        self.ivars().emojis.replace(emojis.to_vec());
        let row = self.ivars().row.get().expect("the initializer built it");
        let mut buttons = self.ivars().buttons.borrow().clone();
        while buttons.len() < columns {
            let button = self.add_button(buttons.len());
            row.addArrangedSubview(&button);
            buttons.push(button);
        }
        self.ivars().buttons.replace(buttons.clone());
        for (at, button) in buttons.iter().enumerate() {
            let emoji = emojis.get(at);
            // In a short row the others keep their places.
            button.setHidden(at >= columns);
            button.setEnabled(emoji.is_some());
            button.setIsAccessibilityElement(emoji.is_some(), mtm);
            let words = emoji.map(|emoji| string(&emoji.text));
            button.setTitle_forState(words.as_deref(), UIControlState::Normal);
            let spoken = emoji.map(|emoji| string(&emoji.spoken()));
            button.setAccessibilityLabel(spoken.as_deref(), mtm);
            let menu = emoji.filter(|emoji| app::emoji_choices(emoji).len() > 1);
            let menu = menu.map(|emoji| {
                let emoji = emoji.clone();
                later(move || choices(&emoji), mtm)
            });
            // It opens after a long press.
            button.setMenu(menu.as_deref());
        }
    }
}

/// The skin tones of one emoji.
fn choices(emoji: &Emoji) -> Vec<Retained<UIMenuElement>> {
    let Some(mtm) = MainThreadMarker::new() else {
        return vec![];
    };
    let each = app::emoji_choices(emoji).into_iter().map(|choice| {
        let text = choice.text.clone();
        let choose = move || app::pick_emoji(&text);
        Retained::into_super(action(&choice.text, None, choose, mtm))
    });
    each.collect()
}

/// What one row shows.
enum Content {
    Heading(&'static str),
    /// With how many have place there.
    Emojis(Vec<Emoji>, usize),
}

/// What the table shows now.
#[derive(Clone, Default, PartialEq)]
pub struct Grid {
    pub rows: Vec<Row>,
    pub emojis: Vec<Emoji>,
    pub sections: Vec<(Section, usize)>,
    pub columns: usize,
    pub tone: Option<Tone>,
    pub query: String,
}

struct Parts {
    table: Retained<UITableView>,
    touches: Touches,
    groups: Retained<UIStackView>,
}

pub struct EmojisIvars {
    /// Never borrowed across a call to UIKit, like the next one.
    view: RefCell<View>,
    shown: RefCell<Grid>,
    place: Place,
    parts: OnceCell<Parts>,
    columns: Cell<usize>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraEmojis"]
    #[ivars = EmojisIvars]
    pub struct Emojis;

    impl Emojis {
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
            let Some(parts) = self.ivars().parts.get() else {
                return;
            };
            let width = parts.table.bounds().size.width - 2. * f64::from(tokens::space(2));
            // SAFETY: a constant on every iOS, and a plain getter.
            let line = unsafe { font(UIFontTextStyleTitle1).lineHeight() };
            let columns = (width / (line * 1.3).max(TARGET)).floor().max(1.) as usize;
            if width > 0. && self.ivars().columns.replace(columns) != columns {
                app::emoji_columns(columns);
            }
        }
    }

    unsafe impl NSObjectProtocol for Emojis {}
    unsafe impl UIScrollViewDelegate for Emojis {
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

    unsafe impl UIBarPositioningDelegate for Emojis {}

    unsafe impl UISearchBarDelegate for Emojis {
        #[unsafe(method(searchBar:textDidChange:))]
        fn searched(&self, _: &UISearchBar, words: &NSString) {
            app::find_emoji(&words.to_string());
        }

        /// The keyboard makes way for what was found.
        #[unsafe(method(searchBarSearchButtonClicked:))]
        fn done(&self, search: &UISearchBar) {
            search.resignFirstResponder();
        }
    }

    unsafe impl UITableViewDataSource for Emojis {
        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn rows(&self, _: &UITableView, _: NSInteger) -> NSInteger {
            self.ivars().shown.borrow().rows.len() as NSInteger
        }

        #[unsafe(method_id(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
            let row = self.row(path);
            let id = if matches!(row, Some(Content::Heading(_))) {
                ns_string!("heading")
            } else {
                ns_string!("emojis")
            };
            let cell = table.dequeueReusableCellWithIdentifier_forIndexPath(id, path);
            match (row, cell.downcast_ref::<EmojiLine>()) {
                (Some(Content::Heading(name)), _) => heading(&cell, name, self.mtm()),
                (Some(Content::Emojis(emojis, columns)), Some(line)) => line.show(&emojis, columns),
                _ => {}
            }
            cell
        }
    }

    unsafe impl UITableViewDelegate for Emojis {}
);

fn heading(cell: &UITableViewCell, name: &str, mtm: MainThreadMarker) {
    let line = Line {
        title: name.to_owned(),
        is_heading: true,
        ..Line::default()
    };
    list::fill(cell, &line, mtm);
}

impl Aimed for Emojis {
    fn stands(&self) -> Vec<aim::Place> {
        let Some(parts) = self.ivars().parts.get() else {
            return vec![];
        };
        touches::places(&parts.table, 0, |at| self.name(at))
    }

    fn instead(&self, id: i64) -> Instead {
        let rows = self.ivars().shown.borrow().rows.len();
        let at = (0..rows).find(|at| self.name(*at) == Some(id));
        let shown = self.ivars().shown.borrow();
        let emojis = match at.and_then(|at| shown.rows.get(at)) {
            Some(Row::Cells(cells)) => shown.emojis.get(cells.clone()),
            _ => None,
        };
        let emojis = emojis.unwrap_or_default().iter();
        Instead {
            emojis: emojis.map(|emoji| emoji.text.clone()).collect(),
            ..Instead::default()
        }
    }
}

impl Emojis {
    pub fn new(view: &View, place: Place, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(EmojisIvars {
            view: RefCell::new(view.clone()),
            shown: RefCell::default(),
            place,
            parts: OnceCell::new(),
            columns: Cell::new(0),
        });
        // SAFETY: UIViewController's plain initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setTitle(Some(&string(&view.shape.title)));
        screen::dress(&this.navigationItem(), &view.shape, place, mtm);
        this
    }

    /// A row has no name of its own, so it is another one if there is something else in it.
    fn name(&self, at: usize) -> Option<i64> {
        let shown = self.ivars().shown.borrow();
        let mut hash = DefaultHasher::new();
        match shown.rows.get(at)? {
            Row::Heading(section) => section.name().hash(&mut hash),
            Row::Cells(cells) => {
                for emoji in shown.emojis.get(cells.clone())? {
                    emoji.text.hash(&mut hash);
                }
            }
        }
        Some(hash.finish().cast_signed())
    }

    fn row(&self, path: &NSIndexPath) -> Option<Content> {
        let shown = self.ivars().shown.borrow();
        Some(match shown.rows.get(usize::try_from(path.row()).ok()?)? {
            Row::Heading(section) => Content::Heading(section.name()),
            Row::Cells(cells) => {
                let emojis = shown.emojis.get(cells.clone())?.to_vec();
                Content::Emojis(emojis, shown.columns)
            }
        })
    }

    /// False if `view` is another screen.
    pub fn show(&self, view: &View) -> bool {
        let old = self.ivars().view.borrow().clone();
        if !screen::is_same(&old.shape, &view.shape, self.ivars().place) {
            return false;
        }
        self.ivars().view.replace(view.clone());
        if let Some(status) = view.status.as_ref().filter(|_| old.status != view.status) {
            speech::say(status, self.mtm());
        }
        self.refresh();
        true
    }

    fn build(&self) {
        let mtm = self.mtm();
        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.surface_1)));
        let search = UISearchBar::new(mtm);
        // Short enough for the largest letters. The title says what it is for, and VoiceOver
        // says it too.
        search.setPlaceholder(Some(ns_string!("Search")));
        let field = search.searchTextField();
        field.setAccessibilityLabel(Some(&string(SEARCH)), mtm);
        search.setSearchBarStyle(UISearchBarStyle::Minimal);
        search.setDelegate(Some(ProtocolObject::from_ref(self)));
        let table =
            UITableView::initWithFrame_style(mtm.alloc(), NSRect::ZERO, UITableViewStyle::Plain);
        table.setBackgroundColor(Some(&color(|p| p.surface_1)));
        table.setSeparatorStyle(UITableViewCellSeparatorStyle::None);
        table.setKeyboardDismissMode(UIScrollViewKeyboardDismissMode::OnDrag);
        table.setEstimatedRowHeight(TARGET);
        speech::has_rows(&table, false, mtm);
        // SAFETY: both are UITableViewCells. UIKit holds the data source and the delegate
        // weakly, and this controller owns the table.
        unsafe {
            table.registerClass_forCellReuseIdentifier(
                Some(UITableViewCell::class()),
                ns_string!("heading"),
            );
            table.registerClass_forCellReuseIdentifier(
                Some(EmojiLine::class()),
                ns_string!("emojis"),
            );
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        table.setDataSource(Some(ProtocolObject::from_ref(self)));
        let (scroll, groups) = crate::talk::names(mtm);
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        let parts: [&UIView; 3] = [&search, &scroll, &table];
        for part in parts {
            column.addArrangedSubview(part);
        }
        scroll.setHidden(false);
        column.setTranslatesAutoresizingMaskIntoConstraints(false);
        root.addSubview(&column);
        let safe = root.safeAreaLayoutGuide();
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
                .constraintEqualToAnchor(&root.keyboardLayoutGuide().topAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        let parts = Parts {
            touches: Touches::on(self, &table, mtm),
            table,
            groups,
        };
        let is_first = self.ivars().parts.set(parts).is_ok();
        assert!(is_first, "viewDidLoad runs once");
    }

    fn refresh(&self) {
        let (Some(parts), Some(new)) = (self.ivars().parts.get(), app::emojis()) else {
            return;
        };
        let old = self.ivars().shown.borrow().clone();
        if old == new {
            return;
        }
        // Somebody has searched, chosen another skin tone or turned the phone.
        let own = |grid: &Grid| (grid.query.clone(), grid.tone, grid.columns);
        let is_own = own(&old) != own(&new);
        if !is_own && parts.touches.holds() {
            return;
        }
        parts.touches.before();
        self.ivars().shown.replace(new.clone());
        parts.table.reloadData();
        speech::has_rows(&parts.table, !new.rows.is_empty(), self.mtm());
        if is_own {
            parts.touches.moved();
        }
        if old.query != new.query && !new.rows.is_empty() {
            self.scroll_to(0);
        }
        if old.sections != new.sections {
            self.show_groups(parts, &new.sections);
        }
        if old.rows.is_empty() || old.tone != new.tone {
            self.show_tone(new.tone);
        }
    }

    /// Somebody has scrolled, or wanted to be elsewhere.
    fn has_gone(&self) {
        if let Some(parts) = self.ivars().parts.get() {
            parts.touches.moved();
        }
    }

    fn scroll_to(&self, row: usize) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        // UIKit throws on a row that isn't there.
        if row < parts.table.numberOfRowsInSection(0) as usize {
            let path = NSIndexPath::indexPathForRow_inSection(row as NSInteger, 0);
            let top = UITableViewScrollPosition::Top;
            parts
                .table
                .scrollToRowAtIndexPath_atScrollPosition_animated(&path, top, false);
        }
    }

    fn show_groups(&self, parts: &Parts, sections: &[(Section, usize)]) {
        let mtm = self.mtm();
        for button in parts.groups.arrangedSubviews().to_vec() {
            button.removeFromSuperview();
        }
        for (section, row) in sections {
            let sample = match section {
                Section::Recent => "🕘",
                Section::Group(group) => group.sample(),
                Section::Found => continue,
            };
            let row = *row;
            let go = weakly(self, move |own: &Self| {
                own.scroll_to(row);
                own.has_gone();
            });
            let tap = action(sample, None, go, mtm);
            let button =
                UIButton::buttonWithType_primaryAction(UIButtonType::System, Some(&tap), mtm);
            button.setAccessibilityLabel(Some(&string(section.name())), mtm);
            if let Some(label) = button.titleLabel() {
                // SAFETY: a constant on every iOS, and the property accepts any font.
                unsafe { label.setFont(Some(&font(UIFontTextStyleBody))) };
                label.setAdjustsFontForContentSizeCategory(true);
            }
            let limits = [
                button
                    .widthAnchor()
                    .constraintGreaterThanOrEqualToConstant(TARGET),
                button
                    .heightAnchor()
                    .constraintGreaterThanOrEqualToConstant(TARGET),
            ];
            NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
            parts.groups.addArrangedSubview(&button);
        }
    }

    /// The button in the bar shows a hand in the tone, and opens a menu with all of them.
    fn show_tone(&self, tone: Option<Tone>) {
        let mtm = self.mtm();
        let hands = app::hands(HAND);
        let shown = hands.iter().find(|(own, _)| *own == tone);
        let title = shown.map_or(HAND, |(_, hand)| hand.as_str());
        let each = hands.iter().map(|(tone, hand)| {
            let tone = *tone;
            let name = tone.map_or("No skin tone", Tone::name);
            let title = format!("{hand} {name}");
            let choose = move || app::emoji_tone(tone);
            Retained::into_super(action(&title, None, choose, mtm))
        });
        let each: Vec<Retained<UIMenuElement>> = each.collect();
        let menu = UIMenu::menuWithChildren(&NSArray::from_retained_slice(&each), mtm);
        let title = string(title);
        let item = UIBarButtonItem::initWithTitle_menu(mtm.alloc(), Some(&title), Some(&menu));
        let name = tone.map_or("No skin tone", Tone::name);
        let spoken = string(&format!("Skin tone, {name}"));
        item.setAccessibilityLabel(Some(&spoken), mtm);
        self.navigationItem().setRightBarButtonItem(Some(&item));
    }
}
