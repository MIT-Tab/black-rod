use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use sqlx::{AnyConnection, AssertSqlSafe};

use super::{Debater, SELECTED, selected};
use crate::{ApiError, AppState, bulk, session};

pub(super) const COOKIE: &str = "profile_link_undo";
pub(super) const MAX_AGE: u32 = 15 * 60;
const SALT: &[u8] = b"black-rod.debater-links.undo";
const STALE: &str = "These profiles have changed. Review them again.";

// Keep the old group IDs as well as their labels. Joining two groups can
// retire one of the IDs referenced by a saved game's alias map.
#[derive(Serialize, Deserialize, PartialEq, Clone)]
struct Membership {
    profile: i64,
    group: Option<i64>,
    label: Option<String>,
}

fn snapshot(people: &[Debater]) -> Vec<Membership> {
    people
        .iter()
        .map(|p| Membership {
            profile: p.id,
            group: p.alias_id,
            label: p.alias_label.clone(),
        })
        .collect()
}

pub(super) fn revision(people: &[Debater]) -> Result<String, ApiError> {
    // An administrator may have corrected a name or school in another tab
    // without changing the membership of either group.
    let reviewed = people
        .iter()
        .map(|p| (p.id, p.alias_id, &p.name, p.school_id, p.recovered))
        .collect::<Vec<_>>();
    Ok(hex::encode(ring::digest::digest(
        &ring::digest::SHA256,
        &serde_json::to_vec(&reviewed)?,
    )))
}

#[derive(Serialize, Deserialize)]
struct Undo {
    user: i64,
    one: i64,
    two: i64,
    before: Vec<Membership>,
    after: Vec<Membership>,
}

fn decode(token: &str, secret: &[u8], user: i64) -> Option<Undo> {
    session::decode_timed::<Undo>(token, secret, SALT, MAX_AGE.into())
        .filter(|change| change.user == user)
}

pub(super) fn available(token: &str, secret: &[u8], user: i64, profile: i64) -> bool {
    decode(token, secret, user).is_some_and(|change| change.one == profile)
}

async fn lock(conn: &mut AnyConnection, one: i64, two: i64) -> Result<(), ApiError> {
    if bulk::is_postgres(conn) {
        // Serialize overlapping edits even when the two admins picked
        // different profiles from the same group.
        let sql =
            format!("SELECT d.id FROM core_debater d WHERE {SELECTED} ORDER BY d.id FOR UPDATE");
        sqlx::query(AssertSqlSafe(sql))
            .bind(one)
            .bind(two)
            .fetch_all(conn)
            .await?;
    } else {
        sqlx::query("UPDATE core_debater SET id=id WHERE id=$1")
            .bind(one)
            .execute(conn)
            .await?;
    }
    Ok(())
}

fn groups(members: &[Membership]) -> BTreeMap<i64, &str> {
    members
        .iter()
        .filter_map(|m| Some((m.group?, m.label.as_deref()?)))
        .collect()
}

