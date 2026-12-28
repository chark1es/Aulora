//! Bots whose program ran in the old server. 2.0 runs none, and whether it ever
//! will isn't decided, so the report names each bot that stands still.
use super::target::{Check, Target};
use crate::{Module, Result, State};
use serde::Deserialize;
use std::collections::HashSet;

pub(super) fn importers(module: Module) -> Module {
    module.import_check::<Hosted>()
}

#[derive(Deserialize)]
struct BotRow {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileRow {
    bot_id: String,
}

struct Hosted;

impl Check for Hosted {
    const FEATURE: &'static str = "bots";

    async fn run(_: &State, to: &mut Target) -> Result<String> {
        // A bot without files has its program elsewhere, and that one goes on.
        let files = to.table::<FileRow>("botFiles").await?;
        let hosted: HashSet<String> = files.into_iter().map(|file| file.row.bot_id).collect();
        let mut still = 0;
        for bot in to.table::<BotRow>("bots").await? {
            if bot.row.enabled && hosted.contains(&bot.id) {
                still += 1;
                to.noted(
                    &bot.id,
                    "this bot ran in the old server and stands still in 2.0, which runs no bots \
                     yet. Whether it will isn't decided. Run its program elsewhere with the bot's \
                     token, if people need it",
                );
            }
        }
        Ok(format!(
            "the bots that ran in the old server. {still} stand still here"
        ))
    }
}
