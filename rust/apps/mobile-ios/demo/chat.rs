//! One conversation: its messages above a native composer.
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use aulora_chat::Matches;
use aulora_tokens as tokens;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{NSObjectProtocol, ProtocolObject, Sel};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_foundation::{
    NSArray, NSIndexPath, NSInteger, NSObject, NSPoint, NSRange, NSRect, NSSize, NSString,
    ns_string,
};
use objc2_ui_kit::{
    NSDirectionalEdgeInsets, NSIndexPathUIKitAdditions, NSLayoutConstraint,
    NSObjectUIAccessibility, NSObjectUIAccessibilityAction,
    UIAccessibilityAnnouncementNotification, UIAccessibilityLayoutChangedNotification,
    UIAccessibilityPostNotification, UIAccessibilityScreenChangedNotification, UIAxis,
    UIBackgroundConfiguration, UIBarButtonItem, UIBarButtonItemStyle, UIButton,
    UIButtonConfiguration, UIContentSizeCategoryAdjusting,
    UIContentSizeCategoryExtraExtraExtraLarge, UIContextMenuConfiguration, UIControlEvents, UIFont,
    UIFontTextStyleBody, UIFontTextStyleFootnote, UIFontTextStyleHeadline, UIImage, UILabel,
    UILayoutConstraintAxis, UIListContentConfiguration, UIScrollView, UIScrollViewDelegate,
    UIScrollViewKeyboardDismissMode, UIStackView, UIStackViewAlignment, UITableView,
    UITableViewCell, UITableViewCellSelectionStyle, UITableViewCellSeparatorStyle,
    UITableViewDataSource, UITableViewDelegate, UITableViewScrollPosition, UITableViewStyle,
    UITextInput, UITextView, UITextViewDelegate, UIView, UIViewController,
};

use crate::app::{select, with_chat};
use crate::{copy, edit, header};
use aulora_ui_uikit::theme::{color, label, string, text};

/// Every supported iOS device is 64-bit.
type CGFloat = f64;

/// Minimum touch target, and the composer's height at one line.
const TARGET: CGFloat = 44.;
/// The composer grows to this many lines, then scrolls.
const COMPOSER_LINES: CGFloat = 5.;
const GAP: CGFloat = tokens::space(2) as CGFloat;
const EDGE: CGFloat = tokens::space(4) as CGFloat;
/// Space above and below each message, inside its row.
const ROW: CGFloat = 6.;

struct Views {
    table: Retained<UITableView>,
    composer: Retained<UITextView>,
    placeholder: Retained<UILabel>,
    send: Retained<UIButton>,
    composer_height: Retained<NSLayoutConstraint>,
    /// What's being replied to and a cancel button, above the composer. It's
    /// hidden and takes no space otherwise.
    reply: Retained<UIStackView>,
    reply_text: Retained<UILabel>,
    /// Ends the messages at the reply, or at the composer. One is active.
    above_reply: Retained<NSLayoutConstraint>,
    above_composer: Retained<NSLayoutConstraint>,
    /// "2/5" in the navigation bar, when there's more than one match. Never
    /// hold a borrow across a UIKit call.
    position: RefCell<Option<Retained<UILabel>>>,
}

pub struct ChatIvars {
    index: usize,
    /// The search that opened this chat at a message, until a send. Edits match
    /// against it again, even after one has left no matches. Never hold a
    /// borrow across a UIKit call.
    query: RefCell<Option<String>>,
    views: OnceCell<Views>,
    /// Table height at the last layout, to keep the newest message in view
    /// when the keyboard or composer takes space.
    table_height: Cell<CGFloat>,
    /// The messages matching `query`, if any. The current one is highlighted.
    /// Leaving the chat drops this controller, and the matches with it. Never
    /// hold a borrow across a UIKit call.
    matches: RefCell<Option<Matches>>,
    /// The current match while layout changes should keep it in view, which
    /// ends once the reader scrolls.
    held: Cell<Option<usize>>,
    /// A cancelled back swipe makes the chat appear again.
    appeared: Cell<bool>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraChatController"]
    #[ivars = ChatIvars]
    pub struct ChatController;

    impl ChatController {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            self.build();
        }

