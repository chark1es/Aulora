//! Giving files out: what a member sees of one, and its bytes.
use super::{
    MAX_PICTURE, content,
    link::{self, Ticket},
    store::{self, BLURHASH, DIMENSIONS, MIME, NAME, Part, Row, open},
    upload::load,
    whole,
};
use crate::{
    Address, Answer, Caller, Error, Result, State, View,
    seats::{PATIENCE, Seat, Seats, Tap, tap},
};
use aulora_api::{
    Id,
    attachments::{Attachment, CONTENT, Get, MAX_IDS, Place, Variant},
};
use axum::{
    body::{Body, Bytes},
    extract::{Path, State as Shared},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use sqlx::PgConnection;
use std::{collections::HashMap, ops::Range};
use tokio::time::timeout;

/// Attachments as `reader` sees them, in the order asked for. Those they may not read
/// are left out. A stream's `hydrate` calls this for the files of its messages.
pub(crate) async fn describe(
    state: &State,
    db: &mut PgConnection,
    reader: &Caller,
    ids: &[Id],
    now: i64,
) -> Result<Vec<Attachment>> {
    // Most files of one request are in the same channel. An answer holds for every file that
    // `may_read` can't tell from this one: a message can hold one of them, and not another.
    let mut known: HashMap<(String, Id, bool, bool), bool> = HashMap::new();
    let mut found = Vec::new();
    for row in store::find(db, ids).await? {
        let place = format!("{:?}", row.place);
        let key = (place, row.uploader.clone(), row.held, row.ready);
        let allowed = match known.get(&key) {
            Some(allowed) => *allowed,
            None => {
                let allowed = match store::may_read(db, &row, &reader.user, now).await {
                    Ok(()) => true,
                    Err(Error::Failure(_)) => false,
                    Err(e) => return Err(e),
                };
                known.insert(key, allowed);
                allowed
            }
        };
        if allowed && row.ready {
            found.push(view(state, reader, row, now)?);
        }
    }
    Ok(found)
}

fn view(state: &State, reader: &Caller, row: Row, now: i64) -> Result<Attachment> {
    let url = |variant: Variant| -> Result<String> {
        let what = format!("{}:{}", row.id, variant.as_str());
        let token = link::issue(state, reader, what, now)?;
        Ok(format!("{CONTENT}/{token}"))
    };
    let thumbnail_url = row.thumbnail_size.map(|_| url(Variant::Thumbnail));
    Ok(Attachment {
        url: url(Variant::Original)?,
        thumbnail_url: thumbnail_url.transpose()?,
        name: open(state, NAME, row.name.as_deref()),
        mime: open(state, MIME, row.mime.as_deref()),
        dimensions: open(state, DIMENSIONS, row.dimensions.as_deref()),
        blurhash: open(state, BLURHASH, row.blurhash.as_deref()),
        size: row.size,
        created_at: row.created_at,
        id: row.id,
        uploader: row.uploader,
    })
}

impl Answer for Get {
    async fn run(self, view: &mut View) -> Result<Vec<Attachment>> {
        if self.ids.len() > MAX_IDS {
            return Err(Error::invalid("Ask for fewer files at once."));
        }
        let (state, caller, now) = (view.state.clone(), view.caller.clone(), view.now);
        describe(&state, view.db(), &caller, &self.ids, now).await
    }
}

/// The bytes that a request asks for: `None` for all of them.
///
/// One range, as players and resumed downloads send it. Anything else, such as
/// several at once, is answered with everything, which HTTP allows.
pub(crate) fn range(headers: &HeaderMap, size: u64) -> Result<Option<Range<u64>>, ()> {
    let Some(asked) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) else {
        return Ok(None);
    };
    let Some((from, to)) = asked
        .strip_prefix("bytes=")
        .filter(|spec| !spec.contains(','))
        .and_then(|spec| spec.split_once('-'))
    else {
        return Ok(None);
    };
    let number = |text: &str| text.trim().parse::<u64>();
    let range = match (number(from), number(to)) {
        // The last so many bytes.
        (Err(_), Ok(last)) if from.trim().is_empty() => size.saturating_sub(last)..size,
        (Ok(from), Err(_)) if to.trim().is_empty() => from..size,
        (Ok(from), Ok(to)) if from <= to => from..size.min(to.saturating_add(1)),
        _ => return Ok(None),
    };
    if range.start >= range.end {
        return Err(());
    }
    Ok(Some(range))
}

