//! Each method of the API that Aulora may call, with the parameters its reference
//! page lists. Anything else is noted as a violation.

use super::{
    Answer, Asked, Refusal, State, answer, docs, fields::masked, md5_hex, refuse, sheets, slides,
    uploads,
};
use serde_json::{Value, json};

/// Everything in a path after a prefix.
fn segments(path: &str) -> Vec<&str> {
    path.trim_start_matches('/').split('/').collect()
}

pub fn route(origin: &str, state: &mut State, asked: &Asked, take: Option<usize>) -> Answer {
    if asked.method == "POST" && asked.path == "/token" {
        return token(state, asked);
    }
    let auth = asked.headers.get("authorization");
    let token = auth.and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    if !token.is_some_and(|t| state.tokens.iter().any(|known| known == t)) {
        return Err(refuse(401, "authError"));
    }
    let parts = segments(&asked.path);
    let method = asked.method.as_str();
    match (method, parts.as_slice()) {
        ("GET", ["drive", "v3", "about"]) => about(state, asked),
        ("GET", ["drive", "v3", "changes", "startPageToken"]) => start_token(state, asked),
        ("GET", ["drive", "v3", "changes"]) => changes(state, asked),
        ("GET", ["drive", "v3", "files", "generateIds"]) => ids(state, asked),
        ("GET", ["drive", "v3", "files", file]) => get(state, asked, file),
        ("GET", ["drive", "v3", "files", file, "export"]) => export(state, asked, file),
        ("PATCH", ["drive", "v3", "files", file]) => rename(state, asked, file),
        ("GET", ["drive", "v3", "files", file, "revisions"]) => revisions(state, asked, file),
        ("GET", ["drive", "v3", "files", file, "revisions", id]) => {
            revision(state, asked, file, id)
        }
        ("PATCH", ["drive", "v3", "files", file, "revisions", id]) => pin(state, asked, file, id),
        ("GET", ["drive", "v3", "files", file, "permissions"]) => permissions(state, asked, file),
        ("POST", ["drive", "v3", "files", file, "permissions"]) => share(state, asked, file),
        ("DELETE", ["drive", "v3", "files", file, "permissions", id]) => {
            unshare(state, asked, file, id)
        }
        ("PATCH", ["upload", "drive", "v3", "files", file]) => {
            uploads::start(origin, state, asked, Some(file))
        }
        ("POST", ["upload", "drive", "v3", "files"]) => uploads::start(origin, state, asked, None),
        ("PUT", ["upload", "drive", "v3", "files"]) => uploads::put(state, asked, take),
        ("GET", ["v1", "documents", file]) => docs::get(state, asked, file),
        ("POST", ["v1", "documents", file]) if file.ends_with(":batchUpdate") => {
            let file = file.trim_end_matches(":batchUpdate");
            docs::update(state, asked, file)
        }
        ("GET", ["v1", "presentations", file]) => slides::get(state, asked, file),
        ("POST", ["v1", "presentations", file]) if file.ends_with(":batchUpdate") => {
            let file = file.trim_end_matches(":batchUpdate");
            slides::update(state, asked, file)
        }
        ("GET", ["v4", "spreadsheets", file]) => sheets::get(state, asked, file),
        ("POST", ["v4", "spreadsheets", file]) if file.ends_with(":batchUpdate") => {
            let file = file.trim_end_matches(":batchUpdate");
            sheets::update(state, asked, file)
        }
        _ => {
            state.violations.push(format!("{method} {}", asked.path));
            Err(refuse(404, "notFound"))
        }
    }
}

/// The first token for a refresh token that begins like this. Not a part of Drive.
fn token(state: &State, asked: &Asked) -> Answer {
    let form = String::from_utf8_lossy(&asked.body);
    let wanted = [
        "grant_type=refresh_token",
        "refresh_token=synthetic-",
        "client_id=",
    ];
    match wanted.iter().all(|part| form.contains(part)) {
        true => {
            let body = json!({ "access_token": state.tokens[0], "expires_in": 3600 });
            Ok(answer(200, Some(body)))
        }
        false => Err(refuse(400, "invalid_grant")),
    }
}

