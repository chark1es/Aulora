//! Uploading what someone has picked. The rules are in `aulora-client-files`.
use crate::{Arrived, Held, Tray, clean::clean, picture, size_text};
use aulora_api::{
    Id,
    attachments::{Discard, Start, Variant},
};
use aulora_client_clean::{REMOVE, SEND, WARNING};
use aulora_client_files::{
    Trouble,
    upload::{Next, Record, State, Upload},
};
use aulora_web_client::Link;
use aulora_web_shell::Shell;
use aulora_web_ui::{For, Show};
use futures_channel::oneshot;
use leptos::{prelude::*, task::spawn_local};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Duration};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, File};

/// For a screen reader. On screen, the line that says it waits goes away.
const TAKEN_BACK: &str = "The message isn't sent. It is still in the field.";

#[derive(Clone, Debug, PartialEq)]
enum Stand {
    Beginning,
    /// Bytes that the server has, and all of them.
    Going(u64, u64),
    /// It goes on by itself.
    Interrupted,
    /// Only the person can decide about it.
    Asking,
    Here,
    Failed(String),
}

#[derive(Clone)]
struct Row {
    number: u32,
    name: String,
    size: u64,
    about: String,
    /// Counted: it is made in an effect, which would drop any other.
    stand: ArcRwSignal<Stand>,
}

struct Job {
    shell: Shell,
    tray: Tray,
    row: Row,
    /// What is sent, which needn't be the file as it was picked.
    body: Blob,
    small: Option<Blob>,
    upload: RefCell<Upload>,
}

/// A file as it was picked.
#[derive(Clone)]
struct Picked {
    file: File,
    /// The person wants to send it, although it can say where it was taken.
    allowed: bool,
}

/// What belongs to one tray. Everything is by the number of its row.
#[derive(Clone, Copy)]
struct Desk {
    shell: Shell,
    tray: Tray,
    files: StoredValue<BTreeMap<u32, Picked>, LocalStorage>,
    /// Each waits for an answer. Without a sender there is none to come.
    questions: StoredValue<BTreeMap<u32, oneshot::Sender<()>>, LocalStorage>,
    jobs: StoredValue<BTreeMap<u32, Rc<Job>>, LocalStorage>,
}

