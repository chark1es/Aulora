//! Google's OAuth and Calendar, as developers.google.com describes them. It
//! keeps the rules that matter here:
//!
//! - Codes work once, with PKCE. An access token lives for an hour. A refresh
//!   token stays, and a refresh sends no new one. A dead one is `invalid_grant`
//!   with status 400.
//! - Revoking one token ends every token of the account for this project.
//! - People can untick scopes.
//! - `nextSyncToken` is only on the last page. A sync token goes with none of
//!   `timeMin`, `timeMax`, `q` or `orderBy`, and brings deleted entries. An old one
//!   is 410 `fullSyncRequired`.
//! - `events.list` without `singleEvents` has series and their exceptions.
//! - An ID can be chosen, and a second insert is 409. `If-Match` fails with 412.
//! - `watch` has a unique channel ID, echoes its token and expires.
//! - A guest changes nothing but their own answer, unless the organizer lets them. Without
//!   `attendeesOmitted`, a list of guests replaces the one that is there.
//! - Nobody answers for others: a new event asks its guests.
//! - `sendUpdates` says who gets a mail. Guests without a Google account are external.
//! - `instances` has the times of a series, also those that were changed on their own. These
//!   stay when only the rule ends earlier, and go when the series begins at another time.
//! - `sequence` goes up when the organizer changes when an event is, and never down.
//! - A calendar that only shares when somebody is busy has no events. `freeBusy` needs a scope
//!   of its own, and names its problems for each calendar.
#![allow(dead_code)]
use super::{
    net::{Answer, Call, pkce},
    repeats::{self, instant, times},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub const SECRET: &str = "synthetic";
const LIST: &str = "https://www.googleapis.com/auth/calendar.calendarlist.readonly";
const READ: &str = "https://www.googleapis.com/auth/calendar.events.readonly";
const WRITE: &str = "https://www.googleapis.com/auth/calendar.events";
const BUSY: &str = "https://www.googleapis.com/auth/calendar.events.freebusy";
const HOUR: i64 = 60 * 60 * 1000;
/// What a guest may change in their own copy.
const OWN: [&str; 6] = [
    "attendees",
    "attendeesOmitted",
    "reminders",
    "colorId",
    "transparency",
    "visibility",
];

/// A mail that Google sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
    pub to: String,
    pub event: String,
}

struct Code {
    client: String,
    account: String,
    scopes: Vec<String>,
    challenge: String,
    redirect: String,
}

#[derive(Clone)]
struct Grant {
    client: String,
    account: String,
    scopes: Vec<String>,
}

#[derive(Clone)]
struct Event {
    /// When it last changed, for sync tokens.
    seq: u64,
    value: Value,
}

#[derive(Default)]
struct Calendar {
    entry: Value,
    /// Who sees it, by account.
    people: Vec<String>,
    events: BTreeMap<String, Event>,
}

#[derive(Clone, Debug)]
pub struct Channel {
    pub id: String,
    pub token: String,
    pub address: String,
    pub resource: String,
    pub calendar: String,
    pub expires_at: i64,
}

#[derive(Default)]
pub struct Google {
    /// Address by account ID.
    accounts: BTreeMap<String, String>,
    codes: HashMap<String, Code>,
    refresh: HashMap<String, Grant>,
    access: HashMap<String, (Grant, i64)>,
    count: u64,
    calendars: BTreeMap<String, Calendar>,
    seq: u64,
    /// Older sync tokens are forgotten.
    oldest: u64,
    pub page: Option<usize>,
    pub channels: Vec<Channel>,
    pub stopped: Vec<String>,
    /// Refuses to send notifications to this server.
    pub no_push: bool,
    pub mails: Vec<Mail>,
}

/// Its ID in other calendars, which a single change shares with its series.
fn uid(id: &str, event: &Value) -> String {
    let series = event["recurringEventId"].as_str();
    format!("{}@google.com", series.unwrap_or(id))
}

fn problem(status: u16, reason: &str) -> Answer {
    let error = json!({"code": status, "errors": [{"reason": reason}], "message": reason});
    Answer::new(status, json!({ "error": error }))
}

fn time(value: &Value) -> Option<i64> {
    let at = match value["dateTime"].as_str() {
        Some(time) => time.parse::<jiff::Timestamp>().ok()?,
        None => {
            let day = value["date"].as_str()?.parse::<jiff::civil::Date>().ok()?;
            day.in_tz("UTC").ok()?.timestamp()
        }
    };
    Some(at.as_millisecond())
}

