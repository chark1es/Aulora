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
    settings::Settings,
};
use serde::{Deserialize, Serialize};
use tokio::process;

use crate::{
    control::{LiveKit, Server, now_ms},
    party::Party,
    usage::{ProcessMeter, Row, Summary, interface_bytes, summarise},
};

const MIB: f64 = 1_048_576.0;
const GIB: f64 = MIB * 1_024.0;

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
        // Everyone hums at another pitch and shows another colour.
        let hue = (seat.index * 53 % 200) as u8;
        let hz = 300.0 + seat.index as f32 * 70.0;
        let colour = [40 + hue, 90, 220 - hue];
        Party::synthetic(&seat.name, control, &seat.name, hz, colour, seat.case.relay).engine
    };
    engine.send(Command::Join(JoinTarget::Call(seat.call.as_str().into())));
    engine.send(Command::Camera(seat.case.video));

    let mut view = engine.view();
    tokio::time::timeout(
        Duration::from_secs(60),
        view.wait_for(|view| view.phase == Phase::Live),
    )
    .await
    .map_err(|_| format!("{} never joined: {:?}", seat.name, engine.view().borrow()))?
    .map_err(|error| error.to_string())?;
    if seat.case.video {
        engine.send(Command::Camera(true));
    }

    fs::create_dir_all(&seat.out).map_err(|error| error.to_string())?;
    let path = seat.out.join(format!("{}.csv", seat.name));
    let mut file = fs::File::create(&path).map_err(|error| error.to_string())?;
    writeln!(
        file,
        "second,memory,cpu,bytes_in,bytes_out,live,pictures,dropped"
    )
    .map_err(|error| error.to_string())?;
    let mut meter = ProcessMeter::new(std::process::id());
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
            // Two people fill the window. More share it.
            let size = if tiles.len() > 1 {
                (640, 360)
            } else {
                (1280, 720)
            };
            for tile in tiles {
                engine.send(Command::Show(tile, Some(size)));
            }
        }
        let link = engine.link();
        let pictures = engine.picture_stats();
        let (memory, cpu) = meter.read().unwrap_or_default();
        let row = Row {
            second: at,
            memory,
            cpu,
            bytes_in: link.bytes_received,
            bytes_out: link.bytes_sent,
            live: view.borrow().phase == Phase::Live,
            pictures: pictures.converted,
            dropped: pictures.dropped,
        };
        write_row(&mut file, &row).map_err(|error| error.to_string())?;
        rows.push(row);
    }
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
        "{},{},{:.1},{},{},{},{},{}",
        row.second,
        row.memory,
        row.cpu,
        row.bytes_in,
        row.bytes_out,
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
    /// `None` when the server's process wasn't given.
    pub sfu: Option<Summary>,
    /// Cores that the server may use.
    pub sfu_cores: f32,
    pub clients: Vec<Summary>,
}

pub struct Bench {
    pub case: Case,
    pub sfu_pid: Option<u32>,
    pub sfu_cores: f32,
    pub interface: String,
    pub out: PathBuf,
}

