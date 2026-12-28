use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    Fields,
    graph::{Course, Graph, Page, Page::Debater},
};

const CHANGED: &str = "The race has moved on. You’re back at your current page.";
const COUNTDOWN_MS: i64 = 4_000;
pub(super) const UNAVAILABLE: &str = "That course is no longer available. Try a new pair.";

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Mode {
    #[default]
    Time,
    Links,
}

impl Mode {
    pub fn parse(fields: &Fields) -> Option<Self> {
        match fields.get("mode").map(String::as_str) {
            Some("time") | None => Some(Self::Time),
            Some("links") => Some(Self::Links),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Links => "links",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Time => "Fastest time",
            Self::Links => "Fewest links",
        }
    }
}

pub(super) struct Room {
    pub host: i64,
    pub guest: Option<i64>,
    pub game: Game,
    pub daily_day: Option<String>,
}

// Seat 0 is the host or solo player. Seat 1 is the invited player.
#[derive(Serialize, Deserialize, Default)]
pub(super) struct Game {
    pub solo: bool,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub ranked: bool,
    pub round: usize,
    pub ready: Option<usize>,
    pub wins: [usize; 2],
    pub run: Option<Run>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Run {
    pub course: Course,
    pub start_ms: i64,
    pub paths: [Vec<Page>; 2],
    #[serde(default)]
    pub arrivals: [Option<i64>; 2],
    pub finish: Option<Finish>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Finish {
    pub at_ms: i64,
    pub winner: usize,
    pub conceded: bool,
}

impl Game {
    pub fn start(&mut self, course: Course, start_ms: i64) {
        self.round += 1;
        self.ready = None;
        self.run = Some(Run {
            course,
            start_ms,
            paths: [vec![Debater(course.start)], vec![Debater(course.start)]],
            arrivals: [None; 2],
            finish: None,
        });
    }

    pub fn phase(&self, now: i64) -> &'static str {
        match &self.run {
            None => "waiting",
            Some(run) if run.finish.is_some() => "finished",
            Some(run) if now < run.start_ms => "countdown",
            Some(_) => "playing",
        }
    }

    pub fn clicks(&self, seat: usize) -> usize {
        self.run.as_ref().map_or(0, |run| run.paths[seat].len() - 1)
    }

    pub fn arrived(&self, seat: usize) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| run.arrivals[seat].is_some())
    }
}

impl Room {
    pub fn category(&self) -> &'static str {
        if self.daily_day.is_some() {
            "daily"
        } else if self.game.solo {
            "infinite"
        } else {
            "1v1"
        }
    }

    pub fn seat(&self, user: i64) -> Option<usize> {
        if self.host == user {
            Some(0)
        } else if self.guest == Some(user) {
            Some(1)
        } else {
            None
        }
    }

    pub fn can_join(&self) -> bool {
        !self.game.solo && self.guest.is_none()
    }

    // Never send a destination before the start, or a rival's route while
    // racing. Their clicks update in place without disrupting our own page.
    pub fn snapshot(&self, seat: usize, now: i64) -> Value {
        let game = &self.game;
        let mut phase = game.phase(now);
        if phase == "playing" && game.arrived(seat) {
            phase = "waiting_finish";
        }
        let clicks = game.clicks(seat);
        let version = format!(
            "{}-{phase}-{:?}-{clicks}-{}",
            game.round,
            game.ready,
            self.guest.is_some()
        );
        json!({
            "version":version, "now":now, "phase":phase, "round":game.round,
            "starts":game.run.as_ref().map(|run| run.start_ms),
            "clicks":clicks, "other_clicks":game.clicks(1-seat),
            "other_finished":game.arrived(1-seat), "mode":game.mode,
            "ready":game.ready == Some(seat), "other_ready":game.ready == Some(1-seat)
        })
    }

    pub fn apply(
        &mut self,
        user: i64,
        fields: &Fields,
        graph: &Graph,
        now: i64,
    ) -> Result<(), &'static str> {
        let action = fields.get("action").map(String::as_str);
        let Some(seat) = self.seat(user) else {
            if self.can_join() && action == Some("join") {
                self.guest = Some(user);
                self.game.ready = Some(1);
                return Ok(());
            }
            return Err("This invitation is no longer available.");
        };
        let game = &mut self.game;
        let number = |key: &str| fields.get(key).and_then(|s| s.parse().ok());
        if number("round") != Some(game.round) {
            return Err(CHANGED);
        }
        let phase = game.phase(now);
        if matches!(phase, "waiting" | "finished") && self.guest.is_some() {
            match action {
                Some("cancel") if game.ready == Some(seat) => game.ready = None,
                Some("ready") if game.ready == Some(1 - seat) => {
                    let course = graph.course(Uuid::new_v4()).ok_or(UNAVAILABLE)?;
                    game.start(course, now + COUNTDOWN_MS);
                }
                Some("ready") => game.ready = Some(seat),
                _ => return Err(CHANGED),
            }
            return Ok(());
        }
        if phase != "playing" || game.arrived(seat) || number("clicks") != Some(game.clicks(seat)) {
            return Err(CHANGED);
        }
        let run = game.run.as_mut().ok_or(CHANGED)?;
        let conceded = action == Some("concede");
        let winner = if conceded {
            1 - seat
        } else {
            if graph.links(Debater(run.course.goal)).is_empty() {
                return Err(UNAVAILABLE);
            }
            let path = &mut run.paths[seat];
            let current = *path.last().ok_or(UNAVAILABLE)?;
            let key = fields.get("go").ok_or(CHANGED)?;
            let next = graph
                .links(current)
                .iter()
                .find(|page| page.key() == *key)
                .ok_or("That link isn’t on this page.")?;
            path.push(*next);
            if *next != Debater(run.course.goal) {
                return Ok(());
            }
            run.arrivals[seat] = Some(now);
            if !game.solo && game.mode == Mode::Links {
                // The first route is locked. Equal lengths go to the player
                // whose finish was accepted first, even in the same millisecond.
                if run.arrivals[1 - seat].is_none() {
                    return Ok(());
                }
                if run.paths[seat].len() < run.paths[1 - seat].len() {
                    seat
                } else {
                    1 - seat
                }
            } else {
                seat
            }
        };
        run.finish = Some(Finish {
            at_ms: now,
            winner,
            conceded,
        });
        if !game.solo {
            game.wins[winner] += 1;
        }
        Ok(())
    }
}

impl Run {
    pub fn elapsed(&self, seat: usize) -> Option<i64> {
        let finish = self.finish.as_ref();
        // Older rooms recorded just the winning timestamp.
        self.arrivals[seat]
            .or_else(|| {
                finish
                    .filter(|end| !end.conceded && end.winner == seat)
                    .map(|end| end.at_ms)
            })
            .map(|end| (end - self.start_ms).max(0))
    }

    // Retracing a link still costs a click. Collapse immediate reversals only
    // to determine the next Back button, never in the recorded route.
    pub fn back(&self, seat: usize) -> Option<Page> {
        let mut stack = Vec::new();
        for &page in &self.paths[seat] {
            if stack.len() > 1 && stack[stack.len() - 2] == page {
                stack.pop();
            } else {
                stack.push(page);
            }
        }
        stack.pop();
        stack.pop()
    }
}