impl Google {
    pub fn person(&mut self, id: &str, email: &str) {
        self.accounts.insert(id.into(), email.into());
    }

    pub fn calendar(&mut self, id: &str, people: &[&str], entry: Value) {
        let mut entry = entry;
        entry["id"] = id.into();
        let calendar = Calendar {
            entry,
            people: people.iter().map(|id| (*id).to_owned()).collect(),
            events: BTreeMap::new(),
        };
        self.calendars.insert(id.into(), calendar);
    }
    /// Its owner shares another part of it now.
    pub fn share(&mut self, id: &str, mut entry: Value) {
        entry["id"] = id.into();
        self.calendars.get_mut(id).unwrap().entry = entry;
    }
    /// Stops sharing it with everyone.
    pub fn unshare(&mut self, id: &str) {
        self.calendars.get_mut(id).unwrap().people.clear();
    }

    /// Saves an event as someone would in Google Calendar.
    pub fn put(&mut self, calendar: &str, id: &str, mut value: Value) {
        self.seq += 1;
        let seq = self.seq;
        value["id"] = id.into();
        value["etag"] = format!("\"{seq}\"").into();
        if value["status"].is_null() {
            value["status"] = "confirmed".into();
        }
        value["iCalUID"] = uid(id, &value).into();
        if value["organizer"].is_null() {
            value["organizer"] = json!({"self": true, "email": calendar});
        }
        let calendar = self.calendars.get_mut(calendar).unwrap();
        calendar.events.insert(id.into(), Event { seq, value });
    }
    pub fn remove(&mut self, calendar: &str, id: &str) {
        self.seq += 1;
        let (seq, events) = (
            self.seq,
            &mut self.calendars.get_mut(calendar).unwrap().events,
        );
        // "Deleted events are only guaranteed to have the id field populated."
        let value = json!({"id": id, "status": "cancelled", "etag": format!("\"{seq}\"")});
        events.insert(id.into(), Event { seq, value });
    }
    pub fn event(&self, calendar: &str, id: &str) -> Option<Value> {
        let event = self.calendars[calendar].events.get(id)?;
        Some(event.value.clone())
    }
    pub fn events(&self, calendar: &str) -> usize {
        let events = self.calendars[calendar].events.values();
        events
            .filter(|event| event.value["status"] != "cancelled")
            .count()
    }
    pub fn titles(&self, calendar: &str) -> Vec<String> {
        let events = self.calendars[calendar].events.values();
        events
            .filter(|event| event.value["status"] != "cancelled")
            .map(|event| event.value["summary"].as_str().unwrap().to_owned())
            .collect()
    }
    /// The ID of the event with this title.
    pub fn find(&self, calendar: &str, title: &str) -> Option<String> {
        let mut events = self.calendars[calendar].events.iter();
        let found = events.find(|(_, event)| event.value["summary"] == title);
        found.map(|(id, _)| id.clone())
    }
    /// Every sync token so far stops working.
    pub fn forget_tokens(&mut self) {
        self.seq += 1;
        self.oldest = self.seq;
    }

