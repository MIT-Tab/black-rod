use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicUsize, Ordering},
};

use chrono::NaiveDate;
use ring::digest::{SHA512, digest};
use serde::{Deserialize, Serialize};

use super::{
    catalog::{
        AWARD_WITHOUT_BREAK, CareerRarity, Catalog, Category, OTY_AWARDS, PARTNERS_TOGETHER,
        RECENT_TOP_SPEAKER, TOP_FIVE_NOVICE_SPEAKER, TOP_SPEAKER_TEAM_FINALS, TOURNAMENT_WIN,
        WIN_WITHOUT_AWARD, WON_LAST_PLACEMENT,
    },
    scoring::{Board, Clue, WIDTH},
};

const CATEGORY_COOLDOWN: i64 = 21;
const PAIR_COOLDOWN: i64 = 100;
// Tournament hosts are the most common clues by far. Leave room for other kinds.
const MAX_HOSTS: usize = 3;
// Two clues that nearly always go together make a square with one real clue.
const MAX_SHARED_PERCENT: usize = 80;
const MAX_ANSWERS: usize = 100;
const MIN_KINDS: usize = 4;
/// All-time clues worth asking although more than 500 people fit them.
const BROAD: &[&str] = &[
    TOP_SPEAKER_TEAM_FINALS,
    "speaker:Pro-Am:5",
    AWARD_WITHOUT_BREAK,
    WIN_WITHOUT_AWARD,
    WON_LAST_PLACEMENT,
    PARTNERS_TOGETHER,
    "novice_breaks:4",
    "winning_seasons:2",
];
/// A board has room for one clue from each group. Entries are clue kinds, topics or keys, and a
/// clue can be in several groups. Clues that say "Won" form one more group.
const ONE_PER_BOARD: &[(&str, &[&str])] = &[
    (
        "Multiple time clues",
        &[
            "first",
            "latest",
            "affiliated",
            TOURNAMENT_WIN,
            RECENT_TOP_SPEAKER,
            TOP_FIVE_NOVICE_SPEAKER,
            "top_speaker_team_round:4",
            "top_speaker_team_round:8",
            "top_speaker_team_round:16",
        ],
    ),
    (
        "Multiple top speaker clues",
        &[
            "top_speaker",
            RECENT_TOP_SPEAKER,
            "both_divisions",
            "top_speaks",
        ],
    ),
    (
        "Multiple novice clues",
        &[
            TOP_FIVE_NOVICE_SPEAKER,
            "novice_awards",
            "novice_breaks",
            "event:Novice",
        ],
    ),
    (
        "Multiple year-end award clues",
        &["SOTY", "TOTY", "soty_climb", OTY_AWARDS],
    ),
    (
        "Multiple partner counts",
        &[
            "placed_partners",
            "partner_schools",
            "partnered_schools",
            "partner_count",
            "winning_partners",
            PARTNERS_TOGETHER,
        ],
    ),
    (
        "Multiple attendance clues",
        &[
            "attendance_semester",
            "attendance_year",
            "attendance_career",
        ],
    ),
    (
        "Multiple season counts",
        &[
            "speaks_seasons",
            "varsity_seasons",
            "multiple_finals",
            "winning_seasons",
        ],
    ),
    (
        "Multiple qualification clues",
        &[
            "qualified",
            "qualified_consecutive",
            "qual_points",
            "school_qual_leader",
        ],
    ),
    (
        "Multiple name clues",
        &["first_initial", "last_initial", "matching_initials"],
    ),
];
const POINT_CURVE: &[(f64, f64)] = &[
    (0.0, 0.0),
    (25.0, 30.0),
    (35.0, 45.0),
    (50.0, 65.0),
    (65.0, 85.0),
    (75.0, 95.0),
    (100.0, 100.0),
];

pub(super) struct HistoryBoard {
    pub(super) date: NaiveDate,
    pub(super) rows: Vec<Clue>,
    pub(super) columns: Vec<Clue>,
}

