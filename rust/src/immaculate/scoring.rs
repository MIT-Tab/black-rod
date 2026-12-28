use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::generate::ScoreExplanation;

pub(super) const WIDTH: usize = 3;
pub(super) const CELLS: usize = WIDTH * WIDTH;
const WRONG_GUESS_PENALTY: i64 = 5;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Guess {
    pub(super) cell: usize,
    pub(super) person: String,
    pub(super) debater_id: Option<i64>,
    pub(super) name: String,
    pub(super) score: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Clue {
    pub(super) key: String,
    pub(super) label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) subject: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Board {
    pub(super) id: u128,
    pub(super) date: NaiveDate,
    pub(super) rows: Vec<Clue>,
    pub(super) columns: Vec<Clue>,
    pub(super) answers: Vec<HashMap<String, i64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) explanations: Vec<HashMap<String, ScoreExplanation>>,
    pub(super) aliases: HashMap<i64, String>,
    pub(super) clue_memberships: HashMap<String, HashSet<String>>,
}

impl Board {
    pub(super) fn valid_shape(&self) -> bool {
        self.rows.len() == WIDTH && self.columns.len() == WIDTH && self.answers.len() == CELLS
    }

    fn best(&self, cell: usize) -> Option<i64> {
        self.answers.get(cell)?.values().copied().max()
    }

    pub(super) fn person(&self, id: i64, group: Option<i64>) -> String {
        self.aliases
            .get(&id)
            .cloned()
            .unwrap_or_else(|| person_key(id, group))
    }
}

