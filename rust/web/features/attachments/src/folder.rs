//! A whole folder on its way: one question about all of it, two files at once, and one line
//! that says how far it is. Which files the server takes and what they are called is decided
//! in `aulora-client-files`.
use crate::{
    Arrived, Care, Fresh, Picking, Tray,
    care::Asked,
    clean::{Look, look},
    size_text,
    tray::{Behalf, CHANGED, Desk, FULL, Row, Stand, readable, upload},
};
use aulora_client_clean::{Doing, Kind, Tells, question};
use aulora_client_files::making;
use aulora_web_client::Link;
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::Show;
use futures_channel::oneshot;
use js_sys::Reflect;
use leptos::{prelude::*, task::spawn_local};
use std::time::Duration;
use web_sys::{Blob, DragEvent, File, HtmlInputElement};

/// So many files are on their way at once.
const AT_ONCE: usize = 2;
/// So that a wrong click on a whole disk ends soon.
const MOST: usize = 2_000;
const TOO_MANY: &str = "Only the first 2,000 files of this folder were added.";
const NOTHING: &str = "There is no file in it that can be added.";
const UNSURE: &str = "Aulora can't tell whether this says where it was taken. Try again once \
                      fewer files wait for your answer.";
pub const DROPPED: &str =
    "A folder can't be dropped here. Press “Add a folder” and choose it there.";
const AWAY: &str = "The server doesn't answer. This waits, and goes on by itself.";
/// How long the line goes on saying so, in milliseconds. It would flicker if each file waits.
const SAID: u64 = 3_000;
/// In place of [`CHANGED`], because the file has no line of its own here.
const MEANWHILE: &str =
    "It changed or went away while the folder was being sent. Add it once more by itself.";
const LOST: &str = "It couldn't be added. Try again.";
/// A property that only some browsers have.
const WHOLE: &str = "webkitdirectory";

/// A folder as somebody has just picked it, with everything that is in it.
pub struct Whole {
    files: Vec<File>,
    about: String,
    care: Care,
}

/// One that is in the tray now. The part finds it in the context.
#[derive(Clone, Copy)]
pub struct Begun {
    pub desk: Desk,
    pub number: u32,
}

/// The folder's name, and each of its files with the name that it gets. What the server takes
/// no file of is left out, and so is what is hidden. Also whether there are more than [`MOST`].
fn gather(files: Vec<File>) -> (String, Vec<(File, String)>, bool) {
    let mut found = vec![];
    let mut whole = String::new();
    for file in files {
        let path = Reflect::get(&file, &"webkitRelativePath".into()).ok();
        let path = path.and_then(|path| path.as_string()).unwrap_or_default();
        let hidden = path.split('/').skip(1).any(|part| part.starts_with('.'));
        if hidden || making::format(&file.name(), &file.type_()).is_none() {
            continue;
        }
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        if whole.is_empty() {
            whole = folder.split('/').next().unwrap_or_default().to_owned();
        }
        found.push((folder.to_owned(), file.name(), file));
    }
    // What lies further up comes first, and keeps its name if two are called the same.
    found.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let cut = found.len() > MOST;
    found.truncate(MOST);
    let within = |folder: &str| folder.rsplit('/').next().unwrap_or_default().to_owned();
    let named: Vec<(String, String)> = found
        .iter()
        .map(|(folder, name, _)| (name.clone(), within(folder)))
        .collect();
    let names = making::apart(&named);
    let files = found.into_iter().map(|(.., file)| file).zip(names);
    (whole, files.collect(), cut)
}

