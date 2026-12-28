use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::LazyLock,
};

use chrono::{Datelike, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use sqlx::{AnyConnection, Row};
use tokio_stream::StreamExt;
use unicode_normalization::UnicodeNormalization;

use crate::{ApiError, bulk};

use super::scoring::{Clue, person_key};

const AGE: &[(f64, f64)] = &[
    (0.0, 0.0),
    (2.0, 1.0),
    (3.0, 12.0),
    (4.0, 29.0),
    (6.0, 49.0),
    (10.0, 74.0),
    (13.0, 87.0),
    (17.0, 94.0),
    (18.0, 101.0),
    (24.0, 117.0),
];
const TOP_CUTOFFS: [(i64, &str); 4] = [
    (1, "Won"),
    (2, "Finals or better"),
    (4, "Semis or better"),
    (8, "Quarters or better"),
];
const NATIONALS: i64 = 8;
const PRO_AM: i64 = 7;
const ONLINE_PRO_AM: i64 = 13;
const TOP_SPEAKER_TEAM_ROUNDS: [(i64, &str); 3] =
    [(4, "semifinals"), (8, "quarterfinals"), (16, "octofinals")];
pub(super) const TOP_SPEAKER_TEAM_ROUND: &str = "top_speaker_team_round";
pub(super) const TOP_SPEAKER_TEAM_FINALS: &str = "top_speaker_team_round:finals";
pub(super) const NOVICE_SPEAKER: &str = "novice_speaker";
pub(super) const TOP_FIVE_NOVICE_SPEAKER: &str = "novice_speaker:5";
pub(super) const TOURNAMENT_WIN: &str = "tournament_win";
pub(super) const RECENT_TOP_SPEAKER: &str = "recent_top_speaker";
pub(super) const OTY_AWARDS: &str = "oty_awards";
pub(super) const AWARD_WITHOUT_BREAK: &str = "award_without_break";
pub(super) const WIN_WITHOUT_AWARD: &str = "win_without_award";
pub(super) const WON_FINAL: &str = "won_final";
pub(super) const PARTNERS_TOGETHER: &str = "partners_together";
// Progress on the clues about what did not happen, for the near-miss hints.
pub(super) const EVERY_TIME: i64 = 1;
pub(super) const UNRECORDED: i64 = 2;
pub(super) const STILL_COMPETING: i64 = 1;
pub(super) const UNPLACED: i64 = 2;
// Rounds are on file from this season. Before it, only results show who attended a tournament.
const FIRST_ROUNDS: i32 = 2017;
/// Standings, top cutoff and number of awards.
const OTY_AWARD_COUNTS: [(&str, i64, i64); 6] = [
    ("SOTY", 10, 2),
    ("SOTY", 20, 2),
    ("TOTY", 10, 2),
    ("TOTY", 20, 3),
    ("SOTY or TOTY", 10, 3),
    ("SOTY or TOTY", 20, 5),
];
const EVENT_TYPES: &[(i64, &str)] = &[
    (PRO_AM, "Pro-Am"),
    (ONLINE_PRO_AM, "Pro-Am"),
    (9, "Novice"),
    (15, "BIPOC"),
    (10, "Gender Minority"),
    (14, "Gender Minority"),
    (NATIONALS, "Nationals"),
];

const SCHOOLS: &str =
    "SELECT CAST(id AS BIGINT) AS id, name FROM core_school WHERE NOT synthetic AND NOT temporary";
const PROFILES_SQLITE: &str = "
    SELECT COALESCE(json_group_array(json_array(
        CAST(id AS BIGINT), CAST(alias_group_id AS BIGINT), CAST(school_id AS BIGINT),
        TRIM(first_name || ' ' || last_name), first_name, last_name, first_season, latest_season
    )), '[]')
    FROM core_debater WHERE NOT synthetic AND NOT temporary
";
const PROFILES_POSTGRES: &str = "
    SELECT CAST(COALESCE(json_agg(json_build_array(
        CAST(id AS BIGINT), CAST(alias_group_id AS BIGINT), CAST(school_id AS BIGINT),
        TRIM(first_name || ' ' || last_name), first_name, last_name, first_season, latest_season
    )), '[]'::json) AS TEXT)
    FROM core_debater WHERE NOT synthetic AND NOT temporary
";
const CO_HOSTS: &str = "
    SELECT COALESCE(string_agg(CAST(tournament_id AS TEXT) || ',' || CAST(school_id AS TEXT), ';'), '')
    FROM core_tournament_co_hosts
";
const TEAMS_SQLITE: &str = "
    SELECT COALESCE(group_concat(m.team_id || ',' || m.debater_id, ';'), '')
    FROM core_team_debaters m JOIN core_debater d ON d.id = m.debater_id
    WHERE NOT d.synthetic AND NOT d.temporary
";
const TEAMS_POSTGRES: &str = "
    SELECT COALESCE(string_agg(CAST(m.team_id AS TEXT) || ',' || CAST(m.debater_id AS TEXT), ';'), '')
    FROM core_team_debaters m JOIN core_debater d ON d.id = m.debater_id
    WHERE NOT d.synthetic AND NOT d.temporary
";
const TEAM_RESULTS_SQLITE: &str = "
    SELECT COALESCE(json_group_array(json_array(
        CAST(r.team_id AS BIGINT), CAST(r.place AS BIGINT), CAST(r.type_of_place AS BIGINT),
        CAST(t.id AS BIGINT), t.season, CAST(t.date AS TEXT), CAST(t.host_id AS BIGINT), CAST(t.qual_type AS BIGINT)
    )), '[]')
    FROM core_teamresult r JOIN core_tournament t ON t.id = r.tournament_id
    JOIN core_team g ON g.id = r.team_id
    WHERE NOT g.synthetic AND CAST(t.date AS TEXT) <= $1
";
const TEAM_RESULTS_POSTGRES: &str = "
    SELECT CAST(COALESCE(json_agg(json_build_array(
        CAST(r.team_id AS BIGINT), CAST(r.place AS BIGINT), CAST(r.type_of_place AS BIGINT),
        CAST(t.id AS BIGINT), t.season, CAST(t.date AS TEXT), CAST(t.host_id AS BIGINT), CAST(t.qual_type AS BIGINT)
    )), '[]'::json) AS TEXT)
    FROM core_teamresult r JOIN core_tournament t ON t.id = r.tournament_id
    JOIN core_team g ON g.id = r.team_id
    WHERE NOT g.synthetic AND CAST(t.date AS TEXT) <= $1
";
const SPEAKER_RESULTS_SQLITE: &str = "
    SELECT COALESCE(json_group_array(json_array(
        CAST(r.debater_id AS BIGINT), CAST(r.place AS BIGINT), CAST(r.type_of_place AS BIGINT),
        CAST(CASE WHEN r.tie THEN 1 ELSE 0 END AS BIGINT), CASE WHEN r.hidden_from_profile THEN 1 ELSE 0 END,
        CAST(t.id AS BIGINT), t.season, CAST(t.date AS TEXT), CAST(t.host_id AS BIGINT), CAST(t.qual_type AS BIGINT)
    )), '[]')
    FROM core_speakerresult r JOIN core_tournament t ON t.id = r.tournament_id
    WHERE r.place > 0 AND CAST(t.date AS TEXT) <= $1
";
const SPEAKER_RESULTS_POSTGRES: &str = "
    SELECT CAST(COALESCE(json_agg(json_build_array(
        CAST(r.debater_id AS BIGINT), CAST(r.place AS BIGINT), CAST(r.type_of_place AS BIGINT),
        CAST(CASE WHEN r.tie THEN 1 ELSE 0 END AS BIGINT), CASE WHEN r.hidden_from_profile THEN 1 ELSE 0 END,
        CAST(t.id AS BIGINT), t.season, CAST(t.date AS TEXT), CAST(t.host_id AS BIGINT), CAST(t.qual_type AS BIGINT)
    )), '[]'::json) AS TEXT)
    FROM core_speakerresult r JOIN core_tournament t ON t.id = r.tournament_id
    WHERE r.place > 0 AND CAST(t.date AS TEXT) <= $1
";
const TOURNAMENT_DETAILS_SQLITE: &str = "
    SELECT COALESCE(json_group_array(json_array(CAST(id AS BIGINT), CAST(date AS TEXT), CAST(num_teams AS BIGINT), CAST(qual_type AS BIGINT))), '[]')
    FROM core_tournament WHERE CAST(date AS TEXT) <= $1
";
const TOURNAMENT_DETAILS_POSTGRES: &str = "
    SELECT CAST(COALESCE(json_agg(json_build_array(CAST(id AS BIGINT), CAST(date AS TEXT), CAST(num_teams AS BIGINT), CAST(qual_type AS BIGINT))), '[]'::json) AS TEXT)
    FROM core_tournament WHERE CAST(date AS TEXT) <= $1
";
// Every team with a result or a finished round took part, including the teams that imports create.
const ATTENDANCE_SQLITE: &str = "
    SELECT COALESCE(group_concat(team_id || ',' || tournament_id, ';'), '') FROM (
        SELECT team_id, tournament_id FROM core_teamresult
        UNION ALL SELECT gov_id, tournament_id FROM core_round WHERE victor NOT IN (0, 7)
        UNION ALL SELECT opp_id, tournament_id FROM core_round WHERE victor NOT IN (0, 7)
    )
";
const ATTENDANCE_POSTGRES: &str = "
    SELECT COALESCE(string_agg(CAST(team_id AS TEXT) || ',' || CAST(tournament_id AS TEXT), ';'), '') FROM (
        SELECT team_id, tournament_id FROM core_teamresult
        UNION ALL SELECT gov_id, tournament_id FROM core_round WHERE victor NOT IN (0, 7)
        UNION ALL SELECT opp_id, tournament_id FROM core_round WHERE victor NOT IN (0, 7)
    ) attendance
";
const HIDDEN: &str = "
    SELECT CAST(d.id AS BIGINT) AS id, CAST(d.alias_group_id AS BIGINT) AS alias_group
    FROM core_immaculategridhiddendebater h JOIN core_debater d ON d.id = h.debater_id
";

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) aliases: HashMap<i64, String>,
    pub(super) clues: HashMap<String, Category>,
    pub(super) rarity: HashMap<String, CareerRarity>,
    pub(super) recent: HashSet<String>,
    pub(super) progress: HashMap<String, HashMap<String, i64>>,
}

