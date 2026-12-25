"""Offline checks for watcher state transitions and checkout isolation."""
import importlib.machinery
import importlib.util
import os
import socket
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1] / 'scripts'
loader = importlib.machinery.SourceFileLoader('ci_watch', str(SCRIPTS / 'ci-watch'))
spec = importlib.util.spec_from_loader(loader.name, loader)
watch = importlib.util.module_from_spec(spec)
loader.exec_module(watch)


def rust_toolchain():
    """The project's Rust version, or the stable one that GitHub's runners come with."""
    for toolchain in ('1.94.0', 'stable'):
        try:
            subprocess.run(['cargo', f'+{toolchain}', 'clippy', '--version'], capture_output=True,
                           check=True)
        except (OSError, subprocess.CalledProcessError):
            continue
        return toolchain
    return None


RUST = os.environ.get('RUSTUP_TOOLCHAIN') or rust_toolchain()


def snapshot(sha='abc', status='COMPLETED', conclusion='SUCCESS'):
    return {'headRefOid': sha, 'statusCheckRollup': [
        {'__typename': 'CheckRun', 'name': 'Tests', 'status': status,
         'conclusion': conclusion}]}


class PreviewTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        subprocess.run(['git', 'init', '-q', self.root], check=True)
        with socket.create_server(('127.0.0.1', 0)) as probe:
            self.port = probe.getsockname()[1]
        self.script('node_modules/.bin/webpack', 'true')
        self.addCleanup(self.preview, 'stop')

    def script(self, name, body):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f'#!/usr/bin/env bash\n{body}\n')
        path.chmod(0o755)

    def preview(self, *arguments):
        return subprocess.run([SCRIPTS / 'preview', *arguments], cwd=self.root, check=False,
                              capture_output=True, text=True, timeout=30,
                              env={**os.environ, 'BR_PORT': str(self.port)})

    def answers(self):
        with socket.socket() as probe:
            return probe.connect_ex(('127.0.0.1', self.port)) == 0

    def test_detach_returns_when_ready_and_stop_ends_every_process(self):
        # Like the real one, this server is a child of the script that starts it.
        # It only listens. http.server first looks up a name, which can take a Mac half a minute.
        self.script('bin/dev-server', 'sleep 0.5; python3 -c "import socket, time; '
                                      'server = socket.create_server((\'127.0.0.1\', '
                                      '${BLACK_ROD_BIND#*:})); time.sleep(60)"; true')
        for _ in range(2):
            result = self.preview('--detach')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue(self.answers())
        self.preview('stop')
        deadline = time.monotonic() + 5
        while self.answers() and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(self.answers())

    def test_detach_reports_why_the_preview_could_not_start(self):
        self.script('bin/dev-server', 'echo "error: does not compile"; exit 1')
        result = self.preview('--detach')
        self.assertEqual(result.returncode, 1)
        self.assertIn('error: does not compile', result.stderr)

    def test_detach_does_not_mistake_another_server_for_the_preview(self):
        self.script('bin/dev-server', 'exit 0')
        with socket.create_server(('127.0.0.1', self.port)):
            result = self.preview('--detach')
        self.assertEqual(result.returncode, 1)
        self.assertIn('BR_PORT', result.stderr)


