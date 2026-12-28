//! Every table of 1.x, and who moves it. A table that isn't here stops the
//! import, and so does a part without an importer.
use super::target::{CheckEntry, Entry, USER};
use crate::Module;
use anyhow::{anyhow, bail};
use std::collections::BTreeMap;

pub(super) enum Fate {
    /// The features that each take their part.
    Parts(&'static [&'static str]),
    /// Nobody needs it in 2.0, and why.
    Behind(&'static str),
}
use Fate::{Behind, Parts};

/// If your feature takes a table over or splits one, change its line here.
pub(super) static TABLES: &[(&str, Fate)] = &[
    // Written by Convex itself.
    ("_tables", Behind("Convex's own list of tables")),
    // The sealed bytes. Read them with `Source::copy_object`.
    ("_storage", Parts(&["files"])),
    (
        "_components/betterAuth/_storage",
        Behind("Better Auth stored no files"),
    ),
    (
        "_components/betterAuth/_tables",
        Behind("Convex's own list of tables"),
    ),
    // Accounts.
    (USER, Parts(&["identity"])),
    ("_components/betterAuth/account", Parts(&["identity"])),
    ("_components/betterAuth/twoFactor", Parts(&["identity"])),
    (
        "_components/betterAuth/session",
        Behind("everyone signs in again"),
    ),
    (
        "_components/betterAuth/verification",
        Behind("codes that have expired"),
    ),
    (
        "_components/betterAuth/jwks",
        Behind("2.0 doesn't sign tokens"),
    ),
    ("_components/betterAuth/rateLimit", Behind("counters")),
    (
        "_components/betterAuth/oauthApplication",
        Behind("signing in to other apps, which Aulora never offered"),
    ),
    (
        "_components/betterAuth/oauthAccessToken",
        Behind("signing in to other apps, which Aulora never offered"),
    ),
    (
        "_components/betterAuth/oauthConsent",
        Behind("signing in to other apps, which Aulora never offered"),
    ),
    // The server and its settings.
    ("server", Parts(&["identity", "access", "files", "admin"])),
    ("instanceSettings", Parts(&["identity", "admin"])),
    ("envOverrides", Parts(&["identity", "admin"])),
    ("emailSettings", Parts(&["identity"])),
    ("encryptionKeys", Parts(&["import"])),
    (
        "backups",
        Behind("the list of the old stack's backups, which only the old stack can restore"),
    ),
    (
        "backupRunner",
        Behind("when the old stack's backup runner last checked in"),
    ),
    ("licenseReportKeys", Parts(&["admin"])),
    ("licenseActivity", Parts(&["admin"])),
    ("licenseUsageMonths", Parts(&["admin"])),
    ("workspaceUpdate", Behind("the updater of the old stack")),
    ("coolifyUpdate", Behind("the updater of the old stack")),
    ("migrationProgress", Behind("upgrades of the old stack")),
    ("bridgeFreeze", Behind("the freeze itself")),
    (
        "bridgeHeldJobs",
        Behind("each feature plans its work again from its own records"),
    ),
    ("setupClaims", Behind("the server has an owner")),
    ("nativeAuthHandoffs", Behind("sign-ins that have expired")),
    (
        "nativeAuthTransactions",
        Behind("sign-ins that have expired"),
    ),
    ("joinCodes", Behind("codes that have expired")),
    ("rateLimits", Behind("counters")),
    // Members, roles and channels.
    ("members", Parts(&["access", "people", "files"])),
    ("memberRoles", Behind("a copy of what members already say")),
    ("roles", Parts(&["access"])),
    ("categories", Parts(&["access"])),
    ("channels", Parts(&["access"])),
    ("channelMembers", Parts(&["access"])),
    ("bans", Parts(&["access"])),
    ("invites", Parts(&["access"])),
    ("inviteRedemptions", Parts(&["access"])),
    ("inviteAllowlist", Parts(&["access"])),
    ("auditLog", Parts(&["access"])),
    // Conversations.
    ("messages", Parts(&["chat", "files"])),
    ("threadParticipants", Parts(&["chat"])),
    ("reactions", Parts(&["chat"])),
    ("readStates", Parts(&["chat"])),
    (
        "broadcastMentionJobs",
        Behind("each message says by itself that it calls everyone"),
    ),
    // The board notes which files are its own.
    ("files", Parts(&["files", "board"])),
    ("typing", Behind("it lasts for seconds")),
    // People.
    ("userNotes", Parts(&["people"])),
    ("devices", Parts(&["people"])),
    ("notificationPrefs", Parts(&["access", "people"])),
    (
        "notificationDeliveryClaims",
        Behind("nobody is notified twice"),
    ),
    // Only what people chose. The rest starts again when they connect.
    ("presence", Parts(&["people"])),
    // Calls and meetings.
    ("calls", Behind("every call has ended")),
    ("callParticipants", Behind("every call has ended")),
    ("callSignals", Behind("every call has ended")),
    ("scheduledCalls", Parts(&["meetings"])),
    ("scheduledCallWaiting", Behind("every call has ended")),
    ("callGuestLinks", Parts(&["meetings"])),
    (
        "callGuestSessions",
        Behind("every call has ended, and 1.x forgets a visit after an hour"),
    ),
    ("transcriptionSessions", Parts(&["meetings"])),
    ("transcriptSegments", Parts(&["meetings"])),
    ("transcriptSpeakerState", Behind("every call has ended")),
    ("transcriptionConfig", Parts(&["meetings"])),
    ("transcriberStatus", Behind("the old stack's transcriber")),
    // The board and notes.
    ("kanbanBoards", Parts(&["board"])),
    ("kanbanCards", Parts(&["board"])),
    ("kanbanComments", Parts(&["board"])),
    ("kanbanActivity", Parts(&["board"])),
    ("kanbanGithub", Parts(&["github"])),
    ("noteFolders", Parts(&["notes"])),
    ("notePages", Parts(&["notes"])),
    ("noteRevisions", Parts(&["notes"])),
    ("noteTags", Parts(&["notes"])),
    // Bots and webhooks.
    ("bots", Parts(&["identity", "access", "bots"])),
    ("botFiles", Parts(&["bots"])),
    ("botLogs", Parts(&["bots"])),
    ("botMcpTokens", Parts(&["bots"])),
    ("botEvents", Behind("bots read them within an hour")),
    ("botRunner", Behind("the old stack's bot runner")),
    ("webhooks", Parts(&["bots"])),
];

