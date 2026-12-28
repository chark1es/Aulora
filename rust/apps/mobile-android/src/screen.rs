//! Builds the two screens from platform views in Ember Loam colors.

use std::{cell::Cell, rc::Rc};

use aulora_chat::Message;
use aulora_tokens as tokens;
use jni::{
    Env,
    errors::Result,
    jni_sig, jni_str,
    objects::{JCharSequence, JIntArray, JObjectArray, JString},
    refs::{Global, Reference as _},
    sys::{jfloat, jint},
};
use tokens::{Color, Palette, Scheme, Size};

use crate::{android::*, callbacks::Session, edit::Edit, search::Summary};

pub const BACK_BUTTON: jint = 1;
pub const SEND_BUTTON: jint = 2;
pub const CLEAR_BUTTON: jint = 3;
pub const OLDER_BUTTON: jint = 4;
pub const NEWER_BUTTON: jint = 5;
pub const CANCEL_BUTTON: jint = 6;
/// A tap on a message, which starts a reply.
pub const MESSAGE_ROW: jint = 7;
/// In the row of each message added on this device.
pub const EDIT_BUTTON: jint = 8;
pub const SAVE_BUTTON: jint = 9;
pub const CANCEL_EDIT_BUTTON: jint = 10;

/// The server rejects longer messages (`MAX_BODY` in aulora-protocol). Android
/// counts UTF-16 units, so this is never the looser of the two. It covers what
/// someone types, not the short quote that a reply adds. Editing a message that
/// is already longer can't make it any longer.
const MAX_BODY: jint = 4000;

const OFFLINE: &str = "Offline";
/// What TalkBack reads for it.
const OFFLINE_SPOKEN: &str = "Offline preview. Messages stay on this device.";
const CANCELLED: &str = "Reply cancelled";
/// Spoken by TalkBack after Send. On screen, the new message or the focused
/// field already shows what happened.
const ADDED: &str = "Message added";
pub const BLANK: &str = "Write a message first";
const EDITING: &str = "Editing your message";
const SAVED: &str = "Message changed";
const EDIT_CANCELLED: &str = "Edit cancelled";
/// Spoken when an edit has to end before something else can start.
pub const EDIT_FIRST: &str = "Save or cancel your edit first";
pub const NOT_SAVED: &str = "Couldn’t change the message";
/// Spoken by TalkBack after a long press. On screen, Android shows what was copied.
const COPIED: &str = "Message copied";
const NOT_COPIED: &str = "Couldn’t copy the message";
const NO_MATCHES: &str = "No matches";

// Values of public constants in the Android SDK.
const CLIPBOARD_SERVICE: &str = "clipboard";
const INPUT_METHOD_SERVICE: &str = "input_method";
const MATCH_PARENT: jint = -1;
const WRAP_CONTENT: jint = -2;
const VERTICAL: jint = 1;
const VISIBLE: jint = 0;
const GONE: jint = 8;
const GRAVITY_CENTER_VERTICAL: jint = 0x10;
const GRAVITY_BOTTOM: jint = 0x50;
const IMPORTANT_FOR_ACCESSIBILITY_NO: jint = 2;
const TRANSCRIPT_MODE_DISABLED: jint = 0;
const TRANSCRIPT_MODE_NORMAL: jint = 1;
/// Go to the newest message whenever the list or its size changes.
const TRANSCRIPT_MODE_ALWAYS_SCROLL: jint = 2;
/// Text, several lines, capital letters at the start of a sentence.
const MESSAGE_INPUT: jint = 0x1 | 0x2_0000 | 0x4000;
/// One line of text that filters a list.
const FILTER_INPUT: jint = 0x1 | 0xb0;
/// Keep the list visible in landscape: no full-screen editor.
const IME_OPTIONS: jint = 0x1000_0000 | 0x0200_0000;
/// Results are live, so the keyboard's action key only closes the keyboard.
const IME_ACTION_DONE: jint = 6;
const PRIORITY_DEFAULT: jint = 0;
const UI_MODE_NIGHT_MASK: jint = 0x30;
const UI_MODE_NIGHT_YES: jint = 0x20;
/// Drawable states. Negated, a state must be absent.
const STATE_FOCUSED: jint = 0x0101_009c;
const STATE_PRESSED: jint = 0x0101_00a7;

const TRANSPARENT: jint = 0;

/// Android's minimum touch target.
const TARGET: f32 = tokens::space(12);

fn argb(color: Color) -> jint {
    (0xff00_0000 | color.0) as jint
}

/// Android recreates the activity when this changes, so it is read once.
fn scheme(ui_mode: jint) -> Scheme {
    if ui_mode & UI_MODE_NIGHT_MASK == UI_MODE_NIGHT_YES {
        Scheme::Dark
    } else {
        Scheme::Light
    }
}

pub struct Style {
    palette: &'static Palette,
    density: f32,
    body: Global<Typeface<'static>>,
    strong: Global<Typeface<'static>>,
    display: Global<Typeface<'static>>,
}

/// The parts of a screen that Rust uses after building it.
pub struct Views {
    adapter: Global<RowAdapter<'static>>,
    list: Global<ListView<'static>>,
    back: Global<BackListener<'static>>,
    pub composer: Option<Composer>,
    search: Option<SearchBar>,
    anchor: Option<Anchor>,
}

/// Keeps a match, or the message being replied to, in view until the reader
/// scrolls or sends. Both listeners stay as long as the conversation: without
/// one, the list loses track of its scroll state and wouldn't report the next
/// scroll.
struct Anchor {
    listener: Global<LayoutListener<'static>>,
    /// The list's height at the last layout.
    height: Cell<jint>,
    /// The message to keep in view, unless the reader has scrolled away.
    held: Cell<Option<usize>>,
    steps: Option<Steps>,
}

impl Anchor {
    fn hide_steps(&self, env: &mut Env) -> Result<()> {
        let Some(steps) = &self.steps else {
            return Ok(());
        };
        let bar: &View = steps.bar.as_ref();
        bar.set_visibility(env, GONE)
    }
}

/// Moves between matches, when there is more than one.
struct Steps {
    bar: Global<LinearLayout<'static>>,
    place: Global<TextView<'static>>,
}

