use std::{
    net::TcpListener as StdListener,
    process::{Child, Command, Stdio},
    time::Duration,
};

use reqwest::{Client, Method};
use serde_json::{Value, json};
use tokio::{net::TcpListener, time::sleep};

use crate::support;

struct Driver {
    process: Child,
    client: Client,
    origin: String,
    session: String,
}

impl Drop for Driver {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Driver {
    async fn start(mobile: bool) -> Self {
        let port = StdListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let driver =
            std::env::var("CHROMEDRIVER_BIN").unwrap_or_else(|_| "chromedriver".to_owned());
        let process = Command::new(driver)
            .arg(format!("--port={port}"))
            .stdout(Stdio::null())
            .spawn()
            .expect("Start ChromeDriver");
        let mut driver = Self {
            process,
            client: Client::builder()
                .timeout(Duration::from_secs(90))
                .build()
                .unwrap(),
            origin: format!("http://127.0.0.1:{port}"),
            session: String::new(),
        };
        for _ in 0..100 {
            if driver
                .client
                .get(format!("{}/status", driver.origin))
                .send()
                .await
                .is_ok()
            {
                break;
            }
            assert!(
                driver.process.try_wait().unwrap().is_none(),
                "ChromeDriver exited"
            );
            sleep(Duration::from_millis(50)).await;
        }
        let mut chrome = json!({
            "args": ["--headless=new", "--no-sandbox", "--disable-dev-shm-usage", "--window-size=1440,1000"],
        });
        if let Ok(binary) = std::env::var("CHROME_BIN") {
            chrome["binary"] = json!(binary);
        }
        if mobile {
            chrome["mobileEmulation"] = json!({
                "deviceMetrics": {"width": 393, "height": 852, "pixelRatio": 3, "mobile": true}
            });
        }
        let session = driver.call(Method::POST, "/session", json!({
            "capabilities": {"alwaysMatch": {"browserName": "chrome", "goog:chromeOptions": chrome}}
        })).await;
        driver.session = session["sessionId"].as_str().unwrap().to_owned();
        if mobile {
            driver
                .session_call(
                    "/goog/cdp/execute",
                    json!({
                        "cmd": "Emulation.setEmulatedMedia",
                        "params": {"features": [{"name": "prefers-color-scheme", "value": "dark"}]}
                    }),
                )
                .await;
        }
        driver
    }

    async fn call(&self, method: Method, path: &str, payload: Value) -> Value {
        let response = self
            .client
            .request(method, format!("{}{path}", self.origin))
            .json(&payload)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let result: Value = response.json().await.unwrap();
        assert!(status.is_success(), "{path}: {status}, {result}");
        result["value"].clone()
    }

    async fn session_call(&self, path: &str, payload: Value) -> Value {
        self.call(
            Method::POST,
            &format!("/session/{}{path}", self.session),
            payload,
        )
        .await
    }

    async fn visit(&self, url: &str) {
        self.session_call("/url", json!({"url": url})).await;
    }

    async fn evaluate(&self, script: &str, args: Value) -> Value {
        self.session_call("/execute/sync", json!({"script":script, "args":args}))
            .await
    }

