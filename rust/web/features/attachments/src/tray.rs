//! Uploading what someone has picked. The rules are in `aulora-client-files`.
use crate::{
    Arrived, Care, Fresh, Held, Picking, Tray,
    care::{Asked, Batch, refusal, unsure},
    clean::{Look, look},
    folder::{Begun, DROPPED, Stock, Whole},
    known, picture, size_text,
    sums::{self, Sums},
};
use aulora_api::{
    Code, Id,
    attachments::{Discard, Start, Variant},
};
use aulora_client_clean::REMOVE;
use aulora_client_files::{
    Trouble,
    upload::{Next, Piece, Record, State, Upload},
};
use aulora_web_client::Link;
use aulora_web_shell::{Shell, pause, piece};
use aulora_web_ui::{For, Show};
use futures_channel::oneshot;
use leptos::{prelude::*, task::spawn_local};
use std::{cell::RefCell, rc::Rc, time::Duration};
use web_sys::{Blob, File, HtmlInputElement};

pub const CHANGED: &str = "This file changed or went away while it was being sent, so nothing of it was \
                           kept. Choose it again.";

pub const FULL: &str =
    "The server takes only so many files at a time. This waits, and goes on by itself.";

/// When the server doesn't say how long to wait.
const LATER: u64 = 5_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Stand {
    Beginning,
    /// Bytes that the server has, and all of them.
    Going(u64, u64),
    /// It goes on by itself.
    Interrupted,
    /// So does this, once the server takes more: see [`FULL`].
    Full,
    /// All of it has arrived, and it is read once more: see [`Sums`].
    Checking,
    /// Only the person can decide about it.
    Asking,
    /// The same, together with others.
    Waiting,
    Here,
    Failed(String),
    /// See [`CHANGED`]. Another try would send what the browser knows of the old one, such as
    /// its size, so it has to be chosen again.
    Changed,
    /// Another try would end in the same way.
    Refused(&'static str),
}

#[derive(Clone)]
pub struct Row {
    pub number: u32,
    pub name: String,
    pub size: u64,
    pub about: String,
    pub care: Care,
    /// Counted: it is made in an effect, which would drop any other.
    pub stand: ArcRwSignal<Stand>,
}

/// Gets the ID once it has arrived, or why it can't.
type Told = oneshot::Sender<Result<Id, String>>;

/// For a file that is one of a folder.
pub struct Behalf {
    /// The folder's own.
    pub number: u32,
    pub told: Told,
    /// Hears that the server takes nothing for so many milliseconds, and whether that is
    /// because of its limit.
    pub waits: Box<dyn Fn(bool, u64)>,
}

struct Job {
    shell: Shell,
    tray: Tray,
    row: Row,
    /// What the tray holds for it: its own row, or that of its folder.
    whose: u32,
    /// Its folder, which hears how it ended in place of the tray.
    told: RefCell<Option<Told>>,
    /// What is sent, which needn't be the file as it was picked.
    body: Blob,
    small: Option<Blob>,
    sums: Sums,
    upload: RefCell<Upload>,
}

/// A file as it was picked.
#[derive(Clone)]
struct Picked {
    file: File,
    /// Whether the person wants it as it is, although it can say where it was
    /// taken. `None` before they were asked.
    as_it_is: Option<bool>,
}

/// Something for each row, by its number. There are few rows, and a `BTreeMap` for each of
/// these is several times as large in the file that people load.
pub struct ByRow<T>(Vec<(u32, T)>);

impl<T> Default for ByRow<T> {
    fn default() -> Self {
        Self(vec![])
    }
}

impl<T> ByRow<T> {
    /// In place of what was there.
    pub fn put(&mut self, row: u32, value: T) {
        self.take(row);
        self.0.push((row, value));
    }

    pub fn take(&mut self, row: u32) -> Option<T> {
        let at = self.0.iter().position(|(own, _)| *own == row)?;
        Some(self.0.swap_remove(at).1)
    }

    fn get_mut(&mut self, row: u32) -> Option<&mut T> {
        let own = self.0.iter_mut().find(|(own, _)| *own == row);
        own.map(|(_, value)| value)
    }

    fn keep(&mut self, rows: &[u32]) {
        self.0.retain(|(own, _)| rows.contains(own));
    }
}

/// What belongs to one tray. Everything is by the number of its row.
#[derive(Clone, Copy)]
pub struct Desk {
    pub shell: Shell,
    pub tray: Tray,
    /// Numbers the rows and what was picked together.
    last: StoredValue<u32>,
    /// Whole folders by their numbers, what was picked with each, and their files that aren't
    /// there yet. Another part has the rest of it.
    folders: RwSignal<Vec<u32>>,
    pub wholes: StoredValue<ByRow<Whole>, LocalStorage>,
    pub stocks: StoredValue<ByRow<Stock>, LocalStorage>,
    files: StoredValue<ByRow<Picked>, LocalStorage>,
    /// Each waits for an answer, whether to take it as it is. Without a sender
    /// there is none to come.
    questions: StoredValue<ByRow<oneshot::Sender<bool>>, LocalStorage>,
    asked: RwSignal<Vec<Asked>>,
    rows: RwSignal<Vec<Row>>,
    jobs: StoredValue<ByRow<Rc<Job>>, LocalStorage>,
}

/// Draws the tray that is in the context. What comes into it is uploaded from the first
/// time on, wherever it is drawn after that.
pub fn draw(shell: Shell) -> AnyView {
    let Some(tray) = use_context::<Tray>() else {
        return ().into_any();
    };
    let desk = tray.desk.get_value().unwrap_or_else(|| {
        let desk = tray.within(|| work(shell, tray));
        tray.desk.set_value(Some(desk));
        desk
    });
    show(desk)
}

/// Uploads what comes into the tray.
fn work(shell: Shell, tray: Tray) -> Desk {
    let rows = RwSignal::new(Vec::<Row>::new());
    let desk = Desk {
        shell,
        tray,
        last: StoredValue::new(0),
        folders: RwSignal::new(vec![]),
        wholes: StoredValue::new_local(ByRow::default()),
        stocks: StoredValue::new_local(ByRow::default()),
        files: StoredValue::new_local(ByRow::default()),
        questions: StoredValue::new_local(ByRow::default()),
        asked: RwSignal::new(vec![]),
        rows,
        jobs: StoredValue::new_local(ByRow::default()),
    };
    let Desk {
        files,
        questions,
        asked,
        jobs,
        folders,
        wholes,
        stocks,
        ..
    } = desk;
    Effect::new(move |_| {
        tray.news.track();
        let picked = tray.picked.try_update_value(std::mem::take);
        tray.problem.set(None);
        let mut whole = vec![];
        let mut dropped = false;
        let single = |one| match one {
            Picking::File(file) => Some(file),
            Picking::Folder(folder) => {
                whole.push(folder);
                None
            }
            Picking::Dropped => {
                dropped = true;
                None
            }
        };
        let picked = picked.unwrap_or_default().into_iter().filter_map(single);
        let picked: Vec<Fresh> = picked.collect();
        for folder in whole {
            let number = desk.number();
            tray.hold(number);
            wholes.update_value(|all| all.put(number, folder));
            folders.update(|folders| folders.push(number));
        }
        if dropped {
            tray.problem.set(Some(DROPPED.into()));
        }
        // Where only one fits, the next one takes the place of one that failed.
        if tray.most == 1 && !picked.is_empty() {
            tray.held.update(|held| held.retain(|one| !one.failed));
        }
        let count = move || tray.held.with_untracked(Vec::len) + tray.there.get_value();
        let room = tray.most.saturating_sub(count());
        let batch = Batch::new(desk.number(), picked.len().min(room));
        for Fresh { file, about, care } in picked {
            if count() >= tray.most {
                let most = tray.most;
                tray.problem.set(Some(if most == 1 {
                    "Only one file can be here.".into()
                } else {
                    format!("At most {most} files can be here.")
                }));
                break;
            }
            let row = Row {
                number: desk.number(),
                name: file.name(),
                size: file.size() as u64,
                about,
                care,
                stand: ArcRwSignal::new(Stand::Beginning),
            };
            tray.hold(row.number);
            files.update_value(|files| {
                let as_it_is = None;
                files.put(row.number, Picked { file, as_it_is });
            });
            rows.update(|rows| rows.push(row.clone()));
            spawn_local(begin(desk, row, batch.clone()));
        }
    });
    // A message has taken them.
    Effect::new(move |_| {
        let held: Vec<u32> = tray
            .held
            .with(|held| held.iter().map(|one| one.number).collect());
        jobs.update_value(|jobs| jobs.0.retain(|(_, job)| held.contains(&job.whose)));
        wholes.update_value(|wholes| wholes.keep(&held));
        stocks.update_value(|stocks| stocks.keep(&held));
        let gone = |number: &u32| !held.contains(number);
        if folders.with_untracked(|folders| folders.iter().any(gone)) {
            folders.update(|folders| folders.retain(|one| !gone(one)));
        }
        files.update_value(|files| files.keep(&held));
        questions.update_value(|all| all.keep(&held));
        // Nothing is left to answer if all of them were removed.
        let over = |one: &Asked| one.rows.iter().all(|row| !held.contains(row));
        if asked.with_untracked(|asked| asked.iter().any(over)) {
            asked.update(|asked| asked.retain(|one| !over(one)));
        }
        rows.update(|rows| rows.retain(|row| held.contains(&row.number)));
    });
    let link = shell.link();
    Effect::new(move |_| {
        if link.get() == Link::Online {
            let all = jobs.with_value(|jobs| {
                let jobs = jobs.0.iter().map(|(_, job)| job.clone());
                jobs.collect::<Vec<Rc<Job>>>()
            });
            for job in all {
                job.upload.borrow_mut().go_on();
                job.pump();
            }
        }
    });
    on_cleanup(move || {
        let left = jobs.try_update_value(std::mem::take).unwrap_or_default();
        // A message can have taken those that have arrived. If not, the server
        // clears them after a while.
        for (_, job) in left.0 {
            if *job.upload.borrow().state() != State::Done {
                job.give_up();
            }
        }
    });
    desk
}

fn show(desk: Desk) -> AnyView {
    let Desk {
        shell,
        tray,
        asked,
        rows,
        folders,
        ..
    } = desk;
    let remove = move |number: u32| desk.remove(number);
    let again = move |row: Row| {
        tray.mark(row.number, None, false);
        row.stand.set(Stand::Beginning);
        let batch = Batch::new(desk.number(), 1);
        spawn_local(begin(desk, row, batch));
    };
    // It goes where the first one was meant to go.
    let replace = move |row: Row, file: File| {
        desk.remove(row.number);
        tray.put(Picking::File(Fresh {
            file,
            about: row.about,
            care: row.care,
        }));
    };
    let line = move |row: Row| {
        let (stand, number) = (RwSignal::from(row.stand.clone()), row.number);
        let (name, size) = (row.name.clone(), row.size);
        let label = format!("Remove {name}");
        let choice = StoredValue::new(format!("Choose {name} again"));
        let question = StoredValue::new(name.clone());
        let (warning, allow) = unsure(row.care);
        let row = StoredValue::new(row);
        let failed = Memo::new(move |_| stand.with(|s| matches!(s, Stand::Failed(_))));
        let refused = Memo::new(move |_| stand.with(|s| matches!(s, Stand::Refused(_))));
        let changed = Memo::new(move |_| stand.with(|s| *s == Stand::Changed));
        let asks = Memo::new(move |_| stand.with(|s| *s == Stand::Asking));
        let text = move || match stand.get() {
            Stand::Beginning => "Starting…".to_owned(),
            Stand::Going(done, all) => {
                format!("{} of {}", size_text(done), size_text(all))
            }
            Stand::Interrupted => "Interrupted. It goes on by itself.".into(),
            Stand::Full => FULL.into(),
            Stand::Checking => "Looking whether the file is still the same…".into(),
            Stand::Changed => CHANGED.into(),
            Stand::Asking | Stand::Waiting => "Waits for your answer".into(),
            Stand::Here => "Ready".into(),
            Stand::Failed(why) => why,
            Stand::Refused(why) => why.into(),
        };
        let part = move || match stand.get() {
            Stand::Going(done, all) => done as f64 / all.max(1) as f64,
            Stand::Here | Stand::Checking => 1.,
            _ => 0.,
        };
        view! {
            <li class="file">
                <span class="file-name">{name.clone()}</span>
                <span class="hint">{size_text(size)}</span>
                <progress aria-label=name max="1" prop:value=part></progress>
                <span class="hint" class:problem=move || failed.get() || refused.get() || changed.get()>
                    {text}
                </span>
                <Show when=move || failed.get()>
                    <button class="link" type="button" on:click=move |_| again(row.get_value())>
                        "Try again"
                    </button>
                </Show>
                <Show when=move || changed.get()>
                    <label class="button pick">
                        <span>"Choose it again"</span>
                        <input
                            type="file"
                            aria-label=choice.get_value()
                            on:change=move |event| {
                                let field: HtmlInputElement = event_target(&event);
                                let file = field.files().and_then(|files| files.get(0));
                                if let Some(file) = file {
                                    replace(row.get_value(), file);
                                }
                            }
                        />
                    </label>
                </Show>
                <Show when=move || !asks.get()>
                    <button
                        class="link"
                        type="button"
                        aria-label=label.clone()
                        on:click=move |_| remove(number)
                    >
                        "Remove"
                    </button>
                </Show>
                <Show when=move || asks.get()>
                    <div
                        class="question"
                        role="group"
                        tabindex="-1"
                        aria-label=question.with_value(|name| format!("Question about {name}"))
                        on:keydown=move |event| {
                            if event.key() == "Escape" && let Some(leave) = tray.leave.get_value() {
                                event.prevent_default();
                                leave.run(());
                            }
                        }
                    >
                        <p>{warning.clone()}</p>
                        <div class="actions">
                            <button class="button" type="button" on:click=move |_| desk.answer(&[number], true)>
                                {allow}
                            </button>
                            <button class="button" type="button" on:click=move |_| remove(number)>
                                {REMOVE}
                            </button>
                        </div>
                    </div>
                </Show>
            </li>
        }
    };
    let together = move |one: Asked| {
        let rows = StoredValue::new(one.rows);
        let answer = move |as_it_is: bool| {
            asked.update(|asked| asked.retain(|own| own.number != one.number));
            rows.with_value(|rows| desk.answer(rows, as_it_is));
        };
        view! {
            <div class="question" role="group" tabindex="-1" aria-label="Question about the files">
                <p>{one.text}</p>
                <div class="actions">
                    <button class="button" type="button" on:click=move |_| answer(false)>
                        {one.clean}
                    </button>
                    <button class="button" type="button" on:click=move |_| answer(true)>
                        {one.as_it_is}
                    </button>
                </div>
            </div>
        }
    };
    let folder = move |number: u32| {
        provide_context(Begun { desk, number });
        piece(shell, known().parts.folder, "file")
    };
    view! {
        <For each=move || asked.get() key=|one| one.number children=together />
        <Show when=move || folders.with(|folders| !folders.is_empty())>
            <div class="tray">
                <For each=move || folders.get() key=|number| *number children=folder />
            </div>
        </Show>
        <Show when=move || rows.with(|rows| !rows.is_empty())>
            <ul role="list" class="tray" id=tray.list.get_value() aria-label="Files to send">
                <For each=move || rows.get() key=|row| row.number children=line />
            </ul>
        </Show>
        <p class="problem" role="alert">
            {move || tray.problem.get()}
        </p>
    }
    .into_any()
}

/// Cleans the file and opens the upload. From then on [`Job`] goes on with it.
/// `batch` hears about it once, whatever comes of it.
async fn begin(desk: Desk, row: Row, batch: Rc<Batch>) {
    let Desk { shell, tray, .. } = desk;
    let fail = |why: String| {
        row.stand.set(Stand::Failed(why));
        tray.mark(row.number, None, true);
    };
    let picked = desk
        .files
        .try_update_value(|files| files.get_mut(row.number).cloned());
    let Some(Picked { file, as_it_is }) = picked.flatten() else {
        return;
    };
    if !readable(&file).await {
        batch.looked(desk, row.number, None);
        fail("This can't be read. A folder can't be attached.".into());
        return;
    }
    // Every file enters here, picked, dropped or pasted. Everything below is
    // about what is left of it.
    let found = if row.care == Care::Keep {
        Look::Nothing
    } else {
        look(&file).await
    };
    if row.care == Care::Picture {
        let size = match &found {
            Look::Cleaned(body, ..) => body.size(),
            _ => file.size(),
        };
        if let Some(why) = refusal(&found, &file.type_(), size) {
            row.stand.set(Stand::Refused(why));
            shell.say(why);
            tray.mark(row.number, None, true);
            return;
        }
    }
    let answer = match (&found, as_it_is, row.care) {
        // It doesn't matter for these.
        (Look::Nothing, ..) | (Look::Cleaned(..), _, Care::Clean | Care::Picture) => Some(false),
        (Look::Cleaned(..), Some(answer), _) | (Look::Unsure, Some(answer @ true), _) => {
            Some(answer)
        }
        (Look::Unsure, ..) => {
            batch.looked(desk, row.number, None);
            desk.wait(&row, Stand::Asking).await
        }
        (Look::Cleaned(..), None, _) => {
            let answer = desk.wait(&row, Stand::Beginning);
            batch.looked(desk, row.number, Some(&found));
            answer.await
        }
    };
    if matches!(found, Look::Nothing) {
        batch.looked(desk, row.number, Some(&found));
    }
    let body = match (found, answer) {
        (_, None) => return,
        (Look::Cleaned(body, ..), Some(false)) => body,
        // There is nothing in it, or the person has said so.
        (Look::Nothing, _) | (_, Some(true)) => file.clone().into(),
        (Look::Unsure, Some(false)) => return,
    };
    if let Err(why) = upload(desk, &row, &file, body, None).await {
        fail(why);
    }
}

/// Opens the upload of what is left of a file. From then on [`Job`] goes on with it. One of a
/// folder comes with it and with what hears how it ended. While the server takes no more, it
/// waits by itself, as long as somebody still wants it.
pub async fn upload(
    desk: Desk,
    row: &Row,
    file: &File,
    body: Blob,
    folder: Option<Behalf>,
) -> Result<(), String> {
    let Desk {
        shell, tray, jobs, ..
    } = desk;
    let whose = folder.as_ref().map_or(row.number, |folder| folder.number);
    let picture = picture::read(&body, &file.type_()).await;
    let Some(place) = tray.place.try_get_value() else {
        return Ok(());
    };
    let kind = file.type_();
    let small = picture.as_ref().and_then(|picture| picture.small.clone());
    let start = Start {
        place,
        name: row.name.clone(),
        mime: if kind.is_empty() {
            "application/octet-stream".into()
        } else {
            kind
        },
        size: body.size() as u64,
        dimensions: picture.map(|p| format!("{}x{}", p.width, p.height)),
        blurhash: None,
        thumbnail_size: small.as_ref().map(|small| small.size() as u64),
    };
    let started = loop {
        let failure = match shell.live().run(&start).await {
            Ok(started) => break started,
            Err(failure) => failure,
        };
        let is_full = failure.code == Code::RateLimited;
        // Nobody presses a button for each file of a folder, so that one waits for more.
        let wait = match Trouble::of(Some(&failure)) {
            Trouble::Later(wait) if is_full || folder.is_some() => wait.unwrap_or(LATER),
            Trouble::Epoch | Trouble::SignIn if folder.is_some() => LATER,
            _ => return Err(failure.message),
        };
        let wait = wait.max(1_000);
        match &folder {
            Some(folder) => (folder.waits)(is_full, wait),
            None => row.stand.set(Stand::Full),
        }
        pause(Duration::from_millis(wait)).await;
        if !desk.holds(whose) {
            return Ok(());
        }
    };
    let record = Record::new(&start, &started, Some(file.last_modified() as i64));
    let job = Rc::new(Job {
        shell,
        tray,
        row: row.clone(),
        whose,
        told: RefCell::new(folder.map(|folder| folder.told)),
        body,
        small,
        sums: Sums::default(),
        upload: RefCell::new(Upload::new(record)),
    });
    // It can have been removed, or its view can be gone.
    if !desk.holds(whose) {
        job.give_up();
        return Ok(());
    }
    jobs.try_update_value(|jobs| jobs.put(row.number, job.clone()));
    job.pump();
    Ok(())
}

/// Whether the browser still has it. It hasn't once the file has changed on the disk.
pub async fn readable(file: &Blob) -> bool {
    let Ok(first) = file.slice_with_f64_and_f64(0., 1.) else {
        return false;
    };
    sums::read(&first).await.is_some()
}

impl Desk {
    /// One that nothing else here has.
    pub fn number(self) -> u32 {
        let next = self.last.try_update_value(|last| {
            *last += 1;
            *last
        });
        next.unwrap_or_default()
    }

    /// What is left of a folder, while it is in the tray.
    pub fn stock<T>(self, folder: u32, take: impl FnOnce(&mut Stock) -> T) -> Option<T> {
        let own = |all: &mut ByRow<Stock>| all.get_mut(folder).map(take);
        self.stocks.try_update_value(own).flatten()
    }

    /// Its upload is over.
    pub fn forget(self, row: u32) {
        self.jobs.try_update_value(|jobs| jobs.take(row));
    }

    /// Takes a file or a whole folder out of the tray, and gives up what is on its way.
    pub fn remove(self, number: u32) {
        let own = self.jobs.with_value(|jobs| {
            let own = jobs.0.iter().filter(|(_, job)| job.whose == number);
            own.map(|(_, job)| job.clone()).collect::<Vec<Rc<Job>>>()
        });
        for job in own {
            job.give_up();
        }
        let held = self.tray.held;
        held.update(|held| held.retain(|one| one.number != number));
    }

    pub fn holds(self, row: u32) -> bool {
        let held = |held: &Vec<Held>| held.iter().any(|one| one.number == row);
        self.tray.held.try_with_untracked(held) == Some(true)
    }

    /// Shows a question about several files.
    pub fn ask(self, asked: Asked) {
        for row in &asked.rows {
            self.tray.asks(*row, true);
        }
        self.stand(&asked.rows, Stand::Waiting);
        self.shell.say(asked.text.clone());
        self.asked.try_update(|all| all.push(asked));
    }

    /// Lets these files go on.
    pub fn answer(self, rows: &[u32], as_it_is: bool) {
        for row in rows {
            let waiting = self.questions.try_update_value(|all| all.take(*row));
            if let Some(waiting) = waiting.flatten() {
                let _ = waiting.send(as_it_is);
            }
        }
    }

    fn stand(self, rows: &[u32], stand: Stand) {
        self.rows.try_with_untracked(|all| {
            for row in all.iter().filter(|row| rows.contains(&row.number)) {
                row.stand.set(stand.clone());
            }
        });
    }

    /// For the answer to a question. It is over if what was asked about is removed.
    pub fn listen(self, number: u32) -> oneshot::Receiver<bool> {
        let (sender, answer) = oneshot::channel();
        self.questions.try_update_value(|all| {
            all.put(number, sender);
        });
        answer
    }

    /// Whether to take this file as it is, as soon as somebody has said so.
    /// `None` if it was removed, or if its view is gone. It is waited for from
    /// the call on, and not only once something awaits it.
    fn wait(self, row: &Row, stand: Stand) -> impl Future<Output = Option<bool>> + use<> {
        let (number, own) = (row.number, row.stand.clone());
        let answer = self.listen(number);
        if stand == Stand::Asking {
            self.tray.asks(number, true);
            own.set(stand);
        }
        async move {
            let answer = answer.await.ok()?;
            self.files.try_update_value(|files| {
                if let Some(own) = files.get_mut(number) {
                    own.as_it_is = Some(answer);
                }
            });
            self.tray.asks(number, false);
            own.set(Stand::Beginning);
            Some(answer)
        }
    }
}

impl Tray {
    /// There is one more, and it hasn't arrived.
    fn hold(&self, number: u32) {
        self.held.update(|held| {
            held.push(Held {
                number,
                done: None,
                failed: false,
                asks: false,
            });
        });
    }

    pub fn asks(&self, number: u32, asks: bool) {
        self.held.try_update(|held| {
            if let Some(own) = held.iter_mut().find(|own| own.number == number) {
                own.asks = asks;
            }
        });
    }

    pub fn mark(&self, number: u32, done: Option<Id>, failed: bool) {
        self.held.try_update(|held| {
            if let Some(own) = held.iter_mut().find(|own| own.number == number) {
                own.done = done;
                own.failed = failed;
            }
        });
    }

    fn arrived(&self, row: &Row, id: Id) {
        if self.held.is_disposed() {
            return;
        }
        let Some(each) = self.each else {
            self.mark(row.number, Some(id), false);
            return;
        };
        let there = self.held.try_update(|held| {
            let before = held.len();
            held.retain(|one| one.number != row.number);
            held.len() < before
        });
        if there == Some(true) {
            each.run(Arrived {
                id,
                name: row.name.clone(),
                about: row.about.clone(),
                care: row.care,
                made: None,
            });
        }
    }
}

impl Job {
    /// Sends what is due. Each answer calls it again.
    fn pump(self: &Rc<Self>) {
        let clock = || self.shell.live().clock();
        loop {
            let next = self.upload.borrow_mut().next(clock());
            let Some(next) = next else { break };
            let job = self.clone();
            spawn_local(async move {
                job.carry(next).await;
                job.pump();
            });
        }
        self.tell();
        let state = self.upload.borrow().state().clone();
        if let State::Waiting(until) = state {
            let job = self.clone();
            let wait = Duration::from_millis(until.saturating_sub(clock()) + 10);
            set_timeout(move || job.pump(), wait);
        }
    }

    async fn carry(&self, next: Next) {
        let live = self.shell.live();
        let failed = |piece, trouble| {
            self.upload
                .borrow_mut()
                .failed(piece, trouble, live.clock());
        };
        match next {
            Next::Ask(question) => match self.shell.http().ask(&question).await {
                Ok(found) => self.upload.borrow_mut().progress(&found),
                Err(failure) => failed(None, Trouble::of(Some(&failure))),
            },
            Next::Send(part) => {
                let whole: Option<&Blob> = match part.piece.variant {
                    Variant::Original => Some(&self.body),
                    Variant::Thumbnail => self.small.as_ref(),
                };
                let _room = sums::room().await;
                // Somebody can have removed it while it waited for its turn.
                if matches!(
                    self.upload.borrow().state(),
                    State::Gone | State::Refused(_)
                ) {
                    return;
                }
                let read = match whole {
                    Some(whole) => sums::part(whole, &part.bytes).await,
                    None => None,
                };
                // The small picture is no file.
                let is_file = part.piece.variant == Variant::Original;
                let bytes = read.and_then(|(bytes, sum)| {
                    let same = !is_file || self.sums.note(&part.bytes, sum);
                    same.then(|| sums::from_memory(&bytes)).flatten()
                });
                let Some(bytes) = bytes else {
                    return self.changed(Some(part.piece));
                };
                match self.shell.http().put(&part.path, &bytes).await {
                    Ok(()) => self.upload.borrow_mut().arrived(part.piece),
                    Err(failure) => failed(Some(part.piece), Trouble::of(failure.as_ref())),
                }
            }
            Next::Finish(finish) => {
                self.row.stand.set(Stand::Checking);
                if !self.sums.hold(&self.body).await {
                    return self.changed(None);
                }
                // Somebody can have removed it meanwhile.
                if *self.upload.borrow().state() != State::Running {
                    return;
                }
                match live.run(&finish).await {
                    Ok(_) => self.upload.borrow_mut().finished(),
                    Err(failure) => failed(None, Trouble::of(Some(&failure))),
                }
            }
        }
    }

    /// The file isn't the one any more that was picked. Nothing of it stays on the server.
    fn changed(&self, piece: Option<Piece>) {
        let now = self.shell.live().clock();
        let trouble = Trouble::Refused(CHANGED.into());
        let mut upload = self.upload.borrow_mut();
        let first = !matches!(upload.state(), State::Gone | State::Refused(_));
        upload.failed(piece, trouble, now);
        drop(upload);
        if first {
            self.discard();
        }
    }

    /// Shows how it stands.
    fn tell(&self) {
        let upload = self.upload.borrow();
        let (done, all) = upload.bytes();
        let stand = match upload.state() {
            State::Running => Stand::Going(done, all),
            State::Waiting(_) | State::Paused | State::SignIn => Stand::Interrupted,
            State::Done => Stand::Here,
            State::Gone => Stand::Failed("This upload has ended. Try again.".into()),
            State::Refused(why) if why == CHANGED => Stand::Changed,
            State::Refused(why) => Stand::Failed(why.clone()),
        };
        let id = upload.record().id.clone();
        drop(upload);
        if self.row.stand.with_untracked(|before| *before == stand) {
            return;
        }
        self.row.stand.set(stand.clone());
        match stand {
            Stand::Here => self.end(Ok(id)),
            Stand::Failed(why) => self.end(Err(why)),
            Stand::Changed => self.end(Err(CHANGED.into())),
            _ => {}
        }
    }

    fn end(&self, how: Result<Id, String>) {
        if let Some(told) = self.told.take() {
            let _ = told.send(how);
            return;
        }
        match how {
            Ok(id) => self.tray.arrived(&self.row, id),
            Err(_) => self.tray.mark(self.row.number, None, true),
        }
    }

    /// Nobody wants it any more, whether it has arrived or not.
    fn give_up(&self) {
        self.upload.borrow_mut().cancel();
        self.discard();
    }

    fn discard(&self) {
        let id = self.upload.borrow().record().id.clone();
        let live = self.shell.live();
        spawn_local(async move {
            let _ = live.run(&Discard { id }).await;
        });
    }
}
