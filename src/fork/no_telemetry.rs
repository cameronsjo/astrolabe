//! FORK(no-telemetry): Astrolabe never collects or sends usage data, whatever
//! settings.json, the environment or the build says. Upstream's
//! `src/telemetry.rs` stays as it is and asks here first: with [`OFF`] set it is
//! never on, so its worker deletes the folder an earlier build filled (the
//! install id and the day's counts), and it has nowhere to send a report.

/// Why it's off, in the words `telemetry()` gives mods as `off_because`.
pub const OFF: Option<&str> = Some("Astrolabe");

#[cfg(test)]
mod tests {
    use crate::telemetry;
    use std::time::{Duration, Instant};

    /// With the setting on, a server to send to and no variable that turns it
    /// off, it stays off, and what an earlier build kept is deleted. Runs in a
    /// child with its own app home.
    #[test]
    fn it_stays_off_and_deletes_what_was_kept() {
        const CHILD: &str = "ASTROLABE_TEST_NO_TELEMETRY";
        let me = "fork::no_telemetry::tests::it_stays_off_and_deletes_what_was_kept";
        if std::env::var_os(CHILD).is_none() {
            let home = crate::test_tmp().join(format!("herdr-no-telemetry-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            for k in ["ASTROLABE_HOME", "DO_NOT_TRACK", "HERDR_TELEMETRY", "CI", "GITHUB_ACTIONS", "GITLAB_CI", "CIRCLECI", "BUILDKITE", "JENKINS_URL", "TEAMCITY_VERSION"] {
                child.env_remove(k);
            }
            let out = child
                .args(["--exact", me, "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .env("HERDR_APP_HOME", &home)
                .env("HERDR_TELEMETRY_URL", "http://127.0.0.1:9/report")
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&home);
            let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert!(out.status.success() && log.contains("1 passed"), "{log}");
            return;
        }
        let home = crate::mods::app_dir();
        assert!(std::env::var_os("HERDR_APP_HOME").is_some_and(|h| home == std::path::Path::new(&h)), "never the real app home");
        let kept = home.join("telemetry");
        std::fs::create_dir_all(kept.join("queue")).unwrap();
        std::fs::write(kept.join("id"), "0123456789abcdef0123456789abcdef").unwrap();
        std::fs::write(kept.join("queue/2026-12-01.json"), "{}").unwrap();

        telemetry::start(true);
        telemetry::set_setting(true);
        let start = Instant::now();
        while telemetry::status().is_null() {
            assert!(start.elapsed() < Duration::from_secs(20), "the worker never started");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!telemetry::collecting());
        assert!(!kept.exists(), "what an earlier build kept is still there");
        let status = telemetry::status();
        assert_eq!((&status["enabled"], &status["sends"], &status["off_because"]), (&false.into(), &false.into(), &"Astrolabe".into()), "{status}");
    }
}
