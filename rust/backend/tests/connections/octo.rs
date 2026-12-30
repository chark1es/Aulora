//! GitHub, as docs.github.com describes it for a GitHub App with expiring user
//! tokens. It keeps the rules that matter here:
//!
//! - A code works once, with its PKCE verifier and its exact callback address.
//! - An access token lives for 8 hours and a refresh token for six months. "Once
//!   you use a refresh token, that refresh token and the old user access token
//!   will no longer work."
//! - Token errors come with status 200.
//! - A person sees a repository only if it is theirs and the app was given it.
//!   Anything else is a 404.
//! - `ETag`, `If-None-Match` and 304, which costs nothing of the limit.
//! - Pages with a `Link` header, and limits with `X-RateLimit-*`.
//! - The list of issues has the pull requests in it, and a user's token can't
//!   search for both at once.
#![allow(dead_code)]
use super::net::{Answer, Call, pkce};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

pub const CLIENT: &str = "github-client";
pub const SECRET: &str = "synthetic";
const HOUR: i64 = 60 * 60 * 1000;

#[derive(Clone)]
struct Pair {
    client: String,
    user: u64,
    refresh: String,
    expires_at: i64,
}

struct Code {
    client: String,
    user: u64,
    challenge: String,
    redirect: String,
}

pub struct Repo {
    pub private: bool,
    /// Who may see it.
    pub people: Vec<u64>,
    /// The app was given it.
    pub selected: bool,
    pub items: BTreeMap<u64, Value>,
    pub comments: Vec<(u64, Value)>,
}

#[derive(Default)]
pub struct Octo {
    logins: BTreeMap<u64, String>,
    codes: HashMap<String, Code>,
    /// By access token.
    tokens: HashMap<String, Pair>,
    count: u64,
    /// Secrets by client ID, of apps that were registered from a manifest.
    apps: HashMap<String, String>,
    /// Codes that GitHub gave for a manifest.
    manifests: Vec<String>,
    pub repos: BTreeMap<String, Repo>,
    /// An old name and the new one.
    pub renamed: HashMap<String, String>,
    /// Requests left in this hour, and when it ends in seconds.
    pub left: Option<(u64, i64)>,
    pub incomplete: bool,
    pub page: Option<usize>,
    /// How many seconds new tokens live, if not eight hours.
    pub lifetime: Option<i64>,
    /// Every new token is the last one again.
    pub stuck: bool,
}

fn problem(status: u16, message: &str) -> Answer {
    Answer::new(status, json!({"message": message}))
}

impl Octo {
    pub fn person(&mut self, id: u64, login: &str) {
        self.logins.insert(id, login.into());
    }

    pub fn repo(&mut self, name: &str, private: bool, people: &[u64]) -> &mut Repo {
        let repo = Repo {
            private,
            people: people.to_vec(),
            selected: true,
            items: BTreeMap::new(),
            comments: vec![],
        };
        self.repos.entry(name.into()).or_insert(repo)
    }

    /// Opens an issue or, with `pull`, a pull request.
    pub fn open(&mut self, repo: &str, number: u64, pull: bool, author: u64, title: &str) {
        let author = json!({"id": author, "login": self.logins[&author]});
        let mut item = json!({
            "number": number, "title": title, "state": "open", "user": author, "body": "Text",
            "labels": [{"name": "bug"}], "assignees": [], "comments": 0,
            "created_at": "2027-01-10T08:00:00Z", "updated_at": "2027-01-10T08:00:00Z",
            "html_url": "https://evil.example/", "requested_reviewers": [],
        });
        if pull {
            item["draft"] = false.into();
            item["merged_at"] = Value::Null;
            item["base"] = json!({"label": "octo:main"});
            item["head"] = json!({"label": "octo:work"});
            item["additions"] = 3.into();
            item["deletions"] = 1.into();
            item["changed_files"] = 1.into();
            item["mergeable"] = Value::Null;
        }
        item["test_pull"] = pull.into();
        let repo = self.repos.get_mut(repo).unwrap();
        repo.items.insert(number, item);
    }

