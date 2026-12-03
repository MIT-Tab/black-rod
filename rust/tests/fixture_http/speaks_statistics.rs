use std::collections::BTreeMap;

use axum::{Router, http::StatusCode};
use rust_decimal::Decimal;
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::json;
use sqlx::AnyPool;

use crate::support::{self, Browser, profile, school, tournament};

const PAGE: &str = "/core/admin/speaks-stats/";

async fn ballot(pool: &AnyPool, event: i64, number: i64, gov: i64, opp: i64, winner: i64) -> i64 {
    sqlx::query_scalar("INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
        VALUES ($1,$2,$3,$4,$5,'','manual','{}','','prelim') RETURNING CAST(id AS BIGINT)")
        .bind(number).bind(winner).bind(gov).bind(opp).bind(event).fetch_one(pool).await.unwrap()
}

async fn score(pool: &AnyPool, round: i64, person: i64, speaks: f64, rank: i64, panel: i64) {
    sqlx::query("INSERT INTO core_roundstats (speaks,ranks,debater_id,round_id,metadata,score_index,source_status,stage)
        VALUES ($1,$2,$3,$4,'{}',$5,'','prelim')").bind(speaks).bind(rank).bind(person).bind(round).bind(panel).execute(pool).await.unwrap();
}

async fn read_statistics(browser: &Browser, app: &Router) -> String {
    let report = browser.get(app, PAGE).await;
    assert_eq!(report.0, StatusCode::OK);
    report.2
}

fn metrics(markup: &str) -> BTreeMap<String, Vec<String>> {
    let doc = Html::parse_document(markup);
    let rows = Selector::parse(".speaks-statistics-table tbody tr").unwrap();
    let heading = Selector::parse("th").unwrap();
    let cells = Selector::parse("td").unwrap();
    doc.select(&rows)
        .map(|row| {
            let label = row
                .select(&heading)
                .next()
                .unwrap()
                .text()
                .next()
                .unwrap()
                .trim()
                .to_owned();
            let values = row
                .select(&cells)
                .map(|cell| cell.text().collect::<String>().trim().to_owned())
                .collect();
            (label, values)
        })
        .collect()
}

#[derive(Deserialize)]
struct Percentile {
    score: Decimal,
    sample_size: u64,
    cumulative_count: u64,
    percentile: Decimal,
}

fn correspondence(markup: &str) -> Vec<Percentile> {
    let doc = Html::parse_document(markup);
    let script = Selector::parse("script#speaks-cdf-0[type='application/json']").unwrap();
    let json = doc
        .select(&script)
        .next()
        .unwrap()
        .text()
        .collect::<String>();
    serde_json::from_str(&json).unwrap()
}

#[tokio::test]
async fn speaks_statistics_reconcile_imported_rosters_winners_and_linked_speakers() {
    let (_directory, pool) = support::empty_sqlite().await;
    support::create_staff(&pool).await;
    let host = school(&pool, "Canonical Ballot University").await;
    let event = tournament(&pool, "Canonical Ballot Open", host).await;
    sqlx::query("UPDATE core_tournament SET num_rounds=2 WHERE id=$1")
        .bind(event)
        .execute(&pool)
        .await
        .unwrap();
    let a = profile(&pool, "First Speaker", host, Some("2024")).await;
    let linked = profile(&pool, "Linked Speaker", host, Some("2025")).await;
    let b = profile(&pool, "First Partner", host, Some("2025")).await;
    let c = profile(&pool, "Second Speaker", host, Some("2025")).await;
    let d = profile(&pool, "Second Partner", host, Some("2025")).await;
    sqlx::raw_sql("INSERT INTO core_debateraliasgroup (id,label) VALUES (1,'Linked name');
         INSERT INTO core_team (id,name,short_name,synthetic)
         VALUES (1,'First Team','',FALSE),(2,'Second Team','',FALSE),(3,'Imported Placeholder','',FALSE);")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=1 WHERE id IN ($1,$2)")
        .bind(a)
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core_team_debaters (team_id,debater_id) VALUES (1,$1),(1,$2),(2,$3),(2,$4)",
    )
    .bind(a)
    .bind(b)
    .bind(c)
    .bind(d)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES (1,$1,1,1,FALSE,TRUE),(2,$1,1,2,FALSE,TRUE)").bind(event).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO core_speakerresult (tournament_id,debater_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$2,1,1,FALSE,TRUE,FALSE)").bind(event).bind(a).execute(&pool).await.unwrap();

    for (number, first_profile) in [(1, a), (2, linked)] {
        let round = ballot(&pool, event, number, 3, 3, 2).await;
        let metadata = json!({"team_a_ids":[first_profile,b],"team_b_ids":[c,d],"winner":"a","stage":"prelim"});
        sqlx::query("UPDATE core_round SET metadata=$1 WHERE id=$2")
            .bind(metadata.to_string())
            .bind(round)
            .execute(&pool)
            .await
            .unwrap();
        for (person, speaks, rank) in [
            (first_profile, 31., 1),
            (b, 29., 3),
            (c, 30., 2),
            (d, 28., 4),
        ] {
            score(&pool, round, person, speaks, rank, 1).await;
        }
    }
    let elimination = ballot(&pool, event, 1, 1, 2, 1).await;
    sqlx::query(r#"UPDATE core_round SET metadata='{"stage":"outround"}' WHERE id=$1"#)
        .bind(elimination)
        .execute(&pool)
        .await
        .unwrap();
    score(&pool, elimination, a, 99., 1, 1).await;

    let app = support::router(pool);
    let (admin, _) = Browser::signin(&app, false, "/").await;
    let report = read_statistics(&admin, &app).await;
    let totals = metrics(&report);
    assert!(report.contains("8 individual speak samples"));
    assert_eq!(
        totals["Top breaking seed combined speaks"],
        ["1", "120.00", "120.00", "120.00"]
    );
    assert_eq!(
        totals["Bottom breaking seed combined speaks"],
        ["1", "116.00", "116.00", "116.00"]
    );
    assert_eq!(
        totals["1st varsity speaker speaks"],
        ["1", "62.00", "62.00", "62.00"]
    );
    assert!(
        !correspondence(&report)
            .iter()
            .any(|row| row.score == Decimal::from(99))
    );
}

#[tokio::test]
async fn speaks_statistics_render_all_metrics_correspondence_and_panel_averages() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    let first = meet.rounds[0][0];
    let winner = fixture.debaters[1][0];
    let initial = fixture.report().await;
    assert!(initial.contains("2024-25"));
    assert!(initial.contains("16 individual speak samples from 1 tournament"));
    for label in [
        "Sample size (n)",
        "Individual speaks by final team record",
        "Speaks-to-percentile correspondence",
        "N (speak samples)",
    ] {
        assert!(initial.contains(label), "{label}");
    }
    let page = Html::parse_document(&initial);
    let chart = Selector::parse("[data-values-id=speaks-cdf-0]").unwrap();
    assert!(page.select(&chart).next().is_some());
    let totals = metrics(&initial);
    assert_eq!(totals.len(), 9);
    assert_eq!(
        totals["Breaking teams combined speaks"],
        ["2", "119.00", "120.00", "121.00"]
    );
    for (label, median) in [
        ("Novice breaking teams combined speaks", "110.00"),
        ("Top breaking seed combined speaks", "122.00"),
        ("Bottom breaking seed combined speaks", "118.00"),
        ("Top full-field seed combined speaks", "122.00"),
        ("Bottom full-field seed combined speaks", "138.00"),
        ("1st varsity speaker speaks", "70.00"),
        ("10th varsity speaker speaks", "58.00"),
        ("1st novice speaker speaks", "56.00"),
    ] {
        assert_eq!(totals[label], ["1", median, median, median], "{label}");
    }
    let percentiles = correspondence(&initial);
    let at = |score| {
        percentiles
            .iter()
            .find(|row| row.score == Decimal::from(score))
            .unwrap()
    };
    assert_eq!(at(30).sample_size, 4);
    assert_eq!(at(30).cumulative_count, 10);
    assert_eq!(at(30).percentile, Decimal::new(625, 1));
    assert_eq!(at(33).sample_size, 0);
    assert_eq!(at(33).percentile, Decimal::from(75));
    assert_eq!(at(35).percentile, Decimal::from(100));

    sqlx::query("UPDATE core_roundstats SET speaks=34 WHERE round_id=$1 AND debater_id=$2")
        .bind(first)
        .bind(winner)
        .execute(pool)
        .await
        .unwrap();
    score(pool, first, winner, 36., 1, 2).await;
    assert_metric(
        &fixture.report().await,
        "1st varsity speaker speaks",
        "1",
        "70.00",
    );
    sqlx::query("UPDATE core_roundstats SET speaks=34.5 WHERE round_id=$1 AND debater_id=$2 AND score_index=1")
        .bind(first).bind(winner).execute(pool).await.unwrap();
    let panel = fixture.report().await;
    assert!(panel.contains("16 individual speak samples"));
    let panel_distribution = correspondence(&panel);
    let averaged = panel_distribution
        .iter()
        .find(|row| row.score == Decimal::new(3525, 2))
        .unwrap();
    assert_eq!(averaged.sample_size, 1);
    assert_eq!(averaged.percentile, Decimal::from(100));
}

