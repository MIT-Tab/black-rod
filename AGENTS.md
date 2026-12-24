# Black Rod repository instructions

- A request to implement a feature or fix a bug authorizes pushing the task branch and opening or updating its pull request after verification. Follow any explicit request to keep the work local.
- For implementation tasks, read the repository's [black-rod-task skill](.agents/skills/black-rod-task/SKILL.md) before editing. Use the version from current `origin/master` if the starting checkout predates the skill.
- Use a dedicated sibling worktree based on fresh `origin/master` and preserve the starting checkout's changes. Continue in an existing dedicated task worktree when one is available.
- Verify visible UI changes on desktop and mobile. Attach local fixture screenshots directly to the PR and identify the tested commit SHA. Never commit PR screenshots.
- After opening or updating a PR, start one detached CI watcher. It reports failures to the current Codex thread when available and records results locally otherwise.
