use std::collections::{BTreeMap, HashMap};

use axum::{
    Extension,
    extract::{OriginalUri, Path, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
};
use serde_json::{Value, json};
use sqlx::{AnyConnection, Row};

use crate::{ApiError, AppState, session::User, team_profile, tournament_profile, web};

fn scores(value: &Value) -> bool {
    value.as_array().is_some_and(|scores| {
        scores.len() == 3
            && scores.iter().all(|value| {
                value.is_null()
                    || value.as_array().is_some_and(|pair| {
                        pair.len() == 2
                            && pair
                                .iter()
                                .all(|number| number.as_f64().is_some_and(f64::is_finite))
                    })
            })
    })
}

fn valid_card(card: &Value) -> bool {
    card["speakers"].as_array().is_some_and(|speakers| {
        speakers.len() == 2
            && speakers.iter().all(|speaker| {
                speaker["name"]
                    .as_str()
                    .is_some_and(|name| !name.trim().is_empty())
                    && matches!(speaker["status"].as_str(), Some("N" | "V"))
            })
    }) && card["rounds"].as_array().is_some_and(|rounds| {
        rounds.iter().all(|round| {
            matches!(round["side"].as_str(), Some("" | "G" | "O" | "BYE"))
                && matches!(
                    round["result"].as_str(),
                    Some("" | "W" | "L" | "WF" | "LF" | "AD" | "AW")
                )
                && round["opponents"]
                    .as_array()
                    .is_some_and(|people| people.len() <= 2 && people.iter().all(Value::is_string))
                && round["judges"].is_string()
                && scores(&round["scores"])
        })
    }) && scores(&card["totals"])
}

pub(crate) fn snapshot(bundle: &Value) -> Result<Value, &'static str> {
    match bundle.get("tab_cards") {
        None => Ok(json!({})),
        Some(cards) if cards.is_null() => Ok(json!({"cards":null})),
        Some(Value::Array(cards)) if cards.iter().all(valid_card) => Ok(json!({"cards":cards})),
        Some(Value::Array(_)) => Err("Mit-Tab bundle contains an invalid tab card."),
        Some(_) => Err("Mit-Tab 'tab_cards' must be a list or null."),
    }
}

pub(crate) fn judge_key(name: &str, source_id: &Value) -> Result<String, &'static str> {
    if name.chars().count() > 128 {
        return Err("Judge names must be at most 128 characters.");
    }
    if source_id.is_null() {
        return Ok(format!("name:{name}"));
    }
    let id = source_id
        .as_u64()
        .filter(|id| *id != 0)
        .ok_or("A source judge id must be a positive integer.")?;
    Ok(format!("id:{id}"))
}

pub(crate) async fn upsert_judge(
    conn: &mut AnyConnection,
    tournament: i64,
    name: &str,
    source_key: &str,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO core_judge (source_tournament_id, source_key, name) VALUES ($1,$2,$3)
         ON CONFLICT (source_tournament_id, source_key) DO UPDATE SET name=excluded.name
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(tournament)
    .bind(source_key)
    .bind(name)
    .fetch_one(conn)
    .await
}

async fn source(conn: &mut AnyConnection, tournament: i64) -> Result<Option<Value>, ApiError> {
    let source = sqlx::query_scalar::<_, String>(
        "SELECT CAST(i.tab_cards AS TEXT) FROM core_tournamentimport i
         WHERE i.tournament_id=$1 AND i.import_type='mittab_bundle' AND EXISTS (
             SELECT 1 FROM core_importedroundmetadata_sources s
             JOIN core_importedroundmetadata m ON m.id=s.importedroundmetadata_id
             JOIN core_round r ON r.id=m.round_id
             WHERE s.tournamentimport_id=i.id AND r.tournament_id=i.tournament_id
         )
         ORDER BY i.imported_at DESC, i.id DESC LIMIT 1",
    )
    .bind(tournament)
    .fetch_optional(conn)
    .await?;
    Ok(source.map(|data| serde_json::from_str(&data)).transpose()?)
}

