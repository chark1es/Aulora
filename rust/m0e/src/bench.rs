//! The operator benchmark, and one participant of it or of the two-device test.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use aulora_media::{
    control::JoinTarget,
    desktop,
    engine::{Command, Engine, Phase},
    quality::Stage,
    settings::{CameraResolution, Settings},
    synthetic::PersonCamera,
    video::{Layer, camera_encoding},
};
use serde::{Deserialize, Serialize};
use tokio::process;

use crate::{
    control::{LiveKit, Server, now_ms},
    party::Party,
    usage::{EncoderMeter, ProcessMeter, Row, Summary, interface_bytes, summarise},
};

const MIB: f64 = 1_048_576.0;
const GIB: f64 = MIB * 1_024.0;
/// What a camera must send of the encoder's target before the run counts. An
/// encoder fills its target with any real camera's picture. See the README.
const REAL_SHARE: f64 = 0.7;
/// Above this the participants wait for each other's processor time.
const BUSY_SHARE: f32 = 0.85;
/// The plan's length for a run that counts.
const FULL_RUN: u64 = 1_800;
/// The others may be started by hand, on other machines.
const GATHERING: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Case {
    pub participants: u32,
    /// 720p30 cameras as well as sound.
    pub video: bool,
    pub relay: bool,
    pub seconds: u64,
}

impl Case {
    pub fn name(&self) -> String {
        format!(
            "{}-{}-{}",
            self.participants,
            if self.video { "720p30" } else { "audio" },
            if self.relay { "turn" } else { "direct" }
        )
    }

    /// How large each other participant is drawn. Two people fill the window.
    /// More share it.
    fn view(&self) -> (u32, u32) {
        if self.participants > 2 {
            (640, 360)
        } else {
            (1280, 720)
        }
    }

    /// The size that the others watch, with the encoder's target for it. The
    /// server asks for no larger one, so the camera stops sending those.
    fn watched(&self) -> Layer {
        let camera = camera_encoding(CameraResolution::P720, Stage::Full);
        let (_, height) = self.view();
        camera
            .lower
            .into_iter()
            .find(|layer| layer.height == height)
            .unwrap_or(camera.capture)
    }
}

pub struct Seat {
    pub call: String,
    pub name: String,
    pub index: u32,
    pub real_devices: bool,
    pub case: Case,
    pub out: PathBuf,
}