struct SearchBar {
    field: Global<EditText<'static>>,
    /// The Clear button and the gap before it.
    clear: Global<LinearLayout<'static>>,
}

/// The content of one list row.
#[derive(Default)]
pub struct Row {
    /// A conversation in the directory, rather than a message.
    pub conversation: bool,
    /// The message that the search matched.
    pub found: bool,
    /// A message with an Edit button.
    pub editable: bool,
    pub first: &'static str,
    pub second: String,
}

/// The message field and, in its place during an edit, the editor. Each has its
/// own text, so the draft and its reply wait out an edit untouched.
pub struct Composer {
    compose: Global<LinearLayout<'static>>,
    field: Global<EditText<'static>>,
    /// The reply preview and its Cancel button, shown only during a reply.
    reply: Global<LinearLayout<'static>>,
    preview: Global<TextView<'static>>,
    editor: Global<LinearLayout<'static>>,
    edited: Global<EditText<'static>>,
}

impl Composer {
    pub fn text(&self, env: &mut Env) -> Result<String> {
        let field: &TextView = self.field.as_ref();
        let text = field.get_text(env)?;
        to_string(env, &text)
    }

    /// Means nothing unless there is an edit.
    pub fn edited_text(&self, env: &mut Env) -> Result<String> {
        let field: &TextView = self.edited.as_ref();
        let text = field.get_text(env)?;
        to_string(env, &text)
    }

    fn open_editor(&self, env: &mut Env, edit: &Edit) -> Result<()> {
        let field: &TextView = self.edited.as_ref();
        // First, because Android also cuts text that is set from here.
        limit(env, field, edit_limit(&edit.original))?;
        set_text(env, field, &edit.text)?;
        self.edited.set_selection(env, units(&edit.text))?;
        swap(env, &self.compose, &self.editor, &self.edited)
    }

    fn close_editor(&self, env: &mut Env) -> Result<()> {
        swap(env, &self.editor, &self.compose, &self.field)
    }

    fn hide_reply(&self, env: &mut Env) -> Result<()> {
        let reply: &View = self.reply.as_ref();
        reply.set_visibility(env, GONE)
    }
}

/// What a reply would quote, on one line. `quote` is exactly what Send adds.
fn reply_preview(message: &Message) -> String {
    let quote = message.quote();
    let quote = quote.strip_prefix("> ").unwrap_or(&quote);
    format!("Replying to {}", quote.trim_end())
}

impl Views {
    fn detach(&self, env: &mut Env) -> Result<()> {
        let Some(anchor) = &self.anchor else {
            return Ok(());
        };
        let view: &View = self.list.as_ref();
        view.get_view_tree_observer(env)?
            .remove_on_global_layout_listener(env, &anchor.listener)?;
        self.list
            .set_on_scroll_listener(env, OnScrollListener::null())
    }

    /// Shows what the reply is to and moves to the message field. Focusing a
    /// field that already has focus leaves its text and keyboard alone.
    pub fn replying(&self, env: &mut Env, session: &Session, message: usize) -> Result<()> {
        let (Some(composer), Some(anchor)) = (&self.composer, &self.anchor) else {
            return Ok(());
        };
        let preview = session.chat.borrow().replying_to().map(reply_preview);
        let Some(preview) = preview else {
            return Ok(());
        };
        // The preview and the keyboard are about to resize the list.
        anchor.held.set(Some(message));
        self.list
            .set_transcript_mode(env, TRANSCRIPT_MODE_DISABLED)?;
        set_text(env, &composer.preview, &preview)?;
        let reply: &View = composer.reply.as_ref();
        reply.set_visibility(env, VISIBLE)?;
        let field: &View = composer.field.as_ref();
        field.request_focus(env)?;
        show_keyboard(env, session, field)?;
        let spoken = env.new_string(preview)?;
        field.announce_for_accessibility(env, &spoken)
    }

    /// Puts the editor in place of the message field.
    pub fn editing(&self, env: &mut Env, session: &Session, edit: &Edit) -> Result<()> {
        let (Some(composer), Some(anchor)) = (&self.composer, &self.anchor) else {
            return Ok(());
        };
        // The editor and the keyboard are about to resize the list.
        anchor.held.set(Some(edit.message));
        self.list
            .set_transcript_mode(env, TRANSCRIPT_MODE_DISABLED)?;
        composer.open_editor(env, edit)?;
        self.keep_editing(env, session, EDITING)
    }

    /// Goes to the editor, whose text stays as it is, and reads out `spoken`.
    pub fn keep_editing(&self, env: &mut Env, session: &Session, spoken: &str) -> Result<()> {
        let Some(composer) = &self.composer else {
            return Ok(());
        };
        let field: &View = composer.edited.as_ref();
        field.request_focus(env)?;
        show_keyboard(env, session, field)?;
        let spoken = env.new_string(spoken)?;
        field.announce_for_accessibility(env, &spoken)
    }

    /// Brings back the message field, with the changed message if there is one.
    pub fn edit_ended(&self, env: &mut Env, saved: bool) -> Result<()> {
        let Some(composer) = &self.composer else {
            return Ok(());
        };
        composer.close_editor(env)?;
        if saved {
            if let Some(anchor) = &self.anchor {
                anchor.hide_steps(env)?;
            }
            let adapter: &BaseAdapter = self.adapter.as_ref();
            adapter.notify_data_set_changed(env)?;
        }
        let spoken = env.new_string(if saved { SAVED } else { EDIT_CANCELLED })?;
        let field: &View = composer.field.as_ref();
        field.announce_for_accessibility(env, &spoken)
    }

    pub fn reply_cancelled(&self, env: &mut Env) -> Result<()> {
        let Some(composer) = &self.composer else {
            return Ok(());
        };
        // First, because the focused Cancel button is about to disappear.
        let field: &View = composer.field.as_ref();
        field.request_focus(env)?;
        composer.hide_reply(env)?;
        let spoken = env.new_string(CANCELLED)?;
        field.announce_for_accessibility(env, &spoken)
    }

    /// The place in the list of a row, or of a view inside one. Negative if the
    /// list no longer shows it.
    pub fn position(&self, env: &mut Env, view: &View) -> Result<jint> {
        self.list.get_position_for_view(env, view)
    }

