//! Reads from GitHub with someone's own token, and what is made of the answers.
//!
//! GitHub is asked every time. A stored answer is shown only after GitHub said,
//! to the same person, that it is still the right one. That costs nothing of
//! the hourly limit, and it notices at once when someone loses access.
use super::{
    links::{self, address},
    mark,
};
use crate::{
    Caller, Error, Request, Result, State,
    connections::{Access, GITHUB_API, Trouble, Whose, call, configured, open, seal, still},
    http::Body,
    limit, stored_id,
};
use aulora_api::{
    Id,
    connections::Service,
    github::{
        Comment, Comments, Detail, Fetch, File, Files, Filter, GetItem, Installation,
        InstallationPage, Installations, Item, ItemState, Items, Kind, Page, Pull, Repositories,
        Repository, Review, ReviewComment, ReviewComments, Reviews,
    },
};
use axum::{Json, extract::State as Shared, http::HeaderMap};
use serde_json::Value;
use std::time::Duration;

/// The version that 1.x used too.
const VERSION: &str = "2026-03-10";
pub(super) const CACHE: &str = "github.cache";
/// Larger answers aren't kept.
const MAX_KEPT: usize = 256 * 1024;
/// Answers to keep for one person.
const KEEP: i64 = 200;
const PER_PAGE: u32 = 50;
/// GitHub answers a renamed repository with a redirect to its number.
const HOPS: usize = 3;

pub(super) fn request(mut request: Request) -> Request {
    request.timeout = Duration::from_secs(15);
    request.max_reply = 8 * 1024 * 1024;
    request
        .header("accept", "application/vnd.github+json")
        .header("x-github-api-version", VERSION)
}

pub(super) struct Got {
    pub value: Value,
    pub more: bool,
    pub connection: Id,
    /// GitHub's ID of the person.
    pub account: String,
}

struct Kept {
    connection: Id,
    etag: String,
    more: bool,
    body: String,
}

async fn kept(state: &State, whose: Whose<'_>, key: &str) -> Result<Option<Kept>> {
    let (connection, user) = match whose {
        Whose::Connection(id) => (Some(id.as_str()), None),
        Whose::Person(user, _) => (None, Some(user.as_str())),
    };
    let row = sqlx::query_as::<_, (String, String, bool, String)>(
        "SELECT k.connection_id, k.etag, k.more, k.body FROM github_cache k
         JOIN connections c ON c.id = k.connection_id
         WHERE (c.id = $1 OR (c.user_id = $2 AND c.service = 'github')) AND k.key = $3",
    )
    .bind(connection)
    .bind(user)
    .bind(key)
    .fetch_optional(state.pool())
    .await?;
    row.map(|(connection, etag, more, body)| {
        Ok(Kept {
            connection: stored_id(connection)?,
            etag,
            more,
            body,
        })
    })
    .transpose()
}

async fn keep(state: &State, key: &str, etag: &str, got: &Got, size: usize) -> Result<()> {
    if size > MAX_KEPT {
        return Ok(());
    }
    let connection = got.connection.as_str();
    let now = state.now();
    let mut tx = state.pool().begin().await?;
    // Nothing is kept for a connection that has ended meanwhile.
    let there =
        sqlx::query("SELECT 1 FROM connections WHERE id = $1 AND tokens IS NOT NULL FOR KEY SHARE")
            .bind(connection)
            .fetch_optional(&mut *tx)
            .await?;
    if there.is_none() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO github_cache (connection_id, key, etag, more, body, used_at)
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (connection_id, key) DO UPDATE SET
            etag = $3, more = $4, body = $5, used_at = $6",
    )
    .bind(connection)
    .bind(key)
    .bind(etag)
    .bind(got.more)
    .bind(seal(state, CACHE, connection, &got.value)?)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM github_cache WHERE connection_id = $1 AND key IN (
            SELECT key FROM github_cache WHERE connection_id = $1
            ORDER BY used_at DESC, key OFFSET $2)",
    )
    .bind(connection)
    .bind(KEEP)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

fn has_next(headers: &HeaderMap) -> bool {
    headers
        .get_all("link")
        .iter()
        .filter_map(|link| link.to_str().ok())
        .any(|link| link.contains("rel=\"next\""))
}