async fn apply(
    conn: &mut AnyConnection,
    from: &[Membership],
    to: &[Membership],
    restoring: bool,
) -> Result<bool, ApiError> {
    let old = groups(from);
    let new = groups(to);
    for (id, label) in &new {
        if restoring && !old.contains_key(id) {
            // On undo, never attach profiles to an unrelated group that
            // has since occupied this ID.
            let inserted = sqlx::query("INSERT INTO core_debateraliasgroup (id,label) VALUES ($1,$2) ON CONFLICT(id) DO NOTHING")
                .bind(*id).bind(*label).execute(&mut *conn).await?;
            if inserted.rows_affected() == 0 {
                return Ok(false);
            }
        }
    }
    for (before, after) in from.iter().zip(to) {
        if before.group != after.group {
            sqlx::query("UPDATE core_debater SET alias_group_id=$1 WHERE id=$2")
                .bind(after.group)
                .bind(after.profile)
                .execute(&mut *conn)
                .await?;
        }
    }
    for id in old.keys().filter(|id| !new.contains_key(id)) {
        sqlx::query(
            "DELETE FROM core_debateraliasgroup WHERE id=$1 AND NOT EXISTS
                    (SELECT 1 FROM core_debater WHERE alias_group_id=$1)",
        )
        .bind(*id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(true)
}

pub(super) struct Saved {
    pub(super) profile: i64,
    pub(super) message: String,
    pub(super) undo: String,
}

pub(super) async fn save(
    state: &AppState,
    secret: &[u8],
    user: i64,
    form: &HashMap<String, String>,
) -> Result<Result<Saved, &'static str>, ApiError> {
    let action = form.get("action").map(String::as_str);
    let (one, two, undo) = if action == Some("undo") {
        let Some(change) = form
            .get("undo")
            .and_then(|token| decode(token, secret, user))
        else {
            return Ok(Err(
                "Undo has expired. Review the current links before making another change.",
            ));
        };
        (change.one, change.two, Some(change))
    } else {
        let id = |key| form.get(key).and_then(|s| s.parse::<i64>().ok());
        let (Some(one), Some(two)) = (id("debater_one"), id("debater_two")) else {
            return Ok(Err("Choose two profiles."));
        };
        (one, two, None)
    };
    if one == two {
        return Ok(Err("Choose a different profile to link."));
    }
    let mut tx = state.pool.begin().await?;
    lock(&mut tx, one, two).await?;
    let people = selected(&mut tx, one, two).await?;
    let find = |id| people.iter().find(|p| p.id == id);
    let (Some(first), Some(second)) = (find(one), find(two)) else {
        return Ok(Err("A selected profile is no longer available."));
    };
    let before = snapshot(&people);
    let mut after = before.clone();
    let message;
    let mut token = String::new();
    if let Some(change) = undo {
        if change.after != before {
            return Ok(Err(STALE));
        }
        after = change.before;
        message = "Restored the previous profile links.".to_owned();
    } else {
        if form.get("revision") != Some(&revision(&people)?) {
            return Ok(Err(STALE));
        }
        match action {
            Some("link") if !first.linked(second) => {
                let (group, label) = if let Some(group) = first.alias_id.or(second.alias_id) {
                    (
                        group,
                        first
                            .alias_label
                            .clone()
                            .or_else(|| second.alias_label.clone()),
                    )
                } else {
                    let label: String = if first.name.is_empty() {
                        &second.name
                    } else {
                        &first.name
                    }
                    .chars()
                    .take(64)
                    .collect();
                    let group = sqlx::query_scalar::<_, i64>("INSERT INTO core_debateraliasgroup (label) VALUES ($1) RETURNING CAST(id AS BIGINT)")
                        .bind(&label).fetch_one(&mut *tx).await?;
                    (group, Some(label))
                };
                for member in &mut after {
                    member.group = Some(group);
                    member.label.clone_from(&label);
                }
                message = format!("Linked {} and {}.", first.label(), second.label());
            }
            Some("unlink") if first.linked(second) => {
                for member in &mut after {
                    if member.profile == two || before.len() == 2 {
                        member.group = None;
                        member.label = None;
                    }
                }
                message = format!("Unlinked {}.", second.label());
            }
            _ => return Ok(Err(STALE)),
        }
        token = session::encode_compressed(
            &serde_json::to_string(&Undo {
                user,
                one,
                two,
                before: before.clone(),
                after: after.clone(),
            })?,
            secret,
            SALT,
        )
        .map_err(|_| ApiError::Serialization)?;
    }
    if !apply(&mut tx, &before, &after, action == Some("undo")).await? {
        return Ok(Err(STALE));
    }
    tx.commit().await?;
    state.merge_suggestions.invalidate_all();
    tokio::join!(
        crate::elo::invalidate(state),
        crate::search::invalidate(state),
        crate::partnership::stats::invalidate(state),
        state.grid_archive.invalidate()
    );
    Ok(Ok(Saved {
        profile: one,
        message,
        undo: token,
    }))
}
