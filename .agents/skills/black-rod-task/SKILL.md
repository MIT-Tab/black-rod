---
name: black-rod-task
description: Implement Black Rod features and fixes in isolated worktrees, verify the Rust app and frontend, and deliver pull requests with screenshots and CI failure monitoring.
---

# Black Rod task workflow

## Start

From the starting checkout, run `.agents/skills/black-rod-task/scripts/start-task <slug>` to fetch `origin/master` and create a sibling worktree on `codex/<slug>`. It also copies in compiled Rust dependencies. The first run after `Cargo.lock` changes compiles them, which takes a few minutes. Reuse the worktree if the task already has one. Use Rust 1.94.0 and the Node version in `.nvmrc`. Run `npm ci` when frontend dependencies are needed.

Resolve helpers after changing to the task worktree.

```bash
S="$(git rev-parse --show-toplevel)/.agents/skills/black-rod-task/scripts"
```

## Verify

Use the checks in [pr-checks.yml](../../../.github/workflows/pr-checks.yml) and [rust-native.yml](../../../.github/workflows/rust-native.yml) as the source of truth. Run checks that cover the change before publishing. For Rust, run `"$S/check"`. It runs the format check, clippy and the tests in one call and prints only failures. While editing, pass `cargo test` arguments to run fewer tests, as in `"$S/check" --test fixture_http grid`. For frontend changes, run `npm run lint` and `npm run build`. Check shell helpers with `bash -n`. Run the workflow's offline tests with `python3 -B -m unittest discover -s .agents/skills/black-rod-task/tests` when changing these helpers.

## Capture visible UI changes

Run `"$S/preview" --detach` to launch the Rust development server and webpack on loopback with a private fixture database under the worktree's `tmp/`. It returns when the site is ready, or prints why it isn't. Run it again after changing Rust code. Set `BR_PORT` to pick a different port. Run `"$S/preview" stop` when finished. For authenticated pages, run `"$S/preview" seed-user` after startup to enable the local `tab` fixture login.

Capture the changed state on desktop and mobile using your available browser tool. The screenshot helper uses Selenium in a separate environment and can sign in, click selectors, wait for a state, and capture an element or the full page.

```bash
python3 -m venv tmp/black-rod-task/screenshots
tmp/black-rod-task/screenshots/bin/pip install -r "$S/../requirements.txt"
tmp/black-rod-task/screenshots/bin/python "$S/shot.py" / .pr-screenshots/desktop.png
tmp/black-rod-task/screenshots/bin/python "$S/shot.py" --mobile / .pr-screenshots/mobile.png
```

Pass `--login` after seeding the fixture account. Selenium Manager can supply Chrome and its matching driver. Set `CHROME_BIN` and `CHROMEDRIVER_BIN` to use an installed pair. Review the images before publishing and use fixture or synthetic data.

## Open the PR and watch CI

Feature and bug-fix requests authorize this handoff unless the user asks for local work.

Commit the implementation and push with `git push -u origin HEAD`. Describe the
change, validation and limitations in a body file and set `body` to its path.
For visible changes, include the tested commit SHA and attach reviewed fixture
screenshots directly. Omit the attachment flags for non-UI work.
Keep review images out of Git. Reserve `docs/img/` for published documentation.

```bash
gh pr create -R MIT-Tab/black-rod --base master --head "$(git branch --show-current)" \
  --title "..." --body-file "$body" \
  --attach .pr-screenshots/desktop.png --attach .pr-screenshots/mobile.png
```

For an existing PR, use `gh pr edit NUMBER -R MIT-Tab/black-rod --attach FILE` for
missing images. Verify the saved PR body, including after an upload error, as
a partial upload can still create the PR. Retry only missing files. For a large
review, put representative views in the body and use `gh pr comment --attach`
for other requested images (50 files per command). If the CLI lacks `--attach`,
use the GitHub web uploader or report the missing evidence.

After opening the PR or pushing an update, run `"$S/ci-watch" <pr-number> --detach` once and hand off the PR link. The watcher tracks the current PR head, alerts on the first failure, and records the result locally. It queues failures to `CODEX_THREAD_ID` when `codex queue` is available. Use the printed result path when notifications are unavailable. A successful run ends quietly.