// CPython seeds MT19937 with the integer represented by the bytes of the calendar
// seed and its SHA-512 digest. Using its shuffle preserves the published boards.
struct PythonRandom {
    words: [u32; 624],
    index: usize,
}

impl PythonRandom {
    fn seed_words(words: &[u32]) -> Self {
        let mut result = Self {
            words: [0; 624],
            index: 624,
        };
        result.words[0] = 19650218;
        for i in 1..624 {
            let previous = result.words[i - 1];
            result.words[i] = 1812433253_u32
                .wrapping_mul(previous ^ (previous >> 30))
                .wrapping_add(i as u32);
        }
        let mut i = 1;
        let mut j = 0;
        for _ in 0..624.max(words.len()) {
            let previous = result.words[i - 1];
            result.words[i] = (result.words[i]
                ^ 1664525_u32.wrapping_mul(previous ^ (previous >> 30)))
            .wrapping_add(words[j])
            .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                result.words[0] = result.words[623];
                i = 1;
            }
            if j >= words.len() {
                j = 0;
            }
        }
        for _ in 0..623 {
            let previous = result.words[i - 1];
            result.words[i] = (result.words[i]
                ^ 1566083941_u32.wrapping_mul(previous ^ (previous >> 30)))
            .wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                result.words[0] = result.words[623];
                i = 1;
            }
        }
        result.words[0] = 0x80000000;
        result
    }

    fn string(value: &str) -> Self {
        let bytes = [value.as_bytes(), digest(&SHA512, value.as_bytes()).as_ref()].concat();
        let words: Vec<_> = bytes
            .rchunks(4)
            .map(|chunk| {
                chunk
                    .iter()
                    .fold(0_u32, |word, byte| (word << 8) | u32::from(*byte))
            })
            .collect();
        Self::seed_words(&words)
    }

    fn integer(value: u128) -> Self {
        let words: Vec<_> = value
            .to_le_bytes()
            .chunks_exact(4)
            .map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap()))
            .collect();
        let last = words
            .iter()
            .rposition(|value| *value != 0)
            .unwrap_or_default();
        Self::seed_words(&words[..=last])
    }

    fn next(&mut self) -> u32 {
        if self.index == 624 {
            for i in 0..624 {
                let value = (self.words[i] & 0x80000000) | (self.words[(i + 1) % 624] & 0x7fffffff);
                self.words[i] = self.words[(i + 397) % 624]
                    ^ (value >> 1)
                    ^ if value & 1 != 0 { 0x9908b0df } else { 0 };
            }
            self.index = 0;
        }
        let mut value = self.words[self.index];
        self.index += 1;
        value ^= value >> 11;
        value ^= (value << 7) & 0x9d2c5680;
        value ^= (value << 15) & 0xefc60000;
        value ^ (value >> 18)
    }

    fn below(&mut self, upper: usize) -> usize {
        let width = upper.ilog2() + 1;
        loop {
            let draw = (self.next() >> (32 - width)) as usize;
            if draw < upper {
                return draw;
            }
        }
    }

    fn shuffle<T>(&mut self, values: &mut [T]) {
        for index in (1..values.len()).rev() {
            values.swap(index, self.below(index + 1));
        }
    }
}

fn pair<'a>(first: &'a str, second: &'a str) -> Pair<'a> {
    if first <= second {
        (first, second)
    } else {
        (second, first)
    }
}

type Pair<'a> = (&'a str, &'a str);

fn cooldowns(day: NaiveDate, history: &[HistoryBoard]) -> (HashSet<&str>, HashSet<Pair<'_>>) {
    let mut clues = HashSet::new();
    let mut pairs = HashSet::new();
    for old in history {
        let distance = (day - old.date).num_days().abs();
        if distance <= CATEGORY_COOLDOWN {
            clues.extend(
                old.rows
                    .iter()
                    .chain(&old.columns)
                    .map(|clue| clue.key.as_str()),
            );
        }
        if distance <= PAIR_COOLDOWN {
            for row in &old.rows {
                for column in &old.columns {
                    pairs.insert(pair(&row.key, &column.key));
                }
            }
        }
    }
    (clues, pairs)
}

