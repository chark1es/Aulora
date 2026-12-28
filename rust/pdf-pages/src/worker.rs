//! The process's side: it loads PDFium, closes itself, and then answers for one file.
use crate::{
    guard,
    pdfium::{Document, Pdfium},
    wire::{Answer, Ask, Most, Reach, Refusal, encode, receive, send},
};
use std::io::{self, ErrorKind, Read, Write};

/// The app is trusted, and this only keeps a mistake from taking all memory.
const MOST: Most = Most {
    head: 1 << 20,
    body: 1 << 30,
};

fn answer(out: &mut impl Write, answer: &Answer, body: &[u8]) -> io::Result<()> {
    send(out, &encode(answer)?, body)
}

/// Runs this process as a worker, until the app closes the pipe.
pub fn run() -> io::Result<()> {
    serve(&mut io::stdin().lock(), &mut io::stdout().lock())
}

fn serve(from: &mut impl Read, out: &mut impl Write) -> io::Result<()> {
    let first = receive::<Ask>(from, MOST)?;
    let Some((
        Ask::Start {
            library,
            fallback,
            letters,
            memory,
        },
        _,
    )) = first
    else {
        return Err(ErrorKind::InvalidInput.into());
    };
    // Before the sandbox, which could load nothing.
    let pdfium = match Pdfium::load(&library, fallback.as_deref(), letters.as_deref()) {
        Ok(pdfium) => pdfium,
        Err(why) => return answer(out, &Answer::Broken(why), &[]),
    };
    answer(out, &Answer::Ready(guard::close(memory)?), &[])?;
    let mut document: Option<Document> = None;
    while let Some((ask, body)) = receive::<Ask>(from, MOST)? {
        let done = match ask {
            Ask::Start { .. } => return Err(ErrorKind::InvalidInput.into()),
            Ask::Open { password } => {
                // The old one first, so that two are never in memory.
                drop(document.take());
                Document::open(&pdfium, body, password.as_deref()).map(|opened| {
                    let sizes = opened.sizes();
                    document = Some(opened);
                    (Answer::Opened(sizes), Vec::new())
                })
            }
            Ask::Tile { page, scale, area } => open(&mut document)
                .and_then(|document| document.tile(page, scale, area))
                .map(|pixels| (Answer::Tile, pixels)),
            Ask::Text { page } => open(&mut document)
                .and_then(|document| document.text(page))
                .map(|text| (Answer::Text(text), Vec::new())),
            Ask::Reach(what) => Ok((Answer::Reached(reach(&what)), Vec::new())),
        };
        match done {
            Ok((head, body)) => answer(out, &head, &body)?,
            Err(why) => answer(out, &Answer::No(why), &[])?,
        }
    }
    Ok(())
}

fn open<'a, 'b>(document: &'a mut Option<Document<'b>>) -> Result<&'a mut Document<'b>, Refusal> {
    document.as_mut().ok_or(Refusal::NotOpen)
}

fn reach(what: &Reach) -> bool {
    use std::{fs::File, net::TcpStream, process::Command, time::Duration};
    match what {
        Reach::File(path) => File::open(path).is_ok(),
        Reach::Connection(to) => TcpStream::connect_timeout(to, Duration::from_secs(2)).is_ok(),
        Reach::Program(path) => Command::new(path).spawn().is_ok(),
    }
}