/// Draws the tray that is in the context, and uploads what comes into it.
pub fn draw(shell: Shell) -> AnyView {
    let Some(tray) = use_context::<Tray>() else {
        return ().into_any();
    };
    let rows = RwSignal::new(Vec::<Row>::new());
    let desk = Desk {
        shell,
        tray,
        files: StoredValue::new_local(BTreeMap::new()),
        questions: StoredValue::new_local(BTreeMap::new()),
        jobs: StoredValue::new_local(BTreeMap::new()),
    };
    let Desk {
        files,
        questions,
        jobs,
        ..
    } = desk;
    let last = StoredValue::new(0_u32);
    Effect::new(move |_| {
        tray.news.track();
        let picked = tray.picked.try_update_value(std::mem::take);
        tray.problem.set(None);
        for (file, about) in picked.unwrap_or_default() {
            if tray.held.with_untracked(Vec::len) >= tray.most {
                let most = tray.most;
                tray.problem
                    .set(Some(format!("At most {most} files can be here.")));
                break;
            }
            last.update_value(|last| *last += 1);
            let row = Row {
                number: last.get_value(),
                name: file.name(),
                size: file.size() as u64,
                about,
                stand: ArcRwSignal::new(Stand::Beginning),
            };
            tray.held.update(|held| {
                held.push(Held {
                    number: row.number,
                    done: None,
                    failed: false,
                    asks: false,
                });
            });
            files.update_value(|files| {
                let allowed = false;
                files.insert(row.number, Picked { file, allowed });
            });
            rows.update(|rows| rows.push(row.clone()));
            spawn_local(begin(desk, row));
        }
    });
    // A message has taken them.
    Effect::new(move |_| {
        let held: Vec<u32> = tray
            .held
            .with(|held| held.iter().map(|one| one.number).collect());
        jobs.update_value(|jobs| jobs.retain(|number, _| held.contains(number)));
        files.update_value(|files| files.retain(|number, _| held.contains(number)));
        questions.update_value(|all| all.retain(|number, _| held.contains(number)));
        rows.update(|rows| rows.retain(|row| held.contains(&row.number)));
    });
    let link = shell.link();
    Effect::new(move |_| {
        if link.get() == Link::Online {
            for job in jobs.with_value(|jobs| jobs.values().cloned().collect::<Vec<_>>()) {
                job.upload.borrow_mut().go_on();
                job.pump();
            }
        }
    });
    on_cleanup(move || {
        let left = jobs.try_update_value(std::mem::take).unwrap_or_default();
        // A message can have taken those that have arrived. If not, the server
        // clears them after a while.
        let on_their_way = |job: &&Rc<Job>| *job.upload.borrow().state() != State::Done;
        for job in left.values().filter(on_their_way) {
            job.give_up();
        }
    });
    let remove = move |number: u32| {
        let job = jobs.try_update_value(|jobs| jobs.remove(&number));
        if let Some(job) = job.flatten() {
            job.give_up();
        }
        tray.held
            .update(|held| held.retain(|one| one.number != number));
    };
    let again = move |row: Row| {
        tray.mark(row.number, None, false);
        row.stand.set(Stand::Beginning);
        spawn_local(begin(desk, row));
    };
    let allow = move |number: u32| {
        let asked = questions.try_update_value(|all| all.remove(&number));
        if let Some(asked) = asked.flatten() {
            let _ = asked.send(());
        }
    };
    let line = move |row: Row| {
        let (stand, number) = (RwSignal::from(row.stand.clone()), row.number);
        let (name, size) = (row.name.clone(), row.size);
        let label = format!("Remove {name}");
        let question = StoredValue::new(name.clone());
        let row = StoredValue::new(row);
        let failed = Memo::new(move |_| stand.with(|s| matches!(s, Stand::Failed(_))));
        let asks = Memo::new(move |_| stand.with(|s| *s == Stand::Asking));
        let text = move || match stand.get() {
            Stand::Beginning => "Starting…".to_owned(),
            Stand::Going(done, all) => {
                format!("{} of {}", size_text(done), size_text(all))
            }
            Stand::Interrupted => "Interrupted. It goes on by itself.".into(),
            Stand::Asking => "Not sent yet".into(),
            Stand::Here => "Ready".into(),
            Stand::Failed(why) => why,
        };
        let part = move || match stand.get() {
            Stand::Going(done, all) => done as f64 / all.max(1) as f64,
            Stand::Here => 1.,
            _ => 0.,
        };
        view! {
            <li class="file">
                <span class="file-name">{name.clone()}</span>
                <span class="hint">{size_text(size)}</span>
                <progress aria-label=name max="1" prop:value=part></progress>
                <span class="hint" class:problem=move || failed.get()>
                    {text}
                </span>
                <Show when=move || failed.get()>
                    <button class="link" type="button" on:click=move |_| again(row.get_value())>
                        "Try again"
                    </button>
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
                            if event.key() == "Escape" && tray.wish.get_untracked() {
                                event.prevent_default();
                                tray.wish.set(false);
                                shell.say(TAKEN_BACK);
                            }
                        }
                    >
                        <p>{WARNING}</p>
                        <div class="actions">
                            <button class="button" type="button" on:click=move |_| allow(number)>
                                {SEND}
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
    view! {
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
async fn begin(desk: Desk, row: Row) {
    let Desk {
        shell, tray, jobs, ..
    } = desk;
    let fail = |why: String| {
        row.stand.set(Stand::Failed(why));
        tray.mark(row.number, None, true);
    };
    let picked = desk
        .files
        .try_with_value(|files| files.get(&row.number).cloned());
    let Some(Picked { file, allowed }) = picked.flatten() else {
        return;
    };
    if !readable(&file).await {
        fail("This can't be read. A folder can't be attached.".into());
        return;
    }
    // Every file enters here, picked, dropped or pasted. Everything below is
    // about what is left of it.
    let body = match clean(&file).await {
        Some(body) => body,
        None if allowed || desk.answer(&row).await => file.clone().into(),
        None => return,
    };
    let picture = picture::read(&body, &file.type_()).await;
    let Some(place) = tray.place.try_get_value() else {
        return;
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
    let started = match shell.live().run(&start).await {
        Ok(started) => started,
        Err(failure) => {
            fail(failure.message);
            return;
        }
    };
    let record = Record::new(&start, &started, Some(file.last_modified() as i64));
    let job = Rc::new(Job {
        shell,
        tray,
        row: row.clone(),
        body,
        small,
        upload: RefCell::new(Upload::new(record)),
    });
    // It can have been removed, or its view can be gone.
    let wanted = tray
        .held
        .try_with_untracked(|held| held.iter().any(|one| one.number == row.number));
    if wanted != Some(true) {
        job.give_up();
        return;
    }
    jobs.try_update_value(|jobs| jobs.insert(row.number, job.clone()));
    job.pump();
}

async fn readable(file: &File) -> bool {
    let Ok(first) = file.slice_with_f64_and_f64(0., 1.) else {
        return false;
    };
    JsFuture::from(first.array_buffer()).await.is_ok()
}

impl Desk {
    /// Asks whether to send this file as it is. False if it was removed, or if
    /// its view is gone.
    async fn answer(self, row: &Row) -> bool {
        let (sender, answer) = oneshot::channel();
        let number = row.number;
        let asked = self.questions.try_update_value(|all| {
            all.insert(number, sender);
        });
        if asked.is_none() {
            return false;
        }
        self.tray.asks(number, true);
        row.stand.set(Stand::Asking);
        if answer.await.is_err() {
            return false;
        }
        self.files.try_update_value(|files| {
            if let Some(own) = files.get_mut(&number) {
                own.allowed = true;
            }
        });
        self.tray.asks(number, false);
        row.stand.set(Stand::Beginning);
        true
    }
}

impl Tray {
    fn asks(&self, number: u32, asks: bool) {
        self.held.try_update(|held| {
            if let Some(own) = held.iter_mut().find(|own| own.number == number) {
                own.asks = asks;
            }
        });
    }

    fn mark(&self, number: u32, done: Option<Id>, failed: bool) {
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
                let (from, to) = (part.bytes.start as f64, part.bytes.end as f64);
                let bytes = whole.and_then(|all| all.slice_with_f64_and_f64(from, to).ok());
                let Some(bytes) = bytes else {
                    let why = "This file can't be read any more.".into();
                    failed(Some(part.piece), Trouble::Refused(why));
                    return;
                };
                match self.shell.http().put(&part.path, &bytes).await {
                    Ok(()) => self.upload.borrow_mut().arrived(part.piece),
                    Err(failure) => failed(Some(part.piece), Trouble::of(failure.as_ref())),
                }
            }
            Next::Finish(finish) => match live.run(&finish).await {
                Ok(_) => self.upload.borrow_mut().finished(),
                Err(failure) => failed(None, Trouble::of(Some(&failure))),
            },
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
            State::Refused(why) => Stand::Failed(why.clone()),
        };
        let id = upload.record().id.clone();
        drop(upload);
        if self.row.stand.with_untracked(|before| *before == stand) {
            return;
        }
        self.row.stand.set(stand.clone());
        match stand {
            Stand::Here => self.tray.arrived(&self.row, id),
            Stand::Failed(_) => self.tray.mark(self.row.number, None, true),
            _ => {}
        }
    }

    /// Nobody wants it any more, whether it has arrived or not.
    fn give_up(&self) {
        let id = self.upload.borrow().record().id.clone();
        self.upload.borrow_mut().cancel();
        let live = self.shell.live();
        spawn_local(async move {
            let _ = live.run(&Discard { id }).await;
        });
    }
}