struct SpeaksFixture {
    _directory: tempfile::TempDir,
    pool: AnyPool,
    app: Router,
    admin: Browser,
    campus: i64,
    teams: [i64; 4],
    debaters: [[i64; 2]; 4],
}

struct Meet {
    event: i64,
    rounds: [[i64; 2]; 2],
}

async fn roster(pool: &AnyPool, name: &str, members: &[i64]) -> i64 {
    let team = sqlx::query_scalar(
        "INSERT INTO core_team (name,short_name,synthetic) VALUES ($1,'',FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(name).fetch_one(pool).await.unwrap();
    for &debater in members {
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(team)
            .bind(debater)
            .execute(pool)
            .await
            .unwrap();
    }
    team
}

impl SpeaksFixture {
    async fn new() -> Self {
        let (directory, pool) = support::empty_sqlite().await;
        support::create_staff(&pool).await;
        let app = support::router(pool.clone());
        let (admin, _) = Browser::signin(&app, false, "/").await;
        let campus = school(&pool, "Speaks Statistics University").await;
        let mut teams = [0; 4];
        let mut debaters = [[0; 2]; 4];
        for (index, members) in debaters.iter_mut().enumerate() {
            for (slot, member) in members.iter_mut().enumerate() {
                *member = profile(&pool, &format!("Speaker {index}-{slot}"), campus, None).await;
            }
            teams[index] = roster(&pool, &format!("Partnership {index}"), members).await;
        }
        Self {
            _directory: directory,
            pool,
            app,
            admin,
            campus,
            teams,
            debaters,
        }
    }

    async fn meet(&self, season: &str, scheduled_rounds: i64) -> Meet {
        let pool = &self.pool;
        let event = tournament(pool, "Speaks Invitational", self.campus).await;
        sqlx::query("UPDATE core_tournament SET num_rounds=$1,season=$2,date=$3 WHERE id=$4")
            .bind(scheduled_rounds)
            .bind(season)
            .bind(format!("{season}-10-01"))
            .bind(event)
            .execute(pool)
            .await
            .unwrap();
        let mut rounds = [[0; 2]; 2];
        let preliminary = [[31., 30.], [35., 34.], [30., 29.], [28., 27.]];
        for (index, paired_rounds) in rounds.iter_mut().enumerate() {
            let number = index as i64 + 1;
            for (flight, (gov, opp, victor)) in [(0, 1, 1), (2, 3, number)].into_iter().enumerate()
            {
                let round = ballot(
                    pool,
                    event,
                    number,
                    self.teams[gov],
                    self.teams[opp],
                    victor,
                )
                .await;
                paired_rounds[flight] = round;
                for team in [gov, opp] {
                    for (slot, speaks) in preliminary[team].into_iter().enumerate() {
                        score(
                            pool,
                            round,
                            self.debaters[team][slot],
                            speaks,
                            slot as i64 + 1,
                            1,
                        )
                        .await;
                    }
                }
            }
        }
        for (team, division, place) in [(0, 1_i64, 1_i64), (2, 1, 2), (3, 0, 1)] {
            sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
                VALUES ($1,$2,$3,$4,FALSE,TRUE)").bind(self.teams[team]).bind(event).bind(division).bind(place).execute(pool).await.unwrap();
        }
        for (person, division, place) in [
            (self.debaters[1][0], 1_i64, 1_i64),
            (self.debaters[2][1], 1, 10),
            (self.debaters[3][0], 0, 1),
        ] {
            sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
                VALUES ($1,$2,$3,$4,FALSE,TRUE,FALSE)").bind(person).bind(event).bind(division).bind(place).execute(pool).await.unwrap();
        }
        Meet { event, rounds }
    }

    async fn report(&self) -> String {
        read_statistics(&self.admin, &self.app).await
    }
}

fn record_table(markup: &str, index: usize) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
    let page = Html::parse_document(markup);
    let selector = Selector::parse(".speaks-record-table").unwrap();
    let table = page.select(&selector).nth(index).unwrap();
    let text =
        |element: scraper::ElementRef<'_>| element.text().collect::<String>().trim().to_owned();
    let heading = Selector::parse("thead th").unwrap();
    let columns = table.select(&heading).skip(1).map(text).collect();
    let records = Selector::parse("tbody tr, tfoot tr").unwrap();
    let cells = Selector::parse("th, td").unwrap();
    let rows = table
        .select(&records)
        .map(|row| {
            let mut cells = row.select(&cells).map(text);
            (cells.next().unwrap(), cells.collect())
        })
        .collect();
    (columns, rows)
}