pub(super) enum Occurrences {
    One(i64),
    Many(Vec<i64>),
}

impl Occurrences {
    fn from_iter(first: i64, iter: impl Iterator<Item = i64>) -> Self {
        let mut result = Self::One(first);
        for item in iter {
            result.insert(item);
        }
        result
    }

    fn insert(&mut self, value: i64) {
        match self {
            Self::One(existing) => {
                if *existing != value {
                    *self = Self::Many(vec![*existing, value]);
                }
            }
            Self::Many(values) => {
                if !values.contains(&value) {
                    values.push(value);
                }
            }
        }
    }

    fn as_slice(&self) -> &[i64] {
        match self {
            Self::One(value) => std::slice::from_ref(value),
            Self::Many(values) => values,
        }
    }
}

pub(super) struct Category {
    pub(super) display: Clue,
    pub(super) topic: String,
    pub(super) people: HashSet<String>,
    pub(super) occurrences: HashMap<String, Occurrences>,
    pub(super) weighted_matches: HashMap<String, f64>,
    pub(super) minimum_matches: usize,
    latest_host_result: Option<NaiveDate>,
}

impl Category {
    pub(super) fn kind(&self) -> (&str, &str) {
        let (category, variant) = self
            .display
            .key
            .split_once(':')
            .unwrap_or((&self.display.key, ""));
        if matches!(category, "event" | "host") {
            return ("placement", variant.rsplit(':').next().unwrap_or_default());
        }
        (category, "")
    }

    pub(super) fn frequency(&self, person: &str) -> f64 {
        self.occurrences
            .get(person)
            .map_or(1, |values| values.as_slice().len().max(1)) as f64
    }
}

impl Catalog {
    fn add(
        &mut self,
        clue: Clue,
        topic: Option<&str>,
        person: &str,
        occurrences: impl IntoIterator<Item = i64>,
        date: Option<NaiveDate>,
    ) {
        let category = if let Some(category) = self.clues.get_mut(&clue.key) {
            category
        } else {
            let key = clue.key.clone();
            let topic = topic.map_or_else(|| key.clone(), str::to_owned);
            self.clues.entry(key).or_insert_with(|| Category {
                display: clue,
                topic,
                people: HashSet::new(),
                occurrences: HashMap::new(),
                weighted_matches: HashMap::new(),
                minimum_matches: 1,
                latest_host_result: None,
            })
        };
        if !category.people.contains(person) {
            category.people.insert(person.to_owned());
        }
        let mut iter = occurrences.into_iter();
        if let Some(first) = iter.next() {
            if let Some(existing) = category.occurrences.get_mut(person) {
                existing.insert(first);
                for value in iter {
                    existing.insert(value);
                }
            } else {
                category
                    .occurrences
                    .insert(person.to_owned(), Occurrences::from_iter(first, iter));
            }
        }
        category.latest_host_result = category.latest_host_result.max(date);
    }

    fn add_lazy(
        &mut self,
        key: &str,
        make_label: impl FnOnce() -> String,
        topic: Option<&str>,
        person: &str,
        occurrences: impl IntoIterator<Item = i64>,
        date: Option<NaiveDate>,
    ) {
        let category = if let Some(category) = self.clues.get_mut(key) {
            category
        } else {
            let owned_key = key.to_owned();
            let owned_topic = topic.map_or_else(|| owned_key.clone(), str::to_owned);
            self.clues
                .entry(owned_key.clone())
                .or_insert_with(|| Category {
                    display: Clue {
                        key: owned_key,
                        label: make_label(),
                        subject: None,
                    },
                    topic: owned_topic,
                    people: HashSet::new(),
                    occurrences: HashMap::new(),
                    weighted_matches: HashMap::new(),
                    minimum_matches: 1,
                    latest_host_result: None,
                })
        };
        if !category.people.contains(person) {
            category.people.insert(person.to_owned());
        }
        let mut iter = occurrences.into_iter();
        if let Some(first) = iter.next() {
            if let Some(existing) = category.occurrences.get_mut(person) {
                existing.insert(first);
                for value in iter {
                    existing.insert(value);
                }
            } else {
                category
                    .occurrences
                    .insert(person.to_owned(), Occurrences::from_iter(first, iter));
            }
        }
        category.latest_host_result = category.latest_host_result.max(date);
    }

    fn set_minimum(&mut self, key: &str, minimum: usize) {
        if let Some(category) = self.clues.get_mut(key) {
            category.minimum_matches = minimum.max(1);
        }
    }

    #[cfg(test)]
    pub(super) fn plain(
        &mut self,
        key: String,
        label: String,
        topic: Option<&str>,
        person: &str,
        occurrences: impl IntoIterator<Item = i64>,
    ) {
        self.add(
            Clue {
                key,
                label,
                subject: None,
            },
            topic,
            person,
            occurrences,
            None,
        );
    }

    fn measure(&mut self, topic: &str, person: &str, value: i64) {
        if let Some(progress) = self.progress.get_mut(topic) {
            progress
                .entry(person.to_owned())
                .and_modify(|old| *old = (*old).max(value))
                .or_insert(value);
        }
    }
}