    /// The person agrees, and may leave scopes out.
    pub fn agree(&mut self, page: &str, account: &str, without: &[&str]) -> String {
        let page = url::Url::parse(page).unwrap();
        assert!(
            page.as_str()
                .starts_with("https://accounts.google.com/o/oauth2/v2/auth?")
        );
        let query: HashMap<String, String> = page.query_pairs().into_owned().collect();
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["access_type"], "offline");
        assert_eq!(query["code_challenge_method"], "S256");
        self.count += 1;
        let code = format!("code-{}", self.count);
        let scopes = query["scope"].split(' ');
        let scopes = scopes
            .filter(|scope| !without.iter().any(|end| scope.ends_with(end)))
            .map(str::to_owned)
            .collect();
        self.codes.insert(
            code.clone(),
            Code {
                client: query["client_id"].clone(),
                account: account.into(),
                scopes,
                challenge: query["code_challenge"].clone(),
                redirect: query["redirect_uri"].clone(),
            },
        );
        code
    }

    pub fn revoke(&mut self, client: &str, account: &str) {
        let gone = |grant: &Grant| grant.client == client && grant.account == account;
        self.refresh.retain(|_, grant| !gone(grant));
        self.access.retain(|_, (grant, _)| !gone(grant));
    }
    pub fn live(&self, client: &str, account: &str) -> usize {
        let grants = self.refresh.values();
        grants
            .filter(|grant| grant.client == client && grant.account == account)
            .count()
    }

    fn issue(&mut self, grant: &Grant, now: i64) -> Value {
        self.count += 1;
        let access = format!("access-{}", self.count);
        self.access
            .insert(access.clone(), (grant.clone(), now + HOUR));
        json!({"access_token": access, "expires_in": 3600, "token_type": "Bearer",
            "scope": grant.scopes.join(" ")})
    }

    fn token(&mut self, call: &Call, now: i64) -> Answer {
        let form = call.form();
        let error = |status, name: &str| Answer::new(status, json!({ "error": name }));
        if form["client_secret"] != SECRET {
            return error(401, "invalid_client");
        }
        if form["grant_type"] == "refresh_token" {
            let grant = self.refresh.get(&form["refresh_token"]).cloned();
            return match grant.filter(|grant| grant.client == form["client_id"]) {
                Some(grant) => Answer::ok(self.issue(&grant, now)),
                None => error(400, "invalid_grant"),
            };
        }
        assert_eq!(form["grant_type"], "authorization_code");
        let code = self.codes.remove(&form["code"]);
        let Some(code) = code.filter(|code| {
            code.client == form["client_id"]
                && code.redirect == form["redirect_uri"]
                && code.challenge == pkce(&form["code_verifier"])
        }) else {
            return error(400, "invalid_grant");
        };
        let grant = Grant {
            client: code.client.clone(),
            account: code.account.clone(),
            scopes: code.scopes,
        };
        let mut value = self.issue(&grant, now);
        let refresh = format!("refresh-{}", self.count);
        self.refresh.insert(refresh.clone(), grant.clone());
        value["refresh_token"] = refresh.into();
        if grant.scopes.iter().any(|scope| scope == "openid") {
            let claims = json!({
                "iss": "https://accounts.google.com", "aud": code.client, "sub": code.account,
                "email": self.accounts[&code.account], "exp": now / 1000 + 3600,
            });
            let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
            value["id_token"] = format!("e30.{payload}.sig").into();
        }
        Answer::ok(value)
    }

    pub fn answer(&mut self, call: &Call, now: i64) -> Answer {
        match call.path.as_str() {
            "/token" => return self.token(call, now),
            "/revoke" => {
                let token = call.form()["token"].clone();
                let grant = self.refresh.get(&token).cloned();
                let grant = grant.or_else(|| Some(self.access.get(&token)?.0.clone()));
                let Some(grant) = grant else {
                    return Answer::new(400, json!({"error": "invalid_token"}));
                };
                self.revoke(&grant.client, &grant.account);
                return Answer::ok(json!({}));
            }
            _ => {}
        }
        let grant = call
            .bearer()
            .and_then(|token| self.access.get(token))
            .filter(|(_, expires_at)| *expires_at > now)
            .map(|(grant, _)| grant.clone());
        let Some(grant) = grant else {
            return problem(401, "authError");
        };
        if call.path == "/drive/v3/about" {
            return Answer::ok(json!({"user": {
                "permissionId": grant.account, "emailAddress": self.accounts[&grant.account],
            }}));
        }
        self.api(&grant, call, now)
    }

    fn api(&mut self, grant: &Grant, call: &Call, now: i64) -> Answer {
        let has = |scope: &str| grant.scopes.iter().any(|held| held == scope);
        let path = call.path.strip_prefix("/calendar/v3/").unwrap();
        let parts: Vec<String> = path
            .split('/')
            .map(|part| {
                let part = part.replace('+', "%2B");
                let (part, _) = url::form_urlencoded::parse(part.as_bytes()).next().unwrap();
                part.into_owned()
            })
            .collect();
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        match (call.method.as_str(), &parts[..]) {
            ("GET", ["users", "me", "calendarList"]) => {
                if !has(LIST) {
                    return problem(403, "insufficientPermissions");
                }
                let mine = self
                    .calendars
                    .values()
                    .filter(|calendar| calendar.people.contains(&grant.account));
                let items: Vec<_> = mine.map(|calendar| calendar.entry.clone()).collect();
                Answer::ok(json!({"items": items, "nextSyncToken": "list"}))
            }
            ("POST", ["channels", "stop"]) => {
                let body = call.json();
                let same = |c: &Channel| body["id"] == c.id && body["resourceId"] == c.resource;
                let Some(at) = self.channels.iter().position(same) else {
                    return problem(404, "notFound");
                };
                let channel = self.channels.remove(at);
                self.stopped.push(channel.id);
                Answer::new(204, Value::Null)
            }
            ("POST", ["freeBusy"]) => {
                if !has(BUSY) {
                    return problem(403, "insufficientPermissions");
                }
                self.busy(&grant.account, call)
            }
            (method, ["calendars", calendar, "events", rest @ ..]) => {
                let reads = method == "GET" || *rest == ["watch"];
                if !(has(WRITE) || (reads && has(READ))) {
                    return problem(403, "insufficientPermissions");
                }
                let shared = self
                    .calendars
                    .get(*calendar)
                    .is_some_and(|found| found.people.contains(&grant.account));
                let busy = |id: &str| self.calendars[id].entry["accessRole"] == "freeBusyReader";
                if !shared || busy(calendar) {
                    return problem(404, "notFound");
                }
                match (method, rest) {
                    ("GET", []) => self.list(calendar, call),
                    ("POST", ["watch"]) => self.watch(calendar, call, now),
                    ("POST", []) => self.insert(calendar, call),
                    ("GET", [id, "instances"]) => self.instances(calendar, id, call),
                    (_, [id]) => self.one(calendar, id, call),
                    _ => problem(404, "notFound"),
                }
            }
            _ => problem(404, "notFound"),
        }
    }

    fn list(&self, calendar: &str, call: &Call) -> Answer {
        let get = |name: &str| call.query.get(name).map(String::as_str);
        let sync = get("syncToken");
        if sync.is_some()
            && ["timeMin", "timeMax", "q", "orderBy", "updatedMin"]
                .iter()
                .any(|name| get(name).is_some())
        {
            return problem(400, "invalid");
        }
        // Only the master of a series and its single changes share one.
        let own = get("iCalUID");
        assert!(own.is_none() || sync.is_none());
        let after: u64 = match sync {
            Some(token) => match token.strip_prefix("sync=").and_then(|n| n.parse().ok()) {
                Some(seq) if seq >= self.oldest => seq,
                _ => return problem(410, "fullSyncRequired"),
            },
            None => 0,
        };
        let from = get("timeMin").map(|text| text.parse::<jiff::Timestamp>().unwrap());
        let mut rows: Vec<&Event> = self.calendars[calendar]
            .events
            .values()
            .filter(|event| event.seq > after)
            .filter(|event| {
                let id = event.value["id"].as_str().unwrap();
                own.is_none_or(|own| uid(id, &event.value) == own)
            })
            .filter(|event| {
                // Cancelled times of a series are always there, other deleted
                // events only with a sync token.
                sync.is_some()
                    || event.value["status"] != "cancelled"
                    || event.value["recurringEventId"].is_string()
            })
            .filter(|event| {
                let end = time(&event.value["end"]);
                let recurring = event.value["recurrence"].is_array();
                let old = from
                    .zip(end)
                    .is_some_and(|(from, end)| end <= from.as_millisecond());
                recurring || !old
            })
            .collect();
        rows.sort_by_key(|event| event.seq);
        let size: usize = get("maxResults").map_or(250, |text| text.parse().unwrap());
        let size = self.page.map_or(size, |most| most.min(size));
        let skip: usize = match get("pageToken") {
            Some(token) => match token.strip_prefix("page ").and_then(|n| n.parse().ok()) {
                Some(skip) => skip,
                None => return problem(400, "invalid"),
            },
            None => 0,
        };
        let items: Vec<_> = rows
            .iter()
            .skip(skip)
            .take(size)
            .map(|event| event.value.clone())
            .collect();
        let mut body = json!({"kind": "calendar#events", "items": items});
        if skip + size < rows.len() {
            // With a space, because a token can hold anything.
            body["nextPageToken"] = format!("page {}", skip + size).into();
        } else {
            body["nextSyncToken"] = format!("sync={}", self.seq).into();
        }
        Answer::ok(body)
    }

    fn insert(&mut self, calendar: &str, call: &Call) -> Answer {
        let mut value = call.json();
        let id = value["id"].as_str().unwrap().to_owned();
        let base32hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'v').contains(&b);
        assert!((5..=1024).contains(&id.len()) && id.bytes().all(base32hex));
        if self.calendars[calendar].events.contains_key(&id) {
            return problem(409, "duplicate");
        }
        if let Some(reason) = repeats::problem(&value) {
            return problem(400, reason);
        }
        let says = |name: &str| call.query.get(name).map(String::as_str);
        if says("supportsAttachments") != Some("true") {
            value.as_object_mut().unwrap().remove("attachments");
        }
        if says("conferenceDataVersion") != Some("1") {
            value.as_object_mut().unwrap().remove("conferenceData");
        }
        let request = value["conferenceData"]["createRequest"]["requestId"].clone();
        if let Some(request) = request.as_str() {
            value["conferenceData"] = json!({"conferenceId": format!("meet-{request}"),
                "conferenceSolution": {"key": {"type": "hangoutsMeet"}}});
        }
        value["sequence"] = 0.into();
        for guest in value["attendees"].as_array_mut().into_iter().flatten() {
            // Whose calendar it is says so. Google works that out itself.
            guest["self"] = (guest["email"] == calendar).into();
            if guest["self"] != true || guest["responseStatus"].is_null() {
                guest["responseStatus"] = "needsAction".into();
            }
        }
        self.put(calendar, &id, value);
        let there = self.event(calendar, &id).unwrap();
        self.mail(&there, call, true);
        Answer::ok(there)
    }

    /// Who gets a mail about an event of the organizer, or about an answer to them.
    fn mail(&mut self, event: &Value, call: &Call, organizes: bool) {
        let to_all = match call.query.get("sendUpdates").map(String::as_str) {
            Some("all") => true,
            Some("externalOnly") => false,
            other => panic!("nobody said who gets a mail: {other:?}"),
        };
        let guests = event["attendees"].as_array().into_iter().flatten();
        let others = guests.filter(|guest| guest["self"] != true);
        let others = others.filter(|guest| organizes || guest["organizer"] == true);
        for guest in others {
            let to = guest["email"].as_str().unwrap().to_owned();
            let known = self.accounts.values().any(|email| *email == to);
            if to_all || !known {
                let event = event["id"].as_str().unwrap().to_owned();
                self.mails.push(Mail { to, event });
            }
        }
    }

    /// One time of a series that nobody changed.
    fn usual(&self, calendar: &str, id: &str) -> Option<Value> {
        let (series, mark) = id.rsplit_once('_')?;
        let event = self.event(calendar, series)?;
        let time = times(&event).into_iter().find(|time| time.mark == mark)?;
        let mut one = event.clone();
        let fields = one.as_object_mut().unwrap();
        fields.remove("recurrence");
        let etag = event["etag"].as_str().unwrap().trim_matches('"').to_owned();
        one["id"] = id.into();
        one["etag"] = format!("\"{etag}-{mark}\"").into();
        one["recurringEventId"] = series.into();
        one["originalStartTime"] = time.start.clone();
        (one["start"], one["end"]) = (time.start, time.end);
        Some(one)
    }

    /// The times of a series that were changed on their own.
    fn own(&self, calendar: &str, series: &str) -> Vec<Value> {
        let all = self.calendars[calendar].events.values();
        let own = all.filter(|event| event.value["recurringEventId"] == series);
        own.map(|event| event.value.clone()).collect()
    }

    fn instances(&self, calendar: &str, id: &str, call: &Call) -> Answer {
        let get = |name: &str| call.query.get(name).map(String::as_str);
        let series = self.event(calendar, id);
        let Some(series) = series.filter(|event| event["status"] != "cancelled") else {
            return problem(404, "notFound");
        };
        if !series["recurrence"].is_array() {
            return problem(400, "invalid");
        }
        let mut all = self.own(calendar, id);
        for time in times(&series) {
            if all.iter().all(|one| one["originalStartTime"] != time.start) {
                all.extend(self.usual(calendar, &format!("{id}_{}", time.mark)));
            }
        }
        if get("showDeleted") != Some("true") {
            all.retain(|one| one["status"] != "cancelled");
        }
        if let Some(from) = get("timeMin") {
            let from: jiff::Timestamp = from.parse().unwrap();
            all.retain(|one| instant(&one["end"]).is_some_and(|end| end > from.as_millisecond()));
        }
        if let Some(wanted) = get("originalStart") {
            // A date for whole days, and otherwise a moment.
            let wanted = match wanted.parse::<jiff::Timestamp>() {
                Ok(at) => at.as_millisecond(),
                Err(_) => instant(&json!({ "date": wanted })).unwrap(),
            };
            all.retain(|one| instant(&one["originalStartTime"]) == Some(wanted));
        }
        all.sort_by_key(|one| instant(&one["originalStartTime"]));
        let most = get("maxResults").map_or(250, |text| text.parse().unwrap());
        assert!((1..=2500).contains(&most));
        all.truncate(most);
        Answer::ok(json!({"kind": "calendar#events", "items": all}))
    }

    fn one(&mut self, calendar: &str, id: &str, call: &Call) -> Answer {
        let there = self.event(calendar, id);
        let Some(before) = there.or_else(|| self.usual(calendar, id)) else {
            return problem(404, "notFound");
        };
        if call.method == "GET" {
            return Answer::ok(before);
        }
        if before["status"] == "cancelled" {
            return problem(410, "deleted");
        }
        let wanted = call.header("if-match");
        if wanted.is_some_and(|version| before["etag"] != version) {
            return problem(412, "conditionNotMet");
        }
        let organizes = before["organizer"]["self"] == true;
        let may = organizes || before["guestsCanModify"] == true;
        if call.method == "DELETE" {
            if !may {
                return problem(403, "forbiddenForNonOrganizer");
            }
            self.mail(&before, call, organizes);
            self.delete(calendar, id, &before);
            return Answer::new(204, Value::Null);
        }
        assert_eq!(call.method, "PATCH");
        let mut patch = call.json();
        let names = patch.as_object().unwrap().keys();
        if !may && names.into_iter().any(|name| !OWN.contains(&name.as_str())) {
            return problem(403, "forbiddenForNonOrganizer");
        }
        if patch["sequence"].as_i64() < before["sequence"].as_i64() && !patch["sequence"].is_null()
        {
            return problem(400, "invalidSequenceValue");
        }
        let mut answers = false;
        if let Some(guests) = patch["attendees"].as_array().cloned() {
            let omitted = patch["attendeesOmitted"] == true;
            if !omitted && !may {
                return problem(403, "forbiddenForNonOrganizer");
            }
            let mut all = before["attendees"].as_array().cloned().unwrap_or_default();
            for guest in guests {
                let own = all.iter_mut().find(|own| own["email"] == guest["email"]);
                let own = own.filter(|own| own["self"] == true && omitted);
                let Some(own) = own else {
                    // Nobody answers for somebody else.
                    return problem(403, "forbidden");
                };
                merge(own, &guest);
                if own["comment"] == "" {
                    own.as_object_mut().unwrap().remove("comment");
                }
                answers = true;
            }
            patch["attendees"] = all.into();
        }
        let mut after = before.clone();
        merge(&mut after, &patch);
        for end in ["start", "end"] {
            // "date" and "dateTime" together aren't a time.
            if after[end]["date"].is_string() == after[end]["dateTime"].is_string() {
                return problem(400, "invalid");
            }
        }
        if after["recurringEventId"].is_string() && !patch["recurrence"].is_null() {
            return problem(400, "invalidRecurrence");
        }
        if let Some(reason) = repeats::problem(&after) {
            return problem(400, reason);
        }
        let differs = |name: &str| {
            let is = |event: &Value| (instant(&event[name]), event[name]["date"].is_string());
            is(&before) != is(&after)
        };
        let moves = differs("start") || differs("end");
        if organizes && (moves || before["recurrence"] != after["recurrence"]) {
            let sequence = before["sequence"].as_i64().unwrap_or_default();
            after["sequence"] = (sequence + 1).into();
        }
        if moves && after["recurrence"].is_array() {
            for own in self.own(calendar, id) {
                self.remove(calendar, own["id"].as_str().unwrap());
            }
        }
        self.put(calendar, id, after);
        let there = self.event(calendar, id).unwrap();
        self.mail(&there, call, !answers);
        Answer::ok(there)
    }

    /// One time of a series stays as one that doesn't happen. A series goes with all of it.
    fn delete(&mut self, calendar: &str, id: &str, before: &Value) {
        for own in self.own(calendar, id) {
            self.remove(calendar, own["id"].as_str().unwrap());
        }
        self.remove(calendar, id);
        if before["recurringEventId"].is_string() {
            let there = self.calendars.get_mut(calendar).unwrap();
            let value = &mut there.events.get_mut(id).unwrap().value;
            for name in ["recurringEventId", "originalStartTime"] {
                value[name] = before[name].clone();
            }
        }
    }

    /// When people are busy, with what touches put together.
    fn busy(&self, account: &str, call: &Call) -> Answer {
        let body = call.json();
        let time = |name: &str| -> i64 {
            let time: jiff::Timestamp = body[name].as_str().unwrap().parse().unwrap();
            time.as_millisecond()
        };
        let (from, to) = (time("timeMin"), time("timeMax"));
        if to <= from {
            return problem(400, "timeRangeEmpty");
        }
        if to - from > 92 * 24 * HOUR {
            return problem(400, "timeRangeTooLong");
        }
        let items = body["items"].as_array().unwrap();
        assert!(items.len() <= 50);
        let mut calendars = json!({});
        for item in items {
            let id = item["id"].as_str().unwrap();
            let found = self.calendars.get(id);
            let found = found.filter(|found| found.people.iter().any(|one| one == account));
            calendars[id] = match found {
                None => json!({"errors": [{"domain": "global", "reason": "notFound"}]}),
                Some(found) => json!({"busy": stretches(found, from, to)}),
            };
        }
        Answer::ok(
            json!({"kind": "calendar#freeBusy", "timeMin": body["timeMin"],
            "timeMax": body["timeMax"], "calendars": calendars}),
        )
    }

    fn watch(&mut self, calendar: &str, call: &Call, now: i64) -> Answer {
        let body = call.json();
        let text = |name: &str| body[name].as_str().unwrap().to_owned();
        assert_eq!(body["type"], "web_hook");
        assert!(text("id").len() <= 64 && text("token").len() <= 256);
        if self.no_push || !text("address").starts_with("https://") {
            return problem(400, "push.webhookUrlNotHttps");
        }
        if self.channels.iter().any(|channel| channel.id == text("id")) {
            return problem(400, "channelIdNotUnique");
        }
        let most = now + 7 * 24 * HOUR;
        let channel = Channel {
            id: text("id"),
            token: text("token"),
            address: text("address"),
            resource: format!("resource-{calendar}"),
            calendar: calendar.into(),
            expires_at: body["expiration"].as_i64().unwrap().min(most),
        };
        // The API sends 64-bit numbers as text.
        let answer = json!({"kind": "api#channel", "id": channel.id,
            "resourceId": channel.resource, "expiration": channel.expires_at.to_string()});
        self.channels.push(channel);
        Answer::ok(answer)
    }
}

