"""Exercise deployment migrations and credential updates without production access."""
import os
from pathlib import Path
import subprocess
import shlex
import sys
import tempfile

import pytest
import yaml


WORKFLOW = Path(__file__).resolve().parents[2] / '.github/workflows/main.yml'


def django_deploy_config():
    workflow = yaml.safe_load(WORKFLOW.read_text())
    steps = workflow['jobs']['deploy']['steps']
    return next(step['with'] for step in steps if step.get('name') == 'Deploy over SSH')


def credential_writer():
    script = django_deploy_config()['script']
    return script.split("<<'PYTHON'\n", 1)[1].split('\nPYTHON', 1)[0]


def test_updates_only_integration_key_preserving_metadata():
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / '.env'
        path.write_text('UNCHANGED="keep me"\nFORUM_PROFILE_API_TOKEN=old\n')
        path.chmod(0o640)
        before = path.stat()
        env = {**os.environ, 'DOT_ENV_FILE': str(path), 'FORUM_PROFILE_API_TOKEN': 'a' * 64}
        result = subprocess.run([sys.executable, '-c', credential_writer()], env=env,
                                capture_output=True, check=True)
        assert result.stdout == b'' and result.stderr == b''
        assert path.read_text() == 'UNCHANGED="keep me"\nFORUM_PROFILE_API_TOKEN=' + "'" + 'a' * 64 + "'\n"
        after = path.stat()
        assert (before.st_mode, before.st_uid, before.st_gid) == (after.st_mode, after.st_uid, after.st_gid)


def test_missing_or_invalid_secret_never_overwrites_config():
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / '.env'
        original = 'UNCHANGED=keep\n'
        path.write_text(original)
        for token, expected in (('', 0), ('bad-token', 1)):
            result = subprocess.run([sys.executable, '-c', credential_writer()],
                                    env={**os.environ, 'DOT_ENV_FILE': str(path),
                                         'FORUM_PROFILE_API_TOKEN': token}, capture_output=True)
            assert result.returncode == expected
            assert token.encode() not in result.stdout if token else result.stdout == b''
            assert path.read_text() == original


@pytest.mark.parametrize(
    "token,install_exit,migrate_exit,expected",
    [("", 0, 0, 0), ("a" * 64, 0, 0, 0), ("bad-token", 0, 0, 1),
     ("", 17, 0, 17), ("", 0, 23, 23)],
)
def test_remote_deployment_script_handles_heredoc_and_stops_on_failure(
        token, install_exit, migrate_exit, expected):
    """Exercise migration ordering and failure handling in the actual SSH script."""
    config = django_deploy_config()
    assert config.get('script_stop') is not True
    assert 'DEPLOY_REVISION' in config['envs'].split(',')
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        binary = root / 'venv' / 'bin' / 'python'
        binary.parent.mkdir(parents=True)
        binary.write_text(
            '#!/bin/sh\n'
            'if [ "$1" = "-m" ]; then\n'
            '  echo "$*" >> stages\n'
            '  exit "$INSTALL_EXIT"\n'
            'fi\n'
            'if [ "$1" = "manage.py" ]; then\n'
            '  echo "$ENV $*" >> stages\n'
            '  exit "$MIGRATE_EXIT"\n'
            'fi\n'
            'exec ' + shlex.quote(sys.executable) + ' "$@"\n'
        )
        binary.chmod(0o700)
        git = binary.parent / 'git'
        git.write_text(
            '#!/bin/sh\n'
            'echo "git $*" >> stages\n'
            'if [ "$1" = "rev-parse" ]; then echo "$DEPLOY_REVISION"; fi\n'
        )
        git.chmod(0o700)
        revision = 'a' * 40
        prepared = root / 'revision'
        prepared.write_text(revision + '\n')
        deploy = root / 'deploy.sh'
        deploy.write_text('#!/bin/sh\necho activated >> stages\ntouch deployed\n')
        deploy.chmod(0o700)
        (root / '.env').write_text('UNCHANGED=keep\n')
        script = config['script'].replace(
            '/home/rodda/black-rod', shlex.quote(str(root)),
        ).replace('/var/lib/standings-rust/prepared/revision', shlex.quote(str(prepared)))
        script = script.split('install -m 644', 1)[0]
        result = subprocess.run(
            ['bash', '-c', script],
            env={**os.environ, 'DOT_ENV_FILE': str(root / '.env'),
                 'FORUM_PROFILE_API_TOKEN': token, 'DEPLOY_REVISION': revision,
                 'INSTALL_EXIT': str(install_exit), 'MIGRATE_EXIT': str(migrate_exit),
                 'PATH': str(binary.parent) + os.pathsep + os.environ['PATH']},
            capture_output=True,
        )
        assert result.returncode == expected, result.stderr.decode()
        assert (root / 'deployed').exists() == (expected == 0)
        stages = (root / 'stages').read_text().splitlines()
        assert stages[:4] == [
            f'git fetch origin {revision}', f'git merge --ff-only {revision}',
            'git rev-parse HEAD', '-m pip install -r requirements.txt -c constraints.txt',
        ]
        if not install_exit:
            assert stages[4] == 'production manage.py migrate --noinput'
        if expected == 0:
            assert stages[-1] == 'activated'
        expected_config = 'UNCHANGED=keep\n'
        if token and expected == 0:
            expected_config += f"FORUM_PROFILE_API_TOKEN='{token}'\n"
        assert (root / '.env').read_text() == expected_config
        assert result.stdout == b''
        if token:
            assert token.encode() not in result.stderr
