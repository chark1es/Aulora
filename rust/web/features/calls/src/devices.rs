//! Choosing microphone, speaker and camera, and how they are used. Everything holds at
//! once and stays in this browser.
use crate::{
    desk::{Desk, begun, behind, can_share, constraints, on_change, own_picture},
    rooms,
};
use aulora_client_calls::devices::{
    BACKGROUNDS, Background, Devices, Kind, Level, Noise, OWN, RATES, SHARES, SIZES, Switch,
    Uncovered, loudness,
};
use aulora_web_call::{Meter, Preview, Trouble, devices_of, is_uncovered, named};
use aulora_web_ui::{Choice, Show, Toggle, fresh_id};
use js_sys::Reflect;
use leptos::{html, prelude::*, task::spawn_local};
use std::{rc::Rc, time::Duration};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    CanvasRenderingContext2d, File, HtmlCanvasElement, HtmlInputElement, ImageBitmap, MediaStream,
};

/// How often the level is drawn.
const LOOK: Duration = Duration::from_millis(100);
/// How often the devices are listed again, in milliseconds.
const AGAIN: u64 = 3_000;

type Named = Vec<(String, String)>;

/// Not every browser lets a page choose the speaker.
fn can_choose_speaker() -> bool {
    let sound = document().create_element("audio").ok();
    let choose = sound.and_then(|sound| Reflect::get(&sound, &"setSinkId".into()).ok());
    choose.is_some_and(|choose| choose.is_function())
}

/// What there is, with the choice of the system first.
fn options(desk: Desk, kind: Kind, found: RwSignal<Named>) -> Signal<Named> {
    Signal::derive(move || {
        let chosen = desk
            .devices
            .with(|devices| devices.device(kind).map(str::to_owned));
        let mut all = vec![(String::new(), "The system's choice".to_owned())];
        let named = found.get().into_iter().map(|(id, name)| {
            let name = if name.is_empty() {
                "Without a name".to_owned()
            } else {
                name
            };
            (id, name)
        });
        all.extend(named);
        if let Some(chosen) = chosen
            && !all.iter().any(|(id, _)| *id == chosen)
        {
            all.push((chosen, "Your choice, not connected now".to_owned()));
        }
        all
    })
}

fn picker(desk: Desk, label: &'static str, kind: Kind, found: RwSignal<Named>) -> AnyView {
    let value = Signal::derive(move || {
        desk.devices
            .with(|devices| devices.device(kind).unwrap_or_default().to_owned())
    });
    let choose = Callback::new(move |id: String| {
        desk.arrange(|devices| devices.choose(kind, Some(&id)));
    });
    view! { <Choice label options=options(desk, kind, found) value on_change=choose /> }.into_any()
}

fn slider(
    desk: Desk,
    label: &'static str,
    level: Level,
    most: &'static str,
    hint: &'static str,
) -> AnyView {
    let id = fresh_id("level");
    let described = format!("{id}-hint");
    let value = move || desk.devices.with(|devices| devices.level(level));
    let percent = move || format!("{} %", (value() * 100.0).round());
    view! {
        <div class="field">
            <label for=id.clone()>
                {label} " " <span class="hint" aria-hidden="true">{percent}</span>
            </label>
            <input
                id=id
                type="range"
                min="0"
                max=most
                step="0.01"
                prop:value=move || value().to_string()
                aria-valuetext=percent
                aria-describedby=described.clone()
                on:input=move |event| {
                    let value = event_target::<HtmlInputElement>(&event).value_as_number();
                    desk.arrange(|devices| devices.set_level(level, value));
                }
            />
            <p class="hint" id=described>
                {hint}
            </p>
        </div>
    }
    .into_any()
}

