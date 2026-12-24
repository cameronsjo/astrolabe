//! `astrolabe-ctl stack status | upgrade`: one view of the five pieces that run together on
//! a Mac (Astrolabe.app, the relay trio, herdr-core, forgectl, cadence-hooks), and one upgrade
//! step for the part this crate owns (the relay).
//!
//! The rows come from the pure [`rows`] over [`ProbeResults`]; [`probe`] gathers them.
//! Neither `status` nor `upgrade --dry-run` changes anything: they never create the state
//! directory, `relay.lock` or a record line, never execute the installed relay, and never
//! start one (`operator.sock` gets only a `status` request, when something answers there).
//! They may run the bundled relay's `--version`, only after its signature check passes, as
//! the installer does.

use std::fmt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use crate::install::{
    self, Action, Actor, Bundle, BundledTrio, DeferReason, Installer, Mode, Outcome, RelayState,
    RunError, Survey, Trio,
};

/// The app updater's feed (`src/fork/update.rs` `MANIFEST_URL`; a test compares them).
pub const FEED_URL: &str =
    "https://github.com/cameronsjo/herdr-app/releases/download/app-latest/latest.json";
/// Where forgectl's notarization is tracked.
// debt: forgectl reads `not notarized` until its releases are notarized; drop this link when cameronsjo/forgectl#1658 ships
pub const FORGECTL_NOTARIZE_ISSUE: &str = "cameronsjo/forgectl#1658";

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const SPCTL_TIMEOUT: Duration = Duration::from_secs(20);
const BREW_TIMEOUT: Duration = Duration::from_secs(60);
const FEED_TIMEOUT: Duration = Duration::from_secs(10);

// ---- the pure core -------------------------------------------------------------------------

/// One command's result: its exit code (`None` when killed by a signal), its stdout and its
/// stderr. JSON and versions are read from stdout only, so a warning on stderr cannot corrupt
/// them; `spctl` and `xattr` (which write to stderr) and error messages read both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdOut {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOut {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// Stdout followed by stderr.
    pub fn text(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

/// A brew-installed program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolProbe {
    pub name: &'static str,
    /// `None`: not found on the search path.
    pub found: Option<ToolFound>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolFound {
    pub path: PathBuf,
    /// `<path> --version`.
    pub version: Result<CmdOut, String>,
    /// `spctl -a -vv -t exec <path>`.
    pub spctl: Result<CmdOut, String>,
    /// `xattr -p com.apple.quarantine <path>`.
    pub xattr: Result<CmdOut, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppProbe {
    /// `Herdr --version` inside the bundle; `None` when there is no Astrolabe.app.
    pub installed: Option<Result<CmdOut, String>>,
    /// `curl` of the feed.
    pub feed: Result<CmdOut, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayProbe {
    /// The bundle against the installed trio; `Err` is the installer's outcome for it.
    pub trio: Result<Survey, Outcome>,
    /// The bundled trio's hashes, as far as they were read (also when `trio` is `Err`).
    pub bundled: Trio,
    pub record_text: Result<String, String>,
    pub held: bool,
    pub state: RelayState,
    /// When the running relay started (Unix seconds), when it runs and that could be read.
    pub started_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResults {
    pub app: AppProbe,
    pub relay: RelayProbe,
    /// `hc --version`; `None` when `hc` is not found.
    pub herdr_core: Option<Result<CmdOut, String>>,
    /// `brew outdated --json=v2`.
    pub brew_outdated: Result<CmdOut, String>,
    pub forgectl: ToolProbe,
    pub cadence_hooks: ToolProbe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Current,
    UpdateReady,
    InstallPending,
    Held,
    InstallRefused,
    NotNotarized,
    Blocked,
    ManagedByApp,
    Missing,
    /// A probe failed; never read as current.
    Unknown,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Current => "current",
            State::UpdateReady => "update ready",
            State::InstallPending => "install pending",
            State::Held => "held",
            State::InstallRefused => "install refused",
            State::NotNotarized => "not notarized",
            State::Blocked => "blocked",
            State::ManagedByApp => "managed by app",
            State::Missing => "missing",
            State::Unknown => "unknown",
        }
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: &'static str,
    pub installed: String,
    pub latest: String,
    pub state: State,
    /// Why the row reads as it does, when that is not obvious.
    pub reason: Option<String>,
    /// The next step, for every row that is not `current`.
    pub next: Option<String>,
}

fn row(name: &'static str, installed: &str, latest: &str, state: State) -> Row {
    Row {
        name,
        installed: installed.to_string(),
        latest: latest.to_string(),
        state,
        reason: None,
        next: None,
    }
}

impl Row {
    fn because(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }
    fn then(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }
}

/// The first word of `text` that reads as a version (`0.72.0`, `v1.2`, `0.1.21-fork-000323`).
pub fn find_version(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';')))
        .map(|w| w.strip_prefix('v').unwrap_or(w))
        .find(|w| {
            w.starts_with(|c: char| c.is_ascii_digit())
                && w.contains('.')
                && w.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
        })
        .map(str::to_string)
}