#[derive(Default)]
struct Career {
    name: String,
    schools: HashSet<i64>,
    school_tournaments: HashMap<i64, HashSet<i64>>,
    attended: HashMap<i64, NaiveDate>,
    first_season: Option<i32>,
    latest_season: Option<i32>,
    latest_affiliated: Option<i32>,
    latest_tournament: Option<NaiveDate>,
    points: HashMap<(&'static str, String), f64>,
    top_ten: bool,
    winning_speaker_divisions: HashSet<i64>,
    winning_speaker_tournaments: HashSet<i64>,
    varsity_seasons: HashSet<i64>,
    speaker_seasons: HashSet<i64>,
    finalist_seasons: HashSet<i64>,
    team_places: HashMap<i64, i64>,
    semifinal_hosts_by_season: HashMap<i32, HashSet<i64>>,
    placed_partners: HashSet<String>,
    partner_schools: HashSet<i64>,
    partnered_schools: HashSet<i64>,
    wins: HashMap<i64, i64>, // Tournament to division.
    winning_seasons: HashSet<i64>,
    winning_partners: HashSet<String>,
    lost_finals: HashSet<i64>,
    novice_breaks: HashSet<i64>,
    novice_awards: HashSet<i64>,
    varsity_awards: HashMap<i64, Option<i32>>, // Tournament to season.
}

impl Career {
    fn season(&mut self, first: Option<i32>, latest: Option<i32>, affiliated: bool) {
        if let Some(first) = first {
            self.first_season = Some(self.first_season.map_or(first, |old| old.min(first)));
        }
        self.latest_season = self.latest_season.max(latest);
        if affiliated {
            self.latest_affiliated = self.latest_affiliated.max(latest);
        }
    }

    fn tournament(&mut self, event: &Event, school: Option<i64>) {
        self.season(event.season, event.season, school.is_some());
        self.latest_tournament = self.latest_tournament.max(Some(event.day));
        self.attended.insert(event.id, event.day);
        if let Some(school) = school {
            self.school_tournaments
                .entry(school)
                .or_default()
                .insert(event.id);
        }
    }

    fn points(&mut self, kind: &'static str, season: &str, points: f64) {
        let entry = self.points.entry((kind, season.to_owned())).or_default();
        *entry = entry.max(points);
    }
}

#[derive(Default)]
struct History {
    schools: HashMap<i64, String>,
    co_hosts: HashMap<i64, Vec<i64>>,
    careers: HashMap<String, Career>,
    affiliations: HashMap<i64, i64>,
    teams: HashMap<i64, Vec<i64>>,
    partners: HashMap<String, HashMap<String, HashSet<i64>>>,
    // Every place on file by tournament and division.
    breaks: HashMap<(i64, i64), HashSet<i64>>,
    speakers: HashMap<(i64, i64), HashSet<i64>>,
}

/// Whether the top places are all on file. Only then does a missing name mean "did not place".
fn recorded(places: Option<&HashSet<i64>>, minimum: usize) -> bool {
    places.is_some_and(|places| {
        places.len() >= minimum && places.iter().all(|place| *place <= places.len() as i64)
    })
}

fn year(season: &str) -> Option<i32> {
    season
        .trim()
        .split('-')
        .next()?
        .parse::<i32>()
        .ok()
        .filter(|value| *value > 0)
}

struct Event {
    id: i64,
    season: Option<i32>,
    day: NaiveDate,
    host: Option<i64>,
    kind: i64,
    place: i64,
    division: i64,
}

impl Event {
    fn from_parts(
        id: i64,
        season: &str,
        day: &str,
        host: Option<i64>,
        kind: i64,
        place: i64,
        division: i64,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            id,
            season: year(season),
            day: day.parse().map_err(|_| ApiError::InvalidStoredDate)?,
            host,
            kind,
            place,
            division,
        })
    }
}

/// A co-hosted tournament answers the clues of every school that hosted it.
fn hosts<'a>(
    event: &Event,
    schools: &'a HashMap<i64, String>,
    co_hosts: &HashMap<i64, Vec<i64>>,
) -> Vec<(i64, &'a str)> {
    event
        .host
        .iter()
        .chain(co_hosts.get(&event.id).into_iter().flatten())
        .filter_map(|id| Some((*id, schools.get(id)?.as_str())))
        .collect()
}

fn tournament_weight(teams: i64, kind: i64) -> f64 {
    let field = if teams > 0 {
        (1.0 + 0.25 * (teams as f64 / 32.0).log2()).clamp(0.5, 1.5)
    } else {
        1.0
    };
    field * if kind == NATIONALS { 2.0 } else { 1.0 }
}

fn weighted_tournaments(
    tournaments: impl Iterator<Item = i64>,
    weights: &HashMap<i64, f64>,
) -> f64 {
    // Keep the floating-point sum independent of hash iteration order.
    let mut tournaments: Vec<_> = tournaments.collect();
    tournaments.sort_unstable();
    tournaments
        .into_iter()
        .map(|id| weights.get(&id).copied().unwrap_or(1.0))
        .sum()
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct Attendance {
    tournaments: usize,
    // Historical snapshots stored weighted tournament attendance here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    weighted: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub(super) struct CareerRarity {
    base: f64,
    inactivity: f64,
    standings_discount: f64,
    career_discount: f64,
    attendance_discount: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attendance: Option<Attendance>,
    // Historical snapshots include this amount in their published rarity total.
    #[serde(
        default,
        alias = "prestige_discount",
        skip_serializing_if = "Option::is_none"
    )]
    legacy_award_discount: Option<f64>,
}

impl CareerRarity {
    #[cfg(test)]
    pub(super) fn with_base(base: f64) -> Self {
        Self {
            base,
            ..Self::default()
        }
    }

    pub(super) fn total(self) -> f64 {
        self.base + self.inactivity
            - self.standings_discount
            - self.career_discount
            - self.attendance_discount
            - self.legacy_award_discount.unwrap_or_default()
    }
}

pub(super) fn rarity(
    seasons_since_active: i32,
    points: f64,
    span: i32,
    attended: usize,
) -> CareerRarity {
    let age = f64::from(seasons_since_active.max(0));
    let rise = AGE
        .windows(2)
        .find_map(|pair| {
            let [(first, low), (last, high)] = [pair[0], pair[1]];
            (age <= last).then(|| low + (high - low) * (age - first) / (last - first))
        })
        .unwrap_or(117.0);
    let discount = 70.0 * points / (points + 120.0);
    let career_discount = (1.5 * f64::from(span)).clamp(0.0, 12.0);
    let recent = ((8.0 - f64::from(seasons_since_active)) / 4.0).clamp(0.0, 1.0);
    let activity = (1.0 + attended as f64 / 5.0).log2();
    CareerRarity {
        base: 64.0,
        inactivity: rise,
        standings_discount: discount,
        career_discount,
        attendance_discount: 3.0 * activity + recent * (5.5 * activity).min(10.0),
        ..CareerRarity::default()
    }
}

static UNAFFILIATED: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\bunaffiliated\b").expect("valid school regex"));