    /// Shows the result of pressing Send.
    pub fn sent(&self, env: &mut Env, sent: bool) -> Result<()> {
        let Some(composer) = &self.composer else {
            return Ok(());
        };
        let field: &View = composer.field.as_ref();
        if sent {
            set_text(env, composer.field.as_ref(), "")?;
            composer.hide_reply(env)?;
            if let Some(anchor) = &self.anchor {
                anchor.held.set(None);
                self.list
                    .set_transcript_mode(env, TRANSCRIPT_MODE_ALWAYS_SCROLL)?;
                anchor.hide_steps(env)?;
            }
            let adapter: &BaseAdapter = self.adapter.as_ref();
            adapter.notify_data_set_changed(env)?;
        } else {
            field.request_focus(env)?;
        }
        let spoken = env.new_string(if sent { ADDED } else { BLANK })?;
        field.announce_for_accessibility(env, &spoken)
    }

    /// Keep the highlight and the reply, but let the reader choose where to read.
    pub fn release(&self, env: &mut Env) -> Result<()> {
        if let Some(anchor) = &self.anchor
            && anchor.held.take().is_some()
        {
            self.list.set_transcript_mode(env, TRANSCRIPT_MODE_NORMAL)?;
        }
        Ok(())
    }

    /// Moves the highlight and the list to the match that was just chosen.
    pub fn stepped(&self, env: &mut Env, session: &Session) -> Result<()> {
        let Some(anchor) = &self.anchor else {
            return Ok(());
        };
        let (message, place, spoken) = {
            let chat = session.chat.borrow();
            let search = session.search.borrow();
            let (Some(index), Some(place)) = (search.found(), search.place()) else {
                return Ok(());
            };
            let message = &chat.messages()[index];
            let (at, count) = place;
            let spoken = format!("{at} of {count}. {}: {}", message.author, message.body);
            (index, place, spoken)
        };
        // Ends a fling, which would carry on past the match.
        self.list.smooth_scroll_by(env, 0, 0)?;
        anchor.held.set(Some(message));
        // Before the rows change, or a list at its end would stay there.
        self.list
            .set_transcript_mode(env, TRANSCRIPT_MODE_DISABLED)?;
        let adapter: &BaseAdapter = self.adapter.as_ref();
        adapter.notify_data_set_changed(env)?;
        session.style.scroll_to(env, &self.list, message)?;
        if let Some(steps) = &anchor.steps {
            set_place(env, &steps.place, place)?;
            // TalkBack stays on the button, so read out where it led.
            let spoken = env.new_string(spoken)?;
            let view: &View = steps.place.as_ref();
            view.announce_for_accessibility(env, &spoken)?;
        }
        Ok(())
    }

    /// Returns to the held message when the keyboard, the reply preview or a
    /// growing message field resizes the list. Other layouts leave the scroll
    /// position alone.
    pub fn laid_out(&self, env: &mut Env, style: &Style) -> Result<()> {
        let Some(anchor) = &self.anchor else {
            return Ok(());
        };
        let list: &View = self.list.as_ref();
        let height = list.get_height(env)?;
        if anchor.height.replace(height) != height
            && let Some(message) = anchor.held.get()
        {
            style.scroll_to(env, &self.list, message)?;
        }
        Ok(())
    }

    /// Shows the rows for a new query.
    pub fn filtered(
        &self,
        env: &mut Env,
        session: &Session,
        before: Summary,
        after: Summary,
    ) -> Result<()> {
        let Some(search) = &self.search else {
            return Ok(());
        };
        let adapter: &BaseAdapter = self.adapter.as_ref();
        adapter.notify_data_set_changed(env)?;
        if before.active != after.active {
            let clear: &View = search.clear.as_ref();
            clear.set_visibility(env, if after.active { VISIBLE } else { GONE })?;
            let dispatcher = session.activity.get_on_back_invoked_dispatcher(env)?;
            if after.active {
                dispatcher.register_on_back_invoked_callback(env, PRIORITY_DEFAULT, &self.back)?;
            } else {
                dispatcher.unregister_on_back_invoked_callback(env, &self.back)?;
            }
        }
        if before.matches != after.matches {
            let spoken = match after.matches {
                0 => NO_MATCHES.to_owned(),
                1 => "1 conversation".to_owned(),
                count => format!("{count} conversations"),
            };
            let spoken = env.new_string(spoken)?;
            let field: &View = search.field.as_ref();
            field.announce_for_accessibility(env, &spoken)?;
        }
        Ok(())
    }

    pub fn clear_search(&self, env: &mut Env) -> Result<()> {
        let Some(search) = &self.search else {
            return Ok(());
        };
        // First, because the focused Clear button is about to disappear.
        let field: &View = search.field.as_ref();
        field.request_focus(env)?;
        set_text(env, search.field.as_ref(), "")
    }
}