class WatchTests(unittest.TestCase):
    def wait(self, snapshots):
        with patch.object(watch, 'gh_json', side_effect=snapshots), \
             patch.object(watch.time, 'sleep'):
            return watch.wait_for_checks(1, 60, 600)

    def test_pending_and_empty_checks_do_not_complete(self):
        final = snapshot()
        sha, checks = self.wait([
            {'headRefOid': 'abc', 'statusCheckRollup': []},
            snapshot(status='IN_PROGRESS', conclusion=None), final, final])
        self.assertEqual(sha, 'abc')
        self.assertTrue(watch.ok(checks[0]))

    def test_new_head_resets_stability(self):
        sha, _ = self.wait([snapshot('old'), snapshot('new'), snapshot('new')])
        self.assertEqual(sha, 'new')

    def test_transient_error_retries(self):
        self.assertEqual(self.wait([RuntimeError('network'), snapshot(), snapshot()])[0], 'abc')

    def test_timeout(self):
        with patch.object(watch, 'gh_json', return_value=snapshot(status='QUEUED')), \
             patch.object(watch.time, 'monotonic', side_effect=[0, 601]):
            with self.assertRaises(TimeoutError):
                watch.wait_for_checks(1, 60, 600)

    def test_legacy_status_checks(self):
        self.assertTrue(watch.done({'state': 'ERROR'}))
        self.assertFalse(watch.ok({'state': 'ERROR'}))
        self.assertFalse(watch.done({'state': 'PENDING'}))
        self.assertTrue(watch.ok({'state': 'SUCCESS'}))
        self.assertFalse(watch.ok(snapshot(conclusion='CANCELLED')['statusCheckRollup'][0]))

    def test_failure_includes_actions_tail_once_per_run(self):
        checks = [dict(snapshot(conclusion='FAILURE')['statusCheckRollup'][0],
                       name=name, detailsUrl=f'https://github.com/{watch.REPO}/actions/runs/123/job/{i}')
                  for i, name in enumerate(['Lint', 'Tests'])]
        with patch.object(watch, 'actions_log_tail', return_value='assertion failed') as logs:
            passed, summary = watch.report(12, 'abcdefghi', checks)
        self.assertFalse(passed)
        self.assertIn('Lint: FAILURE', summary)
        self.assertIn('Tests: FAILURE', summary)
        self.assertIn('assertion failed', summary)
        logs.assert_called_once()

    def test_external_log_url_is_not_fetched(self):
        with patch.object(watch.subprocess, 'run') as run:
            self.assertIsNone(watch.actions_log_tail('https://github.com/other/repo/actions/runs/1'))
        run.assert_not_called()

    def test_first_failure_returns_with_checks_still_running(self):
        pending = {"__typename": "CheckRun", "name": "Tests", "status": "IN_PROGRESS"}
        failures = [
            {"__typename": "CheckRun", "name": "Lint", "status": "COMPLETED",
             "conclusion": "FAILURE"},
            {"__typename": "StatusContext", "context": "Lint", "state": "FAILURE"},
        ]
        for failure in failures:
            with self.subTest(failure=failure):
                snapshot = {"headRefOid": "abc", "statusCheckRollup": [pending, failure]}
                with patch.object(watch, "gh_json", side_effect=[snapshot]), \
                        patch.object(watch.time, "sleep") as sleep:
                    sha, checks = watch.wait_for_checks(1, 60, 600)
                sleep.assert_not_called()
                passed, summary = watch.report(1, sha, checks, include_logs=False)
                self.assertFalse(passed)
                self.assertIn("Lint: FAILURE", summary)
                self.assertNotIn("Tests:", summary)

    def test_background_pass_writes_result_without_notifying(self):
        check = {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"}
        with tempfile.TemporaryDirectory() as directory, \
                patch.object(watch, "STATE", Path(directory)), \
                patch.object(watch, "wait_for_checks", return_value=("abc", [check])), \
                patch.object(watch, "wake") as wake:
            args = SimpleNamespace(pr=1, interval=60, timeout=600, thread="current-chat")
            watch.background(args)
            wake.assert_not_called()
            self.assertIn("CI PASSED", (Path(directory) / "ci-watch-1.result").read_text())

    def test_background_notifies_before_fetching_logs(self):
        check = {"__typename": "CheckRun", "name": "Lint", "status": "COMPLETED",
                 "conclusion": "FAILURE"}
        with tempfile.TemporaryDirectory() as directory, \
                patch.object(watch, "STATE", Path(directory)), \
                patch.object(watch, "wait_for_checks", return_value=("abc", [check])), \
                patch.object(watch, "wake") as wake, \
                patch.object(watch, "actions_log_tail") as fetch_logs:
            def fetch_tail(*_args):
                wake.assert_called_once()
                return "failure details"

            fetch_logs.side_effect = fetch_tail
            args = SimpleNamespace(pr=1, interval=60, timeout=600, thread="current-chat")
            watch.background(args)
            fetch_logs.assert_called_once()
            thread, message, _ = wake.call_args.args
            self.assertEqual(thread, "current-chat")
            self.assertIn("Lint: FAILURE", message)
            self.assertIn("failure details", (Path(directory) / "ci-watch-1.log").read_text())

    def test_detached_watcher_deduplicates_and_logs_without_queue(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'gh').write_text(
                '#!/usr/bin/env bash\n'
                'if [[ $* != *headRefOid* ]]; then\n'
                '  echo \'{"number":7}\'\n'
                'elif [[ -f "$BLACK_ROD_TEST_COMPLETED" ]]; then\n'
                '  echo \'{"headRefOid":"abc","statusCheckRollup":'
                '[{"__typename":"CheckRun","name":"Lint","status":"COMPLETED",'
                '"conclusion":"FAILURE"}]}\'\n'
                'else\n'
                '  echo \'{"headRefOid":"abc","statusCheckRollup":[]}\'\n'
                'fi\n'
            )
            (root / 'codex').write_text('#!/usr/bin/env bash\nexit 1\n')
            for command in ('gh', 'codex'):
                (root / command).chmod(0o755)
            marker = root / 'complete'
            env = {**os.environ, 'PATH': str(root) + os.pathsep + os.environ['PATH'],
                   'TMPDIR': directory, 'CODEX_THREAD_ID': 'fixture',
                   'BLACK_ROD_TEST_COMPLETED': str(marker)}
            command = [SCRIPTS / 'ci-watch', '7', '--detach', '--interval', '1', '--timeout', '10']
            first = subprocess.run(command, env=env, capture_output=True, text=True, check=True)
            self.assertIn('Codex queue is unavailable', first.stderr)
            second = subprocess.run(command, env=env, capture_output=True, text=True, check=True)
            self.assertIn('Already watching PR #7', second.stdout)
            marker.touch()
            result = root / f'black-rod-ci-{os.getuid()}' / 'ci-watch-7.result'
            deadline = time.monotonic() + 5
            while not result.exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertIn('Lint: FAILURE', result.read_text())


class CheckTests(unittest.TestCase):
    PASSED = "echo 'test result: ok. 3 passed; 0 failed; 0 ignored; finished in 1.00s'"
    FAILED = """cat <<'LOG'
running 2 tests
test grid_opens ... FAILED
failures:

---- grid_opens stdout ----
thread 'grid_opens' (7) panicked at tests/http.rs:3:5:
assertion `left == right` failed
  left: 2
 right: 3
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    grid_opens

test result: FAILED. 1 passed; 1 failed; 0 ignored; finished in 1.00s
LOG
exit 101"""

    def check(self, *arguments, test=PASSED, clippy='true'):
        """Run the helper with a stand-in Cargo. Return its exit code, output and calls."""
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            helper = base / '.agents/skills/black-rod-task/scripts/check'
            helper.parent.mkdir(parents=True)
            shutil.copy(SCRIPTS / 'check', helper)
            (base / 'rust/tests').mkdir(parents=True)
            for name in ('deployment', 'http'):
                (base / f'rust/tests/{name}.rs').touch()
            cargo = base / 'cargo'
            cargo.write_text(f'#!/bin/sh\necho "$@" >> "{base}/calls"\ncase $2 in\n'
                             f'test) {test};;\nclippy) {clippy};;\nesac\n')
            cargo.chmod(0o755)
            result = subprocess.run(
                [helper, *arguments], capture_output=True, text=True, check=False,
                env={**os.environ, 'PATH': f'{base}:{os.environ["PATH"]}'})
            calls = [line.split() for line in (base / 'calls').read_text().splitlines()]
            return result.returncode, result.stdout, {call[1]: call for call in calls}

    def test_runs_what_ci_runs(self):
        code, output, calls = self.check()
        self.assertEqual(code, 0)
        self.assertIn('tests: ok, 3 passed', output)
        self.assertEqual(set(calls), {'test', 'fmt', 'clippy'})
        self.assertEqual('--test=http' in calls['test'], sys.platform == 'darwin')
        self.assertNotIn('--test=deployment', calls['test'])

    def test_arguments_run_only_matching_tests(self):
        code, _, calls = self.check('--test', 'http', 'grid')
        self.assertEqual((code, set(calls)), (0, {'test'}))
        self.assertEqual(calls['test'][-3:], ['--test', 'http', 'grid'])

    def test_failures_are_explained_without_the_rest_of_the_log(self):
        code, output, _ = self.check(
            test=self.FAILED, clippy="echo 'error: useless vec'; echo ' --> a.rs:6'; exit 101")
        self.assertEqual(code, 1)
        for expected in ('1 passed, 1 failed', 'tests/http.rs:3:5', 'right: 3',
                         'clippy: FAILED', 'error: useless vec', '--> a.rs:6'):
            self.assertIn(expected, output)
        for noise in ('running 2 tests', 'RUST_BACKTRACE'):
            self.assertNotIn(noise, output)


class WorktreeTests(unittest.TestCase):
    def test_pr_screenshots_stay_local(self):
        subprocess.run(
            ['git', 'check-ignore', '-q', '--no-index', '.pr-screenshots/desktop.png'],
            cwd=SCRIPTS.parents[3], check=True,
        )
        # The retired workflow saved captures in per-branch folders under docs/img.
        paths = subprocess.check_output(
            ['git', 'ls-files', '--', '.pr-screenshots/', 'docs/pr-images/', 'docs/img/*/*.png'],
            cwd=SCRIPTS.parents[3], text=True,
        )
        for path in paths.splitlines():
            with self.subTest(path=path):
                self.assertTrue(path.startswith('docs/img/'), 'Attach review images to the PR')
                linked = subprocess.run(
                    ['git', 'grep', '--cached', '-qF', '-e', path[len('docs/'):],
                     '--', '*.md', '*.rst', '*.html'],
                    cwd=SCRIPTS.parents[3],
                )
                self.assertEqual(linked.returncode, 0, 'Link this image in docs or attach it to the PR')

    def git(self, directory, *args):
        return subprocess.check_output(
            ['git', '-C', str(directory), *args], text=True
        ).strip()

    def checkout(self, base):
        origin = base / 'origin.git'
        checkout = base / 'black-rod'
        self.git(base, 'init', '-q', '--bare', str(origin))
        self.git(base, 'init', '-q', '-b', 'master', str(checkout))
        self.git(checkout, 'config', 'user.name', 'Fixture')
        self.git(checkout, 'config', 'user.email', 'fixture@example.test')
        self.git(checkout, 'remote', 'add', 'origin', str(origin))
        return checkout

    def publish(self, checkout, files):
        for name, content in files.items():
            (checkout / name).parent.mkdir(exist_ok=True)
            (checkout / name).write_text(content)
        self.git(checkout, 'add', '.')
        self.git(checkout, 'commit', '-qm', 'change')
        self.git(checkout, 'push', '-q', 'origin', 'master')

    def test_worktree_leaves_unrelated_changes_alone(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            checkout = self.checkout(base)
            self.publish(checkout, {'tracked.txt': 'committed'})
            (checkout / 'tracked.txt').write_text('uncommitted')
            (checkout / '.env').write_text('ENV=production\n')

            subprocess.run([SCRIPTS / 'start-task', 'example'], cwd=checkout,
                           capture_output=True, check=True)
            task = base / 'black-rod-example'
            self.assertEqual(self.git(task, 'branch', '--show-current'), 'codex/example')
            self.assertEqual((checkout / 'tracked.txt').read_text(), 'uncommitted')
            self.assertEqual((task / 'tracked.txt').read_text(), 'committed')
            self.assertFalse((task / '.env').exists())

    def test_worktrees_share_compiled_dependencies(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            checkout = self.checkout(base)
            manifest = 'name = "black-rod"\n'
            self.publish(checkout, {'.gitignore': 'target\n', 'rust/Cargo.toml': manifest,
                                    'rust/Cargo.lock': manifest + 'one'})
            # Only where rustup installs them, not on the path, as in many agents' shells.
            home = base / 'home'
            tools = home / '.cargo/bin'
            tools.mkdir(parents=True)
            # The stand-in Cargo compiles whatever its lockfile says, unless that is already built.
            for name, script in {
                'rustc': 'echo rustc',
                'cargo': 'for target; do :; done\n'
                         'lock=${target%/*}/Cargo.lock built=$target/debug/dependency\n'
                         '[ -e "$built" ] && exit\n'
                         'grep -q broken "$lock" && exit 1\n'
                         'mkdir -p "$target/debug"; cp "$lock" "$built"\n'
                         'echo compiled >> "$COMPILE_LOG"',
            }.items():
                (tools / name).write_text(f'#!/bin/sh\n{script}\n')
                (tools / name).chmod(0o755)
            log = base / 'compiled'
            cache = base / 'cache'
            environment = {**os.environ, 'HOME': str(home),
                           'PATH': '/usr/bin:/bin:/usr/sbin:/sbin',
                           'XDG_CACHE_HOME': str(cache), 'COMPILE_LOG': str(log)}
            environment.pop('CARGO_TARGET_DIR', None)

            def start(slug):
                subprocess.run([SCRIPTS / 'start-task', slug], cwd=checkout, env=environment,
                               capture_output=True, check=True)
                return base / f'black-rod-{slug}/rust/target'

            for slug in ('first', 'second'):
                self.assertIn('one', (start(slug) / 'debug/dependency').read_text())
            self.assertEqual(log.read_text().count('compiled'), 1)

            self.publish(checkout, {'rust/Cargo.lock': manifest + 'two'})
            self.assertIn('two', (start('third') / 'debug/dependency').read_text())
            self.assertEqual(len(list(cache.glob('black-rod/rust-dependencies/*'))), 1)

            self.publish(checkout, {'rust/Cargo.lock': manifest + 'broken'})
            self.assertFalse(start('fourth').exists())

    @unittest.skipUnless(RUST, 'needs Rust')
    def test_every_worktree_runs_its_own_code(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            checkout = self.checkout(base)
            package = '[package]\nname = "black-rod"\nversion = "0.1.0"\nedition = "2024"\n'
            self.publish(checkout, {
                '.gitignore': 'target\n', 'rust/Cargo.toml': package,
                'rust/Cargo.lock': 'version = 4\n\n[[package]]\nname = "black-rod"\n'
                                   'version = "0.1.0"\n',
                'rust/src/lib.rs': 'pub const CHECKOUT: &str = "master";\n',
                'rust/src/main.rs': 'fn main() { println!("{}", black_rod::CHECKOUT); }\n'})
            environment = {**os.environ, 'RUSTUP_TOOLCHAIN': RUST,
                           'XDG_CACHE_HOME': str(base / 'cache')}
            environment.pop('CARGO_TARGET_DIR', None)
            slugs = ('first', 'second')
            for slug in slugs:
                subprocess.run([SCRIPTS / 'start-task', slug], cwd=checkout, env=environment,
                               capture_output=True, check=True)
                task = base / f'black-rod-{slug}/rust'
                self.assertTrue((task / 'target').is_dir())
                (task / 'src/lib.rs').write_text(f'pub const CHECKOUT: &str = "{slug}";\n')
                # Cargo recompiles files that are newer than its last build. These look older
                # than every build, so another crate's output would pass for this one's.
                for source in (task / 'src').iterdir():
                    os.utime(source, (1, 1))
            for slug in (*slugs, *slugs):
                output = subprocess.check_output(
                    ['cargo', 'run', '--quiet', '--locked'], text=True,
                    cwd=base / f'black-rod-{slug}/rust', env=environment)
                self.assertEqual(output.strip(), slug)


if __name__ == '__main__':
    unittest.main()
