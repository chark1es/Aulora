//! What must be right on the machine itself. What the server sees from inside
//! its network is `aulora doctor`'s part.
use crate::{
    env_file::{EnvFile, check_private},
    host::{Folder, Machine},
    import,
    limits::{self, Usage},
    program, service, settings,
    update::Updater,
    vault,
};
use anyhow::{Context, bail, ensure};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr},
    path::Path,
};
use url::Url;

/// Docker is there, runs, and its Compose plugin is new enough.
pub fn docker(machine: &dyn Machine) -> anyhow::Result<()> {
    machine
        .docker(&["info", "--format", "{{.ServerVersion}}"], None)
        .map_err(|e| {
            let text = format!("{e:#}");
            e.context(if text.contains("permission denied") {
                "you may not use Docker. Run this with sudo, or add yourself to the group `docker` \
                 with `sudo usermod -aG docker $USER` and sign in again"
            } else {
                "Docker isn't usable. Start it first"
            })
        })?;
    let version = machine
        .docker(&["compose", "version", "--short"], None)
        .context(
            "Docker's Compose plugin is missing. See https://docs.docker.com/compose/install/linux/",
        )?;
    ensure!(
        new_enough(&version),
        "Docker Compose 2.24 or newer is needed, and this is {version}"
    );
    Ok(())
}

fn new_enough(version: &str) -> bool {
    let mut parts = version
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= (2, 24)
}

/// The public address, as the server insists on it.
pub fn site_url(text: &str) -> anyhow::Result<String> {
    let wrong = "the address must look like https://team.example.com, without a path";
    let url = Url::parse(text.trim()).map_err(|_| anyhow::anyhow!(wrong))?;
    let host = url.host_str().context(wrong)?;
    let local = ["localhost", "127.0.0.1"].contains(&host);
    ensure!(
        matches!(url.path(), "" | "/")
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        "{wrong}"
    );
    ensure!(
        url.scheme() == "https" || (local && url.scheme() == "http"),
        "the address must start with https://. Apps refuse to send passwords without it"
    );
    Ok(url.origin().ascii_serialization())
}

pub fn email(text: &str) -> anyhow::Result<String> {
    let text = text.trim();
    let sound = text.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty() && domain.contains('.') && !domain.starts_with('.')
    });
    ensure!(
        sound && !text.contains(char::is_whitespace),
        "that isn't an email address"
    );
    Ok(text.to_owned())
}

/// The sender of the server's mail, as the server insists on it.
pub fn sender(text: &str) -> anyhow::Result<String> {
    let text = text.trim();
    let address = match text.strip_suffix('>') {
        Some(rest) => rest.rsplit_once('<').map(|(_, address)| address),
        None => Some(text),
    };
    // Not every address has a dot, because a relay of one's own takes others too.
    let sound = |address: &str| {
        let parts = address.rsplit_once('@');
        parts.is_some_and(|(name, domain)| !name.is_empty() && !domain.is_empty())
            && !address.contains(char::is_whitespace)
    };
    ensure!(
        address.is_some_and(sound) && !text.contains(char::is_control),
        "the sender must look like `Aulora <aulora@example.com>`, or be an address alone"
    );
    Ok(text.to_owned())
}

/// A mail server's name, and its port if one stands behind it.
pub fn mail_server(text: &str) -> anyhow::Result<(String, Option<u16>)> {
    let text = text.trim();
    let wrong = "that must be the name of a mail server, such as smtp.example.com, or with its port \
                 smtp.example.com:587";
    // An IPv6 address has several.
    let (name, port) = match text.split_once(':') {
        Some((name, port)) if !port.contains(':') => {
            let port = port.parse::<u16>().ok();
            let port = port.filter(|port| *port > 0).context(wrong)?;
            (name, Some(port))
        }
        _ => (text, None),
    };
    let fits = |c: char| c.is_ascii_alphanumeric() || "-._:[]".contains(c);
    ensure!(!name.is_empty() && name.chars().all(fits), wrong);
    Ok((name.to_owned(), port))
}

const GB: u64 = 1024 * 1024 * 1024;

/// What Docker's machine has too little of, with room for so many more bytes than an empty
/// server needs.
pub fn scarce(machine: &dyn Machine, more: u64) -> Vec<String> {
    let format = "{{.MemTotal}} {{.NCPU}} {{.DockerRootDir}}";
    let facts = machine.docker(&["info", "--format", format], None);
    let facts = facts.unwrap_or_default();
    let mut facts = facts.splitn(3, ' ');
    let mut number = || facts.next().and_then(|text| text.parse::<u64>().ok());
    let (memory, processors) = (number(), number());
    let mut found = Vec::new();
    // A machine that is sold with 4 GB has a little less.
    if let Some(memory) = memory.filter(|memory| *memory < 7 * GB / 2) {
        found.push(format!(
            "Docker has {:.1} GB of memory, and 4 are advised. With less, services are ended when \
             many people are there",
            memory as f64 / GB as f64
        ));
    }
    if processors == Some(1) {
        found.push("Docker has one processor, and two are advised. Everything takes longer".into());
    }
    let free = facts.next().and_then(|root| machine.free(Path::new(root)));
    let needed = 10 * GB + more;
    if let Some(free) = free.filter(|free| *free < needed) {
        found.push(format!(
            "{} GB are free on Docker's disk, and {} are advised. A full disk stops the server",
            free / GB,
            needed.div_ceil(GB)
        ));
    }
    found
}

/// What the server asks of the first owner's password. It would refuse another
/// one too, but only at its start, which then fails.
pub fn owner_password(text: &str) -> anyhow::Result<String> {
    let length = text.chars().count();
    let has = |kind: fn(&char) -> bool| usize::from(text.chars().any(|c| kind(&c)));
    let kinds = has(char::is_ascii_lowercase)
        + has(char::is_ascii_uppercase)
        + has(char::is_ascii_digit)
        + has(|c| !c.is_ascii_alphanumeric());
    ensure!(
        (8..=128).contains(&length) && (length >= 16 || kinds >= 3),
        "a password needs 8 characters with three of lower case, upper case, numbers and symbols, \
         or 16 characters of any kind, and at most 128"
    );
    Ok(text.to_owned())
}