/// Replaces the content with the directory or the open conversation.
pub fn show(env: &mut Env, session: &Session) -> Result<()> {
    // From here on, callbacks from the old views are stale.
    let screen = session.screen.get() + 1;
    session.screen.set(screen);
    let old = session.views.take();
    let dispatcher = session.activity.get_on_back_invoked_dispatcher(env)?;
    if let Some(old) = &old {
        // Does nothing if the directory had no query.
        dispatcher.unregister_on_back_invoked_callback(env, &old.back)?;
        old.detach(env)?;
    }

    let (title, draft, reply, query, found, place) = {
        let chat = session.chat.borrow();
        let mut search = session.search.borrow_mut();
        search.refresh(&chat);
        let title = chat
            .selected()
            .map(|index| chat.conversations()[index].title);
        let (draft, query) = (chat.draft().to_owned(), search.query().to_owned());
        // A reply waits with its draft.
        let reply = chat.replying_to().map(reply_preview);
        (title, draft, reply, query, search.found(), search.place())
    };
    let edit = session.edit.borrow().clone();
    // Where to start reading. After a rotation there is no match, but there can
    // still be an edit.
    let held = edit.as_ref().map(|edit| edit.message).or(found);
    let style = &session.style;
    let context: &Context = session.activity.as_ref();
    let adapter = RowAdapter::new(env, session.id, screen)?;
    let click = ButtonListener::new(env, session.id, screen)?;

    let root = LinearLayout::new(env, context)?;
    root.set_orientation(env, VERTICAL)?;
    let view: &View = root.as_ref();
    // Pads for the system bars, display cutout and keyboard.
    view.set_fits_system_windows(env, true)?;
    let background = if title.is_some() {
        style.palette.chat
    } else {
        style.palette.bg
    };
    view.set_background_color(env, argb(background))?;
    let pane = env.new_string(title.unwrap_or("Conversations"))?;
    view.set_accessibility_pane_title(env, &pane)?;

    let header = style.header(env, context, title, &click)?;
    add(env, &root, &header, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    let steps = match place {
        Some(place) => Some(style.steps(env, context, &header, place, &click)?),
        None => None,
    };

    let back = BackListener::new(env, session.id, screen)?;
    if title.is_some() || !query.is_empty() {
        dispatcher.register_on_back_invoked_callback(env, PRIORITY_DEFAULT, &back)?;
    }
    let search = if title.is_none() {
        let search = style.search(env, context, &root, &query, &click)?;
        let changed = SearchListener::new(env, session.id, screen)?;
        let field: &TextView = search.field.as_ref();
        field.add_text_changed_listener(env, &changed)?;
        Some(search)
    } else {
        None
    };
    let list = ListView::new(env, context)?;
    add(env, &root, &list, MATCH_PARENT, 0, 1.)?;
    // A hardware keyboard moves between rows and presses Enter on one.
    let selector = style.row_feedback(env)?;
    list.set_selector(env, &selector)?;
    let open = RowClickListener::new(env, session.id, screen)?;
    list.set_on_item_click_listener(env, &open)?;
    let composer = if title.is_some() {
        list.set_divider(env, Drawable::null())?;
        list.set_divider_height(env, 0)?;
        // The highlight on a match would hide the focus ring.
        list.set_draw_selector_on_top(env, true)?;
        // Messages take clicks, but focus stays with the list.
        list.set_items_can_focus(env, false)?;
        list.set_stack_from_bottom(env, true)?;
        let mode = if held.is_some() {
            TRANSCRIPT_MODE_DISABLED
        } else {
            TRANSCRIPT_MODE_ALWAYS_SCROLL
        };
        list.set_transcript_mode(env, mode)?;
        let reply = reply.as_deref();
        let composer = style.composer(env, context, &root, &draft, reply, &click)?;
        if let Some(edit) = &edit {
            composer.open_editor(env, edit)?;
        }
        Some(composer)
    } else {
        let divider = ColorDrawable::new(env, argb(style.palette.border))?;
        list.set_divider(env, &divider)?;
        list.set_divider_height(env, style.px(1.))?;
        // The list swaps places with this whenever it has no rows.
        let empty = style.text(
            env,
            context,
            Size::Copy,
            style.palette.text_muted,
            &style.body,
        )?;
        set_text(env, &empty, NO_MATCHES)?;
        style.pad(env, empty.as_ref(), 4, 3)?;
        add(env, &root, &empty, MATCH_PARENT, 0, 1.)?;
        list.set_empty_view(env, &empty)?;
        None
    };
    let anchor = if title.is_some() {
        let scroll = ScrollListener::new(env, session.id, screen)?;
        list.set_on_scroll_listener(env, &scroll)?;
        let listener = LayoutListener::new(env, session.id, screen)?;
        let view: &View = list.as_ref();
        let observer = view.get_view_tree_observer(env)?;
        observer.add_on_global_layout_listener(env, &listener)?;
        Some(Anchor {
            listener: env.new_global_ref(&listener)?,
            height: Cell::new(0),
            held: Cell::new(held),
            steps,
        })
    } else {
        None
    };
    session.views.replace(Some(Rc::new(Views {
        adapter: env.new_global_ref(&adapter)?,
        list: env.new_global_ref(&list)?,
        back: env.new_global_ref(&back)?,
        composer,
        search,
        anchor,
    })));
    let rows: &BaseAdapter = adapter.as_ref();
    list.set_adapter(env, rows)?;
    if let Some(message) = held {
        // Before the list is attached, so that its first frame is at the message.
        // Attaching can also switch it to touch mode, where the last row that
        // `set_adapter` just selected would win over this one.
        style.scroll_to(env, &list, message)?;
    }
    session.activity.set_content_view(env, &root)
}

/// Puts `body` on the clipboard, unchanged. `message` is the view to speak from.
pub fn copy(env: &mut Env, activity: &Activity, message: &View, body: &str) -> Result<bool> {
    let copied = set_clipboard(env, activity.as_ref(), body).is_ok();
    if !copied {
        // Android can refuse. That isn't worth closing the app for.
        env.exception_clear();
    }
    let spoken = env.new_string(if copied { COPIED } else { NOT_COPIED })?;
    message.announce_for_accessibility(env, &spoken)?;
    Ok(copied)
}

fn set_clipboard(env: &mut Env, context: &Context, text: &str) -> Result<()> {
    let name = env.new_string(CLIPBOARD_SERVICE)?;
    let service = context.get_system_service(env, &name)?;
    let clipboard = env.cast_local::<ClipboardManager>(service)?;
    let label = env.new_string("Message")?;
    let text = env.new_string(text)?;
    let clip = ClipData::new_plain_text(env, &label, &text)?;
    clipboard.set_primary_clip(env, &clip)
}

pub fn empty_row<'local>(env: &mut Env<'local>, parent: &ViewGroup) -> Result<View<'local>> {
    let parent: &View = parent.as_ref();
    let context = parent.get_context(env)?;
    Ok(LinearLayout::new(env, &context)?.into())
}

