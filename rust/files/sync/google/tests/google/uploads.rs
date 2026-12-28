//! Resumable uploads: a session's address, 308 with and without `Range`, chunks in
//! multiples of 256 KiB, and a completion that has the fields first asked for.

use super::{Answer, Asked, File, Session, State, answer, fields::masked, refuse, routes};
use serde_json::json;

const MULTIPLE: u64 = 256 * 1024;

pub fn start(origin: &str, state: &mut State, asked: &Asked, file: Option<&str>) -> Answer {
    let known = [
        "uploadType",
        "fields",
        "supportsAllDrives",
        "ignoreDefaultVisibility",
    ];
    routes::only(state, asked, &known)?;
    if asked.get("uploadType") != Some("resumable") {
        state
            .violations
            .push("an upload that is not resumable".into());
        return Err(refuse(400, "badRequest"));
    }
    let length = asked.headers.get("x-upload-content-length");
    let total = length.and_then(|v| v.to_str().ok()?.parse().ok());
    let Some(total) = total else {
        return Err(refuse(400, "badRequest"));
    };
    let body = asked.json();
    let file = match file {
        Some(file) => {
            routes::reach(state, asked, file)?;
            if body != json!({}) {
                state
                    .violations
                    .push(format!("an update of more than content: {body}"));
            }
            file.to_owned()
        }
        None => {
            if !asked.is("ignoreDefaultVisibility") {
                state
                    .violations
                    .push("a copy that a whole domain may see".into());
            }
            // Google gives one to a file that comes without.
            let id = match body["id"].as_str() {
                Some(id) => id.to_owned(),
                None => state.id("made-"),
            };
            if state.files.contains_key(&id) {
                return Err(refuse(409, "fileIdInUse"));
            }
            id
        }
    };
    let id = state.id("upload-");
    let session = Session {
        creates: (!state.files.contains_key(&file)).then_some(body),
        file,
        total,
        data: Vec::new(),
        fields: asked.get("fields").unwrap_or("id").to_owned(),
        done: None,
        expired: false,
    };
    state.sessions.insert(id.clone(), session);
    let mut response = answer(200, None);
    let location = format!("{origin}/upload/drive/v3/files?uploadType=resumable&upload_id={id}");
    let headers = response.headers_mut();
    headers.insert("location", location.parse().unwrap());
    Ok(response)
}

/// `bytes a-b/total`, or nothing for `bytes */total`.
fn range(text: &str) -> Option<(Option<(u64, u64)>, u64)> {
    let (bytes, total) = text.strip_prefix("bytes ")?.split_once('/')?;
    let total = total.parse().ok()?;
    if bytes == "*" {
        return Some((None, total));
    }
    let (from, to) = bytes.split_once('-')?;
    Some((Some((from.parse().ok()?, to.parse().ok()?)), total))
}

fn incomplete(held: usize) -> Answer {
    let mut response = answer(308, None);
    // With nothing there, there is no header at all.
    if held > 0 {
        let value = format!("bytes=0-{}", held - 1).parse().unwrap();
        response.headers_mut().insert("range", value);
    }
    Ok(response)
}

pub fn put(state: &mut State, asked: &Asked, take: Option<usize>) -> Answer {
    let id = asked.get("upload_id").unwrap_or_default().to_owned();
    let Some(session) = state.sessions.get(&id).filter(|s| !s.expired).cloned() else {
        return Err(refuse(404, "notFound"));
    };
    let content = asked.headers.get("content-range");
    let Some((bytes, total)) = content.and_then(|v| range(v.to_str().ok()?)) else {
        return Err(refuse(400, "badRequest"));
    };
    if total != session.total {
        return Err(refuse(400, "badRequest"));
    }
    if let Some(done) = &session.done {
        return Ok(answer(200, Some(done.clone())));
    }
    let Some((from, to)) = bytes else {
        return incomplete(session.data.len());
    };
    let length = to + 1 - from;
    let last = to + 1 == total;
    let whole = length == asked.body.len() as u64 && from == session.data.len() as u64;
    if !whole || (!last && !length.is_multiple_of(MULTIPLE)) {
        state
            .violations
            .push(format!("a chunk of {length} at {from} of {total}"));
        return Err(refuse(400, "badRequest"));
    }
    if last && let Some((file, bytes)) = state.before_final.pop_front() {
        state.write(&file, &bytes, "account-theo");
    }
    let taken = take.map_or(asked.body.len(), |n| n.min(asked.body.len()));
    let held = {
        let session = state.sessions.get_mut(&id).unwrap();
        session.data.extend_from_slice(&asked.body[..taken]);
        session.data.len()
    };
    if (held as u64) < total {
        return incomplete(held);
    }
    let data = state.sessions[&id].data.clone();
    if let Some(body) = &session.creates {
        let owner = json!({ "id": "p-owner", "type": "user", "role": "owner",
            "emailAddress": "mira@example.test", "allowFileDiscovery": false });
        let file = File {
            id: session.file.clone(),
            name: body["name"].as_str().unwrap().into(),
            mime: "application/pdf".into(),
            drive: body["parents"][0].as_str().map(str::to_owned),
            trashed: false,
            revisions: Vec::new(),
            version: 1,
            permissions: vec![owner],
        };
        state.files.insert(session.file.clone(), file);
    }
    state.write(&session.file, &data, "account-mira");
    let body = masked(&routes::resource(state, &session.file), &session.fields);
    state.sessions.get_mut(&id).unwrap().done = Some(body.clone());
    Ok(answer(200, Some(body)))
}