fn minimums(partnered: bool) -> (usize, usize) {
    if partnered { (5, 3) } else { (15, 10) }
}

fn partner(clue: &Category) -> bool {
    matches!(clue.kind().0, "partner" | "partner_school")
}

/// Whether an entry of the lists above means this clue.
fn named(clue: &Category, name: &str) -> bool {
    [clue.kind().0, &clue.topic, &clue.display.key].contains(&name)
}

fn groups(clue: &Category) -> u32 {
    let mut mask = u32::from(clue.display.label.starts_with("Won "));
    for (i, (_, members)) in ONE_PER_BOARD.iter().enumerate() {
        if members.iter().any(|name| named(clue, name)) {
            mask |= 1 << (i + 1);
        }
    }
    mask
}

fn too_broad(key: &str, count: usize) -> bool {
    count > 500 && !BROAD.contains(&key)
}

fn too_similar(partnered: bool, overlap: usize, smaller: usize) -> bool {
    !partnered && overlap * 100 > MAX_SHARED_PERCENT * smaller
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct ClueFrequency {
    matches: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minimum_matches: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    weighted_matches: Option<f64>,
    discount: f64,
}

fn clue_discount(clue: &Category, frequency: f64) -> f64 {
    let minimum = clue.minimum_matches.max(1) as f64;
    let ratio = (frequency / minimum).max(1.0);
    if ratio > 1.0 {
        (if partner(clue) { 8.0 } else { 2.0 }) * ratio.log2()
    } else {
        0.0
    }
}

fn clue_frequency(clue: &Category, person: &str) -> ClueFrequency {
    let matches = clue.frequency(person);
    let weighted_matches = clue.weighted_matches.get(person).copied();
    let frequency = weighted_matches.unwrap_or(matches);
    ClueFrequency {
        matches: matches as usize,
        minimum_matches: (clue.minimum_matches > 1).then_some(clue.minimum_matches),
        weighted_matches,
        discount: clue_discount(clue, frequency),
    }
}

fn adjusted_rarity(career: CareerRarity, [row, column]: [ClueFrequency; 2]) -> f64 {
    career.total() - (row.discount + column.discount)
}

fn top_two(scores: impl Iterator<Item = f64>) -> (f64, f64, f64) {
    let (mut best, mut second, mut minimum) = (f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY);
    for score in scores {
        if score > best {
            second = best;
            best = score;
        } else if score > second {
            second = score;
        }
        minimum = minimum.min(score);
    }
    (best, second, minimum)
}

fn curve(raw: f64) -> f64 {
    let raw = raw.max(0.0);
    POINT_CURVE
        .windows(2)
        .find_map(|pair| {
            let [(lo, left), (hi, right)] = [pair[0], pair[1]];
            (raw <= hi).then(|| left + (right - left) * (raw - lo) / (hi - lo))
        })
        .unwrap_or(100.0)
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct ScoreExplanation {
    career: CareerRarity,
    frequencies: [ClueFrequency; 2],
    raw: f64,
    curved: f64,
    floor: f64,
    cap: i64,
}

impl ScoreExplanation {
    pub(super) fn score(&self) -> i64 {
        (self.curved.max(self.floor).round_ties_even() as i64).min(self.cap)
    }
}

pub(super) fn answer_explanations(
    catalog: &Catalog,
    row: &Category,
    column: &Category,
) -> HashMap<String, ScoreExplanation> {
    let scores: Vec<_> = row
        .people
        .intersection(&column.people)
        .map(|person| {
            let career = catalog.rarity[person];
            let frequencies = [clue_frequency(row, person), clue_frequency(column, person)];
            let raw = adjusted_rarity(career, frequencies);
            (person, career, frequencies, raw)
        })
        .collect();
    let (best, second, _) = top_two(scores.iter().map(|(_, _, _, raw)| *raw));
    let floors: Vec<_> = [(best, 35.0), (second, 25.0)]
        .into_iter()
        .filter(|(anchor, target)| curve(*anchor) < *target)
        .collect();
    scores
        .into_iter()
        .map(|(person, career, frequencies, raw)| {
            let floor = floors
                .iter()
                .map(|(anchor, target)| target - 2.0 * (anchor - raw).max(0.0))
                .fold(1.0, f64::max);
            (
                person.clone(),
                ScoreExplanation {
                    career,
                    frequencies,
                    raw,
                    curved: curve(raw),
                    floor,
                    cap: if raw >= 100.0 { 100 } else { 99 },
                },
            )
        })
        .collect()
}

type Triple<'a> = [&'a str; WIDTH];

/// What a clue uses up on a board. No two clues can share a topic or a group.
#[derive(Clone, Copy)]
struct Slot {
    topic: u32,
    groups: u32,
}

impl Slot {
    fn new<'a>(clue: &'a Category, topics: &mut HashMap<&'a str, u32>) -> Self {
        let next = topics.len() as u32;
        Self {
            topic: *topics.entry(clue.topic.as_str()).or_insert(next),
            groups: groups(clue),
        }
    }

    fn clashes(self, other: Self) -> bool {
        self.topic == other.topic || self.groups & other.groups != 0
    }
}