/// `a` is a later version than `b`: the app updater's compare (`src/update.rs` `newer`),
/// semver-like, where `0.2.0-rc.1` comes before `0.2.0`.
pub fn newer(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> (Vec<u64>, Option<&str>) {
        let v = v.trim_start_matches('v');
        let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p)));
        (
            core.split('.').map(|n| n.parse().unwrap_or(0)).collect(),
            pre,
        )
    }
    let ((ca, pa), (cb, pb)) = (parts(a), parts(b));
    match ca.cmp(&cb) {
        std::cmp::Ordering::Equal => match (pa, pb) {
            (None, Some(_)) => true,
            (Some(x), Some(y)) => x > y,
            _ => false,
        },
        o => o == std::cmp::Ordering::Greater,
    }
}

/// Gatekeeper's verdict on a command-line program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gatekeeper {
    Accepted,
    /// "the code is valid but does not seem to be an app": a validly signed plain binary.
    NotAnApp,
    /// Rejected as `source=Unnotarized Developer ID`.
    Unnotarized,
    /// Rejected for another reason; the text says which.
    Rejected(String),
}

/// `spctl -a -vv -t exec <path>` text to a verdict. `spctl` has no machine-readable output, so
/// text this does not recognize is an error (the row reads `unknown`, never `current`).
pub fn parse_spctl(out: &CmdOut) -> Result<Gatekeeper, String> {
    let all = out.text();
    let text = all.trim();
    let first = text.lines().next().unwrap_or_default();
    if first.ends_with(": accepted") && out.ok() {
        return Ok(Gatekeeper::Accepted);
    }
    if first.ends_with(": rejected (the code is valid but does not seem to be an app)") {
        return Ok(Gatekeeper::NotAnApp);
    }
    if first.ends_with(": rejected") || first.contains(": rejected (") {
        if text
            .lines()
            .any(|l| l.trim() == "source=Unnotarized Developer ID")
        {
            return Ok(Gatekeeper::Unnotarized);
        }
        return Ok(Gatekeeper::Rejected(text.replace('\n', "; ")));
    }
    Err(format!("unrecognized spctl output {text:?}"))
}

/// `xattr -p com.apple.quarantine <path>`: whether the quarantine attribute is set.
pub fn parse_xattr(out: &CmdOut) -> Result<bool, String> {
    if out.ok() {
        return Ok(true);
    }
    let text = out.text();
    if out.code == Some(1) && text.contains("No such xattr") {
        return Ok(false);
    }
    Err(format!("xattr failed: {}", text.trim()))
}

/// The newer version brew offers for `name` (a formula or a cask, plain or tap-qualified), or
/// `None` when it is not outdated.
pub fn parse_outdated(out: &CmdOut, name: &str) -> Result<Option<String>, String> {
    if !out.ok() {
        return Err(format!("brew outdated failed: {}", out.text().trim()));
    }
    let v: serde_json::Value = serde_json::from_str(out.stdout.trim())
        .map_err(|e| format!("brew outdated gave unreadable JSON: {e}"))?;
    let mut found = None;
    for kind in ["formulae", "casks"] {
        let list = v
            .get(kind)
            .and_then(|l| l.as_array())
            .ok_or_else(|| format!("brew outdated JSON has no {kind} list"))?;
        for item in list {
            let n = item
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or_default();
            if n == name || n.rsplit('/').next() == Some(name) {
                found = item
                    .get("current_version")
                    .and_then(|c| c.as_str())
                    .map(str::to_string);
            }
        }
    }
    Ok(found)
}

/// The feed's `version`: `x.y.z`, with or without a `-suffix`. Anything else is an error, since
/// [`newer`] reads a part that is not a number as 0, which would look up to date.
pub fn parse_feed(out: &CmdOut) -> Result<String, String> {
    if !out.ok() {
        return Err(format!("feed unreachable: {}", out.text().trim()));
    }
    let v: serde_json::Value =
        serde_json::from_str(out.stdout.trim()).map_err(|e| format!("feed is not JSON: {e}"))?;
    let version = v
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "feed has no version".to_string())?;
    let (core, suffix) = version.split_once('-').unwrap_or((version, "none"));
    if install::Version::parse(core).is_none() || suffix.is_empty() {
        return Err(format!("feed has an unreadable version {version:?}"));
    }
    Ok(version.to_string())
}

/// `ps -o etime=` (`[[dd-]hh:]mm:ss`) in seconds.
pub fn parse_etime(text: &str) -> Option<u64> {
    let t = text.trim();
    let (days, rest) = match t.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, t),
    };
    let mut secs = 0u64;
    let parts: Vec<&str> = rest.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    for p in parts {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        secs = secs * 60 + p.parse::<u64>().ok()?;
    }
    Some(days * 86_400 + secs)
}