/// Google refuses a parameter that a method does not have.
pub fn only(state: &mut State, asked: &Asked, known: &[&str]) -> Result<(), Refusal> {
    let odd = asked.query.keys().find(|k| !known.contains(&k.as_str()));
    match odd {
        None => Ok(()),
        Some(odd) => {
            let what = format!("{} {} has no {odd}", asked.method, asked.path);
            state.violations.push(what);
            Err(refuse(400, "invalidParameter"))
        }
    }
}

/// An item of a shared drive is not found without `supportsAllDrives=true`.
pub fn reach(state: &State, asked: &Asked, file: &str) -> Result<(), Refusal> {
    let found = state
        .files
        .get(file)
        .ok_or_else(|| refuse(404, "notFound"))?;
    match found.drive.is_some() && !asked.is("supportsAllDrives") {
        true => Err(refuse(404, "notFound")),
        false => Ok(()),
    }
}

pub fn resource(state: &State, file: &str) -> Value {
    let file = &state.files[file];
    let mut body = json!({
        "kind": "drive#file", "id": file.id, "name": file.name, "mimeType": file.mime,
        "trashed": file.trashed, "version": file.version.to_string(),
        "capabilities": { "canModifyContent": true, "canShare": true, "canEdit": true },
    });
    if let Some(drive) = &file.drive {
        body["driveId"] = drive.as_str().into();
    }
    if let Some(native) = state.natives.get(&file.id) {
        body["modifiedTime"] = native.modified.as_str().into();
        body["capabilities"]["canDownload"] = (!native.locked).into();
        let closed = state.books.get(&file.id).is_some_and(|book| book.read_only);
        body["capabilities"]["canModifyContent"] = (!closed).into();
    }
    // A Docs editors file has no revision, checksum or size (fact A).
    if let Some(head) = file.revisions.last() {
        body["headRevisionId"] = head.id.as_str().into();
        body["modifiedTime"] = head.modified.as_str().into();
        body["md5Checksum"] = md5_hex(&head.bytes).into();
        body["size"] = head.bytes.len().to_string().into();
    }
    body
}

fn mask(asked: &Asked) -> &str {
    asked.get("fields").unwrap_or("kind,id,name,mimeType")
}

fn about(state: &mut State, asked: &Asked) -> Answer {
    only(state, asked, &["fields"])?;
    // The one method that refuses to guess what is wanted.
    let Some(mask) = asked.get("fields") else {
        return Err(refuse(400, "required"));
    };
    let user = json!({ "kind": "drive#user", "displayName": "Mira", "me": true,
        "permissionId": "account-mira", "emailAddress": "mira@example.test" });
    Ok(answer(200, Some(masked(&json!({ "user": user }), mask))))
}

fn start_token(state: &mut State, asked: &Asked) -> Answer {
    only(state, asked, &["fields", "driveId", "supportsAllDrives"])?;
    if asked.get("driveId").is_some() && !asked.is("supportsAllDrives") {
        return Err(refuse(403, "teamDrivesNotSupported"));
    }
    let token = json!({ "startPageToken": (state.changes.len() + 1).to_string() });
    Ok(answer(200, Some(token)))
}

fn changes(state: &mut State, asked: &Asked) -> Answer {
    let known = [
        "fields",
        "pageToken",
        "pageSize",
        "driveId",
        "supportsAllDrives",
        "spaces",
        "includeItemsFromAllDrives",
        "includeRemoved",
    ];
    only(state, asked, &known)?;
    let drive = asked.get("driveId");
    let all = asked.is("supportsAllDrives") && asked.is("includeItemsFromAllDrives");
    if drive.is_some() && !all {
        return Err(refuse(403, "teamDrivesNotSupported"));
    }
    let token = asked.get("pageToken").and_then(|t| t.parse::<usize>().ok());
    let Some(from) = token else {
        return Err(refuse(400, "invalidPageToken"));
    };
    let log = drive.unwrap_or("user");
    let of = |(at, entry): &(usize, &(String, String, bool))| *at + 1 >= from && entry.0 == log;
    let entries: Vec<(usize, (String, String, bool))> = state
        .changes
        .iter()
        .enumerate()
        .filter(of)
        .map(|(at, entry)| (at, entry.clone()))
        .collect();
    let page: Vec<Value> = entries
        .iter()
        .take(state.page)
        .map(|(_, (_, file, removed))| {
            let mut change = json!({ "kind": "drive#change", "changeType": "file",
                "fileId": file, "removed": removed, "time": "2027-01-01T00:00:00.000Z" });
            if !removed {
                change["file"] = resource(state, file);
            }
            change
        })
        .collect();
    let mut body = json!({ "changes": page });
    match entries.get(state.page) {
        Some((at, _)) => body["nextPageToken"] = (at + 1).to_string().into(),
        None => body["newStartPageToken"] = (state.changes.len() + 1).to_string().into(),
    }
    Ok(answer(200, Some(masked(&body, mask(asked)))))
}