/// Plays one participant and writes a row a second.
pub async fn join(seat: Seat) -> Result<(), String> {
    let server = Server::new(LiveKit::from_env(), &seat.call, now_ms() / 1_000);
    tokio::spawn(Arc::clone(&server).mirror_room());
    let control = server.control(&seat.name, &seat.name);
    let engine = if seat.real_devices {
        let mut hosts = desktop::hosts(control);
        hosts.transport = Arc::new(aulora_media::livekit::LiveKitTransport {
            force_relay: seat.case.relay,
            ..Default::default()
        });
        let name = seat.name.as_str();
        Engine::start(hosts, name.into(), name.into(), Settings::default(), |_| {})
    } else {
        // Everyone hums at another pitch and shows another picture, which is
        // drawn before the call so that it doesn't count.
        let hz = 300.0 + seat.index as f32 * 70.0;
        let size = camera_encoding(CameraResolution::P720, Stage::Full).capture;
        let (width, height) = match seat.case.video {
            true => (size.width, size.height),
            false => (32, 18),
        };
        let camera = Arc::new(PersonCamera::new(seat.index.into(), width, height));
        Party::synthetic(&seat.name, control, &seat.name, hz, camera, seat.case.relay).engine
    };
    engine.send(Command::Join(JoinTarget::Call(seat.call.as_str().into())));
    engine.send(Command::Camera(seat.case.video));

    let mut view = engine.view();
    tokio::time::timeout(
        Duration::from_secs(60),
        view.wait_for(|view| view.phase == Phase::Connected),
    )
    .await
    .map_err(|_| format!("{} never joined: {:?}", seat.name, engine.view().borrow()))?
    .map_err(|error| error.to_string())?;
    if seat.case.video {
        engine.send(Command::Camera(true));
    }
    // Everyone measures the same call, wherever they run.
    let everyone = seat.case.participants as usize;
    let gathered = view.wait_for(|view| view.participants.len() >= everyone);
    tokio::time::timeout(GATHERING, gathered)
        .await
        .map_err(|_| {
            let here = engine.view().borrow().participants.len();
            format!("{}: only {here} of {everyone} participants came", seat.name)
        })?
        .map_err(|error| error.to_string())?;

    fs::create_dir_all(&seat.out).map_err(|error| error.to_string())?;
    let path = seat.out.join(format!("{}.csv", seat.name));
    let mut file = fs::File::create(&path).map_err(|error| error.to_string())?;
    writeln!(
        file,
        "second,memory,cpu,encoder_cpu,counted_at,bytes_in,bytes_out,layer_bytes,live,pictures,dropped"
    )
    .map_err(|error| error.to_string())?;
    let mut meter = ProcessMeter::new(std::process::id());
    let mut encoder = EncoderMeter::new();
    let watched = seat.case.watched();
    let mut second = tokio::time::interval(Duration::from_secs(1));
    let mut rows = vec![];
    for at in 0..=seat.case.seconds {
        second.tick().await;
        if seat.case.video {
            let tiles: Vec<_> = view
                .borrow()
                .participants
                .iter()
                .filter(|participant| !participant.is_self)
                .map(|p| p.tile(aulora_media::transport::Source::Camera))
                .collect();
            for tile in tiles {
                engine.send(Command::Show(tile, Some(seat.case.view())));
            }
        }
        let link = engine.link();
        let pictures = engine.picture_stats();
        let (memory, cpu) = meter.read().unwrap_or_default();
        let row = Row {
            second: at,
            memory,
            cpu,
            encoder_cpu: encoder.read(),
            counted_at: link.at_ms,
            bytes_in: link.bytes_received,
            bytes_out: link.bytes_sent,
            layer_bytes: link
                .video
                .iter()
                .filter(|layer| layer.height == watched.height)
                .map(|layer| layer.bytes)
                .sum(),
            live: view.borrow().phase == Phase::Connected,
            pictures: pictures.converted,
            dropped: pictures.dropped,
        };
        write_row(&mut file, &row).map_err(|error| error.to_string())?;
        rows.push(row);
    }
    // The others may be a moment behind and still measure us.
    tokio::time::sleep(Duration::from_secs(3)).await;
    engine.send(Command::Leave);
    tokio::time::sleep(Duration::from_millis(500)).await;
    save(
        &seat.out.join(format!("{}.json", seat.name)),
        &summarise(&rows),
    )
}

fn write_row(file: &mut fs::File, row: &Row) -> std::io::Result<()> {
    writeln!(
        file,
        "{},{},{:.1},{},{},{},{},{},{},{},{}",
        row.second,
        row.memory,
        row.cpu,
        row.encoder_cpu
            .map_or(String::new(), |cpu| format!("{cpu:.1}")),
        row.counted_at,
        row.bytes_in,
        row.bytes_out,
        row.layer_bytes,
        row.live,
        row.pictures,
        row.dropped
    )
}

fn save(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub case: Case,
    pub call: String,
    /// `None` when the server's process wasn't given.
    pub sfu: Option<Summary>,
    /// Cores that the server may use.
    pub sfu_cores: f32,
    /// The participants that ran on this machine, and its cores.
    pub clients: Vec<Summary>,
    pub cores: u32,
}

pub struct Bench {
    pub case: Case,
    pub sfu_pid: Option<u32>,
    pub sfu_cores: f32,
    pub interface: String,
    pub out: PathBuf,
    /// The same on every machine that takes part. `None` for a call of its own.
    pub call: Option<String>,
    /// The first participant that runs here, and how many do.
    pub first: u32,
    pub here: u32,
}