fn assert_metric(markup: &str, label: &str, samples: &str, median: &str) {
    let values = metrics(markup);
    assert_eq!(values[label][0], samples, "{label}");
    assert_eq!(values[label][2], median, "{label}");
}

#[tokio::test]
async fn speaks_statistics_require_superuser_and_show_empty_data_without_a_chart() {
    let fixture = SpeaksFixture::new().await;
    let pool = &fixture.pool;
    assert_eq!(
        support::send(&fixture.app, "GET", PAGE, &[], "").await.0,
        StatusCode::FOUND
    );
    for (username, staff) in [("stats-member", false), ("stats-staff", true)] {
        let user = support::create_user(pool, username).await;
        sqlx::query("UPDATE core_user SET is_staff=$1 WHERE id=$2")
            .bind(staff)
            .bind(user)
            .execute(pool)
            .await
            .unwrap();
        let permission = sqlx::query(
            "INSERT INTO core_user_user_permissions (user_id,permission_id)
             SELECT $1,p.id FROM auth_permission p JOIN django_content_type t ON t.id=p.content_type_id
             WHERE t.app_label='core' AND p.codename='exclusive_pre_access'",
        ).bind(user).execute(pool).await.unwrap();
        assert_eq!(permission.rows_affected(), 1);
        let (member, _) = Browser::signin_as(&fixture.app, username, false, "/").await;
        assert_eq!(
            member.get(&fixture.app, PAGE).await.0,
            StatusCode::FORBIDDEN
        );
    }
    let tools = fixture.admin.get(&fixture.app, "/core/admin-tools/").await;
    assert_eq!(tools.0, StatusCode::OK);
    let tools = Html::parse_document(&tools.2);
    assert!(
        tools
            .select(&Selector::parse("a[href]").unwrap())
            .any(|link| link.attr("href") == Some(PAGE))
    );
    fixture.meet("2024", 2).await;
    sqlx::query("DELETE FROM core_roundstats")
        .execute(pool)
        .await
        .unwrap();
    let empty = fixture.report().await;
    assert!(empty.contains("No usable preliminary speaks data is available yet."));
    assert!(metrics(&empty).is_empty());
    assert!(
        Html::parse_document(&empty)
            .select(&Selector::parse(".speaks-cdf-chart, .speaks-record-table").unwrap())
            .next()
            .is_none()
    );
}