/// The setting with the root key of `local`. A server from 1.x can have the
/// older one, and gets no other, because its data is sealed with it.
pub fn root_key(env: &EnvFile) -> Option<&'static str> {
    ["AULORA_ENCRYPTION_KEY", "INSTANCE_SECRET"]
        .into_iter()
        .find(|name| env.get(name).is_some())
}

/// The host name in an address.
fn host(address: &str) -> Option<String> {
    Some(Url::parse(address).ok()?.host_str()?.to_owned())
}

/// Whether the proxy takes both for the same name.
pub fn same_host(one: &str, other: &str) -> bool {
    let plain = |name: &str| name.trim_end_matches('.').to_ascii_lowercase();
    plain(one) == plain(other)
}

fn profiles_of(env: &EnvFile) -> impl Iterator<Item = &str> {
    let profiles = env.get("COMPOSE_PROFILES").unwrap_or_default();
    profiles
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

pub fn has_profile(env: &EnvFile, name: &str) -> bool {
    profiles_of(env).any(|profile| profile == name)
}

/// `LIVEKIT_VIDEO_CODECS` as Compose puts it into LiveKit's list, from that form or
/// from short names. LiveKit doesn't start with a list that it can't read.
pub fn video_codecs(text: &str) -> Result<String, &'static str> {
    let mut names: Vec<String> = Vec::new();
    for part in text.split(',') {
        let name = part.trim().to_ascii_lowercase();
        let name = name.strip_prefix("mime:").unwrap_or(&name).trim();
        let name = name.strip_prefix("video/").unwrap_or(name);
        if !["vp8", "vp9", "av1", "h264"].contains(&name) {
            return Err("may only name vp8, vp9, av1 and h264, with commas between them");
        }
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    if names.first().is_none_or(|name| name != "vp8") {
        return Err("must begin with vp8, because every camera uses it");
    }
    let names: Vec<_> = names.iter().map(|n| format!("mime: video/{n}")).collect();
    Ok(names.join(", "))
}

/// Addresses that lead nowhere on the Internet, also those that providers and VPNs
/// share. The relay's command knows the same.
fn is_private(ip: &Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    let shared = a == 100 && (64..128).contains(&b);
    ip.is_private() || ip.is_loopback() || ip.is_link_local() || shared
}

/// The address that apps send media to, if it is certain without asking anyone
/// outside. Behind a router nobody here can see it.
pub fn own_address(machine: &dyn Machine, env: &EnvFile) -> Option<Ipv4Addr> {
    let own = machine.own_address();
    if let Some(public) = own.filter(|ip| !is_private(ip)) {
        return Some(public);
    }
    let site = env.get("AULORA_SITE_URL").and_then(host)?;
    let mut found = machine.addresses(&site).into_iter();
    found.find_map(|address| match address {
        // Nobody but this machine itself uses such a server.
        IpAddr::V4(ip) if ip.is_loopback() => own,
        IpAddr::V4(ip) if machine.owns(ip) => Some(ip),
        _ => None,
    })
}

/// Why apps would get a wrong address for the media of calls, as far as this machine
/// can see it.
pub fn wrong_address(machine: &dyn Machine, env: &EnvFile) -> Option<String> {
    if !has_profile(env, "calls") {
        return None;
    }
    if let Some(node) = env.get("NODE_IP") {
        let node: Ipv4Addr = node.parse().ok()?;
        return (is_private(&node) && !machine.owns(node)).then(|| {
            format!(
                "NODE_IP is {node}, and this machine has no such address. If it got another one, \
                 set that, or calls stay silent"
            )
        });
    }
    // Then LiveKit asks this server, and hears the address of the router.
    env.get("LIVEKIT_STUN_SERVERS")?;
    let site = env.get("AULORA_SITE_URL").and_then(host)?;
    let found: Vec<Ipv4Addr> = machine
        .addresses(&site)
        .into_iter()
        .filter_map(|address| match address {
            IpAddr::V4(address) => Some(address),
            IpAddr::V6(_) => None,
        })
        .collect();
    let one = found.first().filter(|_| found.iter().all(is_private))?;
    Some(format!(
        "{site} leads to {one}, which is a private address, and NODE_IP isn't set. LiveKit then \
         tells apps the address of your Internet connection, and calls stay silent. Set NODE_IP \
         to this machine's own address in that network"
    ))
}

/// Every problem of the settings at once, in plain words.
pub fn problems(env: &EnvFile) -> Vec<String> {
    let mut problems = Vec::new();
    let get = |name: &str| env.get(name);
    match get("AULORA_SITE_URL").map(site_url) {
        None => problems.push("AULORA_SITE_URL is missing. It is the public address".into()),
        Some(Err(e)) => problems.push(format!("AULORA_SITE_URL: {e:#}")),
        Some(Ok(_)) => {}
    }
    if let Some(Err(e)) = get("AULORA_EMAIL_FROM").map(sender) {
        problems.push(format!("AULORA_EMAIL_FROM: {e:#}"));
    }
    match get("SMTP_HOST").map(|host| (host, mail_server(host))) {
        Some((_, Err(e))) => problems.push(format!("SMTP_HOST: {e:#}")),
        Some((host, Ok((_, Some(_))))) => problems.push(format!(
            "SMTP_HOST is {host}. The port belongs into SMTP_PORT, and there is another one there"
        )),
        _ => {}
    }
    if let Some(Err(e)) = get("OWNER_EMAIL").map(email) {
        problems.push(format!("OWNER_EMAIL: {e:#}"));
    }
    if let Some(password) = env.exact("OWNER_PASSWORD") {
        if let Err(e) = owner_password(password) {
            problems.push(format!("OWNER_PASSWORD: {e:#}"));
        }
        if get("OWNER_EMAIL").is_none() {
            problems.push("OWNER_PASSWORD needs OWNER_EMAIL, the address of its account".into());
        }
    }
    // These become a part of an address, or of another program's file. The
    // installer makes up fitting ones, and people can bring others.
    for (name, also) in [
        ("POSTGRES_PASSWORD", "-_.~"),
        ("AULORA_DB_OWNER_PASSWORD", "-_.~"),
        ("AULORA_DB_SERVER_PASSWORD", "-_.~"),
        ("AULORA_DB_BACKUP_PASSWORD", "-_.~"),
        ("LIVEKIT_API_KEY", "-_.~+/="),
        ("LIVEKIT_API_SECRET", "-_.~+/="),
        ("TURN_SECRET", "-_.~+/="),
    ] {
        let fits = |c: char| c.is_ascii_alphanumeric() || also.contains(c);
        if !env.exact(name).unwrap_or_default().chars().all(fits) {
            problems.push(format!(
                "{name} may only have letters without accents, digits and {also}"
            ));
        }
    }
    if get("AULORA_EMAIL_FROM").is_none() {
        problems.push("AULORA_EMAIL_FROM is missing. It is the sender of the server's mail".into());
    }
    if get("SMTP_HOST").is_none() && get("RESEND_API_KEY").is_none() {
        problems.push(
            "SMTP_HOST is missing. Without a mail relay nobody can verify an address or reset a \
             password, so the server doesn't open without one. Most mail providers name theirs \
             under \"SMTP\" or \"mail program\". With Resend set RESEND_API_KEY and not this"
                .into(),
        );
    }
    if get("SMTP_TLS") == Some("none") && get("SMTP_USER").is_some() {
        problems.push(
            "SMTP_TLS is none, which would send the relay's password unencrypted. Use starttls \
             or implicit"
                .into(),
        );
    }
    let local = get("AULORA_EKM_PROVIDER").is_none_or(|provider| provider == "local");
    if local && root_key(env).is_none() {
        problems
            .push("AULORA_ENCRYPTION_KEY is missing. If data exists, put the old key back".into());
    }
    match get("AULORA_TLS") {
        None | Some("off") => {}
        Some("on") if get("AULORA_TLS_DIR").is_some() => {}
        Some("on") => problems.push("AULORA_TLS is on, and AULORA_TLS_DIR is missing".into()),
        Some(_) => problems.push("AULORA_TLS must be on or off".into()),
    }
    let old_hosts = get("AULORA_LEGACY_HOSTS").unwrap_or_default();
    let is_old = |name: &str| old_hosts.split(' ').any(|old| same_host(old, name));
    let own = get("AULORA_SITE_URL").and_then(host);
    if own.as_deref().is_some_and(is_old) {
        problems.push(
            "AULORA_LEGACY_HOSTS has the host name of AULORA_SITE_URL. Take it out. Old apps are \
             answered there anyway, and an old name serves nothing else"
                .into(),
        );
    }
    if let Some(origin) = get("AULORA_LEGACY_ORIGIN") {
        match host(origin) {
            None => problems.push(
                "AULORA_LEGACY_ORIGIN must be the old Convex address, such as \
                 https://convex.example.com"
                    .into(),
            ),
            Some(old) => {
                let served = is_old(&old) || own.is_some_and(|own| same_host(&own, &old));
                if !served {
                    problems.push(
                        "AULORA_LEGACY_ORIGIN has a host name that isn't in AULORA_LEGACY_HOSTS, \
                         so old apps wouldn't learn that they must update"
                            .into(),
                    );
                }
            }
        }
    }
    problems.extend(crate::push::problems(env));
    for name in env.names() {
        let limit = name
            .strip_suffix("_MEMORY_LIMIT")
            .or(name.strip_suffix("_CPUS"));
        let ours = limit.is_some_and(|start| limits::SERVICES.iter().any(|(_, s)| *s == start));
        if let Some(value) = get(name).filter(|_| ours)
            && let Some(why) = limits::malformed(name, value)
        {
            problems.push(format!("{name} {why}"));
        }
    }
    match get("LIVEKIT_VIDEO_CODECS").map(|codecs| (codecs, video_codecs(codecs))) {
        Some((_, Err(why))) => problems.push(format!("LIVEKIT_VIDEO_CODECS {why}")),
        Some((codecs, Ok(form))) if form != codecs => problems.push(format!(
            "LIVEKIT_VIDEO_CODECS has to be written as `{form}`. auloractl install does that"
        )),
        _ => {}
    }
    if let Some(servers) = get("LIVEKIT_STUN_SERVERS") {
        let sound = |server: &str| {
            let parts = server.trim().rsplit_once(':');
            parts.is_some_and(|(name, port)| {
                let fits = |c: char| c.is_ascii_alphanumeric() || ".-".contains(c);
                !name.is_empty() && name.chars().all(fits) && port.parse().is_ok_and(|p: u16| p > 0)
            })
        };
        if !servers.split(',').all(sound) {
            problems.push(
                "LIVEKIT_STUN_SERVERS must be names with a port, such as stun.example.com:3478, \
                 with commas between them"
                    .into(),
            );
        }
    }
    let on = |name: &str| has_profile(env, name);
    if on("calls") && get("NODE_IP").is_none() && get("LIVEKIT_STUN_SERVERS").is_none() {
        // Whoever installs from a script reads only this.
        let others: Vec<_> = profiles_of(env)
            .filter(|name| !["calls", "turn"].contains(name))
            .collect();
        problems.push(format!(
            "calls are on, and nobody knows the address that apps send sound and pictures to. \
             Behind a router or the NAT of a cloud it can't be seen from here. Do one of these:\n    \
             With calls: add the option  --set NODE_IP=<public IPv4 address>\n      \
             or this line to the answers or .env:  NODE_IP=<public IPv4 address>\n      \
             The router has to pass 7881/tcp and 7882/udp on to this machine.\n    \
             Without calls: leave out --calls and --relay. If the answers or .env turn them on, \
             add\n      --set COMPOSE_PROFILES={} --set LIVEKIT_API_URL=",
            others.join(",")
        ));
    }
    if on("calls") && (get("LIVEKIT_API_SECRET").is_none() || get("LIVEKIT_API_URL").is_none()) {
        problems.push("calls are on, and LIVEKIT_API_SECRET or LIVEKIT_API_URL is missing".into());
    }
    if on("turn") && (get("TURN_SECRET").is_none() || get("TURN_URLS").is_none()) {
        problems.push("the call relay is on, and TURN_SECRET or TURN_URLS is missing".into());
    }
    if on("transcriber") && get("TRANSCRIBER_TOKEN").is_none() {
        problems.push(
            "the transcriber is on, and TRANSCRIBER_TOKEN is missing. Run auloractl transcriber on"
                .into(),
        );
    }
    problems.extend(crate::push_relay::problems(env));
    let secure = get("TURN_URLS").is_some_and(|urls| urls.contains("turns:"));
    if on("turn") && secure && get("AULORA_TLS") != Some("on") {
        problems.push(
            "TURN_URLS offers a relay over TLS (turns:), and the bundled relay has a certificate \
             only if AULORA_TLS is on"
                .into(),
        );
    }
    let node = get("NODE_IP").map(|text| text.parse::<std::net::Ipv4Addr>());
    if let Some(Err(_)) = node {
        problems.push("NODE_IP must be one IPv4 address, such as 192.168.1.20".into());
    }
    if get("BACKUP_S3_ENDPOINT_URL").is_some()
        && (get("BACKUP_S3_ACCESS_KEY").is_none() || get("BACKUP_S3_SECRET_KEY").is_none())
    {
        problems.push(
            "the second copy of backups needs BACKUP_S3_ACCESS_KEY and BACKUP_S3_SECRET_KEY".into(),
        );
    }
    if let Some(second) = get("BACKUP_S3_ENDPOINT_URL") {
        // Without these, the Compose file takes the bundled store.
        let files = (
            get("S3_ENDPOINT_URL").unwrap_or("http://minio:9000"),
            get("S3_BUCKET").unwrap_or("aulora"),
        );
        let second = (second, get("BACKUP_BUCKET").unwrap_or("aulora-backups"));
        if is_same_bucket(files, second) {
            problems.push(SAME_BUCKET.into());
        }
    }
    problems
}

/// Why the second copy of backups can't be where the files are.
pub const SAME_BUCKET: &str = "the second copy of backups would be in the bucket that also has the \
     uploaded files. Every backup copies that bucket, so each would contain all the ones before, \
     and they would never stop growing. Give BACKUP_BUCKET and BACKUP_S3_ENDPOINT_URL a bucket that \
     is for backups only, best at another provider";

/// Whether two addresses, each with a bucket, are the same one. A store with two names isn't
/// noticed here, but by the backup itself before it copies anything.
pub fn is_same_bucket(one: (&str, &str), other: (&str, &str)) -> bool {
    let place = |(endpoint, bucket): (&str, &str)| {
        let url = Url::parse(endpoint.trim()).ok()?;
        let host = url.host_str()?.trim_end_matches('.').to_owned();
        let path = format!("{}/{bucket}", url.path());
        let path = path.split('/').filter(|part| !part.is_empty());
        let path: Vec<String> = path.map(str::to_owned).collect();
        Some(if host.ends_with(".amazonaws.com") {
            // Each region has several names, and no two buckets there have the same one.
            ("amazonaws.com".into(), None, path)
        } else {
            // Nothing for the usual port of http and of https, which lead to the same store.
            (host, url.port(), path)
        })
    };
    let (Some((host, port, path)), Some((there, its_port, its_path))) = (place(one), place(other))
    else {
        return false;
    };
    // An address can name the bucket already, and then the other name is only a folder in it.
    let shorter = path.len().min(its_path.len());
    host == there && port == its_port && path[..shorter] == its_path[..shorter]
}

/// Settings that nothing reads, which are often typing mistakes.
pub fn unknown(env: &EnvFile) -> Vec<String> {
    env.names()
        .filter(|name| settings::find(name).is_none())
        .map(str::to_owned)
        .collect()
}

/// Whether backups and Docker's data share a disk. `None` if this machine
/// can't tell, as on macOS and Windows, where Docker has a disk of its own.
fn same_disk(backups: &Path, docker: &Path) -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let of = |path: &Path| std::fs::metadata(path).ok().map(|meta| meta.dev());
        Some(of(backups)? == of(docker)?)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (backups, docker);
        None
    }
}