/// Opens the dialog of the browser for a whole folder. Nothing where the browser can't.
#[component]
pub fn PickFolder(tray: Tray) -> impl IntoView {
    let field = document().create_element("input").ok();
    let can = field.is_some_and(|field| Reflect::has(&field, &WHOLE.into()) == Ok(true));
    can.then(|| {
        view! {
            <label class="button pick">
                <span>"Add a folder"</span>
                <input
                    type="file"
                    prop:webkitdirectory=true
                    on:click=move |_| tray.pressed.set_value(Some(tray.about.get_value()))
                    on:change=move |event| {
                        let field: HtmlInputElement = event_target(&event);
                        if let Some(files) = field.files() {
                            let pressed = tray.pressed.try_update_value(Option::take).flatten();
                            let files = (0..files.length()).filter_map(|at| files.get(at));
                            tray.put(Picking::Folder(Whole {
                                files: files.collect(),
                                about: pressed.unwrap_or_else(|| tray.about.get_value()),
                                care: tray.care.get_value(),
                            }));
                        }
                        field.set_value("");
                    }
                />
            </label>
        }
    })
}

/// For `on:drop` where [`PickFolder`] is. A folder comes as if it were a file that can't be
/// read, so it is left out, and the page says how to add it.
pub fn drop_files(tray: Tray, event: &DragEvent) {
    let Some(data) = event.data_transfer() else {
        return;
    };
    let items = data.items();
    for item in (0..items.length()).filter_map(|at| items.get(at)) {
        if item.kind() != "file" {
            continue;
        }
        event.prevent_default();
        let entry = item.webkit_get_as_entry().ok().flatten();
        if entry.is_some_and(|entry| entry.is_directory()) {
            tray.put(Picking::Dropped);
        } else if let Some(file) = item.get_as_file().ok().flatten() {
            tray.put(Picking::File(Fresh {
                file,
                about: tray.about.get_value(),
                care: tray.care.get_value(),
            }));
        }
    }
}

/// One of its files.
struct One {
    file: File,
    name: String,
    /// What leaves in place of it.
    clean: Option<Blob>,
    /// It was looked at, and the person has said what they want.
    settled: bool,
    /// It isn't the one any more that was picked, so it can't be sent from here.
    changed: bool,
}

/// The files of one folder that aren't there yet.
pub struct Stock {
    /// The next one is the last of them.
    waiting: Vec<One>,
    failed: Vec<One>,
    /// How many of [`carry`] are at it.
    busy: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Looking,
    Asking,
    Going,
    /// Nothing is on its way any more, and some couldn't be added.
    Over,
}

struct State {
    stage: Stage,
    files: usize,
    done: usize,
    /// All of these has arrived, and the server makes files of them. They come in any case.
    making: usize,
    /// Which ones, and why.
    failed: Vec<(String, String)>,
    /// Bytes of those that are there, and of all.
    sent: u64,
    size: u64,
}

