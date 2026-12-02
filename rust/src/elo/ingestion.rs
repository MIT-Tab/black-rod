use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::LazyLock,
};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use regex::Regex;
use serde_json::Value;
use sqlx::{AnyConnection, AssertSqlSafe, Row};
use unicode_normalization::UnicodeNormalization;

use super::rating::Debate;
use crate::{
    ApiError,
    round_contract::{metadata_elimination, metadata_ids, metadata_winner},
};

static NOVICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bnovice\b").unwrap());
static PRO_AM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bpro\s*ams?\b").unwrap());
static UNAFFILIATED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bunaffiliated\b").unwrap());

pub(super) fn season_year(value: &str) -> Option<i32> {
    let year = value.trim().split('-').next()?;
    year.bytes()
        .all(|digit| digit.is_ascii_digit())
        .then(|| year.parse().ok())
        .flatten()
}
pub(super) fn school(value: &str) -> String {
    let normalized = value
        .nfkd()
        .filter(char::is_ascii)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if UNAFFILIATED.is_match(&normalized) {
        "unaffiliated".to_owned()
    } else {
        normalized
    }
}

#[derive(Default)]
pub(super) struct People {
    pub(super) representatives: HashMap<i64, i64>,
    pub(super) profiles: HashMap<i64, Person>,
    pub(super) linked: HashMap<i64, Vec<i64>>,
    first: HashMap<i64, i32>,
}

pub(super) struct Person {
    pub(super) display: String,
    pub(super) school_id: Option<i64>,
    pub(super) school: String,
    pub(super) normalized_school: String,
    pub(super) first: Option<i32>,
    pub(super) latest: Option<i32>,
    pub(super) manual: String,
    pub(super) alias: Option<i64>,
}