/// How a file is sent, whoever keeps it.
pub(crate) struct Sending<'a> {
    pub name: Option<&'a str>,
    pub mime: &'a str,
    pub size: u64,
    /// The part that was asked for.
    pub range: Option<Range<u64>>,
    /// Shown inside a page if its type allows it, rather than saved.
    pub inline: bool,
}

impl Sending<'_> {
    /// Headers under which no content can do anything in the name of this origin.
    pub(crate) fn response(&self, body: Body) -> Result<Response> {
        let shown = self.inline && content::inline(self.mime);
        let mime = if shown {
            self.mime
        } else {
            "application/octet-stream"
        };
        let kind = if shown { "inline" } else { "attachment" };
        let whole = 0..self.size;
        let range = self.range.as_ref();
        let sent = range.unwrap_or(&whole);
        let mut response = Response::builder()
            .status(match range {
                Some(_) => StatusCode::PARTIAL_CONTENT,
                None => StatusCode::OK,
            })
            .header(header::CONTENT_TYPE, mime)
            .header(header::CONTENT_LENGTH, sent.end - sent.start)
            .header(header::CONTENT_DISPOSITION, disposition(kind, self.name))
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CACHE_CONTROL, "private, no-store")
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(header::REFERRER_POLICY, "no-referrer")
            .header(
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; sandbox; frame-ancestors 'none'",
            )
            .header("cross-origin-resource-policy", "same-site");
        if range.is_some() {
            let range = format!("bytes {}-{}/{}", sent.start, sent.end - 1, self.size);
            response = response.header(header::CONTENT_RANGE, range);
        }
        Ok(response.body(body).map_err(anyhow::Error::from)?)
    }
}

/// The name in both forms: letters that every client reads, and all of it.
fn disposition(kind: &str, name: Option<&str>) -> HeaderValue {
    let name = name.unwrap_or("file");
    let plain: String = name
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_' | ' ' => c,
            _ => '_',
        })
        .collect();
    let full: String = name
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    let value = format!("{kind}; filename=\"{plain}\"; filename*=UTF-8''{full}");
    HeaderValue::from_str(&value).unwrap_or(HeaderValue::from_static("attachment"))
}

/// `416`, which tells a player how long the file is.
pub(crate) fn unsatisfiable(size: u64) -> Result<Response> {
    let response = Response::builder()
        .status(StatusCode::RANGE_NOT_SATISFIABLE)
        .header(header::CONTENT_RANGE, format!("bytes */{size}"))
        .body(Body::empty());
    Ok(response.map_err(anyhow::Error::from)?)
}

/// Who a download is for. Asked before every part.
#[derive(Clone)]
enum Reader {
    Ticket(Ticket),
    /// The logo, for anybody at this address.
    Public(Address),
}

impl Reader {
    /// A place among the downloads.
    async fn place(&self, seats: &Seats) -> Result<Seat> {
        match self {
            Self::Ticket(ticket) => seats.take(&format!("user:{}", ticket.user)).await,
            Self::Public(address) => seats.take_from(address).await,
        }
    }
}

struct Rest {
    state: State,
    id: Id,
    reader: Reader,
    parts: Vec<Part>,
    range: Range<u64>,
}

async fn check(state: &State, id: &Id, reader: &Reader) -> Result<Row> {
    let now = state.now();
    let mut db = state.pool().acquire().await?;
    let row = store::find(&mut db, std::slice::from_ref(id)).await?.pop();
    let row = row.filter(|row| row.ready).ok_or_else(Error::not_found)?;
    match reader {
        Reader::Ticket(ticket) => {
            ticket.stands(&mut db, now).await?;
            store::may_read(&mut db, &row, &ticket.user, now).await?;
        }
        Reader::Public(_) => {
            let logo: Option<String> = sqlx::query_scalar("SELECT logo FROM workspace")
                .fetch_one(&mut *db)
                .await?;
            if logo.as_deref() != Some(id.as_str()) || row.place != Place::Workspace {
                return Err(Error::not_found());
            }
        }
    }
    Ok(row)
}