async fn profiles(
    conn: &mut AnyConnection,
    catalog: &mut Catalog,
    history: &mut History,
    end: i32,
) -> Result<(), ApiError> {
    let unaffiliated = &*UNAFFILIATED;
    let mut rows = sqlx::query(SCHOOLS).fetch(&mut *conn);
    while let Some(row) = rows.next().await {
        let row = row?;
        let name: String = row.try_get("name")?;
        let normalized: String = name
            .nfkd()
            .filter(char::is_ascii)
            .collect::<String>()
            .to_ascii_lowercase();
        if !normalized.trim().is_empty() && !unaffiliated.is_match(&normalized) {
            history.schools.insert(row.try_get("id")?, name);
        }
    }
    drop(rows);
    bulk::int_pairs(conn, CO_HOSTS, CO_HOSTS, |tournament, school| {
        history.co_hosts.entry(tournament).or_default().push(school);
    })
    .await?;
    type RawProfile = (
        i64,
        Option<i64>,
        Option<i64>,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
    );
    let mut raw_profiles: Vec<RawProfile> =
        bulk::json_rows(conn, PROFILES_SQLITE, PROFILES_POSTGRES).await?;
    raw_profiles.sort_unstable_by_key(|row| row.0);
    catalog.aliases.reserve(raw_profiles.len());
    history.careers.reserve(raw_profiles.len());
    for (id, alias_group, school, name, first_name, last_name, first_season, latest_season) in
        raw_profiles
    {
        let person = person_key(id, alias_group);
        catalog.aliases.insert(id, person.clone());
        name_clues(catalog, &person, &first_name, &last_name);
        let career = history.careers.entry(person).or_insert_with(|| Career {
            name,
            ..Default::default()
        });
        let affiliated = if let Some(school) = school.filter(|id| history.schools.contains_key(id))
        {
            career.schools.insert(school);
            history.affiliations.insert(id, school);
            true
        } else {
            false
        };
        let cutoff = |value: Option<&str>| value.and_then(year).filter(|value| *value <= end);
        career.season(
            cutoff(first_season.as_deref()),
            cutoff(latest_season.as_deref()),
            affiliated,
        );
    }
    bulk::int_pairs(conn, TEAMS_SQLITE, TEAMS_POSTGRES, |team, debater| {
        history.teams.entry(team).or_default().push(debater);
    })
    .await?;
    Ok(())
}

fn placements(catalog: &mut Catalog, hosts: &[(i64, &str)], person: &str, event: &Event) {
    let hosts: Vec<_> = hosts
        .iter()
        .map(|(id, school)| (format!("host:{id}"), school))
        .collect();
    let topic = EVENT_TYPES
        .iter()
        .find(|(kind, _)| *kind == event.kind)
        .map(|(_, name)| {
            (
                format!("event:{name}"),
                if event.kind == NATIONALS {
                    "Nationals".to_owned()
                } else {
                    format!("a {name} tournament")
                },
            )
        });
    for key in hosts
        .iter()
        .map(|(key, _)| key)
        .chain(topic.iter().map(|(key, _)| key))
    {
        catalog.measure(key, person, -event.place);
    }
    for (cutoff, phrase) in TOP_CUTOFFS
        .into_iter()
        .filter(|(cutoff, _)| event.place <= *cutoff)
    {
        for (topic, school) in &hosts {
            let key = format!("{topic}:{cutoff}");
            catalog.add_lazy(
                &key,
                || {
                    if cutoff == 1 {
                        format!("Won a tournament hosted by {school}")
                    } else {
                        format!("{phrase} at a tournament hosted by {school}")
                    }
                },
                Some(topic),
                person,
                [event.id],
                Some(event.day),
            );
        }
        if let Some((topic, tournament)) = &topic {
            let key = format!("{topic}:{cutoff}");
            catalog.add_lazy(
                &key,
                || {
                    if cutoff == 1 {
                        format!("{phrase} {tournament}")
                    } else {
                        format!("{phrase} at {tournament}")
                    }
                },
                Some(topic),
                person,
                [event.id],
                None,
            );
        }
    }
}

async fn team_results(
    conn: &mut AnyConnection,
    date: &str,
    recent_results_start: NaiveDate,
    catalog: &mut Catalog,
    history: &mut History,
) -> Result<(), ApiError> {
    type RawTeamResult = (i64, i64, i64, i64, String, String, Option<i64>, i64);
    let rows: Vec<RawTeamResult> =
        bulk::json_rows_1(conn, TEAM_RESULTS_SQLITE, TEAM_RESULTS_POSTGRES, date).await?;
    for (team, place, division, tournament, season, event_day, host, kind) in rows {
        let Some(members) = history.teams.get(&team) else {
            continue;
        };
        let event =
            Event::from_parts(tournament, &season, &event_day, host, kind, place, division)?;
        let placing = event.place > 0;
        // A team with one known debater could be hiding anyone's break.
        if placing && members.len() > 1 {
            history
                .breaks
                .entry((event.id, event.division))
                .or_default()
                .insert(event.place);
        }
        let hosts = hosts(&event, &history.schools, &history.co_hosts);
        for (index, left) in members.iter().enumerate() {
            for right in &members[index + 1..] {
                let first = catalog.aliases[left].clone();
                let second = catalog.aliases[right].clone();
                if first == second {
                    continue;
                }
                for (person, partner, profile) in
                    [(&first, &second, right), (&second, &first, left)]
                {
                    if let Some(map) = history.partners.get_mut(person.as_str()) {
                        if let Some(events) = map.get_mut(partner.as_str()) {
                            events.insert(event.id);
                        } else {
                            let mut set = HashSet::new();
                            set.insert(event.id);
                            map.insert(partner.clone(), set);
                        }
                    } else {
                        let mut set = HashSet::new();
                        set.insert(event.id);
                        let mut map = HashMap::new();
                        map.insert(partner.clone(), set);
                        history.partners.insert(person.clone(), map);
                    }
                    if let Some(school) = history.affiliations.get(profile) {
                        history
                            .careers
                            .get_mut(person)
                            .expect("profile has a career")
                            .partnered_schools
                            .insert(*school);
                        let key = format!("partner_school:{school}");
                        let school_name = &history.schools[school];
                        catalog.add_lazy(
                            &key,
                            || format!("Partnered with a debater from {school_name}"),
                            None,
                            person,
                            [event.id],
                            None,
                        );
                    }
                    if placing {
                        let career = history
                            .careers
                            .get_mut(person)
                            .expect("profile has a career");
                        if !career.placed_partners.contains(partner.as_str()) {
                            career.placed_partners.insert(partner.clone());
                        }
                        if event.place == 1 && !career.winning_partners.contains(partner.as_str()) {
                            career.winning_partners.insert(partner.clone());
                        }
                        career
                            .partner_schools
                            .extend(history.affiliations.get(profile).copied());
                    }
                }
            }
        }
        let hybrid = {
            let mut first_school = None;
            let mut is_hybrid = false;
            for id in members {
                if let Some(&school) = history.affiliations.get(id) {
                    match first_school {
                        None => first_school = Some(school),
                        Some(prev) if prev != school => {
                            is_hybrid = true;
                            break;
                        }
                        _ => (),
                    }
                }
            }
            is_hybrid
        };
        for id in members {
            let person = catalog.aliases[id].clone();
            let career = history
                .careers
                .get_mut(&person)
                .expect("profile has a career");
            career.tournament(&event, history.affiliations.get(id).copied());
            if !placing {
                continue;
            }
            career
                .team_places
                .entry(event.id)
                .and_modify(|place| *place = (*place).min(event.place))
                .or_insert(event.place);
            if event.place == 1 {
                career.wins.insert(event.id, event.division);
                career.winning_seasons.extend(event.season.map(i64::from));
            }
            if event.place == 2 {
                career.lost_finals.insert(event.id);
            }
            if event.division == 0 {
                career.novice_breaks.insert(event.id);
            }
            if event.day >= recent_results_start {
                catalog.measure(TOURNAMENT_WIN, &person, -event.place);
                if event.place == 1 {
                    catalog.add_lazy(
                        TOURNAMENT_WIN,
                        || "Won a tournament in the last three years".to_owned(),
                        None,
                        &person,
                        [event.id],
                        None,
                    );
                }
            }
            placements(catalog, &hosts, &person, &event);
            if hybrid {
                catalog.add_lazy(
                    "hybrid",
                    || "Placed on a hybrid team".to_owned(),
                    None,
                    &person,
                    [event.id],
                    None,
                );
            }
            if event.division == 1
                && let Some(season) = event.season
            {
                career.varsity_seasons.insert(i64::from(season));
                // Only the main host counts here, so that one weekend is never several hosts.
                if event.place <= 4
                    && let Some(host) = event.host.filter(|id| history.schools.contains_key(id))
                {
                    career
                        .semifinal_hosts_by_season
                        .entry(season)
                        .or_default()
                        .insert(host);
                }
                if event.place <= 2 {
                    career.finalist_seasons.insert(i64::from(season));
                }
            }
        }
    }
    Ok(())
}