struct ChooseItem<'a> {
    key: &'a str,
    slot: Slot,
    kind_id: u32,
    is_partner: bool,
    is_placement: bool,
    is_host: bool,
}

fn choices<'a>(clues: impl Iterator<Item = &'a Category>) -> Vec<ChooseItem<'a>> {
    let mut topics = HashMap::new();
    let mut kind_ids: HashMap<(&str, &str), u32> = HashMap::new();
    clues
        .map(|clue| {
            let key = clue.display.key.as_str();
            let kind = clue.kind();
            let next_kind = kind_ids.len() as u32;
            let kind_id = *kind_ids.entry(kind).or_insert(next_kind);
            ChooseItem {
                key,
                slot: Slot::new(clue, &mut topics),
                kind_id,
                is_partner: partner(clue),
                is_placement: kind.0 == "placement",
                is_host: clue.topic.starts_with("host:"),
            }
        })
        .collect()
}

fn distinct_kinds(kinds: [u32; 6]) -> usize {
    let mut unique = [0_u32; 6];
    let mut count = 0;
    for kind in kinds {
        if !unique[..count].contains(&kind) {
            unique[count] = kind;
            count += 1;
        }
    }
    count
}

fn columns_fast(
    items: &[ChooseItem<'_>],
    common_bits: &[u64],
    rows: [usize; WIDTH],
    scratch_primary: &mut Vec<usize>,
    scratch_secondary: &mut Vec<usize>,
) -> Option<[usize; WIDTH]> {
    let row_slots = rows.map(|row| items[row].slot);
    let hosts = |clues: &[usize]| clues.iter().filter(|clue| items[**clue].is_host).count();
    let host_room = MAX_HOSTS.saturating_sub(hosts(&rows));
    let rk0 = items[rows[0]].kind_id;
    let rk1 = items[rows[1]].kind_id;
    let rk2 = items[rows[2]].kind_id;
    let row_has_non_placement = !items[rows[0]].is_placement
        || !items[rows[1]].is_placement
        || !items[rows[2]].is_placement;
    scratch_primary.clear();
    scratch_secondary.clear();
    for (word_idx, &word) in common_bits.iter().enumerate() {
        let mut w = word;
        while w != 0 {
            let bit = w.trailing_zeros() as usize;
            w &= w - 1;
            let idx = (word_idx << 6) | bit;
            let item = &items[idx];
            if row_slots.iter().any(|row| row.clashes(item.slot)) {
                continue;
            }
            if item.kind_id == rk0 || item.kind_id == rk1 || item.kind_id == rk2 {
                scratch_secondary.push(idx);
            } else {
                scratch_primary.push(idx);
            }
        }
    }
    scratch_primary.extend_from_slice(scratch_secondary);
    let candidates = scratch_primary.as_slice();
    if candidates.len() < WIDTH {
        return None;
    }
    for (i, &first) in candidates.iter().enumerate() {
        let a = &items[first];
        for (j, &second) in candidates.iter().enumerate().skip(i + 1) {
            let b = &items[second];
            if a.slot.clashes(b.slot) || (a.is_partner && b.is_partner) {
                continue;
            }
            let ab_partner = a.is_partner || b.is_partner;
            let ab_same_kind = a.kind_id == b.kind_id;
            let ab_non_placement = row_has_non_placement || !a.is_placement || !b.is_placement;
            for &third in candidates.iter().skip(j + 1) {
                let c = &items[third];
                if c.slot.clashes(a.slot)
                    || c.slot.clashes(b.slot)
                    || (c.is_partner && ab_partner)
                    || (ab_same_kind && a.kind_id == c.kind_id)
                {
                    continue;
                }
                if (ab_non_placement || !c.is_placement)
                    && hosts(&[first, second, third]) <= host_room
                    && distinct_kinds([rk0, rk1, rk2, a.kind_id, b.kind_id, c.kind_id]) >= MIN_KINDS
                {
                    return Some([first, second, third]);
                }
            }
        }
    }
    None
}

fn choose<'a>(
    catalog: &'a Catalog,
    neighbors: HashMap<&'a str, HashSet<&'a str>>,
    rng: &mut PythonRandom,
) -> Option<(Triple<'a>, Triple<'a>)> {
    let mut keys: Vec<_> = neighbors
        .iter()
        .filter(|(_, links)| links.len() >= WIDTH)
        .map(|(key, _)| *key)
        .collect();
    keys.sort_unstable();
    rng.shuffle(&mut keys);
    let n = keys.len();
    let order: HashMap<&str, usize> = keys
        .iter()
        .enumerate()
        .map(|(index, &key)| (key, index))
        .collect();
    let items = choices(keys.iter().map(|key| &catalog.clues[*key]));
    let words = n.div_ceil(64);
    let mut adj_bits = vec![vec![0_u64; words]; n];
    for (idx, &key) in keys.iter().enumerate() {
        let bits = &mut adj_bits[idx];
        for &neighbor in &neighbors[key] {
            if let Some(&n_idx) = order.get(neighbor) {
                bits[n_idx >> 6] |= 1_u64 << (n_idx & 63);
            }
        }
    }
    let mut partners = Vec::new();
    let mut others = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        if item.is_partner {
            if item.key.starts_with("partner:") {
                partners.push(idx);
            }
        } else {
            others.push(idx);
        }
    }
    let mut shared_bits = vec![0_u64; words];
    let mut common_bits = vec![0_u64; words];
    let mut scratch_primary = Vec::new();
    let mut scratch_secondary = Vec::new();
    for &first in &partners {
        let a = &items[first];
        let a_bits = &adj_bits[first];
        for (index, &second) in others.iter().enumerate() {
            let b = &items[second];
            if a.slot.clashes(b.slot) {
                continue;
            }
            let b_bits = &adj_bits[second];
            let mut shared_count = 0_usize;
            for w in 0..words {
                let v = a_bits[w] & b_bits[w];
                shared_bits[w] = v;
                shared_count += v.count_ones() as usize;
            }
            if shared_count < WIDTH {
                continue;
            }
            for &third in &others[index + 1..] {
                let c = &items[third];
                if c.slot.clashes(a.slot) || c.slot.clashes(b.slot) || c.kind_id == a.kind_id {
                    continue;
                }
                let c_bits = &adj_bits[third];
                let mut common_count = 0_usize;
                for w in 0..words {
                    let v = shared_bits[w] & c_bits[w];
                    common_bits[w] = v;
                    common_count += v.count_ones() as usize;
                }
                if common_count < WIDTH {
                    continue;
                }
                if let Some(cols) = columns_fast(
                    &items,
                    &common_bits,
                    [first, second, third],
                    &mut scratch_primary,
                    &mut scratch_secondary,
                ) {
                    let row_keys = [a.key, b.key, c.key];
                    let col_keys = [items[cols[0]].key, items[cols[1]].key, items[cols[2]].key];
                    return Some(if rng.next() >> 31 != 0 {
                        (col_keys, row_keys)
                    } else {
                        (row_keys, col_keys)
                    });
                }
            }
        }
    }
    None
}