/// `YYYY-MM-DDTHH:MM:SSZ` (as [`install::utc_stamp`] writes it) in Unix seconds.
pub fn parse_utc_stamp(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let p = s.get(r)?;
        p.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| p.parse().ok())?
    };
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hh, mm, ss) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm), the inverse of utc_stamp.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + hh * 3600 + mm * 60 + ss).ok()
}

/// The time of the last record line that changed what is installed.
pub fn last_install_secs(record_text: &str) -> Option<u64> {
    record_text
        .lines()
        .filter(|l| matches!(install::parse_record_line(l), Ok(Some(_))))
        .filter_map(|l| l.split_whitespace().next().and_then(parse_utc_stamp))
        .next_back()
}

fn app_row(p: &AppProbe) -> Row {
    const NAME: &str = "Astrolabe";
    let latest = parse_feed_result(&p.feed);
    let installed = match &p.installed {
        None => {
            return row(NAME, "-", latest.as_deref().unwrap_or("-"), State::Missing)
                .because("no Astrolabe.app in ~/Applications")
                .then("install Astrolabe.app into ~/Applications");
        }
        Some(Err(e)) => {
            return row(NAME, "-", "-", State::Unknown)
                .because(e.clone())
                .then("check Astrolabe.app: its version could not be read");
        }
        Some(Ok(out)) if !out.ok() => {
            return row(NAME, "-", "-", State::Unknown)
                .because(format!("Herdr --version failed: {}", out.text().trim()))
                .then("check Astrolabe.app: its version could not be read");
        }
        Some(Ok(out)) => match out.stdout.trim().strip_prefix("herdr-app ") {
            Some(v) => v.to_string(),
            None => {
                return row(NAME, "-", "-", State::Unknown)
                    .because(format!(
                        "unexpected Herdr --version output {:?}",
                        out.text().trim()
                    ))
                    .then("check Astrolabe.app: its version could not be read");
            }
        },
    };
    match latest {
        Err(e) => row(NAME, &installed, "-", State::Unknown)
            .because(e)
            .then("check the network; the app's update feed could not be read"),
        Ok(latest) if newer(&latest, &installed) => {
            row(NAME, &installed, &latest, State::UpdateReady).then(format!(
                "Astrolabe {latest} is ready: use Restart in Astrolabe"
            ))
        }
        Ok(latest) => row(NAME, &installed, &latest, State::Current),
    }
}

fn parse_feed_result(feed: &Result<CmdOut, String>) -> Result<String, String> {
    feed.as_ref().map_err(Clone::clone).and_then(parse_feed)
}

/// `stack upgrade`'s mode, which `status` also judges by.
pub const UPGRADE_MODE: Mode = Mode {
    actor: Actor::StackUpgrade,
    force_dev: false,
    stop_idle: true,
};

/// Why a relay row whose trio [`install::describe`] calls a mix needs a step.
const MIXED: &str = "an interrupted install or rollback left a mix of two relay releases";

