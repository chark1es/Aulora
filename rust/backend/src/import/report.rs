//! What an operator reads after an import or a verification.
use super::{
    Progress, progress,
    source::Manifest,
    tables::{Fate, Plan, TABLES, known},
};
use anyhow::bail;
use serde::Serialize;
use sqlx::PgPool;
use std::{collections::BTreeMap, fmt};

/// How many IDs the text names for one reason.
const EXAMPLES: usize = 5;
/// How many notes with one reason, and how many of one kind, are read from the database at
/// most. A large workspace can have millions, such as messages with a quote that is gone.
/// The others are counted, and all of them are in the table `import_notes`.
const SAME: i64 = 1_000;
const OF_A_KIND: i64 = 20_000;

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub version: String,
    pub revision: Option<String>,
    pub rehearsal: bool,
    pub finished: bool,
    pub verified: bool,
    pub tables: Vec<Table>,
    /// Tables that stay behind, with the reason.
    pub behind: Vec<Behind>,
    /// Tables that this version doesn't know. Each was empty.
    pub unknown: Vec<String>,
    /// Parts that no feature can import yet.
    pub missing: Vec<Missing>,
    /// Not all of them if there are very many. See `counts`.
    pub notes: Vec<Entry>,
    /// How many notes of each kind there are.
    pub counts: BTreeMap<String, u64>,
    /// What a verification compared as a whole, one sentence each.
    pub compared: Vec<String>,
    /// How many rejected rows the operator accepts.
    pub accepted: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Table {
    pub feature: String,
    pub table: String,
    /// In the export.
    pub rows: u64,
    pub stored: u64,
    /// This feature has nothing to do for them. Most are another feature's to store.
    pub passed: u64,
    pub left: u64,
    pub rejected: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Behind {
    pub table: String,
    pub rows: u64,
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Missing {
    pub feature: String,
    pub table: String,
    pub rows: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub feature: String,
    pub table: String,
    /// A row, or a person for `changed` and `expected`.
    pub id: String,
    pub kind: String,
    pub message: String,
    /// How many have the same reason, with this one.
    pub same: u64,
}

type Counts = (String, String, i64, i64, i64, i64);

impl Report {
    pub(super) async fn load(
        pool: &PgPool,
        manifest: &Manifest,
        plan: &Plan,
    ) -> anyhow::Result<Self> {
        let Some(Progress {
            rehearsal,
            finished,
            verified,
            ..
        }) = progress(pool).await?
        else {
            bail!("nothing has been imported into this database");
        };
        let counts: Vec<Counts> = sqlx::query_as(
            "SELECT feature, source, count(*) FILTER (WHERE outcome = 'stored'),
                count(*) FILTER (WHERE outcome = 'passed'),
                count(*) FILTER (WHERE outcome = 'left'),
                count(*) FILTER (WHERE outcome = 'rejected')
             FROM import_rows GROUP BY feature, source",
        )
        .fetch_all(pool)
        .await?;
        let counts: BTreeMap<(String, String), [i64; 4]> = counts
            .into_iter()
            .map(|(feature, table, stored, passed, left, rejected)| {
                ((feature, table), [stored, passed, left, rejected])
            })
            .collect();
        let of_kinds: Vec<(String, i64)> =
            sqlx::query_as("SELECT kind, count(*) FROM import_notes GROUP BY kind")
                .fetch_all(pool)
                .await?;
        // The examples of each reason come first, and the most frequent reasons before others. So
        // thousands of rows with a reason of their own don't hide what is wrong with most.
        let notes = sqlx::query_as::<_, (String, String, String, String, String, i64)>(
            "SELECT feature, source, row_id, kind, message, same FROM (
                SELECT *, row_number() OVER (PARTITION BY kind
                    ORDER BY nth > $3, same DESC, feature, source, message, nth) AS place
                FROM (
                    SELECT *, row_number() OVER (reason ORDER BY row_id) AS nth,
                        count(*) OVER reason AS same
                    FROM import_notes
                    WINDOW reason AS (PARTITION BY kind, feature, source, message)
                ) numbered WHERE nth <= $1
             ) placed WHERE place <= $2 ORDER BY kind, feature, source, message, row_id",
        )
        .bind(SAME)
        .bind(OF_A_KIND)
        .bind(EXAMPLES as i64)
        .fetch_all(pool)
        .await?;
        let tables = plan.steps.iter().map(|entry| {
            let key = (entry.feature.to_owned(), entry.table.to_owned());
            let counted = counts.get(&key).copied().unwrap_or_default();
            let [stored, passed, left, rejected] = counted.map(i64::unsigned_abs);
            Table {
                feature: key.0,
                table: key.1,
                rows: manifest.rows(entry.table),
                stored,
                passed,
                left,
                rejected,
            }
        });
        let behind = TABLES.iter().filter_map(|(table, fate)| match fate {
            Fate::Behind(why) => Some(Behind {
                table: (*table).into(),
                rows: manifest.rows(table),
                why: (*why).into(),
            }),
            Fate::Parts(_) => None,
        });
        let missing = plan.missing.iter().map(|(feature, table)| Missing {
            feature: (*feature).into(),
            table: (*table).into(),
            rows: manifest.rows(table),
        });
        Ok(Self {
            version: manifest.source.version.clone(),
            revision: manifest.source.revision.clone(),
            rehearsal,
            finished,
            verified,
            tables: tables.collect(),
            behind: behind.collect(),
            unknown: manifest
                .tables
                .keys()
                .filter(|table| !known(table))
                .cloned()
                .collect(),
            missing: missing.collect(),
            notes: notes
                .into_iter()
                .map(|(feature, table, id, kind, message, same)| Entry {
                    feature,
                    table,
                    id,
                    kind,
                    message,
                    same: same.unsigned_abs(),
                })
                .collect(),
            counts: of_kinds
                .into_iter()
                .map(|(kind, count)| (kind, count.unsigned_abs()))
                .collect(),
            compared: Vec::new(),
            accepted: 0,
        })
    }

    pub fn of_kind(&self, kind: &str) -> impl Iterator<Item = &Entry> {
        self.notes.iter().filter(move |note| note.kind == kind)
    }

    /// How many there are, also of those that aren't in `notes`.
    pub fn count(&self, kind: &str) -> u64 {
        self.counts.get(kind).copied().unwrap_or(0)
    }

    /// Rows that should have been stored and weren't.
    pub fn rejected(&self) -> u64 {
        self.tables.iter().map(|table| table.rejected).sum()
    }

    /// Why the import can't be trusted yet. Empty if it can.
    pub fn blocking(&self) -> Vec<String> {
        let mut reasons = Vec::new();
        let differences = self.count("difference");
        if differences > 0 {
            reasons.push(format!(
                "{differences} times the database doesn't hold what the export says"
            ));
        }
        let changed = self.count("changed");
        if changed > 0 {
            reasons.push(format!(
                "{changed} times someone's access or sign-in isn't what it was"
            ));
        }
        let rejected = self.rejected();
        if rejected != self.accepted {
            reasons.push(if self.accepted == 0 {
                format!(
                    "{rejected} rows were rejected. If you can do without them, add \
                     --accept-rejected {rejected}"
                )
            } else {
                format!(
                    "{rejected} rows were rejected, and you accepted {}",
                    self.accepted
                )
            });
        }
        reasons
    }
}

/// Notes with the same reason in one line, with some of the IDs. `all` counts also those
/// that weren't read.
fn grouped(f: &mut fmt::Formatter<'_>, title: &str, notes: Vec<&Entry>, all: u64) -> fmt::Result {
    if notes.is_empty() {
        return Ok(());
    }
    writeln!(f, "\n{title}")?;
    // Two features can have the same to say about a table, and each counted its own.
    type Group<'a> = (Vec<&'a str>, BTreeMap<&'a str, u64>);
    let mut groups: BTreeMap<(&str, &str), Group<'_>> = BTreeMap::new();
    for note in notes {
        let reason = (note.table.as_str(), note.message.as_str());
        let (ids, counts) = groups.entry(reason).or_default();
        ids.push(&note.id);
        counts.insert(&note.feature, note.same);
    }
    let mut told = 0;
    for ((table, message), (ids, counts)) in groups {
        let count: u64 = counts.values().sum();
        told += count;
        let shown = &ids[..ids.len().min(EXAMPLES)];
        let more = match count.saturating_sub(shown.len() as u64) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        writeln!(f, "  {table}: {message}. {}{more}", shown.join(", "))?;
    }
    match all.saturating_sub(told) {
        0 => Ok(()),
        more => writeln!(f, "  and {more} more, for other reasons"),
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let revision = self.revision.as_deref().unwrap_or("unknown revision");
        writeln!(f, "Import from Aulora {} ({revision})", self.version)?;
        if self.rehearsal {
            writeln!(
                f,
                "A rehearsal. This database can't become the real server."
            )?;
        }
        writeln!(
            f,
            "\n{:<44} {:>9} {:>9} {:>13} {:>9} {:>9}",
            "Table", "in 1.x", "stored", "nothing to do", "left", "rejected"
        )?;
        for table in self.tables.iter().filter(|table| table.rows > 0) {
            let name = format!("{} ({})", table.table, table.feature);
            writeln!(
                f,
                "{name:<44} {:>9} {:>9} {:>13} {:>9} {:>9}",
                table.rows, table.stored, table.passed, table.left, table.rejected
            )?;
        }
        let behind: Vec<_> = self.behind.iter().filter(|table| table.rows > 0).collect();
        if !behind.is_empty() {
            writeln!(f, "\nLeft behind on purpose")?;
            for Behind { table, rows, why } in behind {
                writeln!(f, "  {table}: {rows} rows, {why}")?;
            }
        }
        if !self.unknown.is_empty() {
            writeln!(f, "\nEmpty tables that this version doesn't know")?;
            for table in &self.unknown {
                writeln!(f, "  {table}")?;
            }
        }
        if !self.missing.is_empty() {
            writeln!(f, "\nNot imported, because this version can't do it yet")?;
            for missing in &self.missing {
                let Missing {
                    feature,
                    table,
                    rows,
                } = missing;
                writeln!(f, "  {table}: {rows} rows ({feature})")?;
            }
        }
        for (kind, title) in [
            ("rejected", "Rejected rows"),
            ("left", "Leftovers that nobody misses"),
            ("unresolved", "References to something that is gone"),
            ("noted", "Good to know"),
            ("expected", "People for whom something changes as announced"),
            (
                "changed",
                "People for whom something changes, and shouldn't",
            ),
            (
                "difference",
                "Differences between the export and the database",
            ),
        ] {
            grouped(f, title, self.of_kind(kind).collect(), self.count(kind))?;
        }
        if !self.compared.is_empty() {
            writeln!(f, "\nCompared")?;
            for sentence in &self.compared {
                writeln!(f, "  {sentence}")?;
            }
        }
        let bots = self
            .of_kind("noted")
            .filter(|note| note.feature == "bots" && note.table == "bots");
        let still = bots.count();
        if still > 0 {
            writeln!(
                f,
                "\nBots that stand still after the move: {still}. The old server ran their programs, \
                 and 2.0 comes without anything that does. \"Good to know\" names them. Run them \
                 elsewhere, or tell people that they will be silent."
            )?;
        }
        if self.verified {
            return writeln!(
                f,
                "\nVerified. The old server stays the real one until this one is started and \
                 traffic goes to it."
            );
        }
        if self.compared.is_empty() {
            return writeln!(
                f,
                "\nImported, but not verified. Run \"aulora import --verify <directory>\" now."
            );
        }
        writeln!(f, "\nNot verified. The old server is still the real one.")?;
        for reason in self.blocking() {
            writeln!(f, "- {reason}")?;
        }
        Ok(())
    }
}
