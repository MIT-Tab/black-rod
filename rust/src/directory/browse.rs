//! Lightweight directory rows for the interactive filters. These are listing
//! fields only. Content links, recording URLs and imports stay server-side.
use std::collections::HashMap;

use axum::{
    Json,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use sqlx::{AnyPool, AssertSqlSafe, Row};

use super::{Filters, Kind, RESOURCE_PROJECTION, RowCells, rows};
use crate::{ApiError, AppState, resource, schedule, tab_cards};

// If a directory outgrows the interactive index, leave server pagination in
// place rather than showing truncated totals or a partial set of choices.
const LIMIT: i64 = 5000;

pub(super) async fn response(state: &AppState, kind: Kind, filters: &Filters) -> Response {
    let result = index(&state.pool, kind, filters).await;
    let response = match result {
        Ok((records, facets)) if records.len() <= LIMIT as usize => Json(json!({
            "season": schedule::season_display(state.current_season),
            "rows": records,
            "facets": facets,
        }))
        .into_response(),
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            eprintln!("Directory index unavailable: {error:?}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    };
    (
        [
            (header::CACHE_CONTROL, "private, no-store"),
            (header::VARY, "Cookie"),
        ],
        response,
    )
        .into_response()
}

async fn index(
    pool: &AnyPool,
    kind: Kind,
    filters: &Filters,
) -> Result<(Vec<RowCells>, Value), ApiError> {
    if matches!(kind, Kind::Resources { .. }) {
        return Ok((resources(pool, filters).await?, Value::Null));
    }
    let records = rows(pool, kind, filters, &[], 0, LIMIT + 1, &[]).await?;
    let mut facets = serde_json::Map::new();
    if matches!(kind, Kind::Tournaments) {
        let mut conn = pool.acquire().await?;
        let mut meta = HashMap::new();
        for entry in sqlx::query(
            "SELECT CAST(id AS BIGINT) AS id, name, CAST(qual_type AS BIGINT) AS kind,
             CAST(num_novice_debaters AS BIGINT) AS novices,
             CAST(CASE WHEN EXISTS (SELECT 1 FROM core_tournamentimport i
              WHERE i.tournament_id=t.id AND i.import_type='mittab_bundle') THEN 1 ELSE 0 END AS BIGINT) AS imported
             FROM core_tournament t"
        ).fetch_all(&mut *conn).await? {
            let id: i64 = entry.try_get("id")?;
            meta.insert(id.to_string(),entry);
        }
        for row in &records {
            let id = &row[0][0].0;
            let Some(item) = meta.get(id) else { continue };
            let qual =
                schedule::qualification_label(item.try_get("kind")?, Some(item.try_get("name")?));
            let novices: Option<i64> = item.try_get("novices")?;
            let cards = if item.try_get::<i64, _>("imported")? != 0
                && tab_cards::available(&mut conn, item.try_get("id")?).await?
            {
                format!("/core/tournaments/{id}/tab-cards/")
            } else {
                String::new()
            };
            facets.insert(
                id.clone(),
                json!({"qual":qual,"novices":novices,"cards":cards}),
            );
        }
    } else {
        let mut tags: HashMap<String, Vec<String>> = HashMap::new();
        for item in sqlx::query(
            "SELECT CAST(i.object_id AS BIGINT) AS id, t.name
             FROM taggit_taggeditem i JOIN taggit_tag t ON t.id=i.tag_id
             JOIN django_content_type ct ON ct.id=i.content_type_id
             WHERE ct.app_label='core' AND ct.model='video' ORDER BY t.name",
        )
        .fetch_all(pool)
        .await?
        {
            let id: i64 = item.try_get("id")?;
            tags.entry(id.to_string())
                .or_default()
                .push(item.try_get("name")?);
        }
        for row in &records {
            let id = &row[0][0].0;
            if let Some(names) = tags.remove(id) {
                facets.insert(id.clone(), json!(names));
            }
        }
    }
    Ok((records, Value::Object(facets)))
}

// Fetch authors and tags in batches. Never send metadata for a resource
// unless it was included in the permission-checked query.
async fn resources(pool: &AnyPool, filters: &Filters) -> Result<Vec<RowCells>, ApiError> {
    let sql = format!(
        "SELECT {RESOURCE_PROJECTION} {} ORDER BY x.created_at DESC, x.id DESC LIMIT {}",
        filters.query,
        LIMIT + 1
    );
    let items = filters
        .bind(sqlx::query(AssertSqlSafe(sql)))
        .fetch_all(pool)
        .await?;
    let mut authors: HashMap<i64, Vec<(String, String)>> = HashMap::new();
    let mut tags: HashMap<i64, Vec<(String, String)>> = HashMap::new();
    for item in sqlx::query(
        "SELECT CAST(a.resource_id AS BIGINT) AS resource, CAST(d.id AS BIGINT) AS id,
         TRIM(d.first_name || ' ' || d.last_name) AS name
         FROM core_resource_authors a JOIN core_debater d ON d.id=a.debater_id
         WHERE NOT d.synthetic AND NOT d.temporary ORDER BY d.id",
    )
    .fetch_all(pool)
    .await?
    {
        let id: i64 = item.try_get("id")?;
        authors
            .entry(item.try_get("resource")?)
            .or_default()
            .push((item.try_get("name")?, format!("/core/debaters/{id}")));
    }
    for item in sqlx::query(
        "SELECT CAST(i.object_id AS BIGINT) AS id, t.name
         FROM core_taggedresource i JOIN core_resourcetag t ON t.id=i.tag_id
         JOIN django_content_type ct ON ct.id=i.content_type_id
         WHERE ct.app_label='core' AND ct.model='resource' ORDER BY i.id",
    )
    .fetch_all(pool)
    .await?
    {
        tags.entry(item.try_get("id")?)
            .or_default()
            .push((item.try_get("name")?, String::new()));
    }
    let mut records = Vec::with_capacity(items.len());
    for item in items {
        let id: i64 = item.try_get("id")?;
        records.push(vec![
            vec![(item.try_get("title")?, format!("/core/resources/{id}"))],
            authors.remove(&id).unwrap_or_default(),
            vec![(
                resource::type_label(item.try_get("resource_type")?).to_owned(),
                String::new(),
            )],
            tags.remove(&id).unwrap_or_default(),
            vec![(
                resource::created_date(item.try_get("created")?),
                String::new(),
            )],
        ]);
    }
    Ok(records)
}
