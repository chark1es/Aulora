//! The five Identity-100 decision paths over restored Postgres state.
use super::*;

use std::collections::HashSet;

const ADMINISTRATOR: u64 = 1 << 22;

fn role_id(role: &V) -> Result<&str> {
    text(role, if role["key"].is_null() { "_id" } else { "key" })
}

fn overwrite(user: &V, held: &HashSet<&str>, resource: &V, mut bits: u64) -> Result<u64> {
    for kind in ["role", "member"] {
        for op in ["deny", "allow"] {
            for entry in array(resource, "overrides")? {
                let id = &entry["targetId"];
                if entry["targetType"] != kind {
                    continue;
                }
                let applies = if kind == "role" {
                    held.contains(id.as_str().context("override role")?)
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

fn grants<'a>(user: &'a V, resources: &'a V) -> Result<(HashSet<&'a str>, u64)> {
    let mut held = array(user, "roles")?
        .iter()
        .map(|id| id.as_str().context("role id"))
        .collect::<Result<HashSet<_>>>()?;
    let mut bits = 0;
    for role in array(resources, "roles")? {
        let id = role_id(role)?;
        if id == "@everyone" {
            held.insert(id);
        }
        if held.contains(id) {
            bits |= role["permissions"].as_u64().context("role bits")?;
        }
    }
    Ok((held, bits))
}

fn permissions(user: &V, resources: &V, channel: &V) -> Result<u64> {
    if user["owner"] == true {
        return Ok(u64::MAX);
    }
    let (held, mut bits) = grants(user, resources)?;
    if bits & ADMINISTRATOR != 0 {
        return Ok(u64::MAX);
    }
    if let Some(category) = channel.get("categoryId")
        && resources.get("categories").is_some()
        && let Some(parent) = array(resources, "categories")?
            .iter()
            .find(|r| r["_id"] == *category)
    {
        bits = overwrite(user, &held, parent, bits)?;
    }
    if channel.is_null() {
        return Ok(bits);
    }
    overwrite(user, &held, channel, bits)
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
    Ok(permissions(user, resources, channel)? & (flag | ADMINISTRATOR) != 0)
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
    fn administrator_from_each_override_scope_grants_send() -> Result<()> {
        let user = json!({"uid":"u","member":true,"roles":["r"]});
        let case = json!({"group":"override"});
        for (kind, id) in [("role", "r"), ("member", "u")] {
            for scope in ["categories", "channels"] {
                let mut resources = json!({
                    "roles":[{"key":"r","permissions":0}],
                    "categories":[{"_id":"parent","overrides":[]}],
                    "channels":[{"categoryId":"parent","overrides":[]}]
                });
                assert!(!allowed(&user, &resources, &V::Null, &case, 0)?);
                resources[scope][0]["overrides"] = json!([{
                    "targetType":kind,"targetId":id,"allow":ADMINISTRATOR,"deny":4096
                }]);
                assert!(allowed(&user, &resources, &V::Null, &case, 0)?);
            }
        }
        Ok(())
    }

    #[test]
    fn deleted_category_keeps_channel_overrides() -> Result<()> {
        let user = json!({"uid":"u","roles":[]});
        let channel = json!({"categoryId":"removed","overrides":[
            {"targetType":"member","targetId":"u","allow":4,"deny":1}
        ]});
        let resources = json!({"roles":[{"key":"@everyone","permissions":1}]});
        assert_eq!(permissions(&user, &resources, &channel)?, 4);
        Ok(())
    }

    #[test]
    fn expiry_is_exclusive() -> Result<()> {
        let user = json!({"bans":[{"expiresAt":8000},{"expiresAt":9000}]});
        let case = json!({"group":"ban"});
        assert!(!allowed(&user, &V::Null, &V::Null, &case, 8999)?);
        assert!(allowed(&user, &V::Null, &V::Null, &case, 9000)?);
        Ok(())
    }

    #[test]
    fn download_requires_both_view_permission_and_no_active_ban() -> Result<()> {
        let mut user = json!({"uid":"u","member":true,"roles":[],"bans":[{"expiresAt":10}]});
        let resources = json!({
            "roles":[{"key":"@everyone","permissions":1}],
            "channels":[{"_id":"c","overrides":[
                {"targetType":"member","targetId":"denied","allow":0,"deny":1}
            ]}]
        });
        let files = json!({"file001":{"channelId":"c"}});
        let case = json!({"group":"attachment","resource":0});
        assert!(!allowed(&user, &resources, &files, &case, 9)?);
        assert!(allowed(&user, &resources, &files, &case, 10)?);
        user["uid"] = json!("denied");
        assert!(!allowed(&user, &resources, &files, &case, 10)?);
        Ok(())
    }

    #[test]
    fn workspace_grants_are_independent_of_ban_evaluation() -> Result<()> {
        let user = json!({"member":true,"roles":["id"],"bans":[{}]});
        let resources = json!({"roles":[{"_id":"id","permissions":4194304}]});
        assert!(allowed(
            &user,
            &resources,
            &V::Null,
            &json!({"group":"role"}),
            0
        )?);
        assert!(!allowed(
            &user,
            &resources,
            &V::Null,
            &json!({"group":"ban"}),
            0
        )?);
        Ok(())
    }

    #[test]
    fn everyone_overrides_apply_only_when_defined() -> Result<()> {
        let user = json!({"roles":[]});
        let channel =
            json!({"overrides":[{"targetType":"role","targetId":"@everyone","allow":4,"deny":0}]});
        assert_eq!(permissions(&user, &json!({"roles":[]}), &channel)?, 0);
        let resources = json!({"roles":[{"key":"@everyone","permissions":1}]});
        assert_eq!(permissions(&user, &resources, &channel)?, 5);
        Ok(())
    }
}
