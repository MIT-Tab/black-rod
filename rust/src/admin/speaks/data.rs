use std::collections::{BTreeMap, BTreeSet, HashMap};

use rust_decimal::Decimal;
use serde_json::Value;
use sqlx::AnyConnection;

use crate::{
    ApiError, bulk,
    round_contract::{metadata_elimination, metadata_ids, metadata_winner},
};

pub(super) type Partnership = [i64; 2];

#[derive(Default)]
pub(super) struct Identities {
    canonical: HashMap<i64, i64>,
    first_seasons: BTreeMap<String, BTreeSet<i64>>,
}

impl Identities {
    pub(super) async fn load(conn: &mut AnyConnection) -> Result<Self, ApiError> {
        let mut rows: Vec<(i64, Option<i64>, Option<String>)> = bulk::json_rows(
            conn,
            "SELECT COALESCE(json_group_array(json_array(CAST(id AS BIGINT), CAST(alias_group_id AS BIGINT), first_season)), '[]') FROM core_debater",
            "SELECT CAST(COALESCE(json_agg(json_build_array(CAST(id AS BIGINT), CAST(alias_group_id AS BIGINT), first_season)), '[]'::json) AS TEXT) FROM core_debater",
        )
        .await?;
        rows.sort_unstable_by_key(|row| row.0);
        let mut lookup = Self::default();
        lookup.canonical.reserve(rows.len());
        let mut aliases = HashMap::new();
        let mut seasons = HashMap::<i64, String>::new();
        for (id, group, first_season) in rows {
            let canonical = group.map_or(id, |group| *aliases.entry(group).or_insert(id));
            lookup.canonical.insert(id, canonical);
            if let Some(season) = first_season.filter(|season| !season.is_empty()) {
                let first = seasons.entry(canonical).or_insert_with(|| season.clone());
                if season < *first {
                    *first = season;
                }
            }
        }
        for (speaker, season) in seasons {
            lookup
                .first_seasons
                .entry(season)
                .or_default()
                .insert(speaker);
        }
        Ok(lookup)
    }

    fn id(&self, id: i64) -> i64 {
        self.canonical.get(&id).copied().unwrap_or(id)
    }

    pub(super) fn novices(&self, season: &str) -> BTreeSet<i64> {
        self.first_seasons.get(season).cloned().unwrap_or_default()
    }
}

pub(super) struct Debate {
    pub(super) number: i64,
    pub(super) elimination: bool,
    pub(super) novice: bool,
    pub(super) partnerships: [Option<Partnership>; 2],
    pub(super) victor: i64,
    pub(super) winner: Option<usize>,
    pub(super) scores: HashMap<i64, Ballots>,
}

#[derive(Default)]
pub(super) struct Ballots {
    speaks: Decimal,
    ranks: Decimal,
    speak_count: i64,
    rank_count: i64,
}

impl Ballots {
    pub(super) fn averages(&self) -> (Option<Decimal>, Option<Decimal>) {
        (
            (self.speak_count != 0).then(|| self.speaks / Decimal::from(self.speak_count)),
            (self.rank_count != 0).then(|| self.ranks / Decimal::from(self.rank_count)),
        )
    }

    fn push(&mut self, speaks: Option<&str>, ranks: Option<&str>) -> Result<(), ApiError> {
        if let Some(speaks) = speaks {
            self.speaks += speaks
                .parse::<Decimal>()
                .map_err(|_| ApiError::Serialization)?;
            self.speak_count += 1;
        }
        if let Some(ranks) = ranks {
            self.ranks += ranks
                .parse::<Decimal>()
                .map_err(|_| ApiError::Serialization)?;
            self.rank_count += 1;
        }
        Ok(())
    }
}

pub(super) struct Award {
    pub(super) speaker: i64,
    pub(super) novice: bool,
    pub(super) place: i64,
}

