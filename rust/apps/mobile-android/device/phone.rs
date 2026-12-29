//! The phone as the tests see it: windows, accessibility nodes, a shell, and the
//! scripted keyboard. Every method returns plain data, so no reference to a node
//! outlives the call that found it.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::Read,
    os::fd::FromRawFd,
    sync::atomic::Ordering::Relaxed,
    thread::sleep,
    time::{Duration, Instant},
};

use jni::{
    Env, JavaVM,
    errors::Result,
    jni_sig, jni_str,
    objects::{JCharSequence, JObjectArray, JString},
    refs::{Global, Reference as _},
    sys::{jint, jlong},
};

use crate::{
    android::*,
    callbacks::keyboard::{ABSURD, KEYBOARD},
};

/// The preview, or what ships: see `build.rs`.
pub const APP: &str = env!("AULORA_TESTED_APP");
pub const ACTIVITY: &str = concat!(env!("AULORA_TESTED_APP"), "/dev.spwnd.aulora.SpikeActivity");
/// The app itself. The other one is the trial of M7.
pub const MAIN: &str = concat!(env!("AULORA_TESTED_APP"), "/dev.spwnd.aulora.MainActivity");
const KEYBOARD_ID: &str = "dev.spwnd.aulora.device/.ScriptedKeyboard";

// Values of public constants in the Android SDK.
pub const ACTION_FOCUS: jint = 0x1;
pub const ACTION_CLICK: jint = 0x10;
pub const ACTION_LONG_CLICK: jint = 0x20;
pub const ACTION_EXPAND: jint = 0x4_0000;
pub const ACTION_SCROLL_FORWARD: jint = 0x1000;
pub const ACTION_SCROLL_BACKWARD: jint = 0x2000;
pub const ACTION_SET_TEXT: jint = 0x20_0000;
const ACTION_SCROLL_TO_POSITION: jint = 0x0102_0037;
const ARGUMENT_ROW: &str = "android.view.accessibility.action.ARGUMENT_ROW_INT";
const ARGUMENT_TEXT: &str = "ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE";
/// Android 14, the first where a test can drop its copies of the screen.
const CLEARS: u32 = 34;
const WINDOW_INPUT_METHOD: jint = 2;
const FLAG_REPORT_VIEW_IDS: jint = 0x10;
const FLAG_RETRIEVE_INTERACTIVE_WINDOWS: jint = 0x40;

pub type Outcome<T = ()> = std::result::Result<T, String>;

/// What a picture of the app took, in milliseconds. The first two are on its main thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    /// Measuring and placing the views.
    pub layout: f64,
    /// Writing down what they draw.
    pub record: f64,
    /// From there until it is on its way to the screen.
    pub draw: f64,
}

/// The lines between two marks are one window: first the names of the columns, and then each
/// picture with a time in nanoseconds in all of them. Another version of Android has other columns.
fn frames(dump: &str) -> Vec<Frame> {
    let windows = dump.split("---PROFILEDATA---").skip(1).step_by(2);
    let of_window = |window: &str| {
        let mut lines = window.trim().lines();
        let names: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
        let place = |name: &str| names.iter().position(|own| own.trim() == name);
        let of_line = |line: &str| {
            let all: Vec<&str> = line.split(',').collect();
            let at = |name: &str| all.get(place(name)?)?.trim().parse::<i64>().ok();
            // Anything else is a picture that isn't like the others, such as the first one.
            if at("Flags")? != 0 {
                return None;
            }
            let from = |begin: &str, end: &str| {
                let nanos = at(end)?.checked_sub(at(begin)?)?;
                (nanos >= 0).then_some(nanos as f64 / 1e6)
            };
            Some(Frame {
                layout: from("PerformTraversalsStart", "DrawStart")?,
                record: from("DrawStart", "SyncQueued")?,
                draw: from("SyncQueued", "FrameCompleted")?,
            })
        };
        lines.filter_map(of_line).collect::<Vec<_>>()
    };
    windows.flat_map(of_window).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub left: jint,
    pub top: jint,
    pub right: jint,
    pub bottom: jint,
}

impl Bounds {
    pub fn width(self) -> jint {
        self.right - self.left
    }

    pub fn height(self) -> jint {
        self.bottom - self.top
    }

    pub fn center(self) -> (jint, jint) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }

    pub fn contains(self, other: Self) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

/// An accessibility node, copied.
#[derive(Clone, Debug)]
pub struct Node {
    pub package: String,
    pub class: String,
    pub id: String,
    pub text: String,
    pub description: String,
    pub hint: String,
    pub state: String,
    pub bounds: Bounds,
    pub visible: bool,
    pub enabled: bool,
    pub clickable: bool,
    pub long_clickable: bool,
    pub editable: bool,
    pub focusable: bool,
    pub focused: bool,
    pub heading: bool,
    /// The number and label of each action.
    pub actions: Vec<(jint, String)>,
    /// How many rows a list says it has.
    pub rows: Option<jint>,
    /// The place of a list row.
    pub row: Option<jint>,
}