fn ids(state: &mut State, asked: &Asked) -> Answer {
    only(state, asked, &["fields", "count", "space", "type"])?;
    let count = asked.get("count").map_or(10, |n| n.parse().unwrap());
    let ids: Vec<String> = (0..count).map(|_| state.id("made-")).collect();
    Ok(answer(200, Some(json!({ "ids": ids }))))
}

fn media(bytes: &[u8]) -> Answer {
    let mut response = answer(200, None);
    *response.body_mut() = axum::body::Body::from(bytes.to_vec());
    Ok(response)
}

/// Only for Docs, Sheets and Slides, and only up to 10 MB.
fn export(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(state, asked, &["mimeType"])?;
    if !state.files.contains_key(file) {
        return Err(refuse(404, "notFound"));
    }
    let Some(native) = state.natives.get(file) else {
        return Err(refuse(403, "fileNotExportable"));
    };
    if native.locked {
        return Err(refuse(403, "cannotExportFile"));
    }
    let wanted = asked.get("mimeType").unwrap_or_default();
    match native.exports.get(wanted) {
        None => Err(refuse(400, "badRequest")),
        Some(bytes) if bytes.len() > 10 * 1024 * 1024 => {
            Err(refuse(403, "exportSizeLimitExceeded"))
        }
        Some(bytes) => media(bytes),
    }
}

fn get(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(
        state,
        asked,
        &["fields", "alt", "supportsAllDrives", "acknowledgeAbuse"],
    )?;
    reach(state, asked, file)?;
    if asked.get("alt") == Some("media") {
        return media(&state.files[file].revisions.last().unwrap().bytes.clone());
    }
    let body = masked(&resource(state, file), mask(asked));
    Ok(answer(200, Some(body)))
}

fn rename(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(state, asked, &["fields", "supportsAllDrives"])?;
    reach(state, asked, file)?;
    let body = asked.json();
    let names: Vec<&String> = body.as_object().unwrap().keys().collect();
    if names == ["trashed"] {
        let file = state.files.get_mut(file).unwrap();
        file.trashed = body["trashed"] == true;
        return Ok(answer(200, Some(json!({ "id": file.id }))));
    }
    if names != ["name"] {
        state
            .violations
            .push(format!("metadata changed: {names:?}"));
    }
    state.files.get_mut(file).unwrap().name = body["name"].as_str().unwrap().into();
    let body = masked(&resource(state, file), mask(asked));
    Ok(answer(200, Some(body)))
}

fn entry(state: &State, file: &str, id: &str) -> Option<Value> {
    let rev = state.files[file].revisions.iter().find(|r| r.id == id)?;
    let mut body = json!({
        "kind": "drive#revision", "id": rev.id, "modifiedTime": rev.modified,
        "mimeType": "application/pdf", "md5Checksum": md5_hex(&rev.bytes),
        "size": rev.bytes.len().to_string(), "keepForever": rev.pinned,
    });
    if let Some(user) = &rev.user {
        body["lastModifyingUser"] = json!({ "displayName": "Somebody", "permissionId": user,
            "emailAddress": "somebody@example.test" });
    }
    Some(body)
}

/// Revision methods have no `supportsAllDrives` at all (fact T).
fn known_file(state: &State, file: &str) -> Result<(), Refusal> {
    match state.files.contains_key(file) {
        true => Ok(()),
        false => Err(refuse(404, "notFound")),
    }
}