#[tokio::test]
async fn speaks_statistics_keep_partial_and_unknown_record_samples() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    let (columns, record) = record_table(&fixture.report().await, 0);
    assert_eq!(columns, ["0-2", "1-1", "2-0", "All records"]);
    assert_eq!(record["N (speak samples)"], ["4", "8", "4", "16"]);
    assert_eq!(record["Mean"], ["34.50", "28.50", "30.50", "30.50"]);
    for (label, quartile) in [
        ("25th percentile", "27.75"),
        ("50th percentile", "28.50"),
        ("75th percentile", "29.25"),
    ] {
        assert_eq!(record[label][1], quartile, "{label}");
    }

    let first = meet.rounds[0][0];
    let person = fixture.debaters[0][0];
    sqlx::query("UPDATE core_roundstats SET speaks=NULL WHERE round_id=$1 AND debater_id=$2")
        .bind(first)
        .bind(person)
        .execute(pool)
        .await
        .unwrap();
    let missing = fixture.report().await;
    let (columns, record) = record_table(&missing, 0);
    assert_eq!(columns, ["0-2", "1-1", "2-0", "All records"]);
    assert_eq!(record["N (speak samples)"], ["4", "8", "3", "15"]);
    assert_metric(&missing, "Breaking teams combined speaks", "1", "118.00");
    assert_metric(&missing, "Top breaking seed combined speaks", "1", "118.00");
    assert_metric(
        &missing,
        "Bottom full-field seed combined speaks",
        "1",
        "138.00",
    );

    sqlx::query("UPDATE core_roundstats SET speaks=0 WHERE debater_id=$1")
        .bind(person)
        .execute(pool)
        .await
        .unwrap();
    let zero = fixture.report().await;
    assert!(zero.contains("14 individual speak samples"));
    assert_metric(&zero, "Breaking teams combined speaks", "1", "118.00");

    sqlx::query("UPDATE core_roundstats SET speaks=31 WHERE debater_id=$1")
        .bind(person)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_round SET victor=0 WHERE id=$1")
        .bind(first)
        .execute(pool)
        .await
        .unwrap();
    let unknown = fixture.report().await;
    let (columns, record) = record_table(&unknown, 0);
    assert_eq!(
        columns,
        ["0-2", "1-1", "2-0", "Unknown record", "All records"]
    );
    assert_eq!(record["N (speak samples)"], ["0", "8", "0", "8", "16"]);
    assert_metric(&unknown, "Breaking teams combined speaks", "2", "120.00");
    assert_metric(&unknown, "Top breaking seed combined speaks", "1", "118.00");
    assert_metric(
        &unknown,
        "Top full-field seed combined speaks",
        "1",
        "118.00",
    );
}