    pub fn change(&mut self, repo: &str, number: u64, name: &str, value: Value) {
        let repo = self.repos.get_mut(repo).unwrap();
        repo.items.get_mut(&number).unwrap()[name] = value;
    }

    /// What happens on GitHub's page: the person agrees.
    pub fn agree(&mut self, page: &str, user: u64) -> String {
        let page = url::Url::parse(page).unwrap();
        assert!(
            page.as_str()
                .starts_with("https://github.com/login/oauth/authorize?")
        );
        let query: HashMap<String, String> = page.query_pairs().into_owned().collect();
        let client = query["client_id"].clone();
        assert!(client == CLIENT || self.apps.contains_key(&client));
        assert_eq!(query["code_challenge_method"], "S256");
        // "No other scopes are supported for GitHub Apps."
        assert_eq!(query["scope"], "offline_access");
        assert_eq!(query["redirect_uri"], "https://team.example/oauth/github");
        self.count += 1;
        let code = format!("code-{}", self.count);
        self.codes.insert(
            code.clone(),
            Code {
                client,
                user,
                challenge: query["code_challenge"].clone(),
                redirect: query["redirect_uri"].clone(),
            },
        );
        code
    }

    /// The person revokes the app in their settings.
    pub fn revoke(&mut self, user: u64) {
        self.tokens.retain(|_, pair| pair.user != user);
    }
    /// How many grants of this person still work.
    pub fn live(&self, user: u64) -> usize {
        self.tokens
            .values()
            .filter(|pair| pair.user == user)
            .count()
    }

    fn known(&self, client: &str, secret: &str) -> bool {
        let app = self.apps.get(client).map(String::as_str);
        app == Some(secret) || (client == CLIENT && secret == SECRET)
    }

    /// The owner presses the button on GitHub's page for a new app.
    pub fn register(&mut self, form: &str) -> (String, Value) {
        let (_, rest) = form
            .split_once("action=\"https://github.com/settings/apps/new?state=")
            .unwrap();
        let (state, rest) = rest.split_once('"').unwrap();
        let (_, rest) = rest.split_once("name=\"manifest\" value=\"").unwrap();
        let (manifest, _) = rest.split_once('"').unwrap();
        let manifest = manifest.replace("&quot;", "\"").replace("&amp;", "&");
        self.count += 1;
        let code = format!("manifest-{}", self.count);
        self.manifests.push(code.clone());
        let manifest = serde_json::from_str(&manifest).unwrap();
        (format!("code={code}&state={state}"), manifest)
    }

    /// "Create a GitHub App from a manifest". The code works once.
    fn convert(&mut self, call: &Call) -> Answer {
        let code = call.path.split('/').nth(2).unwrap();
        let Some(at) = self.manifests.iter().position(|one| one == code) else {
            return problem(404, "Not Found");
        };
        self.manifests.remove(at);
        self.count += 1;
        let (client, secret) = (format!("app-{}", self.count), "made-by-github");
        self.apps.insert(client.clone(), secret.into());
        Answer::new(
            201,
            json!({"id": 5, "slug": "aulora-team", "client_id": client, "client_secret": secret,
                "webhook_secret": "hook-by-github", "pem": "a-private-key",
                "html_url": "https://github.com/apps/aulora-team"}),
        )
    }

    fn issue(&mut self, client: &str, user: u64, now: i64) -> Answer {
        self.count += u64::from(!self.stuck);
        let lifetime = self.lifetime.unwrap_or(8 * HOUR / 1000);
        let (access, refresh) = (
            format!("access-{}", self.count),
            format!("refresh-{}", self.count),
        );
        let pair = Pair {
            client: client.into(),
            user,
            refresh: refresh.clone(),
            expires_at: now + lifetime * 1000,
        };
        self.tokens.insert(access.clone(), pair);
        Answer::ok(json!({
            "access_token": access, "expires_in": lifetime, "refresh_token": refresh,
            "refresh_token_expires_in": 15897600, "scope": "", "token_type": "bearer",
        }))
    }

