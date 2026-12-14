//! FORK(app-update): the app's built-in updater (`src/update.rs`) for the
//! fork's everyday Mac build. Upstream's updater installs upstream's builds
//! from releases.herdr.dev and only in a release build (`HERDR_APP_RELEASE`,
//! which also turns on upstream's telemetry, so the fork never sets it).
//! Here, an installed fork daily build (bundle id `com.artificermade.astrolabe`,
//! as `fork-mac-build.yml` signs it) checks the fork's own feed instead:
//! `latest.json` on the release `app-latest`, which
//! `.github/workflows/fork-app-latest.yml` moves only to a build that passed
//! CI and its attestation check. Each fork build carries its own version
//! (`scripts/fork/stamp-version`), so upstream's version compare works.
//!
//! A download is installed only when it is signed by the fork's Developer ID
//! team with that bundle id (the same requirement the sign job checks), on top
//! of upstream's sha256 and signature checks. herdr-core updates are
//! unchanged: they still come from upstream (`checks_core`).

use std::path::Path;
use std::sync::OnceLock;

/// The fork's feed. Public repo: no token needed.
pub const MANIFEST_URL: &str =
    "https://github.com/cameronsjo/herdr-app/releases/download/app-latest/latest.json";
/// The bundle id and Developer ID team of the fork's signed daily build.
pub const DAILY_ID: &str = "com.artificermade.astrolabe";
pub const TEAM: &str = "5H883FMW6H";

/// `codesign -R` requirement: a Developer ID Application certificate from
/// Apple, of the fork's team, for the daily bundle id. A copy of the one in
/// `fork-mac-build.yml`'s sign job.
pub fn requirement() -> String {
    format!(
        "=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{TEAM}\" and identifier \"{DAILY_ID}\""
    )
}

/// This app is the fork's installed daily build, so it updates from the
/// fork's feed. Read once: `root` counts only on the first call (every caller
/// passes `update::root()`, itself read once). Off for an isolated dev run (its own app home),
/// as `checks_core` does.
pub fn enabled(root: Option<&Path>) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        cfg!(target_os = "macos")
            && cfg!(feature = "browser-pane")
            && std::env::var_os("HERDR_APP_HOME").is_none()
            && root.and_then(bundle_id).as_deref() == Some(DAILY_ID)
    })
}

/// The manifest to read: the fork's feed when [`enabled`], else upstream's.
pub fn manifest_url(root: Option<&Path>, upstream: String) -> String {
    if enabled(root) {
        MANIFEST_URL.to_owned()
    } else {
        upstream
    }
}

/// Where a release's notes (`changelog.md`) are: beside the fork's tarball
/// when [`enabled`] (`fork-mac-build.yml` uploads it there,
/// `scripts/fork/release-notes` writes it), else upstream's URL. `None` for a
/// fork release URL of another shape: no notes then, never upstream's.
pub fn notes_url(root: Option<&Path>, release_url: &str, upstream: String) -> Option<String> {
    if !enabled(root) {
        return Some(upstream);
    }
    fork_notes_url(release_url)
}

fn fork_notes_url(release_url: &str) -> Option<String> {
    let prefix = MANIFEST_URL.strip_suffix("app-latest/latest.json")?;
    let (dir, file) = release_url.strip_prefix(prefix)?.split_once('/')?;
    let sha = dir.strip_prefix("browser-")?;
    (sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) && file == "herdr-browser-webkit.tar.gz")
        .then(|| format!("{prefix}{dir}/changelog.md"))
}