fn relay_row(p: &RelayProbe) -> Row {
    const NAME: &str = "relay";
    let record_text = match &p.record_text {
        Ok(t) => t.as_str(),
        Err(e) => {
            return row(NAME, "-", "-", State::Unknown)
                .because(e.clone())
                .then("check ~/.local/state/astrolabe/installed");
        }
    };
    // A recorded refusal counts only for the bundle it refused.
    let refused = install::last_outcome(record_text)
        .filter(|(outcome, _, trio)| {
            outcome == "refused" && trio.iter().all(Option::is_some) && *trio == p.bundled
        })
        .map(|(_, why, _)| why);
    let survey = match &p.trio {
        Ok(s) => s,
        Err(Outcome::Refused(why)) => {
            let state = if refused.is_some() {
                State::InstallRefused
            } else {
                State::Unknown
            };
            let reason = refused.unwrap_or_else(|| why.clone());
            return row(NAME, "-", "-", state).because(reason).then(
                "the relay inside Astrolabe.app failed its signature check; update Astrolabe.app",
            );
        }
        Err(other) => {
            return row(NAME, "-", "-", State::Unknown)
                .because(other.reason().to_string())
                .then("check the relay inside Astrolabe.app");
        }
    };
    let any_installed = survey.files.iter().any(Option::is_some);
    let (installed_obj, mixed) = install::describe(&survey.files, record_text, &mut |_| {}).unzip();
    let mixed = mixed.unwrap_or(false);
    let record = installed_obj.as_ref().and_then(|i| i.record.as_ref());
    let installed_ver = match &installed_obj {
        None => "-".to_string(),
        Some(inst) => match install::provenance(inst) {
            Err(_) => "dev".to_string(),
            Ok(_) if mixed => "mixed".to_string(),
            Ok(_) => record.map_or_else(|| "unrecorded".to_string(), record_label),
        },
    };
    let started_before_install = match (p.started_secs, last_install_secs(record_text)) {
        (Some(started), Some(installed_at)) => started < installed_at,
        _ => false,
    };
    let bundled: &BundledTrio = match &survey.bundle {
        Bundle::Absent(why) => {
            if !any_installed {
                return row(NAME, "-", "-", State::Missing)
                    .because(why.clone())
                    .then("install Astrolabe.app; it carries the relay");
            }
            if mixed {
                return row(NAME, &installed_ver, "-", State::InstallPending)
                    .because(MIXED)
                    .then("install an Astrolabe.app that carries the relay, then run astrolabe-ctl stack upgrade");
            }
            if started_before_install {
                return row(NAME, &installed_ver, "-", State::InstallPending)
                    .because("the running relay started before the last install")
                    .then("nothing to run: the relay runs the new trio after its idle exit");
            }
            return row(NAME, &installed_ver, "-", State::Current)
                .because("this Astrolabe.app carries no relay")
                .then("nothing to run: the next Astrolabe update carries the relay");
        }
        Bundle::SameAsInstalled => {
            if started_before_install {
                return row(NAME, &installed_ver, &installed_ver, State::InstallPending)
                    .because("the running relay started before the last install")
                    .then("nothing to run: the relay runs the new trio after its idle exit");
            }
            return row(NAME, &installed_ver, &installed_ver, State::Current);
        }
        Bundle::Differs(b) => b,
    };
    let latest = bundled.version.to_string();
    if let Some(why) = refused {
        // A refusal while staging is about a file in ~/.local/bin, not about the app.
        let next = if why.contains("step=stage") {
            "remove the .next file the reason names, then run astrolabe-ctl stack upgrade"
        } else {
            "the bundled relay was refused; update Astrolabe.app, then run astrolabe-ctl stack upgrade"
        };
        return row(NAME, &installed_ver, &latest, State::InstallRefused)
            .because(why)
            .then(next);
    }
    let r = |state| row(NAME, &installed_ver, &latest, state);
    match install::decide(
        installed_obj.as_ref(),
        bundled,
        p.held,
        p.state,
        UPGRADE_MODE,
        &mut |_| {},
    ) {
        Action::Unchanged => r(State::Current),
        Action::Install | Action::StopIdleThenInstall => {
            let r = r(State::InstallPending).then("run astrolabe-ctl stack upgrade");
            if mixed { r.because(MIXED) } else { r }
        }
        Action::Defer(DeferReason::LiveSessions(n)) => r(State::InstallPending)
            .because(format!("waits for {n} live session(s) or pending approval(s)"))
            .then(format!(
                "run astrolabe-ctl stack upgrade after the {n} live session(s) end; the app also installs it after the relay's idle exit"
            )),
        Action::Defer(why @ (DeferReason::SessionsUnknown | DeferReason::RelayIdle)) => {
            r(State::InstallPending)
                .because(why.to_string())
                .then("run astrolabe-ctl stack upgrade")
        }
        Action::Defer(DeferReason::Held) if mixed => r(State::Held)
            .because(MIXED)
            .then("run astrolabe-ctl stack rollback again to finish it, or astrolabe-ctl stack upgrade --release-hold to install the app's relay"),
        Action::Defer(DeferReason::Held) => r(State::Held)
            .because("install-hold marker set")
            .then("run astrolabe-ctl stack upgrade --release-hold; for a dev build, astrolabe-ctl stack release-hold, then astrolabe-ctl stack install-relay --force-dev --stop-idle"),
        Action::Defer(why @ DeferReason::DevBuild(_)) => r(State::Held)
            .because(why.to_string())
            .then("keep the dev build, or run astrolabe-ctl stack install-relay --force-dev --stop-idle to replace it"),
        Action::Defer(why @ DeferReason::Downgrade { .. }) => r(State::Held)
            .because(why.to_string())
            .then("nothing to run until Astrolabe.app carries a newer relay"),
        Action::Defer(why @ DeferReason::UnknownBuildTime) => r(State::Held)
            .because(why.to_string())
            .then("nothing to run until Astrolabe.app carries a relay built from git"),
    }
}

/// The installed column for a release record: its version, or `rev <rev12>` for a record
/// with no version (the retired `daily-update`'s lines).
fn record_label(record: &install::InstalledRecord) -> String {
    match (record.version, &record.rev) {
        (Some(v), _) => v.to_string(),
        (None, Some(rev)) => format!("rev {}", rev.get(..12).unwrap_or(rev)),
        (None, None) => "unrecorded".to_string(),
    }
}

fn herdr_core_row(p: &Option<Result<CmdOut, String>>) -> Row {
    const NAME: &str = "herdr-core";
    match p {
        None => row(NAME, "-", "-", State::Missing)
            .because("hc not found")
            .then("open Astrolabe.app; it installs herdr-core"),
        Some(Err(e)) => row(NAME, "-", "-", State::Unknown)
            .because(e.clone())
            .then("run hc --version to see why it fails"),
        Some(Ok(out)) => match find_version(&out.stdout).filter(|_| out.ok()) {
            Some(v) => row(NAME, &v, "-", State::ManagedByApp)
                .then("nothing to run: Astrolabe.app updates herdr-core"),
            None => row(NAME, "-", "-", State::Unknown)
                .because(format!("hc --version: {}", out.text().trim()))
                .then("run hc --version to see why it fails"),
        },
    }
}

