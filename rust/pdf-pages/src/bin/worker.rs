//! The process that reads a PDF. Only the app starts it.
use std::process::ExitCode;

fn main() -> ExitCode {
    // The app sees the pipe end. A message could quote the file.
    match aulora_pdf_pages::run_worker() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