    async fn audit(&self, base: &str, axe: &str, pages: &[(&str, &str)]) {
        for (path, selector) in pages {
            self.visit(&format!("{base}{path}")).await;
            for _ in 0..80 {
                if self
                    .evaluate(
                        "return !!document.querySelector(arguments[0])",
                        json!([selector]),
                    )
                    .await
                    == true
                {
                    break;
                }
                sleep(Duration::from_millis(125)).await;
            }
            let found = self.evaluate(
                "return [getComputedStyle(document.documentElement).colorScheme, !!document.querySelector(arguments[0])]",
                json!([selector])
            ).await;
            assert_eq!(found, json!(["dark", true]), "{path}, missing {selector}");
            self.evaluate(axe, json!([])).await;
            let audit = self
                .session_call(
                    "/execute/async",
                    json!({
                        "script": r#"
                    const done = arguments[0];
                    axe.run({runOnly: ["color-contrast"], resultTypes: ["violations"]})
                       .then(({violations, passes}) => done({
                           checked: passes.length,
                           failures: violations.flatMap(rule => rule.nodes.map(node =>
                               `${node.target.join(" ")}: ${node.failureSummary}`
                           )),
                       }), error => done({error: String(error)}));
                "#, "args": []
                    }),
                )
                .await;
            assert_eq!(audit["failures"], json!([]), "{path}: {audit}");
            assert!(
                audit["checked"].as_u64().unwrap_or_default() > 0,
                "{path}: no text checked"
            );
        }
    }
}

#[tokio::test]
async fn chrome_dark_theme_checks_rendered_text_on_desktop_and_mobile() {
    if std::env::var("BLACK_ROD_BROWSER_TESTS").as_deref() != Ok("1") {
        return;
    }
    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let root = support::root();
    let state = support::state(pool)
        .with_webpack_stats(&root.join("webpack-stats.json"))
        .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server =
        tokio::spawn(async { axum::serve(listener, black_rod::app(state)).await.unwrap() });
    let axe = std::fs::read_to_string(root.join("node_modules/axe-core/axe.min.js")).unwrap();

    let desktop = Driver::start(false).await;
    desktop.visit(&base).await;
    desktop
        .evaluate("localStorage.setItem('theme', 'dark');", json!([]))
        .await;
    desktop.audit(&base, &axe, PUBLIC).await;
    desktop.visit(&format!("{base}/accounts/login/")).await;
    desktop
        .evaluate(
            "document.querySelector('[name=login]').value = 'tab';
         document.querySelector('[name=password]').value = 'password';
         document.querySelector('[name=login]').form.requestSubmit();",
            json!([]),
        )
        .await;
    desktop.audit(&base, &axe, STAFF).await;
    drop(desktop);

    let mobile = Driver::start(true).await;
    mobile.visit(&format!("{base}/?season=2025")).await;
    let standings = mobile
        .evaluate(
            r#"return (async () => {
                await document.fonts.ready;
                const table = document.querySelector('#toty .table');
                const row = table.tBodies[0].rows[0];
                const viewport = document.documentElement.clientWidth;
                const tabTops = new Set(Array.from(
                    document.querySelectorAll('.standings-tabs > li'),
                    tab => tab.getBoundingClientRect().top
                ));
                const seasonControls = [];
                const misfitWords = [];
                const distortedNames = [];
                const hosts = new Map();
                let sharedHosts = 0;
                let consistentHosts = true;
                let breakdown;
                for (const tab of ['toty', 'soty', 'coty']) {
                    document.querySelector(`#${tab}_button`).click();
                    const panel = document.getElementById(tab);
                    if (tab === 'coty') panel.querySelector('[data-ui-collapse]').click();
                    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
                    const scroll = panel.querySelector('.standings-scroll');
                    const board = scroll.querySelector('table');
                    const headers = [...board.tHead.rows[0].cells];
                    const first = board.tBodies[0].rows[0];
                    const columns = headers.every((header, i) => {
                        const cell = first.cells[i];
                        return header.offsetWidth && cell && cell.offsetWidth &&
                            (i === 1 || i === 2 || getComputedStyle(cell).display === 'table-cell') &&
                            Math.abs(header.getBoundingClientRect().x - cell.getBoundingClientRect().x) <= 1;
                    });
                    for (const link of board.querySelectorAll('tbody a')) {
                        if (!link.getClientRects().length) continue;
                        const cell = link.closest('td').getBoundingClientRect();
                        for (let node = link; node && node.tagName !== 'TD'; node = node.parentElement) {
                            if (getComputedStyle(node).transform !== 'none') distortedNames.push(link.textContent);
                        }
                        const nodes = document.createTreeWalker(link, NodeFilter.SHOW_TEXT);
                        for (let text = nodes.nextNode(); text; text = nodes.nextNode()) {
                            for (const word of text.data.matchAll(/\p{L}+/gu)) {
                                const range = document.createRange();
                                range.setStart(text, word.index);
                                range.setEnd(text, word.index + word[0].length);
                                const rects = range.getClientRects();
                                if (rects.length !== 1 || rects[0].left < cell.left - 1 ||
                                    rects[0].right > cell.right + 1) misfitWords.push(word[0]);
                            }
                        }
                    }
                    if (tab !== 'coty') {
                        for (const rank of board.querySelectorAll('tbody td:first-child')) {
                            if (!rank.textContent.trim().startsWith('T-')) continue;
                            const range = document.createRange();
                            range.selectNodeContents(rank);
                            if (range.getClientRects().length !== 1) misfitWords.push(rank.textContent.trim());
                        }
                        for (const link of board.querySelectorAll('tbody td:nth-child(n+5) a')) {
                            const label = link.textContent.trim();
                            if (tab === 'soty' && hosts.has(link.href)) {
                                sharedHosts++;
                                consistentHosts &&= hosts.get(link.href) === label;
                            }
                            if (tab === 'toty') hosts.set(link.href, label);
                            if (/pro[- ]?ams?$/i.test(label)) consistentHosts = false;
                        }
                    } else {
                        const trigger = panel.querySelector('tbody.show [data-coty-sources] a');
                        trigger.focus();
                        trigger.click();
                        const popup = document.querySelector('#coty-dialog');
                        const scores = [...popup.querySelectorAll('tbody tr')].map(tr => Number(tr.cells[2].textContent));
                        breakdown = {
                            open: popup.open && popup.querySelector('#coty-name').textContent === trigger.textContent,
                            profile: popup.querySelector('.coty-profile').href === trigger.href,
                            ranked: scores.length > 1 && scores.every((score, i) => !i || scores[i-1] >= score),
                            total: popup.querySelector('.coty-total td').textContent,
                            counted: popup.querySelector('.coty-counted td').textContent,
                            bonus: popup.querySelector('.coty-bonus td').textContent,
                            autoQual: !!popup.querySelector('.coty-quals li a[href*="/core/tournaments/"]'),
                            fits: popup.scrollWidth <= popup.clientWidth + 1,
                        };
                        popup.querySelector('[data-ui-dialog-close]').click();
                        breakdown.closed = !popup.open && document.activeElement === trigger;
                    }
                    const toolbar = panel.querySelector('.standings-controls').getBoundingClientRect();
                    const replay = panel.querySelector('.watch-replay-btn');
                    const season = panel.querySelector('[data-ui-dropdown]').getBoundingClientRect();
                    const button = replay.getBoundingClientRect();
                    seasonControls.push({
                        columns: tab === 'coty' || (
                            columns && headers.length === (tab === 'toty' ? 9 : 10) &&
                            getComputedStyle(first).display === 'table-row' &&
                            first.cells[2].getBoundingClientRect().top >= first.cells[1].getBoundingClientRect().bottom - 1
                        ),
                        top: season.top,
                        fits: scroll.scrollWidth <= scroll.clientWidth + (tab === 'soty' ? headers.at(-1).offsetWidth : 0) + 1,
                        aligned: button.top === season.top && button.height === season.height &&
                            season.right === toolbar.right && season.left - button.right === 8,
                        replayTab: new URL(replay.href).searchParams.get('default'),
                    });
                }
                document.querySelector('#toty_button').click();
                return {
                    columnsAligned: seasonControls.every(control => control.columns),
                    tabRows: tabTops.size,
                    tablesFit: seasonControls.every(control => control.fits),
                    controlsAligned: seasonControls.every(
                        control => control.aligned && control.top === seasonControls[0].top
                    ),
                    replayTabs: seasonControls.map(control => control.replayTab),
                    misfitWords,
                    distortedNames,
                    hostLabels: consistentHosts && sharedHosts > 0,
                    breakdown,
                    sourceSans: getComputedStyle(row.cells[2]).fontFamily.includes("Source Sans 3") &&
                        document.fonts.check('12px "Source Sans 3 Variable"'),
                    textSize: parseFloat(getComputedStyle(row.cells[2]).fontSize),
                    pointsVisible: row.cells[3].getBoundingClientRect().right <= viewport,
                    pageOverflow: document.documentElement.scrollWidth > viewport,
                };
            })();"#,
            json!([]),
        )
        .await;
    assert_eq!(standings["columnsAligned"], true, "{standings}");
    assert_eq!(standings["tablesFit"], true, "{standings}");
    assert_eq!(standings["tabRows"], 1, "{standings}");
    assert_eq!(standings["controlsAligned"], true, "{standings}");
    assert_eq!(standings["replayTabs"], json!(["toty", "soty", "coty"]));
    assert_eq!(standings["misfitWords"], json!([]), "{standings}");
    assert_eq!(standings["distortedNames"], json!([]), "{standings}");
    assert_eq!(standings["hostLabels"], true, "{standings}");
    assert_eq!(standings["sourceSans"], true, "{standings}");
    assert_eq!(
        standings["breakdown"],
        json!({
            "open":true, "profile":true, "ranked":true, "total":"66", "counted":"60",
            "bonus":"+6", "autoQual":true, "fits":true, "closed":true
        }),
        "{standings}"
    );
    assert_eq!(standings["pointsVisible"], true, "{standings}");
    assert_eq!(standings["pageOverflow"], false, "{standings}");
    assert!(
        (12.0..=14.0).contains(&standings["textSize"].as_f64().unwrap()),
        "{standings}"
    );
    mobile.audit(&base, &axe, MOBILE).await;
    mobile
        .visit(&format!("{base}/?season=2021&default=online_quals"))
        .await;
    let qualification = mobile
        .evaluate(
            r#"
                const mark = document.querySelector('#online_quals abbr[title="Qualified"]');
                return !!mark?.offsetWidth && mark.offsetWidth <= mark.parentElement.clientWidth;
            "#,
            json!([]),
        )
        .await;
    assert_eq!(qualification, true);
    mobile.visit(&format!("{base}/core/videos/")).await;
    let directory = mobile
        .session_call(
            "/execute/async",
            json!({
                "script": r#"
                    const done = arguments[0];
                    document.fonts.ready.then(() => requestAnimationFrame(() => requestAnimationFrame(() => {
                        const table = document.querySelector('.table-container table');
                        const container = table.parentElement;
                        const cells = [...table.tBodies[0].rows[0].cells];
                        done({
                            fits: container.scrollWidth <= container.clientWidth + 1,
                            labels: cells.every(cell => cell.dataset.column && cell.offsetWidth),
                            sortable: !!table.querySelector('thead a').offsetWidth,
                            linked: !!table.querySelector('tbody a').offsetWidth,
                        });
                    })));
                "#, "args": []
            }),
        )
        .await;
    assert_eq!(
        directory,
        json!({"fits":true, "labels":true, "sortable":true, "linked":true})
    );
    server.abort();
}