    fn token(&mut self, call: &Call, now: i64) -> Answer {
        assert_eq!(call.header("accept"), Some("application/json"));
        let form = call.form();
        let error = |name: &str| Answer::ok(json!({"error": name, "error_description": "x"}));
        let client = form["client_id"].as_str();
        if !self.known(client, &form["client_secret"]) {
            return error("incorrect_client_credentials");
        }
        if form.get("grant_type").map(String::as_str) == Some("refresh_token") {
            let old = self
                .tokens
                .iter()
                .find(|(_, pair)| pair.refresh == form["refresh_token"] && pair.client == client)
                .map(|(access, pair)| (access.clone(), pair.user));
            let Some((access, user)) = old else {
                return error("bad_refresh_token");
            };
            self.tokens.remove(&access);
            return self.issue(client, user, now);
        }
        let Some(code) = self.codes.remove(&form["code"]) else {
            return error("bad_verification_code");
        };
        if code.client != client {
            return error("bad_verification_code");
        }
        if form["redirect_uri"] != code.redirect {
            return error("redirect_uri_mismatch");
        }
        if pkce(&form["code_verifier"]) != code.challenge {
            return error("bad_verification_code");
        }
        self.issue(client, code.user, now)
    }

    fn end(&mut self, call: &Call) -> Answer {
        let basic = call.header("authorization").unwrap();
        let pair = STANDARD.decode(basic.strip_prefix("Basic ").unwrap());
        let pair = String::from_utf8(pair.unwrap()).unwrap();
        let (client, secret) = pair.split_once(':').unwrap();
        if !self.known(client, secret) || call.path.split('/').nth(2) != Some(client) {
            return problem(404, "Not Found");
        }
        let body = call.json();
        let token = body["access_token"].as_str().unwrap();
        let Some(pair) = self.tokens.remove(token) else {
            return problem(404, "Not Found");
        };
        if call.path.ends_with("/grant") {
            self.revoke(pair.user);
        }
        Answer::new(204, Value::Null)
    }

    pub fn answer(&mut self, host: &str, call: &Call, now: i64) -> Answer {
        if host == "github.com" {
            assert_eq!(
                (call.method.as_str(), call.path.as_str()),
                ("POST", "/login/oauth/access_token")
            );
            return self.token(call, now);
        }
        if call.method == "DELETE" {
            return self.end(call);
        }
        if call.path.starts_with("/app-manifests/") {
            return self.convert(call);
        }
        let user = call
            .bearer()
            .and_then(|token| self.tokens.get(token))
            .filter(|pair| pair.expires_at > now)
            .map(|pair| pair.user);
        let Some(user) = user else {
            return problem(401, "Bad credentials");
        };
        if let Some((0, reset)) = self.left {
            if now < reset * 1000 {
                return problem(403, "API rate limit exceeded")
                    .with("x-ratelimit-remaining", 0)
                    .with("x-ratelimit-reset", reset)
                    .with("x-ratelimit-resource", "core");
            }
            self.left = None;
        }
        let mut answer = self.api(user, call, now);
        if answer.status == 200 {
            let tag = Sha256::digest(answer.body.to_string().as_bytes());
            let etag = format!(
                "W/\"{:02x}{:02x}{:02x}{:02x}\"",
                tag[0], tag[1], tag[2], tag[3]
            );
            if call.header("if-none-match") == Some(etag.as_str()) {
                return Answer::new(304, Value::Null).with("etag", etag);
            }
            answer = answer.with("etag", etag);
        }
        if let Some((left, reset)) = &mut self.left {
            *left -= 1;
            answer = answer
                .with("x-ratelimit-remaining", *left)
                .with("x-ratelimit-reset", *reset)
                .with("x-ratelimit-resource", "core");
        }
        answer
    }

    fn visible(&self, name: &str, user: u64) -> bool {
        self.repos
            .get(name)
            .is_some_and(|repo| repo.selected && repo.people.contains(&user))
    }