#[tokio::test]
async fn speaks_statistics_exclude_duplicate_rounds_from_cards_and_observations() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    let duplicate = ballot(pool, meet.event, 1, fixture.teams[0], fixture.teams[1], 1).await;
    sqlx::query("INSERT INTO core_roundstats (speaks,ranks,debater_id,round_id,metadata,score_index,source_status,stage)
        SELECT speaks,ranks,debater_id,$1,metadata,score_index,source_status,stage FROM core_roundstats WHERE round_id=$2")
        .bind(duplicate).bind(meet.rounds[0][0]).execute(pool).await.unwrap();
    let report = fixture.report().await;
    assert!(report.contains("12 individual speak samples"));
    assert_metric(&report, "Breaking teams combined speaks", "1", "118.00");
    assert_metric(&report, "1st varsity speaker speaks", "0", "—");
}

#[tokio::test]
async fn speaks_statistics_use_eliminations_to_identify_breakers_and_exclude_their_scores() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    let [first, _, third, fourth] = fixture.teams;
    let novice = ballot(pool, meet.event, 3, third, fourth, 1).await;
    sqlx::query("UPDATE core_round SET stage='outround',division='novice',elim_size=4 WHERE id=$1")
        .bind(novice)
        .execute(pool)
        .await
        .unwrap();
    let report = fixture.report().await;
    assert_metric(
        &report,
        "Novice breaking teams combined speaks",
        "2",
        "114.00",
    );

    sqlx::query("DELETE FROM core_teamresult WHERE tournament_id=$1")
        .bind(meet.event)
        .execute(pool)
        .await
        .unwrap();
    let explicit = ballot(pool, meet.event, 1, first, third, 1).await;
    sqlx::query("UPDATE core_round SET stage='outround',elim_size=4 WHERE id=$1")
        .bind(explicit)
        .execute(pool)
        .await
        .unwrap();
    let legacy = ballot(pool, meet.event, 3, first, third, 1).await;
    let canonical = ballot(pool, meet.event, 1, first, third, 1).await;
    sqlx::query(r#"UPDATE core_round SET metadata='{"stage":"outround"}' WHERE id=$1"#)
        .bind(canonical)
        .execute(pool)
        .await
        .unwrap();
    for round in [explicit, legacy, canonical] {
        for debater in fixture.debaters[0].into_iter().chain(fixture.debaters[2]) {
            score(pool, round, debater, 99., 1, 1).await;
        }
    }
    let report = fixture.report().await;
    assert_metric(&report, "Breaking teams combined speaks", "2", "120.00");
    assert_metric(&report, "Top breaking seed combined speaks", "1", "122.00");
    assert_metric(&report, "10th varsity speaker speaks", "1", "58.00");
    assert!(report.contains("16 individual speak samples"));
    assert!(
        correspondence(&report)
            .iter()
            .all(|row| row.score < Decimal::from(99))
    );
}

#[tokio::test]
async fn speaks_statistics_honor_award_ties_and_seed_rank_tiebreaks() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    sqlx::query("INSERT INTO core_speakerresult (debater_id,tournament_id,type_of_place,place,tie,counts_for_points,hidden_from_profile)
        VALUES ($1,$2,1,2,TRUE,TRUE,FALSE)")
        .bind(fixture.debaters[0][0]).bind(meet.event).execute(pool).await.unwrap();
    assert_metric(
        &fixture.report().await,
        "1st varsity speaker speaks",
        "2",
        "66.00",
    );

    sqlx::query("UPDATE core_round SET victor=2 WHERE id=$1")
        .bind(meet.rounds[1][0])
        .execute(pool)
        .await
        .unwrap();
    for (index, [first, second]) in fixture.debaters.into_iter().enumerate() {
        sqlx::query("UPDATE core_roundstats SET speaks=30,ranks=$1 WHERE debater_id IN ($2,$3)")
            .bind(index as i64 + 1)
            .bind(first)
            .bind(second)
            .execute(pool)
            .await
            .unwrap();
    }
    let ranks = fixture.report().await;
    for label in [
        "Top full-field seed combined speaks",
        "Bottom full-field seed combined speaks",
        "Top breaking seed combined speaks",
    ] {
        assert_metric(&ranks, label, "1", "120.00");
    }
    sqlx::query("UPDATE core_roundstats SET ranks=NULL")
        .execute(pool)
        .await
        .unwrap();
    let ties = fixture.report().await;
    for label in [
        "Top full-field seed combined speaks",
        "Bottom full-field seed combined speaks",
    ] {
        assert_metric(&ties, label, "4", "120.00");
    }
    assert_metric(&ties, "Top breaking seed combined speaks", "2", "120.00");
}

