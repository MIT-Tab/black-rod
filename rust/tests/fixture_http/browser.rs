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

    async fn login(&self, base: &str) {
        self.visit(&format!("{base}/accounts/login/")).await;
        self.evaluate(
            "document.querySelector('[name=login]').value = 'tab';
             document.querySelector('[name=password]').value = 'password';
             document.querySelector('[name=login]').form.requestSubmit();",
            json!([]),
        )
        .await;
    }

    async fn visit_standings_and_check_ties(&self, base: &str, season: u16) {
        self.visit(&format!("{base}/?season={season}")).await;
        let failures = self
            .evaluate(
                r#"return (async () => {
                    const failures = [];
                    for (const tab of ['soty', 'toty']) {
                        document.getElementById(tab + '_button').click();
                        await document.fonts.ready;
                        const ranks = [...document.querySelectorAll(`#${tab} tbody td:first-child`)]
                            .filter(cell => cell.textContent.trim().startsWith('T-'));
                        if (!ranks.length) failures.push(`${tab}: no tied ranks`);
                        for (const cell of ranks) {
                            // A medal can have its own box below the rank. Measure just the label.
                            const label = cell.textContent.trim();
                            const text = [...cell.childNodes].find(node =>
                                node.nodeType === Node.TEXT_NODE && node.data.trim() === label);
                            if (!text) throw new Error(`Missing rank text for ${tab} ${label}`);
                            const range = document.createRange();
                            range.selectNodeContents(text);
                            const rects = range.getClientRects();
                            const bounds = cell.getBoundingClientRect();
                            if (rects.length !== 1 || rects[0].left < bounds.left - 1 ||
                                rects[0].right > bounds.right + 1) failures.push(`${tab}: ${label}`);
                        }
                    }
                    return failures;
                })();"#,
                json!([]),
            )
            .await;
        assert_eq!(failures, json!([]), "{season} ties must fit on one line");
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
    desktop.visit_standings_and_check_ties(&base, 2025).await;
    desktop
        .evaluate("localStorage.setItem('theme', 'dark');", json!([]))
        .await;
    desktop.audit(&base, &axe, PUBLIC).await;
    desktop.login(&base).await;
    desktop.audit(&base, &axe, STAFF).await;
    drop(desktop);

    let mobile = Driver::start(true).await;
    // These archived Speaker boards include a long host and an 18-letter surname.
    for (year, selector, word) in [
        (2011, "abbr[title='Catholic University']", "Catholic"),
        (2015, "a[href='/core/debaters/2588']", "Venkatasubramanian"),
    ] {
        mobile
            .visit(&format!("{base}/?season={year}&default=soty"))
            .await;
        let intact = mobile
            .evaluate(
                r#"return (async () => {
                    await document.fonts.ready;
                    const [selector, word] = arguments;
                    const link = document.querySelector('#soty tbody ' + selector);
                    if (!link) return false;
                    const nodes = document.createTreeWalker(link, NodeFilter.SHOW_TEXT);
                    for (let text = nodes.nextNode(); text; text = nodes.nextNode()) {
                        const start = text.data.indexOf(word);
                        if (start < 0) continue;
                        const range = document.createRange();
                        range.setStart(text, start);
                        range.setEnd(text, start + word.length);
                        const rect = range.getBoundingClientRect();
                        const cell = link.closest('td').getBoundingClientRect();
                        return range.getClientRects().length === 1 && rect.width > 0 &&
                            rect.left >= cell.left - 1 && rect.right <= cell.right + 1;
                    }
                    return false;
                })();"#,
                json!([selector, word]),
            )
            .await;
        assert_eq!(intact, true, "{year} should show {word} on one line");
    }
    // The 2018 board includes three-digit ties, including T-127.
    mobile.visit_standings_and_check_ties(&base, 2018).await;
    mobile.visit_standings_and_check_ties(&base, 2025).await;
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
                const gridErrors = [];
                const misfitWords = [];
                const distortedNames = [];
                const hosts = new Map();
                const compressedHosts = [];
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
                    if (tab !== 'coty') {
                        for (const line of [board.tHead.rows[0], first]) {
                            // The stacked labels must not paint extra edges over the shared rule.
                            const cells = [...line.cells];
                            if (!parseFloat(getComputedStyle(line).borderBottomWidth) ||
                                cells.slice(1, 3).some(c => getComputedStyle(c).borderWidth !== '0px')) {
                                gridErrors.push(`${tab} row ${line.rowIndex}: split borders`);
                            }
                            const labels = [0, 1, 3].map(i => {
                                const range = document.createRange();
                                range.selectNodeContents(cells[i]);
                                return range.getClientRects()[0];
                            });
                            if (!labels.every(r => r.top === labels[0].top && r.bottom === labels[0].bottom)) {
                                gridErrors.push(`${tab} row ${line.rowIndex}: uneven rank, name and points`);
                            }
                        }
                    }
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
                        for (const link of board.querySelectorAll('tbody td:nth-child(n+5) a')) {
                            const label = link.textContent.trim();
                            const style = getComputedStyle(link.firstElementChild || link);
                            if (style.fontFamily.includes('Narrow') || parseFloat(style.letterSpacing) < 0) {
                                compressedHosts.push(label);
                            }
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
                    gridErrors,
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
                    missingHosts: ['Brown', 'Brown II', 'Fordham', 'Harvard', 'Drexel', 'Rutgers']
                        .filter(name => ![...hosts.values()].includes(name)),
                    compressedHosts,
                    breakdown,
                    equalScores: Math.max(...[...row.cells].slice(4).map(c => c.offsetWidth)) -
                        Math.min(...[...row.cells].slice(4).map(c => c.offsetWidth)) <= 1,
                    phoneFont: getComputedStyle(row.cells[2]).fontFamily.includes("PT Sans") &&
                        document.fonts.check('12px "PT Sans"'),
                    textSize: parseFloat(getComputedStyle(row.cells[2]).fontSize),
                    pointsVisible: row.cells[3].getBoundingClientRect().right <= viewport,
                    pageOverflow: document.documentElement.scrollWidth > viewport,
                };
            })();"#,
            json!([]),
        )
        .await;
    assert_eq!(standings["gridErrors"], json!([]), "{standings}");
    assert_eq!(standings["columnsAligned"], true, "{standings}");
    assert_eq!(standings["tablesFit"], true, "{standings}");
    assert_eq!(standings["tabRows"], 1, "{standings}");
    assert_eq!(standings["controlsAligned"], true, "{standings}");
    assert_eq!(standings["replayTabs"], json!(["toty", "soty", "coty"]));
    assert_eq!(standings["misfitWords"], json!([]), "{standings}");
    assert_eq!(standings["distortedNames"], json!([]), "{standings}");
    assert_eq!(standings["hostLabels"], true, "{standings}");
    assert_eq!(standings["missingHosts"], json!([]), "{standings}");
    assert_eq!(standings["compressedHosts"], json!([]), "{standings}");
    assert_eq!(standings["phoneFont"], true, "{standings}");
    assert_eq!(standings["equalScores"], true, "{standings}");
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
    // Wesleyan has all four lists. Long names and round labels used to stack only some.
    mobile.visit(&format!("{base}/core/tournaments/189")).await;
    let results = mobile
        .evaluate(
            r##"return (async () => {
                await document.fonts.ready;
                const lists = {};
                for (const id of ['varsity', 'novice', 'varsity_speakers', 'novice_speakers']) {
                    document.querySelector(`a[data-ui-tab][href="#${id}"]`).click();
                    await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
                    const table = document.getElementById(id).querySelector('table');
                    lists[id] = table.tHead.offsetHeight > 0 && table.tBodies[0].rows.length > 0 &&
                        table.scrollWidth <= table.parentElement.clientWidth + 1 &&
                        [...table.tBodies[0].rows].every(row =>
                            row.cells.length === 3 && getComputedStyle(row).display === 'table-row' &&
                            [...row.cells].every(cell => cell.scrollWidth <= cell.clientWidth + 1));
                }
                return lists;
            })();"##,
            json!([]),
        )
        .await;
    assert_eq!(
        results,
        json!({"varsity":true, "novice":true, "varsity_speakers":true, "novice_speakers":true})
    );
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
    mobile
        .visit(&format!("{base}/core/videos/?classic=1"))
        .await;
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
async fn chrome_results_preserve_page_layout_filters_and_independent_tabs() {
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
    let desktop = Driver::start(false).await;
    desktop
        .visit(&format!("{base}/core/tournaments/1203"))
        .await;
    let tournament = desktop
        .evaluate(
            r#"
        const box = selector => document.querySelector(selector).getBoundingClientRect();
        const facts = box('.record-summary');
        const teams = box('.team-places');
        const speakers = box('.speaker-places');
        return facts.right <= teams.left && facts.top < teams.bottom && teams.top < facts.bottom &&
            teams.bottom <= speakers.top && teams.left === speakers.left;
    "#,
            json!([]),
        )
        .await;
    assert_eq!(
        tournament, true,
        "facts beside team results, speakers below"
    );
    desktop.visit(&format!("{base}/stats/")).await;
    let statistics = desktop
        .evaluate(
            r#"
        const [first, second] = Array.from(document.querySelectorAll('.statistics-totals'),
            el => el.getBoundingClientRect());
        const chart = document.getElementById('debatersChart').getBoundingClientRect();
        return first.right <= second.left && first.top === second.top &&
            Math.max(first.bottom, second.bottom) <= chart.top && chart.width > first.width + second.width;
    "#,
            json!([]),
        )
        .await;
    assert_eq!(
        statistics, true,
        "two overview columns above the full chart"
    );
    drop(desktop);

    let phone = Driver::start(true).await;
    phone.visit(&format!("{base}/core/debaters/")).await;
    let directory = phone
        .evaluate(
            r#"
        const first = document.querySelector('.directory-results tbody tr a');
        const page = getComputedStyle(document.querySelector('.page-link[aria-current="page"]'));
        return page.color === 'rgb(255, 255, 255)' &&
            page.backgroundColor === 'rgb(2, 95, 176)' &&
            first.getBoundingClientRect().bottom < innerHeight &&
            !document.querySelector('.more-fields').open &&
            document.querySelector('.result-count').textContent.includes(' of ');
    "#,
            json!([]),
        )
        .await;
    assert_eq!(directory, true);
    phone.visit(&format!("{base}/core/debaters/?id=5270")).await;
    let filtered = phone
        .evaluate(
            r#"
        return document.querySelector('.more-fields').open &&
            document.getElementById('id_id').value === '5270' &&
            document.querySelectorAll('.directory-results tbody tr').length === 1;
    "#,
            json!([]),
        )
        .await;
    assert_eq!(filtered, true);

    phone.visit(&format!("{base}/core/tournaments/1203")).await;
    let results = phone
        .evaluate(
            r#"
        const teams = document.getElementById('varsity_button');
        teams.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));
        return !document.getElementById('record-actions') &&
            document.querySelector('#novice_button').getAttribute('aria-selected') === 'true' &&
            !!document.querySelector('#novice').offsetWidth &&
            !!document.querySelector('#varsity_speakers').offsetWidth &&
            !document.querySelector('#novice_speakers').offsetWidth;
    "#,
            json!([]),
        )
        .await;
    assert_eq!(results, true);

    phone
        .visit(&format!("{base}/core/schedules/?season=2025"))
        .await;
    let url = phone
        .evaluate(
            r#"
        const format = document.getElementById('format');
        format.value = 'novice';
        format.dispatchEvent(new Event('change', {bubbles:true}));
        return location.href;
    "#,
            json!([]),
        )
        .await;
    let url = url.as_str().unwrap();
    assert!(
        url.contains("season=2025") && url.contains("format=novice"),
        "{url}"
    );
    phone.visit(url).await;
    let retained = phone
        .evaluate(
            r#"
        const events = document.querySelectorAll('#schedule [data-end]:not([hidden])');
        const months = document.querySelectorAll('#schedule tbody:not([hidden])');
        const headings = document.querySelectorAll('#schedule table caption');
        return headings.length === months.length && [...headings].every(th => th.offsetWidth && th.offsetHeight) &&
            document.getElementById('period').value === 'all' &&
            [...months].every(body => body.querySelector('th[scope="row"] time')) &&
            events.length > 0 && [...events].every(row => row.dataset.tags.includes('novice')) &&
            months.length > 0 && [...months].every(month => month.querySelector('[data-end]:not([hidden])'));
    "#,
            json!([]),
        )
        .await;
    assert_eq!(retained, true);
    phone.visit(&format!("{base}/stats/")).await;
    let series = phone
        .session_call(
            "/execute/async",
            json!({
                "script": r#"
                    const done = arguments[0];
                    const metric = document.getElementById('season-metric');
                    const table = document.querySelector('.season-data table');
                    const ready = (tries) => {
                        if (!table.tBodies[0].rows.length && tries)
                            return setTimeout(() => ready(tries-1), 50);
                        done(Array.from(metric.querySelectorAll('input')).map(option => {
                            option.click();
                            const label = option.labels[0].textContent.trim();
                            const first = table.tBodies[0].rows[0];
                            return option.checked && option.offsetWidth > 0 && !!first && !!first.cells[1].textContent &&
                                table.tHead.rows[0].cells[1].textContent === label &&
                                document.getElementById('debatersChart').getAttribute('aria-label').includes(label);
                        }));
                    };
                    ready(100);
                "#, "args":[]
            }),
        )
        .await;
    assert_eq!(series, json!([true, true, true, true, true, true]));
    server.abort();
}