fn revisions(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(state, asked, &["fields", "pageSize", "pageToken"])?;
    known_file(state, file)?;
    let from = match asked.get("pageToken") {
        None => 0,
        Some(token) => match token
            .strip_prefix("revisions-")
            .and_then(|t| t.parse().ok())
        {
            Some(from) => from,
            None => return Err(refuse(400, "invalidPageToken")),
        },
    };
    let ids: Vec<String> = state.files[file]
        .revisions
        .iter()
        .map(|r| r.id.clone())
        .collect();
    let page = ids.iter().skip(from).take(state.page);
    let page: Vec<Value> = page.map(|id| entry(state, file, id).unwrap()).collect();
    let mut body = json!({ "revisions": page });
    if from + state.page < ids.len() {
        body["nextPageToken"] = format!("revisions-{}", from + state.page).into();
    }
    Ok(answer(200, Some(masked(&body, mask(asked)))))
}

fn revision(state: &mut State, asked: &Asked, file: &str, id: &str) -> Answer {
    only(state, asked, &["fields", "alt", "acknowledgeAbuse"])?;
    known_file(state, file)?;
    let found = entry(state, file, id).ok_or_else(|| refuse(404, "notFound"))?;
    if asked.get("alt") == Some("media") {
        let revisions = &state.files[file].revisions;
        let rev = revisions.iter().find(|r| r.id == id).unwrap();
        // Fact D. The head can be read through the file instead.
        return match rev.pinned {
            true => media(&rev.bytes),
            false => Err(refuse(403, "downloadRestrictedForRevision")),
        };
    }
    Ok(answer(200, Some(masked(&found, mask(asked)))))
}

fn pin(state: &mut State, asked: &Asked, file: &str, id: &str) -> Answer {
    only(state, asked, &["fields"])?;
    known_file(state, file)?;
    if asked.json() != json!({ "keepForever": true }) {
        state
            .violations
            .push(format!("a revision changed: {}", asked.json()));
        return Err(refuse(403, "illegalKeepForeverModification"));
    }
    let revisions = &mut state.files.get_mut(file).unwrap().revisions;
    match revisions.iter_mut().find(|r| r.id == id) {
        None => return Err(refuse(404, "notFound")),
        Some(rev) => rev.pinned = true,
    }
    let body = entry(state, file, id).unwrap();
    Ok(answer(200, Some(masked(&body, mask(asked)))))
}

fn permissions(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(
        state,
        asked,
        &["fields", "pageSize", "pageToken", "supportsAllDrives"],
    )?;
    reach(state, asked, file)?;
    let from: usize = asked.get("pageToken").map_or(0, |t| t.parse().unwrap());
    let all = &state.files[file].permissions;
    let page: Vec<Value> = all.iter().skip(from).take(state.page).cloned().collect();
    let mut body = json!({ "permissions": page });
    if from + state.page < all.len() {
        body["nextPageToken"] = (from + state.page).to_string().into();
    }
    Ok(answer(200, Some(masked(&body, mask(asked)))))
}

fn share(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(
        state,
        asked,
        &["fields", "supportsAllDrives", "sendNotificationEmail"],
    )?;
    reach(state, asked, file)?;
    if asked.get("sendNotificationEmail") != Some("false") {
        state.violations.push("a mail about a permission".into());
    }
    let mut made = asked.json();
    made["id"] = state.id("p-").into();
    state
        .files
        .get_mut(file)
        .unwrap()
        .permissions
        .push(made.clone());
    Ok(answer(200, Some(masked(&made, mask(asked)))))
}

fn unshare(state: &mut State, asked: &Asked, file: &str, id: &str) -> Answer {
    only(state, asked, &["supportsAllDrives"])?;
    reach(state, asked, file)?;
    let permissions = &mut state.files.get_mut(file).unwrap().permissions;
    let before = permissions.len();
    permissions.retain(|p| p["id"] != id);
    match permissions.len() < before {
        // No body at all.
        true => Ok(answer(204, None)),
        false => Err(refuse(404, "notFound")),
    }
}