#[tokio::test]
async fn chrome_replay_scrubs_the_timeline_and_changes_standings_tabs() {
    if std::env::var("BLACK_ROD_BROWSER_TESTS").as_deref() != Ok("1") {
        return;
    }
    let (_directory, pool) = support::sqlite_fixture().await;
    let state = support::state(pool)
        .with_webpack_stats(&support::root().join("webpack-stats.json"))
        .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server =
        tokio::spawn(async { axum::serve(listener, black_rod::app(state)).await.unwrap() });
    for mobile in [false, true] {
        let driver = Driver::start(mobile).await;
        driver
            .visit(&format!(
                "{base}/standings/replay/?season=2025&default=coty"
            ))
            .await;
        let mut ready = false;
        for _ in 0..80 {
            ready = driver
                .evaluate(
                    "return document.querySelector('#replay-slider')?.disabled === false;",
                    json!([]),
                )
                .await
                == true;
            if ready {
                break;
            }
            sleep(Duration::from_millis(125)).await;
        }
        assert!(ready, "replay should load its timeline, mobile={mobile}");

        let result = driver
            .evaluate(
                r#"
                    const slider = document.querySelector('#replay-slider');
                    const date = document.querySelector('#replay-date-label');
                    const coty = document.querySelector('#replay-coty-body');
                    const firstDate = date.textContent;
                    const firstHasClub = !!coty.querySelector('[data-coty-toggle]');
                    const active = document.querySelector('.tab-pane.active').id;
                    const season = document.querySelector('.dropdown-item[data-replay-board-link].active');
                    const selected = new URL(season.href).searchParams;
                    slider.value = slider.max;
                    slider.dispatchEvent(new Event('input', {bubbles: true}));
                    const lastDate = date.textContent;
                    const lastHasClub = !!coty.querySelector('[data-coty-toggle]');
                    document.querySelector('#replay-soty-tab').click();
                    const switched = document.querySelector('.tab-pane.active').id;
                    const hasSpeakers = !!document.querySelector('#replay-soty-body a[href]');
                    const switchedBoard = new URL(season.href).searchParams.get('default');
                    const ticks = document.querySelectorAll('#replay-ticks .replay-tick-month').length;
                    slider.value = slider.min;
                    slider.dispatchEvent(new Event('input', {bubbles: true}));
                    return {
                        active, switched, hasSpeakers, firstHasClub, lastHasClub,
                        changedDate: firstDate !== lastDate,
                        restoredDate: date.textContent === firstDate,
                        season: selected.get('season'),
                        board: selected.get('default'), switchedBoard, hasTicks: ticks > 0,
                    };
                "#,
                json!([]),
            )
            .await;
        assert_eq!(
            result,
            json!({
                "active": "replay-coty", "switched": "replay-soty", "hasSpeakers": true,
                "firstHasClub": false, "lastHasClub": true, "changedDate": true,
                "restoredDate": true, "season": "2025", "board": "coty",
                "switchedBoard": "soty", "hasTicks": true,
            }),
            "mobile={mobile}"
        );
    }
    server.abort();
}

