//! A race page is a subset of the links on a public APDA record. The buttons,
//! move validation and shortest-route search all use this same adjacency list.
use std::{
    collections::{HashMap, VecDeque, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{AnyPool, Row};

use crate::{
    ApiError, AppState,
    schedule::season_display,
    standings::{ordinal, tournament_place},
    team_profile::read_transaction,
};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub(super) enum Page {
    School(i64),
    Debater(i64),
    Tournament(i64),
    Team(i64),
}
use Page::*;

impl Page {
    fn parts(self) -> (&'static str, i64) {
        match self {
            Debater(id) => ("debaters", id),
            Team(id) => ("teams", id),
            School(id) => ("schools", id),
            Tournament(id) => ("tournaments", id),
        }
    }

    pub(super) fn key(self) -> String {
        let (kind, id) = self.parts();
        format!("{kind}/{id}")
    }

    fn section(self, destination: Self) -> &'static str {
        match destination {
            School(_) => "School",
            Debater(_) if matches!(self, Debater(_)) => "Partners",
            Debater(_) if matches!(self, Tournament(_)) => "Award winners",
            Debater(_) => "Debaters",
            Tournament(_) if matches!(self, School(_)) => "Hosted tournaments",
            Tournament(_) => "Tournament results",
            Team(_) => "Teams",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Course {
    pub start: i64,
    pub goal: i64,
}

#[derive(Default)]
struct Record {
    name: String,
    detail: String,
    school: Option<i64>,
    season: Option<i32>,
    links: Vec<Page>,
}

#[derive(Default)]
pub(crate) struct Graph {
    pages: HashMap<Page, Record>,
    starters: Vec<i64>,
    awards: HashMap<(Page, Page), Vec<String>>,
}

pub(super) async fn cached(state: &AppState) -> Result<Arc<Graph>, ApiError> {
    let key = (
        state.page_html_generation(),
        crate::search::generation(state).await,
    );
    state
        .link_race
        .try_get_with(key, async { Graph::load(&state.pool).await.map(Arc::new) })
        .await
        .map_err(|error| {
            eprintln!("Link Race records unavailable: {error:?}");
            ApiError::Database
        })
}

fn division(code: i64) -> &'static str {
    if code == 0 { "Novice" } else { "Varsity" }
}

impl Graph {
    fn add(&mut self, page: Page, name: String, season: Option<i32>) {
        if !name.trim().is_empty() {
            self.pages.insert(
                page,
                Record {
                    name,
                    detail: season.map(season_display).unwrap_or_default(),
                    season,
                    ..Record::default()
                },
            );
        }
    }

    fn link(&mut self, a: Page, b: Page) {
        if a != b && self.pages.contains_key(&a) && self.pages.contains_key(&b) {
            self.pages.get_mut(&a).unwrap().links.push(b);
            self.pages.get_mut(&b).unwrap().links.push(a);
        }
    }

    async fn load(pool: &AnyPool) -> Result<Self, ApiError> {
        let mut tx = read_transaction(pool).await?;
        let mut graph = Self::default();
        for (id, name) in sqlx::query_as(
            "SELECT CAST(id AS BIGINT), name FROM core_school
             WHERE NOT temporary AND NOT synthetic AND NOT recovered",
        )
        .fetch_all(&mut *tx)
        .await?
        {
            graph.add(School(id), name, None);
        }
        let primary = crate::affiliations::primary(&mut tx, None).await?;
        // Do not turn a hidden clue (including a linked name), an unverified
        // historical match, or a temporary/synthetic record into a game page.
        for row in sqlx::query(
            "WITH hidden AS (
                SELECT d.id, d.alias_group_id FROM core_immaculategridhiddendebater h
                JOIN core_debater d ON d.id=h.debater_id
             )
             SELECT CAST(d.id AS BIGINT), TRIM(d.first_name || ' ' || d.last_name),
                    CAST(d.school_id AS BIGINT), d.latest_season
             FROM core_debater d WHERE NOT d.synthetic AND NOT d.temporary AND NOT d.recovered
               AND NOT EXISTS (SELECT 1 FROM hidden h WHERE h.id=d.id OR h.alias_group_id=d.alias_group_id)"
        ).fetch_all(&mut *tx).await? {
            let profile = row.try_get(0)?;
            let page = Debater(profile);
            let season = row.try_get::<Option<&str>, _>(3)?.and_then(|s| s.parse().ok());
            graph.add(page, row.try_get(1)?, season);
            if let Some(id) = row.try_get::<Option<i64>, _>(2)?
                && let Some(school) = graph.pages.get(&School(id))
            {
                // This label is about the person. Keep the actual route to their recorded school.
                let name = primary.get(&profile)
                    .and_then(|s| graph.pages.get(&School(s.id)))
                    .unwrap_or(school).name.clone();
                if let Some(person) = graph.pages.get_mut(&page) {
                    person.school = Some(id);
                    person.detail = season.map_or_else(|| name.clone(), |year| format!("{name} · {}", season_display(year)));
                }
                graph.link(page, School(id));
            }
        }
        for (id, name, season) in sqlx::query_as::<_, (i64, String, String)>(
            "SELECT CAST(id AS BIGINT), name, season FROM core_tournament WHERE NOT recovered",
        )
        .fetch_all(&mut *tx)
        .await?
        {
            graph.add(Tournament(id), name, season.parse().ok());
        }
        for (event, school) in sqlx::query_as(
            "SELECT CAST(id AS BIGINT), CAST(host_id AS BIGINT) FROM core_tournament WHERE host_id IS NOT NULL
             UNION SELECT CAST(tournament_id AS BIGINT), CAST(school_id AS BIGINT) FROM core_tournament_co_hosts"
        ).fetch_all(&mut *tx).await? {
            graph.link(Tournament(event), School(school));
        }
        // Match the partnership network's redaction rule. Exclude a whole
        // team if its roster could identify an excluded person.
        let mut rosters: HashMap<i64, (String, Vec<Page>)> = HashMap::new();
        for (id, name, member) in sqlx::query_as::<_, (i64, String, i64)>(
            "SELECT CAST(t.id AS BIGINT), t.name, CAST(m.debater_id AS BIGINT)
             FROM core_team_debaters m JOIN core_team t ON t.id=m.team_id
             WHERE NOT t.synthetic AND NOT t.recovered AND NOT EXISTS (
                 SELECT 1 FROM core_teamresult r JOIN core_teamresult_hidden_from_debaters h
                 ON h.teamresult_id=r.id WHERE r.team_id=t.id)
             ORDER BY t.id, m.debater_id",
        )
        .fetch_all(&mut *tx)
        .await?
        {
            rosters
                .entry(id)
                .or_insert_with(|| (name, vec![]))
                .1
                .push(Debater(member));
        }
        rosters.retain(|_, (_, members)| members.iter().all(|m| graph.pages.contains_key(m)));
        for (&id, (name, members)) in &rosters {
            graph.add(Team(id), name.clone(), None);
            let names = members
                .iter()
                .map(|p| graph.pages[p].name.as_str())
                .collect::<Vec<_>>()
                .join(" & ");
            if let Some(team) = graph.pages.get_mut(&Team(id)) {
                team.detail = names;
            }
            for (index, &person) in members.iter().enumerate() {
                graph.link(Team(id), person);
                for &other in &members[..index] {
                    graph.link(person, other);
                }
            }
        }
        for row in sqlx::query(
            "SELECT CAST(team_id AS BIGINT), CAST(tournament_id AS BIGINT),
                    CAST(place AS BIGINT), CAST(type_of_place AS BIGINT),
                    CAST(CASE WHEN ghost_points THEN 1 ELSE 0 END AS BIGINT)
             FROM core_teamresult WHERE place>0 AND type_of_place IN (0,1)
             ORDER BY type_of_place DESC, place",
        )
        .fetch_all(&mut *tx)
        .await?
        {
            let team = row.try_get(0)?;
            let event = Tournament(row.try_get(1)?);
            if let Some((_, members)) = rosters.get(&team)
                && let Some(record) = graph.pages.get(&event)
            {
                let division = division(row.try_get(3)?);
                let place = if row.try_get::<i64, _>(4)? != 0 {
                    "Alternate".to_owned()
                } else {
                    tournament_place(row.try_get(2)?, &record.detail)
                };
                let award = format!("{division} team · {place}");
                graph.award(Team(team), event, award.clone());
                for &member in members {
                    graph.award(member, event, award.clone());
                }
            }
        }
        for row in sqlx::query(
            "SELECT CAST(debater_id AS BIGINT), CAST(tournament_id AS BIGINT),
                    CAST(place AS BIGINT), CAST(type_of_place AS BIGINT),
                    CAST(CASE WHEN tie THEN 1 ELSE 0 END AS BIGINT)
             FROM core_speakerresult WHERE NOT hidden_from_profile AND place>0 AND type_of_place IN (0,1)
             ORDER BY type_of_place DESC, place"
        ).fetch_all(&mut *tx).await? {
            let division = division(row.try_get(3)?);
            let place = ordinal(row.try_get(2)?);
            let tie = if row.try_get::<i64,_>(4)? != 0 { " (tie)" } else { "" };
            graph.award(Debater(row.try_get(0)?), Tournament(row.try_get(1)?),
                        format!("{division} speaker · {place}{tie}"));
        }
        tx.commit().await?;
        graph.prepare();
        Ok(graph)
    }

    fn award(&mut self, page: Page, event: Page, award: String) {
        if !self.pages.contains_key(&page) || !self.pages.contains_key(&event) {
            return;
        }
        self.link(page, event);
        self.awards.entry((page, event)).or_default().push(award);
    }

    fn prepare(&mut self) {
        for record in self.pages.values_mut() {
            record.links.sort_unstable();
            record.links.dedup();
        }
        // Two different tournament pages give the opening player a choice
        // besides their school. Count pages, not awards at the same event.
        let mut active = Vec::new();
        for (&page, record) in &self.pages {
            if let Debater(id) = page
                && record.school.is_some()
            {
                let mut events = record
                    .links
                    .iter()
                    .filter(|p| matches!(p, Tournament(_)))
                    .filter_map(|p| self.pages[p].season);
                if let Some(first) = events.next()
                    && let Some(rest) = events.max()
                {
                    active.push((id, first.max(rest)));
                }
            }
        }
        // Use the last five seasons in this archive. Older pages are still
        // valid steps and shared pairs stay playable as the current year changes.
        if let Some(newest) = active.iter().map(|(_, year)| *year).max() {
            self.starters = active
                .into_iter()
                .filter_map(|(id, year)| (year > newest - 5).then_some(id))
                .collect();
        }
        self.starters.sort_unstable();
    }

    pub(super) fn links(&self, page: Page) -> &[Page] {
        self.pages.get(&page).map_or(&[], |p| &p.links)
    }

    fn search(&self, start: Page, goal: Option<Page>) -> HashMap<Page, (Page, usize)> {
        let mut previous = HashMap::from([(start, (start, 0))]);
        let mut queue = VecDeque::from([(start, 0)]);
        while let Some((page, distance)) = queue.pop_front() {
            if goal.is_none() && distance == 5 {
                break;
            }
            for &next in self.links(page) {
                if let std::collections::hash_map::Entry::Vacant(entry) = previous.entry(next) {
                    entry.insert((page, distance + 1));
                    if Some(next) == goal {
                        return previous;
                    }
                    queue.push_back((next, distance + 1));
                }
            }
        }
        previous
    }

    pub(super) fn shortest(&self, course: Course) -> Option<Vec<Page>> {
        let start = Debater(course.start);
        let goal = Debater(course.goal);
        if start == goal || self.links(start).is_empty() || self.links(goal).is_empty() {
            return None;
        }
        let previous = self.search(start, Some(goal));
        let mut path = vec![goal];
        while *path.last()? != start {
            path.push(previous.get(path.last()?)?.0);
        }
        path.reverse();
        Some(path)
    }

    pub(super) fn course(&self, seed: impl Hash) -> Option<Course> {
        let n = self.starters.len();
        if n < 2 {
            return None;
        }
        let mut hash = DefaultHasher::new();
        seed.hash(&mut hash);
        let offset = hash.finish() as usize % n;
        // Skip disconnected starts without doing an unbounded number of
        // traversals on an incomplete archive.
        for i in 0..n.min(8) {
            let start = self.starters[(offset + i) % n];
            let previous = self.search(Debater(start), None);
            let goals: Vec<_> = self
                .starters
                .iter()
                .copied()
                .filter(|&id| {
                    let goal = Debater(id);
                    self.pages[&goal].school != self.pages[&Debater(start)].school
                        && matches!(previous.get(&goal), Some((_, 3..=5)))
                })
                .collect();
            if !goals.is_empty() {
                start.hash(&mut hash);
                return Some(Course {
                    start,
                    goal: goals[hash.finish() as usize % goals.len()],
                });
            }
        }
        None
    }

    pub(super) fn summary(&self, page: Page) -> Value {
        let Some(record) = self.pages.get(&page) else {
            return json!({"name":"Unavailable record"});
        };
        json!({"key":page.key(), "name":record.name, "detail":record.detail,
               "season":record.season.map(season_display)})
    }

    pub(super) fn record(&self, page: Page) -> Value {
        let (schools, mut links): (Vec<_>, Vec<_>) = self
            .links(page)
            .iter()
            .copied()
            .partition(|key| matches!(key, School(_)));
        let mut data = self.summary(page);
        data["schools"] = json!(
            schools
                .iter()
                .map(|&school| self.summary(school))
                .collect::<Vec<_>>()
        );
        data["tournament"] = json!(matches!(page, Tournament(_)));

        links.sort_by(|a, b| {
            let left = &self.pages[a];
            let right = &self.pages[b];
            if page.section(*a) == page.section(*b) {
                right
                    .season
                    .cmp(&left.season)
                    .then_with(|| left.name.cmp(&right.name))
            } else {
                a.cmp(b)
            }
        });
        let sections: Vec<_> = links
            .chunk_by(|a, b| page.section(*a) == page.section(*b))
            .map(|group| {
                let by_year = matches!(page, School(_)) && matches!(group[0], Debater(_));
                let items: Vec<_> = group
                    .iter()
                    .map(|&next| {
                        let mut item = self.summary(next);
                        let key = if matches!(page, Tournament(_)) {
                            (next, page)
                        } else {
                            (page, next)
                        };
                        if let Some(awards) = self.awards.get(&key) {
                            item["awards"] = json!(awards);
                            // The tournament date is already in the heading.
                            if matches!(page, Tournament(_))
                                && let Some(id) = self.pages[&next].school
                            {
                                item["detail"] = json!(self.pages[&School(id)].name);
                            }
                        }
                        item
                    })
                    .collect();
                json!({"title":page.section(group[0]), "items":items, "by_year":by_year})
            })
            .collect();
        data["sections"] = json!(sections);
        data
    }
}
