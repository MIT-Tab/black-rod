---
name: black-rod-task
description: Implement Black Rod features and fixes in isolated worktrees, verify the Rust app and frontend, and deliver pull requests with screenshots and CI failure monitoring.
---

# Black Rod task workflow

## Start

From the starting checkout, run `.agents/skills/black-rod-task/scripts/start-task <slug>` to fetch `origin/master` and create a sibling worktree on `codex/<slug>`. Reuse the worktree if the task already has one. Use Rust 1.94.0 and the Node version in `.nvmrc`. Run `npm ci` when frontend dependencies are needed.

Resolve helpers after changing to the task worktree.

```bash
S="$(git rev-parse --show-toplevel)/.agents/skills/black-rod-task/scripts"
```

## Verify

Use the checks in [pr-checks.yml](../../../.github/workflows/pr-checks.yml) and [rust-native.yml](../../../.github/workflows/rust-native.yml) as the source of truth. Run checks that cover the change before publishing. For Rust, use `cargo +1.94.0 fmt --manifest-path rust/Cargo.toml --check`, `cargo +1.94.0 clippy --manifest-path rust/Cargo.toml --locked --all-targets -- -D warnings`, and the relevant `cargo +1.94.0 test --manifest-path rust/Cargo.toml --locked` tests. For frontend changes, run `npm run lint` and `npm run build`. Check shell helpers with `bash -n`. Run the workflow's offline tests with `python3 -B -m unittest discover -s .agents/skills/black-rod-task/tests` when changing these helpers.

## Capture visible UI changes

Run `"$S/preview"` in a terminal to launch the Rust development server and webpack on loopback with a private fixture database under the worktree's `tmp/`. Set `BR_PORT` to pick a different port. Keep the server running while capturing and stop it when finished. For authenticated pages, run `"$S/preview" seed-user` after startup to enable the local `tab` fixture login.

Capture the changed state on desktop and mobile using your available browser tool. The screenshot helper uses Selenium in a separate environment and can sign in, click selectors, wait for a state, and capture an element or the full page.

```bash
python3 -m venv tmp/black-rod-task/screenshots
tmp/black-rod-task/screenshots/bin/pip install -r "$S/../requirements.txt"
tmp/black-rod-task/screenshots/bin/python "$S/shot.py" / tmp/desktop.png
tmp/black-rod-task/screenshots/bin/python "$S/shot.py" --mobile / tmp/mobile.png
```

Pass `--login` after seeding the fixture account. Selenium Manager can supply Chrome and its matching driver. Set `CHROME_BIN` and `CHROMEDRIVER_BIN` to use an installed pair. Review the images before publishing and use fixture or synthetic data.

## Open the PR and watch CI

Feature and bug-fix requests authorize this handoff unless the user asks for local work. Commit the implementation first. For UI changes, run `"$S/pr-images" tmp/desktop.png tmp/mobile.png` and include its Markdown in the PR body. It commits the named PNGs under `docs/img/<slug>/`, pushes the branch, and prints image URLs pinned to the commit. For other changes, push with `git push -u origin HEAD`.

Open or update the PR against `master` with a summary and verification results. With `gh`, use `--body-file` for the description. After opening the PR or pushing an update, run `"$S/ci-watch" <pr-number> --detach` once and hand off the PR link. The watcher tracks the current PR head, alerts on the first failure, and records the result locally. It queues failures to `CODEX_THREAD_ID` when `codex queue` is available. Use the printed result path when notifications are unavailable. A successful run ends quietly.