const PUBLIC: &[(&str, &str)] = &[
    ("/?season=2025", "#toty"),
    ("/?season=2025&default=soty", "#soty.active"),
    ("/?season=2025&default=coty", "#coty.active"),
    ("/live", "#oty_pills"),
    (
        "/standings/replay/?season=2025",
        "#replay-slider:not([disabled])",
    ),
    ("/core/toty?season=2025", ".table"),
    ("/core/soty?season=2025", ".table"),
    ("/core/coty?season=2025", ".table"),
    ("/core/noty?season=2024", ".table"),
    ("/stats/", "#debatersChart"),
    ("/games/", "a[href='/immaculate-grid/'].btn"),
    ("/core/schools/", ".table"),
    ("/core/debaters/", ".table"),
    ("/core/teams/", ".table"),
    ("/core/tournaments/", ".table"),
    ("/core/motions/", "form"),
    ("/core/resources/", ".card"),
    ("/core/videos/", "form"),
    ("/auth/login/", "input[name='username']"),
    ("/accounts/login/", "input[name='login']"),
    ("/search/?q=smith", ".card"),
    ("/core/widgets/recent-results/", ".widget"),
    ("/admin/login/", "#login-form"),
    ("/api/standings/", ".breadcrumb"),
    ("/llm/?endpoint=/api/schools/", ".standalone-page pre"),
    ("/llm/", ".standalone-page h1"),
];

