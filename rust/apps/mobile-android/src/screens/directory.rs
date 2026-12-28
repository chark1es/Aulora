//! The list of conversations, with a search field that filters it.

use aulora_tokens::Size;
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use super::{Base, Screen, rows, show};
use crate::{android::*, session::Session, widgets::*};

const CLEAR_BUTTON: jint = 100;
const AUDIO_BUTTON: jint = 101;
const CONVERSATION_ROW: jint = 102;

/// One line of text that filters a list.
const FILTER_INPUT: jint = 0x1 | 0xb0;
/// Results are live, so the keyboard's action key only closes the keyboard. The
/// list stays visible in landscape: no full-screen editor.
const IME_OPTIONS: jint = 0x1000_0000 | 0x0200_0000 | 6;
const NO_MATCHES: &str = "No matches";

pub struct Directory {
    number: jint,
    base: Base,
    list: List,
    field: Global<EditText<'static>>,
    /// The Clear button and the gap before it.
    clear: Global<LinearLayout<'static>>,
    /// Shown when nothing matches.
    empty: Global<TextView<'static>>,
}

impl Directory {
    pub fn new(env: &mut Env, session: &Session, number: jint) -> Result<Self> {
        let query = {
            let mut model = session.model.borrow_mut();
            model.chat.refresh();
            model.chat.search.query().to_owned()
        };
        let style = &session.style;
        let context: &Context = session.activity.as_ref();
        let background = style.palette.bg;
        let frame = Frame::new(env, session, number, "Conversations", background, false)?;
        let audio = style.button(env, context, AUDIO_BUTTON, "Audio", None, &frame.click)?;
        add(env, &frame.header, &audio, WRAP_CONTENT, WRAP_CONTENT, 0.)?;

        let bar = LinearLayout::new(env, context)?;
        bar.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        style.pad(env, bar.as_ref(), 2, 1)?;
        let field = style.field(env, context, "Search", &query, FILTER_INPUT, IME_OPTIONS)?;
        add(env, &bar, &field, 0, WRAP_CONTENT, 1.)?;
        let clear = LinearLayout::new(env, context)?;
        style.gap(env, context, &clear)?;
        let button = style.button(env, context, CLEAR_BUTTON, "Clear", None, &frame.click)?;
        name(env, button.as_ref(), "Clear search")?;
        add(env, &clear, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        show_if(env, clear.as_ref(), !query.is_empty())?;
        add(env, &bar, &clear, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        add(env, &frame.root, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        // After the text is in, which would count as a change.
        let changed = SearchListener::new(env, session.id, number)?;
        let text: &TextView = field.as_ref();
        text.add_text_changed_listener(env, &changed)?;
        frame.back.take(env, session, !query.is_empty())?;

        let empty = style.text(
            env,
            context,
            Size::Copy,
            style.palette.text_muted,
            &style.body,
        )?;
        set_text(env, &empty, NO_MATCHES)?;
        style.pad(env, empty.as_ref(), 4, 3)?;
        add(env, &frame.root, &empty, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let list = List::new(env, session, number, &frame.root, "Conversations", false)?;
        list.divide(env, session)?;
        Ok(Self {
            number,
            list,
            field: env.new_global_ref(&field)?,
            clear: env.new_global_ref(&clear)?,
            empty: env.new_global_ref(&empty)?,
            base: Base::new(env, frame)?,
        })
    }

    /// Emptying the field reports a change, which resets the filter.
    fn clear_search(&self, env: &mut Env) -> Result<()> {
        // First, because the focused Clear button is about to disappear.
        let field: &View = self.field.as_ref();
        field.request_focus(env)?;
        set_text(env, self.field.as_ref(), "")
    }

    fn show_empty(&self, env: &mut Env, matches: usize) -> Result<()> {
        show_if(env, self.empty.as_ref(), matches == 0)
    }

    fn open(&self, env: &mut Env, session: &Session, row: &View) -> Result<()> {
        let Some(position) = self.list.position(env, row)? else {
            return Ok(());
        };
        let opened = session.model.borrow_mut().chat.open(position);
        if opened { show(env, session) } else { Ok(()) }
    }
}

impl Screen for Directory {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn fill(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.show_empty(env, self.rows(session))?;
        self.list.fill(env)
    }

    fn close(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.base.back.take(env, session, false)?;
        self.list.close(env)
    }

    /// Only registered during a search. Android leaves the app otherwise.
    fn back(&self, env: &mut Env, _: &Session) -> Result<()> {
        self.clear_search(env)
    }

    fn click(&self, env: &mut Env, session: &Session, id: jint, view: &View) -> Result<()> {
        match id {
            CLEAR_BUTTON => self.clear_search(env),
            CONVERSATION_ROW => self.open(env, session, view),
            AUDIO_BUTTON => {
                session.model.borrow_mut().audio = true;
                show(env, session)
            }
            _ => Ok(()),
        }
    }

    fn text_changed(&self, env: &mut Env, session: &Session, text: String) -> Result<()> {
        let (before, after) = session.model.borrow_mut().chat.filter(text);
        self.list.changed(env)?;
        if before.active != after.active {
            show_if(env, self.clear.as_ref(), after.active)?;
            self.base.back.take(env, session, after.active)?;
        }
        if before.matches != after.matches {
            self.show_empty(env, after.matches)?;
            let spoken = match after.matches {
                0 => NO_MATCHES.to_owned(),
                1 => "1 conversation".to_owned(),
                count => format!("{count} conversations"),
            };
            say(env, self.field.as_ref(), &spoken)?;
        }
        Ok(())
    }

    fn rows(&self, session: &Session) -> usize {
        session.model.borrow().chat.conversations()
    }

    fn row_id(&self, session: &Session, position: usize) -> jlong {
        let model = session.model.borrow();
        model.chat.conversation_id(position).unwrap_or(-1)
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        session: &Session,
        _: &ViewGroup,
    ) -> Result<View<'local>> {
        rows::new_conversation(env, session, self.number, CONVERSATION_ROW)
    }

    fn fill_row(&self, env: &mut Env, session: &Session, row: &View, at: usize) -> Result<()> {
        let content = session.model.borrow().chat.conversation(at);
        match content {
            Some(content) => rows::fill_conversation(env, row, &content),
            None => Ok(()),
        }
    }

    fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        self.list.scroll_state(env, state)
    }

    fn laid_out(&self, env: &mut Env, session: &Session) -> Result<()> {
        let rows = self.rows(session);
        self.list.laid_out(env, &session.style, rows, |_| None)
    }
}
