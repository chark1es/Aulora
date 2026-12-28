//! The message field and, in its place during an edit, the editor. Each has its
//! own text, so the draft and its reply wait out an edit untouched.

use aulora_tokens::Size;
use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::{CANCEL_BUTTON, CANCEL_EDIT_BUTTON, SAVE_BUTTON, SEND_BUTTON};
use crate::{android::*, model::edit::Edit, session::Session, widgets::*};

/// The server rejects longer messages (`MAX_BODY` in aulora-protocol). Android
/// counts UTF-16 units, so this is never the looser of the two. It covers what
/// someone types, not the short quote that a reply adds. Editing a message that
/// is already longer can't make it any longer.
const MAX_BODY: jint = 4000;

/// Text, several lines, capital letters at the start of a sentence.
const MESSAGE_INPUT: jint = 0x1 | 0x2_0000 | 0x4000;
/// Keep the list visible in landscape: no full-screen editor.
const IME_OPTIONS: jint = 0x1000_0000 | 0x0200_0000;

pub const EDITING: &str = "Editing your message";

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
    /// Adds both to `root`, showing the message field.
    pub fn new(
        env: &mut Env,
        session: &Session,
        root: &LinearLayout,
        draft: &str,
        reply: Option<&str>,
        click: &ButtonListener,
    ) -> Result<Self> {
        let style = &session.style;
        let context: &Context = session.activity.as_ref();
        let compose = LinearLayout::new(env, context)?;
        compose.set_orientation(env, VERTICAL)?;
        let cancel = (CANCEL_BUTTON, "Cancel reply");
        let preview = reply.unwrap_or_default();
        let (bar, preview) = cue(env, style, context, preview, cancel, click)?;
        show_if(env, bar.as_ref(), reply.is_some())?;
        add(env, &compose, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let field = style.field(env, context, "Message", draft, MESSAGE_INPUT, IME_OPTIONS)?;
        limit(env, field.as_ref(), MAX_BODY)?;
        let send = (SEND_BUTTON, "Send");
        field_bar(env, style, context, &compose, &field, send, click)?;
        add(env, root, &compose, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let editor = LinearLayout::new(env, context)?;
        editor.set_orientation(env, VERTICAL)?;
        let cancel = (CANCEL_EDIT_BUTTON, "Cancel edit");
        let (bar_above, _) = cue(env, style, context, EDITING, cancel, click)?;
        add(env, &editor, &bar_above, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let edited = style.field(env, context, "Edit message", "", MESSAGE_INPUT, IME_OPTIONS)?;
        let save = (SAVE_BUTTON, "Save");
        field_bar(env, style, context, &editor, &edited, save, click)?;
        show_if(env, editor.as_ref(), false)?;
        add(env, root, &editor, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            compose: env.new_global_ref(&compose)?,
            field: env.new_global_ref(&field)?,
            reply: env.new_global_ref(&bar)?,
            preview: env.new_global_ref(&preview)?,
            editor: env.new_global_ref(&editor)?,
            edited: env.new_global_ref(&edited)?,
        })
    }

    /// Somewhere to speak from that stays on the screen.
    pub fn view(&self) -> &View<'static> {
        self.field.as_ref()
    }

    pub fn text(&self, env: &mut Env) -> Result<String> {
        text_of(env, self.field.as_ref())
    }

    /// Means nothing unless there is an edit.
    pub fn edited_text(&self, env: &mut Env) -> Result<String> {
        text_of(env, self.edited.as_ref())
    }

    pub fn clear(&self, env: &mut Env) -> Result<()> {
        set_text(env, self.field.as_ref(), "")?;
        self.show_reply(env, None)
    }

    /// Focusing a field that already has focus leaves its text and keyboard alone.
    pub fn focus(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.view().request_focus(env)?;
        show_keyboard(env, session.activity.as_ref(), self.view())
    }

    pub fn show_reply(&self, env: &mut Env, preview: Option<&str>) -> Result<()> {
        if let Some(preview) = preview {
            set_text(env, &self.preview, preview)?;
        }
        show_if(env, self.reply.as_ref(), preview.is_some())
    }

    pub fn open_editor(&self, env: &mut Env, edit: &Edit) -> Result<()> {
        let field: &TextView = self.edited.as_ref();
        // First, because Android also cuts text that is set from here.
        limit(env, field, edit_limit(&edit.original))?;
        set_text(env, field, &edit.text)?;
        self.edited.set_selection(env, units(&edit.text))?;
        swap(
            env,
            self.compose.as_ref(),
            self.editor.as_ref(),
            self.edited.as_ref(),
        )
    }

    pub fn close_editor(&self, env: &mut Env) -> Result<()> {
        swap(
            env,
            self.editor.as_ref(),
            self.compose.as_ref(),
            self.field.as_ref(),
        )
    }

    /// Goes to the editor, whose text stays as it is, and reads out `spoken`.
    pub fn keep_editing(&self, env: &mut Env, session: &Session, spoken: &str) -> Result<()> {
        let field: &View = self.edited.as_ref();
        field.request_focus(env)?;
        show_keyboard(env, session.activity.as_ref(), field)?;
        say(env, field, spoken)
    }
}

/// A reply's quote can take a sent message past the usual limit, so the editor
/// always has room for the whole original.
fn edit_limit(original: &str) -> jint {
    MAX_BODY.max(units(original))
}

/// Adds `field` to `parent`, with its button beside it.
fn field_bar(
    env: &mut Env,
    style: &Style,
    context: &Context,
    parent: &LinearLayout,
    field: &EditText,
    (id, label): (jint, &str),
    click: &ButtonListener,
) -> Result<()> {
    let bar = LinearLayout::new(env, context)?;
    bar.set_gravity(env, GRAVITY_BOTTOM)?;
    style.pad(env, bar.as_ref(), 2, 1)?;
    let text: &TextView = field.as_ref();
    text.set_max_lines(env, 5)?;
    add(env, &bar, field, 0, WRAP_CONTENT, 1.)?;
    style.gap(env, context, &bar)?;
    let fill = Some(style.palette.accent);
    let button = style.button(env, context, id, label, fill, click)?;
    add(env, &bar, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
    add(env, parent, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)
}

/// Says what the field below it is for, with a Cancel button that TalkBack reads
/// as `label`.
fn cue<'local>(
    env: &mut Env<'local>,
    style: &Style,
    context: &Context,
    text: &str,
    (id, label): (jint, &str),
    click: &ButtonListener,
) -> Result<(LinearLayout<'local>, TextView<'local>)> {
    let bar = LinearLayout::new(env, context)?;
    bar.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
    let view: &View = bar.as_ref();
    view.set_background_color(env, argb(style.palette.accent_soft))?;
    style.pad(env, view, 2, 0)?;
    let cue = style.text(env, context, Size::Ui, style.palette.text, &style.body)?;
    style.pad(env, cue.as_ref(), 2, 1)?;
    cue.set_max_lines(env, 2)?;
    let end = TruncateAt::end(env)?;
    cue.set_ellipsize(env, &end)?;
    set_text(env, &cue, text)?;
    add(env, &bar, &cue, 0, WRAP_CONTENT, 1.)?;
    let cancel = style.button(env, context, id, "Cancel", None, click)?;
    name(env, cancel.as_ref(), label)?;
    add(env, &bar, &cancel, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
    Ok((bar, cue))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