fn bundle_id(root: &Path) -> Option<String> {
    let out = std::process::Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print :CFBundleIdentifier"])
        .arg(root.join("Contents/Info.plist"))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Refuses a downloaded app that isn't the fork's signed, notarized daily
/// build: the same checks `daily-update` and `browser-daily on` make before
/// installing (`genuine_devid`), minus `stapler validate` (`xcrun` may be
/// missing; spctl's notarization verdict stands in). Runs before upstream's
/// own signature handling, which would otherwise re-sign an ad hoc build.
/// Does nothing for upstream's own updates.
pub fn check_download(root: Option<&Path>, app: &Path) -> Result<(), String> {
    if !enabled(root) {
        return Ok(());
    }
    // A real folder, not a symlink to one elsewhere on disk.
    if !std::fs::symlink_metadata(app).is_ok_and(|m| m.is_dir()) {
        return Err(format!(
            "the download has no app folder at {}",
            app.display()
        ));
    }
    let out = command("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict", "-R"])
        .arg(requirement())
        .arg(app)
        .output()
        .map_err(|e| format!("codesign: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "the download is not the fork's build (Developer ID team {TEAM}, {DAILY_ID}): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let out = command("/usr/sbin/spctl")
        .args(["-a", "-t", "exec", "-vv"])
        .arg(app)
        .output()
        .map_err(|e| format!("spctl: {e}"))?;
    // spctl prints its verdict on stderr; read both, as the scripts' 2>&1 do.
    let verdict = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if notarized(out.status.success(), &verdict) {
        Ok(())
    } else {
        Err(format!(
            "the download is not a notarized Developer ID app: {}",
            verdict.trim()
        ))
    }
}

/// spctl's verdict as the sign job and `genuine_devid` read it: exit 0,
/// "accepted" and the notarized source. "security disabled" (Gatekeeper off)
/// is not a pass here: the app has no stapler check to fall back on.
fn notarized(ok: bool, verdict: &str) -> bool {
    ok && verdict.contains(": accepted")
        && verdict.contains("source=Notarized Developer ID")
        && !verdict.contains("security disabled")
}

fn command(program: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.stdin(std::process::Stdio::null());
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requirement_matches_the_sign_jobs_copy() {
        let yml = include_str!("../../.github/workflows/fork-mac-build.yml");
        let line = yml
            .lines()
            .find(|l| l.contains("codesign --verify --strict -R"))
            .expect("sign job requirement");
        let theirs = line
            .replace("\\\"", "\"")
            .replace("$TEAM", TEAM)
            .replace("$DAILY_ID", DAILY_ID);
        assert!(
            theirs.contains(&requirement()),
            "{theirs}\n!=\n{}",
            requirement()
        );
        assert!(yml.contains(&format!("DAILY_ID: {DAILY_ID}")));
        assert!(yml.contains(&format!("TEAM: {TEAM}")));
    }

    #[test]
    fn the_feed_is_the_release_fork_app_latest_moves() {
        let script = include_str!("../../scripts/fork/app-latest");
        assert!(script.contains("latest_tag=app-latest"));
        assert!(MANIFEST_URL.ends_with("/releases/download/app-latest/latest.json"));
    }

    #[test]
    fn notarized_needs_exit_0_accepted_and_the_notarized_source() {
        let good = "/A/Herdr.app: accepted\nsource=Notarized Developer ID\norigin=Developer ID Application: X (5H883FMW6H)";
        assert!(notarized(true, good));
        assert!(!notarized(false, good));
        assert!(!notarized(
            true,
            "/A/Herdr.app: accepted\nsource=Developer ID"
        ));
        assert!(!notarized(
            true,
            "/A/Herdr.app: rejected\nsource=Notarized Developer ID"
        ));
        assert!(!notarized(
            true,
            "/A/Herdr.app: accepted\nsource=Notarized Developer ID\nassessments are security disabled"
        ));
    }

    // enabled() is read once per process: every test here sees it off.
    #[test]
    fn off_without_a_daily_bundle() {
        // No bundle (a source build, Linux, tests): upstream's URL, no check.
        assert_eq!(manifest_url(None, "u".into()), "u");
        assert!(check_download(None, Path::new("/nonexistent")).is_ok());
        assert_eq!(notes_url(None, "x", "u".into()).as_deref(), Some("u"));
    }

    #[test]
    fn notes_sit_beside_the_fork_tarball() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let base = "https://github.com/cameronsjo/herdr-app/releases/download";
        assert_eq!(
            fork_notes_url(&format!("{base}/browser-{sha}/herdr-browser-webkit.tar.gz")),
            Some(format!("{base}/browser-{sha}/changelog.md"))
        );
        for bad in [
            format!("https://example.com/browser-{sha}/herdr-browser-webkit.tar.gz"),
            format!("{base}/browser-{sha}/other.tar.gz"),
            format!("{base}/browser-{sha}/x/herdr-browser-webkit.tar.gz"),
            format!("{base}/browser-xyz/herdr-browser-webkit.tar.gz"),
            format!("{base}/app-latest/herdr-browser-webkit.tar.gz"),
        ] {
            assert_eq!(fork_notes_url(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_mac_build_uploads_the_notes_it_names() {
        let yml = include_str!("../../.github/workflows/fork-mac-build.yml");
        // Publish checks out into src/, sparse: the script must be in the list.
        assert!(yml.contains("bash src/scripts/fork/release-notes \"$want\" \"$GITHUB_SHA\" > dist/changelog.md"));
        // lines(): a Windows checkout has CRLF endings.
        assert!(yml.lines().any(|l| l.trim_end() == "            scripts/fork/release-notes"));
        assert!(yml.contains("files+=(dist/changelog.md)"));
    }
}