/// What the page shows of one.
#[derive(Clone)]
struct Folder {
    /// Also of what the tray holds for it.
    number: u32,
    name: String,
    about: String,
    care: Care,
    /// Counted, like that of a row.
    state: ArcRwSignal<State>,
    /// The files that are on their way.
    going: ArcRwSignal<Vec<Row>>,
    /// How often it had to wait, and why it does now.
    waits: ArcRwSignal<(u32, Option<&'static str>)>,
}

/// Begins with the folder that is in the context, and draws its line.
pub fn draw(_: Shell) -> AnyView {
    let Some(Begun { desk, number }) = use_context() else {
        return ().into_any();
    };
    let whole = desk.wholes.try_update_value(|all| all.take(number));
    let Some(Whole { files, about, care }) = whole.flatten() else {
        return ().into_any();
    };
    let (name, files, cut) = gather(files);
    if files.is_empty() || cut {
        let problem = if cut { TOO_MANY } else { NOTHING };
        desk.tray.problem.set(Some(problem.into()));
    }
    if files.is_empty() {
        desk.remove(number);
        return ().into_any();
    }
    let folder = Folder {
        number,
        name,
        about,
        care,
        state: ArcRwSignal::new(State {
            stage: Stage::Looking,
            files: files.len(),
            done: 0,
            making: 0,
            failed: vec![],
            sent: 0,
            size: 0,
        }),
        going: ArcRwSignal::new(vec![]),
        waits: ArcRwSignal::new((0, None)),
    };
    let files = files.into_iter().map(|(file, name)| One {
        file,
        name,
        clean: None,
        settled: false,
        changed: false,
    });
    spawn_local(begin(desk, folder.clone(), files.collect()));
    folder.line(desk)
}

/// Looks at all of them, asks once, and sends them.
async fn begin(desk: Desk, folder: Folder, files: Vec<One>) {
    let (tray, number) = (desk.tray, folder.number);
    let mut seen = vec![];
    let mut ready = vec![];
    let mut unsure = vec![];
    for mut one in files {
        if !desk.holds(number) {
            return;
        }
        if folder.care != Care::Keep && !one.settled {
            match look(&one.file).await {
                Look::Nothing => seen.push((Kind::Rare, Tells::default())),
                Look::Cleaned(clean, kind, tells) => {
                    seen.push((kind, tells));
                    one.clean = Some(clean);
                }
                Look::Unsure => {
                    unsure.push(one);
                    continue;
                }
            }
        }
        ready.push(one);
    }
    if !desk.holds(number) {
        return;
    }
    // Each of these is asked about by itself, as if it had been picked alone.
    let room = tray.most.saturating_sub(tray.held.with_untracked(Vec::len));
    let late = unsure.split_off(room.min(unsure.len()));
    for One { file, .. } in unsure {
        tray.put(Picking::File(Fresh {
            file,
            about: folder.about.clone(),
            care: folder.care,
        }));
    }
    if folder.care == Care::Ask {
        let mut as_it_is = true;
        if let Some(asked) = question(&seen, Doing::Add) {
            let answer = desk.listen(number);
            folder.stage(Stage::Asking);
            desk.ask(Asked {
                number,
                rows: vec![number],
                text: asked.text,
                clean: asked.clean,
                as_it_is: asked.as_it_is,
            });
            let Ok(said) = answer.await else { return };
            tray.asks(number, false);
            as_it_is = said;
        }
        // Those from an earlier try have their answer.
        for one in ready.iter_mut().filter(|one| !one.settled && as_it_is) {
            one.clean = None;
        }
    }
    for one in &mut ready {
        one.settled = true;
    }
    folder.state.update(|state| {
        state.stage = Stage::Going;
        state.files = state.done + ready.len() + late.len();
        state.size = state.sent + ready.iter().chain(&late).map(One::size).sum::<u64>();
        let late = late.iter().map(|one| (one.name.clone(), UNSURE.into()));
        state.failed.extend(late);
    });
    ready.reverse();
    desk.stocks.try_update_value(|all| {
        let stock = Stock {
            waiting: ready,
            failed: late,
            busy: AT_ONCE,
        };
        all.put(number, stock);
    });
    for _ in 0..AT_ONCE {
        spawn_local(carry(desk, folder.clone()));
    }
}

/// Sends one after the other, until there is none left.
async fn carry(desk: Desk, folder: Folder) {
    let number = folder.number;
    let next = || {
        let next = |stock: &mut Stock| stock.waiting.pop();
        desk.stock(number, next).flatten()
    };
    while let Some(mut one) = next() {
        let end = send(desk, &folder, &one).await;
        if !desk.holds(number) {
            return;
        }
        folder.state.update(|state| match end {
            Ok(()) => {
                state.done += 1;
                state.sent += one.size();
            }
            Err(why) => {
                one.changed |= why == CHANGED;
                let why = match why.as_str() {
                    "" => LOST.into(),
                    CHANGED => MEANWHILE.into(),
                    _ => why,
                };
                state.failed.push((one.name.clone(), why));
                desk.stock(number, |stock| stock.failed.push(one));
            }
        });
    }
    let left = desk.stock(number, |stock| {
        stock.busy -= 1;
        stock.busy
    });
    if left == Some(0) {
        folder.end(desk);
    }
}

/// Until the server has made a file of it. If not, why, or nothing if nobody has said.
async fn send(desk: Desk, folder: &Folder, one: &One) -> Result<(), String> {
    let body = one.clean.clone();
    let body = body.unwrap_or_else(|| one.file.clone().into());
    if one.changed || !readable(&body).await {
        return Err(CHANGED.into());
    }
    let row = Row {
        number: desk.number(),
        name: one.name.clone(),
        size: one.size(),
        about: folder.about.clone(),
        care: folder.care,
        stand: ArcRwSignal::new(Stand::Beginning),
    };
    folder.going.update(|going| going.push(row.clone()));
    let end = arrive(desk, folder, one, &row, body).await;
    desk.forget(row.number);
    folder
        .going
        .update(|going| going.retain(|own| own.number != row.number));
    end
}

async fn arrive(
    desk: Desk,
    folder: &Folder,
    one: &One,
    row: &Row,
    body: Blob,
) -> Result<(), String> {
    let (told, end) = oneshot::channel();
    let waits = folder.clone();
    let behalf = Behalf {
        number: folder.number,
        told,
        waits: Box::new(move |full, milliseconds| waits.wait(desk, full, milliseconds)),
    };
    upload(desk, row, &one.file, body, Some(behalf)).await?;
    let id = end.await.unwrap_or_else(|_| Err(String::new()))?;
    // Whoever stops the folder now gives up no upload that the server is making a file of.
    desk.forget(row.number);
    // Somebody can have stopped it meanwhile, or left the page.
    let each = desk.tray.each.filter(|_| desk.holds(folder.number));
    let Some(each) = each else {
        return Err(String::new());
    };
    let (made, end) = oneshot::channel();
    each.run(Arrived {
        id,
        name: row.name.clone(),
        about: row.about.clone(),
        care: row.care,
        made: Some(made),
    });
    folder.state.update(|state| state.making += 1);
    let end = end.await.unwrap_or_else(|_| Err(String::new()));
    folder.state.update(|state| state.making -= 1);
    // Somebody has stopped the folder, and was told that this one comes. Without a reason they
    // have signed out, and the name is nothing for whoever comes next.
    if let Err(why) = &end
        && !why.is_empty()
        && !desk.holds(folder.number)
    {
        desk.shell.tell(format!("{}: {why}", row.name));
    }
    end
}

impl One {
    fn size(&self) -> u64 {
        self.file.size() as u64
    }
}

impl Folder {
    /// Ends what is on its way, and says what is there. The line goes, so nothing else does.
    fn stop(&self, desk: Desk) {
        let added = self.state.with_untracked(|state| {
            let there = state.stage != Stage::Over;
            there.then_some((state.done + state.making, state.files))
        });
        desk.remove(self.number);
        let name = &self.name;
        match added {
            Some((0, _)) => desk.shell.tell(format!("Nothing of {name} was added.")),
            Some((added, files)) => desk.shell.tell(format!(
                "{name}: {added} of {files} files were added, and the others weren't."
            )),
            // Its line has said it before.
            None => {}
        }
    }

