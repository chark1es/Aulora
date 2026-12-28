//! Where a capture hangs: off which push's P, after which other capture, and what
//! about that is not proven (R14, R15). Read from the ledger under the link's
//! lock, in the transaction that commits what it says.

use crate::{
    Error,
    rules::place::{self, Place, Span},
    store::{self, Wanted},
};
use serde_json::{Value, json};
use sqlx::PgConnection;

#[derive(Clone, Debug)]
pub(crate) struct Placement {
    /// The branch in the log: the push's operation, or the link's own name when
    /// Aulora has not written to the file.
    pub branch: String,
    pub operation: Option<String>,
    pub base: i64,
    /// The capture it is proven to follow.
    pub after: Option<i64>,
    /// Each G7 that goes with it.
    pub gaps: Vec<&'static str>,
    pub facts: Value,
}

impl Placement {
    /// Whether both say to hang it in the same place.
    pub fn same_place(&self, other: &Self) -> bool {
        (&self.branch, self.base, self.after) == (&other.branch, other.base, other.after)
    }
}

struct Push {
    operation: String,
    base: i64,
    base_version: i64,
    span: Span,
    sent_seq: Option<i64>,
}

type PushRow = (String, i64, i64, Option<i64>, Option<i64>, Option<i64>);

async fn pushes(db: &mut PgConnection, link: &str) -> Result<Vec<Push>, Error> {
    let rows = sqlx::query_as::<_, PushRow>(
        "SELECT p.operation, p.base_revision, p.base_version, p.completed_version, p.first_sent_seq,
           (SELECT o.version FROM drive_windows w JOIN drive_observations o ON o.seq=w.precheck_seq
            WHERE w.operation=p.operation AND w.sent_at IS NOT NULL
            ORDER BY w.precheck_seq DESC LIMIT 1)
         FROM drive_pushes p WHERE p.link_id=$1 AND p.may_have_written
         ORDER BY p.first_sent_seq NULLS FIRST",
    )
    .bind(link)
    .fetch_all(db)
    .await?;
    let push = |(operation, base, base_version, completed, sent_seq, checked)| Push {
        operation,
        base,
        base_version,
        span: Span { checked, completed },
        sent_seq,
    };
    Ok(rows.into_iter().map(push).collect())
}

/// Whether a traversal of this push listed the revision, and the head read that
/// closed its bracket then named the push's own U.
async fn listed_under(
    db: &mut PgConnection,
    operation: &str,
    revision: &str,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_traversals t JOIN drive_revisions u
           ON u.revision_id=t.head AND u.attributed_to=$1
         WHERE t.operation=$1 AND t.stable AND t.listing::jsonb @> $2::jsonb)",
    )
    .bind(operation)
    .bind(json!([{ "id": revision }]).to_string())
    .fetch_one(db)
    .await?)
}

/// The boundary of the latest late completion still being inspected that the
/// revision is not proven to come after (R7). Two sessions may have carried the
/// same bytes: one whose own U is known is the less likely to have made another.
async fn boundary(
    db: &mut PgConnection,
    link: &str,
    versions: &[i64],
) -> Result<Option<(String, i64)>, Error> {
    let open = sqlx::query_as::<_, (String, i64, Vec<i64>)>(
        "SELECT s.operation, s.boundary_revision, ARRAY(SELECT v.version FROM drive_observations v
           WHERE v.link_id=$1 AND v.revision_id=o.detail::json->>'to' AND v.version IS NOT NULL)
         FROM drive_owed o JOIN drive_sessions s ON s.id=split_part(o.subject,' ',1)
         WHERE o.link_id=$1 AND o.kind IN ('inspection','retired_inspection')
         AND o.closed_at IS NULL AND s.boundary_revision IS NOT NULL
         ORDER BY EXISTS (SELECT FROM drive_revisions u WHERE u.link_id=$1
           AND u.attributed_to=s.operation), o.id DESC",
    )
    .bind(link)
    .fetch_all(db)
    .await?;
    let found = open
        .into_iter()
        .find(|(_, _, to)| !place::precedes(to, versions));
    Ok(found.map(|(operation, base, _)| (operation, base)))
}