/// Runs a case, or this machine's part of it: a process for each participant,
/// and the server watched from outside.
pub async fn run(bench: Bench) -> Result<(), String> {
    let out = bench.out.join(bench.case.name());
    fs::create_dir_all(&out).map_err(|error| error.to_string())?;
    let call = bench.call.unwrap_or_else(|| format!("bench-{}", now_ms()));
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut clients = vec![];
    for index in bench.first..bench.first + bench.here {
        let mut command = process::Command::new(&program);
        command
            .args(["join", "--call", &call])
            .args(["--name", &format!("p{index}")])
            .args(["--index", &index.to_string()])
            .args(["--seconds", &bench.case.seconds.to_string()])
            .args(["--participants", &bench.case.participants.to_string()])
            .args(["--media", if bench.case.video { "video" } else { "audio" }])
            .args(["--path", if bench.case.relay { "relay" } else { "direct" }])
            .arg("--out")
            .arg(&out)
            .kill_on_drop(true);
        clients.push(command.spawn().map_err(|error| error.to_string())?);
    }
    let mut meter = bench.sfu_pid.map(ProcessMeter::new);
    let mut second = tokio::time::interval(Duration::from_secs(1));
    let mut rows = vec![];
    let mut at = 0;
    while clients
        .iter_mut()
        .any(|client| matches!(client.try_wait(), Ok(None)))
    {
        second.tick().await;
        if let Some((memory, cpu)) = meter.as_mut().and_then(ProcessMeter::read) {
            let (bytes_in, bytes_out) = interface_bytes(&bench.interface).unwrap_or_default();
            rows.push(Row {
                second: at,
                memory,
                cpu,
                counted_at: now_ms(),
                bytes_in,
                bytes_out,
                live: true,
                ..Row::default()
            });
        }
        at += 1;
    }
    let mut summaries = vec![];
    for (index, mut client) in (bench.first..).zip(clients) {
        let status = client.wait().await.map_err(|error| error.to_string())?;
        if !status.success() {
            return Err(format!("participant {index} failed: {status}"));
        }
        let text = fs::read_to_string(out.join(format!("p{index}.json")))
            .map_err(|error| error.to_string())?;
        summaries.push(serde_json::from_str(&text).map_err(|error| error.to_string())?);
    }
    let report = Report {
        case: bench.case,
        call,
        sfu: (!rows.is_empty()).then(|| summarise(&rows)),
        sfu_cores: bench.sfu_cores,
        clients: summaries,
        cores: std::thread::available_parallelism().map_or(1, |cores| cores.get() as u32),
    };
    save(&out.join(format!("report-p{}.json", bench.first)), &report)?;
    println!("{}", describe(&report));
    // A short run proves that the harness works, not that the limits hold.
    let mut problems = failures(&report);
    problems.extend(
        doubts(&report)
            .into_iter()
            .map(|doubt| format!("not evidence: {doubt}")),
    );
    match problems {
        problems if problems.is_empty() => Ok(()),
        problems => Err(problems.join("\n")),
    }
}

/// Why a run's numbers say nothing about real calls, whatever they are.
fn doubts(report: &Report) -> Vec<String> {
    let mut doubts = vec![];
    if report.case.video {
        let watched = report.case.watched();
        let target = watched.bitrate as f64 / 1e6;
        for client in &report.clients {
            match client.layer_mbps {
                None => doubts.push("too short to tell what the cameras send".into()),
                Some(rate) if rate < target * REAL_SHARE => doubts.push(format!(
                    "a camera sent {rate:.2} Mbps at {}p, where a real one sends about {target:.2}",
                    watched.height
                )),
                Some(_) => {}
            }
        }
    }
    let used = cores_used(report);
    if used > report.cores as f32 * BUSY_SHARE {
        doubts.push(format!(
            "{used:.1} of the machine's {} cores were busy: run fewer participants on it",
            report.cores
        ));
    }
    doubts.sort();
    doubts.dedup();
    doubts
}

/// What the participants here and the server, if it was watched, took together.
fn cores_used(report: &Report) -> f32 {
    let clients: f32 = report.clients.iter().map(|client| client.mean_cpu).sum();
    let server = report.sfu.map_or(0.0, |sfu| sfu.mean_cpu);
    (clients + server) / 100.0
}

/// What the plan blocks a release for. Limits that need a long run are judged
/// only on one.
fn failures(report: &Report) -> Vec<String> {
    let mut failures = vec![];
    for (index, client) in report.clients.iter().enumerate() {
        let mut check = |bad: bool, what: String| {
            if bad {
                failures.push(format!("participant {index}: {what}"));
            }
        };
        check(
            client.interruptions > 0,
            format!("{} disconnects", client.interruptions),
        );
        check(client.bytes_in == 0, "received nothing".into());
        check(
            report.case.video && client.pictures == 0,
            "saw no pictures".into(),
        );
        check(
            client.peak_memory as f64 > 800.0 * MIB,
            format!("{:.0} MiB of memory", client.peak_memory as f64 / MIB),
        );
        if let Some(growth) = client.growth_after_minute_5 {
            check(
                growth as f64 > 50.0 * MIB,
                format!("grew {:.0} MiB after minute 5", growth as f64 / MIB),
            );
            check(
                client.mean_cpu > 150.0,
                format!("{:.0}% mean CPU", client.mean_cpu),
            );
        }
    }
    if let Some(sfu) = &report.sfu {
        if sfu.peak_memory as f64 > 512.0 * MIB {
            failures.push(format!(
                "server: {:.0} MiB of memory",
                sfu.peak_memory as f64 / MIB
            ));
        }
        let share = sfu.busiest_minute_cpu / report.sfu_cores;
        if sfu.seconds >= 60 && share > 80.0 {
            failures.push(format!("server: {share:.0}% of its CPU over 60 seconds"));
        }
    }
    failures
}