fn backups(machine: &dyn Machine, env: &EnvFile) -> anyhow::Result<()> {
    if env.get("BACKUP_S3_ENDPOINT_URL").is_some() {
        return Ok(());
    }
    let Some(path) = env.get("BACKUP_PATH") else {
        bail!(
            "every backup is on the disk that also holds the data. Set BACKUP_S3_ENDPOINT_URL, or \
             BACKUP_PATH to a folder on another disk"
        );
    };
    let root = machine.docker(&["info", "--format", "{{.DockerRootDir}}"], None)?;
    match same_disk(Path::new(path), Path::new(&root)) {
        Some(true) => bail!("BACKUP_PATH is on the disk that also holds the data"),
        Some(false) if env.get("BACKUP_SEPARATE_DISK") != Some("true") => {
            bail!("BACKUP_PATH is on another disk. Set BACKUP_SEPARATE_DISK=true to say so")
        }
        _ => Ok(()),
    }
}

/// The services that still run with other settings than the files have now. A
/// service reads them only when it is made, so `docker compose restart` after a
/// change does nothing.
fn stale(machine: &dyn Machine) -> anyhow::Result<Vec<String>> {
    let running = machine.docker(&["compose", "ps", "--quiet"], None)?;
    let running: Vec<&str> = running.split_whitespace().collect();
    if running.is_empty() {
        return Ok(Vec::new());
    }
    // Compose keeps a digest of what it made a container from, and tells it again.
    let format = "{{index .Config.Labels \"com.docker.compose.service\"}} \
                  {{index .Config.Labels \"com.docker.compose.config-hash\"}}";
    let inspect = [&["inspect", "--format", format][..], &running].concat();
    let made = machine.docker(&inspect, None)?;
    let wanted = machine.docker(&["compose", "config", "--hash", "*"], None)?;
    let pairs = |text: &str| -> BTreeMap<String, String> {
        let pairs = text.lines().filter_map(|line| line.trim().split_once(' '));
        pairs.map(|(a, b)| (a.to_owned(), b.to_owned())).collect()
    };
    let wanted = pairs(&wanted);
    let differs = |(name, digest): &(String, String)| wanted.get(name).is_some_and(|w| w != digest);
    let made = pairs(&made).into_iter().filter(differs);
    Ok(made.map(|(name, _)| name).collect())
}