/// What a reference to a person waits for.
const PEOPLE: [(&str, &str); 2] = [("identity", USER), ("identity", "bots")];

/// Whether [`TABLES`] says what becomes of it.
pub(super) fn known(table: &str) -> bool {
    TABLES.iter().any(|(known, _)| *known == table)
}

type Part = (&'static str, &'static str);

/// The importers of every feature, in the order in which they run.
pub(super) struct Plan {
    pub steps: Vec<Entry>,
    pub checks: Vec<CheckEntry>,
    /// Parts without an importer, as feature and table.
    pub missing: Vec<Part>,
}

impl Plan {
    pub fn new(modules: &[Module]) -> anyhow::Result<Self> {
        let mut claimed: BTreeMap<Part, Entry> = BTreeMap::new();
        for entry in modules.iter().flat_map(|module| &module.imports) {
            let part = (entry.feature, entry.table);
            if !planned().any(|known| known == part) {
                bail!("tables.rs doesn't give {} a part of {}", part.0, part.1);
            }
            if claimed.insert(part, *entry).is_some() {
                bail!("{} imports {} twice", part.0, part.1);
            }
        }
        let missing = planned().filter(|p| !claimed.contains_key(p)).collect();
        Ok(Self {
            steps: ordered(claimed)?,
            checks: modules
                .iter()
                .flat_map(|module| &module.import_checks)
                .copied()
                .collect(),
            missing,
        })
    }
}