/// Which push's interval a revision belongs to, and its place in it. The last
/// resort is the latest push that was sent before the revision was first seen, or
/// the pair of that time if there was none: nothing proves more, and the G7 says
/// so.
async fn chosen(
    db: &mut PgConnection,
    link: &str,
    wanted: &Wanted,
) -> Result<Option<(Option<String>, i64, Place, Value)>, Error> {
    let versions = &wanted.about.versions;
    let pushes = pushes(db, link).await?;
    let of = |p: &Push, place, under| {
        let facts = json!({ "checked": p.span.checked, "completed": p.span.completed,
            "listed_under_u": under });
        Some((Some(p.operation.clone()), p.base, place, facts))
    };
    let candidate = pushes
        .iter()
        .find(|p| Some(&p.operation) == wanted.about.candidate_of.as_ref());
    if let Some(push) = candidate {
        let under = listed_under(db, &push.operation, wanted.id()).await?;
        let place = place::place(versions, push.span, under);
        return Ok(of(push, place, under).filter(|_| place != Place::Later));
    }
    let member = |p: &&Push| place::place(versions, p.span, false) == Place::Member;
    if let Some(push) = pushes.iter().find(member) {
        return Ok(of(push, Place::Member, false));
    }
    if let Some((operation, base)) = boundary(db, link, versions).await? {
        let facts = json!({ "boundary": base });
        return Ok(Some((Some(operation), base, Place::Ambiguous, facts)));
    }
    let (pair, confirmed): (i64, i64) =
        sqlx::query_as("SELECT pair_revision,pair_version FROM drive_links WHERE id=$1")
            .bind(link)
            .fetch_one(&mut *db)
            .await?;
    // Head only below the pair, so nothing but a write of ours that landed at no
    // proven version can have displaced it. It is owed for that push's sake (R12).
    let open = |p: &&Push| {
        p.span.completed.is_none()
            && versions
                .iter()
                .all(|v| *v > p.base_version && *v < confirmed)
    };
    if let Some(push) = pushes.iter().filter(open).max_by_key(|p| p.base_version)
        && !versions.is_empty()
    {
        return Ok(of(push, Place::Ambiguous, false));
    }
    let before = |p: &&Push| p.sent_seq.is_some_and(|seq| seq < wanted.first_seq);
    let last = pushes.iter().rev().find(before);
    if let Some(push) = last.filter(|p| {
        // Head after that push completed, it was made over the push's own U.
        place::place(versions, p.span, false) != Place::Later
    }) {
        return Ok(of(push, Place::Ambiguous, false));
    }
    let base = wanted.seen_over.unwrap_or(pair);
    let facts = json!({ "seen_over": base });
    Ok(Some((None, base, Place::Ambiguous, facts)))
}

/// Another revision of the same push: its ID, versions, and the capture it became.
type Other = (String, Vec<i64>, Option<i64>);

async fn others(
    db: &mut PgConnection,
    link: &str,
    branch: &str,
    base: i64,
    revision: &str,
) -> Result<Vec<Other>, Error> {
    Ok(sqlx::query_as(
        "SELECT r.revision_id, ARRAY(SELECT DISTINCT o.version FROM drive_observations o
            WHERE o.link_id=$1 AND o.revision_id=r.revision_id AND o.version IS NOT NULL),
           CASE WHEN c.base_revision=$3 THEN c.captured END
         FROM drive_revisions r LEFT JOIN drive_captures c
           ON c.link_id=$1 AND c.revision_id=r.revision_id AND c.branch=$2
         WHERE r.link_id=$1 AND r.revision_id<>$4
         AND (r.candidate_of=$2 OR c.captured IS NOT NULL) ORDER BY r.first_seq",
    )
    .bind(link)
    .bind(branch)
    .bind(base)
    .bind(revision)
    .fetch_all(db)
    .await?)
}

/// Where the revision hangs by the evidence there is now, or nothing if step 4
/// no longer wants it.
pub(crate) async fn placement(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
) -> Result<Option<Placement>, Error> {
    let Some(wanted) = store::wanted(db, link, revision).await? else {
        return Ok(None);
    };
    let Some((operation, base, place, proof)) = chosen(db, link, &wanted).await? else {
        return Ok(None);
    };
    let branch = operation.clone().unwrap_or_else(|| format!("link:{link}"));
    let others = others(db, link, &branch, base, revision).await?;
    let versions = &wanted.about.versions;
    // The nearest captured one that E2 puts before it.
    let after = others
        .iter()
        .filter(|(_, seen, captured)| captured.is_some() && place::precedes(seen, versions))
        .max_by_key(|(_, seen, _)| seen.iter().max().copied())
        .and_then(|(_, _, captured)| *captured);
    let unordered: Vec<&String> = others
        .iter()
        .filter(|(_, seen, _)| !place::precedes(seen, versions) && !place::precedes(versions, seen))
        .map(|(id, ..)| id)
        .collect();
    let mut gaps: Vec<&'static str> = place.gap().into_iter().collect();
    if !unordered.is_empty() {
        gaps.push("order unproven");
    }
    let facts = json!({
        "place": place, "versions": versions, "modified": wanted.about.modified,
        "by": proof, "unordered_with": unordered,
    });
    Ok(Some(Placement {
        branch,
        operation,
        base,
        after,
        gaps,
        facts,
    }))
}
