//! Compare a published grid with the board rules using the evidence saved
//! when it was played, then check the same six clues and nine crossings
//! against today's catalogue. Draw cooldowns are strictly for scheduling.
use super::*;

/// Return one reason a board can no longer compete. Old grids can lack
/// membership lists, so only reject a crossing when its counts are known.
pub(in crate::immaculate) fn archive_reason(
    rows: &[Clue],
    columns: &[Clue],
    answers: &[HashMap<String, i64>],
    memberships: &HashMap<String, HashSet<String>>,
) -> Option<&'static str> {
    if rows.len() != WIDTH || columns.len() != WIDTH || answers.len() != WIDTH * WIDTH {
        return Some("Incomplete board");
    }
    let clues: Vec<_> = rows
        .iter()
        .chain(columns)
        .cloned()
        .map(Category::new)
        .collect();
    let items = choices(clues.iter());
    if let Some(reason) = layout_reason(&items) {
        return Some(reason);
    }
    for item in &items {
        if let Some(people) = memberships.get(item.key)
            && too_broad(item.key, people.len())
        {
            return Some("Too many matches for one clue");
        }
    }
    for (i, cell) in answers.iter().enumerate() {
        let row = &items[i / WIDTH];
        let column = &items[WIDTH + i % WIDTH];
        let partnered = row.is_partner || column.is_partner;
        if cell.len() > MAX_ANSWERS {
            return Some("Too many answers in a square");
        }
        if cell.len() < minimums(partnered).0 {
            return Some("Too few answers in a square");
        }
        if let (Some(a), Some(b)) = (memberships.get(row.key), memberships.get(column.key))
            && too_similar(partnered, cell.len(), a.len().min(b.len()))
        {
            return Some("Overlapping clues");
        }
    }
    None
}

fn layout_reason(items: &[ChooseItem<'_>]) -> Option<&'static str> {
    if items.iter().any(|item| item.key == "won_final") {
        return Some("Retired final tournament clue");
    }
    for (i, a) in items.iter().enumerate() {
        for b in &items[..i] {
            if a.slot.clashes(b.slot) {
                let shared = a.slot.groups & b.slot.groups;
                return Some(match shared {
                    0 if a.is_host => "Same host twice",
                    0 => "Repeated clue topic",
                    _ if shared & 1 != 0 => "Multiple “Won” clues",
                    _ => ONE_PER_BOARD[shared.trailing_zeros() as usize - 1].0,
                });
            }
        }
    }
    if items.iter().filter(|item| item.is_host).count() > MAX_HOSTS {
        return Some("Too many host clues");
    }
    if !items.iter().any(|item| item.key.starts_with("partner:")) {
        return Some("No named partner clue");
    }
    for axis in items.chunks_exact(WIDTH) {
        if axis.iter().filter(|item| item.is_partner).count() > 1 {
            return Some("Two partner clues on one side");
        }
        if axis.iter().all(|item| item.kind_id == axis[0].kind_id) {
            return Some("One clue type on an entire side");
        }
    }
    if distinct_kinds(std::array::from_fn(|i| items[i].kind_id)) < MIN_KINDS {
        return Some("Too few clue types");
    }
    None
}

/// Only evaluate the nine actual crossings per layout. No shuffle, cooldown or
/// search for a different arrangement of the same six clues is involved.
pub(in crate::immaculate) fn current_reasons(
    catalog: &Catalog,
    layouts: &[[String; 6]],
) -> Vec<Option<&'static str>> {
    let keys: HashSet<_> = layouts.iter().flatten().collect();
    let selected: Vec<_> = keys
        .iter()
        .filter_map(|key| catalog.clues.get(*key))
        .filter(|clue| clue_issue(clue, catalog).is_none())
        .collect();
    let index = candidates(catalog, &selected);
    let by_key: HashMap<_, _> = index.fast.iter().map(|item| (item.key, item)).collect();
    layouts
        .iter()
        .map(|layout| {
            if layout.iter().any(|key| !catalog.clues.contains_key(key)) {
                return Some("Clue no longer available");
            }
            let categories = choices(layout.iter().map(|key| &catalog.clues[key]));
            if let Some(reason) = layout_reason(&categories) {
                return Some(reason);
            }
            for key in layout {
                if !by_key.contains_key(key.as_str()) {
                    return clue_issue(&catalog.clues[key], catalog);
                }
            }
            for row in &layout[..WIDTH] {
                for column in &layout[WIDTH..] {
                    if let Some(reason) = crossing_issue(
                        by_key[row.as_str()],
                        by_key[column.as_str()],
                        &index.recent_bits,
                        &index.career_total,
                    ) {
                        return Some(reason);
                    }
                }
            }
            None
        })
        .collect()
}