/// Services that reached a limit, or that ended and were started again. The server
/// looks at itself, in `aulora doctor`.
fn strained(machine: &dyn Machine) -> anyhow::Result<Vec<String>> {
    let running = machine.docker(&["compose", "ps", "--quiet"], None)?;
    let running: Vec<&str> = running.split_whitespace().collect();
    if running.is_empty() {
        return Ok(Vec::new());
    }
    let format = "{{.Id}} {{index .Config.Labels \"com.docker.compose.service\"}} \
                  {{.RestartCount}}";
    let facts = machine.docker(
        &[&["inspect", "--format", format][..], &running].concat(),
        None,
    )?;
    let mut found = Vec::new();
    for line in facts.lines() {
        let [id, service, restarts] = line.split(' ').collect::<Vec<_>>()[..] else {
            continue;
        };
        if restarts != "0" {
            found.push(format!(
                "{service} ended and was started again, {restarts} times. See: docker compose \
                 logs {service}"
            ));
        }
        let Some(setting) = limits::setting(service).filter(|_| service != "server") else {
            continue;
        };
        // An image without any program can't say it.
        let read = [&["exec", id, "cat"][..], &limits::FILES].concat();
        let usage = machine.docker(&read, None).ok();
        let usage = usage.and_then(|text| Usage::parse(&text));
        if let Some(problem) = usage.and_then(|usage| usage.problem(setting)) {
            found.push(format!("{service}: {problem}"));
        }
    }
    Ok(found)
}