/// A brew-installed program's state apart from brew's own view: `Some` when it is missing,
/// blocked, not notarized, or could not be read.
fn tool_gate(t: &ToolProbe) -> Result<(String, Option<Row>), Row> {
    let name = t.name;
    let Some(found) = &t.found else {
        return Err(row(name, "-", "-", State::Missing)
            .because(format!("{name} not found on PATH or in /opt/homebrew/bin"))
            .then(format!("brew install {name}")));
    };
    let unknown = |why: String| {
        row(name, "-", "-", State::Unknown)
            .because(why)
            .then(format!(
                "run {name} --version and spctl -a -vv -t exec {} to see why",
                found.path.display()
            ))
    };
    let path = found.path.display().to_string();
    match found
        .xattr
        .as_ref()
        .map_err(Clone::clone)
        .and_then(parse_xattr)
    {
        Ok(true) => {
            return Err(row(name, "-", "-", State::Blocked)
                .because("quarantine attribute set")
                .then(format!("xattr -d com.apple.quarantine {path}")));
        }
        Ok(false) => {}
        Err(e) => return Err(unknown(e)),
    }
    let version = match &found.version {
        Ok(out) if out.ok() => match find_version(&out.stdout) {
            Some(v) => v,
            None => {
                return Err(unknown(format!(
                    "unexpected {name} --version output {:?}",
                    out.text().trim()
                )));
            }
        },
        Ok(out) => {
            return Err(row(name, "-", "-", State::Blocked)
                .because(format!("{name} --version failed: {}", out.text().trim()))
                .then(format!("run {name} --version in a terminal to see why")));
        }
        Err(e) => {
            return Err(row(name, "-", "-", State::Blocked)
                .because(e.clone())
                .then(format!("run {name} --version in a terminal to see why")));
        }
    };
    match found
        .spctl
        .as_ref()
        .map_err(Clone::clone)
        .and_then(parse_spctl)
    {
        Ok(Gatekeeper::Accepted | Gatekeeper::NotAnApp) => Ok((version, None)),
        Ok(Gatekeeper::Unnotarized) => {
            let next = if name == "forgectl" {
                format!(
                    "nothing to run: forgectl is not notarized ({FORGECTL_NOTARIZE_ISSUE}); it still runs from a shell"
                )
            } else {
                format!("nothing to run: {name} is not notarized; it still runs from a shell")
            };
            Ok((
                version.clone(),
                Some(
                    row(name, &version, &version, State::NotNotarized)
                        .because("Gatekeeper: source=Unnotarized Developer ID")
                        .then(next),
                ),
            ))
        }
        Ok(Gatekeeper::Rejected(why)) => Err(unknown(format!("Gatekeeper rejected it: {why}"))),
        Err(e) => Err(unknown(e)),
    }
}

fn tool_row(t: &ToolProbe, brew: &Result<CmdOut, String>) -> Row {
    let (version, gated) = match tool_gate(t) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let newer = brew
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|o| parse_outdated(o, t.name));
    // An un-notarized program still has updates: `latest` and the next step come from brew,
    // and a failed brew probe falls through to `unknown` below.
    if let (Some(mut r), Ok(newer)) = (gated, &newer) {
        if let Some(v) = newer {
            r.latest.clone_from(v);
            let step = r.next.take().unwrap_or_default();
            r.next = Some(format!(
                "brew upgrade {}; {}",
                t.name,
                step.trim_start_matches("nothing to run: ")
            ));
        }
        return r;
    }
    match newer {
        Ok(Some(newer_v)) => row(t.name, &version, &newer_v, State::UpdateReady)
            .then(format!("brew upgrade {}", t.name)),
        Ok(None) => row(t.name, &version, &version, State::Current),
        Err(e) => row(t.name, &version, "-", State::Unknown)
            .because(e)
            .then("run brew outdated to see why it fails"),
    }
}

/// The five rows, in order: Astrolabe, relay, herdr-core, forgectl, cadence-hooks.
pub fn rows(p: &ProbeResults) -> Vec<Row> {
    vec![
        app_row(&p.app),
        relay_row(&p.relay),
        herdr_core_row(&p.herdr_core),
        tool_row(&p.forgectl, &p.brew_outdated),
        tool_row(&p.cadence_hooks, &p.brew_outdated),
    ]
}

