pub(crate) fn team_points_for_size(teams: i64, place: i64, ghost: bool) -> f64 {
    if place < 0 || teams < 8 {
        return 0.0;
    }
    if teams < 16 {
        return match place {
            1 => 8.0,
            2 => 4.0,
            _ => 0.0,
        };
    }
    let semi = place < 5 || (place == 5 && ghost);
    if teams < 72 {
        let step = ((teams - 16) / 8) as f64;
        return match place {
            1 => 12.0 + step,
            2 => 8.0 + step,
            _ if semi => 3.0 + 0.75 * step,
            _ if place < 9 || ghost => 0.5 * step,
            _ => 0.0,
        };
    }
    let quarter = place < 9 || (place == 9 && ghost);
    let octo = place < 17 || ghost;
    let points = if teams < 80 {
        [19.0, 15.0, 8.25, 3.5, 0.75]
    } else {
        [20.0, 16.0, 9.0, 4.0, 1.5]
    };
    match place {
        1 => points[0],
        2 => points[1],
        _ if semi => points[2],
        _ if quarter => points[3],
        _ if octo => points[4],
        _ => 0.0,
    }
}

pub(crate) fn speaker_points_for_size(teams: i64, place: i64) -> f64 {
    let first = match teams {
        ..=7 => 0.0,
        8..=15 => 8.0,
        16..=79 => (12 + (teams - 16) / 8) as f64,
        _ => 20.0,
    };
    (first - 2.5 * (place - 1) as f64).max(0.0)
}

pub(crate) fn novice_points_for_size(novices: i64, place: i64) -> f64 {
    let first = (10 + novices.div_euclid(8)).min(20) as f64;
    (first - 2.5 * (place - 1) as f64).max(0.0)
}

pub(crate) fn online_points(place: i64) -> f64 {
    match place {
        1 => 12.5,
        2 => 10.0,
        ..=4 => 7.5,
        5..=8 => 5.0,
        9..=16 => 2.5,
        17..=32 => 1.25,
        _ => 0.0,
    }
}

pub(crate) fn historical_qualification_bar(season: &str) -> Option<f64> {
    Some(match season {
        "2025" => 11.5,
        "2024" | "2022" => 10.5,
        "2023" => 9.0,
        "2019" => 16.75,
        "2018" | "2016" => 18.5,
        "2017" => 19.5,
        "2015" => 14.25,
        "2012" => 15.0,
        "2007" | "2008" | "2009" | "2010" | "2011" | "2013" | "2014" => 14.0,
        _ => return None,
    })
}

/// The qualification-by-points bar for a season such as "2017" or "2017-18".
/// Seasons without a historical entry, including the current one, use 12.
pub(crate) fn qualification_bar(season: &str) -> f64 {
    historical_qualification_bar(season.split('-').next().unwrap_or_default()).unwrap_or(12.0)
}

#[cfg(test)]
mod tests;