/// The address from outside: name, certificate, proxy and the right server.
/// `Some` if it leads to this server, which isn't ready, and says why.
pub fn reached(machine: &dyn Machine, env: &EnvFile) -> anyhow::Result<Option<String>> {
    let site = env.get("AULORA_SITE_URL").unwrap_or_default();
    let reply = machine
        .ask(&format!("{site}/v2/config"))
        .map_err(|e| anyhow::anyhow!("{site} can't be reached from here: {e:#}"))?;
    let body: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    match reply.status {
        200 if body["apiVersion"] == 2 => Ok(None),
        // Our proxy and our server both say it like this.
        503 if body["code"] == "unavailable" => {
            let ready = machine.ask(&format!("{site}/health/ready"));
            let ready = ready
                .ok()
                .and_then(|r| serde_json::from_slice(&r.body).ok());
            let ready: Value = ready.unwrap_or_default();
            let why = [&ready, &body]
                .into_iter()
                .find_map(|v| v["message"].as_str());
            Ok(Some(why.unwrap_or("it gives no reason").to_owned()))
        }
        300..=399 => {
            let to = reply.location.as_deref().unwrap_or("another address");
            bail!(
                "{site} sends visitors on to {to}. Apps don't follow that, because they would send \
                 passwords there. Set AULORA_SITE_URL to the address that answers itself"
            )
        }
        status @ (502..=504 | 520..=527) => bail!(
            "a proxy in front of Aulora answers with {status}, because it doesn't reach the \
             server behind it. It must send visitors to the bundled proxy, at {}",
            bound(env)
        ),
        status @ (401 | 403 | 407) => bail!(
            "something in front of Aulora refuses with {status}, such as a firewall for websites or \
             a sign-in page. Apps can't pass that, so let them through to everything"
        ),
        status => bail!(
            "something else answers at {site}, with {status}. Either another website has this \
             address, or a proxy in front passes only a part of it. It must pass everything, also \
             /v2/ and WebSockets"
        ),
    }
}

/// Where the bundled proxy listens, for whoever stands in front of it.
pub fn bound(env: &EnvFile) -> &str {
    let tls = env.get("AULORA_TLS") == Some("on");
    let (name, default) = if tls {
        ("AULORA_HTTPS_BIND", "127.0.0.1:8443")
    } else {
        ("AULORA_HTTP_BIND", "127.0.0.1:8080")
    };
    env.get(name).unwrap_or(default)
}

