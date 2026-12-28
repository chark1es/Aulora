//! Finding files by name. Names are sealed, so the server opens them one by one and
//! never keeps them open. One request looks at a limited number and says where to go on.
use super::{
    host::open_name,
    list::{Eyes, FILE, PAGE, cursor, reach},
};
use crate::{Answer, Error, Result, View};
use aulora_api::files::{Page, Search};
use sqlx::AssertSqlSafe;
use std::collections::HashMap;

/// How many names one request opens.
const LOOK: i64 = if cfg!(test) { 40 } else { 2000 };

/// The words of a search, which can stand anywhere in a name.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

impl Answer for Search {
    async fn run(self, view: &mut View) -> Result<Page> {
        let words = words(&self.text);
        if words.is_empty() || self.text.len() > 200 {
            return Err(Error::invalid("Search for one to 200 letters of a name."));
        }
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let mut eyes = Eyes::open(view.db(), &user, now).await?;
        let (at, id) = cursor(self.after.as_deref())?;
        let channels = reach(view.db(), &user, now).await?;
        let rows: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT f.id, f.name, v.created_at
             FROM files f JOIN file_details d ON d.file_id = f.id
             JOIN file_heads h ON h.file_id = f.id JOIN file_revisions v ON v.id = h.revision_id
             LEFT JOIN file_people p ON p.file_id = f.id AND p.user_id = $1
             WHERE d.deleted_at IS NULL
                AND (d.owner = $1 OR p.user_id IS NOT NULL OR d.channel_id = ANY($4))
                AND (v.created_at, f.id) < ($2, $3)
             ORDER BY v.created_at DESC, f.id DESC LIMIT $5",
        )
        .bind(user.as_str())
        .bind(at)
        .bind(id)
        .bind(&channels)
        .bind(LOOK)
        .fetch_all(view.db())
        .await?;
        let mut more = rows.len() as i64 == LOOK;
        let (mut found, mut last) = (Vec::new(), None);
        for (id, sealed, at) in rows {
            if found.len() as i64 == PAGE {
                // This one and the rest are for the next request.
                more = true;
                break;
            }
            let name = open_name(&state, &id, &sealed).unwrap_or_default();
            let name = name.to_lowercase();
            last = Some(format!("{at}.{id}"));
            if words.iter().all(|word| name.contains(word)) {
                found.push(id);
            }
        }
        page(&state, view, &mut eyes, found, last.filter(|_| more)).await
    }
}

/// These files as the reader sees them, in this order.
async fn page(
    state: &crate::State,
    view: &mut View,
    eyes: &mut Eyes,
    found: Vec<String>,
    next: Option<String>,
) -> Result<Page> {
    let user = view.caller.user.clone();
    let sql = format!("{FILE} AND d.deleted_at IS NULL AND f.id = ANY($2)");
    let rows = sqlx::query(AssertSqlSafe(sql))
        .bind(user.as_str())
        .bind(&found)
        .fetch_all(view.db())
        .await?;
    let mut seen = HashMap::new();
    for row in &rows {
        if let Some(file) = eyes.see(state, view.db(), row).await? {
            seen.insert(file.id.to_string(), file);
        }
    }
    let files = found.iter().filter_map(|id| seen.remove(id));
    Ok(Page {
        files: files.collect(),
        next,
    })
}
