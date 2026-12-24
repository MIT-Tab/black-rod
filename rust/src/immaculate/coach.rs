//! Post-game analysis. The recorded play supplies the score and the published
//! board supplies the alternatives. Neither depends on a new board generation.
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
};

use serde_json::{Value, json};
use sqlx::AnyPool;
use tokio_stream::StreamExt;

use super::{AnswerProfile, Board, CELLS, Guess, answer_profiles, near_miss, scoring};
use crate::ApiError;

#[derive(Clone, Copy)]
struct Pick<'a> {
    profile: &'a AnswerProfile,
    score: i64,
    selected: bool,
    moved_from: Option<usize>,
}

impl Pick<'_> {
    fn data(self) -> Value {
        json!({"name":self.profile.name, "school":self.profile.school,
               "score":self.score, "selected":self.selected, "moved_from":self.moved_from})
    }
}

#[derive(Clone, Copy, Default)]
struct Lineup<'a> {
    score: i64,
    kept: usize,
    picks: [Option<Pick<'a>>; CELLS],
}

// Process each identity once. A mask records which squares have a pick. Visiting
// masks backwards prevents a single person from filling two squares in one pass.
fn best_lineup<'a>(options: &[Vec<Pick<'a>>]) -> Option<Lineup<'a>> {
    let mut by_person = BTreeMap::new();
    for (cell, choices) in options.iter().enumerate() {
        // At most eight higher-ranked people can be needed elsewhere.
        for pick in choices.iter().take(CELLS) {
            by_person
                .entry(&pick.profile.current_identity)
                .or_insert_with(Vec::new)
                .push((cell, *pick));
        }
    }
    let mut best = vec![None; 1 << CELLS];
    best[0] = Some(Lineup::default());
    for choices in by_person.values() {
        for mask in (0..best.len()).rev() {
            let Some(base) = best[mask] else { continue };
            for &(cell, pick) in choices {
                let next = mask | (1 << cell);
                if next == mask {
                    continue;
                }
                let score = base.score + pick.score;
                let kept = base.kept + usize::from(pick.selected);
                if best[next].is_none_or(|old| (score, kept) > (old.score, old.kept)) {
                    let mut lineup = Lineup {
                        score,
                        kept,
                        ..base
                    };
                    lineup.picks[cell] = Some(pick);
                    best[next] = Some(lineup);
                }
            }
        }
    }
    best.pop().flatten()
}

fn options<'a>(
    board: &Board,
    profiles: &'a [AnswerProfile],
    played: &BTreeMap<usize, &Guess>,
) -> Vec<Vec<Pick<'a>>> {
    // Keep one consistent profile per published person, even after a split.
    // A subsequent merge must also count as one debater, as in guess_issue.
    let mut people = HashMap::new();
    for profile in profiles {
        let entry = people.entry(&profile.person).or_insert(profile);
        if played.values().any(|g| g.debater_id == Some(profile.id)) {
            *entry = profile;
        }
    }
    let used: HashMap<_, _> = played
        .iter()
        .filter(|(_, g)| g.score.is_some_and(|score| score > 0))
        .map(|(&cell, g)| (&g.person, cell))
        .collect();
    board
        .answers
        .iter()
        .enumerate()
        .map(|(cell, scores)| {
            let mut choices: Vec<_> = scores
                .iter()
                .filter_map(|(person, &score)| {
                    let profile = *people.get(person)?;
                    let selected = played
                        .get(&cell)
                        .is_some_and(|g| g.person == *person && g.score == Some(score));
                    Some(Pick {
                        profile,
                        score,
                        selected,
                        moved_from: used.get(person).copied().filter(|&i| i != cell),
                    })
                })
                .collect();
            choices.sort_unstable_by_key(|p| (Reverse(p.score), !p.selected, p.profile.id));
            let mut seen = HashSet::new();
            choices.retain(|p| seen.insert(&p.profile.current_identity));
            choices
        })
        .collect()
}

fn best_swap<'a>(
    cell: usize,
    choices: &[Pick<'a>],
    played: &BTreeMap<usize, &Guess>,
    profiles: &[AnswerProfile],
) -> Option<Pick<'a>> {
    // Reveals also reserve a name. Misses on other squares do not.
    let mut used = HashSet::new();
    for (&other, guess) in played {
        if other != cell {
            used.insert(&guess.person);
            for profile in profiles {
                if profile.person == guess.person || Some(profile.id) == guess.debater_id {
                    used.insert(&profile.current_identity);
                }
            }
        }
    }
    choices.iter().copied().find(|pick| {
        !used.contains(&pick.profile.person) && !used.contains(&pick.profile.current_identity)
    })
}

