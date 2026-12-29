//! Keeps `auloractl watch` running: a LaunchAgent on macOS, as in 1.x, and a
//! user service of systemd on Linux.
use crate::env_file::write_private;
use anyhow::{Context, bail, ensure};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// Two installations on one machine need two services.
fn label(folder: &Path) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, folder.to_string_lossy().as_bytes());
    let short: String = digest.as_ref()[..6]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("io.aulora.updater.{short}")
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn plist(label: &str, program: &str, folder: &str, path: &str, log: &str) -> String {
    let [label, program, folder, path, log] = [label, program, folder, path, log].map(xml);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{program}</string>
    <string>watch</string>
    <string>--dir</string>
    <string>{folder}</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>{path}</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>30</integer>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#
    )
}

/// In quotes, where systemd still expands `%` and `$`.
fn quote(text: &str) -> String {
    let text = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{text}\"")
}

fn unit(program: &str, folder: &str) -> String {
    format!(
        "[Unit]\nDescription=Aulora updates\nAfter=network-online.target\n\n[Service]\n\
         ExecStart={} watch --dir {}\nRestart=always\nRestartSec=30\n\n[Install]\n\
         WantedBy=default.target\n",
        quote(program),
        quote(folder)
    )
}

fn run(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let status = Command::new(program)
        .args(args)
        .status()
        .with_context(|| format!("{program} can't be started"))?;
    ensure!(status.success(), "{program} {} failed", args.join(" "));
    Ok(())
}

struct Places {
    label: String,
    file: PathBuf,
    program: String,
    folder: String,
    home: PathBuf,
}

fn places(folder: &Path) -> anyhow::Result<Places> {
    let folder = folder
        .canonicalize()
        .context("the installation's folder is missing")?;
    let home = std::env::var_os("HOME").context("HOME isn't set")?;
    let home = PathBuf::from(home);
    let label = label(&folder);
    let file = if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents")
            .join(format!("{label}.plist"))
    } else {
        home.join(".config/systemd/user")
            .join(format!("{label}.service"))
    };
    Ok(Places {
        label,
        file,
        program: std::env::current_exe()?.to_string_lossy().into_owned(),
        folder: folder.to_string_lossy().into_owned(),
        home,
    })
}

/// The domain of the user who is logged in, for launchctl.
fn domain() -> anyhow::Result<String> {
    let id = Command::new("id").arg("-u").output()?;
    Ok(format!("gui/{}", String::from_utf8(id.stdout)?.trim()))
}

/// Where logind notes whose services go on without them.
const LINGERING: &str = "/var/lib/systemd/linger";

/// What happens to a service of this user once they sign out, if nobody has said that it goes
/// on. An update that is under way then would leave the server away.
fn ends_with_its_user(lingering: &Path, user: &str) -> Option<String> {
    let goes_on = !user.is_empty() && lingering.join(user).exists();
    (!goes_on).then(|| {
        format!(
            "updates from the app stop as soon as {user} signs out of this machine, also in the \
             middle of one, and the server stays away then. Run this once: sudo loginctl \
             enable-linger {user}"
        )
    })
}

/// The warning about that, for an installation whose service is there.
pub fn warning(folder: &Path) -> Option<String> {
    if !cfg!(target_os = "linux") || !places(folder).is_ok_and(|places| places.file.is_file()) {
        return None;
    }
    let user = Command::new("id").arg("-un").output().ok()?;
    let user = String::from_utf8(user.stdout).ok()?;
    ends_with_its_user(Path::new(LINGERING), user.trim())
}

/// Starts the service again if there is one, because it goes on with the program
/// that it began with, also after a newer one took its place.
pub fn refresh(folder: &Path) -> anyhow::Result<()> {
    match places(folder) {
        Ok(places) if places.file.is_file() => install(folder),
        _ => Ok(()),
    }
}

pub fn install(folder: &Path) -> anyhow::Result<()> {
    let places = places(folder)?;
    let parent = places.file.parent().context("no folder for services")?;
    std::fs::create_dir_all(parent)?;
    if cfg!(target_os = "macos") {
        let logs = places.home.join("Library/Logs/Aulora");
        std::fs::create_dir_all(&logs)?;
        let log = logs.join(format!("{}.log", places.label));
        let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
        let log = log.to_string_lossy();
        let text = plist(&places.label, &places.program, &places.folder, &path, &log);
        write_private(&places.file, text.as_bytes())?;
        let domain = domain()?;
        let service = format!("{domain}/{}", places.label);
        // It fails if the service is new, which is fine.
        let _ = Command::new("launchctl")
            .args(["bootout", &service])
            .output();
        run(
            "launchctl",
            &["bootstrap", &domain, &places.file.to_string_lossy()],
        )?;
        println!(
            "{} runs now and after each login. Its log is {log}",
            places.label
        );
    } else if cfg!(target_os = "linux") {
        let text = unit(&places.program, &places.folder);
        write_private(&places.file, text.as_bytes())?;
        // First, because a systemd that is just ending with its user refuses everything below,
        // and then this is what helps.
        let warning = warning(folder);
        if let Some(warning) = &warning {
            println!("\nWARNING: {warning}\n");
        }
        run("systemctl", &["--user", "daemon-reload"])?;
        let name = format!("{}.service", places.label);
        run("systemctl", &["--user", "enable", &name])?;
        run("systemctl", &["--user", "restart", &name])?;
        println!("{name} runs now");
        if warning.is_none() {
            println!("It goes on after you sign out, and starts with the machine");
        }
    } else {
        bail!("there is no service for this system. Keep `auloractl watch` running yourself");
    }
    Ok(())
}

pub fn remove(folder: &Path) -> anyhow::Result<()> {
    let places = places(folder)?;
    if cfg!(target_os = "macos") {
        let service = format!("{}/{}", domain()?, places.label);
        let _ = Command::new("launchctl")
            .args(["bootout", &service])
            .output();
    } else if cfg!(target_os = "linux") {
        let name = format!("{}.service", places.label);
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", &name])
            .output();
    } else {
        bail!("there is no service for this system");
    }
    match std::fs::remove_file(&places.file) {
        Ok(()) => println!("removed {}", places.label),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("it wasn't installed"),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_belongs_to_one_folder() {
        let one = label(Path::new("/srv/one"));
        assert_eq!(one, label(Path::new("/srv/one")));
        assert_ne!(one, label(Path::new("/srv/two")));
        assert!(
            one.starts_with("io.aulora.updater.") && one.len() == 30,
            "{one}"
        );
    }

    #[test]
    fn a_service_that_ends_with_its_user_says_so() {
        let folder = std::env::temp_dir().join(format!("auloractl-linger-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("theo"), "").unwrap();
        let text = ends_with_its_user(&folder, "mira").unwrap();
        assert!(text.contains("sudo loginctl enable-linger mira"), "{text}");
        assert_eq!(ends_with_its_user(&folder, "theo"), None);
        // Nobody knows who that is, so nobody may say that all is well.
        assert!(ends_with_its_user(&folder, "").is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn strange_folders_cannot_break_out() {
        let text = plist("l", "/bin/a", "/tmp/<x>&</string>", "/bin", "/log");
        assert!(text.contains("<string>/tmp/&lt;x&gt;&amp;&lt;/string&gt;</string>"));
        let text = unit("/bin/a b", "/srv/%h \"$HOME\"");
        assert!(text.contains(r#"ExecStart="/bin/a b" watch --dir "/srv/%%h \"$$HOME\"""#));
        assert_eq!(text.matches("ExecStart").count(), 1);
    }
}
