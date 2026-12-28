//! The player of each system.

use aulora_media_kind::Leash;

use crate::{Engine, Kind, Problem, Source};

#[cfg(any(test, feature = "fixtures"))]
pub mod fake;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "windows")]
mod win;

/// Where the player of a system reads. The first is for the system to open itself.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub enum Input {
    File(std::path::PathBuf),
    Parts(aulora_media_kind::Reader),
}

type Opened = (Box<dyn Engine>, Option<Leash>);

pub fn open(source: &Source, kind: &Kind) -> Result<Opened, Problem> {
    #[cfg(any(test, feature = "fixtures"))]
    if let Some(fake) = source.path().and_then(|path| fake::open(path, kind)) {
        return Ok((Box::new(fake), None));
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let (input, leash) = match source {
            Source::Here(copy) => (Input::File(copy.path().to_owned()), None),
            Source::Coming(coming) => {
                let (reader, leash) = coming.open();
                (Input::Parts(reader), Some(leash))
            }
        };
        Ok((system(input, kind)?, leash))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (source, kind);
        Err(Problem::Nothing)
    }
}

#[cfg(target_os = "macos")]
fn system(input: Input, kind: &Kind) -> Result<Box<dyn Engine>, Problem> {
    Ok(Box::new(mac::Mac::open(input, kind)?))
}

#[cfg(target_os = "linux")]
fn system(input: Input, kind: &Kind) -> Result<Box<dyn Engine>, Problem> {
    let kind = kind.clone();
    let behind = crate::thread::Behind::start(move || linux::Linux::open(input, &kind))?;
    Ok(Box::new(behind))
}

#[cfg(target_os = "windows")]
fn system(input: Input, kind: &Kind) -> Result<Box<dyn Engine>, Problem> {
    let kind = kind.clone();
    let behind = crate::thread::Behind::start(move || win::Windows::open(input, &kind))?;
    Ok(Box::new(behind))
}