const PRELIMS: &str = "
    r.tournament_id=$1 AND r.stage='prelim' AND r.round_number>0 AND (
        r.import_origin='mittab_bundle' OR EXISTS (
            SELECT 1 FROM core_importedroundmetadata_sources s
            JOIN core_tournamentimport i ON i.id=s.tournamentimport_id
            WHERE s.importedroundmetadata_id=m.id AND i.import_type='mittab_bundle'
        )
    )";

pub(crate) async fn available(conn: &mut AnyConnection, tournament: i64) -> Result<bool, ApiError> {
    let Some(source) = source(conn, tournament).await? else {
        return Ok(false);
    };
    if let Some(cards) = source.get("cards") {
        return Ok(cards.as_array().is_some_and(|cards| !cards.is_empty()));
    }
    let sql = format!(
        "SELECT CAST(r.id AS BIGINT) FROM core_round r
         LEFT JOIN core_importedroundmetadata m ON m.round_id=r.id WHERE {PRELIMS} LIMIT 1"
    );
    Ok(sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql))
        .bind(tournament)
        .fetch_optional(conn)
        .await?
        .is_some())
}

#[derive(Default, serde::Serialize)]
struct Round {
    side: &'static str,
    result: &'static str,
    opponents: Vec<String>,
    judges: String,
    scores: [Option<(f64, f64)>; 3],
}

#[derive(serde::Serialize)]
struct Card {
    speakers: [Value; 2],
    rounds: Vec<Round>,
    totals: [Option<(f64, f64)>; 3],
}

type Names = Vec<(i64, String)>;