async fn speaker_results(
    conn: &mut AnyConnection,
    date: &str,
    recent_results_start: NaiveDate,
    team_round_start: NaiveDate,
    catalog: &mut Catalog,
    history: &mut History,
) -> Result<(), ApiError> {
    let start_year = team_round_start.year();
    let cutoff_label = format!("{start_year}–{:02}", (start_year + 1) % 100);
    type RawSpeakerResult = (
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        String,
        String,
        Option<i64>,
        i64,
    );
    let rows: Vec<RawSpeakerResult> =
        bulk::json_rows_1(conn, SPEAKER_RESULTS_SQLITE, SPEAKER_RESULTS_POSTGRES, date).await?;
    for (id, place, division, tie, hidden, tournament, season, event_day, host, kind) in rows {
        history
            .speakers
            .entry((tournament, division))
            .or_default()
            .insert(place);
        let Some(person) = catalog.aliases.get(&id).cloned() else {
            continue;
        };
        let event =
            Event::from_parts(tournament, &season, &event_day, host, kind, place, division)?;
        let career = history
            .careers
            .get_mut(&person)
            .expect("profile has a career");
        career.tournament(&event, history.affiliations.get(&id).copied());
        let rank = (event.place - tie).max(1);
        if event.day >= recent_results_start {
            catalog.measure(RECENT_TOP_SPEAKER, &person, -rank);
            if rank == 1 {
                catalog.add_lazy(
                    RECENT_TOP_SPEAKER,
                    || "Won top speaker at a tournament in the last three years".to_owned(),
                    Some("top_speaker"),
                    &person,
                    [event.id],
                    None,
                );
            }
        }
        if event.division == 0 && event.day >= team_round_start {
            catalog.measure(NOVICE_SPEAKER, &person, -rank);
            if rank <= 5 {
                catalog.add_lazy(
                    TOP_FIVE_NOVICE_SPEAKER,
                    || {
                        format!(
                            "Earned a top-5 novice speaker award since the start of {cutoff_label}"
                        )
                    },
                    Some(NOVICE_SPEAKER),
                    &person,
                    [event.id],
                    None,
                );
            }
        }
        if rank <= 10
            && let Some(&place) = career.team_places.get(&event.id)
        {
            catalog.measure(TOP_SPEAKER_TEAM_FINALS, &person, -place);
            if place <= 2 {
                catalog.add_lazy(
                    TOP_SPEAKER_TEAM_FINALS,
                    || "Reached finals at a tournament where they were a top-10 speaker".to_owned(),
                    Some(TOP_SPEAKER_TEAM_ROUND),
                    &person,
                    [event.id],
                    None,
                );
            }
            if event.day >= team_round_start {
                catalog.measure(TOP_SPEAKER_TEAM_ROUND, &person, -place);
                for (cutoff, round) in TOP_SPEAKER_TEAM_ROUNDS {
                    if place <= cutoff {
                        catalog.add_lazy(
                            &format!("{TOP_SPEAKER_TEAM_ROUND}:{cutoff}"),
                            || format!(
                                "Reached the {round} at a tournament where they were a top-10 speaker since {cutoff_label}"
                            ),
                            Some(TOP_SPEAKER_TEAM_ROUND),
                            &person,
                            [event.id],
                            None,
                        );
                    }
                }
            }
        }
        if !matches!(event.division, 0 | 1) {
            continue;
        }
        if rank == 1 {
            career.winning_speaker_divisions.insert(event.division);
            career
                .winning_speaker_tournaments
                .insert(event.id * 2 + event.division);
        }
        // Event clues without a division accept both novice and varsity awards.
        let event_award = match event.kind {
            NATIONALS => Some(("Nationals", "Nationals", 10)),
            PRO_AM | ONLINE_PRO_AM => Some(("Pro-Am", "a Pro-Am", 5)),
            _ => None,
        };
        if hidden == 0
            && let Some((name, label, cutoff)) = event_award
        {
            catalog.measure(&format!("speaker:{name}"), &person, -rank);
            if rank <= cutoff {
                catalog.add_lazy(
                    &format!("speaker:{name}:{cutoff}"),
                    || format!("Top-{cutoff} speaker at {label}"),
                    Some(&format!("event:{name}")),
                    &person,
                    [event.id],
                    None,
                );
            }
        }
        if event.division != 1 {
            career.novice_awards.insert(event.id);
            continue;
        }
        career.varsity_awards.insert(event.id, event.season);
        if let Some(season) = event.season {
            career.varsity_seasons.insert(i64::from(season));
            career.speaker_seasons.insert(i64::from(season));
        }
        catalog.measure("top_speaker", &person, -rank);
        if rank == 1 {
            catalog.add_lazy(
                "top_speaker",
                || "Won at least one varsity top speak".to_owned(),
                None,
                &person,
                [event.id],
                None,
            );
        }
        for (host, school) in hosts(&event, &history.schools, &history.co_hosts) {
            if !catalog.progress.is_empty() {
                catalog.measure(&format!("speaker:{host}"), &person, -rank);
            }
            if rank <= 10 {
                let topic = format!("host:{host}");
                for cutoff in [5, 10].into_iter().filter(|cutoff| rank <= *cutoff) {
                    let key = format!("speaker:{host}:{cutoff}");
                    catalog.add_lazy(
                        &key,
                        || {
                            format!(
                                "Top-{cutoff} varsity speaker at a tournament hosted by {school}"
                            )
                        },
                        Some(&topic),
                        &person,
                        [event.id],
                        Some(event.day),
                    );
                }
            }
        }
    }
    Ok(())
}