impl People {
    pub(super) async fn load(conn: &mut AnyConnection) -> Result<Self, ApiError> {
        let mut lookup = Self::default();
        let mut groups = HashMap::new();
        let rows=sqlx::query("SELECT CAST(d.id AS BIGINT) AS id, CAST(d.alias_group_id AS BIGINT) AS alias_id,
            TRIM(d.first_name || ' ' || d.last_name) AS display, d.first_season,d.latest_season,d.elo_manual_opt,
            CAST(d.school_id AS BIGINT) AS school_id,COALESCE(s.name,'') AS school
            FROM core_debater d LEFT JOIN core_school s ON s.id=d.school_id ORDER BY d.id").fetch_all(conn).await?;
        for row in rows {
            let id = row.try_get("id")?;
            let alias = row.try_get::<Option<i64>, _>("alias_id")?;
            let rep = alias.map_or(id, |group| *groups.entry(group).or_insert(id));
            lookup.representatives.insert(id, rep);
            lookup.linked.entry(rep).or_default().push(id);
            let first = row
                .try_get::<Option<&str>, _>("first_season")?
                .and_then(season_year);
            let latest = row
                .try_get::<Option<&str>, _>("latest_season")?
                .and_then(season_year);
            if let Some(first) = first {
                let prior = lookup.first.entry(rep).or_insert(first);
                *prior = (*prior).min(first);
            }
            let name = row.try_get::<&str, _>("school")?.trim().to_owned();
            let normalized_school = school(&name);
            let manual = row
                .try_get::<Option<&str>, _>("elo_manual_opt")?
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            lookup.profiles.insert(
                id,
                Person {
                    display: row.try_get("display")?,
                    school_id: row.try_get("school_id")?,
                    school: name,
                    normalized_school,
                    first,
                    latest,
                    alias,
                    manual,
                },
            );
        }
        Ok(lookup)
    }
    pub(super) fn id(&self, id: i64) -> i64 {
        self.representatives.get(&id).copied().unwrap_or(id)
    }
    fn pro_am(&self, members: &[(i64, String)], season: &str) -> bool {
        let [left, right] = members else { return false };
        let Some(season) = season_year(season) else {
            return false;
        };
        (self.first.get(&left.0) == Some(&season)) != (self.first.get(&right.0) == Some(&season))
    }
}

type Roster = Vec<(i64, String)>;

async fn load_teams(
    conn: &mut AnyConnection,
    keys: &BTreeSet<i64>,
) -> Result<HashMap<i64, Roster>, ApiError> {
    let keys = keys.iter().copied().collect::<Vec<_>>();
    let mut teams = HashMap::<i64, Roster>::new();
    for ids in keys.chunks(200) {
        let args = (1..=ids.len())
            .map(|id| format!("${id}"))
            .collect::<Vec<_>>()
            .join(",");
        let statement = format!(
            "SELECT CAST(m.team_id AS BIGINT) AS team,CAST(m.debater_id AS BIGINT) AS person,
            TRIM(TRIM(d.first_name) || ' ' || TRIM(d.last_name)) AS name
            FROM core_team_debaters m JOIN core_debater d ON d.id=m.debater_id
            WHERE m.team_id IN ({args}) ORDER BY m.team_id,m.id"
        );
        let mut query = sqlx::query(AssertSqlSafe(statement));
        for &id in ids {
            query = query.bind(id);
        }
        for row in query.fetch_all(&mut *conn).await? {
            teams
                .entry(row.try_get("team")?)
                .or_default()
                .push((row.try_get("person")?, row.try_get("name")?));
        }
    }
    Ok(teams)
}

async fn scored_people(
    conn: &mut AnyConnection,
    ids: &BTreeSet<i64>,
    people: &People,
) -> Result<HashMap<i64, HashSet<i64>>, ApiError> {
    let ids = ids.iter().copied().collect::<Vec<_>>();
    let mut scores = HashMap::<i64, HashSet<i64>>::new();
    for ids in ids.chunks(220) {
        let args = (1..=ids.len())
            .map(|id| format!("${id}"))
            .collect::<Vec<_>>()
            .join(",");
        let statement=format!("SELECT DISTINCT CAST(round_id AS BIGINT) AS round,CAST(debater_id AS BIGINT) AS debater
            FROM core_roundstats WHERE round_id IN ({args}) AND speaks IS NOT NULL");
        let mut query = sqlx::query(AssertSqlSafe(statement));
        for &id in ids {
            query = query.bind(id);
        }
        for row in query.fetch_all(&mut *conn).await? {
            scores
                .entry(row.try_get("round")?)
                .or_default()
                .insert(people.id(row.try_get("debater")?));
        }
    }
    Ok(scores)
}

fn value_text(value: &Value) -> String {
    crate::tournament_import::text(value).trim().to_owned()
}

fn season_allowed(allowed: &BTreeSet<String>, season: &str) -> bool {
    allowed.is_empty() || allowed.contains(season)
}

fn timestamp(value: &str, fallback: NaiveDate) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|value| value.with_timezone(&Utc))
        .or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|value| value.and_utc())
        })
        .or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f")
                .ok()
                .map(|value| value.and_utc())
        })
        .unwrap_or_else(|| fallback.and_hms_opt(12, 0, 0).unwrap().and_utc())
}

struct RawDebate {
    id: i64,
    tournament: i64,
    name: String,
    date: NaiveDate,
    season: String,
    round: i64,
    stage: String,
    label: String,
    victor: i64,
    origin: String,
    metadata: Value,
    ts: [i64; 2],
    aliases: [Roster; 2],
}