#[tokio::test]
async fn chrome_result_edits_keep_names_order_and_removed_rows_distinct() {
    if std::env::var("BLACK_ROD_BROWSER_TESTS").as_deref() != Ok("1") {
        return;
    }
    let (_directory, pool) = support::sqlite_fixture().await;
    support::create_staff(&pool).await;
    let state = support::state(pool.clone())
        .with_webpack_stats(&support::root().join("webpack-stats.json"))
        .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server =
        tokio::spawn(async { axum::serve(listener, black_rod::app(state)).await.unwrap() });
    let phone = Driver::start(true).await;
    phone.login(&base).await;
    phone.visit(&format!("{base}/core/tournaments/1203")).await;
    let actions = phone
        .evaluate(
            r#"
                const menu = document.getElementById('record-actions');
                const trigger = document.querySelector('[aria-controls="record-actions"]');
                if (!menu || !trigger || menu.offsetWidth) return false;
                trigger.click();
                const link = menu.querySelector('a[href$="/delete"]');
                if (!link?.offsetWidth) return false;
                link.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true}));
                return !menu.offsetWidth && document.activeElement === trigger;
            "#,
            json!([]),
        )
        .await;
    assert_eq!(actions, true);
    phone
        .visit(&format!(
            "{base}/core/tournaments/data_entry?tournament=1203"
        ))
        .await;
    let edits = phone.session_call("/execute/async",json!({
        "script": r#"
        const done = arguments[0];
        const panel = document.getElementById('varsity_teams-pane');
        const form = document.getElementById('data-entry-form');
        const read = () => new FormData(form);
        const key = (i, field) => 'varsity_teams-' + i + '-' + field;
        const names = (data, i) => ['debater_one','debater_two'].map(field => data.get(key(i,field))).join(',');
        const ready = (tries) => {
            const first = panel.querySelector('[data-move="1"][aria-disabled="false"]');
            if (!first && tries) return setTimeout(() => ready(tries-1), 50);
            if (!first) return done('entry controls did not load');
            const before = read();
            first.click();
            const moved = read();
            const remove = panel.querySelectorAll('.delete-form')[1];
            remove.click();
            const removed = read();
            panel.querySelector('.add-form-btn').click();
            const save = form.querySelector('button[type=submit]');
            const waiting = save.disabled;
            const count = Number(before.get('varsity_teams-TOTAL_FORMS'));
            const added = (left) => {
                if (panel.querySelectorAll('.formset-row').length === count && left)
                    return setTimeout(() => added(left-1), 50);
                const more = read();
                remove.click();
                const restored = read();
                const ids = [...panel.querySelectorAll('[id]')].map(element => element.id);
                done({
                    reordered: names(moved,0) === names(before,1) && names(moved,1) === names(before,0),
                    removed: removed.get(key(1,'DELETE')) === 'on' &&
                        removed.getAll(key(1,'debater_one')).length === 1 && removed.get(key(2,'ORDER')) === '2',
                    added: waiting && !save.disabled &&
                        Number(more.get('varsity_teams-TOTAL_FORMS')) === count+1 &&
                        more.get(key(count,'ORDER')) === String(count),
                    restored: !restored.has(key(1,'DELETE')) && names(restored,1) === names(before,0) &&
                        restored.get(key(2,'ORDER')) === '3',
                    unique: new Set(ids).size === ids.length,
                });
            };
            added(100);
        };
        ready(100);
        "#, "args":[]
    })).await;
    assert_eq!(
        edits,
        json!({"reordered":true, "removed":true, "added":true, "restored":true, "unique":true})
    );
    let created = phone
        .session_call(
            "/execute/async",
            json!({
                "script": r#"
                    const done = arguments[0];
                    const draft = document.getElementById('data-entry-form');
                    const values = () => JSON.stringify([...new FormData(draft)]);
                    const before = values();
                    const form = document.getElementById('debater_create_form');
                    const jump = draft.querySelector('.tab-pane.active .create-debater-link');
                    const back = document.getElementById('back-to-results');
                    draft.querySelectorAll('.formset-row')[5].scrollIntoView();
                    const start = window.scrollY;
                    jump.click();
                    if (document.activeElement !== form.elements.first_name || back.hidden)
                        return done('missing quick-entry navigation');
                    form.elements.first_name.value = 'Sample';
                    form.elements.last_name.value = 'van der Example';
                    form.elements.school.add(new Option('Yale', '10', false, true));
                    form.requestSubmit();
                    const finished = (tries) => {
                        const person = document.querySelector('#new_debaters a');
                        if (!person && tries) return setTimeout(() => finished(tries-1), 50);
                        back.click();
                        done(!!person && person.textContent.includes('Sample van der Example')
                            && document.activeElement === jump && Math.abs(window.scrollY - start) < 2
                            && before === values() && !form.elements.first_name.value);
                    };
                    finished(100);
                "#, "args":[]
            }),
        )
        .await;
    assert_eq!(created, true);
    let count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM core_debater WHERE first_name='Sample' AND last_name='van der Example' AND school_id=10",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    server.abort();
}