/// The table, then a numbered next step for every row that is not `current`.
pub fn render_table(rows: &[Row]) -> String {
    let head = ["name", "installed", "latest", "state"];
    let cells: Vec<[String; 4]> = rows
        .iter()
        .map(|r| {
            [
                r.name.to_string(),
                r.installed.clone(),
                r.latest.clone(),
                r.state.to_string(),
            ]
        })
        .collect();
    let mut width = head.map(str::len);
    for c in &cells {
        for (w, v) in width.iter_mut().zip(c) {
            *w = (*w).max(v.chars().count());
        }
    }
    let line = |c: [&str; 4]| -> String {
        let mut s = String::new();
        for (i, v) in c.iter().enumerate() {
            if i == 3 {
                s.push_str(v);
            } else {
                s.push_str(&format!("{v:<w$}  ", w = width[i]));
            }
        }
        s.trim_end().to_string() + "\n"
    };
    let mut out = line(head);
    for c in &cells {
        out.push_str(&line([&c[0], &c[1], &c[2], &c[3]]));
    }
    let steps: Vec<&Row> = rows.iter().filter(|r| r.state != State::Current).collect();
    if !steps.is_empty() {
        out.push_str("\nNext steps:\n");
        for (i, r) in steps.iter().enumerate() {
            let next = r.next.as_deref().unwrap_or("no step known");
            match &r.reason {
                Some(why) => out.push_str(&format!("{}. {}: {next} ({why})\n", i + 1, r.name)),
                None => out.push_str(&format!("{}. {}: {next}\n", i + 1, r.name)),
            }
        }
    }
    out
}

pub fn render_json(rows: &[Row]) -> String {
    let rows: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "name": r.name,
                "installed": r.installed,
                "latest": r.latest,
                "state": r.state.as_str(),
                "reason": r.reason,
                "next": r.next,
            })
        })
        .collect();
    serde_json::json!({ "rows": rows }).to_string() + "\n"
}

/// `stack status`'s exit code: 0 when every row was read, 1 when a probe failed.
pub fn status_exit(rows: &[Row]) -> u8 {
    u8::from(rows.iter().any(|r| r.state == State::Unknown))
}

// ---- the I/O side --------------------------------------------------------------------------

/// Runs one command. Tests replace it with fixtures.
pub trait Runner {
    fn run(&self, prog: &Path, args: &[&str], timeout: Duration) -> Result<CmdOut, String>;
}

/// Finds and runs programs on a search path that always holds Homebrew's and `~/.local/bin`,
/// since `update-all` and the app may run with a thin `PATH`.
pub struct System {
    pub search: Vec<PathBuf>,
    pub home: PathBuf,
}