struct FastCandidate<'a> {
    key: &'a str,
    slot: Slot,
    is_partner: bool,
    people_count: usize,
    bits: Vec<u64>,
    partner_subject_pid: Option<usize>,
    partner_school_bits: Option<Vec<u64>>,
    discounts: HashMap<usize, f64>,
}

fn crossing_issue(
    first: &FastCandidate<'_>,
    second: &FastCandidate<'_>,
    recent_bits: &[u64],
    career_total: &[f64],
) -> Option<&'static str> {
    if first.slot.clashes(second.slot) {
        return Some("Repeated clue topic");
    }
    if let (Some(pid), Some(school_bits)) = (first.partner_subject_pid, &second.partner_school_bits)
        && ((school_bits[pid >> 6] >> (pid & 63)) & 1) != 0
    {
        return Some("Named partner and their school");
    }
    if let (Some(pid), Some(school_bits)) = (second.partner_subject_pid, &first.partner_school_bits)
        && ((school_bits[pid >> 6] >> (pid & 63)) & 1) != 0
    {
        return Some("Named partner and their school");
    }
    let partnered = first.is_partner || second.is_partner;
    let (minimum, recent) = minimums(partnered);
    let mut overlap = 0_usize;
    let mut recent_count = 0_usize;
    for ((&a, &b), &r) in first.bits.iter().zip(&second.bits).zip(recent_bits) {
        let both = a & b;
        if both != 0 {
            overlap += both.count_ones() as usize;
            if overlap > MAX_ANSWERS {
                return Some("Too many answers in a square");
            }
            recent_count += (both & r).count_ones() as usize;
        }
    }
    if overlap < minimum {
        return Some("Too few answers in a square");
    }
    if recent_count < recent {
        return Some("Too few recent answers in a square");
    }
    if too_similar(
        partnered,
        overlap,
        first.people_count.min(second.people_count),
    ) {
        return Some("Overlapping clues");
    }
    let (mut best, mut second_best, mut min_score) =
        (f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY);
    let has_da = !first.discounts.is_empty();
    let has_db = !second.discounts.is_empty();
    for (word_index, (&a, &b)) in first.bits.iter().zip(&second.bits).enumerate() {
        let mut both = a & b;
        while both != 0 {
            let bit = both.trailing_zeros() as usize;
            both &= both - 1;
            let pid = (word_index << 6) | bit;
            let da = if has_da {
                first.discounts.get(&pid).copied().unwrap_or(0.0)
            } else {
                0.0
            };
            let db = if has_db {
                second.discounts.get(&pid).copied().unwrap_or(0.0)
            } else {
                0.0
            };
            let score = career_total[pid] - (da + db);
            if score > best {
                second_best = best;
                best = score;
            } else if score > second_best {
                second_best = score;
            }
            min_score = min_score.min(score);
        }
    }
    (!(best >= 20.0 && second_best >= 15.0 && min_score < best))
        .then_some("Too little variety in answer scores")
}