/// Gets a path of the API. The host never comes from anyone's input.
pub(super) async fn get(state: &State, whose: Whose<'_>, path: &str) -> Result<Got, Trouble> {
    // With the reader in it, so that equal keys don't tell who reads the same.
    let reader = match whose {
        Whose::Person(id, _) | Whose::Connection(id) => id,
    };
    let key = mark(state, "github.cache", &format!("{reader}:{path}"))?;
    let mut url = format!("{GITHUB_API}{path}");
    let mut known = kept(state, whose, &key).await?;
    for _ in 0..=HOPS {
        let etag = known.as_ref().map(|kept| kept.etag.clone());
        let asked = call(state, whose, Access::Read, || {
            let request = request(Request::get(&url));
            match &etag {
                Some(etag) => request.header("if-none-match", etag),
                None => request,
            }
        });
        let answer = match asked.await {
            Err(Trouble::Moved(to)) if to.starts_with(&format!("{GITHUB_API}/")) => {
                url = to;
                known = None;
                continue;
            }
            other => other?,
        };
        if answer.reply.status == 304 {
            // Only for the same connection. Otherwise ask without the ETag.
            if let Some(kept) = known.take()
                && kept.connection == answer.connection
            {
                let connection = answer.connection.as_str();
                sqlx::query(
                    "UPDATE github_cache SET used_at = $3 WHERE connection_id = $1 AND key = $2",
                )
                .bind(connection)
                .bind(&key)
                .bind(state.now())
                .execute(state.pool())
                .await?;
                return Ok(Got {
                    value: open(state, CACHE, connection, &kept.body)?,
                    more: kept.more,
                    connection: answer.connection,
                    account: answer.account,
                });
            }
            continue;
        }
        let etag = answer
            .headers
            .get("etag")
            .and_then(|etag| etag.to_str().ok());
        let got = Got {
            value: answer.json()?,
            more: has_next(&answer.headers),
            connection: answer.connection,
            account: answer.account,
        };
        if let Some(etag) = etag {
            keep(state, &key, etag, &got, answer.reply.body.len()).await?;
        }
        return Ok(got);
    }
    Err(Trouble::Refused(404))
}

/// Someone who reads for themselves.
pub(super) struct Reader {
    pub state: State,
    pub user: Id,
}

impl Reader {
    /// Whoever lost the connection or left the workspace during the request
    /// doesn't get its answer.
    pub async fn get(&self, path: &str) -> Result<Got, Trouble> {
        let whose = Whose::Person(&self.user, Service::Github);
        let got = get(&self.state, whose, path).await?;
        still(&self.state, &self.user, &got.connection).await?;
        Ok(got)
    }

    async fn page<T>(
        &self,
        path: &str,
        page: u32,
        read: impl Fn(&Value) -> Option<T>,
    ) -> Result<Page<T>, Trouble> {
        let got = self.get(&paged(path, page)?).await?;
        let rows = got.value.as_array().ok_or(Trouble::Unanswered)?;
        Ok(Page {
            items: rows.iter().filter_map(read).collect(),
            more: got.more,
        })
    }
}

fn paged(path: &str, page: u32) -> Result<String> {
    if !(1..=1000).contains(&page) {
        return Err(Error::invalid("That page doesn't exist."));
    }
    let mark = if path.contains('?') { '&' } else { '?' };
    Ok(format!("{path}{mark}per_page={PER_PAGE}&page={page}"))
}

/// A read that goes to GitHub while the person waits.
pub(super) trait Live: Fetch {
    fn run(
        self,
        reader: &Reader,
    ) -> impl Future<Output = std::result::Result<Self::Output, Trouble>> + Send;
}

pub(super) async fn fetch<F: Live>(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<F>,
) -> Result<Json<F::Output>> {
    {
        let mut db = state.pool().acquire().await?;
        let key = format!("github:{}", caller.user);
        limit::take(&mut db, state.now(), &key, 120, 120).await?;
    }
    let reader = Reader {
        state: state.clone(),
        user: caller.user.clone(),
    };
    let output = wire.run(&reader).await?;
    // The request took a while. The session may be over.
    let mut db = state.pool().acquire().await?;
    caller.again(&mut db, state.now(), false).await?;
    Ok(Json(output))
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}
fn some(value: &Value, name: &str) -> Option<String> {
    value[name].as_str().map(str::to_owned)
}
fn count(value: &Value, name: &str) -> u64 {
    value[name].as_u64().unwrap_or(0)
}
fn login(value: &Value) -> Option<String> {
    value["login"].as_str().map(str::to_owned)
}
fn logins(value: &Value) -> Vec<String> {
    let people = value.as_array().into_iter().flatten();
    people.filter_map(login).collect()
}

