//! School labels for people. A profile's own school still determines results,
//! standings, game eligibility and the records an administrator can edit.
use std::collections::{HashMap, HashSet};

use serde::Serialize;
use sqlx::{AnyConnection, AnyPool, AssertSqlSafe, Row, any::AnyRow};

use crate::ApiError;

#[derive(Clone, Serialize)]
pub(crate) struct School {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) url: String,
}

// Record pickers must still distinguish the two actual affiliations when
// the person has the same name on both profiles.
pub(crate) fn profile_label(name: &str, recorded: &str, primary: Option<&School>) -> String {
    match primary {
        Some(school) if school.name != recorded => {
            format!("{name} ({}) · {recorded} profile", school.name)
        }
        _ => format!("{name} ({recorded})"),
    }
}

// A team result, an award and several ballots at the same tournament are one
// appearance. Imported teams count, including rounds with no speaker scores.
const APPEARANCES: &str = "
    WITH teams AS (
        SELECT debater_id, team_id FROM core_team_debaters WHERE debater_id IN ({ids})
    ), events AS (
        SELECT debater_id, tournament_id FROM core_speakerresult WHERE debater_id IN ({ids})
        UNION ALL
        SELECT m.debater_id, r.tournament_id FROM teams m JOIN core_teamresult r ON r.team_id=m.team_id
        UNION ALL
        SELECT m.debater_id, r.tournament_id FROM teams m JOIN core_round r ON r.gov_id=m.team_id
        WHERE r.victor NOT IN (0,7)
        UNION ALL
        SELECT m.debater_id, r.tournament_id FROM teams m JOIN core_round r ON r.opp_id=m.team_id
        WHERE r.victor NOT IN (0,7)
        UNION ALL
        SELECT s.debater_id, r.tournament_id FROM core_roundstats s JOIN core_round r ON r.id=s.round_id
        WHERE s.debater_id IN ({ids}) AND r.victor NOT IN (0,7)
    )
    SELECT DISTINCT CAST(debater_id AS BIGINT), CAST(tournament_id AS BIGINT) FROM events
";

fn placeholders(ids: &[i64]) -> String {
    (1..=ids.len())
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",")
}

pub(crate) async fn appearances(
    conn: &mut AnyConnection,
    ids: &[i64],
) -> Result<HashMap<i64, HashSet<i64>>, ApiError> {
    let mut events = HashMap::<_, HashSet<_>>::new();
    for chunk in ids.chunks(200) {
        let sql = APPEARANCES.replace("{ids}", &placeholders(chunk));
        let mut query = sqlx::query_as::<_, (i64, i64)>(AssertSqlSafe(sql));
        for id in chunk {
            query = query.bind(*id);
        }
        for (id, tournament) in query.fetch_all(&mut *conn).await? {
            events.entry(id).or_default().insert(tournament);
        }
    }
    Ok(events)
}

#[derive(Default)]
struct Record {
    events: HashSet<i64>,
    latest: String,
    school: String,
}

#[derive(Default)]
pub(crate) struct Tally(HashMap<i64, Record>);

impl Tally {
    pub(crate) fn add(&mut self, id: i64, name: &str, latest: &str, played: Option<&HashSet<i64>>) {
        if name.trim().is_empty() || name.trim().eq_ignore_ascii_case("Unaffiliated") {
            return;
        }
        let record = self.0.entry(id).or_default();
        name.clone_into(&mut record.school);
        if latest > record.latest.as_str() {
            latest.clone_into(&mut record.latest);
        }
        if let Some(events) = played {
            record.events.extend(events);
        }
    }

    // Prefer the most recent affiliation on a tie, then a stable school ID.
    pub(crate) fn primary(&self) -> Option<School> {
        let (&id, record) = self.0.iter().max_by_key(|(id, record)| {
            (record.events.len(), &record.latest, std::cmp::Reverse(**id))
        })?;
        Some(School {
            id,
            name: record.school.clone(),
            url: format!("/core/schools/{id}"),
        })
    }
}

pub(crate) async fn for_rows(
    pool: &AnyPool,
    rows: &[AnyRow],
) -> Result<HashMap<i64, School>, ApiError> {
    let mut ids = Vec::new();
    for row in rows {
        if row.try_get::<Option<i64>, _>("alias_group")?.is_some() {
            ids.push(row.try_get("id")?);
        }
    }
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    primary(&mut *pool.acquire().await?, Some(&ids)).await
}

/// Keyed by profile ID. Only linked profiles need an override. A short list
/// (e.g. Grid suggestions) looks up just the groups containing those profiles.
pub(crate) async fn primary(
    conn: &mut AnyConnection,
    ids: Option<&[i64]>,
) -> Result<HashMap<i64, School>, ApiError> {
    let mut sql = String::from(
        "SELECT CAST(d.id AS BIGINT), CAST(d.alias_group_id AS BIGINT),
                CAST(d.school_id AS BIGINT), s.name, COALESCE(d.latest_season,d.first_season,'')
         FROM core_debater d LEFT JOIN core_school s ON s.id=d.school_id AND NOT s.synthetic AND NOT s.temporary
         WHERE d.alias_group_id IS NOT NULL AND NOT d.temporary AND NOT d.synthetic",
    );
    if let Some(ids) = ids {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        sql.push_str(&format!(
            " AND d.alias_group_id IN (SELECT alias_group_id FROM core_debater WHERE id IN ({}))",
            placeholders(ids)
        ));
    }
    type Profile = (i64, i64, Option<i64>, Option<String>, String);
    let mut query = sqlx::query_as::<_, Profile>(AssertSqlSafe(sql));
    for id in ids.unwrap_or_default() {
        query = query.bind(*id);
    }
    let profiles = query.fetch_all(&mut *conn).await?;
    let ids: Vec<_> = profiles.iter().map(|p| p.0).collect();
    let events = appearances(conn, &ids).await?;
    let mut groups = HashMap::<i64, Tally>::new();
    for (id, group, school, name, latest) in &profiles {
        if let (Some(school), Some(name)) = (school, name) {
            groups
                .entry(*group)
                .or_default()
                .add(*school, name, latest, events.get(id));
        }
    }
    Ok(profiles
        .into_iter()
        .filter_map(|(id, group, ..)| Some((id, groups.get(&group)?.primary()?)))
        .collect())
}