fn toggle(desk: Desk, (label, switch): (&'static str, Switch)) -> AnyView {
    let checked = Signal::derive(move || desk.has(switch));
    let turn = Callback::new(move |on| desk.arrange(|devices| devices.switch(switch, on)));
    view! { <Toggle label=label checked on_change=turn /> }.into_any()
}

/// Shows how loud the microphone is, without a call.
fn test(desk: Desk, listed: RwSignal<u32>) -> AnyView {
    let meter = StoredValue::new_local(None::<Meter>);
    let (runs, height) = (RwSignal::new(false), RwSignal::new(0.0_f64));
    let trouble = RwSignal::new(None::<Trouble>);
    let open = move || {
        let wanted = desk.devices.get_untracked().microphone();
        trouble.set(None);
        runs.set(true);
        spawn_local(async move {
            let found = Meter::open(&constraints(&wanted)).await;
            // Whoever stopped it or left in the meantime needs none any more, and
            // dropping it closes the microphone.
            if runs.try_get_untracked() != Some(true) {
                return;
            }
            match found {
                Ok(found) => meter.set_value(Some(found)),
                Err(error) => {
                    runs.set(false);
                    trouble.set(Some(Trouble::of(&error)));
                }
            }
            // The devices have names only once one of them was allowed.
            listed.update(|count| *count += 1);
        });
    };
    let stop = move || {
        runs.set(false);
        meter.set_value(None);
        height.set(0.0);
    };
    // Another microphone, or the same in another way.
    let wanted = Memo::new(move |_| desk.devices.with(|d| d.microphone().to_string()));
    Effect::new(move |before: Option<String>| {
        let now = wanted.get();
        if before.is_some_and(|before| before != now) && runs.get_untracked() {
            stop();
            open();
        }
        now
    });
    let looks = set_interval_with_handle(
        move || {
            let now = meter.with_value(|meter| meter.as_ref().map(Meter::loudest));
            if let Some(now) = now {
                height.set(now);
            }
        },
        LOOK,
    )
    .ok();
    on_cleanup(move || {
        if let Some(looks) = looks {
            looks.clear();
        }
    });
    let is_sent = move || {
        let open = desk
            .devices
            .with(|devices| devices.filter().map_or(0.0, |filter| filter.open));
        height.get() >= open
    };
    view! {
        <div class="actions">
            <button
                class="button"
                type="button"
                on:click=move |_| if runs.get_untracked() { stop() } else { open() }
            >
                {move || if runs.get() { "Stop the test" } else { "Test the microphone" }}
            </button>
            <Show when=move || runs.get()>
                <meter
                    aria-label="Microphone level"
                    min="0"
                    max="1"
                    prop:value=move || loudness(height.get())
                ></meter>
                <span class="hint">
                    {move || if is_sent() { "Loud enough to be sent" } else { "Too quiet to be sent" }}
                </span>
            </Show>
        </div>
        <Show when=move || trouble.get().is_some()>
            <p role="alert">{move || trouble.get().map(|trouble| trouble.words().0)}</p>
        </Show>
    }
    .into_any()
}

/// Taking noise away, with the way to the licence of the network.
fn noise(desk: Desk) -> AnyView {
    const ALL: [(Noise, &str, &str); 3] = [
        (Noise::Kept, "none", "Leave it in"),
        (Noise::Usual, "usual", "Remove steady noise"),
        (
            Noise::Network,
            "network",
            "Remove more, such as keys and fans",
        ),
    ];
    // A build without the network doesn't offer it.
    let has_network = named("quiet").is_some();
    let offered = ALL
        .into_iter()
        .filter(move |(noise, ..)| has_network || *noise != Noise::Network);
    let options: Named = offered
        .map(|(_, id, name)| (id.to_owned(), name.to_owned()))
        .collect();
    let value = Signal::derive(move || {
        let now = desk.devices.with(|devices| devices.noise());
        let found = ALL.iter().find(|(noise, ..)| *noise == now);
        found.map_or(String::new(), |(_, id, _)| (*id).to_owned())
    });
    let choose = Callback::new(move |id: String| {
        if let Some((noise, ..)) = ALL.into_iter().find(|(_, own, _)| *own == id) {
            desk.arrange(|devices| devices.set_noise(noise));
        }
    });
    let is_network = move || desk.devices.with(|devices| devices.noise()) == Noise::Network;
    view! {
        <Choice label="Noise" options value on_change=choose />
        <Show when=is_network>
            <p class="hint">
                "It runs on this device, and your voice arrives a hundredth of a second later. "
                <a href="/licences.html" target="_blank">
                    "Licence of RNNoise"
                </a>
            </p>
        </Show>
    }
    .into_any()
}

/// The longest side of a person's own picture, and the most that is kept of it: a browser
/// has room for about five million letters of everything here.
const SIDE: f64 = 1280.0;
const LONGEST: usize = 1_200_000;

/// Draws it anew. So it is small, and where it was taken is no longer in it.
async fn redrawn(file: &File) -> Result<String, JsValue> {
    let picture = JsFuture::from(window().create_image_bitmap_with_blob(file)?).await?;
    let picture: ImageBitmap = picture.unchecked_into();
    let (width, height) = (f64::from(picture.width()), f64::from(picture.height()));
    let scale = (SIDE / width.max(height)).min(1.0);
    let (width, height) = ((width * scale).round(), (height * scale).round());
    let canvas: HtmlCanvasElement = document().create_element("canvas")?.unchecked_into();
    canvas.set_width(width as u32);
    canvas.set_height(height as u32);
    let pen = canvas.get_context("2d")?.ok_or(JsValue::UNDEFINED)?;
    pen.unchecked_into::<CanvasRenderingContext2d>()
        .draw_image_with_image_bitmap_and_dw_and_dh(&picture, 0.0, 0.0, width, height)?;
    picture.close();
    let drawn = canvas.to_data_url_with_type_and_encoder_options("image/jpeg", &0.85.into())?;
    // Safari gives "data:," and no error if its graphics give nothing back. That would be kept,
    // and a blur would stand there without a word.
    if drawn.starts_with("data:image/") {
        Ok(drawn)
    } else {
        Err(JsValue::UNDEFINED)
    }
}

type Seen = RwSignal<Option<MediaStream>, LocalStorage>;

fn mine(desk: Desk, seen: Seen) -> AnyView {
    let node = NodeRef::<html::Video>::new();
    on_change(move || {
        let stream = seen.get();
        let Some(node) = node.get() else { return };
        node.set_muted(true);
        node.set_src_object(stream.as_ref());
    });
    view! {
        <video
            node_ref=node
            class="own-picture"
            class:mirror=move || desk.has(Switch::Mirror)
            autoplay
            playsinline
            role="img"
            aria-label="Your camera, which nobody else sees"
        ></video>
    }
    .into_any()
}

/// One's own picture before anybody else gets it, with whatever is chosen to be behind it.
/// In a call with the camera on, the stage has it.
fn preview(desk: Desk) -> AnyView {
    let opened = StoredValue::new_local(None::<Preview>);
    let seen: Seen = RwSignal::new_local(None);
    let runs = RwSignal::new(false);
    let problem = RwSignal::new(None::<&'static str>);
    // Grows with each try, so that a slow answer to an old one is closed again.
    let round = StoredValue::new(0_u32);
    let close = move || {
        round.update_value(|round| *round += 1);
        seen.set(None);
        opened.set_value(None);
    };
    let stop = move || {
        close();
        runs.set(false);
    };
    let open = move || {
        close();
        problem.set(None);
        runs.set(true);
        let (turn, chosen) = (round.get_value(), desk.devices.get_untracked());
        // Also once the dialog is closed, and all of this with it.
        let is_old = move || round.try_get_value() != Some(turn);
        let fails = move |words: &'static str| {
            if !is_old() {
                stop();
                problem.set(Some(words));
            }
        };
        spawn_local(async move {
            let covering = match behind(&chosen.background()) {
                None => None,
                Some(behind) => {
                    let Some(make) = desk.cover_maker().await else {
                        return fails(Uncovered::Failed.sentence());
                    };
                    // Not at once: what says it would be gone while it still speaks.
                    let told = move |why: Uncovered| {
                        spawn_local(async move { fails(why.sentence()) });
                    };
                    Some(make(behind, Rc::new(told)))
                }
            };
            if is_old() {
                return;
            }
            let found = Preview::open(&constraints(&chosen.camera()), covering).await;
            // Dropping it closes the camera.
            if is_old() {
                return;
            }
            match found {
                Ok(found) => {
                    seen.set(found.stream().cloned());
                    opened.set_value(Some(found));
                }
                Err(error) if is_uncovered(&error) => fails(Uncovered::Failed.sentence()),
                Err(error) => fails(Trouble::of(&error).picture_words().0),
            }
        });
    };
    // Another camera, or something else behind them.
    let wanted = Memo::new(move |_| {
        desk.devices
            .with(|devices| (devices.camera().to_string(), devices.background()))
    });
    Effect::new(move |before: Option<(String, Background)>| {
        let now = wanted.get();
        if before.is_some_and(|before| before != now) && runs.get_untracked() {
            open();
        }
        now
    });
    let films = Memo::new(move |_| desk.read(|session| session.media().camera) == Some(true));
    on_change(move || {
        if films.get() && runs.get_untracked() {
            stop();
        }
    });
    view! {
        <Show when=move || !films.get()>
            <div class="actions">
                <button
                    class="button"
                    type="button"
                    on:click=move |_| if runs.get_untracked() { stop() } else { open() }
                >
                    {move || if runs.get() { "Hide my picture" } else { "Show me my picture" }}
                </button>
                <span class="hint">"Only you see it."</span>
            </div>
            <Show when=move || seen.with(Option::is_some)>{mine(desk, seen)}</Show>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
        </Show>
    }
    .into_any()
}

/// What stands behind this person.
fn background(desk: Desk) -> AnyView {
    const FIXED: [(&str, &str); 3] = [
        ("room", "My room, as it is"),
        ("light", "My room, a little blurred"),
        ("strong", "My room, blurred"),
    ];
    let has_own = RwSignal::new(own_picture().is_some());
    let problem = RwSignal::new(None::<&str>);
    let options = Signal::derive(move || {
        let drawn = BACKGROUNDS.map(|(id, name, _)| (id, name));
        let own = has_own.get().then_some((OWN, "My own picture"));
        let all = FIXED.into_iter().chain(drawn).chain(own);
        all.map(|(id, name)| (id.to_owned(), name.to_owned()))
            .collect::<Named>()
    });
    let value = Signal::derive(move || match desk.devices.with(Devices::background) {
        Background::Room => "room".to_owned(),
        Background::Blur { strong: false } => "light".to_owned(),
        Background::Blur { strong: true } => "strong".to_owned(),
        Background::Picture(id) => id,
    });
    let choose = Callback::new(move |id: String| {
        let background = match id.as_str() {
            "room" => Background::Room,
            "light" | "strong" => Background::Blur {
                strong: id == "strong",
            },
            _ => Background::Picture(id),
        };
        desk.arrange(|devices| devices.set_background(&background));
    });
    let pick = move |event: web_sys::Event| {
        let input: HtmlInputElement = event_target(&event);
        let Some(file) = input.files().and_then(|files| files.get(0)) else {
            return;
        };
        // The same file can be chosen again.
        input.set_value("");
        problem.set(None);
        spawn_local(async move {
            problem.try_set(match redrawn(&file).await {
                Err(_) => Some("This browser can't read that picture."),
                Ok(picture) if picture.len() > LONGEST => {
                    Some("That picture is too detailed. Choose another one.")
                }
                Ok(picture) if desk.keep_picture(Some(&picture)) => {
                    has_own.try_set(true);
                    None
                }
                Ok(_) => Some("This browser has no room for the picture."),
            });
        });
    };
    view! {
        <Choice label="Background" options value on_change=choose />
        <p class="hint">
            "It is made on this device. Nobody else gets your picture without it, and if it stops working, your camera goes off."
        </p>
        <label class="field">
            "Use a picture of mine"
            <input type="file" accept="image/*" on:change=pick />
        </label>
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
        <Show when=move || has_own.get()>
            <p>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        if desk.keep_picture(None) {
                            has_own.set(false);
                        }
                    }
                >
                    "Forget my picture"
                </button>
            </p>
        </Show>
    }
    .into_any()
}

