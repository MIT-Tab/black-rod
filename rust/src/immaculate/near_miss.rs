use std::collections::HashMap;

use super::catalog::{
    NOVICE_SPEAKER, RECENT_TOP_SPEAKER, TOP_SPEAKER_TEAM_FINALS, TOP_SPEAKER_TEAM_ROUND,
    TOURNAMENT_WIN,
};
use crate::standings::ordinal;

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

fn count_labels(category: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match category {
        "qualified" => ("Qualified for Nationals in", "season", ""),
        "qualified_consecutive" => ("Longest Nationals qualification streak was", "season", ""),
        "soty_climb" => ("Climbed", "place", " in SOTY between consecutive seasons"),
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
    if RANKS.contains(&category) || count_labels(category).is_some() || category == "qual_points" {
        Some((topic, cutoff.parse().ok()?))
    } else {
        None
    }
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
            "speaker" if matches!(topic, "speaker:Pro-Am" | "speaker:Nationals") => {
                format!("Best speaker rank across both divisions: {}", ordinal(rank))
            }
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
    if category == "qual_points" {
        let points = value as f64 / 4.0;
        return (points > 0.0 && points < cutoff as f64)
            .then(|| format!("Earned at most {points} qual points in one season"));
    }
    let (prefix, unit, suffix) = count_labels(category)?;
    let plural = if value == 1 { "" } else { "s" };
    (0 < value && value < cutoff).then(|| format!("{prefix} {value} {unit}{plural}{suffix}"))
}