async fn nationals_qualifications(
    conn: &mut AnyConnection,
    end: i32,
    catalog: &mut Catalog,
) -> Result<(), ApiError> {
    // One official qualification per person and season, across routes and linked profiles.
    let rows: Vec<(i64, String)> = bulk::json_rows_1(
        conn,
        "SELECT json_group_array(json_array(debater_id, season)) FROM core_qual WHERE season <= $1",
        "SELECT CAST(COALESCE(json_agg(json_build_array(debater_id, season)), '[]'::json) AS TEXT)
         FROM core_qual WHERE season <= $1",
        &end.to_string(),
    )
    .await?;
    let mut qualified = HashMap::<String, BTreeSet<i32>>::new();
    for (id, season) in rows {
        if let (Some(person), Some(season)) = (catalog.aliases.get(&id), year(&season)) {
            qualified.entry(person.clone()).or_default().insert(season);
        }
    }
    for (person, seasons) in qualified {
        catalog.measure("qualified", &person, seasons.len() as i64);
        if seasons.len() >= 3 {
            catalog.add_lazy(
                "qualified:3",
                || "Qualified for Nationals in 3+ seasons".into(),
                Some("qualified"),
                &person,
                seasons.iter().copied().map(i64::from),
                None,
            );
            catalog.set_minimum("qualified:3", 3);
        }
        // Distinct answer sets and progress, one board topic. Count each completed three-year window.
        let mut streak = 0;
        for &season in &seasons {
            streak = if seasons.contains(&(season - 1)) {
                streak + 1
            } else {
                1
            };
            catalog.measure("qualified_consecutive", &person, streak);
            if streak >= 3 {
                catalog.add_lazy(
                    "qualified_consecutive:3",
                    || "Qualified for Nationals in 3 consecutive seasons".into(),
                    Some("qualified"),
                    &person,
                    [i64::from(season)],
                    None,
                );
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct QualLeader {
    points: f64,
    outright: Option<String>,
}

impl QualLeader {
    fn consider(&mut self, person: &str, points: f64) {
        if points > self.points {
            self.points = points;
            self.outright = Some(person.to_owned());
        } else if points == self.points && self.outright.as_deref() != Some(person) {
            self.outright = None;
        }
    }
}

async fn standings(
    conn: &mut AnyConnection,
    end: i32,
    catalog: &mut Catalog,
    history: &mut History,
) -> Result<(), ApiError> {
    let last = end.to_string();
    let mut leaders = HashMap::<(i64, i32), QualLeader>::new();
    let mut soty_ranks = HashMap::<String, HashMap<i32, i64>>::new();
    let mut toty_places = HashMap::<String, Vec<i64>>::new();
    for (table, kind, field) in [
        ("core_qualpoints", "QUAL", "debater_id"),
        ("core_soty", "SOTY", "debater_id"),
        ("core_toty", "TOTY", "team_id"),
    ] {
        let restriction = if kind == "QUAL" {
            "points > 0"
        } else {
            "place > 0"
        };
        let place = if kind == "QUAL" {
            "CAST(0 AS BIGINT)"
        } else {
            "CAST(place AS BIGINT)"
        };
        let sqlite_sql = format!(
            "SELECT COALESCE(json_group_array(json_array(CAST({field} AS BIGINT), season, {place}, CAST(points AS DOUBLE PRECISION))), '[]')
             FROM {table} WHERE season <= $1 AND {restriction}"
        );
        let pg_sql = format!(
            "SELECT CAST(COALESCE(json_agg(json_build_array(CAST({field} AS BIGINT), season, {place}, CAST(points AS DOUBLE PRECISION))), '[]'::json) AS TEXT)
             FROM {table} WHERE season <= $1 AND {restriction}"
        );
        let rows: Vec<(i64, String, i64, f64)> =
            bulk::json_rows_1(conn, &sqlite_sql, &pg_sql, &last).await?;
        for (id, season, place, points) in rows {
            let members = if kind != "TOTY" {
                std::slice::from_ref(&id)
            } else {
                history.teams.get(&id).map_or(&[][..], Vec::as_slice)
            };
            for member in members {
                let Some(person) = catalog.aliases.get(member).cloned() else {
                    continue;
                };
                let career = history
                    .careers
                    .get_mut(&person)
                    .expect("profile has a career");
                if kind != "TOTY" {
                    career.points(kind, &season, points);
                }
                if kind == "QUAL" {
                    let Some(season) = year(&season) else {
                        continue;
                    };
                    // The progress store uses integers. Qualification points come in quarters.
                    catalog.measure("qual_points", &person, (points * 4.0).round() as i64);
                    if points >= 60.0 {
                        catalog.add_lazy(
                            "qual_points:60",
                            || "Earned 60+ qual points in one season".into(),
                            None,
                            &person,
                            [i64::from(season)],
                            None,
                        );
                    }
                    if season < end
                        && let Some(&school) = history.affiliations.get(member)
                    {
                        leaders
                            .entry((school, season))
                            .or_default()
                            .consider(&person, points);
                    }
                    continue;
                }
                // Standings become awards once the season is over.
                if let Some(season) = year(&season).filter(|&y| y < end) {
                    if kind == "SOTY" {
                        let best = soty_ranks
                            .entry(person.clone())
                            .or_default()
                            .entry(season)
                            .or_insert(place);
                        *best = (*best).min(place);
                    } else {
                        toty_places.entry(person.clone()).or_default().push(place);
                    }
                }
                career.top_ten |= place <= 10;
                catalog.measure(kind, &person, -place);
                for cutoff in [10, 20].into_iter().filter(|cutoff| place <= *cutoff) {
                    let key = format!("{kind}:{cutoff}");
                    catalog.add_lazy(
                        &key,
                        || format!("Top-{cutoff} {kind} in at least one season"),
                        Some(kind),
                        &person,
                        [i64::from(year(&season).unwrap_or_default())],
                        None,
                    );
                }
            }
        }
    }
    for ((_, season), leader) in leaders {
        if let Some(person) = leader.outright {
            catalog.add_lazy(
                "school_qual_leader",
                || "Led their school outright in qual points at season’s end".into(),
                None,
                &person,
                [i64::from(season)],
                None,
            );
        }
    }
    for person in soty_ranks
        .keys()
        .chain(toty_places.keys())
        .collect::<HashSet<_>>()
    {
        let soty = soty_ranks.get(person).into_iter().flat_map(HashMap::values);
        let places: Vec<_> = soty
            .map(|place| ("SOTY", *place))
            .chain(
                toty_places
                    .get(person)
                    .into_iter()
                    .flatten()
                    .map(|place| ("TOTY", *place)),
            )
            .collect();
        for (name, cutoff, minimum) in OTY_AWARD_COUNTS {
            let count = places
                .iter()
                .filter(|(kind, place)| name.contains(kind) && *place <= cutoff)
                .count() as i64;
            let topic = format!("{OTY_AWARDS}:{name}:{cutoff}");
            catalog.measure(&topic, person, count);
            if count >= minimum {
                let key = format!("{topic}:{minimum}");
                catalog.add_lazy(
                    &key,
                    || format!("Earned {minimum}+ top-{cutoff} {name} awards"),
                    Some(OTY_AWARDS),
                    person,
                    0..count,
                    None,
                );
                catalog.set_minimum(&key, minimum as usize);
            }
        }
    }
    for (person, ranks) in soty_ranks {
        for (&season, &place) in &ranks {
            let Some(previous) = ranks.get(&(season - 1)) else {
                continue;
            };
            let improvement = previous - place;
            catalog.measure("soty_climb", &person, improvement);
            if improvement >= 10 {
                catalog.add_lazy(
                    "soty_climb:10",
                    || "Improved their final SOTY rank by 10+ places in one year".into(),
                    Some("SOTY"),
                    &person,
                    [i64::from(season)],
                    None,
                );
            }
        }
    }
    Ok(())
}

fn name_clues(catalog: &mut Catalog, person: &str, first: &str, last: &str) {
    let initial = |name: &str| {
        name.trim_start()
            .nfkd()
            .next()
            .filter(char::is_ascii_alphabetic)
            .map(|letter| letter.to_ascii_uppercase())
    };
    let first = initial(first);
    let last = initial(last);
    for (key, label, letter) in [
        ("first_initial", "First name", first),
        ("last_initial", "Last name", last),
    ] {
        if let Some(letter) = letter {
            let full_key = format!("{key}:{letter}");
            catalog.add_lazy(
                &full_key,
                || format!("{label} starts with {letter}"),
                Some(key),
                person,
                [],
                None,
            );
        }
    }
    if first.is_some() && first == last {
        catalog.add_lazy(
            "matching_initials",
            || "First and last name start with the same letter".into(),
            None,
            person,
            [],
            None,
        );
    }
}

fn attendance_clues(catalog: &mut Catalog, person: &str, attended: &HashMap<i64, NaiveDate>) {
    let mut semesters = HashMap::<i64, usize>::new();
    let mut years = HashMap::<i64, usize>::new();
    for date in attended.values() {
        let year = i64::from(date.year());
        *years.entry(year).or_default() += 1;
        *semesters
            .entry(year * 2 + i64::from(date.month() >= 8))
            .or_default() += 1;
    }
    let career = HashMap::from([(0, attended.len())]);
    for (key, period, counts, thresholds) in [
        (
            "attendance_semester",
            "in one semester",
            &semesters,
            &[3, 5, 8, 10][..],
        ),
        (
            "attendance_year",
            "in one calendar year",
            &years,
            &[6, 10, 15, 20][..],
        ),
        (
            "attendance_career",
            "in their debate career",
            &career,
            &[10, 20, 30, 50, 75, 100][..],
        ),
    ] {
        for &threshold in thresholds {
            let occurrences: Vec<_> = counts
                .iter()
                .filter_map(|(&period, &count)| (count > threshold).then_some(period))
                .collect();
            if !occurrences.is_empty() {
                let full_key = format!("{key}:{threshold}");
                catalog.add_lazy(
                    &full_key,
                    || format!("Attended more than {threshold} tournaments {period}"),
                    Some(key),
                    person,
                    occurrences,
                    None,
                );
            }
        }
    }
}

fn career_clues(catalog: &mut Catalog, history: &History, person: &str, career: &Career) {
    for school in &career.schools {
        let full_key = format!("school:{school}");
        let school_name = &history.schools[school];
        catalog.add_lazy(
            &full_key,
            || format!("Debated for {school_name}"),
            None,
            person,
            career
                .school_tournaments
                .get(school)
                .into_iter()
                .flatten()
                .copied(),
            None,
        );
    }
    for (kind, season, label) in [
        ("first", career.first_season, "First season was"),
        ("latest", career.latest_season, "Most recent season was"),
        (
            "affiliated",
            career.latest_affiliated,
            "Most recent season representing a school was",
        ),
    ] {
        if let Some(season) = season {
            let full_key = format!("{kind}:{season}");
            // Group both "most recent" clues by season without merging their answer sets.
            let topic = (kind == "affiliated").then(|| format!("latest:{season}"));
            catalog.add_lazy(
                &full_key,
                || format!("{label} {season}–{:02}", (season + 1) % 100),
                topic.as_deref(),
                person,
                [],
                None,
            );
        }
    }
    if [0, 1]
        .into_iter()
        .all(|division| career.winning_speaker_divisions.contains(&division))
    {
        catalog.add_lazy(
            "both_divisions",
            || "At least one novice top speak and at least one varsity top speak".into(),
            None,
            person,
            career.winning_speaker_tournaments.iter().copied(),
            None,
        );
        catalog.set_minimum("both_divisions", 2);
    }
    let max_hosts = career
        .semifinal_hosts_by_season
        .values()
        .map(HashSet::len)
        .max()
        .unwrap_or_default();
    catalog.measure("placed_hosts", person, max_hosts as i64);
    for cutoff in 3..=max_hosts.min(6) {
        let years = career
            .semifinal_hosts_by_season
            .iter()
            .filter(|(_, hosts)| hosts.len() >= cutoff)
            .map(|(year, _)| i64::from(*year));
        let full_key = format!("placed_hosts:{cutoff}");
        catalog.add_lazy(
            &full_key,
            || format!("Varsity semis or better at {cutoff}+ different hosts in one season"),
            Some("placed_hosts"),
            person,
            years,
            None,
        );
    }
    catalog.measure(
        "multiple_finals",
        person,
        career.finalist_seasons.len() as i64,
    );
    if career.finalist_seasons.len() >= 2 {
        catalog.add_lazy(
            "multiple_finals",
            || "Varsity team finalist or better in at least 2 seasons".into(),
            None,
            person,
            career.finalist_seasons.iter().copied(),
            None,
        );
        catalog.set_minimum("multiple_finals", 2);
    }
    if let Some(partners) = history.partners.get(person) {
        // Each pair turns up twice, once from either partner.
        let pairs = partners
            .keys()
            .filter_map(|partner| history.partners.get(partner))
            .flat_map(HashMap::keys)
            .filter(|other| partners.contains_key(*other))
            .count()
            / 2;
        if pairs > 0 {
            catalog.add_lazy(
                PARTNERS_TOGETHER,
                || "Two of their partners also partnered with each other".into(),
                None,
                person,
                0..pairs as i64,
                None,
            );
        }
    }
    // Distinct partners only need counting.
    let count = |people: usize| (0..people as i64).collect::<HashSet<_>>();
    let placed_partners = count(career.placed_partners.len());
    let winning_partners = count(career.winning_partners.len());
    let partners = count(history.partners.get(person).map_or(0, HashMap::len));
    let wins = career.wins.keys().copied().collect();
    let top_speaks = career
        .winning_speaker_tournaments
        .iter()
        .map(|id| id.div_euclid(2))
        .collect();
    // Numbers are spread out so that two clues of a kind ask for noticeably different careers.
    for (kind, records, cutoffs, label) in [
        (
            "speaks_seasons",
            &career.speaker_seasons,
            &[2, 3, 4][..],
            "Varsity speaker awards in {}+ seasons",
        ),
        (
            "varsity_seasons",
            &career.varsity_seasons,
            &[2, 3, 4],
            "Varsity placements in {}+ seasons",
        ),
        (
            "placed_partners",
            &placed_partners,
            &[3, 4, 5, 6],
            "Placed with {}+ different partners",
        ),
        (
            "partner_schools",
            &career.partner_schools,
            &[2, 3, 4],
            "Placed with partners from {}+ schools",
        ),
        (
            "partnered_schools",
            &career.partnered_schools,
            &[3, 4, 5],
            "Partnered with debaters from {}+ different schools",
        ),
        (
            "partner_count",
            &partners,
            &[10, 15, 20],
            "Partnered with {}+ different people",
        ),
        (
            "winning_partners",
            &winning_partners,
            &[3, 4, 5],
            "Won tournaments with {}+ different people",
        ),
        (
            "winning_seasons",
            &career.winning_seasons,
            &[2, 3, 4],
            "Won tournaments in {}+ different seasons",
        ),
        ("wins", &wins, &[3, 5, 10], "Won {}+ tournaments"),
        (
            "top_speaks",
            &top_speaks,
            &[2, 3, 5, 8],
            "Won top speaker at {}+ tournaments",
        ),
        (
            "lost_finals",
            &career.lost_finals,
            &[3, 5, 8],
            "Lost in finals {}+ times",
        ),
        (
            "novice_awards",
            &career.novice_awards,
            &[6, 8, 10],
            "Earned {}+ novice speaker awards",
        ),
        (
            "novice_breaks",
            &career.novice_breaks,
            &[4, 5, 6],
            "Broke novice {}+ times",
        ),
    ] {
        catalog.measure(kind, person, records.len() as i64);
        // Track placements separately for near misses, but allow only one partner-school count.
        let topic = match kind {
            "partner_schools" => "partnered_schools",
            _ => kind,
        };
        for cutoff in cutoffs.iter().filter(|cutoff| **cutoff <= records.len()) {
            let key = format!("{kind}:{cutoff}");
            catalog.add_lazy(
                &key,
                || label.replace("{}", &cutoff.to_string()),
                Some(topic),
                person,
                records.iter().copied(),
                None,
            );
            catalog.set_minimum(&key, *cutoff);
        }
    }
}

/// Clues about what did not happen need records that would have shown it.
fn absence_clues(
    catalog: &mut Catalog,
    history: &History,
    person: &str,
    career: &Career,
    date: NaiveDate,
) {
    let broke = |id: &i64| career.team_places.contains_key(id);
    let without_break = career.varsity_awards.iter().filter(|(id, season)| {
        !broke(id)
            && recorded(history.breaks.get(&(**id, 1)), 4)
            // A first-year may have broken novice instead.
            && (career.first_season < **season || recorded(history.breaks.get(&(**id, 0)), 2))
    });
    let awarded =
        |id: &i64| career.novice_awards.contains(id) || career.varsity_awards.contains_key(id);
    let without_award = career.wins.iter().filter(|(id, division)| {
        !awarded(id) && recorded(history.speakers.get(&(**id, **division)), 5)
    });
    let mut final_win = None;
    if let Some(&last) = career.attended.values().max() {
        let finish = career
            .attended
            .iter()
            .filter(|(_, day)| **day == last)
            .filter_map(|(id, _)| Some((*career.team_places.get(id)?, *id)))
            .min();
        // Of the debaters who won and then sat out a year, about 1 in 14 came back.
        if last >= date.checked_sub_months(Months::new(12)).unwrap_or(date) {
            catalog.measure(WON_FINAL, person, STILL_COMPETING);
        } else if last >= NaiveDate::from_ymd_opt(FIRST_ROUNDS, 8, 1).unwrap_or(date) {
            catalog.measure(
                WON_FINAL,
                person,
                finish.map_or(UNPLACED, |(place, _)| -place),
            );
            final_win = finish.filter(|(place, _)| *place == 1).map(|(_, id)| id);
        }
    }
    for (key, label, tournaments) in [
        (
            AWARD_WITHOUT_BREAK,
            "Earned a varsity speaker award without breaking".to_owned(),
            without_break.map(|(id, _)| *id).collect::<Vec<_>>(),
        ),
        (
            WIN_WITHOUT_AWARD,
            "Won a tournament without a speaker award".to_owned(),
            without_award.map(|(id, _)| *id).collect(),
        ),
        (
            WON_FINAL,
            format!(
                "Won their final tournament since {FIRST_ROUNDS}–{:02}",
                (FIRST_ROUNDS + 1) % 100
            ),
            final_win.into_iter().collect(),
        ),
    ] {
        if !tournaments.is_empty() {
            catalog.add_lazy(key, || label, None, person, tournaments, None);
        }
    }
    let progress = |every| if every { EVERY_TIME } else { UNRECORDED };
    if !career.varsity_awards.is_empty() {
        let every = career.varsity_awards.keys().all(broke);
        catalog.measure(AWARD_WITHOUT_BREAK, person, progress(every));
    }
    if !career.wins.is_empty() {
        let every = career.wins.keys().all(awarded);
        catalog.measure(WIN_WITHOUT_AWARD, person, progress(every));
    }
}

pub(super) async fn load(
    conn: &mut AnyConnection,
    date: NaiveDate,
    progress: &[String],
) -> Result<Catalog, ApiError> {
    let end = date.year() - i32::from(date.month() < 8);
    let mut catalog = Catalog {
        progress: progress
            .iter()
            .map(|topic| (topic.clone(), HashMap::new()))
            .collect(),
        ..Default::default()
    };
    let mut history = History::default();
    profiles(conn, &mut catalog, &mut history, end).await?;
    let day = date.to_string();
    let recent_results_start = date.checked_sub_months(Months::new(36)).unwrap_or(date);
    team_results(conn, &day, recent_results_start, &mut catalog, &mut history).await?;
    let team_round_start = NaiveDate::from_ymd_opt(end - 3, 8, 1).unwrap_or(date);
    speaker_results(
        conn,
        &day,
        recent_results_start,
        team_round_start,
        &mut catalog,
        &mut history,
    )
    .await?;
    nationals_qualifications(conn, end, &mut catalog).await?;
    standings(conn, end, &mut catalog, &mut history).await?;
    let raw_tournaments: Vec<(i64, String, i64, i64)> = bulk::json_rows_1(
        conn,
        TOURNAMENT_DETAILS_SQLITE,
        TOURNAMENT_DETAILS_POSTGRES,
        &day,
    )
    .await?;
    let mut tournament_dates = HashMap::with_capacity(raw_tournaments.len());
    let mut weights = HashMap::with_capacity(raw_tournaments.len());
    for (id, date_str, teams, kind) in raw_tournaments {
        let parsed: NaiveDate = date_str.parse().map_err(|_| ApiError::InvalidStoredDate)?;
        tournament_dates.insert(id, parsed);
        weights.insert(id, tournament_weight(teams, kind));
    }
    bulk::int_pairs(
        conn,
        ATTENDANCE_SQLITE,
        ATTENDANCE_POSTGRES,
        |team, tournament| {
            if let Some(&event_date) = tournament_dates.get(&tournament) {
                for id in history.teams.get(&team).into_iter().flatten() {
                    if let Some(career) = history.careers.get_mut(&catalog.aliases[id]) {
                        career.attended.insert(tournament, event_date);
                    }
                }
            }
        },
    )
    .await?;
    let hidden = sqlx::query(HIDDEN)
        .fetch_all(conn)
        .await?
        .into_iter()
        .map(|row| Ok(person_key(row.try_get("id")?, row.try_get("alias_group")?)))
        .collect::<Result<HashSet<_>, sqlx::Error>>()?;
    let recent = date.checked_sub_months(Months::new(48)).unwrap_or(date);
    for (person, career) in &history.careers {
        career_clues(&mut catalog, &history, person, career);
        absence_clues(&mut catalog, &history, person, career, date);
        attendance_clues(&mut catalog, person, &career.attended);
        let latest = career.latest_season.unwrap_or(end);
        let span = latest - career.first_season.unwrap_or(end);
        let tournaments = career.attended.len();
        let mut rarity = rarity(
            end - latest,
            career.points.values().sum(),
            span,
            tournaments,
        );
        rarity.attendance = Some(Attendance {
            tournaments,
            weighted: None,
        });
        catalog.rarity.insert(person.clone(), rarity);
        if career
            .latest_tournament
            .is_some_and(|latest| latest >= recent)
        {
            catalog.recent.insert(person.clone());
            if career.top_ten && !hidden.contains(person) {
                for (partner, tournaments) in history.partners.get(person).into_iter().flatten() {
                    catalog.add(
                        Clue {
                            key: format!("partner:{person}"),
                            label: format!("Partnered with {}", career.name),
                            subject: Some(person.clone()),
                        },
                        None,
                        partner,
                        tournaments.iter().copied(),
                        None,
                    );
                }
            }
        }
    }
    let host_cutoff = date.checked_sub_months(Months::new(36)).unwrap_or(date);
    catalog.clues.retain(|_, clue| {
        clue.latest_host_result
            .is_none_or(|date| date >= host_cutoff)
    });
    for clue in catalog.clues.values_mut() {
        let division_encoded = match clue.kind().0 {
            "placement"
            | "speaker"
            | "top_speaker"
            | "hybrid"
            | TOURNAMENT_WIN
            | RECENT_TOP_SPEAKER
            | NOVICE_SPEAKER
            | TOP_SPEAKER_TEAM_ROUND
            | "wins"
            | "top_speaks"
            | "lost_finals"
            | "novice_awards"
            | "novice_breaks"
            | AWARD_WITHOUT_BREAK
            | WIN_WITHOUT_AWARD
            | WON_FINAL => Some(false),
            "both_divisions" => Some(true),
            _ => None,
        };
        if let Some(division_encoded) = division_encoded {
            clue.weighted_matches = clue
                .occurrences
                .iter()
                .map(|(person, matches)| {
                    let total = if division_encoded {
                        weighted_tournaments(
                            matches.as_slice().iter().map(|id| id.div_euclid(2)),
                            &weights,
                        )
                    } else {
                        weighted_tournaments(matches.as_slice().iter().copied(), &weights)
                    };
                    (person.clone(), total)
                })
                .collect();
        }
    }
    Ok(catalog)
}

#[cfg(test)]
mod tests;