// A "wrong" name can be a perfectly good answer elsewhere. Prefer the square
// where the player actually recovered it, then its highest published value.
fn other_fit(board: &Board, played: &BTreeMap<usize, &Guess>, miss: &Guess) -> Option<Value> {
    board.answers.iter().enumerate()
        .filter(|(cell, _)| *cell != miss.cell)
        .filter_map(|(cell, scores)| {
            let points = *scores.get(&miss.person)?;
            let recovered = played.get(&cell).is_some_and(|g| g.person == miss.person && g.score == Some(points));
            Some((cell, points, recovered))
        })
        .max_by_key(|&(cell, points, recovered)| (recovered, points, Reverse(cell)))
        .map(|(cell, points, recovered)| json!({"cell":cell, "points":points, "recovered":recovered}))
}

async fn comparison(
    pool: &AnyPool,
    board: &Board,
    viewer: i64,
    played: &BTreeMap<usize, &Guess>,
) -> Result<Option<Value>, ApiError> {
    let mut rows = sqlx::query_scalar::<_, String>(
        "SELECT CAST(guesses AS TEXT) FROM core_immaculategridplay WHERE board_id = $1 AND user_id <> $2"
    ).bind(board.id as i64).bind(viewer).fetch(pool);
    let mut scores = Vec::new();
    let mut solved = [0_usize; CELLS];
    let mut same_pick = [0_usize; CELLS];
    while let Some(row) = rows.next().await {
        let guesses: Vec<Guess> = serde_json::from_str(&row?)?;
        let total = scoring::breakdown(&guesses);
        if !total.finished {
            continue;
        }
        scores.push(total.score);
        for (cell, guess) in scoring::solved(&guesses) {
            if cell < CELLS && guess.score.is_some_and(|score| score > 0) {
                solved[cell] += 1;
                if played
                    .get(&cell)
                    .is_some_and(|g| g.score != Some(0) && g.person == guess.person)
                {
                    same_pick[cell] += 1;
                }
            }
        }
    }
    // Do not describe a single other player's choices as a trend.
    let n = scores.len();
    if n < 5 {
        return Ok(None);
    }
    scores.sort_unstable();
    let median = (scores[(n - 1) / 2] + scores[n / 2]) as f64 / 2.0;
    Ok(Some(
        json!({"count":n, "median":median, "solved":solved, "same_pick":same_pick}),
    ))
}

pub(super) async fn report(
    pool: &AnyPool,
    board: &Board,
    guesses: &[Guess],
    daily_viewer: Option<i64>,
    time_penalty: i64,
) -> Result<Value, ApiError> {
    let played = scoring::solved(guesses);
    let score = scoring::breakdown(guesses);
    let profiles = answer_profiles(pool, board, None).await?;
    let choices = options(board, &profiles, &played);
    let best = best_lineup(&choices).filter(|lineup| lineup.score >= score.rarity);
    let peers = match daily_viewer {
        Some(viewer) => comparison(pool, board, viewer, &played).await?,
        None => None,
    };
    let reviews: Vec<_> = (0..CELLS)
        .map(|cell| near_miss::Review::new(board, guesses, cell))
        .collect();
    let catalog = near_miss::load_catalog(pool, board, &reviews, false).await?;
    let mut cells = Vec::with_capacity(CELLS);
    for (cell, review) in reviews.iter().enumerate() {
        let answer = played.get(&cell).copied();
        let points = answer.and_then(|g| g.score).unwrap_or(0);
        let mut misses = review.misses(catalog.as_ref());
        for (miss, guess) in misses.iter_mut().zip(&review.guesses) {
            if let Some(fit) = other_fit(board, &played, guess) {
                miss["elsewhere"] = fit;
            }
        }
        let penalty = misses.len() as i64 * scoring::WRONG_GUESS_PENALTY;
        let swap = best_swap(cell, &choices[cell], &played, &profiles).filter(|p| p.score > points);
        let published = board.explanations.get(cell);
        let explanation = answer
            .filter(|_| points > 0)
            .and_then(|g| published?.get(&g.person));
        let swap_explanation = swap.and_then(|p| published?.get(&p.profile.person));
        let higher = choices[cell].iter().filter(|p| p.score > points).count();
        cells.push(json!({
            "clues":review.clues.map(|c| &c.label), "misses":misses, "approximate":review.approximate(),
            "answer":answer.map(|g| &g.name), "points":points, "penalty":penalty, "net":points-penalty,
            "tier":(points > 0).then(|| scoring::tier(points, board.best(cell))),
            "higher":higher, "available":choices[cell].len(), "explanation":explanation,
            "swap":swap.map(Pick::data), "swap_explanation":swap_explanation,
            "optimal":best.and_then(|lineup| lineup.picks[cell]).map(Pick::data),
        }));
    }
    Ok(json!({
        "score":score.score - time_penalty, "rarity":score.rarity, "penalty":score.penalty,
        "time_penalty":time_penalty, "maximum":best.map(|lineup| lineup.score),
        "peers":peers, "cells":cells
    }))
}

#[cfg(test)]
mod tests;