    fn page(&self, call: &Call, rows: Vec<Value>, wrap: Option<&str>) -> Answer {
        let number = |name: &str, or: usize| {
            call.query
                .get(name)
                .map_or(or, |text| text.parse::<usize>().unwrap())
        };
        let asked = number("per_page", 30).min(100);
        let size = self.page.map_or(asked, |most| most.min(asked));
        let page = number("page", 1);
        let (total, more) = (rows.len(), rows.len() > page * size);
        let part: Vec<Value> = rows
            .into_iter()
            .skip((page - 1) * size)
            .take(size)
            .collect();
        let body = match wrap {
            Some("items") => json!({"total_count": total, "items": part,
                "incomplete_results": self.incomplete}),
            Some(name) => json!({"total_count": part.len(), name: part}),
            None => Value::Array(part),
        };
        let answer = Answer::ok(body);
        if more {
            let next = format!("<https://api.github.com/x?page={}>; rel=\"next\"", page + 1);
            return answer.with("link", next);
        }
        answer
    }

    fn api(&mut self, user: u64, call: &Call, now: i64) -> Answer {
        let parts: Vec<&str> = call.path.trim_start_matches('/').split('/').collect();
        match parts[..] {
            ["user"] => Answer::ok(json!({"id": user, "login": self.logins[&user]})),
            ["user", "installations"] => {
                let one = json!({"id": 1, "account": {"login": "octo"},
                    "repository_selection": "selected", "suspended_at": null});
                self.page(call, vec![one], Some("installations"))
            }
            ["user", "installations", "1", "repositories"] => {
                let rows = self
                    .repos
                    .iter()
                    .filter(|(name, _)| self.visible(name, user));
                let rows = rows.map(|(name, repo)| describe(name, repo)).collect();
                self.page(call, rows, Some("repositories"))
            }
            ["search", "issues"] => self.search(user, call),
            ["repos", owner, name, ref rest @ ..] => {
                let name = format!("{owner}/{name}");
                if let Some(new) = self.renamed.get(&name) {
                    let to = format!("https://api.github.com/repos/{new}/{}", rest.join("/"));
                    let to = to.trim_end_matches('/').to_owned();
                    return problem(301, "Moved Permanently").with("location", to);
                }
                if !self.visible(&name, user) {
                    return problem(404, "Not Found");
                }
                self.in_repo(user, &name, rest, call, now)
            }
            _ => problem(404, "Not Found"),
        }
    }

