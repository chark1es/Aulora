//! Starts and stops the audio check, and shows where the sound goes.

use std::rc::Rc;

use aulora_tokens::Size;
use aulora_ui_android::{Base, Host, Screen, widgets::*};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::{OFFLINE, show};
use crate::{
    android::*,
    model::voice::{Phase, output_name},
    state::State,
    voice,
};

const TOGGLE_BUTTON: jint = 100;
const OUTPUT_BUTTON: jint = 101;

const ACCESSIBILITY_LIVE_REGION_POLITE: jint = 1;

const EXPLANATION: &str = "This records from the microphone and plays a quiet test tone. \
    Nothing is saved or sent.";
const HIDDEN: &str = "Notifications are off for Aulora, so there is no reminder outside the app \
    while audio is on.";

pub struct Audio {
    state: Rc<State>,
    base: Base,
    status: Global<TextView<'static>>,
    hidden: Global<TextView<'static>>,
    toggle: Global<Button<'static>>,
    output: Global<Button<'static>>,
    /// The output, if it is the only one.
    only: Global<TextView<'static>>,
}

impl Audio {
    pub fn new(env: &mut Env, host: &Host, state: Rc<State>, number: jint) -> Result<Self> {
        let style = &host.style;
        let palette = style.palette;
        let context: &Context = host.activity.as_ref();
        let frame = Frame::new(
            env,
            host,
            number,
            &Heading {
                title: "Audio",
                note: OFFLINE,
                goes_back: true,
            },
            palette.bg,
        )?;
        // Large text in landscape can need more room than there is.
        let scroll = ScrollView::new(env, context)?;
        add(env, &frame.root, &scroll, MATCH_PARENT, 0, 1.)?;
        let column = LinearLayout::new(env, context)?;
        column.set_orientation(env, VERTICAL)?;
        style.pad(env, column.as_ref(), 4, 2)?;
        let layout = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
        let group: &ViewGroup = scroll.as_ref();
        let child: &View = column.as_ref();
        group.add_view(env, child, &layout)?;

        let status = style.text(env, context, Size::Copy, palette.text, &style.strong)?;
        let view: &View = status.as_ref();
        // TalkBack reads each change, such as an interruption.
        view.set_accessibility_live_region(env, ACCESSIBILITY_LIVE_REGION_POLITE)?;
        let hidden = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
        set_text(env, &hidden, HIDDEN)?;
        let explanation = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
        set_text(env, &explanation, EXPLANATION)?;
        let only = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
        for text in [&status, &hidden, &only, &explanation] {
            style.pad(env, text.as_ref(), 0, 2)?;
            add(env, &column, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        }
        let accent = Some(palette.accent);
        let toggle = style.button(env, context, TOGGLE_BUTTON, "", accent, &frame.click)?;
        add(env, &column, &toggle, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let output = style.button(env, context, OUTPUT_BUTTON, "", None, &frame.click)?;
        name(env, output.as_ref(), "Audio output")?;
        add(env, &column, &output, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            state,
            status: env.new_global_ref(&status)?,
            hidden: env.new_global_ref(&hidden)?,
            toggle: env.new_global_ref(&toggle)?,
            output: env.new_global_ref(&output)?,
            only: env.new_global_ref(&only)?,
            base: Base::new(env, frame)?,
        })
    }
}

impl Screen for Audio {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.refresh(env, host)
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.base.close(env, host)
    }

    /// Audio goes on, and its notification leads back.
    fn back(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.state.model.borrow_mut().audio = false;
        show(env, host, &self.state)
    }

    fn click(&self, env: &mut Env, host: &Host, id: jint, _: &View) -> Result<()> {
        match id {
            TOGGLE_BUTTON if voice::state().is_on() => voice::stop(env),
            TOGGLE_BUTTON if voice::state().phase == Phase::Stopping => Ok(()),
            // Starts once Android reports what the person allowed.
            TOGGLE_BUTTON => voice::ask(env, &host.activity),
            OUTPUT_BUTTON => voice::switch_output(env),
            _ => Ok(()),
        }
    }

    fn refresh(&self, env: &mut Env, _: &Host) -> Result<()> {
        let state = voice::state();
        set_text(env, &self.status, state.status())?;
        show_if(env, self.hidden.as_ref(), state.is_on() && state.hidden)?;
        let stopping = state.phase == Phase::Stopping;
        let label = if state.is_on() || stopping {
            "Stop"
        } else {
            "Start"
        };
        set_text(env, self.toggle.as_ref(), label)?;
        let toggle: &View = self.toggle.as_ref();
        toggle.set_enabled(env, !stopping)?;
        let output = state.output.filter(|_| state.is_on());
        let output = output.map(|output| output_name(output.kind));
        // With one output there is nothing to switch, only something to know.
        let several = state.outputs > 1;
        let button: &View = self.output.as_ref();
        show_if(env, button, output.is_some() && several)?;
        show_if(env, self.only.as_ref(), output.is_some() && !several)?;
        if let Some(output) = output {
            set_text(env, &self.only, &format!("Output: {output}"))?;
            set_text(env, self.output.as_ref(), &format!("Output: {output}"))?;
            let spoken = env.new_string(output)?;
            button.set_state_description(env, &spoken)?;
        }
        Ok(())
    }
}