#[tokio::test]
async fn speaks_statistics_use_the_available_field_at_each_partially_scored_tournament() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    sqlx::query("UPDATE core_tournament SET num_teams=8 WHERE id=$1")
        .bind(meet.event)
        .execute(pool)
        .await
        .unwrap();
    let reported_size = fixture.report().await;
    for (label, median) in [
        ("Top full-field seed combined speaks", "122.00"),
        ("Bottom full-field seed combined speaks", "138.00"),
        ("Top breaking seed combined speaks", "122.00"),
    ] {
        assert_metric(&reported_size, label, "1", median);
    }

    for additional in [
        fixture.meet("2024", 2).await,
        fixture.meet("2024", 2).await,
        meet,
    ] {
        sqlx::query("UPDATE core_roundstats SET speaks=NULL WHERE round_id=$1 AND debater_id=$2")
            .bind(additional.rounds[0][0])
            .bind(fixture.debaters[1][1])
            .execute(pool)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE core_tournament SET num_teams=20")
        .execute(pool)
        .await
        .unwrap();
    let multiple = fixture.report().await;
    assert!(multiple.contains("45 individual speak samples from 3 tournaments"));
    let page = Html::parse_document(&multiple);
    let selectors = Selector::parse(".speaks-statistics-table tbody th").unwrap();
    let seed_rows: Vec<_> = page
        .select(&selectors)
        .map(|cell| cell.text().collect::<String>())
        .filter(|cell| cell.contains("seed combined speaks"))
        .collect();
    assert_eq!(seed_rows.len(), 4);
    assert!(
        seed_rows.iter().all(|cell| cell.contains("3 tournaments")),
        "{seed_rows:?}"
    );
    for (label, median) in [
        ("Top breaking seed combined speaks", "122.00"),
        ("Bottom breaking seed combined speaks", "118.00"),
        ("Top full-field seed combined speaks", "122.00"),
        ("Bottom full-field seed combined speaks", "110.00"),
    ] {
        assert_metric(&multiple, label, "3", median);
    }
}