        #[unsafe(method(viewWillAppear:))]
        fn view_will_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewWillAppear: animated] };
            select(self.ivars().index);
            let draft = with_chat(|chat| chat.draft().to_owned());
            let composer = &self.views().composer;
            // Leave the editor alone when a back swipe is cancelled, which
            // keeps the caret.
            if composer.text().to_string() != draft {
                composer.setText(Some(&string(&draft)));
            }
            self.composer_changed();
            self.show_reply();
        }

        /// The navigation bar and keyboard have settled by now.
        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            if self.ivars().appeared.replace(true) {
                return;
            }
            if let Some(row) = self.ivars().held.get() {
                self.show_match(row);
                // Start VoiceOver on the match, not at the top of the screen.
                self.focus_voice_over_on_message(row);
            }
        }

        /// Back button and back swipe both come through here, before the
        /// directory closes the conversation.
        #[unsafe(method(viewWillDisappear:))]
        fn view_will_disappear(&self, animated: bool) {
            self.commit_draft();
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewWillDisappear: animated] };
        }

        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            self.fit_composer();
            let table = &self.views().table;
            let (old, new) = (self.ivars().table_height.get(), table.bounds().size.height);
            if old != new {
                self.ivars().table_height.set(new);
                let below = table.contentSize().height - table.contentOffset().y - old;
                if let Some(row) = self.ivars().held.get() {
                    self.show_match(row);
                } else if old == 0. || below < TARGET {
                    self.show_newest(false);
                }
            }
        }

        #[unsafe(method(auloraSend))]
        fn send(&self) {
            let views = self.views();
            self.commit_draft();
            if !with_chat(|chat| chat.selected() == Some(self.ivars().index) && chat.send()) {
                return;
            }
            self.ivars().query.replace(None);
            self.ivars().matches.replace(None);
            self.ivars().held.set(None);
            self.navigationItem().setRightBarButtonItems(None);
            views.composer.setText(None);
            self.composer_changed();
            self.show_reply();
            views.table.reloadData();
            self.show_newest(true);
            // SAFETY: a constant, posted with the string argument it expects.
            unsafe {
                UIAccessibilityPostNotification(
                    UIAccessibilityAnnouncementNotification,
                    Some(ns_string!("Message added")),
                );
            }
        }

        /// Leaves the draft, its composition and the keyboard alone.
        #[unsafe(method(auloraCancelReply))]
        fn cancel_reply(&self) {
            with_chat(|chat| {
                if chat.selected() == Some(self.ivars().index) {
                    chat.cancel_reply();
                }
            });
            self.show_reply();
            self.focus_voice_over_on_composer();
        }

        #[unsafe(method(auloraOlderMatch))]
        fn older_match(&self) {
            self.step(false);
        }

        #[unsafe(method(auloraNewerMatch))]
        fn newer_match(&self) {
            self.step(true);
        }
    }

    unsafe impl NSObjectProtocol for ChatController {}

    unsafe impl UITableViewDelegate for ChatController {
        /// A tap on a message, or a double tap in VoiceOver, replies to it.
        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn message_tapped(&self, table: &UITableView, path: &NSIndexPath) {
            table.deselectRowAtIndexPath_animated(path, false);
            let (index, row) = (self.ivars().index, path.row() as usize);
            if with_chat(|chat| chat.selected() == Some(index) && chat.reply_to(row)) {
                self.show_reply();
                self.views().composer.becomeFirstResponder();
                self.focus_voice_over_on_composer();
            }
        }

        /// A long press on a message.
        #[unsafe(method_id(tableView:contextMenuConfigurationForRowAtIndexPath:point:))]
        fn message_menu(
            &self,
            _: &UITableView,
            path: &NSIndexPath,
            _: NSPoint,
        ) -> Option<Retained<UIContextMenuConfiguration>> {
            let row = path.row() as usize;
            with_chat(|chat| chat.messages().get(row).map(|message| string(&message.body)))
                .map(|body| copy::menu(body, self.edit_action(row), self.mtm()))
        }
    }

    /// The composer scrolls too, and reports here as well.
    unsafe impl UIScrollViewDelegate for ChatController {
        #[unsafe(method(scrollViewWillBeginDragging:))]
        fn drag_began(&self, view: &UIScrollView) {
            if view.isEqual(Some(&self.views().table)) {
                self.ivars().held.set(None);
            }
        }

        /// A tap on the status bar.
        #[unsafe(method(scrollViewDidScrollToTop:))]
        fn scrolled_to_top(&self, view: &UIScrollView) {
            if view.isEqual(Some(&self.views().table)) {
                self.ivars().held.set(None);
            }
        }
    }

    unsafe impl UITextViewDelegate for ChatController {
        // The same limit as Android's LengthFilter. Reject an overlong paste
        // before it replaces the draft.
        #[unsafe(method(textView:shouldChangeTextInRange:replacementText:))]
        fn allow_edit(&self, view: &UITextView, range: NSRange, replacement: &NSString) -> bool {
            edit::fits(view, range, replacement, edit::LIMIT)
        }

        #[unsafe(method(textViewDidChange:))]
        fn text_changed(&self, _: &UITextView) {
            // Text an input method is still composing stays in the editor.
            if self.views().composer.markedTextRange().is_none() {
                self.capture_draft();
            }
            self.composer_changed();
        }
    }

    unsafe impl UITableViewDataSource for ChatController {
        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn rows(&self, _: &UITableView, _: NSInteger) -> NSInteger {
            with_chat(|chat| chat.messages().len()) as NSInteger
        }

        #[unsafe(method_id(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, table: &UITableView, path: &NSIndexPath) -> Retained<UITableViewCell> {
            let cell =
                table.dequeueReusableCellWithIdentifier_forIndexPath(ns_string!("message"), path);
            let message = with_chat(|chat| {
                let message = chat.messages().get(path.row() as usize)?;
                Some((message.author, message.body.clone()))
            });
            let (author, body) = message.unwrap_or_default();
            let content = UIListContentConfiguration::subtitleCellConfiguration(self.mtm());
            content.setText(Some(&string(author)));
            let body = string(&body);
            content.setSecondaryText(Some(&body));
            // SAFETY: both styles are constants on every supported iOS.
            let (name, plain) = unsafe { (UIFontTextStyleHeadline, UIFontTextStyleBody) };
            text(&content.textProperties(), name, 0, |p| p.accent_text);
            text(&content.secondaryTextProperties(), plain, 0, |p| p.text);
            // Otherwise the cell's own, taller margins apply.
            content.setAxesPreservingSuperviewLayoutMargins(UIAxis::Horizontal);
            content.setDirectionalLayoutMargins(NSDirectionalEdgeInsets {
                top: ROW,
                leading: EDGE,
                bottom: ROW,
                trailing: EDGE,
            });
            cell.setContentConfiguration(Some(ProtocolObject::from_ref(&*content)));
            // Cells are reused, so set or clear every part of the highlight.
            let matched = self.matched() == Some(path.row() as usize);
            cell.setBackgroundConfiguration(Some(&background(matched, self.mtm())));
            let value = matched.then_some(ns_string!("Search result"));
            cell.setAccessibilityValue(value, self.mtm());
            let hint = ns_string!("Replies to this message.");
            cell.setAccessibilityHint(Some(hint), self.mtm());
            // Replaces the actions for the message this cell showed before.
            let edit = self.edit_action(path.row() as usize);
            let actions = copy::actions(body, edit, self.mtm());
            cell.setAccessibilityCustomActions(Some(&actions), self.mtm());
            cell.setSelectionStyle(UITableViewCellSelectionStyle::None);
            cell
        }
    }
);

