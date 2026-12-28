//! Checkpoint C with real accounts. See "With real accounts" in the README.

#[path = "../../tests/common/mod.rs"]
mod common;
#[path = "../tests/live/mod.rs"]
mod live;

use aulora_drive_sync::Drive;
use aulora_google_drive::{Endpoint, GoogleDrive, NoTrace, Quota, Tokens};
use live::{
    CHUNK, Line, Place, Run,
    hands::{A, B, Refresh, TOKENS, call},
};
use std::{process::ExitCode, sync::Arc};

const HELP: &str = "\
This checks Aulora's syncing with two real Google accounts. It makes its own files, works only with
those, and puts them into the trash at the end.

  live.sh all         everything
  live.sh races       ten times, B saves while A's upload ends
  live.sh failures    the eight ways in which an old version or an upload can go missing
  live.sh uploads     how long uploads of 100 KiB to 90 MiB stay open
  live.sh many        1,000 linked files

It needs these in the environment, and takes no secret in any other way:

  AULORA_LIVE_CLIENT_ID, AULORA_LIVE_CLIENT_SECRET   the client of the test project
  AULORA_LIVE_REFRESH_A, AULORA_LIVE_REFRESH_B       a refresh token for each account
  AULORA_LIVE_SHARED_DRIVE                           the ID of a shared drive that both can write to
  AULORA_LIVE_MANY                                   another number of files than 1,000, if you like
";
const PARTS: [&str; 4] = ["races", "failures", "uploads", "many"];
const KIB: usize = 1024;
const SIZES: [usize; 4] = [100 * KIB, 4 * KIB * KIB, 32 * KIB * KIB, 90 * KIB * KIB];

/// Everything that is printed goes through here.
struct Paper(Vec<String>);

impl Paper {
    fn say(&self, line: &str) {
        match self.0.iter().any(|secret| line.contains(secret.as_str())) {
            true => println!("(A line was held back, because a secret was in it.)"),
            false => println!("{line}"),
        }
    }

    fn report(&self, place: &str, line: &Line) {
        let word = if line.is_passed() { "PASSED" } else { "FAILED" };
        let (what, got, of) = (&line.what, line.got, line.of);
        self.say(&format!("{word}  {place}: {what}: {got} of {of}"));
        for note in &line.notes {
            self.say(&format!("          {note}"));
        }
    }
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn drive(tokens: &Arc<Refresh>) -> Result<GoogleDrive, String> {
    let drive = GoogleDrive::new(
        Endpoint::default(),
        tokens.clone(),
        Quota::default(),
        Arc::new(NoTrace),
    );
    drive.map_err(|_| "no client for Google".into())
}

/// B's address, once it is sure that these are two people.
async fn second(tokens: &Arc<Refresh>) -> Result<String, String> {
    let drive = drive(tokens)?;
    let (a, b) = (call(A, None), call(B, None));
    let a = drive.about(&a).await;
    let a = a.map_err(|e| format!("account A doesn't answer: {e}"))?;
    let b = drive.about(&b).await;
    let b = b.map_err(|e| format!("account B doesn't answer: {e}"))?;
    if a.id == b.id {
        return Err("both tokens belong to the same account".into());
    }
    Ok(b.address)
}

/// The parts that were asked for, on one kind of drive.
async fn on_a_drive(
    paper: &Paper,
    place: Place,
    parts: &[&str],
    many: usize,
) -> Result<bool, String> {
    let name = match place.shared {
        None => "My Drive",
        Some(_) => "Shared drive",
    };
    let run = Run::new(place).await?;
    let mut all = true;
    for part in parts {
        paper.say(&format!("…       {name}: {part}"));
        let lines = match *part {
            "races" => vec![run.ten_races(10).await],
            "failures" => vec![run.eight_failures().await],
            "uploads" => run.windows(&SIZES, 5).await,
            _ => {
                let say = |line: String| paper.say(&format!("…       {name}: {line}"));
                vec![run.many(many, &say).await]
            }
        };
        for line in &lines {
            paper.report(name, line);
            all &= line.is_passed();
        }
    }
    let strangers = run.drive.plan().strangers;
    if strangers > 0 {
        paper.say(&format!(
            "FAILED  {name}: Aulora asked {strangers} times about a file that this run hasn't \
             made. None of these requests went out."
        ));
        all = false;
    }
    let (made, left) = run.hands.clean().await;
    paper.say(&match left {
        0 => format!("        {name}: {made} files are in the trash now."),
        _ => format!(
            "        {name}: {left} of {made} files couldn't be put into the trash. Their names \
             begin with “Aulora check”."
        ),
    });
    Ok(all)
}

async fn run(paper: &Paper, parts: &[&str], tokens: Arc<Refresh>) -> Result<bool, String> {
    let many = match setting("AULORA_LIVE_MANY") {
        Some(many) => many.parse().map_err(|_| "AULORA_LIVE_MANY is no number")?,
        None => 1000,
    };
    let address = second(&tokens).await?;
    let place = |shared: Option<String>| Place {
        origin: Endpoint::default().origin,
        tokens: tokens.clone() as Arc<dyn Tokens>,
        address: address.clone(),
        shared,
        chunk: CHUNK,
        fast: false,
    };
    let mut all = on_a_drive(paper, place(None), parts, many).await?;
    match setting("AULORA_LIVE_SHARED_DRIVE") {
        Some(shared) => all &= on_a_drive(paper, place(Some(shared)), parts, many).await?,
        None => {
            paper.say("FAILED  Shared drive: left out, since AULORA_LIVE_SHARED_DRIVE isn't set.");
            all = false;
        }
    }
    Ok(all)
}

#[tokio::main]
async fn main() -> ExitCode {
    let asked: Vec<String> = std::env::args().skip(1).collect();
    let parts: Vec<&str> = match asked.as_slice() {
        [all] if all == "all" => PARTS.to_vec(),
        some => PARTS
            .into_iter()
            .filter(|part| some.iter().any(|one| one == part))
            .collect(),
    };
    let known = |one: &String| one == "all" || PARTS.contains(&one.as_str());
    let names = [
        "AULORA_LIVE_CLIENT_ID",
        "AULORA_LIVE_CLIENT_SECRET",
        "AULORA_LIVE_REFRESH_A",
        "AULORA_LIVE_REFRESH_B",
    ];
    let secrets: Vec<String> = names.into_iter().filter_map(setting).collect();
    let [id, secret, a, b] = secrets.as_slice() else {
        print!("{HELP}");
        return ExitCode::from(2);
    };
    if parts.is_empty() || !asked.iter().all(known) {
        print!("{HELP}");
        return ExitCode::from(2);
    }
    let paper = Paper(vec![secret.clone(), a.clone(), b.clone()]);
    let tokens = Refresh::new(TOKENS, id.clone(), secret.clone(), a.clone(), b.clone());
    match run(&paper, &parts, Arc::new(tokens)).await {
        Ok(true) => {
            paper.say("\nEverything that was asked for has PASSED.");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            paper
                .say("\nSomething FAILED. Send us all of these lines: there is no secret in them.");
            ExitCode::FAILURE
        }
        Err(why) => {
            paper.say(&format!("\nIt stopped: {why}"));
            ExitCode::FAILURE
        }
    }
}