    fn stage(&self, stage: Stage) {
        self.state.update(|state| state.stage = stage);
    }

    /// The server takes nothing more for so many milliseconds. `full` if that is its limit.
    fn wait(&self, desk: Desk, full: bool, milliseconds: u64) {
        let why = if full { FULL } else { AWAY };
        let own = self.waits.with_untracked(|(count, _)| count + 1);
        self.waits.set((own, Some(why)));
        if own == 1 {
            desk.shell.say(why);
        }
        let waits = self.waits.clone();
        spawn_local(async move {
            pause(Duration::from_millis(milliseconds + SAID)).await;
            if waits.with_untracked(|(count, _)| *count == own) {
                waits.set((own, None));
            }
        });
    }

    /// Why nothing moves, if it waits.
    fn waiting(&self, link: Signal<Link>) -> Option<&'static str> {
        if self.state.with(|state| state.stage != Stage::Going) {
            return None;
        }
        let stuck = |row: &Row| row.stand.with(|stand| *stand == Stand::Interrupted);
        let away = link.get() != Link::Online || self.going.with(|going| going.iter().any(stuck));
        away.then_some(AWAY)
            .or_else(|| self.waits.with(|(_, why)| *why))
    }

    fn end(&self, desk: Desk) {
        self.stage(Stage::Over);
        let state = &self.state;
        let (files, failed) = state.with_untracked(|state| (state.files, state.failed.len()));
        if failed > 0 {
            desk.tray.mark(self.number, None, true);
        } else {
            desk.remove(self.number);
        }
        // Each of them can wait for an answer of its own.
        if files > 0 {
            desk.shell.say(format!("{}: {}", self.name, self.words()));
        }
    }