impl Style {
    pub fn load(env: &mut Env, activity: &Activity) -> Result<Self> {
        let context: &Context = activity.as_ref();
        let resources = context.get_resources(env)?;
        let density = resources.get_display_metrics(env)?.density(env)?;
        let configuration = resources.get_configuration(env)?;
        let ui_mode = configuration.ui_mode(env)?;
        let assets = context.get_assets(env)?;
        let mut font = |path: &str| -> Result<Global<Typeface<'static>>> {
            let path = env.new_string(path)?;
            let font = Typeface::create_from_asset(env, &assets, &path)?;
            env.new_global_ref(&font)
        };
        Ok(Self {
            palette: scheme(ui_mode).palette(),
            density,
            body: font("fonts/dmsans-400.ttf")?,
            strong: font("fonts/dmsans-600.ttf")?,
            display: font("fonts/spacegrotesk-600.ttf")?,
        })
    }

    fn px(&self, dp: f32) -> jint {
        (dp * self.density).round() as jint
    }

    /// Puts a message near the top of the list, below a sliver of the one before
    /// it. Near the end of the conversation the list stays full instead.
    fn scroll_to(&self, env: &mut Env, list: &ListView, message: usize) -> Result<()> {
        let top = self.px(tokens::space(6));
        list.set_selection_from_top(env, message as jint, top)
    }

    /// Padding in Ember Loam's 4-unit steps.
    fn pad(&self, env: &mut Env, view: &View, across: u16, down: u16) -> Result<()> {
        let across = self.px(tokens::space(across));
        let down = self.px(tokens::space(down));
        view.set_padding(env, across, down, across, down)
    }

    fn text<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        size: Size,
        color: Color,
        font: &Typeface,
    ) -> Result<TextView<'local>> {
        let text = TextView::new(env, context)?;
        self.dress(env, &text, size, color, font)?;
        Ok(text)
    }

    /// Sizes are in `sp`, so they follow the system font size.
    fn dress(
        &self,
        env: &mut Env,
        text: &TextView,
        size: Size,
        color: Color,
        font: &Typeface,
    ) -> Result<()> {
        text.set_text_size(env, size as i32 as jfloat)?;
        text.set_text_color(env, argb(color))?;
        text.set_typeface(env, font)
    }

    /// The title with the offline cue under it. That fits in the height of the
    /// buttons beside it, so the cue takes no room from the conversation.
    fn header<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        title: Option<&str>,
        click: &ButtonListener,
    ) -> Result<LinearLayout<'local>> {
        let header = LinearLayout::new(env, context)?;
        header.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        self.pad(env, header.as_ref(), 2, 1)?;
        if title.is_some() {
            let back = self.button(env, context, BACK_BUTTON, "←", None, click)?;
            let view: &View = back.as_ref();
            let label = env.new_string("Back")?;
            view.set_content_description(env, &label)?;
            add(env, &header, &back, self.px(TARGET), WRAP_CONTENT, 0.)?;
        }
        let heading = self.text(env, context, Size::Sub, self.palette.text, &self.display)?;
        heading.set_max_lines(env, 2)?;
        let end = TruncateAt::end(env)?;
        heading.set_ellipsize(env, &end)?;
        set_text(env, &heading, title.unwrap_or("Conversations"))?;
        let view: &View = heading.as_ref();
        view.set_accessibility_heading(env, true)?;
        let offline = self.text(
            env,
            context,
            Size::Tiny,
            self.palette.text_muted,
            &self.body,
        )?;
        set_text(env, &offline, OFFLINE)?;
        let spoken = env.new_string(OFFLINE_SPOKEN)?;
        let view: &View = offline.as_ref();
        view.set_content_description(env, &spoken)?;
        let titles = LinearLayout::new(env, context)?;
        titles.set_orientation(env, VERTICAL)?;
        self.pad(env, titles.as_ref(), 2, 0)?;
        add(env, &titles, &heading, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        add(env, &titles, &offline, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        add(env, &header, &titles, 0, WRAP_CONTENT, 1.)?;
        Ok(header)
    }

    /// Without a `fill`, only the label shows until the button is touched or focused.
    fn button<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        id: jint,
        label: &str,
        fill: Option<Color>,
        click: &ButtonListener,
    ) -> Result<Button<'local>> {
        let button = Button::new(env, context)?;
        let text: &TextView = button.as_ref();
        let color = if fill.is_some() {
            self.palette.on_accent
        } else {
            self.palette.accent_text
        };
        self.dress(env, text, Size::Copy, color, &self.strong)?;
        text.set_all_caps(env, false)?;
        set_text(env, text, label)?;
        let view: &View = button.as_ref();
        view.set_id(env, id)?;
        let across = if fill.is_some() { 4 } else { 2 };
        let shape = self.rounded(env, fill.map_or(TRANSPARENT, argb), None)?;
        let mask = self.rounded(env, argb(color), None)?;
        let touch = ripple(env, color, shape.as_ref(), mask.as_ref())?;
        view.set_background(env, &touch)?;
        // Inset, so the ring contrasts with the button and not with the screen.
        let ring = self.rounded(env, TRANSPARENT, Some((2., color)))?;
        let ring = InsetDrawable::new(env, &ring, self.px(3.))?;
        let focus = StateListDrawable::new(env)?;
        add_state(env, &focus, &[STATE_FOCUSED], ring.as_ref())?;
        view.set_foreground(env, &focus)?;
        self.pad(env, view, across, 2)?;
        view.set_minimum_height(env, self.px(TARGET))?;
        view.set_minimum_width(env, self.px(TARGET))?;
        view.set_on_click_listener(env, click)?;
        Ok(button)
    }

    /// Touch and keyboard feedback for a list row.
    fn row_feedback<'local>(&self, env: &mut Env<'local>) -> Result<RippleDrawable<'local>> {
        let ring = self.rounded(env, TRANSPARENT, Some((2., self.palette.focus)))?;
        let focus = StateListDrawable::new(env)?;
        // The list can hold focus during a touch, which needs only the ripple.
        let states = [STATE_FOCUSED, -STATE_PRESSED];
        add_state(env, &focus, &states, ring.as_ref())?;
        let mask = ColorDrawable::new(env, argb(self.palette.text))?;
        ripple(env, self.palette.text, focus.as_ref(), mask.as_ref())
    }

    /// `border` is a width in dp and a color.
    fn rounded<'local>(
        &self,
        env: &mut Env<'local>,
        fill: jint,
        border: Option<(f32, Color)>,
    ) -> Result<GradientDrawable<'local>> {
        let shape = GradientDrawable::new(env)?;
        shape.set_color(env, fill)?;
        shape.set_corner_radius(env, tokens::space(3) * self.density)?;
        if let Some((width, color)) = border {
            shape.set_stroke(env, self.px(width), argb(color))?;
        }
        Ok(shape)
    }

    fn field<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        hint: &str,
        text: &str,
        input_type: jint,
        ime_options: jint,
    ) -> Result<EditText<'local>> {
        let edit = EditText::new(env, context)?;
        let field: &TextView = edit.as_ref();
        self.dress(env, field, Size::Copy, self.palette.text, &self.body)?;
        field.set_input_type(env, input_type)?;
        field.set_ime_options(env, ime_options)?;
        // TalkBack reads the hint as the field's label.
        let hint = env.new_string(hint)?;
        field.set_hint(env, &hint)?;
        field.set_hint_text_color(env, argb(self.palette.text_muted))?;
        set_text(env, field, text)?;
        edit.set_selection(env, units(text))?;
        let view: &View = edit.as_ref();
        let fill = argb(self.palette.surface_1);
        let focused = self.rounded(env, fill, Some((2., self.palette.focus)))?;
        let idle = self.rounded(env, fill, Some((1., self.palette.control)))?;
        let shape = StateListDrawable::new(env)?;
        // Android draws the first match, and an empty set matches everything.
        add_state(env, &shape, &[STATE_FOCUSED], focused.as_ref())?;
        add_state(env, &shape, &[], idle.as_ref())?;
        view.set_background(env, &shape)?;
        self.pad(env, view, 3, 2)?;
        view.set_minimum_height(env, self.px(TARGET))?;
        Ok(edit)
    }

    /// The space between a field and the button after it.
    fn gap(&self, env: &mut Env, context: &Context, bar: &LinearLayout) -> Result<()> {
        let gap = View::new(env, context)?;
        add(env, bar, &gap, self.px(tokens::space(2)), 0, 0.)
    }

    fn search(
        &self,
        env: &mut Env,
        context: &Context,
        root: &LinearLayout,
        query: &str,
        click: &ButtonListener,
    ) -> Result<SearchBar> {
        let bar = LinearLayout::new(env, context)?;
        bar.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        self.pad(env, bar.as_ref(), 2, 1)?;
        let hint = "Search";
        let ime_options = IME_OPTIONS | IME_ACTION_DONE;
        let field = self.field(env, context, hint, query, FILTER_INPUT, ime_options)?;
        add(env, &bar, &field, 0, WRAP_CONTENT, 1.)?;
        let clear = LinearLayout::new(env, context)?;
        self.gap(env, context, &clear)?;
        let button = self.button(env, context, CLEAR_BUTTON, "Clear", None, click)?;
        add(env, &clear, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        if query.is_empty() {
            let clear: &View = clear.as_ref();
            clear.set_visibility(env, GONE)?;
        }
        add(env, &bar, &clear, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        add(env, root, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(SearchBar {
            field: env.new_global_ref(&field)?,
            clear: env.new_global_ref(&clear)?,
        })
    }

    /// The current place among the matches, with a button for each direction, at
    /// the end of the title's row.
    fn steps(
        &self,
        env: &mut Env,
        context: &Context,
        header: &LinearLayout,
        place: (usize, usize),
        click: &ButtonListener,
    ) -> Result<Steps> {
        let bar = LinearLayout::new(env, context)?;
        bar.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        let text = self.text(env, context, Size::Ui, self.palette.text, &self.body)?;
        set_place(env, &text, place)?;
        add(env, &bar, &text, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        for (id, arrow, label) in [
            (OLDER_BUTTON, "↑", "Older match"),
            (NEWER_BUTTON, "↓", "Newer match"),
        ] {
            let button = self.button(env, context, id, arrow, None, click)?;
            let label = env.new_string(label)?;
            let view: &View = button.as_ref();
            view.set_content_description(env, &label)?;
            // A themed Button can otherwise reserve 88 dp per arrow, squeezing
            // the conversation title to a few characters per line.
            add(env, &bar, &button, self.px(TARGET), WRAP_CONTENT, 0.)?;
        }
        add(env, header, &bar, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        Ok(Steps {
            bar: env.new_global_ref(&bar)?,
            place: env.new_global_ref(&text)?,
        })
    }

    fn composer(
        &self,
        env: &mut Env,
        context: &Context,
        root: &LinearLayout,
        draft: &str,
        reply: Option<&str>,
        click: &ButtonListener,
    ) -> Result<Composer> {
        let compose = LinearLayout::new(env, context)?;
        compose.set_orientation(env, VERTICAL)?;
        let cancel = (CANCEL_BUTTON, "Cancel reply");
        let preview = reply.unwrap_or_default();
        let (bar, preview) = self.cue(env, context, preview, cancel, click)?;
        if reply.is_none() {
            let bar: &View = bar.as_ref();
            bar.set_visibility(env, GONE)?;
        }
        add(env, &compose, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let field = self.field(env, context, "Message", draft, MESSAGE_INPUT, IME_OPTIONS)?;
        limit(env, field.as_ref(), MAX_BODY)?;
        let send = (SEND_BUTTON, "Send");
        self.field_bar(env, context, &compose, &field, send, click)?;
        add(env, root, &compose, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let editor = LinearLayout::new(env, context)?;
        editor.set_orientation(env, VERTICAL)?;
        let cancel = (CANCEL_EDIT_BUTTON, "Cancel edit");
        let (cue, _) = self.cue(env, context, EDITING, cancel, click)?;
        add(env, &editor, &cue, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let edited = self.field(env, context, "Edit message", "", MESSAGE_INPUT, IME_OPTIONS)?;
        let save = (SAVE_BUTTON, "Save");
        self.field_bar(env, context, &editor, &edited, save, click)?;
        let view: &View = editor.as_ref();
        view.set_visibility(env, GONE)?;
        add(env, root, &editor, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Composer {
            compose: env.new_global_ref(&compose)?,
            field: env.new_global_ref(&field)?,
            reply: env.new_global_ref(&bar)?,
            preview: env.new_global_ref(&preview)?,
            editor: env.new_global_ref(&editor)?,
            edited: env.new_global_ref(&edited)?,
        })
    }

    /// Adds `field` to `parent`, with its button beside it.
    fn field_bar(
        &self,
        env: &mut Env,
        context: &Context,
        parent: &LinearLayout,
        field: &EditText,
        (id, label): (jint, &str),
        click: &ButtonListener,
    ) -> Result<()> {
        let bar = LinearLayout::new(env, context)?;
        bar.set_gravity(env, GRAVITY_BOTTOM)?;
        self.pad(env, bar.as_ref(), 2, 1)?;
        let text: &TextView = field.as_ref();
        text.set_max_lines(env, 5)?;
        add(env, &bar, field, 0, WRAP_CONTENT, 1.)?;
        self.gap(env, context, &bar)?;
        let button = self.button(env, context, id, label, Some(self.palette.accent), click)?;
        add(env, &bar, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        add(env, parent, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)
    }

    /// Says what the field below it is for, with a Cancel button that TalkBack
    /// reads as `label`.
    fn cue<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        text: &str,
        (id, label): (jint, &str),
        click: &ButtonListener,
    ) -> Result<(LinearLayout<'local>, TextView<'local>)> {
        let bar = LinearLayout::new(env, context)?;
        bar.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        let view: &View = bar.as_ref();
        view.set_background_color(env, argb(self.palette.accent_soft))?;
        self.pad(env, view, 2, 0)?;
        let cue = self.text(env, context, Size::Ui, self.palette.text, &self.body)?;
        self.pad(env, cue.as_ref(), 2, 1)?;
        cue.set_max_lines(env, 2)?;
        let end = TruncateAt::end(env)?;
        cue.set_ellipsize(env, &end)?;
        set_text(env, &cue, text)?;
        add(env, &bar, &cue, 0, WRAP_CONTENT, 1.)?;
        let cancel = self.button(env, context, id, "Cancel", None, click)?;
        let label = env.new_string(label)?;
        let button: &View = cancel.as_ref();
        button.set_content_description(env, &label)?;
        add(env, &bar, &cancel, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        Ok((bar, cue))
    }

    /// A conversation or a message, reusing `recycled` when Android offers one.
    pub fn row<'local>(
        &self,
        env: &mut Env<'local>,
        session: &Session,
        recycled: View<'local>,
        parent: &ViewGroup,
        content: &Row,
    ) -> Result<View<'local>> {
        let Row { first, second, .. } = content;
        let row = if recycled.is_null() {
            self.new_row(env, session, parent, content.conversation)?
        } else {
            env.cast_local::<ViewGroup>(recycled)?
        };
        let beside_edit;
        let texts = if content.conversation {
            &row
        } else {
            let texts = row.get_child_at(env, 0)?;
            beside_edit = env.cast_local::<ViewGroup>(texts)?;
            &beside_edit
        };
        let top = texts.get_child_at(env, 0)?;
        let top = env.cast_local::<TextView>(top)?;
        set_text(env, &top, first)?;
        let bottom = texts.get_child_at(env, 1)?;
        let bottom = env.cast_local::<TextView>(bottom)?;
        set_text(env, &bottom, second)?;
        if !content.conversation {
            let label = if content.found { "Search result. " } else { "" };
            let spoken = env.new_string(format!("{label}{first}: {second}"))?;
            let view: &View = row.as_ref();
            view.set_content_description(env, &spoken)?;
            // Both every time, because a recycled row may have shown another message.
            let edit = row.get_child_at(env, 1)?;
            edit.set_visibility(env, if content.editable { VISIBLE } else { GONE })?;
            if content.found {
                let border = Some((1., self.palette.accent_text));
                let mark = self.rounded(env, argb(self.palette.accent_soft), border)?;
                view.set_background(env, &mark)?;
            } else {
                view.set_background(env, Drawable::null())?;
            }
        }
        Ok(row.into())
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        session: &Session,
        parent: &ViewGroup,
        conversation: bool,
    ) -> Result<ViewGroup<'local>> {
        let parent: &View = parent.as_ref();
        let context = parent.get_context(env)?;
        let row = LinearLayout::new(env, &context)?;
        let view: &View = row.as_ref();
        if conversation {
            self.pad(env, view, 4, 2)?;
            view.set_minimum_height(env, self.px(TARGET))?;
            let name = self.text(env, &context, Size::Copy, self.palette.text, &self.strong)?;
            let preview =
                self.text(env, &context, Size::Ui, self.palette.text_muted, &self.body)?;
            preview.set_single_line(env, true)?;
            let end = TruncateAt::end(env)?;
            preview.set_ellipsize(env, &end)?;
            row.set_orientation(env, VERTICAL)?;
            add(env, &row, &name, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            add(env, &row, &preview, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        } else {
            self.pad(env, view, 4, 2)?;
            let name = self.text(
                env,
                &context,
                Size::Ui,
                self.palette.accent_text,
                &self.strong,
            )?;
            let body = self.text(env, &context, Size::Copy, self.palette.text, &self.body)?;
            // The row takes every touch, and TalkBack reads it as one item.
            for text in [&name, &body] {
                let text: &View = text.as_ref();
                text.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)?;
            }
            let screen = session.screen.get();
            view.set_id(env, MESSAGE_ROW)?;
            let click = ButtonListener::new(env, session.id, screen)?;
            view.set_on_click_listener(env, &click)?;
            // Being clickable would also make it focusable, and then the list
            // ignores Enter.
            view.set_focusable(env, false)?;
            let copy = CopyListener::new(env, session.id, screen)?;
            view.set_on_long_click_listener(env, &copy)?;
            let labels = MessageLabels::new(env, session.id, screen)?;
            view.set_accessibility_delegate(env, &labels)?;
            // In front, because the background marks the match.
            let mask = self.rounded(env, argb(self.palette.text), None)?;
            let touch = ripple(env, self.palette.text, &Drawable::null(), mask.as_ref())?;
            view.set_foreground(env, &touch)?;
            let texts = LinearLayout::new(env, &context)?;
            texts.set_orientation(env, VERTICAL)?;
            add(env, &texts, &name, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            add(env, &texts, &body, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            add(env, &row, &texts, 0, WRAP_CONTENT, 1.)?;
            let edit = self.button(env, &context, EDIT_BUTTON, "Edit", None, &click)?;
            let text: &TextView = edit.as_ref();
            // The theme would reserve 88 dp of the message's width.
            text.set_min_width(env, self.px(TARGET))?;
            let label = env.new_string("Edit message")?;
            let button: &View = edit.as_ref();
            button.set_content_description(env, &label)?;
            // As for the row, or Enter on this message would stop working.
            // TalkBack still finds the button, because it is clickable.
            button.set_focusable(env, false)?;
            add(env, &row, &edit, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        }
        Ok(row.into())
    }
}

fn add<'any>(
    env: &mut Env,
    parent: &LinearLayout,
    child: impl AsRef<View<'any>>,
    width: jint,
    height: jint,
    weight: jfloat,
) -> Result<()> {
    let layout = LinearLayoutParams::new(env, width, height, weight)?;
    let parent: &ViewGroup = parent.as_ref();
    parent.add_view(env, child.as_ref(), &layout)
}

/// Shows `drawable` in `list` while every one of `states` holds.
fn add_state(
    env: &mut Env,
    list: &StateListDrawable,
    states: &[jint],
    drawable: &Drawable,
) -> Result<()> {
    let array = JIntArray::new(env, states.len())?;
    array.set_region(env, 0, states)?;
    list.add_state(env, &array, drawable)
}

/// Android's touch feedback over `content`, in a faint `color`. It stays inside
/// `mask`, or inside `content` when that is null.
fn ripple<'local>(
    env: &mut Env<'local>,
    color: Color,
    content: &Drawable,
    mask: &Drawable,
) -> Result<RippleDrawable<'local>> {
    let color = ColorStateList::value_of(env, (0x3300_0000 | color.0) as jint)?;
    RippleDrawable::new(env, &color, content, mask)
}

/// Shows `new` in place of `old`, and moves to its `field`.
fn swap(env: &mut Env, old: &LinearLayout, new: &LinearLayout, field: &EditText) -> Result<()> {
    let new: &View = new.as_ref();
    new.set_visibility(env, VISIBLE)?;
    // Before the field or button that has focus disappears.
    let field: &View = field.as_ref();
    field.request_focus(env)?;
    let old: &View = old.as_ref();
    old.set_visibility(env, GONE)
}

fn show_keyboard(env: &mut Env, session: &Session, field: &View) -> Result<()> {
    let context: &Context = session.activity.as_ref();
    let name = env.new_string(INPUT_METHOD_SERVICE)?;
    let service = context.get_system_service(env, &name)?;
    env.cast_local::<InputMethodManager>(service)?
        .show_soft_input(env, field, 0)?;
    Ok(())
}

/// The length of `text` as Android counts it.
fn units(text: &str) -> jint {
    text.encode_utf16().count() as jint
}

/// A reply's quote can take a sent message past the usual limit, so the editor
/// always has room for the whole original.
fn edit_limit(original: &str) -> jint {
    MAX_BODY.max(units(original))
}

fn limit(env: &mut Env, field: &TextView, max: jint) -> Result<()> {
    let limit = LengthFilter::new(env, max)?;
    let filters = JObjectArray::<InputFilter>::new(env, 1, &limit)?;
    field.set_filters(env, &filters)
}

fn set_text(env: &mut Env, view: &TextView, text: &str) -> Result<()> {
    let text = env.new_string(text)?;
    view.set_text(env, &text)
}

/// Shows “2/3”, which TalkBack reads with what it counts.
fn set_place(env: &mut Env, view: &TextView, (at, count): (usize, usize)) -> Result<()> {
    set_text(env, view, &format!("{at}/{count}"))?;
    let spoken = env.new_string(format!("Match {at} of {count}"))?;
    let view: &View = view.as_ref();
    view.set_content_description(env, &spoken)
}

pub fn to_string(env: &mut Env, text: &JCharSequence) -> Result<String> {
    // The field holds a Spannable. Java's own toString copies its characters.
    let text = env
        .call_method(text, jni_str!("toString"), jni_sig!(() -> JString), &[])?
        .l()?;
    env.cast_local::<JString>(text)?.try_to_string(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_files_match_the_tokens() {
        for (theme, palette) in [
            (include_str!("../res/values/theme.xml"), &tokens::LIGHT),
            (include_str!("../res/values-night/theme.xml"), &tokens::DARK),
        ] {
            for (name, token) in [
                ("bg", palette.bg),
                ("accent", palette.accent),
                ("accent_soft", palette.accent_soft),
            ] {
                let color = format!("<color name=\"{name}\">#{:06x}</color>", token.0);
                assert!(theme.contains(&color), "{color}");
            }
        }
    }

    #[test]
    fn a_reply_preview_names_the_sender_and_skips_an_older_quote() {
        let message = |body: &str| Message {
            author: "Mira Solen",
            body: body.into(),
        };
        let expected = "Replying to Mira Solen: See you at 12 👩🏽‍💻";
        for body in ["See you\n at 12 👩🏽‍💻", "> Theo Park: When?\nSee you at 12 👩🏽‍💻"]
        {
            assert_eq!(reply_preview(&message(body)), expected);
        }
    }

    #[test]
    fn the_editor_has_room_for_a_full_message_and_its_quote() {
        let mut chat = aulora_chat::Chat::default();
        chat.open(1);
        chat.reply_to(0);
        // Two UTF-16 units each, so this fills the message field exactly.
        chat.edit("🗺".repeat(MAX_BODY as usize / 2));
        assert!(chat.send());
        let body = &chat.messages().last().unwrap().body;
        assert!(units(body) > MAX_BODY);
        assert_eq!(edit_limit(body), units(body));
        assert_eq!(edit_limit("short"), MAX_BODY);
    }

    #[test]
    fn only_night_mode_is_dark() {
        // The low bits are the device type. Zero night bits mean undefined,
        // for which Android also picks the light resources.
        assert_eq!(scheme(0x21), Scheme::Dark);
        assert_eq!(scheme(0x11), Scheme::Light);
        assert_eq!(scheme(0x01), Scheme::Light);
    }
}