fn describe(report: &Report) -> String {
    let mut lines = vec![format!(
        "{} for {} s",
        report.case.name(),
        report.case.seconds
    )];
    for (index, client) in report.clients.iter().enumerate() {
        lines.push(format!(
            "  {index}: {:.0} MiB peak, {:.0}% CPU{}, {:.2} Mbps in, {:.2} Mbps out{}, \
             {} pictures, {} disconnects",
            client.peak_memory as f64 / MIB,
            client.mean_cpu,
            client
                .mean_encoder_cpu
                .map_or(String::new(), |cpu| format!(" with {cpu:.0}% to encode")),
            client.mbps_in(),
            client.mbps_out(),
            client.layer_mbps.map_or(String::new(), |rate| format!(
                " with {rate:.2} at {}p",
                report.case.watched().height
            )),
            client.pictures,
            client.interruptions,
        ));
    }
    lines.push(format!(
        "  {:.1} of {} cores for {} participants{}",
        cores_used(report),
        report.cores,
        report.clients.len(),
        if report.sfu.is_some() {
            " and the server"
        } else {
            ""
        },
    ));
    if let Some(sfu) = &report.sfu {
        lines.push(format!(
            "  server: {:.0} MiB peak, {:.0}% of one core in its busiest minute",
            sfu.peak_memory as f64 / MIB,
            sfu.busiest_minute_cpu
        ));
    }
    lines.join("\n")
}

pub struct Rates {
    pub currency: String,
    pub server_per_hour: f64,
    pub egress_per_gib: f64,
    pub ingress_per_gib: f64,
}

/// Turns every report under `directory` into a table with disclosed rates.
pub fn worksheet(directory: &Path, rates: &Rates) -> Result<String, String> {
    let mut reports: Vec<Report> = vec![];
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let Ok(files) = fs::read_dir(&path) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            if !name.to_string_lossy().starts_with("report-") {
                continue;
            }
            let path = file.path();
            let text = fs::read_to_string(&path).map_err(|error| error.to_string())?;
            let report = serde_json::from_str(&text)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            reports.push(report);
        }
    }
    if reports.is_empty() {
        return Err(format!("no reports in {}", directory.display()));
    }
    // The parts of a call that ran on several machines belong together.
    reports.sort_by_key(|report| (report.case.name(), report.call.clone()));
    let calls: Vec<_> = reports
        .chunk_by(|a, b| a.case.name() == b.case.name() && a.call == b.call)
        .collect();
    Ok(table(&calls, rates))
}