impl Node {
    /// What a screen reader calls it.
    pub fn label(&self) -> &str {
        [&self.description, &self.text, &self.hint]
            .into_iter()
            .find(|text| !text.trim().is_empty())
            .map_or("", |text| text)
    }

    pub fn is_list(&self) -> bool {
        self.class.ends_with(".RecyclerView")
    }

    pub fn can(&self, action: jint) -> bool {
        self.actions.iter().any(|&(id, _)| id == action)
    }
}

pub struct Phone {
    automation: Global<UiAutomation<'static>>,
    context: Global<Context<'static>>,
}

/// Runs `work` with references that end with it.
fn android<T>(work: impl FnOnce(&mut Env) -> Result<T>) -> Outcome<T> {
    let vm = JavaVM::singleton().map_err(|error| error.to_string())?;
    vm.attach_current_thread(work)
        .map_err(|error| format!("Android: {error}"))
}

fn text(env: &mut Env, text: &JCharSequence) -> Result<String> {
    if text.is_null() {
        return Ok(String::new());
    }
    let text = env
        .call_method(text, jni_str!("toString"), jni_sig!(() -> JString), &[])?
        .l()?;
    env.cast_local::<JString>(text)?.try_to_string(env)
}

fn read(env: &mut Env, node: &AccessibilityNodeInfo) -> Result<Node> {
    env.with_local_frame(64, |env| {
        let rect = Rect::new(env)?;
        node.get_bounds_in_screen(env, &rect)?;
        let list = node.get_action_list(env)?;
        let mut actions = Vec::new();
        for index in 0..list.size(env)? {
            let action = list.get(env, index)?;
            let action = env.cast_local::<AccessibilityAction>(action)?;
            let label = action.get_label(env)?;
            actions.push((action.get_id(env)?, text(env, &label)?));
        }
        let rows = node.get_collection_info(env)?;
        let row = node.get_collection_item_info(env)?;
        let id = node.get_view_id_resource_name(env)?;
        let package = node.get_package_name(env)?;
        let class = node.get_class_name(env)?;
        let shown = node.get_text(env)?;
        let description = node.get_content_description(env)?;
        let hint = node.get_hint_text(env)?;
        // Before Android 11, a state is part of the name.
        let state = if since(30) {
            let state = node.get_state_description(env)?;
            text(env, &state)?
        } else {
            String::new()
        };
        // An empty field reports its hint as its text.
        let shown = if node.is_showing_hint_text(env)? {
            String::new()
        } else {
            text(env, &shown)?
        };
        Ok(Node {
            package: text(env, &package)?,
            class: text(env, &class)?,
            id: if id.is_null() {
                String::new()
            } else {
                id.try_to_string(env)?
            },
            text: shown,
            description: text(env, &description)?,
            hint: text(env, &hint)?,
            state,
            bounds: bounds(env, &rect)?,
            visible: node.is_visible_to_user(env)?,
            enabled: node.is_enabled(env)?,
            clickable: node.is_clickable(env)?,
            long_clickable: node.is_long_clickable(env)?,
            editable: node.is_editable(env)?,
            focusable: node.is_focusable(env)?,
            focused: node.is_focused(env)?,
            heading: node.is_heading(env)?,
            actions,
            rows: if rows.is_null() {
                None
            } else {
                Some(rows.get_row_count(env)?)
            },
            row: if row.is_null() {
                None
            } else {
                Some(row.get_row_index(env)?)
            },
        })
    })
}

fn bounds(env: &mut Env, rect: &Rect) -> Result<Bounds> {
    Ok(Bounds {
        left: rect.left(env)?,
        top: rect.top(env)?,
        right: rect.right(env)?,
        bottom: rect.bottom(env)?,
    })
}

type Visit<'a> = dyn FnMut(&mut Env, &AccessibilityNodeInfo, Node) -> Result<bool> + 'a;