impl ChatController {
    /// Opens at the current match, highlighted, or at the newest message.
    /// `query` is the search that found `matches`.
    pub fn new(
        index: usize,
        query: String,
        matches: Option<Matches>,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let message = matches.as_ref().map(Matches::current);
        let this = Self::alloc(mtm).set_ivars(ChatIvars {
            index,
            // A title or draft match opens the chat without a search.
            query: RefCell::new(matches.is_some().then_some(query)),
            views: OnceCell::new(),
            table_height: Cell::new(0.),
            matches: RefCell::new(matches),
            held: Cell::new(message),
            appeared: Cell::new(false),
        });
        // SAFETY: UIViewController's plain initializer.
        unsafe { msg_send![super(this), init] }
    }

    fn views(&self) -> &Views {
        self.ivars().views.get().expect("viewDidLoad ran")
    }

    fn build(&self) {
        let mtm = self.mtm();
        let title = self.conversation_title();
        self.setTitle(Some(&string(title)));
        header::show(&self.navigationItem(), title, mtm);

        let table =
            UITableView::initWithFrame_style(mtm.alloc(), NSRect::ZERO, UITableViewStyle::Plain);
        table.setBackgroundColor(Some(&color(|p| p.chat)));
        table.setSeparatorStyle(UITableViewCellSeparatorStyle::None);
        table.setKeyboardDismissMode(UIScrollViewKeyboardDismissMode::Interactive);
        // SAFETY: a UITableViewCell class, as required. UIKit holds the data
        // source and delegate weakly, and this controller owns the table.
        unsafe {
            table.registerClass_forCellReuseIdentifier(
                Some(UITableViewCell::class()),
                ns_string!("message"),
            );
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        table.setDataSource(Some(ProtocolObject::from_ref(self)));

        // SAFETY: both styles are constants on every supported iOS.
        let (body, footnote) = unsafe { (UIFontTextStyleBody, UIFontTextStyleFootnote) };
        let composer = UITextView::new(mtm);
        composer.setFont(Some(&UIFont::preferredFontForTextStyle(body)));
        composer.setAdjustsFontForContentSizeCategory(true);
        composer.setTextColor(Some(&color(|p| p.text)));
        composer.setBackgroundColor(Some(&color(|p| p.surface_2)));
        // SAFETY: every UIView has a CALayer, and `cornerRadius` is a CGFloat.
        // Sent directly to avoid depending on QuartzCore for one property.
        unsafe {
            let layer: Retained<NSObject> = msg_send![&composer, layer];
            let _: () = msg_send![&layer, setCornerRadius: GAP];
        }
        // SAFETY: the delegate is held weakly, and this controller owns it.
        unsafe { composer.setDelegate(Some(ProtocolObject::from_ref(self))) };

        // The composer already reads this out, with the title, as its label.
        let placeholder = label(ns_string!("Message"), body, 1, |p| p.text_muted, mtm);
        placeholder.setIsAccessibilityElement(false, mtm);

        let style = UIButtonConfiguration::filledButtonConfiguration(mtm);
        style.setTitle(Some(ns_string!("Send")));
        style.setBaseBackgroundColor(Some(&color(|p| p.accent)));
        style.setBaseForegroundColor(Some(&color(|p| p.on_accent)));
        let send = UIButton::buttonWithConfiguration_primaryAction(&style, None);
        // SAFETY: `auloraSend` exists above and takes no arguments.
        unsafe {
            send.addTarget_action_forControlEvents(
                Some(self),
                sel!(auloraSend),
                UIControlEvents::TouchUpInside,
            );
        }
        send.setContentHuggingPriority_forAxis(1000., UILayoutConstraintAxis::Horizontal);
        send.setContentCompressionResistancePriority_forAxis(
            1000.,
            UILayoutConstraintAxis::Horizontal,
        );

        let reply_text = label(ns_string!(""), footnote, 2, |p| p.text, mtm);
        let cancel = self.cancel_button();
        let reply = UIStackView::new(mtm);
        reply.setAlignment(UIStackViewAlignment::Center);
        reply.addArrangedSubview(&reply_text);
        reply.addArrangedSubview(&cancel);
        reply.setHidden(true);

        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.surface_1)));
        let children: [&UIView; 5] = [&table, &reply, &composer, &placeholder, &send];
        for view in children {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
            root.addSubview(view);
        }

        // The keyboard guide follows the keyboard, and rests on the bottom
        // safe area when it's hidden. The side guides clear the notch.
        let safe = root.safeAreaLayoutGuide();
        let keyboard = root.keyboardLayoutGuide();
        let composer_height = composer.heightAnchor().constraintEqualToConstant(TARGET);
        let above_reply = reply
            .topAnchor()
            .constraintEqualToAnchor(&table.bottomAnchor());
        let above_composer = composer
            .topAnchor()
            .constraintEqualToAnchor_constant(&table.bottomAnchor(), GAP);
        let constraints = [
            table.topAnchor().constraintEqualToAnchor(&root.topAnchor()),
            table
                .leadingAnchor()
                .constraintEqualToAnchor(&root.leadingAnchor()),
            table
                .trailingAnchor()
                .constraintEqualToAnchor(&root.trailingAnchor()),
            above_composer.clone(),
            reply
                .leadingAnchor()
                .constraintEqualToAnchor(&composer.leadingAnchor()),
            // The cancel button's own padding stands in for the margin.
            reply
                .trailingAnchor()
                .constraintEqualToAnchor(&safe.trailingAnchor()),
            reply
                .bottomAnchor()
                .constraintEqualToAnchor(&composer.topAnchor()),
            cancel.widthAnchor().constraintEqualToConstant(TARGET),
            cancel.heightAnchor().constraintEqualToConstant(TARGET),
            composer
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&safe.leadingAnchor(), EDGE),
            composer
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&keyboard.topAnchor(), -GAP),
            composer_height.clone(),
            send.leadingAnchor()
                .constraintEqualToAnchor_constant(&composer.trailingAnchor(), GAP),
            send.trailingAnchor()
                .constraintEqualToAnchor_constant(&safe.trailingAnchor(), -EDGE),
            send.bottomAnchor()
                .constraintEqualToAnchor(&composer.bottomAnchor()),
            send.heightAnchor()
                .constraintGreaterThanOrEqualToConstant(TARGET),
            // UITextView pads its text by 8 above and 5 beside.
            placeholder
                .topAnchor()
                .constraintEqualToAnchor_constant(&composer.topAnchor(), 8.),
            placeholder
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&composer.leadingAnchor(), 5.),
            placeholder
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&composer.trailingAnchor(), -5.),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints), mtm);

        let views = Views {
            table,
            composer,
            placeholder,
            send,
            composer_height,
            reply,
            reply_text,
            above_reply,
            above_composer,
            position: RefCell::new(self.add_match_controls()),
        };
        assert!(
            self.ivars().views.set(views).is_ok(),
            "viewDidLoad runs once"
        );
    }

    fn conversation_title(&self) -> &'static str {
        with_chat(|chat| {
            let conversation = chat.conversations().get(self.ivars().index);
            conversation.map_or("", |conversation| conversation.title)
        })
    }

    fn cancel_button(&self) -> Retained<UIButton> {
        let mtm = self.mtm();
        let style = UIButtonConfiguration::plainButtonConfiguration(mtm);
        style.setImage(UIImage::systemImageNamed(ns_string!("xmark")).as_deref());
        style.setBaseForegroundColor(Some(&color(|p| p.text_muted)));
        let cancel = UIButton::buttonWithConfiguration_primaryAction(&style, None);
        cancel.setAccessibilityLabel(Some(ns_string!("Cancel reply")), mtm);
        // SAFETY: `auloraCancelReply` exists above and takes no arguments.
        unsafe {
            cancel.addTarget_action_forControlEvents(
                Some(self),
                sel!(auloraCancelReply),
                UIControlEvents::TouchUpInside,
            );
        }
        cancel
    }

    /// Shows or hides the reply to match the shared state, which adds the quote
    /// itself on send. The draft never contains it.
    fn show_reply(&self) {
        let views = self.views();
        let reply = with_chat(|chat| {
            let message = chat.replying_to()?;
            Some((message.author, message.quote()))
        });
        let spoken = if let Some((author, quote)) = &reply {
            // The same excerpt that will be sent, without the quote mark.
            let quote = quote.strip_prefix("> ").unwrap_or(quote).trim_end();
            let shown = string(&format!("Replying to {quote}"));
            views.reply_text.setText(Some(&shown));
            format!("Reply to {author}")
        } else {
            format!("Message {}", self.conversation_title())
        };
        let mtm = self.mtm();
        views
            .composer
            .setAccessibilityLabel(Some(&string(&spoken)), mtm);

        views.reply.setHidden(reply.is_none());
        let (old, new) = if reply.is_some() {
            (&views.above_composer, &views.above_reply)
        } else {
            (&views.above_reply, &views.above_composer)
        };
        // In this order, because the two conflict.
        old.setActive(false);
        new.setActive(true);
    }

    /// Reads the composer's label, which says whether this is a reply.
    fn focus_voice_over_on_composer(&self) {
        // SAFETY: a constant, posted with the element to focus.
        unsafe {
            UIAccessibilityPostNotification(
                UIAccessibilityLayoutChangedNotification,
                Some(&self.views().composer),
            );
        }
    }

    /// Does nothing if the message is scrolled out of view.
    pub fn focus_voice_over_on_message(&self, row: usize) {
        let path = NSIndexPath::indexPathForRow_inSection(row as NSInteger, 0);
        if let Some(cell) = self.views().table.cellForRowAtIndexPath(&path) {
            // SAFETY: a constant, posted with the element to focus.
            unsafe {
                UIAccessibilityPostNotification(
                    UIAccessibilityScreenChangedNotification,
                    Some(&cell),
                );
            }
        }
    }

    /// Whether message `row` is one of your own sends, in this controller's
    /// conversation. Sample messages never are.
    fn can_edit(&self, row: usize) -> bool {
        with_chat(|chat| chat.selected() == Some(self.ivars().index) && chat.can_edit(row))
    }

    /// Edit for message `row`, if it can be edited. Rows are only ever added at
    /// the end, so the number keeps meaning the same message. The cell that
    /// holds this belongs to the controller, so the reference back is weak.
    fn edit_action(&self, row: usize) -> Option<copy::Run> {
        self.can_edit(row).then(|| -> copy::Run {
            let this = Weak::new(self);
            Rc::new(move || {
                if let Some(this) = this.load() {
                    this.edit_message(row);
                }
            })
        })
    }

    fn edit_message(&self, row: usize) {
        // The chat can have changed since the menu opened.
        if !self.can_edit(row) {
            return;
        }
        // The keyboard is about to move to the editor.
        self.commit_draft();
        let body = with_chat(|chat| chat.messages().get(row).map(|m| m.body.clone()));
        if let Some(body) = body {
            edit::show(self, row, body);
        }
    }

    /// Saves an edit, but only into this controller's conversation, and only if
    /// the message still reads `expected`. The draft and reply stay as they are.
    pub fn replace_sent(&self, row: usize, expected: &str, replacement: String) -> bool {
        let index = self.ivars().index;
        let replaced = with_chat(|chat| {
            chat.selected() == Some(index) && chat.replace_sent(row, expected, replacement)
        });
        if !replaced {
            return false;
        }
        let old = self.matched();
        self.refresh_matches();
        // The message itself, and the highlight if it moved. Each row once.
        let mut rows = vec![row];
        rows.extend(old);
        rows.extend(self.matched());
        rows.sort_unstable();
        rows.dedup();
        let paths: Vec<_> = rows
            .into_iter()
            .map(|row| NSIndexPath::indexPathForRow_inSection(row as NSInteger, 0))
            .collect();
        let table = &self.views().table;
        table.reconfigureRowsAtIndexPaths(&NSArray::from_retained_slice(&paths));
        true
    }

    /// Searches this chat again after an edit, which can add or remove a match.
    /// Stays on the current match if it still is one. Otherwise moves to the
    /// nearest older match, or the oldest left. With no current match, starts at
    /// the newest.
    fn refresh_matches(&self) {
        let ivars = self.ivars();
        let query = ivars.query.borrow().clone();
        let Some(query) = query else { return };
        let old = self.matched();
        // `replace_sent` checked that this conversation is the open one.
        let mut matches = with_chat(|chat| chat.selected_matches(&query));
        if let (Some(matches), Some(old)) = (&mut matches, old) {
            while matches.current() > old && matches.position() > 1 {
                matches.step(false);
            }
        }
        ivars.matches.replace(matches);
        if self.matched() != old {
            // The reader is looking at the message they edited.
            ivars.held.set(None);
        }
        self.navigationItem().setRightBarButtonItems(None);
        let position = self.add_match_controls();
        self.views().position.replace(position);
    }

    /// Puts "2/5" and the older and newer buttons in the navigation bar,
    /// where they take no space from the messages. A lone match needs none.
    fn add_match_controls(&self) -> Option<Retained<UILabel>> {
        let current = self.position()?;
        let mtm = self.mtm();
        // SAFETY: a constant on every supported iOS.
        let footnote = unsafe { UIFontTextStyleFootnote };
        let position = label(ns_string!(""), footnote, 1, |p| p.rail_text, mtm);
        // The bar has a fixed height. Past this size, a long press shows the
        // text enlarged, as it does for the system's own bar buttons.
        // SAFETY: a constant on every supported iOS.
        let largest = unsafe { UIContentSizeCategoryExtraExtraExtraLarge };
        position.setMaximumContentSizeCategory(Some(largest));
        header::enlarge_on_press(&position, mtm);
        // Lets the bar resize it as the numbers change.
        position.setTranslatesAutoresizingMaskIntoConstraints(false);
        show_position(&position, current, mtm);

        let button = |symbol: &NSString, name: &NSString, action: Sel| {
            let image = UIImage::systemImageNamed(symbol);
            // SAFETY: both actions exist above and take no arguments. The
            // target is held weakly.
            let button = unsafe {
                UIBarButtonItem::initWithImage_style_target_action(
                    mtm.alloc(),
                    image.as_deref(),
                    UIBarButtonItemStyle::Plain,
                    Some(self),
                    Some(action),
                )
            };
            button.setAccessibilityLabel(Some(name), mtm);
            button
        };
        // Listed from the trailing edge, so the buttons stay put when the
        // text changes width.
        let items = [
            button(
                ns_string!("chevron.down"),
                ns_string!("Newer match"),
                sel!(auloraNewerMatch),
            ),
            button(
                ns_string!("chevron.up"),
                ns_string!("Older match"),
                sel!(auloraOlderMatch),
            ),
            UIBarButtonItem::initWithCustomView(mtm.alloc(), &position),
        ];
        self.navigationItem()
            .setRightBarButtonItems(Some(&NSArray::from_retained_slice(&items)));
        Some(position)
    }

    /// The highlighted message.
    fn matched(&self) -> Option<usize> {
        self.ivars().matches.borrow().as_ref().map(Matches::current)
    }

    /// Which match is current and how many there are, if there's more than one.
    fn position(&self) -> Option<(usize, usize)> {
        let matches = self.ivars().matches.borrow();
        let matches = matches.as_ref().filter(|matches| matches.len() > 1)?;
        Some((matches.position(), matches.len()))
    }

    /// Moves to the next older or newer match, wrapping at the ends. The
    /// composer keeps its focus, text and any composition.
    fn step(&self, newer: bool) {
        let step = |matches: &mut Matches| (matches.current(), matches.step(newer));
        let moved = self.ivars().matches.borrow_mut().as_mut().map(step);
        let Some((old, new)) = moved else {
            return;
        };
        self.ivars().held.set(Some(new));
        let views = self.views();
        // Moves the highlight, including on rows prepared but not yet shown.
        let path = |row: usize| NSIndexPath::indexPathForRow_inSection(row as NSInteger, 0);
        let rows = [path(old), path(new)];
        let table = &views.table;
        table.reconfigureRowsAtIndexPaths(&NSArray::from_retained_slice(&rows));
        self.show_match(new);

        let position = views.position.borrow().clone();
        let (Some(position), Some(current)) = (position, self.position()) else {
            return;
        };
        show_position(&position, current, self.mtm());
        let text = format!("{} of {}", current.0, current.1);
        // VoiceOver stays on the button, ready for another step, so read the
        // match out from here.
        let spoken = with_chat(|chat| {
            let message = chat.messages().get(new)?;
            Some(format!("{text}. {}. {}", message.author, message.body))
        });
        // SAFETY: a constant, posted with the string argument it expects.
        unsafe {
            UIAccessibilityPostNotification(
                UIAccessibilityAnnouncementNotification,
                Some(&string(&spoken.unwrap_or(text))),
            );
        }
    }

    /// Finishes any composition in progress, then saves the text.
    fn commit_draft(&self) {
        self.views().composer.unmarkText();
        self.capture_draft();
    }

    /// Copies text an input method is still composing into the draft, without
    /// ending the composition. Every other edit is already there.
    pub fn capture_composition(&self) {
        let views = self.ivars().views.get();
        if views.is_some_and(|views| views.composer.markedTextRange().is_some()) {
            self.capture_draft();
        }
    }

    /// Saves the editor's text, but only into this controller's conversation.
    fn capture_draft(&self) {
        let draft = self.views().composer.text().to_string();
        with_chat(|chat| {
            if chat.selected() == Some(self.ivars().index) {
                chat.edit(draft);
            }
        });
    }

    fn composer_changed(&self) {
        let views = self.views();
        let draft = views.composer.text().to_string();
        views.placeholder.setHidden(!draft.is_empty());
        views.send.setEnabled(!draft.trim().is_empty());
        self.fit_composer();
    }

    fn fit_composer(&self) {
        let Views {
            composer,
            composer_height,
            ..
        } = self.views();
        let width = composer.bounds().size.width;
        if width == 0. {
            return;
        }
        let wanted = composer
            .sizeThatFits(NSSize::new(width, CGFloat::MAX))
            .height;
        // SAFETY: a plain getter.
        let line = composer
            .font()
            .map_or(0., |font| unsafe { font.lineHeight() });
        let inset = composer.textContainerInset();
        let most = (line * COMPOSER_LINES + inset.top + inset.bottom).max(TARGET);
        let height = wanted.clamp(TARGET, most).ceil();
        if composer_height.constant() != height {
            composer_height.setConstant(height);
        }
    }

    /// Centers message `row`, or shows its start if it's taller than the space.
    fn show_match(&self, row: usize) {
        let table = &self.views().table;
        let row = row as NSInteger;
        // UIKit throws on a row that isn't there.
        if row >= table.numberOfRowsInSection(0) {
            return;
        }
        let path = NSIndexPath::indexPathForRow_inSection(row, 0);
        let scroll = |position| {
            table.scrollToRowAtIndexPath_atScrollPosition_animated(&path, position, false);
        };
        // The first scroll can land off target, because rows not shown yet only
        // have estimated heights. Laying out measures the ones around the match.
        scroll(UITableViewScrollPosition::Middle);
        table.layoutIfNeeded();
        let inset = table.adjustedContentInset();
        let space = table.bounds().size.height - inset.top - inset.bottom;
        let tall = table.rectForRowAtIndexPath(&path).size.height > space;
        scroll(if tall {
            UITableViewScrollPosition::Top
        } else {
            UITableViewScrollPosition::Middle
        });
    }

    fn show_newest(&self, animated: bool) {
        let table = &self.views().table;
        let rows = table.numberOfRowsInSection(0);
        if rows > 0 {
            table.scrollToRowAtIndexPath_atScrollPosition_animated(
                &NSIndexPath::indexPathForRow_inSection(rows - 1, 0),
                UITableViewScrollPosition::Bottom,
                animated,
            );
        }
    }
}

/// A message's background. The outline marks a match without relying on the
/// fill color alone.
fn background(matched: bool, mtm: MainThreadMarker) -> Retained<UIBackgroundConfiguration> {
    let background = UIBackgroundConfiguration::clearConfiguration(mtm);
    if matched {
        background.setBackgroundColor(Some(&color(|p| p.accent_soft)));
        background.setStrokeColor(Some(&color(|p| p.accent)));
        background.setStrokeWidth(tokens::STATUS_BORDER.into());
        background.setCornerRadius(GAP);
        background.setBackgroundInsets(NSDirectionalEdgeInsets {
            top: 0.,
            leading: GAP,
            bottom: 0.,
            trailing: GAP,
        });
    } else {
        background.setBackgroundColor(Some(&color(|p| p.chat)));
    }
    background
}

fn show_position(label: &UILabel, (at, count): (usize, usize), mtm: MainThreadMarker) {
    let shown = string(&format!("{at}/{count}"));
    label.setText(Some(&shown));
    label.setLargeContentTitle(Some(&shown));
    let spoken = format!("Match {at} of {count}");
    label.setAccessibilityLabel(Some(&string(&spoken)), mtm);
}
