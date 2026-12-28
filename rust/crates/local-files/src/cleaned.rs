//! Photos, films and voices without the place and the camera, as `aulora-client-clean` plans
//! it. Nothing is copied for that: a plan names the parts of the file that stay, and the few
//! new bytes between them.

use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
};

use aulora_client_clean::{Outcome, Plan, plan};

/// How many plans are kept while their files are on the way. The one of a long film takes a
/// while to make.
const KEPT: usize = 8;
static PLANS: Mutex<VecDeque<(String, Arc<Plan>)>> = Mutex::new(VecDeque::new());

/// What a file has to do with where it was taken.
pub enum Found {
    /// Nothing, so it goes as it is.
    Nothing,
    /// It goes as this plan says.
    Planned(Arc<Plan>),
    /// It may say so, and that can't be taken out.
    Asks,
}

/// A file as its plan describes it.
struct Cleaned<'a> {
    file: &'a mut File,
    plan: &'a Plan,
    at: u64,
}

impl Read for Cleaned<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let end = self
            .plan
            .size()
            .min(self.at.saturating_add(into.len() as u64));
        if end <= self.at {
            return Ok(0);
        }
        let bytes = self.plan.read(self.file, self.at..end)?;
        into[..bytes.len()].copy_from_slice(&bytes);
        self.at += bytes.len() as u64;
        Ok(bytes.len())
    }
}

impl Seek for Cleaned<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.plan.size().checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// Looks at a file.
pub fn look(file: &mut File) -> io::Result<Found> {
    let found = match plan(file)? {
        Outcome::Other | Outcome::Clean(_) => return Ok(Found::Nothing),
        Outcome::Uncleanable(..) => return Ok(Found::Asks),
        Outcome::Cleaned(found) => found,
    };
    // Nobody should have to believe that it worked.
    let again = plan(&mut Cleaned {
        file,
        plan: &found,
        at: 0,
    })?;
    Ok(match again {
        Outcome::Clean(_) => Found::Planned(Arc::new(found)),
        _ => Found::Asks,
    })
}

/// Keeps a plan for [`read`], under the source of its file.
pub fn keep(source: &str, plan: Arc<Plan>) {
    let mut plans = PLANS.lock().unwrap_or_else(PoisonError::into_inner);
    plans.retain(|(own, _)| own != source);
    plans.push_front((source.to_owned(), plan));
    plans.truncate(KEPT);
}

/// These bytes of the cleaned file. Nothing if it has no plan any more.
pub fn read(source: &str, file: &mut File, bytes: Range<u64>) -> Option<Vec<u8>> {
    let known = {
        let plans = PLANS.lock().unwrap_or_else(PoisonError::into_inner);
        let known = plans.iter().find(|(own, _)| own == source);
        known.map(|(_, plan)| plan.clone())
    };
    let plan = match known {
        Some(plan) => plan,
        // After a restart. The same file always has the same plan.
        None => {
            let Found::Planned(plan) = look(file).ok()? else {
                return None;
            };
            keep(source, plan.clone());
            plan
        }
    };
    plan.read(file, bytes).ok()
}