pub(super) fn person_key(id: i64, group: Option<i64>) -> String {
    group
        .filter(|group| *group != 0)
        .map_or_else(|| format!("d{id}"), |group| format!("a{group}"))
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Tier {
    key: &'static str,
    label: &'static str,
    emoji: &'static str,
    minimum: i64,
    maximum: i64,
}

pub(super) const TIERS: [Tier; 5] = [
    Tier {
        key: "common",
        label: "Common",
        emoji: "🟩",
        minimum: 1,
        maximum: 24,
    },
    Tier {
        key: "uncommon",
        label: "Uncommon",
        emoji: "🟦",
        minimum: 25,
        maximum: 49,
    },
    Tier {
        key: "rare",
        label: "Rare",
        emoji: "🟪",
        minimum: 50,
        maximum: 74,
    },
    Tier {
        key: "epic",
        label: "Epic",
        emoji: "🟧",
        minimum: 75,
        maximum: 89,
    },
    Tier {
        key: "galaxy",
        label: "Galaxy",
        emoji: "🌌",
        minimum: 90,
        maximum: 100,
    },
];

pub(super) fn tier(score: i64, best: Option<i64>) -> Tier {
    let band = if Some(score) == best {
        score.max(50)
    } else {
        score
    };
    TIERS
        .iter()
        .rev()
        .copied()
        .find(|tier| band >= tier.minimum)
        .unwrap_or(TIERS[0])
}

pub(super) fn solved(guesses: &[Guess]) -> BTreeMap<usize, &Guess> {
    guesses
        .iter()
        .filter(|guess| guess.score.is_some())
        .map(|guess| (guess.cell, guess))
        .collect()
}

pub(super) fn missed(guesses: &[Guess]) -> BTreeMap<usize, Vec<&Guess>> {
    let mut cells = BTreeMap::<usize, Vec<_>>::new();
    for guess in guesses.iter().filter(|guess| guess.score.is_none()) {
        cells.entry(guess.cell).or_default().push(guess);
    }
    cells
}

// A live duel exposes square totals, never the underlying guesses or IDs.
// A review uses the frozen board to color successful picks like the player's own grid.
pub(super) fn duel_squares(guesses: &[Guess], review: Option<&Board>) -> Value {
    let correct = solved(guesses);
    let misses = missed(guesses);
    let squares: Vec<_> = (0..CELLS)
        .map(|i| {
            let pick = correct.get(&i);
            let penalty = misses.get(&i).map_or(0, Vec::len) as i64 * WRONG_GUESS_PENALTY;
            let mut square =
                json!({"points":pick.and_then(|guess| guess.score), "penalty":penalty});
            if let (Some(board), Some(guess)) = (review, pick)
                && let Some(score) = guess.score
            {
                square["name"] = json!(guess.name);
                square["tier"] = json!(tier(score, board.best(i)).key);
            }
            square
        })
        .collect();
    json!(squares)
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Score {
    pub(super) attempts: usize,
    pub(super) finished: bool,
    pub(super) rarity: i64,
    pub(super) penalty: i64,
    pub(super) best: Option<i64>,
    pub(super) worst: Option<i64>,
    pub(super) score: i64,
}

pub(super) fn breakdown(guesses: &[Guess]) -> Score {
    let solved = solved(guesses);
    let scores = || {
        solved
            .values()
            .filter_map(|guess| guess.score)
            .filter(|score| *score > 0)
    };
    let rarity = scores().sum();
    let penalty =
        guesses.iter().filter(|guess| guess.score.is_none()).count() as i64 * WRONG_GUESS_PENALTY;
    Score {
        attempts: guesses
            .iter()
            .filter(|guess| guess.score != Some(0))
            .count(),
        finished: solved.len() == CELLS,
        rarity,
        penalty,
        best: scores().max(),
        worst: scores().min(),
        score: rarity - penalty,
    }
}

pub(super) fn guess_issue(
    guesses: &[Guess],
    attempts: usize,
    cell: usize,
    people: &HashSet<String>,
    profile_ids: &HashSet<i64>,
) -> Option<&'static str> {
    if guesses.len() != attempts {
        return Some("Your grid was updated. Choose a square to continue.");
    }
    for guess in guesses {
        if guess.cell == cell && guess.score.is_some() {
            return Some("That square is already solved.");
        }
        let already_used = people.contains(&guess.person)
            || guess.debater_id.is_some_and(|id| profile_ids.contains(&id));
        if already_used && (guess.score.is_some() || guess.cell == cell) {
            return Some("You’ve already used that debater.");
        }
    }
    None
}

pub(super) fn grid(board: &Board, guesses: &[Guess], infinite: bool) -> Value {
    let correct = solved(guesses);
    let misses = missed(guesses);
    let breakdown = breakdown(guesses);
    let finished = correct.len() == CELLS;
    let given_up = correct
        .values()
        .filter(|guess| guess.score == Some(0))
        .count();
    let solved = correct.len() - given_up;
    let rows = board.rows.iter().enumerate().map(|(row, clue)| {
        let cells: Vec<_> = board.columns.iter().enumerate().map(|(column, clue)| {
            let index = row * WIDTH + column;
            let answer = correct.get(&index).and_then(|guess| {
                let score = guess.score?;
                Some(json!({"name":guess.name, "score":score, "tier":tier(score, board.best(index))}))
            });
            json!({"index":index, "column":clue.label, "answer":answer,
                "miss_count":misses.get(&index).map_or(0, Vec::len)})
        }).collect();
        json!({"label": clue.label, "cells": cells})
    }).collect::<Vec<_>>();
    let miss_names: BTreeMap<_, Vec<_>> = misses
        .iter()
        .map(|(cell, items)| (*cell, items.iter().map(|guess| &guess.name).collect()))
        .collect();
    let mut text = vec![format!(
        "APDA Immaculate Grid · {}",
        if infinite {
            "Infinite mode".to_owned()
        } else {
            board.date.to_string()
        }
    )];
    for row in 0..WIDTH {
        let squares: Vec<_> = (row * WIDTH..(row + 1) * WIDTH)
            .map(|index| {
                correct
                    .get(&index)
                    .and_then(|guess| guess.score)
                    .map_or_else(
                        || "⬜ —".to_owned(),
                        |score| {
                            if score == 0 {
                                "⬜ 0".to_owned()
                            } else {
                                format!("{} {score}", tier(score, board.best(index)).emoji)
                            }
                        },
                    )
            })
            .collect();
        text.push(squares.join(" | "));
    }
    text.push(format!("{}/9 solved · {} points", solved, breakdown.score));
    text.push(format!(
        "{} guesses · {} penalty points",
        breakdown.attempts, breakdown.penalty
    ));
    json!({
        "day":board.date.to_string(), "board_id":board.id.to_string(), "columns":board.columns, "rows":rows,
        "miss_names":miss_names, "solved":solved, "given_up":given_up, "finished":finished, "can_view_boards":finished,
        "moves":guesses.len(), "attempts":breakdown.attempts, "rarity":breakdown.rarity, "penalty":breakdown.penalty, "best":breakdown.best,
        "worst":breakdown.worst, "score":breakdown.score, "share_results":text.join("\n"), "rarity_tiers":TIERS,
        "latest_guess":guesses.last(), "infinite":infinite,
    })
}

#[cfg(test)]
mod tests;
