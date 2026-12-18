use super::*;

#[derive(Debug, PartialEq)]
pub struct Protection {
    pub state: &'static str,
    pub failures: i64,
    pub locked_until: Option<i64>,
}

pub fn protection(row: &V) -> Result<Protection> {
    let factor = &row["factor"];
    let enabled = serde_json::from_value::<Option<bool>>(row["enabled"].clone())?.unwrap_or(false);
    // Better Auth treats a legacy absent/null verified flag as verified.
    let verified = serde_json::from_value::<Option<bool>>(factor["verified"].clone())?;
    let state = if !factor.is_null() && verified != Some(false) {
        "verified"
    } else if enabled {
        "recovery_required"
    } else if factor.is_null() {
        "disabled"
    } else {
        "pending"
    };
    let failures = factor
        .get("failedVerificationCount")
        .filter(|n| !n.is_null())
        .map(|n| n.as_i64().context("failure count"))
        .transpose()?
        .unwrap_or(0);
    ensure!(failures >= 0);
    let locked_until = serde_json::from_value(factor["lockedUntil"].clone())?;
    Ok(Protection {
        state,
        failures,
        locked_until,
    })
}

pub async fn store(db: &mut PgConnection, row: &V, p: Protection) -> Result<()> {
    let id = text(row, "id")?;
    let uid = text(row, "uid")?;
    let factor = &row["factor"];
    if !factor.is_null() {
        ensure!(factor["userId"] == uid);
        query("INSERT INTO factors VALUES ($1,$2,$3,'preserved',$4,$5)")
            .bind(id)
            .bind(text(factor, "secret")?)
            .bind(text(factor, "backupCodes")?)
            .bind(p.failures)
            .bind(p.locked_until)
            .execute(&mut *db)
            .await?;
    }
    for ban in array(row, "bans")? {
        ensure!(ban["userId"] == uid);
        query("INSERT INTO bans VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(text(ban, "_id")?)
            .bind(id)
            .bind(text(ban, "actorId")?)
            .bind(serde_json::from_value::<Option<String>>(
                ban["reason"].clone(),
            )?)
            .bind(ban["at"].as_i64())
            .bind(serde_json::from_value::<Option<i64>>(
                ban["expiresAt"].clone(),
            )?)
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_and_inconsistent_enrollments() -> Result<()> {
        for (enabled, factor, expected) in [
            (false, V::Null, "disabled"),
            (true, V::Null, "recovery_required"),
            (true, json!({"verified":false}), "recovery_required"),
            (false, json!({"verified":false}), "pending"),
            (false, json!({"verified":true}), "verified"),
            (true, json!({"verified":true}), "verified"),
            (true, json!({"verified":null}), "verified"),
            (true, json!({}), "verified"),
        ] {
            let row = json!({"enabled":enabled,"factor":factor});
            assert_eq!(
                protection(&row)?,
                Protection {
                    state: expected,
                    failures: 0,
                    locked_until: None
                }
            );
        }
        Ok(())
    }

    #[test]
    fn nullable_enabled_does_not_discard_a_verified_factor() -> Result<()> {
        let row = json!({"enabled":null,"factor":{"verified":true}});
        assert_eq!(protection(&row)?.state, "verified");
        assert_eq!(protection(&json!({}))?.state, "disabled");
        Ok(())
    }

    #[test]
    fn nullable_failures_default_to_zero() -> Result<()> {
        let mut row = json!({"factor":{"failedVerificationCount":null}});
        assert_eq!(protection(&row)?.failures, 0);
        for invalid in [json!(-1), json!("0"), json!(false)] {
            row["factor"]["failedVerificationCount"] = invalid;
            assert!(protection(&row).is_err());
        }
        Ok(())
    }

    #[test]
    fn preserve_lockout() -> Result<()> {
        let row = json!({"enabled":true,"factor":{"verified":true,"failedVerificationCount":5,"lockedUntil":12345}});
        assert_eq!(
            protection(&row)?,
            Protection {
                state: "verified",
                failures: 5,
                locked_until: Some(12345)
            }
        );
        Ok(())
    }
}
