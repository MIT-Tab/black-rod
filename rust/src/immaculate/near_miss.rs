use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};
use sqlx::AnyPool;

use super::{
    Board, Guess, catalog,
    scoring::{Clue, WIDTH},
};
use crate::ApiError;

use super::catalog::{
    NOVICE_SPEAKER, RECENT_TOP_SPEAKER, TOP_SPEAKER_TEAM_FINALS, TOP_SPEAKER_TEAM_ROUND,
    TOURNAMENT_WIN,
};

const RANKS: &[&str] = &[
    "host",
    "event",
    "speaker",
    "SOTY",
    "TOTY",
    "top_speaker",
    TOP_SPEAKER_TEAM_ROUND,
    TOURNAMENT_WIN,
    RECENT_TOP_SPEAKER,
    NOVICE_SPEAKER,
];

// The answer key and the full-board review must judge each miss against the same
// snapshot. Only older boards need present-day records to infer clue membership.
pub(super) struct Review<'a> {
    board: &'a Board,
    pub(super) clues: [&'a Clue; 2],
    pub(super) guesses: Vec<&'a Guess>,
}

impl<'a> Review<'a> {
    pub(super) fn new(board: &'a Board, guesses: &'a [Guess], cell: usize) -> Self {
        Self {
            board,
            clues: [&board.rows[cell / WIDTH], &board.columns[cell % WIDTH]],
            guesses: guesses
                .iter()
                .filter(|g| g.cell == cell && g.score.is_none())
                .collect(),
        }
    }

    pub(super) fn approximate(&self) -> bool {
        self.board.clue_memberships.is_empty() && !self.guesses.is_empty()
    }

    pub(super) fn misses(&self, catalog: Option<&catalog::Catalog>) -> Vec<Value> {
        self.guesses
            .iter()
            .map(|guess| {
                let current = catalog
                    .and_then(|catalog| guess.debater_id.and_then(|id| catalog.aliases.get(&id)))
                    .unwrap_or(&guess.person);
                let matches = self.clues.map(|clue| {
                    if self.approximate() {
                        catalog?
                            .clues
                            .get(&clue.key)
                            .map(|category| category.people.contains(current))
                    } else {
                        self.board
                            .clue_memberships
                            .get(&clue.key)
                            .map(|people| people.contains(&guess.person))
                    }
                });
                let mut miss = json!({"name":guess.name, "matches":matches});
                if let Some(catalog) = catalog {
                    let details = std::array::from_fn::<_, 2, _>(|i| {
                        (matches[i] == Some(false))
                            .then(|| {
                                explain(&catalog.progress, threshold(&self.clues[i].key), current)
                            })
                            .flatten()
                    });
                    if details.iter().any(Option::is_some) {
                        miss["details"] = json!(details);
                    }
                }
                miss
            })
            .collect()
    }
}

pub(super) async fn load_catalog(
    pool: &AnyPool,
    board: &Board,
    reviews: &[Review<'_>],
    reconstruct_scores: bool,
) -> Result<Option<catalog::Catalog>, ApiError> {
    let mut needed = BTreeSet::new();
    for review in reviews {
        for clue in review.clues {
            if let Some((topic, _)) = threshold(&clue.key)
                && review.guesses.iter().any(|guess| {
                    !board
                        .clue_memberships
                        .get(&clue.key)
                        .is_some_and(|people| people.contains(&guess.person))
                })
            {
                needed.insert(topic.to_owned());
            }
        }
    }
    if needed.is_empty() && !reconstruct_scores && !reviews.iter().any(Review::approximate) {
        return Ok(None);
    }
    let mut conn = pool.acquire().await?;
    let topics: Vec<_> = needed.into_iter().collect();
    Ok(Some(catalog::load(&mut conn, board.date, &topics).await?))
}

fn count_labels(category: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match category {
        "speaks_seasons" => ("Varsity speaker awards in", "season", ""),
        "varsity_seasons" => ("Varsity placements in", "season", ""),
        "multiple_finals" => ("Varsity team finals in", "season", ""),
        "placed_hosts" => ("Varsity semis or better at", "host", " in one season"),
        "placed_partners" => ("Placed with", "partner", ""),
        "partner_schools" => ("Placed with partners from", "school", ""),
        "partnered_schools" => ("Partnered with debaters from", "school", ""),
        _ => return None,
    })
}

pub(super) fn threshold(key: &str) -> Option<(&str, i64)> {
    match key {
        "top_speaker" | RECENT_TOP_SPEAKER | TOURNAMENT_WIN => return Some((key, 1)),
        "multiple_finals" | TOP_SPEAKER_TEAM_FINALS => return Some((key, 2)),
        _ => (),
    }
    let (topic, cutoff) = key.rsplit_once(':')?;
    let category = topic.split(':').next()?;
    if RANKS.contains(&category) || count_labels(category).is_some() {
        Some((topic, cutoff.parse().ok()?))
    } else {
        None
    }
}

fn ordinal(value: i64) -> String {
    let suffix = match (value % 100, value % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{value}{suffix}")
}

pub(super) fn explain(
    progress: &HashMap<String, HashMap<String, i64>>,
    threshold: Option<(&str, i64)>,
    person: &str,
) -> Option<String> {
    let (topic, cutoff) = threshold?;
    let value = progress
        .get(topic)?
        .get(person)
        .copied()
        .unwrap_or_default();
    let category = topic.split(':').next()?;
    if RANKS.contains(&category) {
        let rank = -value;
        if rank <= cutoff {
            return None;
        }
        return Some(match category {
            "host" | "event" => match rank {
                1..=2 => "Reached finals".to_owned(),
                3..=4 => "Reached semifinals".to_owned(),
                5..=8 => "Reached quarterfinals".to_owned(),
                _ => format!("Best finish: {} place", ordinal(rank)),
            },
            "speaker" | "top_speaker" => format!("Best varsity speaker rank: {}", ordinal(rank)),
            NOVICE_SPEAKER => format!(
                "Best novice speaker rank in the qualifying seasons: {}",
                ordinal(rank)
            ),
            TOP_SPEAKER_TEAM_ROUND => format!(
                "Best team finish with a top-10 speaker award: {}",
                crate::standings::place_display(rank)
            ),
            TOURNAMENT_WIN => format!(
                "Best team finish in the last three years: {}",
                crate::standings::place_display(rank)
            ),
            RECENT_TOP_SPEAKER => {
                format!(
                    "Best speaker rank in the last three years: {}",
                    ordinal(rank)
                )
            }
            _ => format!("Best {category} rank: {}", ordinal(rank)),
        });
    }
    let (prefix, unit, suffix) = count_labels(category)?;
    let plural = if value == 1 { "" } else { "s" };
    (0 < value && value < cutoff).then(|| format!("{prefix} {value} {unit}{plural}{suffix}"))
}