    /// `3 of 12 files, 4.1 MB of 20 MB`.
    fn words(&self) -> String {
        let sent = self.sent();
        self.state.with(|state| match state.stage {
            Stage::Looking => "Looking at the files…".into(),
            Stage::Asking => "Waits for your answer".into(),
            Stage::Going => format!(
                "{} of {} files, {} of {}",
                state.done,
                state.files,
                size_text(sent),
                size_text(state.size),
            ),
            Stage::Over => format!("{} of {} files were added", state.done, state.files),
        })
    }

    /// Bytes that the server has.
    fn sent(&self) -> u64 {
        let of = |row: &Row| {
            row.stand.with(|stand| match stand {
                // With its small picture it can be more than the file itself.
                Stand::Going(done, _) => (*done).min(row.size),
                Stand::Here | Stand::Checking => row.size,
                _ => 0,
            })
        };
        let going: u64 = self.going.with(|going| going.iter().map(of).sum());
        going + self.state.with(|state| state.sent)
    }

    /// Its line in the tray.
    fn line(self, desk: Desk) -> AnyView {
        let number = self.number;
        let label = format!("Folder {}", self.name);
        let progress = label.clone();
        let name = StoredValue::new(self.name.clone());
        let folder = StoredValue::new(self.clone());
        let state = RwSignal::from(self.state.clone());
        let over = Memo::new(move |_| state.with(|state| state.stage == Stage::Over));
        let count = Memo::new(move |_| state.with(|state| state.failed.len()));
        let part = move || {
            let all = state.with(|state| state.size).max(1);
            folder.with_value(Folder::sent) as f64 / all as f64
        };
        let stop = move || if over.get() { "Remove" } else { "Stop" };
        let stops = move || {
            let what = if over.get() { "Remove" } else { "Stop adding" };
            name.with_value(|name| format!("{what} {name}"))
        };
        let again = move |_| {
            let stock = desk.stocks.try_update_value(|all| all.take(number));
            let Some(stock) = stock.flatten() else { return };
            desk.tray.mark(number, None, false);
            state.update(|state| {
                state.stage = Stage::Looking;
                state.failed.clear();
            });
            spawn_local(begin(desk, folder.get_value(), stock.failed));
        };
        let link = desk.shell.link();
        let waits = move || folder.with_value(|folder| folder.waiting(link));
        let failed = move || {
            let line = |(name, why): &(String, String)| {
                let line = format!("{name}: {why}");
                view! { <li>{line}</li> }
            };
            state.with(|state| state.failed.iter().map(line).collect_view())
        };
        view! {
            <div class="file" role="group" aria-label=label>
                <span class="file-name">{name.get_value()}</span>
                <progress aria-label=progress max="1" prop:value=part></progress>
                <span class="hint">{move || folder.with_value(Folder::words)}</span>
                <span class="hint">{waits}</span>
                <Show when=move || over.get()>
                    <button class="link" type="button" on:click=again>
                        "Try again"
                    </button>
                </Show>
                <button class="link" type="button" aria-label=stops on:click=move |_| folder.with_value(|folder| folder.stop(desk))>
                    {stop}
                </button>
                <Show when=move || count.get() != 0>
                    <details>
                        <summary>{move || format!("{} couldn't be added", count.get())}</summary>
                        <ul role="list">{failed}</ul>
                    </details>
                </Show>
            </div>
        }
        .into_any()
    }
}