/// Every part of every table, in the order of [`TABLES`].
pub(super) fn planned() -> impl Iterator<Item = Part> {
    TABLES.iter().flat_map(|(table, fate)| {
        let features = match fate {
            Parts(features) => *features,
            Behind(_) => &[],
        };
        features.iter().map(move |feature| (*feature, *table))
    })
}

fn needs(entry: &Entry) -> Vec<Part> {
    let mut needs = entry.after.to_vec();
    for reference in entry.references {
        match reference.to {
            Some(part) => needs.push(part),
            None => needs.extend(PEOPLE),
        }
    }
    needs
}

/// Sorts the parts so that each comes after what it needs, and otherwise in the
/// order of [`TABLES`], so that every run has the same order.
fn ordered(mut waiting: BTreeMap<Part, Entry>) -> anyhow::Result<Vec<Entry>> {
    for entry in waiting.values() {
        for part in needs(entry) {
            if !planned().any(|known| known == part) {
                return Err(anyhow!(
                    "{} imports {} after {}'s part of {}, which doesn't exist",
                    entry.feature,
                    entry.table,
                    part.0,
                    part.1
                ));
            }
        }
    }
    let mut steps = Vec::with_capacity(waiting.len());
    while !waiting.is_empty() {
        let next = planned().find(|part| {
            waiting
                .get(part)
                .is_some_and(|entry| !needs(entry).iter().any(|need| waiting.contains_key(need)))
        });
        let Some(entry) = next.and_then(|part| waiting.remove(&part)) else {
            let stuck: Vec<_> = waiting.keys().map(|(f, t)| format!("{f}: {t}")).collect();
            bail!("these importers wait for each other: {}", stuck.join(", "));
        };
        steps.push(entry);
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules;
    use std::collections::BTreeSet;

    #[test]
    fn every_table_is_listed_once() {
        let names: BTreeSet<_> = TABLES.iter().map(|(name, _)| name).collect();
        assert_eq!(names.len(), TABLES.len());
    }

    /// The names in the export of a real 1.9.1 server. Convex adds some that no schema
    /// has.
    #[test]
    fn every_table_of_a_real_export_is_known() {
        let real: Vec<&str> = include_str!("../../tests/import/tables-1.9.1.txt")
            .lines()
            .collect();
        assert_eq!(real.len(), 85);
        let unknown: Vec<_> = real.into_iter().filter(|table| !known(table)).collect();
        assert!(unknown.is_empty(), "{unknown:?}");
    }

    /// The names from the 1.x schema. If a bridge release adds a table, the
    /// import refuses it until someone decides here.
    #[test]
    fn every_table_of_the_1x_schema_is_known() {
        let schema = [
            include_str!("../../../../packages/convex/convex/schema.ts"),
            include_str!("../../../../packages/convex/convex/botSchema.ts"),
            include_str!("../../../../packages/convex/convex/webhookSchema.ts"),
        ]
        .concat();
        let mut found = 0;
        for line in schema.lines() {
            if let Some((name, _)) = line.trim().split_once(": defineTable(") {
                found += 1;
                assert!(TABLES.iter().any(|(known, _)| *known == name), "{name}");
            }
        }
        assert!(found > 60, "{found}");
    }

    #[test]
    fn each_part_comes_after_what_it_needs() {
        let plan = Plan::new(&modules()).unwrap();
        let place = |part: Part| {
            plan.steps
                .iter()
                .position(|entry| (entry.feature, entry.table) == part)
        };
        for (at, entry) in plan.steps.iter().enumerate() {
            for need in needs(entry) {
                if let Some(before) = place(need) {
                    assert!(before < at, "{} {} {need:?}", entry.feature, entry.table);
                }
            }
        }
        assert!(plan.missing.is_empty(), "{:?}", plan.missing);
        assert_eq!(plan.steps.len(), planned().count());
    }
}