/// Runs every check, says each result, and returns whether nothing is broken.
pub fn all(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<bool> {
    let mut good = true;
    let mut tell = |what: &str, result: anyhow::Result<()>, broken: bool| match result {
        Ok(()) => machine.say(&format!("ok       {what}")),
        Err(e) => {
            good &= !broken;
            let mark = if broken { "BROKEN " } else { "warning" };
            machine.say(&format!("{mark}  {what}: {e:#}"));
        }
    };
    tell("docker", docker(machine), true);
    let env = folder.load()?;
    tell("secrets", check_private(&folder.env()), true);
    let list = |list: Vec<String>, what: &str| {
        if list.is_empty() {
            Ok(())
        } else {
            Err(anyhow::anyhow!(
                "{what}{}",
                list.join("\n                   ")
            ))
        }
    };
    tell("settings", list(problems(&env), ""), true);
    tell("names", list(unknown(&env), "nothing reads these: "), false);
    let updater = Updater {
        machine,
        folder,
        progress: &|_| {},
    };
    if let Err(e) = updater.undisturbed() {
        tell("updates and restores", Err(e), true);
    }
    match stale(machine) {
        Ok(services) if services.is_empty() => {}
        Ok(services) => tell(
            "changed settings",
            Err(anyhow::anyhow!(
                "these run without the last changes: {}. Run auloractl install",
                services.join(", ")
            )),
            false,
        ),
        Err(e) => tell("changed settings", Err(e), false),
    }
    match strained(machine) {
        Ok(found) => tell("limits", list(found, ""), false),
        Err(e) => tell("limits", Err(e), false),
    }
    if vault::is_closed(machine, &env) {
        let why = "it is closed. The server goes on until its next start and then waits. Run \
                   auloractl vault unseal";
        tell("vault", Err(anyhow::anyhow!(why)), false);
    }
    let has_key = vault::is_needed(&env);
    if has_key && !vault::is_on(&env) {
        let why = "a root key is in the bundled Vault, and COMPOSE_PROFILES doesn't name it. Then \
                   nothing starts it or copies its storage for the backups. Run auloractl install";
        tell("vault", Err(anyhow::anyhow!(why)), true);
    }
    if has_key || vault::is_on(&env) {
        tell("vault in backups", vault::in_backups(machine), false);
    }
    if let Some(why) = service::warning(folder.path()) {
        tell("updates from the app", Err(anyhow::anyhow!(why)), false);
    }
    if let Some(why) = program::behind(folder) {
        tell("auloractl", Err(anyhow::anyhow!(why)), false);
    }
    if let Some(why) = wrong_address(machine, &env) {
        tell("calls", Err(anyhow::anyhow!(why)), false);
    }
    tell("backup disk", backups(machine, &env), false);
    tell("room", list(scarce(machine, 0), ""), false);
    let address = reached(machine, &env);
    if let Ok(Some(why)) = &address {
        machine.say(&format!(
            "warning  public address: it leads here, and the server isn't ready: {why}"
        ));
    } else {
        tell("public address", address.map(drop), true);
    }
    let mut inside = machine.show(&["compose", "exec", "-T", "server", "/aulora", "doctor"]);
    if inside.is_err()
        && let Some(why) = import::refusal(machine)
    {
        inside = Err(anyhow::anyhow!(why));
    }
    tell("server", inside, true);
    Ok(good)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_machine_is_named() {
        use crate::host::fake::Fake;
        let found = |facts: &'static str, free: Option<u64>, more: u64| {
            let fake = Fake::new(move |_| Ok(facts.into()));
            fake.free.set(free);
            scarce(&fake, more).join("\n")
        };
        let good = "4105113600 2 /var/lib/docker";
        assert_eq!(found(good, Some(11 * GB), 0), "");
        assert_eq!(found(good, None, 0), "");
        assert_eq!(found("", Some(0), 0), "", "Docker says nothing");
        let disk = found(good, Some(11 * GB), 5 * GB);
        assert!(disk.contains("11 GB are free") && disk.contains("15 are advised"));
        let small = found("1033113600 1 /var/lib/docker", None, 0);
        assert!(small.contains("1.0 GB of memory") && small.contains("one processor"));
    }

    #[test]
    fn mail_settings_are_checked_before_the_server_reads_them() {
        for good in [
            "a@example.com",
            "Aulora <a@example.com>",
            "\"A, B\" <a@example.com>",
        ] {
            assert_eq!(sender(good).unwrap(), good);
        }
        for bad in [
            "Aulora",
            "Aulora <aulora>",
            "a@example.com>",
            "Aulora <a b@example.com>",
        ] {
            assert!(sender(bad).is_err(), "{bad}");
        }
        let of = |text: &str| mail_server(text).ok();
        let name = || "smtp.example.com".to_owned();
        assert_eq!(of("smtp.example.com"), Some((name(), None)));
        assert_eq!(of(" smtp.example.com:2525 "), Some((name(), Some(2525))));
        assert_eq!(of("[2001:db8::1]"), Some(("[2001:db8::1]".into(), None)));
        for bad in [
            "",
            "https://smtp.example.com",
            "smtp.example.com:mail",
            "a b",
            ":587",
        ] {
            assert!(of(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn every_answer_of_the_public_address_has_its_own_words() {
        use crate::host::{Reply, fake::Fake};
        const SITE: &str = "https://team.example.com";
        let mut env = EnvFile::default();
        env.set("AULORA_SITE_URL", SITE);
        let fake = Fake::new(|_| Ok(String::new()));
        let answer = |path: &str, status, body: &str, location: Option<&str>| {
            let reply = Reply {
                status,
                location: location.map(str::to_owned),
                body: body.into(),
            };
            fake.replies
                .borrow_mut()
                .insert(format!("{SITE}{path}"), reply);
        };
        let silent = reached(&fake, &env).unwrap_err().to_string();
        assert!(silent.contains("can't be reached") && silent.contains("in time"));
        answer("/v2/config", 200, r#"{"apiVersion": 2}"#, None);
        assert_eq!(reached(&fake, &env).unwrap(), None);

        let waiting = r#"{"code": "unavailable", "message": "The server is starting."}"#;
        answer("/v2/config", 503, waiting, None);
        let why = reached(&fake, &env).unwrap().unwrap();
        assert!(why.contains("is starting"));
        let sealed = r#"{"code": "unavailable", "message": "Vault is sealed"}"#;
        answer("/health/ready", 503, sealed, None);
        assert_eq!(reached(&fake, &env).unwrap().unwrap(), "Vault is sealed");

        for (status, body, location, words) in [
            (503, "<h1>Service Unavailable</h1>", None, "doesn't reach"),
            (502, "", None, "127.0.0.1:8080"),
            (504, "", None, "doesn't reach"),
            (522, "", None, "doesn't reach"),
            (403, "", None, "firewall for websites"),
            (404, "<h1>Not Found</h1>", None, "another website"),
            (200, "<h1>Welcome</h1>", None, "another website"),
            (200, r#"{"apiVersion": 1}"#, None, "another website"),
            (
                301,
                "",
                Some("https://www.example.com/"),
                "https://www.example.com/",
            ),
        ] {
            answer("/v2/config", status, body, location);
            let error = reached(&fake, &env).unwrap_err().to_string();
            assert!(error.contains(words), "{status}: {error}");
            assert!(!error.contains("can't be reached"), "{error}");
        }
    }

    #[test]
    fn a_service_with_old_settings_is_named() {
        use crate::host::fake::Fake;
        let fake = Fake::new(|call| {
            Ok(if call == "compose ps --quiet" {
                "id1\nid2\nid3".into()
            } else if call.starts_with("inspect") {
                assert!(call.ends_with("id1 id2 id3"));
                "server aaa\nproxy bbb\nleftover ccc".into()
            } else if call == "compose config --hash *" {
                "backup zzz\nproxy bbb\nserver other".into()
            } else {
                String::new()
            })
        });
        assert_eq!(stale(&fake).unwrap(), ["server"]);
        let nothing = Fake::new(|_| Ok(String::new()));
        assert_eq!(stale(&nothing).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_service_that_reached_its_limit_is_named() {
        use crate::host::fake::Fake;
        let fake = Fake::new(|call| {
            Ok(if call == "compose ps --quiet" {
                "id1 id2 id3".into()
            } else if call.starts_with("inspect") {
                "id1 postgres 0\nid2 minio 2\nid3 server 0".into()
            } else if call.starts_with("exec id1 cat /sys/fs/cgroup/memory.max") {
                "1073741824\noom_kill 1\nanon 5\n".into()
            } else if call.starts_with("exec id3") {
                panic!("the server looks at itself")
            } else {
                anyhow::bail!("it has no cat")
            })
        });
        let found = strained(&fake).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("postgres") && found[0].contains("POSTGRES_MEMORY_LIMIT"));
        assert!(found[1].contains("minio") && found[1].contains("2 times"));
        let mut env = EnvFile::default();
        let before = problems(&env).len();
        env.set("POSTGRES_MEMORY_LIMIT", "2gb");
        env.set("MINIO_CPUS", "2");
        assert_eq!(problems(&env).len(), before + 1);
    }

    #[test]
    fn compose_versions() {
        for good in ["2.24.0", "v2.24.1", "2.40.3-desktop.1", "5.0.0"] {
            assert!(new_enough(good), "{good}");
        }
        for bad in ["2.23.9", "1.29.2", "", "dev"] {
            assert!(!new_enough(bad), "{bad}");
        }
    }

    #[test]
    fn addresses() {
        assert_eq!(
            site_url(" https://Team.example.com/ ").unwrap(),
            "https://team.example.com"
        );
        assert_eq!(
            site_url("http://localhost:8080").unwrap(),
            "http://localhost:8080"
        );
        assert_eq!(
            site_url("https://a.example:8443").unwrap(),
            "https://a.example:8443"
        );
        for bad in [
            "team.example.com",
            "http://team.example.com",
            "https://team.example.com/chat",
            "https://me@team.example.com",
            "ftp://localhost",
            "",
        ] {
            assert!(site_url(bad).is_err(), "{bad}");
        }
        assert!(email("mira@example.com").is_ok());
        for bad in [
            "mira",
            "@example.com",
            "mira@",
            "mira@example",
            "a b@example.com",
        ] {
            assert!(email(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn codecs_have_one_form_that_livekit_reads() {
        for (given, form) in [
            ("vp8", "mime: video/vp8"),
            ("VP8, vp9,vp8", "mime: video/vp8, mime: video/vp9"),
            (
                "mime: video/vp8, mime:video/AV1",
                "mime: video/vp8, mime: video/av1",
            ),
            ("vp8,h264", "mime: video/vp8, mime: video/h264"),
        ] {
            assert_eq!(video_codecs(given).as_deref(), Ok(form));
            assert_eq!(video_codecs(form).as_deref(), Ok(form));
        }
        for bad in [
            "",
            "vp9,vp8",
            "vp8,",
            "vp8 vp9",
            "vp8], x: [y",
            "opus",
            "--synthetic",
        ] {
            assert!(video_codecs(bad).is_err(), "{bad}");
        }
        let mut env = EnvFile::default();
        let count = problems(&env).len();
        for (value, more) in [("mime: video/vp8", 0), ("vp8", 1), ("h264", 1)] {
            env.set("LIVEKIT_VIDEO_CODECS", value);
            assert_eq!(problems(&env).len(), count + more, "{value}");
        }
    }

    #[test]
    fn the_media_address_is_found_only_where_it_is_certain() {
        use crate::host::fake::Fake;
        let fake = Fake::new(|_| Ok(String::new()));
        let mut env = EnvFile::default();
        env.set("AULORA_SITE_URL", "https://team.example.com:8443");
        let look = |own: &str, leads_to: &str| {
            fake.own.set(own.parse().ok());
            let to: Vec<IpAddr> = leads_to.parse().ok().into_iter().collect();
            fake.names
                .borrow_mut()
                .insert("team.example.com".into(), to);
            own_address(&fake, &env).map(|ip| ip.to_string())
        };
        let is = |text: &str| Some(text.to_owned());
        // Its own public address, also while the name still leads to an old server.
        assert_eq!(look("203.0.113.7", "198.51.100.1"), is("203.0.113.7"));
        assert_eq!(look("203.0.113.7", ""), is("203.0.113.7"));
        // At home and in an office, and for a trial on one machine.
        assert_eq!(look("192.168.1.20", "192.168.1.20"), is("192.168.1.20"));
        assert_eq!(look("192.168.1.20", "127.0.0.1"), is("192.168.1.20"));
        // Behind a router the name can lead to it, or to some proxy on the way.
        assert_eq!(look("192.168.1.20", "203.0.113.7"), None);
        assert_eq!(look("100.64.0.9", "192.168.1.1"), None);
        assert_eq!(look("192.168.1.20", ""), None);
        assert_eq!(look("", "192.168.1.20"), None);
    }

    #[test]
    fn a_wrong_media_address_is_noticed() {
        use crate::host::fake::Fake;
        let fake = Fake::new(|_| Ok(String::new()));
        let mut env = EnvFile::default();
        env.set("AULORA_SITE_URL", "https://team.example.com:8443");
        env.set("COMPOSE_PROFILES", "calls,turn");
        let leads = |to: &[&str]| {
            let to = to.iter().map(|text| text.parse().unwrap()).collect();
            fake.names
                .borrow_mut()
                .insert("team.example.com".into(), to);
        };
        leads(&["192.168.1.20"]);
        assert_eq!(wrong_address(&fake, &env), None, "nobody is asked");
        env.set("LIVEKIT_STUN_SERVERS", "stun.example.com:3478");
        for private in ["192.168.1.20", "10.1.2.3", "172.20.0.1", "100.64.0.9"] {
            leads(&[private, "fd00::1"]);
            let why = wrong_address(&fake, &env).unwrap();
            assert!(why.contains(private) && why.contains("NODE_IP"), "{why}");
        }
        for other in [
            &["203.0.113.7"][..],
            &["203.0.113.7", "10.0.0.1"],
            &["fd00::1"],
            &[],
        ] {
            leads(other);
            assert_eq!(wrong_address(&fake, &env), None, "{other:?}");
        }
        // The router gave this machine another one.
        env.set("NODE_IP", "192.168.1.20");
        assert!(wrong_address(&fake, &env).unwrap().contains("192.168.1.20"));
        fake.own.set("192.168.1.20".parse().ok());
        assert_eq!(wrong_address(&fake, &env), None);
        // Behind a router, this machine can't see the public one.
        env.set("NODE_IP", "198.51.100.1");
        assert_eq!(wrong_address(&fake, &env), None);
        env.set("NODE_IP", "10.0.0.1");
        env.set("COMPOSE_PROFILES", "vault");
        assert_eq!(wrong_address(&fake, &env), None);
    }

    #[test]
    fn the_second_copy_never_goes_where_the_files_are() {
        let files = ("https://s3.example.com", "aulora");
        for (endpoint, bucket, same) in [
            ("https://s3.example.com", "aulora", true),
            ("https://S3.example.com./", "aulora", true),
            ("https://s3.example.com:443", "aulora", true),
            ("http://s3.example.com", "aulora", true),
            // The bucket is in the address, and the backups would be in a folder of it.
            ("https://s3.example.com/aulora", "backups", true),
            ("https://s3.example.com", "aulora-backups", false),
            ("https://s3.example.com:9000", "aulora", false),
            ("https://s3.example.com/other", "aulora", false),
            ("https://s3.example.org", "aulora", false),
            ("nonsense", "aulora", false),
        ] {
            let found = is_same_bucket(files, (endpoint, bucket));
            assert_eq!(found, same, "{endpoint} {bucket}");
            assert_eq!(
                is_same_bucket((endpoint, bucket), files),
                same,
                "{endpoint}"
            );
        }
        // Two addresses of one region.
        let amazon = |host: &str, bucket: &str| {
            let one = ("https://s3.eu-central-1.amazonaws.com", "aulora");
            is_same_bucket(one, (host, bucket))
        };
        assert!(amazon(
            "https://s3.dualstack.eu-central-1.amazonaws.com",
            "aulora"
        ));
        assert!(!amazon("https://s3.eu-central-1.amazonaws.com", "backups"));

        // As the installer sees it, also with what only the Compose file says.
        let mut env = EnvFile::default();
        env.set("BACKUP_S3_ENDPOINT_URL", "http://minio:9000");
        let refused = |env: &EnvFile| problems(env).iter().any(|it| it == SAME_BUCKET);
        assert!(!refused(&env), "it has a bucket of its own there");
        env.set("BACKUP_BUCKET", "aulora");
        assert!(refused(&env));
        env.set("S3_ENDPOINT_URL", "https://s3.example.com");
        assert!(!refused(&env));
        env.set("BACKUP_S3_ENDPOINT_URL", "https://s3.example.com/");
        assert!(refused(&env));
    }

    #[test]
    fn every_problem_is_named_and_no_value_is_repeated() {
        let mut env = EnvFile::default();
        assert_eq!(problems(&env).len(), 4);
        for (name, value) in [
            ("AULORA_SITE_URL", "https://team.example.com"),
            ("AULORA_EMAIL_FROM", "Aulora <a@example.com>"),
            ("SMTP_HOST", "smtp.example.com"),
            ("AULORA_ENCRYPTION_KEY", "x"),
        ] {
            env.set(name, value);
        }
        assert_eq!(problems(&env), Vec::<String>::new());
        env.set("SMTP_USER", "me");
        env.set("SMTP_PASSWORD", "hunter2");
        env.set("SMTP_TLS", "none");
        env.set("COMPOSE_PROFILES", "calls,turn");
        env.set("AULORA_TLS", "on");
        let silent = |env: &EnvFile| problems(env).iter().any(|p| p.contains("nobody knows"));
        assert!(silent(&env));
        // With what somebody can copy, and without turning anything else off.
        env.set("COMPOSE_PROFILES", "calls,vault,turn");
        let said = problems(&env).join("\n");
        for line in [
            "--set NODE_IP=<public IPv4 address>\n",
            "leave out --calls and --relay",
            "--set COMPOSE_PROFILES=vault --set LIVEKIT_API_URL=",
        ] {
            assert!(said.contains(line), "{said}");
        }
        env.set("COMPOSE_PROFILES", "calls,turn");
        for (servers, count) in [
            ("stun.example.com:3478", 4),
            ("a.example:3478, 192.0.2.1:19302", 4),
            ("stun:a.example:3478", 5),
            ("a.example", 5),
            ("a.example:0", 5),
            ("a.example:3478], x: [b:1", 5),
        ] {
            env.set("LIVEKIT_STUN_SERVERS", servers);
            assert_eq!(problems(&env).len(), count, "{servers}");
            assert!(!silent(&env));
        }
        env.set("LIVEKIT_STUN_SERVERS", "");
        env.set("NODE_IP", "192.168.1.20");
        let found = problems(&env);
        assert_eq!(found.len(), 4, "{found:?}");
        assert!(!found.join(" ").contains("hunter2"));
        let (public, private) = crate::push::new_keys().unwrap();
        env.set("VAPID_PUBLIC_KEY", &public);
        env.set("VAPID_PRIVATE_KEY", &private);
        env.set("AULORA_LEGACY_ORIGIN", "https://convex.example.com");
        assert_eq!(problems(&env).len(), 5);
        env.set("AULORA_LEGACY_HOSTS", "old.example.com convex.example.com");
        assert_eq!(problems(&env).len(), 4);
        // Its own name there would leave it with nothing but the old addresses.
        for own in ["team.example.com", "Team.Example.com."] {
            env.set("AULORA_LEGACY_HOSTS", &format!("{own} convex.example.com"));
            let found = problems(&env);
            assert_eq!(found.len(), 5, "{own}: {found:?}");
            assert!(found.iter().any(|text| text.contains("Take it out")));
        }
        // One name with two ports needs no old name.
        env.set("AULORA_LEGACY_HOSTS", "");
        env.set("AULORA_LEGACY_ORIGIN", "https://team.example.com:3210");
        assert_eq!(problems(&env).len(), 4);
        for (address, count) in [("192.168.1.20", 4), ("192.168.1.0/24", 5), ("a.example", 5)] {
            env.set("NODE_IP", address);
            assert_eq!(problems(&env).len(), count, "{address}");
        }
        env.set("NODE_IP", "192.168.1.20");
        for (name, value, count) in [
            ("OWNER_PASSWORD", "hunter2", 6),
            ("OWNER_EMAIL", "mira", 6),
            ("OWNER_EMAIL", "mira@example.com", 5),
            ("OWNER_PASSWORD", " Hunter 2 $# ", 4),
            ("AULORA_DB_SERVER_PASSWORD", "p@ss", 5),
            ("AULORA_DB_SERVER_PASSWORD", "pass", 4),
            ("TURN_SECRET", "a b", 5),
        ] {
            env.set(name, value);
            let found = problems(&env);
            assert_eq!(found.len(), count, "{name}: {found:?}");
            assert!(!found.join(" ").contains("unter"));
        }
        env.set("SMPT_HOST", "typo");
        assert_eq!(unknown(&env), ["SMPT_HOST"]);
    }
}