impl RawDebate {
    fn metadata_roster(&self, side: usize) -> Roster {
        let ids = metadata_ids(
            &self.metadata,
            if side == 0 {
                "team_a_ids"
            } else {
                "team_b_ids"
            },
        )
        .unwrap_or_default();
        let names = self.metadata[if side == 0 {
            "team_a_names"
        } else {
            "team_b_names"
        }]
        .as_array();
        ids.into_iter()
            .enumerate()
            .map(|(index, id)| {
                (
                    id,
                    names
                        .and_then(|rows| rows.get(index))
                        .map(value_text)
                        .unwrap_or_default(),
                )
            })
            .collect()
    }
    fn contract(&self) -> bool {
        self.aliases.iter().all(|rows| !rows.is_empty())
            || [0, 1].into_iter().all(|side| {
                metadata_ids(
                    &self.metadata,
                    if side == 0 {
                        "team_a_ids"
                    } else {
                        "team_b_ids"
                    },
                )
                .is_some_and(|ids| !ids.is_empty())
            })
    }
    fn roster(
        &self,
        side: usize,
        people: &People,
        teams: &HashMap<i64, Roster>,
        scored: Option<&HashSet<i64>>,
    ) -> Roster {
        let mut roster = if !self.aliases[side].is_empty() {
            self.aliases[side].clone()
        } else {
            self.metadata_roster(side)
        };
        if roster.is_empty() {
            roster = teams.get(&self.ts[side]).cloned().unwrap_or_default();
        }
        let mut result = Roster::new();
        for (id, name) in roster {
            let id = if id > 0 { people.id(id) } else { id };
            if let Some((_, previous)) = result.iter_mut().find(|(other, _)| *other == id) {
                if previous.is_empty() && !name.is_empty() {
                    *previous = name;
                }
            } else {
                result.push((id, name));
            }
        }
        if result.len() >= 2
            && let Some(scored) = scored
        {
            let matching = result
                .iter()
                .filter(|(id, _)| *id > 0 && scored.contains(id))
                .collect::<Vec<_>>();
            if let [person] = matching.as_slice() {
                return vec![(*person).clone()];
            }
        }
        result
    }
}

type ForumMatch = (String, String, [Vec<i64>; 2], usize);

fn forum_key(debate: &Debate, label: &str) -> ForumMatch {
    let mut names = debate.teams.each_ref().map(|team| {
        let mut people = team.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        people.sort_unstable();
        people
    });
    names.sort();
    (
        debate.tournament_key.clone(),
        label.to_owned(),
        names,
        debate.winner,
    )
}

pub(super) struct Ingested {
    pub(super) tournaments: usize,
    pub(super) debates: Vec<Debate>,
}