#[tokio::test]
async fn speaks_statistics_match_partnerships_across_round_result_and_import_records() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    for index in [0, 3] {
        let replacement = roster(
            pool,
            "Duplicate award partnership",
            &fixture.debaters[index],
        )
        .await;
        sqlx::query("UPDATE core_teamresult SET team_id=$1 WHERE tournament_id=$2 AND team_id=$3")
            .bind(replacement)
            .bind(meet.event)
            .bind(fixture.teams[index])
            .execute(pool)
            .await
            .unwrap();
    }
    let different_results = fixture.report().await;
    assert_metric(
        &different_results,
        "Breaking teams combined speaks",
        "2",
        "120.00",
    );
    assert_metric(
        &different_results,
        "Novice breaking teams combined speaks",
        "1",
        "110.00",
    );
    assert_metric(
        &different_results,
        "Top breaking seed combined speaks",
        "1",
        "122.00",
    );

    sqlx::query("INSERT INTO core_teamresult (team_id,tournament_id,type_of_place,place,ghost_points,counts_for_points)
        VALUES ($1,$2,1,3,FALSE,TRUE)").bind(fixture.teams[0]).bind(meet.event).execute(pool).await.unwrap();
    assert_metric(
        &fixture.report().await,
        "Breaking teams combined speaks",
        "2",
        "120.00",
    );
    let duplicate = roster(pool, "Duplicate round partnership", &fixture.debaters[0]).await;
    sqlx::query("UPDATE core_round SET gov_id=$1 WHERE id=$2")
        .bind(duplicate)
        .bind(meet.rounds[1][0])
        .execute(pool)
        .await
        .unwrap();
    assert_metric(
        &fixture.report().await,
        "Top breaking seed combined speaks",
        "1",
        "122.00",
    );

    let mut aliases = [0; 2];
    for (index, (alias, debater)) in aliases.iter_mut().zip(fixture.debaters[0]).enumerate() {
        *alias = sqlx::query_scalar("INSERT INTO core_debateralias (debater_id,source_name,normalized_name,created_at,updated_at)
            VALUES ($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING CAST(id AS BIGINT)")
            .bind(debater).bind(format!("Specific Alias {index}")).bind(format!("specific alias {index}"))
            .fetch_one(pool).await.unwrap();
    }
    let placeholder = roster(pool, "Imported placeholder", &[]).await;
    for [gov, _] in meet.rounds {
        sqlx::query("INSERT INTO core_importedroundmetadata (round_id,gov_1_alias_id,gov_2_alias_id,raw_result_code,raw_outcome_text)
            VALUES ($1,$2,$3,'','')")
            .bind(gov).bind(aliases[0]).bind(aliases[1]).execute(pool).await.unwrap();
        sqlx::query("UPDATE core_round SET gov_id=$1 WHERE id=$2")
            .bind(placeholder)
            .bind(gov)
            .execute(pool)
            .await
            .unwrap();
    }
    let alias_import = fixture.report().await;
    assert_metric(
        &alias_import,
        "Breaking teams combined speaks",
        "2",
        "120.00",
    );
    assert_metric(
        &alias_import,
        "Top breaking seed combined speaks",
        "1",
        "122.00",
    );
    assert_metric(
        &alias_import,
        "Top full-field seed combined speaks",
        "1",
        "122.00",
    );
}

async fn link_profiles(pool: &AnyPool, first: i64, second: i64) {
    let group: i64 = sqlx::query_scalar("INSERT INTO core_debateraliasgroup (label) VALUES ('Linked speaker') RETURNING CAST(id AS BIGINT)")
        .fetch_one(pool).await.unwrap();
    sqlx::query("UPDATE core_debater SET alias_group_id=$1 WHERE id IN ($2,$3)")
        .bind(group)
        .bind(first)
        .bind(second)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn speaks_statistics_use_canonical_import_winners_and_join_linked_speaker_totals() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    let winner = fixture.debaters[1][0];
    let linked = profile(pool, "Linked Speaker", fixture.campus, Some("2024")).await;
    link_profiles(pool, winner, linked).await;
    sqlx::query("UPDATE core_roundstats SET debater_id=$1 WHERE debater_id=$2 AND round_id=$3")
        .bind(linked)
        .bind(winner)
        .bind(meet.rounds[1][0])
        .execute(pool)
        .await
        .unwrap();
    let linked_totals = fixture.report().await;
    assert_metric(&linked_totals, "1st varsity speaker speaks", "1", "70.00");
    assert_metric(
        &linked_totals,
        "Bottom full-field seed combined speaks",
        "1",
        "138.00",
    );

    let placeholder = roster(pool, "Canonical placeholder", &[]).await;
    for [round, _] in meet.rounds {
        let metadata = json!({"team_a_ids":fixture.debaters[0],"team_b_ids":fixture.debaters[1],"winner":"a","stage":"prelim"});
        sqlx::query("UPDATE core_round SET gov_id=$1,opp_id=$1,victor=2,metadata=$2 WHERE id=$3")
            .bind(placeholder)
            .bind(metadata.to_string())
            .bind(round)
            .execute(pool)
            .await
            .unwrap();
    }
    let canonical = fixture.report().await;
    assert_metric(
        &canonical,
        "Top breaking seed combined speaks",
        "1",
        "122.00",
    );
    assert_metric(
        &canonical,
        "Bottom full-field seed combined speaks",
        "1",
        "138.00",
    );
    let (_, record) = record_table(&canonical, 0);
    assert_eq!(record["N (speak samples)"], ["4", "8", "4", "16"]);

    let reversed = json!({"team_a_ids":fixture.debaters[0],"team_b_ids":fixture.debaters[1],"winner":"b","stage":"prelim"});
    sqlx::query("UPDATE core_round SET victor=1,metadata=$1 WHERE id IN ($2,$3)")
        .bind(reversed.to_string())
        .bind(meet.rounds[0][0])
        .bind(meet.rounds[1][0])
        .execute(pool)
        .await
        .unwrap();
    let override_winner = fixture.report().await;
    assert_metric(
        &override_winner,
        "Top breaking seed combined speaks",
        "1",
        "118.00",
    );
    assert_metric(
        &override_winner,
        "Top full-field seed combined speaks",
        "1",
        "138.00",
    );
}

#[tokio::test]
async fn speaks_statistics_apply_first_season_novice_rules_across_linked_profiles() {
    let fixture = SpeaksFixture::new().await;
    fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    let [first, second] = fixture.debaters[0];
    sqlx::query("UPDATE core_debater SET first_season='2024' WHERE id IN ($1,$2)")
        .bind(first)
        .bind(second)
        .execute(pool)
        .await
        .unwrap();
    assert_metric(
        &fixture.report().await,
        "Novice breaking teams combined speaks",
        "2",
        "116.00",
    );

    let older = profile(pool, "Older Linked Profile", fixture.campus, Some("2023")).await;
    link_profiles(pool, first, older).await;
    assert_metric(
        &fixture.report().await,
        "Novice breaking teams combined speaks",
        "1",
        "110.00",
    );
}

#[tokio::test]
async fn speaks_statistics_reconstruct_absent_awards_and_keep_missing_official_scores_blank() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    let winner = fixture.debaters[1][0];
    sqlx::query("UPDATE core_roundstats SET speaks=NULL WHERE debater_id=$1")
        .bind(winner)
        .execute(pool)
        .await
        .unwrap();
    assert_metric(
        &fixture.report().await,
        "1st varsity speaker speaks",
        "0",
        "—",
    );
    sqlx::query("UPDATE core_roundstats SET speaks=35 WHERE debater_id=$1")
        .bind(winner)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM core_speakerresult")
        .execute(pool)
        .await
        .unwrap();
    let [novice_one, novice_two] = fixture.debaters[3];
    sqlx::query("UPDATE core_debater SET first_season='2024' WHERE id IN ($1,$2)")
        .bind(novice_one)
        .bind(novice_two)
        .execute(pool)
        .await
        .unwrap();
    let missing_awards = fixture.report().await;
    assert_metric(&missing_awards, "1st varsity speaker speaks", "1", "70.00");
    assert_metric(&missing_awards, "1st novice speaker speaks", "1", "56.00");
    assert_metric(&missing_awards, "10th varsity speaker speaks", "0", "—");

    for (name, speaks) in [("Unplaced First", 25.), ("Unplaced Second", 26.)] {
        let debater = profile(pool, name, fixture.campus, None).await;
        for [round, _] in meet.rounds {
            score(pool, round, debater, speaks, 1, 1).await;
        }
    }
    assert_metric(
        &fixture.report().await,
        "10th varsity speaker speaks",
        "1",
        "50.00",
    );
}

#[tokio::test]
async fn speaks_statistics_display_separate_round_lengths_even_when_cards_are_incomplete() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 5).await;
    let pool = &fixture.pool;
    let long = fixture.report().await;
    let (columns, record) = record_table(&long, 0);
    assert_eq!(
        columns,
        [
            "0-5",
            "1-4",
            "2-3",
            "3-2",
            "4-1",
            "5-0",
            "Unknown record",
            "All records"
        ]
    );
    assert_eq!(
        record["N (speak samples)"],
        ["0", "0", "0", "0", "0", "0", "16", "16"]
    );

    sqlx::query("UPDATE core_tournament SET num_rounds=2 WHERE id=$1")
        .bind(meet.event)
        .execute(pool)
        .await
        .unwrap();
    fixture.meet("2024", 1).await;
    let mixed = fixture.report().await;
    let (columns, record) = record_table(&mixed, 0);
    assert_eq!(columns, ["0-1", "1-0", "0-2", "1-1", "2-0", "All records"]);
    assert_eq!(record["N (speak samples)"], ["4", "4", "4", "8", "4", "24"]);
}