#[tokio::test]
async fn chrome_personal_grid_taps_open_the_board_under_the_pointer() {
    if std::env::var("BLACK_ROD_BROWSER_TESTS").as_deref() != Ok("1") {
        return;
    }
    let (_directory, pool) = support::empty_sqlite().await;
    let owner = support::create_staff(&pool).await;
    for day in ["2025-12-01", "2025-12-15"] {
        super::grid::finished_daily_board(&pool, owner, day.parse().unwrap()).await;
    }
    let state = support::state(pool)
        .with_webpack_stats(&support::root().join("webpack-stats.json"))
        .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server =
        tokio::spawn(async { axum::serve(listener, black_rod::app(state)).await.unwrap() });
    let driver = Driver::start(true).await;
    driver.login(&base).await;
    for (index, target) in [
        (0, "time"),
        (0, ".personal-grid-preview"),
        (1, "td:last-child"),
    ] {
        driver
            .visit(&format!(
                "{base}/immaculate-grid/leaderboard/#leaders-personal"
            ))
            .await;
        let expected = driver
            .evaluate(
                r#"
                const rows = document.querySelectorAll('#leaders-personal ~ tbody tr');
                // Older WebKit ignores relative positioning on table rows. Hit-test
                // the coordinates so an overlapping link can actually steal the click.
                for (const row of rows) row.style.position = 'static';
                const row = rows[arguments[0]];
                const target = row.querySelector(arguments[1]);
                target.scrollIntoView({block: 'center', behavior: 'instant'});
                const {x, y, width, height} = target.getBoundingClientRect();
                const date = row.querySelector('time').dateTime;
                document.elementFromPoint(x + width / 2, y + height / 2).click();
                return date;
            "#,
                json!([index, target]),
            )
            .await;
        let opened = driver
            .evaluate(
                "return document.querySelector('main').dataset.day;",
                json!([]),
            )
            .await;
        assert_eq!(opened, expected, "row {index}, {target}");
    }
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
    ("/core/tournaments/", ".table, .directory-grid"),
    ("/core/motions/", "form"),
    ("/core/resources/", ".directory-search, .db-directory"),
    ("/core/videos/", ".directory-search, .db-directory"),
    ("/auth/login/", "input[name='username']"),
    ("/accounts/login/", "input[name='login']"),
    ("/search/?q=smith", ".search-results tbody a"),
    ("/core/widgets/recent-results/", ".widget"),
    ("/admin/login/", "#login-form"),
    ("/api/standings/", ".response-info pre"),
    ("/llm/?endpoint=/api/schools/", ".standalone-page pre"),
    ("/llm/", ".standalone-page h1"),
];

const STAFF: &[(&str, &str)] = &[
    ("/games/link-race/", ".race-course"),
    ("/games/link-race/infinite/", ".race-choices"),
    ("/games/link-race/1v1/", ".race-choices"),
    ("/games/link-race/leaderboard/", ".race-metrics"),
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
        "/immaculate-grid/leaderboard/#leaders-infinite-personal",
        ".ranking-periods a[href='#leaders-infinite-personal'][aria-current]",
    ),
    (
        "/immaculate-grid/leaderboard/#duel-points",
        ".ranking-periods a[href='#duel-points'][aria-current]",
    ),
    (
        "/immaculate-grid/leaderboard/#duel-penalty-personal",
        "[data-duel-modes] a[href='#duel-penalty-personal'][aria-current]",
    ),
    ("/DOTY", "caption"),
    ("/core/admin-tools/", ".admin-tools nav"),
    ("/core/admin/scheduling/", ".card"),
    ("/core/schools/176/edit", ".card"),
    ("/core/debaters/1", ".card"),
    ("/core/tournaments/269", ".event-facts"),
    ("/core/tournaments/import/", "h1"),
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