/// How a screen is shared. It holds from the next time.
fn sharing(desk: Desk) -> AnyView {
    let sizes: Named = SHARES
        .iter()
        .map(|(name, _)| {
            let shown = if *name == "2160p" { "4K" } else { name };
            ((*name).to_owned(), shown.to_owned())
        })
        .collect();
    let rates: Named = RATES
        .iter()
        .map(|rate| (rate.to_string(), rate.to_string()))
        .collect();
    let size = Signal::derive(move || desk.devices.with(|d| d.share_size().0.to_owned()));
    let rate = Signal::derive(move || desk.devices.with(|d| d.share_rate().to_string()));
    let resize = Callback::new(move |name: String| desk.arrange(|d| d.set_share_size(&name)));
    let quicken = Callback::new(move |rate: String| {
        if let Ok(rate) = rate.parse() {
            desk.arrange(|devices| devices.set_share_rate(rate));
        }
    });
    let hint = move || match desk.devices.with(|devices| devices.share_rate()) {
        15 => "15 keeps text sharpest, and needs the least of your connection.",
        30 => "30 is smooth for most things. Text can get blurry while it moves.",
        _ => "60 is for films and games. It needs a fast connection.",
    };
    view! {
        <Choice label="Largest picture of a shared screen" options=sizes value=size on_change=resize />
        <Choice label="Pictures of it in a second" options=rates value=rate on_change=quicken />
        <p class="hint">{hint} " Both hold from the next time you share."</p>
        {toggle(desk, ("Share the sound too, where the browser can", Switch::ShareSound))}
    }
    .into_any()
}