#[tokio::test]
async fn speaks_statistics_keep_individual_scores_when_no_tournament_card_is_complete() {
    let fixture = SpeaksFixture::new().await;
    let meet = fixture.meet("2024", 2).await;
    let pool = &fixture.pool;
    for round in meet.rounds[1] {
        sqlx::query("DELETE FROM core_roundstats WHERE round_id=$1")
            .bind(round)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM core_round WHERE id=$1")
            .bind(round)
            .execute(pool)
            .await
            .unwrap();
    }
    let partial = fixture.report().await;
    assert!(partial.contains("8 individual speak samples"));
    let all = metrics(&partial);
    assert_eq!(all.len(), 9);
    assert!(all.values().all(|metric| metric == &["0", "—", "—", "—"]));
    let (_, record) = record_table(&partial, 0);
    assert_eq!(record["N (speak samples)"].last().unwrap(), "8");
}

#[tokio::test]
async fn speaks_statistics_discover_scored_seasons_and_keep_their_distributions_separate() {
    let fixture = SpeaksFixture::new().await;
    fixture.meet("2024", 2).await;
    let newer = fixture.meet("2030", 2).await;
    let pool = &fixture.pool;
    let unscored = tournament(pool, "Unscored Future Invitational", fixture.campus).await;
    sqlx::query("UPDATE core_tournament SET season='2031',date='2031-10-01' WHERE id=$1")
        .bind(unscored)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core_roundstats SET speaks=10 WHERE round_id IN (SELECT id FROM core_round WHERE tournament_id=$1)")
        .bind(newer.event).execute(pool).await.unwrap();
    let report = fixture.report().await;
    let page = Html::parse_document(&report);
    let headings = Selector::parse("section[aria-labelledby] > h2").unwrap();
    let years: Vec<_> = page
        .select(&headings)
        .map(|heading| heading.text().collect::<String>())
        .collect();
    assert_eq!(years, ["2030-31", "2024-25"]);
    for (index, expected_mean) in ["10.00", "30.50"].into_iter().enumerate() {
        let (_, record) = record_table(&report, index);
        assert_eq!(record["N (speak samples)"].last().unwrap(), "16");
        assert_eq!(record["Mean"].last().unwrap(), expected_mean);
    }
}