impl Rest {
    /// Gives out what was asked for, with never more than one part in memory. The place is free
    /// again after the last piece, or as soon as nobody takes them. `first` is the first part,
    /// if it is here already.
    async fn give(self, tap: Tap, mut first: Option<Vec<u8>>, _seat: Seat) {
        let mut end = 0;
        for part in &self.parts {
            let start = end;
            end += part.size.max(0) as u64;
            let (from, to) = (self.range.start.max(start), self.range.end.min(end));
            if from >= to {
                first = None;
                continue;
            }
            let here = first.take();
            let next = async {
                // Before each part: whoever lost access gets no more of it.
                check(&self.state, &self.id, &self.reader).await?;
                match here {
                    Some(bytes) => Ok(bytes),
                    None => load(&self.state, part).await,
                }
            };
            let bytes = tokio::select! {
                () = tap.closed() => return,
                bytes = next => bytes,
            };
            let bytes = match bytes {
                Ok(bytes) => bytes,
                Err(e) => return tap.fail(e.into_failure().message),
            };
            if !tap
                .pour(&bytes[(from - start) as usize..(to - start) as usize])
                .await
            {
                return;
            }
        }
    }
}

async fn send(
    state: State,
    id: Id,
    variant: Variant,
    reader: Reader,
    headers: &HeaderMap,
) -> Result<Response> {
    let row = check(&state, &id, &reader).await?;
    let mut db = state.pool().acquire().await?;
    let parts = store::parts(&mut db, &id, variant).await?;
    drop(db);
    let size: u64 = parts.iter().map(|part| part.size.max(0) as u64).sum();
    let wanted = match variant {
        Variant::Original => Some(row.size),
        Variant::Thumbnail => row.thumbnail_size,
    };
    if wanted != Some(size) {
        return Err(Error::not_found());
    }
    let Ok(range) = range(headers, size) else {
        return unsatisfiable(size);
    };
    // Before anything of it is in memory.
    let seat = reader.place(&state.attachments().downloads).await?;
    let first = match (variant, parts.first()) {
        (Variant::Thumbnail, Some(part)) => Some(load(&state, part).await?),
        _ => None,
    };
    let mime = match &first {
        // Checked when it came in: it is a picture. Which kind, its bytes say.
        Some(bytes) => content::detect(bytes).map(str::to_owned),
        None => open(&state, MIME, row.mime.as_deref()),
    };
    let name = open(&state, NAME, row.name.as_deref());
    let sending = Sending {
        name: name.as_deref(),
        mime: mime.as_deref().unwrap_or("application/octet-stream"),
        size,
        range: range.clone(),
        inline: true,
    };
    let rest = Rest {
        state,
        id,
        reader,
        parts,
        range: range.unwrap_or(0..size),
    };
    let (tap, body) = tap();
    let response = sending.response(body)?;
    tokio::spawn(rest.give(tap, first, seat));
    Ok(response)
}

pub(super) async fn download(
    Shared(state): Shared<State>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    let ticket = link::redeem(&state, &token)?;
    let (id, variant) = ticket.what.split_once(':').ok_or_else(Error::not_found)?;
    let id = Id::new(id).ok_or_else(Error::not_found)?;
    let variant = Variant::parse(variant).ok_or_else(Error::not_found)?;
    send(state, id, variant, Reader::Ticket(ticket), &headers).await
}

/// The logo is on the sign-in page, so it needs no session, as in 1.x.
pub(super) async fn logo(
    Shared(state): Shared<State>,
    address: Address,
    headers: HeaderMap,
) -> Result<Response> {
    let logo: Option<String> = sqlx::query_scalar("SELECT logo FROM workspace")
        .fetch_one(state.pool())
        .await?;
    let Some(id) = logo.and_then(Id::new) else {
        if let Ok(mut kept) = state.attachments().logo.try_lock() {
            *kept = None;
        }
        return Err(Error::not_found());
    };
    let reader = Reader::Public(address);
    let row = check(&state, &id, &reader).await?;
    let mut response = if row.size > MAX_PICTURE {
        // Only an import can bring one that is so large. It isn't kept.
        send(state, id, Variant::Original, reader, &headers).await?
    } else {
        let bytes = kept_logo(&state, &row).await?;
        let Ok(range) = range(&headers, row.size) else {
            return unsatisfiable(row.size);
        };
        let name = open(&state, NAME, row.name.as_deref());
        let mime = open(&state, MIME, row.mime.as_deref());
        let sending = Sending {
            name: name.as_deref(),
            mime: mime.as_deref().unwrap_or("application/octet-stream"),
            size: row.size,
            range: range.clone(),
            inline: true,
        };
        let bytes = match range {
            Some(range) => bytes.slice(range.start as usize..range.end as usize),
            None => bytes,
        };
        sending.response(Body::from(bytes))?
    };
    let public = HeaderValue::from_static("public, max-age=300");
    response.headers_mut().insert(header::CACHE_CONTROL, public);
    Ok(response)
}