/// Reach it only from its part. On the page of the settings, what it needs can still be on
/// its way.
pub fn devices() -> AnyView {
    let is_there = || rooms::own().begun.get();
    view! { <Show when=is_there>{begun().map(choices)}</Show> }.into_any()
}

fn choices(desk: Desk) -> AnyView {
    let none = || RwSignal::new(Named::new());
    let (microphones, speakers, cameras) = (none(), none(), none());
    let listed = RwSignal::new(0_u32);
    // Something can be plugged in while one looks.
    let turn = Memo::new(move |_| desk.clock.get() / AGAIN);
    on_change(move || {
        turn.with(|_| ());
        listed.track();
        for (kind, all) in [
            ("audioinput", microphones),
            ("audiooutput", speakers),
            ("videoinput", cameras),
        ] {
            spawn_local(async move {
                let found = devices_of(kind).await;
                // Drawing the same list again would close an open menu.
                if all.try_with_untracked(|all| *all != found) == Some(true) {
                    all.set(found);
                }
            });
        }
    });
    let sizes: Named = SIZES
        .iter()
        .map(|(name, _)| ((*name).to_owned(), (*name).to_owned()))
        .collect();
    let size = Signal::derive(move || desk.devices.with(|devices| devices.size().0.to_owned()));
    let resize = Callback::new(move |name: String| desk.arrange(|d| d.set_size(&name)));
    let speaker = can_choose_speaker();
    // A build without it doesn't offer any.
    let has_cover = named("cover-program").is_some();
    let sound = [
        ("Remove the echo of my speakers", Switch::NoEcho),
        ("Keep my level even", Switch::EvenLevel),
        ("Talk only while I hold the space bar", Switch::PushToTalk),
        ("Join muted", Switch::JoinMuted),
    ];
    let pictures = [
        ("Show me my own picture as in a mirror", Switch::Mirror),
        ("Join with my camera on", Switch::JoinWithCamera),
    ];
    view! {
        <div class="stack">
            <Show when=move || microphones.with(Vec::is_empty) && cameras.with(Vec::is_empty)>
                <p class="hint">
                    "This browser names the devices once it may use one. Test the microphone to allow it."
                </p>
            </Show>
            {picker(desk, "Microphone", Kind::Microphone, microphones)}
            {test(desk, listed)}
            {noise(desk)}
            {slider(desk, "My level", Level::Own, "2", "At 100 % it stays as your microphone gives it.")}
            {slider(
                desk,
                "Gate",
                Level::Gate,
                "0.5",
                "Whatever is quieter isn't sent. At 0 % everything is.",
            )}
            <Show when=move || desk.unshaped.get()>
                <p role="status">
                    "This browser can't do all of that. Something of your level, the gate or the removal of noise doesn't work here."
                </p>
            </Show>
            {sound.map(|one| toggle(desk, one)).into_iter().collect_view()}
            {speaker.then(|| picker(desk, "Speaker", Kind::Speaker, speakers))}
            {slider(desk, "Level of the others", Level::Others, "1", "In calls, on this device.")}
            {picker(desk, "Camera", Kind::Camera, cameras)}
            <Choice label="Largest picture of my camera" options=sizes value=size on_change=resize />
            {preview(desk)}
            {has_cover.then(|| background(desk))}
            {pictures.map(|one| toggle(desk, one)).into_iter().collect_view()}
            {can_share().then(|| sharing(desk))}
        </div>
    }
    .into_any()
}