/// The server's traffic is what the participants measured on the wire: what they
/// received left it, and what they sent entered it. TURN runs inside the
/// server and its second hop never leaves the machine, so a relayed case counts
/// once here too.
fn table(calls: &[&[Report]], rates: &Rates) -> String {
    let currency = &rates.currency;
    let mut out = format!(
        "Rates: {:.4} {currency} per server hour, {:.4} {currency} per GiB out, \
         {:.4} {currency} per GiB in.\n\n\
         | Case | Seconds | In (Mbps) | Out (Mbps) | Peak out (Mbps) | GiB per participant-hour | \
         Server CPU | Server memory | Cores per participant | Traffic cost per participant-hour | \
         Disconnects | Not evidence, because |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
        rates.server_per_hour, rates.egress_per_gib, rates.ingress_per_gib
    );
    for parts in calls {
        let Some(Report { case, .. }) = parts.first() else {
            continue;
        };
        let clients: Vec<_> = parts.iter().flat_map(|part| &part.clients).collect();
        let input: f64 = clients.iter().map(|client| client.mbps_out()).sum();
        let output: f64 = clients.iter().map(|client| client.mbps_in()).sum();
        let peak: f64 = clients.iter().map(|client| client.peak_mbps_in).sum();
        let processor: f32 = clients.iter().map(|client| client.mean_cpu).sum();
        let disconnects: u32 = clients.iter().map(|client| client.interruptions).sum();
        let count = clients.len().max(1) as f64;
        let hourly = |mbps: f64| mbps * 1e6 / 8.0 * 3_600.0 / GIB / count;
        let cost = hourly(input) * rates.ingress_per_gib + hourly(output) * rates.egress_per_gib;
        let (cpu, memory) = parts
            .iter()
            .find_map(|part| Some((part.sfu?, part.sfu_cores)))
            .map_or(
                ("not measured".into(), "not measured".into()),
                |(sfu, cores)| {
                    (
                        format!("{:.0}%", sfu.busiest_minute_cpu / cores),
                        format!("{:.0} MiB", sfu.peak_memory as f64 / MIB),
                    )
                },
            );
        let mut reasons: Vec<_> = parts.iter().flat_map(doubts).collect();
        if clients.len() != case.participants as usize {
            reasons.push(format!(
                "only {} of {} participants are here",
                clients.len(),
                case.participants
            ));
        }
        if case.seconds < FULL_RUN {
            reasons.push(format!("shorter than {} minutes", FULL_RUN / 60));
        }
        if reasons.is_empty() {
            reasons.push("—".into());
        }
        out += &format!(
            "| {} | {} | {input:.2} | {output:.2} | {peak:.2} | {:.3} | {cpu} | {memory} | {:.2} | \
             {cost:.4} {currency} | {disconnects} | {} |\n",
            case.name(),
            case.seconds,
            hourly(input) + hourly(output),
            f64::from(processor) / 100.0 / count,
            reasons.join("; "),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(seconds: u64) -> Report {
        let client = Summary {
            seconds,
            peak_memory: 200 * 1_048_576,
            bytes_in: 1_073_741_824,
            bytes_out: 536_870_912,
            counted_seconds: seconds as f64,
            mean_cpu: 50.0,
            layer_mbps: Some(1.4),
            pictures: 10,
            ..Summary::default()
        };
        Report {
            case: Case {
                participants: 2,
                video: true,
                relay: false,
                seconds,
            },
            sfu: Some(Summary {
                seconds,
                busiest_minute_cpu: 100.0,
                ..Summary::default()
            }),
            call: "a".into(),
            sfu_cores: 2.0,
            clients: vec![client; 2],
            cores: 8,
        }
    }

    #[test]
    fn the_worksheet_counts_each_byte_once() {
        let rates = Rates {
            currency: "EUR".into(),
            server_per_hour: 0.01,
            egress_per_gib: 0.10,
            ingress_per_gib: 0.0,
        };
        let text = table(&[&[report(1_800)]], &rates);
        // Each took 1 GiB in half an hour: 2 GiB an hour out, 1 GiB in.
        assert!(text.contains("| 3.000 |"), "{text}");
        assert!(text.contains("| 0.2000 EUR |"), "{text}");
        assert!(text.contains("| 50% |"), "{text}");
        assert!(text.contains("| 0 | — |"), "{text}");

        // The same call from two machines, of which one watched the server.
        let [mut here, mut there] = [report(1_800), report(1_800)];
        here.clients.truncate(1);
        there.clients.truncate(1);
        there.sfu = None;
        assert_eq!(table(&[&[here, there]], &rates), text);
        let mut half = report(1_800);
        half.clients.truncate(1);
        let text = table(&[&[half]], &rates);
        assert!(text.contains("only 1 of 2 participants are here"), "{text}");
    }

    #[test]
    fn a_picture_that_is_too_easy_or_a_busy_machine_is_not_evidence() {
        assert_eq!(doubts(&report(1_800)), [""; 0]);
        let mut easy = report(1_800);
        easy.clients[1].layer_mbps = Some(0.07);
        assert!(doubts(&easy)[0].contains("0.07 Mbps at 720p"));
        easy.clients[1].layer_mbps = None;
        assert_eq!(doubts(&easy).len(), 1);
        easy.case.video = false;
        assert_eq!(doubts(&easy), [""; 0], "there is no picture to judge");
        let mut busy = report(1_800);
        busy.cores = 1;
        assert!(doubts(&busy)[0].contains("cores were busy"));
        // Eight share the window, so a smaller size is watched.
        busy.case.participants = 8;
        assert_eq!(busy.case.watched().height, 360);
    }

    #[test]
    fn the_release_limits_are_enforced() {
        assert!(failures(&report(1_800)).is_empty());
        let mut bad = report(1_800);
        bad.clients[0].interruptions = 1;
        bad.clients[1].growth_after_minute_5 = Some(60 * 1_048_576);
        bad.clients[1].mean_cpu = 151.0;
        bad.sfu.as_mut().unwrap().busiest_minute_cpu = 170.0;
        assert_eq!(failures(&bad).len(), 4, "{:?}", failures(&bad));
        let mut silent = report(20);
        silent.clients[0].bytes_in = 0;
        silent.clients[0].pictures = 0;
        assert_eq!(failures(&silent).len(), 2);
    }
}