impl System {
    pub fn for_account(home: &Path) -> Self {
        let mut search: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        for extra in [
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
            home.join(".local/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
            PathBuf::from("/usr/sbin"),
        ] {
            if !search.contains(&extra) {
                search.push(extra);
            }
        }
        search.retain(|p| p.is_absolute());
        System {
            search,
            home: home.to_path_buf(),
        }
    }
}

/// The first executable regular file named `name` on `search`.
pub fn which(search: &[PathBuf], name: &str) -> Option<PathBuf> {
    search.iter().map(|d| d.join(name)).find(|p| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

impl Runner for System {
    fn run(&self, prog: &Path, args: &[&str], timeout: Duration) -> Result<CmdOut, String> {
        let path_var = std::env::join_paths(&self.search).map_err(|e| e.to_string())?;
        let shown = format!("{} {}", prog.display(), args.join(" "));
        let mut cmd = Command::new(prog);
        cmd.args(args)
            .env_clear()
            .env("PATH", path_var)
            .env("HOME", &self.home)
            .env("LC_ALL", "C")
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("HOMEBREW_NO_ENV_HINTS", "1");
        match install::run_bounded(&mut cmd, timeout) {
            Ok((status, stdout, stderr)) => Ok(CmdOut {
                code: status.code(),
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
            }),
            Err(RunError::Failed(e)) => Err(format!("could not run {shown}: {e}")),
            Err(RunError::TimedOut) => {
                Err(format!("{shown} timed out after {}s", timeout.as_secs()))
            }
        }
    }
}

/// What `status` and `upgrade` read from and act through.
pub struct Ctx<'a> {
    pub installer: Installer<'a>,
    pub runner: &'a dyn Runner,
    pub search: Vec<PathBuf>,
    pub now: &'a dyn Fn() -> SystemTime,
}

fn run_found(
    ctx: &Ctx<'_>,
    prog: &str,
    args: &[&str],
    timeout: Duration,
) -> Option<Result<CmdOut, String>> {
    which(&ctx.search, prog).map(|p| ctx.runner.run(&p, args, timeout))
}

fn probe_app(ctx: &Ctx<'_>) -> AppProbe {
    let app = &ctx.installer.paths.app;
    let exe = app.join("Contents/MacOS/Herdr");
    let installed = app
        .is_dir()
        .then(|| ctx.runner.run(&exe, &["--version"], VERSION_TIMEOUT));
    let feed = ctx.runner.run(
        Path::new("/usr/bin/curl"),
        &["-fsSL", "--max-time", "5", FEED_URL],
        FEED_TIMEOUT,
    );
    AppProbe { installed, feed }
}

fn probe_relay_row(ctx: &Ctx<'_>) -> RelayProbe {
    let paths = &ctx.installer.paths;
    let mut bundled: Trio = Default::default();
    let trio = install::survey_trio(&ctx.installer, &mut bundled);
    let record_text = install::read_record_text(paths);
    let held = install::is_held(paths);
    let peek = install::peek_relay(paths);
    let started_secs = peek.pid.and_then(|pid| {
        // Read before ps runs: a slow ps then makes the start look early (a restart shown as
        // pending), never late (one hidden).
        let now = (ctx.now)()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?
            .as_secs();
        let out = ctx
            .runner
            .run(
                Path::new("/bin/ps"),
                &["-o", "etime=", "-p", &pid.to_string()],
                VERSION_TIMEOUT,
            )
            .ok()?;
        let elapsed = parse_etime(&out.stdout).filter(|_| out.ok())?;
        now.checked_sub(elapsed)
    });
    RelayProbe {
        trio,
        bundled,
        record_text,
        held,
        state: peek.state,
        started_secs,
    }
}

fn probe_tool(ctx: &Ctx<'_>, name: &'static str) -> ToolProbe {
    let found = which(&ctx.search, name).map(|path| {
        let p = path.to_string_lossy().into_owned();
        ToolFound {
            version: ctx.runner.run(&path, &["--version"], VERSION_TIMEOUT),
            spctl: ctx.runner.run(
                Path::new("/usr/sbin/spctl"),
                &["-a", "-vv", "-t", "exec", &p],
                SPCTL_TIMEOUT,
            ),
            xattr: ctx.runner.run(
                Path::new("/usr/bin/xattr"),
                &["-p", "com.apple.quarantine", &p],
                VERSION_TIMEOUT,
            ),
            path,
        }
    });
    ToolProbe { name, found }
}

/// Every probe `status` reads.
pub fn probe(ctx: &Ctx<'_>) -> ProbeResults {
    ProbeResults {
        app: probe_app(ctx),
        relay: probe_relay_row(ctx),
        herdr_core: run_found(ctx, "hc", &["--version"], VERSION_TIMEOUT),
        brew_outdated: run_found(ctx, "brew", &["outdated", "--json=v2"], BREW_TIMEOUT)
            .unwrap_or_else(|| Err("brew not found".into())),
        forgectl: probe_tool(ctx, "forgectl"),
        cadence_hooks: probe_tool(ctx, "cadence-hooks"),
    }
}

/// `stack status [--json]`: the text to print and the exit code.
pub fn status(ctx: &Ctx<'_>, json: bool) -> (String, u8) {
    let rows = rows(&probe(ctx));
    let text = if json {
        render_json(&rows)
    } else {
        render_table(&rows)
    };
    (text, status_exit(&rows))
}

/// What one `stack upgrade` run reports: lines to print, `NEEDS:` lines among them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UpgradeReport {
    pub lines: Vec<String>,
    pub failed: bool,
    pub needs: bool,
}

impl UpgradeReport {
    fn say(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }
    fn need(&mut self, line: impl fmt::Display) {
        self.needs = true;
        self.lines.push(format!("NEEDS: {line}"));
    }
    fn fail(&mut self, line: impl Into<String>) {
        self.failed = true;
        self.lines.push(line.into());
    }
    /// 1 when a step failed, else 3 when something waits or needs the operator, else 0.
    pub fn exit_code(&self) -> u8 {
        if self.failed {
            1
        } else if self.needs {
            3
        } else {
            0
        }
    }
}

fn relay_needs(r: &mut UpgradeReport, live: Option<u32>, why: &str) {
    match live {
        Some(n) => r.need(format!(
            "relay waits for {n} live sessions; run astrolabe-ctl stack upgrade after"
        )),
        None => r.need(format!("relay install deferred: {why}")),
    }
}

/// The relay step of a dry run: what the installer would do, changing nothing. With
/// `release_hold`, the hold marker is read as released.
fn relay_dry_run(ctx: &Ctx<'_>, r: &mut UpgradeReport, release_hold: bool) {
    let paths = &ctx.installer.paths;
    let mut ignored: Trio = Default::default();
    let survey = match install::survey_trio(&ctx.installer, &mut ignored) {
        Ok(s) => s,
        Err(o) => {
            r.fail(format!("relay: would be {}: {}", o.word(), o.reason()));
            return;
        }
    };
    let bundled = match &survey.bundle {
        Bundle::Absent(why) => return r.say(format!("relay: would leave it: {why}")),
        Bundle::SameAsInstalled => {
            return r.say("relay: would leave it: installed trio is the bundled trio");
        }
        Bundle::Differs(b) => b,
    };
    let record_text = match install::read_record_text(paths) {
        Ok(t) => t,
        Err(e) => return r.fail(format!("relay: {e}")),
    };
    let installed = install::describe(&survey.files, &record_text, &mut |_| {}).map(|(i, _)| i);
    let held = install::is_held(paths) && !release_hold;
    let peek = install::peek_relay(paths);
    let mut notes = Vec::new();
    let action = install::decide(
        installed.as_ref(),
        bundled,
        held,
        peek.state,
        UPGRADE_MODE,
        &mut |m| notes.push(m),
    );
    for note in notes {
        r.say(format!("relay: {note}"));
    }
    if matches!(action, Action::StopIdleThenInstall) && !peek.can_stop {
        return relay_needs(r, None, install::CANNOT_STOP_SAFELY);
    }
    if matches!(action, Action::Install | Action::StopIdleThenInstall)
        && let Err(o) = install::preflight(&ctx.installer)
    {
        return r.fail(format!("relay: would be {}: {}", o.word(), o.reason()));
    }
    match action {
        Action::Unchanged => r.say("relay: would leave it: installed trio is the bundled trio"),
        Action::Install => r.say(format!(
            "relay: would install the bundled relay {}",
            bundled.version
        )),
        Action::StopIdleThenInstall => r.say(format!(
            "relay: would stop the idle relay and install the bundled relay {}",
            bundled.version
        )),
        Action::Defer(DeferReason::LiveSessions(n)) => relay_needs(r, Some(n), ""),
        Action::Defer(why) => relay_needs(r, None, &why.to_string()),
    }
}

/// `stack upgrade [--dry-run] [--release-hold]`. No brew: `update-all` upgrades brew first.
/// The relay is installed in-process (`actor=stack-upgrade`, stopping an idle relay only
/// through `stop_if_idle`); the app and Gatekeeper rows become `NEEDS:` lines. With
/// `release_hold`, the hold marker is released first, through `stack release-hold`'s code
/// path and record line.
pub fn upgrade(ctx: &Ctx<'_>, dry_run: bool, release_hold: bool) -> UpgradeReport {
    let mut r = UpgradeReport::default();
    let held = release_hold && install::is_held(&ctx.installer.paths);
    if dry_run {
        r.say("dry run: nothing is installed, stopped or recorded");
        if held {
            r.say("relay: would release the install-hold (as astrolabe-ctl stack release-hold)");
        } else if release_hold {
            r.say("relay: no install-hold is set; nothing to release");
        }
        relay_dry_run(ctx, &mut r, release_hold);
    } else if let Some(o) = release_hold
        .then(|| install::release_hold(&ctx.installer.paths, Actor::StackUpgrade))
        .filter(|o| o.exit_code() != 0)
    {
        match o {
            Outcome::Deferred(why) => {
                r.need(format!("relay: the install-hold was not released: {why}"));
            }
            o => r.fail(format!(
                "relay: release-hold failed: {}; nothing installed",
                o.reason()
            )),
        }
    } else {
        if release_hold {
            r.say(if held {
                "relay: install-hold released"
            } else {
                "relay: no install-hold was set"
            });
        }
        let rep = install::install_relay_report(&ctx.installer, UPGRADE_MODE);
        match &rep.outcome {
            Outcome::Installed | Outcome::Unchanged(_) => {
                r.say(format!(
                    "relay: {}: {}",
                    rep.outcome.word(),
                    rep.outcome.reason()
                ));
            }
            Outcome::Deferred(why) => relay_needs(&mut r, rep.live_sessions, why),
            Outcome::Refused(_) | Outcome::Error(_) => {
                r.fail(format!(
                    "relay: {}: {}",
                    rep.outcome.word(),
                    rep.outcome.reason()
                ));
            }
        }
    }
    let app = app_row(&probe_app(ctx));
    match app.state {
        State::UpdateReady => r.need(format!(
            "Astrolabe {} is ready: use Restart in Astrolabe",
            app.latest
        )),
        State::Missing => r.need("Astrolabe.app is missing: install it into ~/Applications"),
        State::Unknown => r.fail(format!(
            "Astrolabe: unknown ({})",
            app.reason.unwrap_or_default()
        )),
        _ => r.say(format!("Astrolabe: {} {}", app.installed, app.state)),
    }
    for name in ["forgectl", "cadence-hooks"] {
        let t = probe_tool(ctx, name);
        match tool_gate(&t) {
            Ok((v, None)) => r.say(format!("{name}: {v} runs")),
            Ok((_, Some(_))) if name == "forgectl" => {
                r.need(format!(
                    "forgectl is not notarized ({FORGECTL_NOTARIZE_ISSUE})"
                ));
            }
            Ok((_, Some(_))) => r.need(format!("{name} is not notarized")),
            Err(row) => match row.state {
                State::Unknown => r.fail(format!(
                    "{name}: unknown ({})",
                    row.reason.unwrap_or_default()
                )),
                state => r.need(format!(
                    "{name} is {state}: {}",
                    row.next.unwrap_or_default()
                )),
            },
        }
    }
    r
}

#[cfg(test)]
mod tests;