/// Runs a whole case on one machine: a process for each participant, and the
/// server watched from outside.
pub async fn run(bench: Bench) -> Result<(), String> {
    let out = bench.out.join(bench.case.name());
    fs::create_dir_all(&out).map_err(|error| error.to_string())?;
    let call = format!("bench-{}", now_ms());
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut clients = vec![];
    for index in 0..bench.case.participants {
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
                bytes_in,
                bytes_out,
                live: true,
                ..Row::default()
            });
        }
        at += 1;
    }
    let mut summaries = vec![];
    for (index, mut client) in clients.into_iter().enumerate() {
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
        sfu: (!rows.is_empty()).then(|| summarise(&rows)),
        sfu_cores: bench.sfu_cores,
        clients: summaries,
    };
    save(&out.join("report.json"), &report)?;
    println!("{}", describe(&report));
    // A short run proves that the harness works, not that the limits hold.
    match failures(&report) {
        failures if failures.is_empty() => Ok(()),
        failures => Err(failures.join("\n")),
    }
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
            "  p{index}: {:.0} MiB peak, {:.0}% CPU, {:.2} Mbps in, {:.2} Mbps out, \
             {} pictures ({} dropped), {} disconnects",
            client.peak_memory as f64 / MIB,
            client.mean_cpu,
            client.bytes_in as f64 * 8.0 / 1e6 / client.seconds.max(1) as f64,
            client.bytes_out as f64 * 8.0 / 1e6 / client.seconds.max(1) as f64,
            client.pictures,
            client.dropped,
            client.interruptions,
        ));
    }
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
        let path = entry
            .map_err(|error| error.to_string())?
            .path()
            .join("report.json");
        if let Ok(text) = fs::read_to_string(&path) {
            reports.push(
                serde_json::from_str(&text)
                    .map_err(|error| format!("{}: {error}", path.display()))?,
            );
        }
    }
    if reports.is_empty() {
        return Err(format!("no reports in {}", directory.display()));
    }
    reports.sort_by_key(|report| report.case.name());
    Ok(table(&reports, rates))
}

/// The server's traffic is what the participants measured on the wire: what they
/// received left it, and what they sent entered it. TURN runs inside the
/// server and its second hop never leaves the machine, so a relayed case counts
/// once here too.
fn table(reports: &[Report], rates: &Rates) -> String {
    let currency = &rates.currency;
    let mut out = format!(
        "Rates: {:.4} {currency} per server hour, {:.4} {currency} per GiB out, \
         {:.4} {currency} per GiB in.\n\n\
         | Case | Seconds | In (Mbps) | Out (Mbps) | Peak out (Mbps) | GiB per participant-hour | \
         Server CPU | Server memory | Traffic cost per participant-hour | Disconnects |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
        rates.server_per_hour, rates.egress_per_gib, rates.ingress_per_gib
    );
    for report in reports {
        let seconds = report.case.seconds.max(1) as f64;
        let input: u64 = report.clients.iter().map(|client| client.bytes_out).sum();
        let output: u64 = report.clients.iter().map(|client| client.bytes_in).sum();
        let peak: f64 = report
            .clients
            .iter()
            .map(|client| client.peak_mbps_in)
            .sum();
        let disconnects: u32 = report.clients.iter().map(|c| c.interruptions).sum();
        let hours = seconds / 3_600.0 * f64::from(report.case.participants.max(1));
        let (in_gib, out_gib) = (input as f64 / GIB / hours, output as f64 / GIB / hours);
        let cost = in_gib * rates.ingress_per_gib + out_gib * rates.egress_per_gib;
        let (cpu, memory) =
            report
                .sfu
                .map_or(("not measured".into(), "not measured".into()), |sfu| {
                    (
                        format!("{:.0}%", sfu.busiest_minute_cpu / report.sfu_cores),
                        format!("{:.0} MiB", sfu.peak_memory as f64 / MIB),
                    )
                });
        out += &format!(
            "| {} | {seconds} | {:.2} | {:.2} | {peak:.2} | {:.3} | {cpu} | {memory} | \
             {cost:.4} {currency} | {disconnects} |\n",
            report.case.name(),
            input as f64 * 8.0 / 1e6 / seconds,
            output as f64 * 8.0 / 1e6 / seconds,
            in_gib + out_gib,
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
            sfu_cores: 2.0,
            clients: vec![client; 2],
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
        let text = table(&[report(1_800)], &rates);
        // Each took 1 GiB in half an hour: 2 GiB an hour out, 1 GiB in.
        assert!(text.contains("| 3.000 |"), "{text}");
        assert!(text.contains("| 0.2000 EUR |"), "{text}");
        assert!(text.contains("| 50% |"), "{text}");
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