/// The bytes of the logo, which are in memory once, however many read them. The caller has
/// checked that this is the logo now.
async fn kept_logo(state: &State, row: &Row) -> Result<Bytes> {
    // Whoever comes while it is loaded waits for that, and doesn't load it too.
    let turn = timeout(PATIENCE, state.attachments().logo.lock()).await;
    let mut kept = turn.map_err(|_| Error::busy())?;
    if let Some((id, bytes)) = &*kept
        && *id == row.id
    {
        return Ok(bytes.clone());
    }
    let bytes = Bytes::from(whole(state, row).await?);
    *kept = Some((row.id.clone(), bytes.clone()));
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(value: &str, size: u64) -> Result<Option<Range<u64>>, ()> {
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, value.parse().unwrap());
        range(&headers, size)
    }

    #[tokio::test]
    async fn a_visitor_takes_the_places_of_all_their_networks() {
        let seats = Seats::new(16, 1);
        let mut taken = Vec::new();
        for n in 0..6 {
            let ip = format!("2001:db8:1:{n}00::1").parse().unwrap();
            let reader = Reader::Public(Address::new(ip));
            let soon = std::time::Duration::from_millis(50);
            let place = timeout(soon, reader.place(&seats)).await;
            taken.extend(place.ok().map(Result::unwrap));
        }
        assert_eq!(taken.len(), 4);
    }

    #[test]
    fn ranges_are_read_as_http_defines_them() {
        assert_eq!(range(&HeaderMap::new(), 10), Ok(None));
        assert_eq!(asked("bytes=0-3", 10), Ok(Some(0..4)));
        assert_eq!(asked("bytes=4-", 10), Ok(Some(4..10)));
        assert_eq!(asked("bytes=-3", 10), Ok(Some(7..10)));
        assert_eq!(asked("bytes=-30", 10), Ok(Some(0..10)));
        assert_eq!(asked("bytes=8-99", 10), Ok(Some(8..10)));
        assert_eq!(asked("bytes=10-", 10), Err(()));
        assert_eq!(asked("bytes=-0", 10), Err(()));
        for ignored in [
            "bytes=0-1,3-4",
            "items=0-1",
            "bytes=5-2",
            "bytes=x-",
            "bytes=-",
        ] {
            assert_eq!(asked(ignored, 10), Ok(None), "{ignored}");
        }
    }

    #[test]
    fn a_name_can_not_break_out_of_its_header() {
        let value = disposition("attachment", Some("a\"; x=\"b\r\nSet-Cookie: é.png"));
        let text = value.to_str().unwrap();
        assert_eq!(text.matches('"').count(), 2);
        assert!(
            text.contains("filename*=UTF-8''a%22%3B%20x%3D%22b%0D%0ASet-Cookie%3A%20%C3%A9.png")
        );
    }

    #[test]
    fn only_media_is_shown_and_nothing_may_act() {
        let sent = |mime| {
            let sending = Sending {
                name: Some("a.svg"),
                mime,
                size: 4,
                range: Some(1..3),
                inline: true,
            };
            sending.response(Body::empty()).unwrap()
        };
        let svg = sent("image/svg+xml");
        assert_eq!(svg.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(svg.headers()["content-type"], "application/octet-stream");
        assert!(
            svg.headers()["content-disposition"]
                .to_str()
                .unwrap()
                .starts_with("attachment")
        );
        assert_eq!(svg.headers()["content-range"], "bytes 1-2/4");
        assert_eq!(svg.headers()["x-content-type-options"], "nosniff");
        assert_eq!(sent("image/png").headers()["content-type"], "image/png");
    }
}