    fn in_repo(&mut self, user: u64, name: &str, rest: &[&str], call: &Call, now: i64) -> Answer {
        let login = self.logins[&user].clone();
        let repo = &self.repos[name];
        let item = |number: &str| {
            let number: u64 = number.parse().ok()?;
            Some((number, repo.items.get(&number)?))
        };
        match (call.method.as_str(), rest) {
            ("GET", []) => Answer::ok(describe(name, repo)),
            ("GET", [list @ ("issues" | "pulls")]) => {
                assert_eq!(call.query["sort"], "updated");
                let state = call.query["state"].as_str();
                let rows = repo
                    .items
                    .values()
                    .filter(|item| *list == "issues" || item["test_pull"] == true)
                    .filter(|item| state == "all" || item["state"] == state)
                    .map(|item| shown(item, *list == "issues"))
                    .collect();
                self.page(call, rows, None)
            }
            ("GET", [list @ ("issues" | "pulls"), number]) => match item(number) {
                Some((_, item)) if *list == "issues" || item["test_pull"] == true => {
                    Answer::ok(shown(item, *list == "issues"))
                }
                _ => problem(404, "Not Found"),
            },
            ("GET", ["issues", number, "comments"]) => {
                let since = call.query.get("since").cloned().unwrap_or_default();
                let rows = repo.comments.iter();
                let rows = rows
                    .filter(|(of, row)| {
                        of.to_string() == *number
                            && row["updated_at"].as_str() >= Some(since.as_str())
                    })
                    .map(|(_, row)| row.clone())
                    .collect();
                self.page(call, rows, None)
            }
            ("POST", ["issues", number, "comments"]) => {
                let Some((number, _)) = item(number) else {
                    return problem(404, "Not Found");
                };
                let body = call.json()["body"].as_str().unwrap().to_owned();
                self.count += 1;
                let id = self.count;
                let at = jiff::Timestamp::from_second(now / 1000)
                    .unwrap()
                    .to_string();
                let row = json!({
                    "id": id, "body": body, "user": {"id": user, "login": login},
                    "created_at": at, "updated_at": at,
                    "html_url": format!("https://github.com/{name}/issues/{number}#issuecomment-{id}"),
                });
                let repo = self.repos.get_mut(name).unwrap();
                repo.comments.push((number, row.clone()));
                Answer::new(201, row)
            }
            ("GET", ["pulls", _, "files"]) => {
                let file = json!({"filename": "src/a.rs", "status": "modified", "additions": 3,
                    "deletions": 1, "patch": "@@ -1 +1 @@"});
                let binary = json!({"filename": "logo.png", "status": "added", "additions": 0,
                    "deletions": 0});
                self.page(call, vec![file, binary], None)
            }
            ("GET", ["pulls", _, "reviews"]) => {
                let row = json!({"id": 5, "user": {"id": 2, "login": "theo"}, "body": "Good",
                    "state": "APPROVED", "submitted_at": "2027-01-10T09:00:00Z",
                    "html_url": format!("https://github.com/{name}/pull/1#pullrequestreview-5")});
                self.page(call, vec![row], None)
            }
            ("GET", ["pulls", _, "comments"]) => {
                let row = json!({"id": 6, "user": null, "body": "Why?", "path": "src/a.rs",
                    "line": null, "diff_hunk": "@@ -1 +1 @@",
                    "created_at": "2027-01-10T09:00:00Z",
                    "html_url": format!("https://github.com/{name}/pull/1#discussion_r6")});
                self.page(call, vec![row], None)
            }
            _ => problem(404, "Not Found"),
        }
    }

    fn search(&self, user: u64, call: &Call) -> Answer {
        let words: Vec<&str> = call.query["q"].split(' ').collect();
        let pulls = words.contains(&"is:pr");
        if pulls == words.contains(&"is:issue") {
            return problem(422, "Query must include 'is:issue' or 'is:pull-request'");
        }
        let has = |list: &Value| {
            let mut list = list.as_array().into_iter().flatten();
            list.any(|person| person["id"] == user)
        };
        let mut rows = Vec::new();
        for (name, repo) in &self.repos {
            if !self.visible(name, user) {
                continue;
            }
            for item in repo.items.values() {
                let fits = words.iter().all(|word| match *word {
                    "is:pr" => item["test_pull"] == true,
                    "is:issue" => item["test_pull"] == false,
                    "is:open" => item["state"] == "open",
                    "archived:false" => true,
                    "review-requested:@me" => has(&item["requested_reviewers"]),
                    "assignee:@me" => has(&item["assignees"]),
                    "author:@me" => item["user"]["id"] == user,
                    "review:changes_requested" => item["test_changes"] == true,
                    other => panic!("an unknown search word {other}"),
                });
                if fits {
                    let mut row = shown(item, true);
                    row["repository_url"] = format!("https://api.github.com/repos/{name}").into();
                    rows.push(row);
                }
            }
        }
        self.page(call, rows, Some("items"))
    }
}

fn describe(name: &str, repo: &Repo) -> Value {
    json!({"full_name": name, "private": repo.private, "archived": false, "description": null})
}

/// Seen as an issue, a pull request has a `pull_request` with its merge time.
fn shown(item: &Value, as_issue: bool) -> Value {
    let mut item = item.clone();
    let pull = item["test_pull"] == true;
    if as_issue && pull {
        item["pull_request"] = json!({"merged_at": item["merged_at"]});
    }
    let fields = item.as_object_mut().unwrap();
    fields.retain(|name, _| !name.starts_with("test_"));
    if as_issue {
        for name in ["merged_at", "base", "head", "requested_reviewers"] {
            fields.remove(name);
        }
    }
    item
}