const STAFF: &[(&str, &str)] = &[
    ("/immaculate-grid/", ".immaculate-grid"),
    (
        "/immaculate-grid/leaderboard/",
        ".ranking-periods a[href='#leaders-today'][aria-current]",
    ),
    (
        "/immaculate-grid/leaderboard/#leaders-infinite",
        ".ranking-modes a[href='#leaders-infinite'][aria-current]",
    ),
    (
        "/immaculate-grid/leaderboard/#duel-points",
        ".ranking-periods a[href='#duel-points'][aria-current]",
    ),
    ("/DOTY", "caption"),
    ("/core/admin-tools/", ".card"),
    ("/core/admin/scheduling/", ".card"),
    ("/core/schools/176/edit", ".card"),
    ("/core/debaters/1", ".card"),
    ("/core/tournaments/269", ".card"),
    ("/core/tournaments/import/", ".card"),
    ("/core/motions/create", "input[type='submit']"),
    ("/admin/", "#content-main"),
];

const MOBILE: &[(&str, &str)] = &[
    ("/?season=2025", "#toty"),
    ("/live", "#oty_pills"),
    (
        "/standings/replay/?season=2025",
        "#replay-slider:not([disabled])",
    ),
];

#[tokio::test]
async fn chrome_reviews_a_finished_grid_and_reopens_the_right_answer_key() {
    if std::env::var("BLACK_ROD_BROWSER_TESTS").as_deref() != Ok("1") {
        return;
    }
    let (_directory, pool) = support::empty_sqlite().await;
    let player = support::create_staff(&pool).await;
    let (_, id, mut guesses) = super::grid::completed_board(&pool).await;
    guesses.insert(
        0,
        json!({"cell":1, "person":"d777", "name":"Earlier Miss", "score":null}),
    );
    sqlx::query("INSERT INTO core_immaculategridplay (board_id,user_id,guesses) VALUES ($1,$2,$3)")
        .bind(id)
        .bind(player)
        .bind(json!(guesses).to_string())
        .execute(&pool)
        .await
        .unwrap();
    let state = support::state(pool)
        .with_webpack_stats(&support::root().join("webpack-stats.json"))
        .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server =
        tokio::spawn(async { axum::serve(listener, black_rod::app(state)).await.unwrap() });
    for mobile in [false, true] {
        let driver = Driver::start(mobile).await;
        driver.visit(&format!("{base}/accounts/login/")).await;
        driver
            .evaluate(
                r#"
            const form = document.querySelector('[name=login]').form;
            form.elements.login.value = 'tab';
            form.elements.password.value = 'password';
            form.requestSubmit();
        "#,
                json!([]),
            )
            .await;
        driver.visit(&format!("{base}/immaculate-grid/")).await;
        let review = driver.evaluate(r#"
            return (async () => {
                const find = selector => document.querySelector(selector);
                const waitFor = async selector => {
                    for (let i=0; i<100; i++) {
                        if (find(selector)) return find(selector);
                        await new Promise(resolve => setTimeout(resolve, 100));
                    }
                    throw Error('Missing ' + selector);
                };
                (await waitFor('[data-coach-open="summary"]:enabled')).click();
                const report = await waitFor('[data-coach-report]:not([hidden])');
                const fits = report.scrollWidth <= report.clientWidth + 1;
                const body = find('.coach-body');
                body.focus();
                const scrollable = document.activeElement === body;
                const summary = report.innerText.includes('510 pts');
                find('[data-coach-next]').click();
                find('[data-coach-next]').click();
                const page = find('.coach-square').innerText;
                find('#grid-coach [data-review-cell]').click();
                const square = find('#immaculate-answer-cell').value;
                find('[data-close-answers]').click();
                find('[data-coach-summary]').click();
                find('[data-coach-best]').click();
                const picks = document.querySelectorAll('.coach-lineup button').length;
                find('[data-coach-close]').click();
                find('[data-coach-open="8"]').click();
                return { fits, scrollable, summary, square, picks, miss: page.includes('Earlier Miss'),
                    net: page.includes('55 pts'), last: find('.coach-square').innerText.includes('Completed Answer9') };
            })();
        "#, json!([])).await;
        assert_eq!(
            review,
            json!({"fits":true,"scrollable":true,"summary":true,"square":"1","picks":9,"miss":true,"net":true,"last":true}),
            "mobile={mobile}"
        );
    }
    server.abort();
}