pub(super) async fn ingest(
    conn: &mut AnyConnection,
    people: &People,
    allowed: &BTreeSet<String>,
    include_novice: bool,
) -> Result<Ingested, ApiError> {
    let rows=sqlx::query("SELECT CAST(r.id AS BIGINT) AS id,CAST(t.id AS BIGINT) AS tournament_id, t.name, t.short_name, t.manual_name,
        CAST(t.date AS TEXT) AS date,t.season,CAST(t.qual_type AS BIGINT) AS type,
        CAST(r.round_number AS BIGINT) AS number,r.stage,r.round_label,CAST(r.victor AS BIGINT) AS victor,
        r.import_origin,CAST(r.metadata AS TEXT) AS metadata,
        CAST(r.gov_id AS BIGINT) AS gov_id,CAST(r.opp_id AS BIGINT) AS opp_id,
        CAST(g1.debater_id AS BIGINT) AS gov_1,g1.source_name AS gov_name_1,
        CAST(g2.debater_id AS BIGINT) AS gov_2,g2.source_name AS gov_name_2,
        CAST(o1.debater_id AS BIGINT) AS opp_1,o1.source_name AS opp_name_1,
        CAST(o2.debater_id AS BIGINT) AS opp_2,o2.source_name AS opp_name_2,
        (SELECT src.import_type FROM core_importedroundmetadata_sources ms JOIN core_tournamentimport src ON src.id=ms.tournamentimport_id
            WHERE ms.importedroundmetadata_id=m.id ORDER BY src.id LIMIT 1) AS source
        FROM core_round r JOIN core_tournament t ON t.id=r.tournament_id
        LEFT JOIN core_importedroundmetadata m ON m.round_id=r.id
        LEFT JOIN core_debateralias g1 ON g1.id=m.gov_1_alias_id LEFT JOIN core_debateralias g2 ON g2.id=m.gov_2_alias_id
        LEFT JOIN core_debateralias o1 ON o1.id=m.opp_1_alias_id LEFT JOIN core_debateralias o2 ON o2.id=m.opp_2_alias_id
        WHERE t.qual_type NOT IN (7,13) AND (t.qual_type <> 9 OR $1)
        ORDER BY t.date,t.id,r.round_number,r.id")
        .bind(include_novice).fetch_all(&mut *conn).await?;
    let mut raw = Vec::new();
    let mut team_ids = BTreeSet::new();
    let mut manual_rounds = BTreeSet::new();
    let mut tournament_ids = BTreeSet::new();
    for row in rows {
        let season = row.try_get::<&str, _>("season")?.trim().to_owned();
        if !season_allowed(allowed, &season) {
            continue;
        }
        let mut ignored = false;
        for column in ["name", "short_name", "manual_name"] {
            let name = row.try_get::<&str, _>(column)?;
            if PRO_AM.is_match(name) || (!include_novice && NOVICE.is_match(name)) {
                ignored = true;
                break;
            }
        }
        if ignored {
            continue;
        }
        let id = row.try_get("id")?;
        let date = NaiveDate::parse_from_str(row.try_get("date")?, "%Y-%m-%d")
            .map_err(|_| ApiError::InvalidStoredDate)?;
        let tournament = row.try_get("tournament_id")?;
        tournament_ids.insert(tournament);
        let mut aliases = [Roster::new(), Roster::new()];
        for (side, fields) in [
            [("gov_1", "gov_name_1"), ("gov_2", "gov_name_2")],
            [("opp_1", "opp_name_1"), ("opp_2", "opp_name_2")],
        ]
        .into_iter()
        .enumerate()
        {
            for (id, name) in fields {
                if let Some(id) = row.try_get::<Option<i64>, _>(id)? {
                    aliases[side].push((
                        id,
                        row.try_get::<Option<&str>, _>(name)?
                            .unwrap_or_default()
                            .trim()
                            .to_owned(),
                    ));
                }
            }
        }
        let origin = match row.try_get::<Option<String>, _>("source")? {
            Some(source) if source.trim().is_empty() => "round".to_owned(),
            Some(source) => source,
            None => row.try_get("import_origin")?,
        };
        let ts = [row.try_get("gov_id")?, row.try_get("opp_id")?];
        team_ids.extend(ts);
        let candidate = RawDebate {
            id,
            tournament,
            name: row.try_get("name")?,
            date,
            season,
            round: row.try_get("number")?,
            stage: row.try_get("stage")?,
            label: row.try_get("round_label")?,
            victor: row.try_get("victor")?,
            origin,
            metadata: serde_json::from_str(row.try_get("metadata")?)?,
            ts,
            aliases,
        };
        if !candidate.contract() {
            manual_rounds.insert(id);
        }
        raw.push(candidate);
    }
    let teams = load_teams(conn, &team_ids).await?;
    let scored = scored_people(conn, &manual_rounds, people).await?;
    let mut debates = Vec::new();
    let mut seen = HashSet::new();
    for row in raw {
        if matches!(row.victor, 3..=7) {
            continue;
        }
        let Some(winner) = metadata_winner(&row.metadata, row.victor) else {
            continue;
        };
        let participants = [
            row.roster(0, people, &teams, scored.get(&row.id)),
            row.roster(1, people, &teams, scored.get(&row.id)),
        ];
        if participants.iter().any(Vec::is_empty) {
            continue;
        }
        let metadata = &row.metadata;
        let elimination = metadata_elimination(metadata, &row.stage);
        let order = metadata_ids(metadata, "sort_key")
            .and_then(|values| values.try_into().ok())
            .unwrap_or([i64::from(elimination), row.round, row.id]);
        let name = value_text(&metadata["tournament_key"]);
        let tournament_key = if name.is_empty() {
            format!("{}:{}:{}", row.tournament, row.season, row.name)
        } else {
            name
        };
        let meta_label = value_text(&metadata["round_label"]);
        let label = if !meta_label.is_empty() {
            meta_label
        } else if !row.label.trim().is_empty() {
            row.label.trim().to_owned()
        } else {
            format!("{}{}", if elimination { "E" } else { "P" }, row.round)
        };
        let pro_am = crate::tournament_import::truthy(&metadata["is_proam_partnership"])
            || participants
                .iter()
                .any(|team| people.pro_am(team, &row.season));
        let debate = Debate {
            timestamp: timestamp(&value_text(&metadata["timestamp"]), row.date),
            season: row.season,
            order,
            tournament_key,
            elimination,
            winner,
            teams: participants,
            pro_am,
        };
        if row.origin.trim() == "forum" && !seen.insert(forum_key(&debate, &label)) {
            continue;
        }
        debates.push(debate);
    }
    debates.sort_by(|left, right| {
        (left.timestamp, left.order, &left.tournament_key).cmp(&(
            right.timestamp,
            right.order,
            &right.tournament_key,
        ))
    });
    Ok(Ingested {
        tournaments: tournament_ids.len(),
        debates,
    })
}

pub(super) async fn fingerprint(
    conn: &mut AnyConnection,
    people: &People,
) -> Result<String, ApiError> {
    use ring::digest::{Context, SHA256};
    let mut state = Context::new(&SHA256);
    for table in [
        "core_round",
        "core_roundstats",
        "core_qual",
        "core_agentchangeset",
    ] {
        let sql = format!(
            "SELECT COUNT(*) AS count,CAST(COALESCE(MAX(id),0) AS BIGINT) AS last FROM {table}"
        );
        let row = sqlx::query(AssertSqlSafe(sql))
            .fetch_one(&mut *conn)
            .await?;
        state.update(&row.try_get::<i64, _>("count")?.to_be_bytes());
        state.update(&row.try_get::<i64, _>("last")?.to_be_bytes());
    }
    let identities = people.profiles.iter().collect::<BTreeMap<_, _>>();
    for (&id, person) in identities {
        state.update(&id.to_be_bytes());
        state.update(&person.alias.unwrap_or_default().to_be_bytes());
        state.update(person.manual.as_bytes());
        state.update(&[0]);
    }
    Ok(hex::encode(state.finish()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sqlx::AnyPool;

    use super::*;
    use crate::{
        AppState,
        elo::{
            Compute, cache_signatures, compute, invalidate, profiles, rating, result, save, version,
        },
    };

    async fn round_fixtures() -> AnyPool {
        sqlx::any::install_default_drivers();
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::migrations::migrate(&pool).await.unwrap();
        sqlx::raw_sql(
            r#"INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
            VALUES (1,'ELO University','EU',TRUE,FALSE,FALSE);
            INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Alex'),(2,'Blair');
            INSERT INTO core_debater (id,first_name,last_name,status,first_season,latest_season,
                alias_group_id,dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
            VALUES (1,'Alex','Rookie',1,'2025','2025',1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (2,'Alex','Transfer',1,'2025','2025',1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (3,'Blair','Veteran',1,'2024','2024',2,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (4,'Blair','Transfer',1,'2025','2025',2,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (5,'Cameron','Speaker',1,'2023','2025',NULL,FALSE,FALSE,'[]',FALSE,'',FALSE),
                   (6,'Drew','Speaker',1,'2023','2025',NULL,FALSE,FALSE,'[]',FALSE,'',FALSE);
            UPDATE core_debater SET school_id=1;
            INSERT INTO core_team (id,name,short_name,synthetic) VALUES
                (1,'Government','',FALSE),(2,'Opposition','',FALSE);
            INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,2),(1,4),(2,5),(2,6);
            INSERT INTO core_tournament (id,name,short_name,manual_name,season,date,num_rounds,num_teams,
                num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,
                qual_type,autoqual_bar,name_suffix,online_qual_points)
            VALUES (1,'ELO Open','','ELO Open','2025','2025-10-01',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,0,0,0,FALSE),
                   (2,'Newcomer Cup','','Newcomer Cup','2025','2025-10-08',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,9,0,0,FALSE),
                   (3,'Prior Open','','Prior Open','2024','2024-10-01',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,0,0,0,FALSE),
                   (4,'Invitational','','Invitational (Novice)','2025','2025-10-15',5,16,0,32,0,FALSE,FALSE,FALSE,FALSE,0,0,0,FALSE);
            INSERT INTO core_round (id,round_number,victor,gov_id,opp_id,tournament_id,
                import_key,import_origin,metadata,round_label,stage)
            VALUES (1,1,1,1,2,1,'','','{}','P1','prelim'),
                   (2,2,2,1,2,1,'','file_backup','{}','E2','outround'),
                   (3,3,2,1,2,1,'','file_backup','{}','E2','outround'),
                   (4,4,3,1,2,1,'','','{"winner":"a"}','Forfeit','prelim'),
                   (5,5,7,1,2,1,'','','{"winner":"a"}','Bye','prelim'),
                   (6,1,1,1,2,2,'','','{}','P1','prelim'),
                   (7,1,1,1,2,3,'','','{}','P1','prelim'),
                   (8,1,1,1,2,4,'','','{}','P1','prelim');
            INSERT INTO core_roundstats (round_id,debater_id,speaks,ranks,metadata,score_index,source_status,stage)
            VALUES (1,2,28,1,'{}',0,'','prelim'),(1,5,27,2,'{}',0,'','prelim');
            INSERT INTO core_debateralias (id,debater_id,source_name,normalized_name,created_at,updated_at)
            VALUES (1,2,'Alex Imported','alex imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP),
                   (2,4,'Blair Imported','blair imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP),
                   (3,5,'Cameron Imported','cameron imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP),
                   (4,6,'Drew Imported','drew imported',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP);
            INSERT INTO core_importedroundmetadata (id,round_id,gov_1_alias_id,gov_2_alias_id,
                opp_1_alias_id,opp_2_alias_id,raw_result_code,raw_outcome_text)
            VALUES (1,2,1,2,3,4,'',''),(2,3,1,2,3,4,'','');
            INSERT INTO core_tournamentimport (id,tournament_id,import_type,original_file_name,source_hash,imported_at)
            VALUES (1,1,'forum','runtime-source.json','',CURRENT_TIMESTAMP);
            INSERT INTO core_importedroundmetadata_sources (importedroundmetadata_id,tournamentimport_id)
            VALUES (1,1),(2,1);"#,
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    const RATING_SETTINGS: rating::Settings = rating::Settings {
        start: 1500.0,
        k_max: 40.0,
        k_min: 10.0,
        decay: 75.0,
        win_share: 0.5,
        loss_share: 0.5,
        exclude_proam: false,
    };

    #[tokio::test]
    async fn round_ingestion_respects_linked_speakers_import_sources_and_rated_outcomes() {
        let pool = round_fixtures().await;
        let mut conn = pool.acquire().await.unwrap();
        let people = People::load(&mut conn).await.unwrap();
        let rounds = ingest(
            &mut conn,
            &people,
            &BTreeSet::from(["2025".to_owned()]),
            false,
        )
        .await
        .unwrap();
        let [prelim, outround] = rounds.debates.as_slice() else {
            panic!("expected one rated preliminary round and one imported elimination round");
        };
        assert_eq!(rounds.tournaments, 1);
        assert!(!prelim.elimination && !prelim.pro_am);
        assert_eq!(prelim.winner, 0);
        assert_eq!(
            prelim.teams,
            [
                vec![(1, "Alex Transfer".into())],
                vec![(5, "Cameron Speaker".into())]
            ]
        );
        assert!(outround.elimination && outround.pro_am);
        assert_eq!(outround.winner, 1);
        assert_eq!(
            outround.teams,
            [
                vec![(1, "Alex Imported".into()), (3, "Blair Imported".into())],
                vec![(5, "Cameron Imported".into()), (6, "Drew Imported".into())],
            ]
        );

        let all = rating::compute(rounds.tournaments, &rounds.debates, RATING_SETTINGS);
        let appearances: BTreeMap<_, _> = all
            .players
            .iter()
            .map(|(id, player)| (*id, (player.current.rounds, player.current.out)))
            .collect();
        assert_eq!(
            appearances,
            BTreeMap::from([(1, (2, 1)), (3, (1, 1)), (5, (2, 1)), (6, (1, 1))])
        );
        let without_proam = rating::compute(
            rounds.tournaments,
            &rounds.debates,
            rating::Settings {
                exclude_proam: true,
                ..RATING_SETTINGS
            },
        );
        assert_eq!(
            (
                without_proam.prelims,
                without_proam.outrounds,
                without_proam.excluded
            ),
            (1, 0, 1)
        );
        let ratings: Vec<_> = without_proam
            .players
            .iter()
            .map(|(id, player)| (*id, player.current.elo))
            .collect();
        assert_eq!(ratings, [(1, 1520.0), (5, 1480.0)]);
    }

    #[tokio::test]
    async fn ingestion_includes_novice_type_and_named_events_when_requested() {
        let pool = round_fixtures().await;
        let mut conn = pool.acquire().await.unwrap();
        let people = People::load(&mut conn).await.unwrap();
        let seasons = BTreeSet::from(["2025".to_owned()]);
        let open = ingest(&mut conn, &people, &seasons, false).await.unwrap();
        assert_eq!(open.tournaments, 1);
        assert_eq!(open.debates.len(), 2);
        let with_novice = ingest(&mut conn, &people, &seasons, true).await.unwrap();
        assert_eq!(with_novice.tournaments, 3);
        let tournaments: Vec<_> = with_novice
            .debates
            .iter()
            .map(|debate| debate.tournament_key.as_str())
            .collect();
        assert_eq!(
            tournaments,
            [
                "1:2025:ELO Open",
                "1:2025:ELO Open",
                "2:2025:Newcomer Cup",
                "4:2025:Invitational"
            ]
        );
    }

    #[tokio::test]
    async fn runtime_cache_reuses_the_appropriate_layer_when_filters_change() {
        let state = AppState::new(round_fixtures().await, 2025);
        let config = Compute {
            seasons: (2025, 2025),
            rating: RATING_SETTINGS,
        };
        let display = profiles::Settings {
            active: (2025, 2025),
            min_rounds: 1,
            min_out: 0,
            exclude_dino: false,
        };
        let generation = version(&state).await;
        let base = compute(&state, generation, config, display)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(base.ranking_rows.len(), 4);
        let (input_key, input) = state.elo.ingestion.iter().next().unwrap();
        let (rating_key, original_ratings) = state.elo.ratings.iter().next().unwrap();

        let repeated = compute(&state, generation, config, display)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::to_value(repeated).unwrap(),
            serde_json::to_value(&base).unwrap()
        );
        let display_change = compute(
            &state,
            generation,
            config,
            profiles::Settings {
                min_rounds: 2,
                ..display
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(display_change.ranking_rows.len(), 2);
        assert_eq!(state.elo.ratings.iter().count(), 1);
        assert!(Arc::ptr_eq(
            &state.elo.ratings.get(&*rating_key).await.unwrap(),
            &original_ratings
        ));

        let adjusted = Compute {
            rating: rating::Settings {
                start: 1600.0,
                ..config.rating
            },
            ..config
        };
        let rating_change = compute(&state, generation, adjusted, display)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rating_change.ranking_rows.len(), base.ranking_rows.len());
        let before = serde_json::to_value(base).unwrap();
        let after = serde_json::to_value(rating_change).unwrap();
        let highest = |result: &Value| result["ranking_rows"][0]["elo"].as_f64().unwrap();
        assert!((highest(&after) - highest(&before) - 100.0).abs() < 1e-9);
        assert_eq!(state.elo.ratings.iter().count(), 2);
        assert_eq!(state.elo.ingestion.iter().count(), 1);
        assert!(Arc::ptr_eq(
            &state.elo.ingestion.get(&*input_key).await.unwrap(),
            &input
        ));

        let newer = invalidate(&state).await;
        assert!(newer > generation);
        assert!(state.elo.ingestion.get(&*input_key).await.is_none());
        assert!(state.elo.ratings.get(&*rating_key).await.is_none());
        let rebuilt = compute(&state, newer, config, display)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(serde_json::to_value(rebuilt).unwrap(), before);
    }

    #[tokio::test]
    async fn dashboard_cache_round_trips_only_matching_user_settings_and_namespace() {
        let pool = round_fixtures().await;
        let shared = std::env::var("BLACK_ROD_TEST_MEMCACHED_ADDR")
            .ok()
            .map(|address| address.parse::<std::net::SocketAddr>().unwrap());
        for shared in [None].into_iter().chain(shared.map(Some)) {
            let mut writer = AppState::new(pool.clone(), 2025);
            let mut reader = writer.clone();
            if let Some(address) = shared {
                assert!(address.ip().is_loopback());
                let cache = crate::cache::Memcached::for_loopback_test(address);
                writer.memcached = Some(cache.clone());
                reader = AppState::new(pool.clone(), 2025);
                reader.memcached = Some(cache);
            }
            let generation = version(&writer)
                .await
                .expect("read the writer's ELO cache namespace");
            assert_eq!(version(&reader).await, Some(generation));
            let config = Compute {
                seasons: (2025, 2025),
                rating: RATING_SETTINGS,
            };
            let display = profiles::Settings {
                active: (2025, 2025),
                min_rounds: 1,
                min_out: 0,
                exclude_dino: false,
            };
            let computed = Arc::new(
                compute(&writer, Some(generation), config, display)
                    .await
                    .unwrap()
                    .unwrap(),
            );
            let expected = serde_json::to_value(computed.as_ref()).unwrap();
            assert_eq!(expected["ranking_rows"].as_array().unwrap().len(), 4);

            let latest = |generation: u64, user: u64| {
                format!(":1:elo_dashboard_state:v{generation}:user:{user}")
            };
            let settings = |latest: &str, compute: &str, display: &str| {
                format!("{latest}:compute:{compute}:display:{display}")
            };
            let (compute_key, display_key) = cache_signatures(config, display);
            let first = latest(generation, 77);
            let matched = settings(&first, &compute_key, &display_key);
            save(
                &writer,
                first.clone(),
                matched.clone(),
                (&compute_key, &display_key),
                computed,
            )
            .await;
            for key in [&first, &matched] {
                let cached = result(&reader, Some(key)).await.unwrap();
                assert_eq!(serde_json::to_value(cached.as_ref()).unwrap(), expected);
            }

            let (_, different_display) = cache_signatures(
                config,
                profiles::Settings {
                    min_rounds: 2,
                    ..display
                },
            );
            let (different_compute, _) = cache_signatures(
                Compute {
                    rating: rating::Settings {
                        start: 1600.0,
                        ..config.rating
                    },
                    ..config
                },
                display,
            );
            for key in [
                latest(generation, 88),
                settings(&first, &compute_key, &different_display),
                settings(&first, &different_compute, &display_key),
            ] {
                assert!(result(&reader, Some(&key)).await.is_none(), "{key}");
            }
            let newer = invalidate(&writer).await.unwrap();
            assert!(newer > generation);
            assert_eq!(version(&reader).await, Some(newer));
            assert!(result(&reader, Some(&latest(newer, 77))).await.is_none());
        }
    }
}
