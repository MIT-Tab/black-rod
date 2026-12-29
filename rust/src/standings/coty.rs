use std::collections::HashMap;

use serde_json::{Value, json};
use sqlx::{AnyPool, Row};

use crate::{points::team_points_for_size, schedule::qualification_label};

// Read all contributors in one pass. Replay markers stop at the 60-point cap
// and the first bonus, but the season board shows every point and auto-qual.
pub(crate) async fn sources(
    pool: &AnyPool,
    season: i32,
) -> Result<HashMap<i64, Vec<Value>>, sqlx::Error> {
    let rows = sqlx::query(
        "WITH events AS (
            SELECT m.debater_id, r.tournament_id, r.place, r.ghost_points, NULL AS kind
            FROM core_teamresult r
            JOIN core_team team ON team.id = r.team_id AND NOT team.synthetic
            JOIN core_team_debaters m ON m.team_id = r.team_id
            JOIN core_tournament t ON t.id = r.tournament_id
            WHERE t.season = $1 AND t.qual AND r.type_of_place = 1 AND r.counts_for_points
              AND NOT EXISTS (SELECT 1 FROM core_teamresult_hidden_from_debaters h
                              WHERE h.teamresult_id = r.id AND h.debater_id = m.debater_id)
            UNION ALL
            SELECT q.debater_id, q.tournament_id, NULL, FALSE, q.qual_type
            FROM core_qual q WHERE q.season = $1 AND q.qual_type > 0
        )
        SELECT CAST(e.debater_id AS BIGINT) AS debater_id,
            CAST(t.id AS BIGINT) AS tournament_id, t.name,
            CAST(t.num_teams AS BIGINT) AS teams, CAST(e.place AS BIGINT) AS place,
            CAST(CASE WHEN e.ghost_points THEN 1 ELSE 0 END AS BIGINT) AS ghost,
            CAST(e.kind AS BIGINT) AS kind
        FROM events e
        JOIN core_debater d ON d.id = e.debater_id AND NOT d.synthetic AND NOT d.temporary
        LEFT JOIN core_tournament t ON t.id = e.tournament_id
        ORDER BY t.date, t.id, e.kind, e.place",
    )
    .bind(season.to_string())
    .fetch_all(pool)
    .await?;
    let mut by_debater: HashMap<i64, Vec<Value>> = HashMap::new();
    for row in rows {
        let mut event = if let Some(kind) = row.try_get::<Option<i64>, _>("kind")? {
            json!({"qualification": qualification_label(kind, row.try_get("name")?)})
        } else {
            let place = row.try_get("place")?;
            let points = team_points_for_size(
                row.try_get("teams")?,
                place,
                row.try_get::<i64, _>("ghost")? != 0,
            );
            if points <= 0.0 {
                continue;
            }
            json!({"place": place, "points": points})
        };
        if let Some(id) = row.try_get::<Option<i64>, _>("tournament_id")? {
            event["name"] = json!(row.try_get::<&str, _>("name")?);
            event["url"] = json!(format!("/core/tournaments/{id}"));
        }
        by_debater
            .entry(row.try_get("debater_id")?)
            .or_default()
            .push(event);
    }
    Ok(by_debater)
}