fn normalized(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The name to print for everyone in the tab: the one on their profile, whatever was typed.
#[derive(Default)]
struct Speakers {
    by_alias: HashMap<i64, (i64, String)>,
    by_typed_name: HashMap<String, Option<String>>,
}

impl Speakers {
    async fn load(conn: &mut AnyConnection, tournament: i64) -> Result<Self, ApiError> {
        // Profiles in one alias group belong to one person.
        let debaters = sqlx::query_as::<_, (i64, String, String)>(
            "SELECT CAST(COALESCE(-d.alias_group_id, d.id) AS BIGINT),
                    TRIM(d.first_name || ' ' || d.last_name), d.latest_season
             FROM core_debater d JOIN core_tournament t ON t.id=$1
             WHERE d.latest_season>=t.season AND NOT (d.synthetic OR d.temporary)",
        )
        .bind(tournament)
        .fetch_all(&mut *conn)
        .await?;
        let mut active = HashMap::<String, Vec<(i64, String)>>::new();
        for (person, name, latest) in debaters {
            active
                .entry(normalized(&name))
                .or_default()
                .push((person, latest));
        }

        // Someone with several linked profiles goes by the name on the most recent one.
        let aliases = sqlx::query_as::<_, (i64, i64, i64, String, String, String)>(
            "SELECT DISTINCT CAST(a.id AS BIGINT), CAST(d.id AS BIGINT),
                    CAST(COALESCE(-d.alias_group_id, d.id) AS BIGINT), a.source_name,
                    TRIM(p.first_name || ' ' || p.last_name), COALESCE(p.latest_season,'')
             FROM core_round r JOIN core_importedroundmetadata m ON m.round_id=r.id
             JOIN core_debateralias a
                 ON a.id IN (m.gov_1_alias_id,m.gov_2_alias_id,m.opp_1_alias_id,m.opp_2_alias_id)
             JOIN core_debater d ON d.id=a.debater_id
             JOIN core_debater p ON p.id=COALESCE((
                 SELECT l.id FROM core_debater l WHERE l.alias_group_id=d.alias_group_id
                 ORDER BY COALESCE(l.latest_season,'') DESC, l.id DESC LIMIT 1
             ), d.id)
             WHERE r.tournament_id=$1",
        )
        .bind(tournament)
        .fetch_all(conn)
        .await?;
        let mut speakers = Self::default();
        for (alias, id, person, typed, name, latest) in aliases {
            let key = normalized(&typed);
            // A tab entry can carry an outdated ID or another person's. The typed name is right if
            // it belongs to another debater whose profile is at least as recent as the linked one.
            let wrong_id = key != normalized(&name)
                && active.get(&key).is_some_and(|others| {
                    others
                        .iter()
                        .any(|(other, season)| *other != person && *season >= latest)
                });
            let shown = if name.is_empty() || wrong_id {
                typed.trim().to_owned()
            } else {
                name
            };
            speakers
                .by_typed_name
                .entry(key)
                .and_modify(|known| {
                    if known.as_ref() != Some(&shown) {
                        *known = None;
                    }
                })
                .or_insert_with(|| Some(shown.clone()));
            speakers.by_alias.insert(alias, (id, shown));
        }
        Ok(speakers)
    }

    /// Finished cards from Mit-Tab hold typed names. Replace those that stand for one person.
    fn apply(&self, mut cards: Value) -> Value {
        let replace = |value: &mut Value| {
            let shown = value
                .as_str()
                .and_then(|typed| self.by_typed_name.get(&normalized(typed)))
                .and_then(Option::as_deref);
            if let Some(shown) = shown {
                *value = json!(shown);
            }
        };
        for card in cards.as_array_mut().into_iter().flatten() {
            for speaker in card["speakers"].as_array_mut().into_iter().flatten() {
                replace(&mut speaker["name"]);
            }
            for round in card["rounds"].as_array_mut().into_iter().flatten() {
                for opponent in round["opponents"].as_array_mut().into_iter().flatten() {
                    replace(opponent);
                }
            }
        }
        cards
    }
}

async fn legacy(
    conn: &mut AnyConnection,
    tournament: i64,
    count: usize,
    names: &Speakers,
) -> Result<Value, ApiError> {
    let sql = format!(
        "SELECT CAST(r.id AS BIGINT) AS id, CAST(r.round_number AS BIGINT) AS number,
                CAST(r.victor AS BIGINT) AS victor, CAST(r.gov_id AS BIGINT) AS gov,
                CAST(r.opp_id AS BIGINT) AS opp, CAST(m.id AS BIGINT) AS metadata,
                CAST(m.gov_1_alias_id AS BIGINT) AS gov_1,
                CAST(m.gov_2_alias_id AS BIGINT) AS gov_2,
                CAST(m.opp_1_alias_id AS BIGINT) AS opp_1,
                CAST(m.opp_2_alias_id AS BIGINT) AS opp_2
         FROM core_round r LEFT JOIN core_importedroundmetadata m ON m.round_id=r.id
         WHERE {PRELIMS} ORDER BY r.round_number,r.id"
    );
    let rounds = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(tournament)
        .fetch_all(&mut *conn)
        .await?;
    let maximum = rounds
        .last()
        .map_or(Ok(0), |last| last.try_get::<i64, _>("number"))?;
    let count = count.max(usize::try_from(maximum).unwrap_or_default());
    if count > 1000 {
        return Err(ApiError::Serialization);
    }
    let mut cards = BTreeMap::<i64, Card>::new();
    let mut membership = HashMap::<i64, Names>::new();
    for round in rounds {
        let mut teams = Vec::new();
        for (team, first, second) in [("gov", "gov_1", "gov_2"), ("opp", "opp_1", "opp_2")] {
            let id: i64 = round.try_get(team)?;
            let aliases: Vec<_> = [
                round.try_get::<Option<i64>, _>(first)?,
                round.try_get::<Option<i64>, _>(second)?,
            ]
            .into_iter()
            .flatten()
            .collect();
            let mut speakers: Names = aliases
                .iter()
                .filter_map(|alias| names.by_alias.get(alias).cloned())
                .collect();
            if speakers.is_empty() {
                if let std::collections::hash_map::Entry::Vacant(entry) = membership.entry(id) {
                    let members = team_profile::members(conn, id, "").await?;
                    entry.insert(
                        members
                            .iter()
                            .filter_map(|person| {
                                Some((person["id"].as_i64()?, person["name"].as_str()?.to_owned()))
                            })
                            .collect(),
                    );
                }
                speakers = membership[&id].clone();
            }
            teams.push((id, speakers));
        }
        if teams.iter().any(|(_, people)| people.is_empty()) {
            continue;
        }
        let judges = match round.try_get::<Option<i64>, _>("metadata")? {
            Some(metadata) => sqlx::query_scalar::<_, String>(
                "SELECT original_name FROM core_importedroundjudge WHERE round_metadata_id=$1 ORDER BY id"
            ).bind(metadata).fetch_all(&mut *conn).await?.join(" - "),
            None => String::new(),
        };
        let scores = sqlx::query_as::<_, (i64, String, String)>(
            "SELECT CAST(debater_id AS BIGINT), CAST(speaks AS TEXT), CAST(ranks AS TEXT)
             FROM core_roundstats WHERE round_id=$1 AND speaks IS NOT NULL AND ranks IS NOT NULL
             ORDER BY id DESC",
        )
        .bind(round.try_get::<i64, _>("id")?)
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .filter_map(|(id, speaks, ranks)| Some((id, (speaks.parse().ok()?, ranks.parse().ok()?))))
        .collect::<HashMap<_, _>>();
        let victor: i64 = round.try_get("victor")?;
        let results = match victor {
            1 => ["W", "L"],
            2 => ["L", "W"],
            3 => ["WF", "LF"],
            4 => ["LF", "WF"],
            5 => ["AD", "AD"],
            6 => ["AW", "AW"],
            _ => ["", ""],
        };
        let index = usize::try_from(round.try_get::<i64, _>("number")? - 1)
            .map_err(|_| ApiError::Serialization)?;
        for (side, (team, people)) in teams.iter().enumerate() {
            let first = &people[0];
            let second = people.get(1).unwrap_or(first);
            let card = cards.entry(*team).or_insert_with(|| Card {
                speakers: [json!({"name":first.1}), json!({"name":second.1})],
                rounds: std::iter::repeat_with(Round::default).take(count).collect(),
                totals: [None; 3],
            });
            card.rounds[index] = Round {
                side: if victor == 7 { "BYE" } else { ["G", "O"][side] },
                result: results[side],
                opponents: if victor == 7 {
                    Vec::new()
                } else {
                    teams[1 - side]
                        .1
                        .iter()
                        .map(|(_, name)| name.clone())
                        .collect()
                },
                judges: judges.clone(),
                scores: [
                    scores.get(&first.0).copied(),
                    scores.get(&second.0).copied(),
                    None,
                ],
            };
        }
    }
    Ok(serde_json::to_value(
        cards.into_values().collect::<Vec<_>>(),
    )?)
}

async fn render_card_page(
    state: &AppState,
    user: &User,
    id: i64,
    uri: &axum::http::Uri,
) -> Result<String, ApiError> {
    let mut tx = team_profile::read_transaction(&state.pool).await?;
    let event = tournament_profile::tournament(&mut tx, id, "").await?;
    let data = source(&mut tx, id)
        .await?
        .ok_or(ApiError::NotFound("Tab cards not available"))?;
    let names = Speakers::load(&mut tx, id).await?;
    let archived = data.get("cards");
    let cards = match archived {
        Some(cards) => names.apply(cards.clone()),
        None => {
            let count = sqlx::query_scalar::<_, i64>(
                "SELECT CAST(num_rounds AS BIGINT) FROM core_tournament WHERE id=$1",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            let count = usize::try_from(count).unwrap_or_default();
            legacy(&mut tx, id, count, &names).await?
        }
    };
    if cards.as_array().is_none_or(Vec::is_empty) {
        return Err(ApiError::NotFound("Tab cards not available"));
    }
    tx.commit().await?;
    web::render(
        "tournaments/tab_cards.html",
        minijinja::context! {
            tournament => event, cards, legacy_cards => archived.is_none(),
            ..web::base_context(state, user, uri)
        },
    )
    .map_err(|_| ApiError::Serialization)
}

pub(crate) async fn page(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    OriginalUri(uri): OriginalUri,
    user: Option<Extension<User>>,
) -> Response {
    let Extension(user) = user.unwrap_or_default();
    match render_card_page(&state, &user, id, &uri).await {
        Ok(html) => Html(html).into_response(),
        Err(ApiError::NotFound(_)) => crate::routing::missing_route(&uri),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