pub(super) struct Tournament {
    pub(super) id: i64,
    pub(super) rounds: i64,
    pub(super) novice: bool,
    pub(super) debates: BTreeMap<i64, Debate>,
    pub(super) breaks: [BTreeSet<Partnership>; 2],
    pub(super) awards: Vec<Award>,
}

fn partnership(left: i64, right: i64) -> Option<Partnership> {
    (left != right).then(|| [left.min(right), left.max(right)])
}

fn team(people: &[i64]) -> Option<Partnership> {
    match people {
        [a, b] => partnership(*a, *b),
        _ => None,
    }
}

pub(super) async fn all_seasons(
    conn: &mut AnyConnection,
) -> Result<(Identities, Vec<(String, BTreeMap<i64, Tournament>)>), ApiError> {
    let raw_tournaments: Vec<(i64, String, i64, i64)> = bulk::json_rows(
        conn,
        "SELECT COALESCE(json_group_array(json_array(CAST(id AS BIGINT), season, CAST(num_rounds AS BIGINT), CAST(qual_type AS BIGINT))), '[]')
         FROM core_tournament WHERE id IN (SELECT DISTINCT tournament_id FROM core_round)",
        "SELECT CAST(COALESCE(json_agg(json_build_array(CAST(id AS BIGINT), season, CAST(num_rounds AS BIGINT), CAST(qual_type AS BIGINT))), '[]'::json) AS TEXT)
         FROM core_tournament WHERE id IN (SELECT DISTINCT tournament_id FROM core_round)",
    )
    .await?;
    if raw_tournaments.is_empty() {
        return Ok((Identities::default(), Vec::new()));
    }
    let identities = Identities::load(conn).await?;
    let mut by_season: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut tournaments: HashMap<i64, Tournament> = HashMap::with_capacity(raw_tournaments.len());
    for (id, season, rounds, qual_type) in raw_tournaments {
        by_season.entry(season).or_default().push(id);
        tournaments.insert(
            id,
            Tournament {
                id,
                rounds,
                novice: qual_type == 9,
                debates: BTreeMap::new(),
                breaks: Default::default(),
                awards: Vec::new(),
            },
        );
    }
    let mut members: HashMap<i64, Vec<i64>> = HashMap::with_capacity(512);
    bulk::int_pairs(
        conn,
        "WITH active_teams AS (
            SELECT gov_id AS id FROM core_round
            UNION SELECT opp_id FROM core_round
            UNION SELECT r.team_id FROM core_teamresult r
                  WHERE r.place > 0 AND r.tournament_id IN (SELECT DISTINCT tournament_id FROM core_round)
        )
        SELECT COALESCE(group_concat(m.team_id || ',' || m.debater_id, ';'), '')
        FROM core_team_debaters m JOIN active_teams a ON a.id = m.team_id",
        "WITH active_teams AS (
            SELECT gov_id AS id FROM core_round
            UNION SELECT opp_id FROM core_round
            UNION SELECT r.team_id FROM core_teamresult r
                  WHERE r.place > 0 AND r.tournament_id IN (SELECT DISTINCT tournament_id FROM core_round)
        )
        SELECT COALESCE(string_agg(CAST(m.team_id AS TEXT) || ',' || CAST(m.debater_id AS TEXT), ';'), '')
        FROM core_team_debaters m JOIN active_teams a ON a.id = m.team_id",
        |team_id, debater_id| {
            members
                .entry(team_id)
                .or_default()
                .push(identities.id(debater_id));
        },
    )
    .await?;
    for people in members.values_mut() {
        if people.len() > 1 {
            people.sort_unstable();
            people.dedup();
        }
    }

    type RawRound = (
        i64,
        i64,
        i64,
        String,
        Option<String>,
        i64,
        String,
        i64,
        i64,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
    );
    let raw_rounds: Vec<RawRound> = bulk::json_rows(
        conn,
        "SELECT COALESCE(json_group_array(json_array(
            CAST(r.id AS BIGINT), CAST(r.tournament_id AS BIGINT), CAST(r.round_number AS BIGINT),
            r.stage, r.division, CAST(r.victor AS BIGINT), CAST(r.metadata AS TEXT),
            CAST(r.gov_id AS BIGINT), CAST(r.opp_id AS BIGINT),
            CAST(g1.debater_id AS BIGINT), CAST(g2.debater_id AS BIGINT),
            CAST(o1.debater_id AS BIGINT), CAST(o2.debater_id AS BIGINT)
        )), '[]')
        FROM core_round r
        LEFT JOIN core_importedroundmetadata m ON m.round_id=r.id
        LEFT JOIN core_debateralias g1 ON g1.id=m.gov_1_alias_id
        LEFT JOIN core_debateralias g2 ON g2.id=m.gov_2_alias_id
        LEFT JOIN core_debateralias o1 ON o1.id=m.opp_1_alias_id
        LEFT JOIN core_debateralias o2 ON o2.id=m.opp_2_alias_id",
        "SELECT CAST(COALESCE(json_agg(json_build_array(
            CAST(r.id AS BIGINT), CAST(r.tournament_id AS BIGINT), CAST(r.round_number AS BIGINT),
            r.stage, r.division, CAST(r.victor AS BIGINT), CAST(r.metadata AS TEXT),
            CAST(r.gov_id AS BIGINT), CAST(r.opp_id AS BIGINT),
            CAST(g1.debater_id AS BIGINT), CAST(g2.debater_id AS BIGINT),
            CAST(o1.debater_id AS BIGINT), CAST(o2.debater_id AS BIGINT)
        )), '[]'::json) AS TEXT)
        FROM core_round r
        LEFT JOIN core_importedroundmetadata m ON m.round_id=r.id
        LEFT JOIN core_debateralias g1 ON g1.id=m.gov_1_alias_id
        LEFT JOIN core_debateralias g2 ON g2.id=m.gov_2_alias_id
        LEFT JOIN core_debateralias o1 ON o1.id=m.opp_1_alias_id
        LEFT JOIN core_debateralias o2 ON o2.id=m.opp_2_alias_id",
    )
    .await?;
    for (
        round_id,
        tournament_id,
        number,
        stage,
        division,
        victor,
        raw_metadata,
        gov_id,
        opp_id,
        gov_one,
        gov_two,
        opp_one,
        opp_two,
    ) in raw_rounds
    {
        let Some(tournament) = tournaments.get_mut(&tournament_id) else {
            continue;
        };
        let parsed_metadata: Option<Value> = if raw_metadata == "{}" {
            None
        } else {
            Some(serde_json::from_str(&raw_metadata)?)
        };
        let side =
            |a: Option<i64>, b: Option<i64>, field: &str, team_id: i64| -> Option<Partnership> {
                if let Some((a, b)) = a.zip(b) {
                    return partnership(identities.id(a), identities.id(b));
                }
                if let Some(metadata) = parsed_metadata.as_ref()
                    && let Some(ids) = metadata_ids(metadata, field)
                    && let [a, b] = ids.as_slice()
                {
                    return partnership(identities.id(*a), identities.id(*b));
                }
                members.get(&team_id).and_then(|people| team(people))
            };
        let elimination = match parsed_metadata.as_ref() {
            Some(metadata) => metadata_elimination(metadata, &stage),
            None => matches!(
                stage.trim().to_ascii_lowercase().as_str(),
                "outround" | "elim"
            ),
        };
        let winner = match parsed_metadata.as_ref() {
            Some(metadata) => metadata_winner(metadata, victor),
            None => match victor {
                1 | 3 => Some(0),
                2 | 4 => Some(1),
                _ => None,
            },
        };
        tournament.debates.insert(
            round_id,
            Debate {
                number,
                elimination,
                novice: division.as_deref() == Some("novice"),
                partnerships: [
                    side(gov_one, gov_two, "team_a_ids", gov_id),
                    side(opp_one, opp_two, "team_b_ids", opp_id),
                ],
                victor,
                winner,
                scores: HashMap::new(),
            },
        );
    }
    type RawStat = (i64, i64, i64, Option<String>, Option<String>);
    let raw_stats: Vec<RawStat> = bulk::json_rows(
        conn,
        "SELECT COALESCE(json_group_array(json_array(
            CAST(r.tournament_id AS BIGINT), CAST(r.id AS BIGINT), CAST(s.debater_id AS BIGINT),
            CAST(s.speaks AS TEXT), CAST(s.ranks AS TEXT)
        )), '[]')
        FROM core_roundstats s JOIN core_round r ON r.id=s.round_id
        WHERE r.stage='prelim'",
        "SELECT CAST(COALESCE(json_agg(json_build_array(
            CAST(r.tournament_id AS BIGINT), CAST(r.id AS BIGINT), CAST(s.debater_id AS BIGINT),
            CAST(s.speaks AS TEXT), CAST(s.ranks AS TEXT)
        )), '[]'::json) AS TEXT)
        FROM core_roundstats s JOIN core_round r ON r.id=s.round_id
        WHERE r.stage='prelim'",
    )
    .await?;
    for (tournament, round, debater_id, speaks, ranks) in raw_stats {
        if let Some(debate) = tournaments
            .get_mut(&tournament)
            .and_then(|tournament| tournament.debates.get_mut(&round))
        {
            debate
                .scores
                .entry(identities.id(debater_id))
                .or_default()
                .push(speaks.as_deref(), ranks.as_deref())?;
        }
    }
    bulk::int_triples(
        conn,
        "SELECT COALESCE(group_concat(tournament_id || ',' || team_id || ',' || type_of_place, ';'), '')
         FROM core_teamresult WHERE place>0 AND tournament_id IN (SELECT DISTINCT tournament_id FROM core_round)",
        "SELECT COALESCE(string_agg(CAST(tournament_id AS TEXT) || ',' || CAST(team_id AS TEXT) || ',' || CAST(type_of_place AS TEXT), ';'), '')
         FROM core_teamresult WHERE place>0 AND tournament_id IN (SELECT DISTINCT tournament_id FROM core_round)",
        |tournament, team_id, division| {
            if let Some(target) = tournaments.get_mut(&tournament)
                && let Some(pair) = members.get(&team_id).and_then(|people| team(people))
            {
                let novice = division == 0;
                target.breaks[usize::from(novice)].insert(pair);
            }
        },
    )
    .await?;
    bulk::int_five(
        conn,
        "SELECT COALESCE(group_concat(tournament_id || ',' || debater_id || ',' || type_of_place || ',' || place || ',' || CASE WHEN tie THEN 1 ELSE 0 END, ';'), '')
         FROM core_speakerresult WHERE place>0 AND tournament_id IN (SELECT DISTINCT tournament_id FROM core_round)",
        "SELECT COALESCE(string_agg(CAST(tournament_id AS TEXT) || ',' || CAST(debater_id AS TEXT) || ',' || CAST(type_of_place AS TEXT) || ',' || CAST(place AS TEXT) || ',' || CASE WHEN tie THEN '1' ELSE '0' END, ';'), '')
         FROM core_speakerresult WHERE place>0 AND tournament_id IN (SELECT DISTINCT tournament_id FROM core_round)",
        |tournament, debater_id, division, place, tied| {
            if let Some(target) = tournaments.get_mut(&tournament) {
                target.awards.push(Award {
                    speaker: identities.id(debater_id),
                    novice: division == 0,
                    place: (place - tied).max(1),
                });
            }
        },
    )
    .await?;
    let mut seasons = Vec::with_capacity(by_season.len());
    for (season, ids) in by_season.into_iter().rev() {
        let mut map = BTreeMap::new();
        for id in ids {
            if let Some(tournament) = tournaments.remove(&id) {
                map.insert(id, tournament);
            }
        }
        seasons.push((season, map));
    }
    Ok((identities, seasons))
}