/// An issue or pull request, from a list, a search or its own address.
pub(super) fn item(repository: &str, kind: Kind, value: &Value) -> Option<Item> {
    let number = value["number"].as_u64()?;
    let merged = value["merged_at"].is_string() || value["pull_request"]["merged_at"].is_string();
    let labels = value["labels"].as_array().into_iter().flatten();
    Some(Item {
        repository: repository.to_owned(),
        number,
        kind,
        title: some(value, "title")?,
        state: match value["state"].as_str()? {
            "open" => ItemState::Open,
            _ if merged => ItemState::Merged,
            _ => ItemState::Closed,
        },
        draft: value["draft"] == true,
        // Never an address from the answer.
        url: address(repository, Some((kind, number))),
        author: login(&value["user"]),
        labels: labels
            .filter_map(|label| label["name"].as_str().or(label.as_str()))
            .map(str::to_owned)
            .collect(),
        updated_at: text(value, "updated_at"),
    })
}

impl Live for Installations {
    async fn run(self, reader: &Reader) -> Result<InstallationPage, Trouble> {
        let got = reader
            .get(&paged("/user/installations", self.page)?)
            .await?;
        let rows = got.value["installations"]
            .as_array()
            .ok_or(Trouble::Unanswered)?;
        let app = configured(&reader.state, Service::Github).await?;
        let slug = app
            .and_then(|app| app.slug)
            .filter(|slug| slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        Ok(InstallationPage {
            items: rows
                .iter()
                .filter_map(|row| {
                    Some(Installation {
                        id: row["id"].as_u64()?,
                        // An enterprise has a slug instead of a login.
                        account: login(&row["account"]).or(some(&row["account"], "slug"))?,
                        selected: row["repository_selection"] == "selected",
                        suspended: row["suspended_at"].is_string(),
                    })
                })
                .collect(),
            more: got.more,
            install_url: slug
                .map(|slug| format!("https://github.com/apps/{slug}/installations/new")),
        })
    }
}

impl Live for Repositories {
    async fn run(self, reader: &Reader) -> Result<Page<Repository>, Trouble> {
        let path = format!("/user/installations/{}/repositories", self.installation);
        let got = reader.get(&paged(&path, self.page)?).await?;
        let rows = got.value["repositories"]
            .as_array()
            .ok_or(Trouble::Unanswered)?;
        let repository = |row: &Value| {
            let name = some(row, "full_name").filter(|name| links::is_repository(name))?;
            Some(Repository {
                url: address(&name, None),
                name,
                // Unknown counts as private, because people decide by it.
                private: row["private"] != false,
                archived: row["archived"] == true,
                description: some(row, "description"),
            })
        };
        Ok(Page {
            items: rows.iter().filter_map(repository).collect(),
            more: got.more,
        })
    }
}

fn filter_name(filter: Filter) -> &'static str {
    match filter {
        Filter::Open => "open",
        Filter::Closed => "closed",
        Filter::All => "all",
    }
}

impl Live for Items {
    async fn run(self, reader: &Reader) -> Result<Page<Item>, Trouble> {
        let repository = links::repository(&self.repository)?;
        let list = match self.kind {
            Kind::Issue => "issues",
            Kind::Pull => "pulls",
        };
        let path = format!(
            "/repos/{repository}/{list}?state={}&sort=updated&direction=desc",
            filter_name(self.filter)
        );
        let read = |row: &Value| {
            // GitHub's list of issues has the pull requests too.
            if self.kind == Kind::Issue && row["pull_request"].is_object() {
                return None;
            }
            item(repository, self.kind, row)
        };
        reader.page(&path, self.page, read).await
    }
}

