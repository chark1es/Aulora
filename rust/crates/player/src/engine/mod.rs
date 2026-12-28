//! The player of each system.

use std::path::Path;

use crate::{Engine, Kind, Problem};

#[cfg(any(test, feature = "fixtures"))]
pub mod fake;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "windows")]
mod win;

pub fn open(path: &Path, kind: &Kind) -> Result<Box<dyn Engine>, Problem> {
    #[cfg(any(test, feature = "fixtures"))]
    if let Some(fake) = fake::open(path, kind) {
        return Ok(Box::new(fake));
    }
    system(path, kind)
}

#[cfg(target_os = "macos")]
fn system(path: &Path, kind: &Kind) -> Result<Box<dyn Engine>, Problem> {
    Ok(Box::new(mac::Mac::open(path, kind)?))
}

#[cfg(target_os = "linux")]
fn system(path: &Path, kind: &Kind) -> Result<Box<dyn Engine>, Problem> {
    let (path, kind) = (path.to_owned(), kind.clone());
    let behind = crate::thread::Behind::start(move || linux::Linux::open(&path, &kind))?;
    Ok(Box::new(behind))
}

#[cfg(target_os = "windows")]
fn system(path: &Path, kind: &Kind) -> Result<Box<dyn Engine>, Problem> {
    let (path, kind) = (path.to_owned(), kind.clone());
    let behind = crate::thread::Behind::start(move || win::Windows::open(&path, &kind))?;
    Ok(Box::new(behind))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn system(_: &Path, _: &Kind) -> Result<Box<dyn Engine>, Problem> {
    Err(Problem::Nothing)
}