/// Visits a node and everything in it, until `visit` returns true.
fn walk(env: &mut Env, node: &AccessibilityNodeInfo, visit: &mut Visit) -> Result<bool> {
    // See `Phone::forget`. Without that, each copy has to be renewed by itself. One that
    // can't be is of a view that is gone.
    if !since(CLEARS) && !node.refresh(env)? {
        return Ok(false);
    }
    let seen = read(env, node)?;
    if visit(env, node, seen)? {
        return Ok(true);
    }
    for index in 0..node.get_child_count(env)? {
        let stop = env.with_local_frame(16, |env| {
            let child = node.get_child(env, index)?;
            // It can be gone by now.
            if child.is_null() {
                return Ok(false);
            }
            walk(env, &child, visit)
        })?;
        if stop {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Phone {
    pub fn new(env: &mut Env, instrumentation: &Instrumentation) -> Result<Self> {
        let level = BuildVersion::level(env)?;
        let _ = LEVEL.set(level.unsigned_abs());
        let automation = instrumentation.get_ui_automation(env)?;
        let info = automation.get_service_info(env)?;
        let flags = info.flags(env)? | FLAG_REPORT_VIEW_IDS | FLAG_RETRIEVE_INTERACTIVE_WINDOWS;
        info.set_flags(env, flags)?;
        automation.set_service_info(env, &info)?;
        let context = instrumentation.get_context(env)?;
        Ok(Self {
            automation: env.new_global_ref(&automation)?,
            context: env.new_global_ref(&context)?,
        })
    }

    /// Makes the next look at the screen a new one. Android gives tests a copy of each
    /// node, which it renews only when it hears of a change. So right after an action,
    /// such as moving the focus, the copy can still show how things were before.
    fn forget(&self, env: &mut Env) {
        // Older versions: see `walk`.
        if !since(CLEARS) {
            return;
        }
        let cleared = env.call_method(
            self.automation.as_obj(),
            jni_str!("clearCache"),
            jni_sig!(() -> jboolean),
            &[],
        );
        if cleared.is_err() {
            env.exception_clear();
        }
    }

    /// Visits every window that belongs to one of `packages`, or every window.
    fn visit(&self, package: Option<&str>, visit: &mut Visit) -> Outcome<bool> {
        android(|env| {
            self.forget(env);
            let windows = self.automation.get_windows(env)?;
            for index in 0..windows.size(env)? {
                let window = windows.get(env, index)?;
                let window = env.cast_local::<AccessibilityWindowInfo>(window)?;
                let root = window.get_root(env)?;
                if root.is_null() {
                    continue;
                }
                let name = root.get_package_name(env)?;
                let name = text(env, &name)?;
                if package.is_some_and(|package| package != name) {
                    continue;
                }
                if walk(env, &root, visit)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    /// Everything the app shows, as a screen reader finds it.
    pub fn app(&self) -> Outcome<Vec<Node>> {
        self.nodes(Some(APP))
    }

    pub fn nodes(&self, package: Option<&str>) -> Outcome<Vec<Node>> {
        let mut nodes = Vec::new();
        self.visit(package, &mut |_, _, node| {
            if node.visible {
                nodes.push(node);
            }
            Ok(false)
        })?;
        Ok(nodes)
    }

    /// Does something to the first visible node that `wanted` accepts.
    pub fn act(
        &self,
        package: Option<&str>,
        wanted: impl Fn(&Node) -> bool,
        action: jint,
        row: Option<jint>,
    ) -> Outcome<Option<bool>> {
        let mut done = None;
        self.visit(package, &mut |env, info, node| {
            if !node.visible || !wanted(&node) {
                return Ok(false);
            }
            let arguments = Bundle::new(env)?;
            if let Some(row) = row {
                let key = env.new_string(ARGUMENT_ROW)?;
                arguments.put_int(env, &key, row)?;
            }
            done = Some(info.perform_action(env, action, &arguments)?);
            Ok(true)
        })?;
        Ok(done)
    }

    /// Polls until `ready` gives something.
    pub fn until<T>(
        &self,
        what: &str,
        seconds: u64,
        mut ready: impl FnMut() -> Outcome<Option<T>>,
    ) -> Outcome<T> {
        let start = Instant::now();
        loop {
            if let Some(found) = ready()? {
                return Ok(found);
            }
            if start.elapsed() > Duration::from_secs(seconds) {
                let labels: Vec<_> = self
                    .nodes(None)?
                    .into_iter()
                    .map(|node| node.label().chars().take(40).collect::<String>())
                    .filter(|label| !label.is_empty())
                    .take(40)
                    .collect();
                return Err(format!("no {what} after {seconds} s. Shown: {labels:?}"));
            }
            sleep(Duration::from_millis(80));
        }
    }

    pub fn find(&self, label: &str) -> Outcome<Node> {
        self.until(&format!("“{label}”"), 15, || {
            let mut nodes = self.app()?.into_iter();
            Ok(nodes.find(|node| node.label() == label))
        })
    }

    pub fn find_start(&self, start: &str) -> Outcome<Node> {
        self.until(&format!("“{start}…”"), 15, || {
            let mut nodes = self.app()?.into_iter();
            Ok(nodes.find(|node| node.label().starts_with(start)))
        })
    }

    pub fn shows(&self, label: &str) -> Outcome<bool> {
        Ok(self.app()?.iter().any(|node| node.label() == label))
    }

    /// As a screen reader's double tap does.
    pub fn press(&self, label: &str) -> Outcome {
        self.find(label)?;
        self.do_to(label, ACTION_CLICK)
    }

    pub fn do_to(&self, label: &str, action: jint) -> Outcome {
        match self.act(Some(APP), |node| node.label() == label, action, None)? {
            Some(true) => Ok(()),
            Some(false) => Err(format!("“{label}” refused action {action:#x}")),
            None => Err(format!("“{label}” is gone")),
        }
    }

    /// Waits until no notification of the system lies over this, for a picture that shows it.
    pub fn uncovered(&self, label: &str) -> Outcome {
        self.until(&format!("“{label}” that nothing covers"), 30, || {
            let nodes = self.nodes(None)?;
            let own = nodes
                .iter()
                .find(|node| node.package == APP && node.label() == label);
            let is_clear = own.is_some_and(|own| {
                !nodes.iter().any(|other| {
                    other.package == "com.android.systemui"
                        && other.clickable
                        && other.bounds.overlaps(own.bounds)
                })
            });
            Ok(is_clear.then_some(()))
        })
    }

    /// Presses a control of Android's own, such as in a permission dialog.
    pub fn press_system(&self, what: &str, wanted: impl Fn(&Node) -> bool) -> Outcome {
        self.until(what, 20, || {
            Ok(self
                .act(None, &wanted, ACTION_CLICK, None)?
                .filter(|&done| done))
        })?;
        Ok(())
    }

    /// As a finger does.
    pub fn touch(&self, label: &str) -> Outcome {
        self.until(&format!("“{label}” that stands still"), 15, || {
            let node = self.find(label)?;
            Ok(self.tap(&node)?.then_some(()))
        })
    }

    /// The same in any app, for what does nothing for a screen reader. Whatever slides in is
    /// somewhere else by the time that a finger arrives, and beside a sheet the tap closes it. So
    /// this waits a moment, and does nothing and says false if it moved or went meanwhile. The same
    /// if a notification of the system lies on it, which would open instead. It goes by itself.
    pub fn tap(&self, node: &Node) -> Outcome<bool> {
        const SYSTEM: &str = "com.android.systemui";
        sleep(Duration::from_millis(500));
        let nodes = self.nodes(None)?;
        let (x, y) = node.bounds.center();
        let is_covered = node.package != SYSTEM
            && nodes.iter().any(|other| {
                let at = other.bounds;
                other.package == SYSTEM
                    && other.clickable
                    && (at.left..at.right).contains(&x)
                    && (at.top..at.bottom).contains(&y)
            });
        let is_still_there = nodes.iter().any(|now| {
            now.package == node.package
                && now.id == node.id
                && now.label() == node.label()
                && now.bounds == node.bounds
        });
        let can_tap = is_still_there && !is_covered;
        if can_tap {
            self.shell(&format!("input tap {x} {y}"))?;
        }
        Ok(can_tap)
    }

    pub fn open_conversation(&self, title: &str) -> Outcome {
        let row = self.find_start(&format!("{title}: "))?;
        self.press(row.label())?;
        self.until("message field", 15, || {
            Ok(self.app()?.into_iter().find(|node| node.hint == "Message"))
        })?;
        Ok(())
    }

    pub fn list(&self) -> Outcome<Node> {
        self.until("list", 15, || {
            Ok(self.app()?.into_iter().find(Node::is_list))
        })
    }

    /// The rows in view, from the top.
    pub fn rows(&self) -> Outcome<Vec<Node>> {
        let mut rows = self.app()?;
        rows.retain(|node| node.row.is_some());
        rows.sort_by_key(|node| node.row);
        Ok(rows)
    }

    /// The rows in view, once they have stopped moving.
    pub fn settled(&self) -> Outcome<Vec<Node>> {
        let place = |rows: &[Node]| {
            let places = rows.iter().map(|node| (node.row, node.bounds));
            places.collect::<Vec<_>>()
        };
        let mut last = Vec::new();
        self.until("still list", 15, || {
            let rows = self.rows()?;
            let now = place(&rows);
            let still = !now.is_empty() && now == last;
            last = now;
            Ok(still.then_some(rows))
        })
    }

    /// The same, for a screen that may have no list, or one with nothing in it. Rows can still be
    /// on their way, so that has to last.
    pub fn settled_or_empty(&self) -> Outcome<Vec<Node>> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            let nodes = self.app()?;
            if nodes.iter().any(|node| node.row.is_some()) {
                return self.settled();
            }
            if !nodes.iter().any(Node::is_list) {
                break;
            }
            sleep(Duration::from_millis(80));
        }
        Ok(Vec::new())
    }

    /// Replaces a field's text, as a screen reader's dictation does.
    pub fn set_text(&self, hint: &str, wanted: &str) -> Outcome {
        let mut done = false;
        self.visit(Some(APP), &mut |env, info, node| {
            if node.hint != hint || !node.visible {
                return Ok(false);
            }
            let arguments = Bundle::new(env)?;
            let key = env.new_string(ARGUMENT_TEXT)?;
            let text = env.new_string(wanted)?;
            arguments.put_char_sequence(env, &key, &text)?;
            done = info.perform_action(env, ACTION_SET_TEXT, &arguments)?;
            Ok(true)
        })?;
        if done {
            Ok(())
        } else {
            Err(format!("“{hint}” took no text"))
        }
    }

    /// Moves the list one page, as a screen reader does. False at its end.
    pub fn scroll(&self, action: jint) -> Outcome<bool> {
        let done = self.act(Some(APP), Node::is_list, action, None)?;
        self.settled()?;
        Ok(done == Some(true))
    }

    pub fn scroll_to(&self, row: jint) -> Outcome {
        let done = self.act(
            Some(APP),
            Node::is_list,
            ACTION_SCROLL_TO_POSITION,
            Some(row),
        )?;
        self.settled()?;
        if done == Some(true) {
            Ok(())
        } else {
            Err(format!("the list refused to go to row {row}"))
        }
    }

    /// Runs one command as `adb shell` would, without a shell's own syntax.
    pub fn shell(&self, command: &str) -> Outcome<String> {
        let out = self.shell_bytes(command)?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    pub fn shell_bytes(&self, command: &str) -> Outcome<Vec<u8>> {
        let file = android(|env| {
            let command = env.new_string(command)?;
            let output = self.automation.execute_shell_command(env, &command)?;
            output.detach_fd(env)
        })?;
        // SAFETY: Android just gave up this descriptor, so it is only ours.
        let mut file = unsafe { File::from_raw_fd(file) };
        let mut out = Vec::new();
        file.read_to_end(&mut out)
            .map_err(|error| format!("{command}: {error}"))?;
        Ok(out)
    }

    /// What fingers do, for more than one of them, which no command of the shell can do. `action`
    /// is one of `MotionEvent`, `began` what the first call of this touch has returned, and
    /// `fingers` are all that are there, each with its number and its place.
    pub fn fingers(
        &self,
        began: Option<jlong>,
        action: jint,
        fingers: &[(jint, (jint, jint))],
    ) -> Outcome<jlong> {
        const TOOL_TYPE_FINGER: jint = 1;
        const SOURCE_TOUCHSCREEN: jint = 0x1002;
        android(|env| {
            let now = SystemClock::uptime_millis(env)?;
            let began = began.unwrap_or(now);
            // Android wants something to fill them with first.
            let (name, place) = (PointerProperties::new(env)?, PointerCoords::new(env)?);
            let names = JObjectArray::<PointerProperties>::new(env, fingers.len(), &name)?;
            let places = JObjectArray::<PointerCoords>::new(env, fingers.len(), &place)?;
            for (at, (id, (x, y))) in fingers.iter().enumerate() {
                let name = PointerProperties::new(env)?;
                name.set_id(env, *id)?;
                name.set_tool_type(env, TOOL_TYPE_FINGER)?;
                names.set_element(env, at, &name)?;
                let place = PointerCoords::new(env)?;
                place.set_x(env, *x as f32)?;
                place.set_y(env, *y as f32)?;
                place.set_pressure(env, 1.)?;
                place.set_size(env, 1.)?;
                places.set_element(env, at, &place)?;
            }
            let count = fingers.len() as jint;
            let touch = MotionEvent::obtain(
                env,
                began,
                now,
                action,
                count,
                &names,
                &places,
                0,
                0,
                1.,
                1.,
                0,
                0,
                SOURCE_TOUCHSCREEN,
                0,
            )?;
            self.automation.inject_input_event(env, &touch, true)?;
            Ok(began)
        })
    }

    /// Whether the app finds an app that can wake it. Android would end the checks if the shell
    /// did this.
    pub fn stands_in(&self, on: bool) -> Outcome {
        const ENABLED: jint = 1;
        const DISABLED: jint = 2;
        const DONT_KILL_APP: jint = 1;
        android(|env| {
            let package = env.new_string("dev.spwnd.aulora.device")?;
            let class = env.new_string("dev.spwnd.aulora.device.Distributor")?;
            let part = ComponentName::new(env, &package, &class)?;
            let state = if on { ENABLED } else { DISABLED };
            self.context
                .get_package_manager(env)?
                .set_component_enabled_setting(env, &part, state, DONT_KILL_APP)
        })
    }

    /// Sends this to the app, as any other app on the phone can.
    pub fn send(&self, action: &str, texts: &[(&str, &str)], bytes: Option<&[u8]>) -> Outcome {
        android(|env| {
            let (action, app) = (env.new_string(action)?, env.new_string(APP)?);
            let mut intent = Intent::new(env)?
                .set_action(env, &action)?
                .set_package(env, &app)?;
            for (name, value) in texts {
                let (name, value) = (env.new_string(name)?, env.new_string(value)?);
                intent = intent.put_text(env, &name, &value)?;
            }
            if let Some(bytes) = bytes {
                let name = env.new_string("bytesMessage")?;
                let bytes = env.byte_array_from_slice(bytes)?;
                intent = intent.put_bytes(env, &name, &bytes)?;
            }
            self.context.send_broadcast(env, &intent)
        })
    }

    /// Leaves a line in the device's log, which the run keeps as evidence.
    pub fn note(&self, line: &str) -> Outcome {
        // The log cuts a line off after about 4,000 bytes.
        let line: Vec<char> = line.replace(' ', "_").chars().collect();
        for part in line.chunks(1000) {
            let part: String = part.iter().collect();
            self.shell(&format!("log -t AuloraEvidence {part}"))?;
        }
        Ok(())
    }

    /// Ends the app, and takes away all that it has. Android ends it once more a moment later, up to
    /// a quarter of a second in our logs, and with it whatever was started meanwhile.
    pub fn clear(&self) -> Outcome {
        self.shell(&format!("pm clear {APP}"))?;
        sleep(Duration::from_secs(1));
        Ok(())
    }

    /// Starts with no saved state and no permissions decided.
    pub fn fresh(&self, extras: &str) -> Outcome {
        self.clear()?;
        self.reopen(extras)
    }

    /// Ends the activity, if there is one, and starts another in its place. That
    /// opens whatever conversation was open, so this goes back to the directory.
    pub fn reopen(&self, extras: &str) -> Outcome {
        let new_task_clear_task = "0x10008000";
        self.shell(&format!(
            "am start -W -f {new_task_clear_task} -n {ACTIVITY} {extras}"
        ))?;
        self.until("directory", 30, || {
            let nodes = self.app()?;
            if nodes.iter().any(|node| node.hint == "Search") {
                return Ok(Some(()));
            }
            // It can be gone by the time that this reaches it.
            self.act(Some(APP), |node| node.label() == "Back", ACTION_CLICK, None)?;
            Ok(None)
        })
    }

    /// As from the home screen, which goes back to an activity that is there.
    pub fn launch(&self) -> Outcome {
        self.shell(&format!(
            "am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER \
             -f 0x10200000 -n {ACTIVITY}"
        ))?;
        self.until("app", 20, || Ok((!self.app()?.is_empty()).then_some(())))
    }

    /// Switches the system to dark or light, `yes` or `no`.
    pub fn night(&self, on: &str) -> Outcome {
        // Android 10 lets only root do it.
        let root = if since(30) { "" } else { "su 0 " };
        self.shell(&format!("{root}cmd uimode night {on}"))?;
        Ok(())
    }

    pub fn pid(&self, process: &str) -> Outcome<Option<u32>> {
        let pid = self.shell(&format!("pidof {process}"))?;
        Ok(pid.trim().parse().ok())
    }

    pub fn counters(&self) -> Outcome<HashMap<String, u64>> {
        self.counters_of(ACTIVITY)
    }

    /// The app's own counters. See `diagnostics.rs`.
    pub fn counters_of(&self, activity: &str) -> Outcome<HashMap<String, u64>> {
        // Android 10 keeps a lock while it waits for the app to answer. If the app needs
        // that lock meanwhile, both wait until Android gives up, and then the app goes on.
        // Asking again at once would take the lock before the app gets to it.
        let mut dump = String::new();
        for _ in 0..5 {
            dump = self.shell(&format!("dumpsys activity {activity}"))?;
            if !dump.contains("Failure while dumping the activity") {
                break;
            }
            sleep(Duration::from_millis(1_500));
        }
        let line = dump
            .lines()
            .map(str::trim)
            .rfind(|line| line.starts_with("aulora "))
            .ok_or_else(|| format!("no counters in: {}", dump.trim()))?;
        Ok(line
            .split(' ')
            .filter_map(|pair| {
                let (name, value) = pair.split_once('=')?;
                Some((name.to_owned(), value.parse().ok()?))
            })
            .collect())
    }

    /// Android forgets the pictures that the app has drawn until now.
    pub fn forget_frames(&self) -> Outcome {
        self.shell(&format!("dumpsys gfxinfo {APP} reset"))
            .map(drop)
    }

    /// Those that it has drawn since. Android keeps the last 120.
    pub fn frames(&self) -> Outcome<Vec<Frame>> {
        let all = frames(&self.shell(&format!("dumpsys gfxinfo {APP} framestats"))?);
        if all.is_empty() {
            return Err("Android says nothing of any picture".into());
        }
        Ok(all)
    }

    pub fn counter(&self, name: &str) -> Outcome<u64> {
        let counters = self.counters()?;
        let value = counters.get(name).copied();
        value.ok_or_else(|| format!("no counter “{name}”"))
    }

    pub fn until_counter(&self, name: &str, wanted: impl Fn(u64) -> bool) -> Outcome<u64> {
        let mut last = 0;
        let found = self.until(name, 20, || {
            last = self.counter(name)?;
            Ok(wanted(last).then_some(last))
        });
        found.map_err(|error| format!("{name} stayed at {last}: {error}"))
    }

    pub fn rotate(&self, quarter_turns: jint) -> Outcome {
        let wide = quarter_turns % 2 == 1;
        android(|env| self.automation.set_rotation(env, quarter_turns))?;
        self.until("rotated app", 20, || {
            let nodes = self.app()?;
            let root = nodes.first().map(|node| node.bounds);
            Ok(root
                .filter(|root| (root.width() > root.height()) == wide)
                .map(|_| ()))
        })
    }

    /// The color of a point on the screen, as 0xRRGGBB.
    pub fn pixel(&self, x: jint, y: jint) -> Outcome<u32> {
        let color = android(|env| self.automation.take_screenshot(env)?.get_pixel(env, x, y))?;
        Ok(color.cast_unsigned() & 0x00ff_ffff)
    }

    /// How many colors there are in the middle of the screen. A text has many, because its edges
    /// are smooth, and an empty page has one or two.
    pub fn colors(&self) -> Outcome<usize> {
        const POINTS: jint = 24;
        android(|env| {
            let picture = self.automation.take_screenshot(env)?;
            let (width, height) = (picture.get_width(env)?, picture.get_height(env)?);
            let mut colors = HashSet::new();
            for at in 0..POINTS * POINTS {
                let place = |side: jint, step: jint| side / 3 + side * step / (3 * POINTS);
                let (x, y) = (place(width, at % POINTS), place(height, at / POINTS));
                colors.insert(picture.get_pixel(env, x, y)?);
            }
            Ok(colors.len())
        })
    }

    /// Pixels in a dp.
    pub fn density(&self) -> Outcome<f32> {
        let answer = self.shell("wm density")?;
        let dpi: Option<f32> = answer
            .split_whitespace()
            .last()
            .and_then(|dpi| dpi.parse().ok());
        dpi.map(|dpi| dpi / 160.)
            .ok_or_else(|| format!("unexpected density: {answer}"))
    }

    /// Where the keyboard is, once it has slid all the way into `window`. It starts
    /// below, and can seem to rest there.
    pub fn open_keyboard(&self, window: Bounds) -> Outcome<Bounds> {
        let mut last = None;
        let open = self.until("open keyboard", 15, || {
            let now = self.keyboard()?;
            let still = now == last;
            last = now;
            Ok(now.filter(|now| still && window.contains(*now)))
        });
        open.map_err(|error| format!("the keyboard is at {last:?} in {window:?}: {error}"))
    }

    /// Keeps a screenshot with the report.
    pub fn picture(&self, name: &str) -> Outcome {
        self.shell(&format!("screencap -p /data/local/tmp/aulora-{name}.png"))?;
        Ok(())
    }

    /// Where the keyboard is, if it is shown.
    fn keyboard(&self) -> Outcome<Option<Bounds>> {
        android(|env| {
            self.forget(env);
            let windows = self.automation.get_windows(env)?;
            for index in 0..windows.size(env)? {
                let window = windows.get(env, index)?;
                let window = env.cast_local::<AccessibilityWindowInfo>(window)?;
                if window.get_type(env)? == WINDOW_INPUT_METHOD {
                    let rect = Rect::new(env)?;
                    window.get_bounds_in_screen(env, &rect)?;
                    return bounds(env, &rect).map(Some);
                }
            }
            Ok(None)
        })
    }

    pub fn use_scripted_keyboard(&self) -> Outcome {
        self.use_keyboard(false)
    }

    /// One that claims the whole screen.
    pub fn use_absurd_keyboard(&self) -> Outcome {
        self.use_keyboard(true)
    }

    fn use_keyboard(&self, absurd: bool) -> Outcome {
        if ABSURD.swap(absurd, Relaxed) != absurd {
            // Ends the one there is, which keeps the size that it started with.
            self.shell(&format!("ime disable {KEYBOARD_ID}"))?;
            self.until("end of the last keyboard", 15, || {
                Ok(KEYBOARD.lock().unwrap().is_none().then_some(()))
            })?;
        }
        self.shell(&format!("ime enable {KEYBOARD_ID}"))?;
        let answer = self.shell(&format!("ime set {KEYBOARD_ID}"))?;
        if answer.contains("selected") {
            Ok(())
        } else {
            Err(format!("Android refused the keyboard: {answer}"))
        }
    }

    /// Whether the field that the keyboard writes into says that it takes pictures.
    pub fn wants_pictures(&self) -> Outcome<bool> {
        android(|env| {
            let keyboard = KEYBOARD.lock().unwrap();
            let Some(service) = keyboard.as_ref().map(|keyboard| &keyboard.service) else {
                return Ok(false);
            };
            let editor = service.get_current_input_editor_info(env)?;
            if editor.is_null() {
                return Ok(false);
            }
            let kinds = editor.content_mime_types(env)?;
            Ok(!kinds.is_null() && kinds.len(env)? > 0)
        })
    }

    /// The keyboard's current connection to the text field that has the focus, once it answers.
    pub fn connect(&self) -> Outcome<Typist> {
        self.until("connection from the keyboard to a field", 15, || {
            let Some(typist) = connection()? else {
                return Ok(None);
            };
            // One that Android has just closed says nothing any more.
            let answers = typist.asks_before()?.is_some();
            Ok(answers.then_some(typist))
        })
    }

    /// Takes the audio away from the app, as another app or a call does.
    pub fn take_audio(&self, gain: jint) -> Outcome<OtherAudio> {
        android(|env| {
            let name = env.new_string("audio")?;
            let manager = self.context.get_system_service(env, &name)?;
            let manager = env.cast_local::<AudioManager>(manager)?;
            let request = AudioFocusRequestBuilder::new(env, gain)?.build(env)?;
            let answer = manager.request_audio_focus(env, &request)?;
            Ok((
                answer,
                OtherAudio {
                    manager: env.new_global_ref(&manager)?,
                    request: env.new_global_ref(&request)?,
                },
            ))
        })
        .and_then(|(answer, audio)| match answer {
            1 => Ok(audio),
            _ => Err(format!("Android refused the test audio focus: {answer}")),
        })
    }
}

/// What Android gives the keyboard now. As long as no text field has the focus, that is a
/// connection to the app as a whole: it has no text and no cursor, and sends what is typed as
/// keys. Those can still reach a field that gets the focus meanwhile, but nothing that selects
/// or corrects does. So a check waits for the field's own.
fn connection() -> Outcome<Option<Typist>> {
    /// A value of `InputType`.
    const TYPE_NULL: jint = 0;
    android(|env| {
        let keyboard = KEYBOARD.lock().unwrap();
        let Some(service) = keyboard.as_ref().map(|keyboard| &keyboard.service) else {
            return Ok(None);
        };
        // In this order: Android sets the connection first.
        let editor = service.get_current_input_editor_info(env)?;
        let connection = service.get_current_input_connection(env)?;
        if editor.is_null() || connection.is_null() || editor.input_type(env)? == TYPE_NULL {
            return Ok(None);
        }
        let package = editor.package_name(env)?;
        if package.is_null() || package.try_to_string(env)? != APP {
            return Ok(None);
        }
        Ok(Some(Typist(env.new_global_ref(&connection)?)))
    })
}

pub struct OtherAudio {
    manager: Global<AudioManager<'static>>,
    request: Global<AudioFocusRequest<'static>>,
}

impl OtherAudio {
    pub fn give_back(self) -> Outcome {
        android(|env| {
            self.manager
                .abandon_audio_focus_request(env, &self.request)
                .map(|_| ())
        })
    }
}

/// Types through one input connection, which Android ends when the field changes
/// under it.
pub struct Typist(Global<InputConnection<'static>>);

impl Typist {
    /// Shows `text` as still being composed, in place of what was.
    pub fn compose(&self, text: &str) -> Outcome<bool> {
        android(|env| {
            let text = env.new_string(text)?;
            self.0.set_composing_text(env, &text, 1)
        })
    }

    /// Enters `text` in place of what was being composed.
    pub fn commit(&self, text: &str) -> Outcome<bool> {
        android(|env| {
            let text = env.new_string(text)?;
            self.0.commit_text(env, &text, 1)
        })
    }

    /// Hands over a picture of the keyboard under this name, and lets the app read it.
    pub fn picture(&self, name: &str, bytes: &[u8]) -> Outcome<bool> {
        /// `InputConnection.INPUT_CONTENT_GRANT_READ_URI_PERMISSION`.
        const LETS_READ: jint = 1;
        /// Where `KeyboardPicture` looks.
        const FOLDER: &str = "/data/data/dev.spwnd.aulora.device/cache";
        fs::create_dir_all(FOLDER)
            .and_then(|()| fs::write(format!("{FOLDER}/picture"), bytes))
            .map_err(|error| format!("the keyboard has no picture: {error}"))?;
        android(|env| {
            let address = format!("content://dev.spwnd.aulora.device.picture/{name}");
            let address = env.new_string(address)?;
            let address = Uri::parse(env, &address)?;
            let kind = env.new_string("image/jpeg")?;
            let kinds = JObjectArray::<JString>::new(env, 1, &kind)?;
            let label = env.new_string(name)?;
            let about = ClipDescription::new(env, &label, &kinds)?;
            let picture = InputContentInfo::new(env, &address, &about)?;
            self.0
                .commit_content(env, &picture, LETS_READ, Bundle::null())
        })
    }

    pub fn finish(&self) -> Outcome<bool> {
        android(|env| self.0.finish_composing_text(env))
    }

    /// Composes text again that was entered before.
    pub fn recompose(&self, start: jint, end: jint) -> Outcome<bool> {
        android(|env| self.0.set_composing_region(env, start, end))
    }

    pub fn select(&self, start: jint, end: jint) -> Outcome<bool> {
        android(|env| self.0.set_selection(env, start, end))
    }

    pub fn before_cursor(&self) -> Outcome<String> {
        let before = self.asks_before()?;
        before.ok_or_else(|| "nobody answers the keyboard".into())
    }

    /// Waits until the app has done all of the above.
    pub fn waits(&self) -> Outcome {
        let answers = android(|env| {
            let before = self.0.get_text_before_cursor(env, 1, 0)?;
            Ok(!before.is_null())
        })?;
        answers
            .then_some(())
            .ok_or_else(|| "nobody answers the keyboard".into())
    }

    /// Nothing if nobody answered, which isn't the same as a cursor at the start.
    fn asks_before(&self) -> Outcome<Option<String>> {
        android(|env| {
            let before = self.0.get_text_before_cursor(env, 5000, 0)?;
            if before.is_null() {
                return Ok(None);
            }
            text(env, &before).map(Some)
        })
    }
}
