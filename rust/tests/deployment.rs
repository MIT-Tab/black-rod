#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output},
};

const REVISION: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TOKEN: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Activation {
    sandbox: tempfile::TempDir,
}

impl Activation {
    fn new() -> Self {
        let activation = Self {
            sandbox: tempfile::tempdir().unwrap(),
        };
        let release = format!("standings-rust/releases/{REVISION}");
        for directory in [
            "bin",
            "checkout/deploy",
            "etc/cron.d",
            "etc/default",
            "etc/systemd/system",
            "standings-rust/prepared",
            &release,
        ] {
            fs::create_dir_all(activation.path(directory)).unwrap();
        }
        activation.write("standings-rust/prepared/revision", REVISION);
        activation.write(&format!("{release}/revision"), REVISION);
        activation.write("etc/default/standings-rust", "FIXTURE_CONFIG=retained\n");
        activation.write(
            "etc/default/standings-rust-forum",
            "FORUM_PROFILE_API_TOKEN=old\n",
        );
        activation.write("checkout/.env", "DATABASE_FIXTURE=retained\n");
        activation.write(
            "checkout/deploy/standings-rust.service",
            "service fixture\n",
        );
        activation.write(
            "checkout/deploy/mittab-results-cache.cron",
            "cron fixture\n",
        );
        symlink(
            "releases/previous",
            activation.path("standings-rust/current"),
        )
        .unwrap();
        activation.executable(
            &format!("{release}/black-rod"),
            r#"#!/bin/bash
set -euo pipefail
printf '%s\n' "$1 $ENV $FIXTURE_CONFIG" >> events
test "$DOT_ENV_FILE" = ./checkout/.env
test -f "$BLACK_ROD_RELEASE_ROOT/revision"
test -z "${FORUM_PROFILE_API_TOKEN:-}"
exit "$FIXTURE_MIGRATE_EXIT"
"#,
        );
        activation.executable(
            "bin/systemctl",
            r#"#!/bin/bash
set -euo pipefail
printf '%s\n' "$1" >> events
if [[ $1 = restart ]]; then readlink standings-rust/current >> events; fi
if [[ $1 = is-active ]]; then exit "$FIXTURE_HEALTH_EXIT"; fi
"#,
        );
        // Run the production script with all fixed deployment paths rooted at the fixture.
        let script = include_str!("../../deploy/activate-rust-release.sh")
            .replace("/var/lib/standings-rust", "./standings-rust")
            .replace("/home/rodda/black-rod", "./checkout")
            .replace("/etc/default/", "./etc/default/")
            .replace("/etc/systemd/system/", "./etc/systemd/system/")
            .replace("/etc/cron.d/", "./etc/cron.d/");
        activation.write("activate.sh", &script);
        activation
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.sandbox.path().join(relative)
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.path(path), text).unwrap();
    }

    fn executable(&self, path: &str, text: &str) {
        self.write(path, text);
        fs::set_permissions(self.path(path), fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn run(&self, token: &str, migrate_exit: &str, health_exit: &str) -> Output {
        Command::new("bash")
            .current_dir(self.sandbox.path())
            .args(["activate.sh", REVISION])
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.path("bin").display()),
            )
            .env("FORUM_PROFILE_API_TOKEN", token)
            .env("FIXTURE_MIGRATE_EXIT", migrate_exit)
            .env("FIXTURE_HEALTH_EXIT", health_exit)
            .output()
            .unwrap()
    }

    fn contents(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap()
    }

    fn assert_current(&self, destination: &str) {
        assert_eq!(
            fs::read_link(self.path("standings-rust/current")).unwrap(),
            Path::new(destination)
        );
    }
}

#[test]
fn deployment_rotates_only_the_forum_token_and_migrates_before_activation() {
    let activation = Activation::new();
    let result = activation.run(TOKEN, "0", "0");
    assert!(result.status.success(), "{:?}", result.stderr);
    assert!(result.stdout.is_empty() && result.stderr.is_empty());
    let forum_environment = "etc/default/standings-rust-forum";
    assert_eq!(
        activation.contents(forum_environment),
        format!("FORUM_PROFILE_API_TOKEN={TOKEN}\n")
    );
    assert_eq!(
        activation
            .path(forum_environment)
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        activation.contents("etc/default/standings-rust"),
        "FIXTURE_CONFIG=retained\n"
    );
    assert_eq!(
        activation.contents("checkout/.env"),
        "DATABASE_FIXTURE=retained\n"
    );
    assert_eq!(
        activation.contents("events"),
        format!(
            "migrate production retained\ndaemon-reload\nrestart\nreleases/{REVISION}\nis-active\n"
        )
    );
    activation.assert_current(&format!("releases/{REVISION}"));
    assert_eq!(
        activation.contents("etc/cron.d/black-rod-mittab-cache"),
        "cron fixture\n"
    );
}

#[test]
fn deployment_preserves_configuration_and_previous_release_on_failures() {
    for (token, migrate_exit, health_exit, expected_code, expected_events) in [
        ("invalid-token", "0", "0", 1, None),
        (
            "",
            "23",
            "0",
            23,
            Some("migrate production retained\n".into()),
        ),
        (
            "",
            "0",
            "1",
            1,
            Some(format!(
                "migrate production retained\ndaemon-reload\nrestart\nreleases/{REVISION}\nis-active\nrestart\nreleases/previous\n"
            )),
        ),
    ] {
        let activation = Activation::new();
        let result = activation.run(token, migrate_exit, health_exit);
        assert_eq!(
            result.status.code(),
            Some(expected_code),
            "{:?}",
            result.stderr
        );
        assert!(result.stdout.is_empty() && result.stderr.is_empty());
        assert_eq!(
            fs::read_to_string(activation.path("events")).ok(),
            expected_events
        );
        assert_eq!(
            activation.contents("etc/default/standings-rust-forum"),
            "FORUM_PROFILE_API_TOKEN=old\n"
        );
        assert!(
            !activation
                .path("etc/cron.d/black-rod-mittab-cache")
                .exists()
        );
        activation.assert_current("releases/previous");
    }
}