fn stretches(calendar: &Calendar, from: i64, to: i64) -> Vec<Value> {
    let blocks = calendar.events.values().map(|event| &event.value);
    let blocks = blocks.filter(|event| event["status"] == "confirmed");
    let blocks = blocks.filter(|event| event["transparency"] != "transparent");
    let mut all: Vec<(i64, i64)> = blocks
        .flat_map(|event| match event["recurrence"].is_array() {
            true => times(event)
                .iter()
                .map(|time| (time.at, time.until))
                .collect(),
            false => vec![(
                instant(&event["start"]).unwrap(),
                instant(&event["end"]).unwrap(),
            )],
        })
        .filter(|(starts, ends)| *starts < to && *ends > from)
        .map(|(starts, ends)| (starts.max(from), ends.min(to)))
        .collect();
    all.sort_unstable();
    let mut out: Vec<(i64, i64)> = vec![];
    for (starts, ends) in all {
        match out.last_mut() {
            Some(last) if starts <= last.1 => last.1 = last.1.max(ends),
            _ => out.push((starts, ends)),
        }
    }
    let time = |at: i64| jiff::Timestamp::from_millisecond(at).unwrap().to_string();
    out.iter()
        .map(|(starts, ends)| json!({"start": time(*starts), "end": time(*ends)}))
        .collect()
}

/// Patch semantics: objects merge, `null` removes, everything else replaces.
fn merge(target: &mut Value, patch: &Value) {
    let Some(fields) = patch.as_object() else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    for (name, value) in fields {
        if value.is_null() {
            target.as_object_mut().unwrap().remove(name);
        } else {
            merge(&mut target[name.as_str()], value);
        }
    }
}
