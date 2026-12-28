use super::*;

const BOARD: &str = "/games/link-race/leaderboard/";
const DAILY: &[(&str, &str)] = &[("action", "daily")];
const GIVE_UP: &[(&str, &str)] = &[("round", "1"), ("clicks", "0"), ("action", "concede")];

fn rows(html: &str) -> Vec<String> {
    Html::parse_document(html)
        .select(&Selector::parse(".race-table tbody tr").unwrap())
        .map(|row| {
            row.text()
                .flat_map(str::split_whitespace)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

async fn finish(app: &Router, user: &Browser, url: &str, pair: &Pair, detour: bool) {
    let board = user.get(app, url).await.2;
    let start = usize::from(board.contains("Find East Racer"));
    let keys = pair.keys(start);
    if detour {
        step(app, user, url, 0, &keys[0]).await;
        step(
            app,
            user,
            url,
            1,
            &format!("debaters/{}", pair.people[start]),
        )
        .await;
    }
    for (i, key) in keys.iter().enumerate() {
        step(app, user, url, i + 2 * usize::from(detour), key).await;
    }
}

// Run through the HTTP handlers on both SQLite and the full PostgreSQL fixture.
// Pin a known pair so that the faster player can take a longer route.
pub(super) async fn daily(app: &Router, pool: &AnyPool, pair: &Pair, a: &Browser, b: &Browser) {
    let lobby = b.get(app, LOBBY).await.2;
    assert!(!lobby.contains("East Racer") && !lobby.contains("West Racer"));
    assert!(!has_selector(&lobby, ".race-daily input[name=mode]"));
    let day = Html::parse_document(&lobby)
        .select(&Selector::parse("input[name=day]").unwrap())
        .next()
        .unwrap()
        .attr("value")
        .unwrap()
        .to_owned();
    sqlx::query("INSERT INTO core_linkracedaily(day,start_id,goal_id) VALUES ($1,$2,$3)")
        .bind(&day)
        .bind(pair.people[0])
        .bind(pair.people[1])
        .execute(pool)
        .await
        .unwrap();
    let forced = [
        ("action", "daily"),
        ("mode", "links"),
        ("from", "0"),
        ("to", "0"),
        ("elapsed_ms", "1"),
    ];
    let first = submit(app, a, LOBBY, &forced).await;
    let second = submit(app, b, LOBBY, DAILY).await;
    assert_ne!(first, second);
    let live = state(app, a, &first).await;
    assert_eq!(live["mode"], "time");
    for (user, room) in [(a, &first), (b, &second)] {
        let board = user.get(app, room).await.2;
        assert!(board.contains("Find West Racer") && board.contains("East Racer"));
        assert!(has_selector(&board, ".race-time strong[data-clock]"));
    }
    assert_eq!(b.get(app, &first).await.0, StatusCode::NOT_FOUND);
    assert_eq!(submit(app, a, LOBBY, DAILY).await, first);
    assert_eq!(state(app, a, &first).await["starts"], live["starts"]);
    for (start, goal) in [(0, 1), (1, 0)] {
        let from = pair.people[start].to_string();
        let to = pair.people[goal].to_string();
        assert_eq!(
            submit(
                app,
                b,
                LOBBY,
                &[("action", "solo"), ("from", &from), ("to", &to)]
            )
            .await,
            LOBBY
        );
        assert!(!has_selector(
            &b.get(app, &format!("{LOBBY}?from={from}&to={to}")).await.2,
            "button[value=solo]"
        ));
    }
    set_elapsed(pool, &first, 10_000).await;
    set_elapsed(pool, &second, 120_000).await;
    finish(app, a, &first, pair, true).await;
    finish(app, b, &second, pair, false).await;
    assert_eq!(submit(app, a, LOBBY, DAILY).await, first);
    let review = a.get(app, &first).await.2;
    assert!(review.contains("#1 of 2 by time") && review.contains("#2 on Fewest links"));
    assert!(has_selector(&review, ".race-finish a[href*='?day=']"));
    assert!(has_selector(&review, ".race-result a[href*='mode=links']"));
    let share = Html::parse_document(&review)
        .select(&Selector::parse("[data-result]").unwrap())
        .next()
        .unwrap()
        .attr("data-result")
        .unwrap()
        .to_owned();
    assert!(share.contains("5 links") && share.ends_with(LOBBY));
    assert!(!share.contains("Racer") && !share.contains(&first));
    let time = b.get(app, BOARD).await.2;
    let by_links = b.get(app, &format!("{BOARD}?mode=links")).await.2;
    assert!(has_selector(
        &time,
        ".race-metrics [aria-current][href*='mode=time']"
    ));
    assert!(rows(&time)[0].starts_with("1 LinkHost 0:") && rows(&time)[0].ends_with(" 5"));
    assert!(rows(&by_links)[0].starts_with("1 LinkObserver (you) 3 2:"));
    assert!(!time.contains(first.trim_start_matches(LOBBY).trim_end_matches('/')));
    assert!(has_selector(&time, &format!(".race-me a[href='{second}']")));
    let lobby = b.get(app, LOBBY).await.2;
    assert!(lobby.contains("1-day streak"));
    assert!(has_selector(
        &lobby,
        &format!(".race-daily a[href='{second}']")
    ));
    assert!(!has_selector(
        &lobby,
        &format!(".race-recent a[href='{second}']")
    ));
    assert!(rows(&a.get(app, &format!("{BOARD}?category=infinite")).await.2).is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM core_linkraceresult")
            .fetch_one(pool)
            .await
            .unwrap(),
        2
    );
    let selected = format!("{BOARD}?mode=links&period=week");
    assert_eq!(
        submit(app, a, &selected, &[("incognito", "on")]).await,
        selected
    );
    let anonymous = b.get(app, BOARD).await.2;
    assert!(!anonymous.contains("LinkHost") && anonymous.contains("Incognito"));
}

#[tokio::test]
async fn simultaneous_daily_starts_pin_one_pair_and_one_clock_even_after_giving_up() {
    let (_dir, pool) = support::empty_sqlite().await;
    let pool = sqlx::any::AnyPoolOptions::new()
        .min_connections(2)
        .max_connections(4)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    Pair::seed(&pool).await;
    let app = support::router(pool.clone());
    let user = player(&app, &pool, "DailyPlayer").await;
    assert_eq!(
        submit(
            &app,
            &user,
            LOBBY,
            &[("action", "daily"), ("day", "2000-01-01")]
        )
        .await,
        LOBBY
    );
    let (one, two) = tokio::join!(
        submit(&app, &user, LOBBY, DAILY),
        submit(&app, &user, LOBBY, DAILY)
    );
    assert_eq!(one, two);
    assert_ne!(one, LOBBY);
    assert!(user.get(&app, LOBBY).await.2.contains("Resume Daily"));
    submit(&app, &user, &one, GIVE_UP).await;
    assert_eq!(submit(&app, &user, LOBBY, DAILY).await, one);
    assert_eq!(state(&app, &user, &one).await["phase"], "finished");
    assert!(!has_selector(
        &user.get(&app, &one).await.2,
        "[data-result]"
    ));
    for suffix in ["", "?mode=links"] {
        assert!(rows(&user.get(&app, &format!("{BOARD}{suffix}")).await.2).is_empty());
    }
    assert_eq!(
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT COUNT(*) FROM core_linkracedaily),COUNT(*) FROM core_linkrace"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        (1, 1)
    );
}

#[tokio::test]
async fn fewer_links_can_beat_an_earlier_finish_but_ties_go_to_the_first_finisher() {
    let (_dir, pool) = support::empty_sqlite().await;
    let pair = Pair::seed(&pool).await;
    let app = support::router(pool.clone());
    let host = player(&app, &pool, "Early").await;
    let guest = player(&app, &pool, "Late").await;
    let other = player(&app, &pool, "Bystander").await;
    let board = format!("{BOARD}?category=1v1&mode=links");

    for detour in [true, false] {
        let room = submit(
            &app,
            &host,
            LOBBY,
            &[("action", "invite"), ("mode", "links")],
        )
        .await;
        assert!(
            guest
                .get(&app, &room)
                .await
                .2
                .contains("The shorter route wins")
        );
        submit(&app, &guest, &room, &[("action", "join")]).await;
        submit(&app, &host, &room, &[("action", "ready"), ("round", "0")]).await;
        end_countdown(&pool, &room).await;
        finish(&app, &host, &room, &pair, detour).await;
        let locked = state(&app, &host, &room).await;
        let active = state(&app, &guest, &room).await;
        assert_eq!(locked["phase"], "waiting_finish");
        assert_eq!(active["phase"], "playing");
        assert_eq!(active["other_clicks"], if detour { 5 } else { 3 });
        assert_eq!(active["other_finished"], true);
        let waiting = host.get(&app, &room).await.2;
        assert!(!waiting.contains("Shortest") && !has_selector(&waiting, "[data-board]"));
        assert!(!has_selector(
            &waiting,
            ".race-review, .race-trail a, .race-scores"
        ));
        let playing = guest.get(&app, &room).await.2;
        assert!(has_selector(&playing, ".race-time span[data-clock]"));
        assert!(!playing.contains("Early’s route") && !playing.contains("Shortest"));
        assert!(!has_selector(
            &playing,
            ".race-review, .race-trail a, .race-scores"
        ));
        let clicks = locked["clicks"].to_string();
        submit(
            &app,
            &host,
            &room,
            &[("round", "1"), ("clicks", &clicks), ("action", "concede")],
        )
        .await;
        assert_eq!(state(&app, &host, &room).await["phase"], "waiting_finish");
        let archive = format!("{room}?round=1");
        assert_eq!(host.get(&app, &archive).await.0, StatusCode::NOT_FOUND);
        finish(&app, &guest, &room, &pair, false).await;
        let (winner, loser) = if detour {
            (&guest, &host)
        } else {
            (&host, &guest)
        };
        let victory = winner.get(&app, &room).await.2;
        let defeat = loser.get(&app, &room).await.2;
        assert!(victory.contains("You won!"));
        assert!(!defeat.contains("You won!"));
        assert!(has_selector(
            &victory,
            ".race-scores tbody tr:first-child.race-winner"
        ));
        assert!(has_selector(
            &defeat,
            ".race-scores tbody tr:last-child.race-winner"
        ));
        for result in [&victory, &defeat] {
            let doc = Html::parse_document(result);
            let winner = doc
                .select(&Selector::parse(".race-winner td").unwrap())
                .next()
                .unwrap();
            assert_eq!(winner.inner_html(), "3", "links decide this race");
            assert!(has_selector(
                result,
                ".race-review section:nth-child(2) .race-arrival a"
            ));
            assert_eq!(result.contains("Tied on links"), !detour);
        }
        let winners = winner.get(&app, &board).await.2;
        assert!(has_selector(
            &winners,
            &format!(".race-me a[href='{archive}']")
        ));
        assert!(rows(&other.get(&app, &format!("{BOARD}?category=1v1")).await.2).is_empty());
        let ready = [("action", "ready"), ("round", "1")];
        submit(&app, &host, &room, &ready).await;
        submit(&app, &guest, &room, &ready).await;
        assert_eq!(state(&app, &host, &room).await["round"], 2);
        let previous = winner.get(&app, &archive).await.2;
        assert!(
            previous.contains("You won!")
                && !has_selector(&previous, "[data-room],button[value=ready]")
        );
        assert_eq!(other.get(&app, &archive).await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            winner.submit(&app, &archive, &ready).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(state(&app, &host, &room).await["round"], 2);
    }
}

#[tokio::test]
async fn infinite_boards_keep_one_best_per_mode_and_personal_history() {
    let (_dir, pool) = support::empty_sqlite().await;
    let pair = Pair::seed(&pool).await;
    let app = support::router(pool.clone());
    let who = player(&app, &pool, "Soloist").await;
    let mut games = vec![];
    for (mode, ms, detour) in [
        ("links", 65000, false),
        ("links", 5000, true),
        ("time", 75000, false),
        ("time", 15000, true),
    ] {
        let url = submit(&app, &who, LOBBY, &[("action", "random"), ("mode", mode)]).await;
        set_elapsed(&pool, &url, ms).await;
        finish(&app, &who, &url, &pair, detour).await;
        assert!(has_selector(
            &who.get(&app, &url).await.2,
            &format!("input[name=mode][value={mode}]")
        ));
        games.push(url);
    }
    for (mode, winner) in [("time", 3), ("links", 0)] {
        let path = format!("{BOARD}?category=infinite&mode={mode}");
        let board = who.get(&app, &path).await.2;
        assert_eq!(rows(&board).len(), 1);
        assert!(has_selector(
            &board,
            &format!(".race-me a[href='{}']", games[winner])
        ));
        let mine = who.get(&app, &format!("{path}&period=mine")).await.2;
        assert_eq!(rows(&mine).len(), 2);
        assert!(has_selector(
            &mine,
            &format!("tbody tr:first-child a[href='{}']", games[winner])
        ));
    }
    assert!(rows(&who.get(&app, BOARD).await.2).is_empty());
    assert_eq!(
        who.submit(&app, LOBBY, &[("action", "random"), ("mode", "anything")])
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn daily_time_ties_ignore_links_and_show_the_viewer_below_the_cutoff() {
    let (_dir, pool) = support::empty_sqlite().await;
    let pair = Pair::seed(&pool).await;
    let app = support::router(pool.clone());
    let viewer = player(&app, &pool, "OutsideTopTen").await;
    let url = submit(&app, &viewer, LOBBY, DAILY).await;
    set_elapsed(&pool, &url, 120_000).await;
    finish(&app, &viewer, &url, &pair, false).await;
    let today: String = sqlx::query_scalar("SELECT day FROM core_linkracedaily")
        .fetch_one(&pool)
        .await
        .unwrap();
    // Copy the finished fixture game to keep a full field deterministic.
    // Two players tie exactly on time but took different numbers of links.
    for n in 1..=11_i64 {
        let code = format!("finish{n}");
        let id = support::create_user(&pool, &format!("Place{n}")).await;
        sqlx::query(
            "INSERT INTO core_linkrace(code,host_id,updated_ms,game,daily_day)
            SELECT $1,$2,updated_ms,game,daily_day FROM core_linkrace WHERE code=$3",
        )
        .bind(&code)
        .bind(id)
        .bind(url.trim_start_matches(LOBBY).trim_end_matches('/'))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO core_linkraceresult(code,round_number,player_id,category,mode,day,elapsed_ms,links)
            VALUES($1,1,$2,'daily','both',$3,$4,$5)")
            .bind(&code).bind(id).bind(&today).bind(n.max(2)*1000).bind(if n==1 {5_i64} else {3})
            .execute(&pool).await.unwrap();
    }
    let full = viewer.get(&app, BOARD).await.2;
    let times = rows(&full);
    assert_eq!(times.len(), 11);
    assert!(
        times[0].starts_with("1 Place1 ")
            && times[1].starts_with("1 Place2 ")
            && times[2].starts_with("3 Place3 ")
    );
    assert!(times[10].starts_with("12 OutsideTopTen (you)"));
    assert!(!full.contains("finish11"));
    let links = rows(&viewer.get(&app, &format!("{BOARD}?mode=links")).await.2);
    assert!(links[0].starts_with("1 Place2 ") && links[1].starts_with("2 Place3 "));
    assert!(links[10].starts_with("11 OutsideTopTen (you)"));
    let mine = viewer.get(&app, &url).await.2;
    assert!(mine.contains("#12 of 12 by time") && mine.contains("#11 on Fewest links"));
    let yesterday = today
        .parse::<chrono::NaiveDate>()
        .unwrap()
        .pred_opt()
        .unwrap()
        .to_string();
    let archive = format!("{BOARD}?day={yesterday}");
    assert!(rows(&viewer.get(&app, &archive).await.2).is_empty());
    sqlx::query("UPDATE core_linkraceresult SET day=$1 WHERE code='finish11'")
        .bind(&yesterday)
        .execute(&pool)
        .await
        .unwrap();
    let past = rows(&viewer.get(&app, &archive).await.2);
    assert_eq!(past.len(), 1);
    assert!(past[0].starts_with("1 Place11 "));
    assert!(!viewer.get(&app, BOARD).await.2.contains("Place11"));
    let anonymous = player(&app, &pool, "Newcomer").await;
    assert_eq!(
        rows(&anonymous.get(&app, &format!("{BOARD}?period=all")).await.2).len(),
        10
    );
}

#[tokio::test]
async fn upgrade_preserves_old_rooms_and_does_not_publish_them() {
    let (_dir, pool) = support::empty_sqlite().await;
    let pair = Pair::seed(&pool).await;
    let app = support::router(pool.clone());
    let who = player(&app, &pool, "ReturningPlayer").await;
    let url = submit(&app, &who, LOBBY, &[("action", "random")]).await;
    // Restore the schema and live JSON used before scores existed.
    sqlx::raw_sql(
        "DROP TABLE core_linkraceresult;
        DROP INDEX link_race_daily_player;
        ALTER TABLE core_linkrace DROP COLUMN daily_day;
        DROP TABLE core_linkracedaily;
        DELETE FROM black_rod_schema_migrations WHERE version=9;
        UPDATE core_linkrace SET game=json_remove(game,'$.mode','$.ranked','$.run.arrivals');",
    )
    .execute(&pool)
    .await
    .unwrap();
    black_rod::migrations::migrate(&pool).await.unwrap();
    assert_eq!(state(&app, &who, &url).await["mode"], "time");
    finish(&app, &who, &url, &pair, false).await;
    assert!(
        who.get(&app, &url)
            .await
            .2
            .contains("Your route · 3 clicks")
    );
    assert!(rows(&who.get(&app, &format!("{BOARD}?category=infinite")).await.2).is_empty());
}
