//! The five Identity-100 decision paths over restored Postgres state.
use super::*;

fn holds(user: &V, key: &V) -> bool {
    user["roles"]
        .as_array()
        .is_some_and(|roles| roles.contains(key))
}

fn overwrite(user: &V, resource: &V, mut bits: u64) -> Result<u64> {
    for kind in ["role", "member"] {
        for op in ["deny", "allow"] {
            for entry in array(resource, "overrides")? {
                let id = &entry["targetId"];
                if entry["targetType"] != kind {
                    continue;
                }
                let applies = if kind == "role" {
                    holds(user, id)
                } else {
                    user["uid"] == *id
                };
                if applies {
                    let mask = entry[op].as_u64().context("invalid overwrite")?;
                    if op == "deny" {
                        bits &= !mask
                    } else {
                        bits |= mask
                    }
                }
            }
        }
    }
    Ok(bits)
}

fn permissions(user: &V, resources: &V, channel: &V) -> Result<u64> {
    if user["owner"] == true {
        return Ok(u64::MAX);
    }
    let mut bits = 0;
    for role in array(resources, "roles")? {
        if holds(user, &role["key"]) {
            bits |= role["permissions"].as_u64().context("role bits")?;
        }
    }
    if let Some(category) = channel.get("categoryId") {
        let parent = array(resources, "categories")?
            .iter()
            .find(|r| r["_id"] == *category)
            .context("category")?;
        bits = overwrite(user, parent, bits)?;
    }
    if channel.is_null() {
        return Ok(bits);
    }
    overwrite(user, channel, bits)
}

fn allowed(user: &V, resources: &V, files: &V, case: &V, now: i64) -> Result<bool> {
    let group = text(case, "group")?;
    let active = || -> Result<bool> {
        Ok(array(user, "bans")?
            .iter()
            .any(|ban| ban["expiresAt"].as_i64().is_none_or(|e| e > now)))
    };
    if group == "ban" {
        return Ok(!active()?);
    }
    // files:authorizeDownload checks bans separately before the membership gate.
    if (group == "attachment" && active()?) || (user["member"] != true && user["owner"] != true) {
        return Ok(false);
    }
    if group == "role" {
        return Ok(permissions(user, resources, &V::Null)? & 4 != 0);
    }
    scoped(user, resources, files, case, group)
}

fn scoped(user: &V, resources: &V, files: &V, case: &V, group: &str) -> Result<bool> {
    let channels = array(resources, "channels")?;
    let channel = match group {
        "attachment" => {
            let n = case["resource"].as_u64().context("attachment")? + 1;
            let file = &files[format!("file{n:03}")];
            channels.iter().find(|c| c["_id"] == file["channelId"])
        }
        "override" => channels.iter().find(|c| c["private"] != true),
        "private" => channels.iter().find(|c| c["private"] == true),
        _ => None,
    }
    .context("resource")?;
    if channel["private"] == true
        && !array(resources, "channelMembers")?
            .iter()
            .any(|r| r["channelId"] == channel["_id"] && r["userId"] == user["uid"])
    {
        return Ok(false);
    }
    let flag = if group == "override" { 4096 } else { 1 };
    Ok(permissions(user, resources, channel)? & flag != 0)
}

pub async fn decisions(pool: &PgPool, users: &V, files: &V, cases: &V) -> Result<V> {
    let sql = "SELECT jsonb_object_agg(kind,rows)::text FROM
      (SELECT kind,jsonb_agg(data) AS rows FROM resource_policy GROUP BY kind) AS policy";
    let resources: V =
        serde_json::from_str(&query_scalar::<_, String>(sql).fetch_one(pool).await?)?;
    let mut results = vec![];
    for case in array(cases, "cases")? {
        let n = case["user"].as_u64().context("actor")?;
        let user = users.get(format!("user{n:03}")).context("missing actor")?;
        let at = case["at"].as_i64().context("clock")?;
        let allow = allowed(user, &resources, files, case, at)?;
        results.push(json!({"at":at,"allow":allow}));
    }
    Ok(V::Array(results))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expiry_is_exclusive() -> Result<()> {
        let user = json!({"bans":[{"expiresAt":8000},{"expiresAt":9000}]});
        let case = json!({"group":"ban"});
        assert!(!allowed(&user, &V::Null, &V::Null, &case, 8999)?);
        assert!(allowed(&user, &V::Null, &V::Null, &case, 9000)?);
        Ok(())
    }
}