impl Live for GetItem {
    async fn run(self, reader: &Reader) -> Result<Detail, Trouble> {
        let repository = links::repository(&self.repository)?;
        let value = one(reader, repository, self.kind, self.number).await?;
        let found = item(repository, self.kind, &value).ok_or(Trouble::Unanswered)?;
        let pull = (self.kind == Kind::Pull).then(|| Pull {
            base: text(&value["base"], "label"),
            head: text(&value["head"], "label"),
            additions: count(&value, "additions"),
            deletions: count(&value, "deletions"),
            changed_files: count(&value, "changed_files"),
            mergeable: value["mergeable"].as_bool(),
            reviewers: logins(&value["requested_reviewers"]),
        });
        Ok(Detail {
            item: found,
            body: text(&value, "body"),
            created_at: text(&value, "created_at"),
            assignees: logins(&value["assignees"]),
            comments: count(&value, "comments"),
            pull,
        })
    }
}

/// One issue or pull request as GitHub describes it.
pub(super) async fn one(
    reader: &Reader,
    repository: &str,
    kind: Kind,
    number: u64,
) -> Result<Value, Trouble> {
    let list = match kind {
        Kind::Issue => "issues",
        Kind::Pull => "pulls",
    };
    let got = reader
        .get(&format!("/repos/{repository}/{list}/{number}"))
        .await?;
    // A pull request answers as an issue, too.
    if kind == Kind::Issue && got.value["pull_request"].is_object() {
        return Err(Trouble::Refused(404));
    }
    Ok(got.value)
}

pub(super) fn comment(value: &Value) -> Option<Comment> {
    Some(Comment {
        id: value["id"].as_u64()?,
        author: login(&value["user"]),
        body: text(value, "body"),
        created_at: text(value, "created_at"),
        updated_at: text(value, "updated_at"),
        url: some(value, "html_url").filter(|url| on_github(url))?,
    })
}

/// An address from an answer is passed on only if it leads to GitHub.
fn on_github(url: &str) -> bool {
    url.starts_with("https://github.com/")
}

impl Live for Comments {
    async fn run(self, reader: &Reader) -> Result<Page<Comment>, Trouble> {
        let repository = links::repository(&self.repository)?;
        let path = format!("/repos/{repository}/issues/{}/comments", self.number);
        reader.page(&path, self.page, comment).await
    }
}

impl Live for Files {
    async fn run(self, reader: &Reader) -> Result<Page<File>, Trouble> {
        let repository = links::repository(&self.repository)?;
        let path = format!("/repos/{repository}/pulls/{}/files", self.number);
        let read = |row: &Value| {
            Some(File {
                path: some(row, "filename")?,
                previous_path: some(row, "previous_filename"),
                status: text(row, "status"),
                additions: count(row, "additions"),
                deletions: count(row, "deletions"),
                patch: some(row, "patch"),
            })
        };
        reader.page(&path, self.page, read).await
    }
}

impl Live for Reviews {
    async fn run(self, reader: &Reader) -> Result<Page<Review>, Trouble> {
        let repository = links::repository(&self.repository)?;
        let path = format!("/repos/{repository}/pulls/{}/reviews", self.number);
        let read = |row: &Value| {
            Some(Review {
                id: row["id"].as_u64()?,
                author: login(&row["user"]),
                state: text(row, "state"),
                body: text(row, "body"),
                submitted_at: some(row, "submitted_at"),
                url: some(row, "html_url").filter(|url| on_github(url))?,
            })
        };
        reader.page(&path, self.page, read).await
    }
}

impl Live for ReviewComments {
    async fn run(self, reader: &Reader) -> Result<Page<ReviewComment>, Trouble> {
        let repository = links::repository(&self.repository)?;
        let path = format!("/repos/{repository}/pulls/{}/comments", self.number);
        let read = |row: &Value| {
            Some(ReviewComment {
                id: row["id"].as_u64()?,
                reply_to: row["in_reply_to_id"].as_u64(),
                author: login(&row["user"]),
                path: text(row, "path"),
                line: row["line"].as_u64(),
                hunk: text(row, "diff_hunk"),
                body: text(row, "body"),
                created_at: text(row, "created_at"),
                url: some(row, "html_url").filter(|url| on_github(url))?,
            })
        };
        reader.page(&path, self.page, read).await
    }
}