fn clue_issue(clue: &Category, catalog: &Catalog) -> Option<&'static str> {
    let (minimum, recent) = minimums(partner(clue));
    if too_broad(&clue.display.key, clue.people.len()) {
        return Some("Too many matches for one clue");
    }
    if clue.people.len() < minimum {
        return Some("Too few matches for one clue");
    }
    (clue
        .people
        .intersection(&catalog.recent)
        .take(recent)
        .count()
        < recent)
        .then_some("Too few recent matches for one clue")
}

struct Candidates<'a> {
    fast: Vec<FastCandidate<'a>>,
    recent_bits: Vec<u64>,
    career_total: Vec<f64>,
}

// Build the same index for a fresh draw or just the clues needed by saved boards.
fn candidates<'a>(catalog: &'a Catalog, candidates: &[&'a Category]) -> Candidates<'a> {
    let mut person_ids: HashMap<&str, usize> = HashMap::with_capacity(catalog.rarity.len());
    let mut career_total: Vec<f64> = Vec::with_capacity(catalog.rarity.len());
    for clue in candidates {
        for person in &clue.people {
            if !person_ids.contains_key(person.as_str()) {
                let id = career_total.len();
                person_ids.insert(person.as_str(), id);
                career_total.push(catalog.rarity[person].total());
            }
        }
        if let Some(subject) = clue.display.key.strip_prefix("partner:")
            && !person_ids.contains_key(subject)
        {
            let id = career_total.len();
            person_ids.insert(subject, id);
            // A partner can also answer other clues. Use their actual rarity
            // regardless of whether this subject or an answer was indexed first.
            career_total.push(
                catalog
                    .rarity
                    .get(subject)
                    .map_or(0.0, |career| career.total()),
            );
        }
    }
    let words = career_total.len().div_ceil(64);
    let mut recent_bits = vec![0_u64; words];
    for person in &catalog.recent {
        if let Some(&pid) = person_ids.get(person.as_str()) {
            recent_bits[pid >> 6] |= 1_u64 << (pid & 63);
        }
    }
    let mut topics = HashMap::new();
    let fast: Vec<FastCandidate<'_>> = candidates
        .iter()
        .map(|clue| {
            let key = clue.display.key.as_str();
            let is_partner = partner(clue);
            let mut bits = vec![0_u64; words];
            let mut discounts = HashMap::new();
            for person in &clue.people {
                let pid = person_ids[person.as_str()];
                bits[pid >> 6] |= 1_u64 << (pid & 63);
                let frequency = clue
                    .weighted_matches
                    .get(person)
                    .copied()
                    .unwrap_or_else(|| clue.frequency(person));
                let discount = clue_discount(clue, frequency);
                if discount > 0.0 {
                    discounts.insert(pid, discount);
                }
            }
            let partner_subject_pid = key
                .strip_prefix("partner:")
                .and_then(|person| person_ids.get(person).copied());
            let partner_school_bits = key
                .strip_prefix("partner_school:")
                .and_then(|school| catalog.clues.get(&format!("school:{school}")))
                .map(|affiliation| {
                    let mut sbits = vec![0_u64; words];
                    for person in &affiliation.people {
                        if let Some(&pid) = person_ids.get(person.as_str()) {
                            sbits[pid >> 6] |= 1_u64 << (pid & 63);
                        }
                    }
                    sbits
                });
            FastCandidate {
                key,
                slot: Slot::new(clue, &mut topics),
                is_partner,
                people_count: clue.people.len(),
                bits,
                partner_subject_pid,
                partner_school_bits,
                discounts,
            }
        })
        .collect();
    Candidates {
        fast,
        recent_bits,
        career_total,
    }
}

pub(super) fn build(
    date: NaiveDate,
    catalog: Catalog,
    history: &[HistoryBoard],
    practice: Option<u128>,
) -> Option<Board> {
    let (blocked_clues, blocked_pairs) = cooldowns(date, history);
    let selected: Vec<_> = catalog
        .clues
        .values()
        .filter(|clue| {
            !blocked_clues.contains(clue.display.key.as_str())
                && clue_issue(clue, &catalog).is_none()
        })
        .collect();
    let Candidates {
        fast,
        recent_bits,
        career_total,
    } = candidates(&catalog, &selected);
    let has_blocked = !blocked_pairs.is_empty();
    let mut blocked_indices: HashSet<(usize, usize)> = HashSet::new();
    if has_blocked {
        let key_to_idx: HashMap<&str, usize> = fast
            .iter()
            .enumerate()
            .map(|(i, item)| (item.key, i))
            .collect();
        for &(a, b) in &blocked_pairs {
            if let (Some(&ia), Some(&ib)) = (key_to_idx.get(a), key_to_idx.get(b)) {
                let (lo, hi) = if ia < ib { (ia, ib) } else { (ib, ia) };
                blocked_indices.insert((lo, hi));
            }
        }
    }
    let mut links = HashMap::<&str, HashSet<&str>>::new();
    let total = fast.len();
    let workers = if total >= 64 {
        std::thread::available_parallelism()
            .map(|n| n.get().min(16))
            .unwrap_or(1)
    } else {
        1
    };
    if workers <= 1 {
        for (index, first) in fast.iter().enumerate() {
            for (offset, second) in fast[index + 1..].iter().enumerate() {
                let other = index + 1 + offset;
                if (blocked_indices.is_empty() || !blocked_indices.contains(&(index, other)))
                    && crossing_issue(first, second, &recent_bits, &career_total).is_none()
                {
                    links.entry(first.key).or_default().insert(second.key);
                    links.entry(second.key).or_default().insert(first.key);
                }
            }
        }
    } else {
        let next_index = AtomicUsize::new(0);
        let matches: Vec<Vec<(&str, &str)>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let next_index = &next_index;
                    let fast = &fast;
                    let blocked_indices = &blocked_indices;
                    let recent_bits = &recent_bits;
                    let career_total = &career_total;
                    scope.spawn(move || {
                        let mut local = Vec::new();
                        loop {
                            let start = next_index.fetch_add(4, Ordering::Relaxed);
                            if start >= total {
                                break;
                            }
                            let end = (start + 4).min(total);
                            for index in start..end {
                                let first = &fast[index];
                                for (offset, second) in fast[index + 1..].iter().enumerate() {
                                    let other = index + 1 + offset;
                                    if (blocked_indices.is_empty()
                                        || !blocked_indices.contains(&(index, other)))
                                        && crossing_issue(first, second, recent_bits, career_total)
                                            .is_none()
                                    {
                                        local.push((first.key, second.key));
                                    }
                                }
                            }
                        }
                        local
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("grid compatibility worker"))
                .collect()
        });
        for chunk in matches {
            for (a, b) in chunk {
                links.entry(a).or_default().insert(b);
                links.entry(b).or_default().insert(a);
            }
        }
    }
    let mut seed = practice.map_or_else(
        || PythonRandom::string(&format!("black-rod-immaculate-grid:{date}")),
        PythonRandom::integer,
    );
    let (rows, columns) = choose(&catalog, links, &mut seed)?;
    let explanations: Vec<_> = rows
        .iter()
        .flat_map(|row| {
            let catalog = &catalog;
            columns.iter().map(move |column| {
                answer_explanations(catalog, &catalog.clues[*row], &catalog.clues[*column])
            })
        })
        .collect();
    let answers = explanations
        .iter()
        .map(|cell| {
            cell.iter()
                .map(|(person, explanation)| (person.clone(), explanation.score()))
                .collect()
        })
        .collect();
    let eligible: HashSet<_> = explanations.iter().flat_map(|cell| cell.keys()).collect();
    let aliases = catalog
        .aliases
        .iter()
        .filter(|(_, person)| eligible.contains(person))
        .map(|(id, person)| (*id, person.clone()))
        .collect();
    let clue_memberships = rows
        .iter()
        .chain(&columns)
        .map(|key| ((*key).to_owned(), catalog.clues[*key].people.clone()))
        .collect();
    Some(Board {
        id: practice.unwrap_or(0),
        date,
        rows: rows
            .iter()
            .map(|key| catalog.clues[*key].display.clone())
            .collect(),
        columns: columns
            .iter()
            .map(|key| catalog.clues[*key].display.clone())
            .collect(),
        answers,
        explanations,
        aliases,
        clue_memberships,
    })
}

mod archive;
pub(super) use archive::{archive_reason, current_reasons};

#[cfg(test)]
mod tests;
