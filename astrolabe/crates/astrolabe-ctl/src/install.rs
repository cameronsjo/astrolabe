//! `astrolabe-ctl stack install-relay | rollback | release-hold`: the one installer for the
//! relay trio (`astrolabe-relay`, `astrolabe-ctl`, `astrolabe-hook`).
//!
//! The trio ships inside Astrolabe.app (`Contents/Helpers`). The app and the relay trust
//! only `<passwd home>/.local/bin/astrolabe-relay` by path, so the installer copies the
//! bundled trio there. Each copy is checked against the Developer ID requirement
//! (`scripts/fork/verify-helpers` holds the same text) before it replaces an installed one;
//! any failure keeps the installed trio.
//!
//! The decision is the pure [`decide`]; [`install_relay`] gathers its inputs and acts on it.
//! Every outcome appends one line to `~/.local/state/astrolabe/installed`:
//!
//! ```text
//! <utc> <outcome> actor=<a> version=<v> rev=<r> built=<unix commit time> relay=<sha> ctl=<sha> hook=<sha> app=<app version> reason=<text>
//! ```
//!
//! Exit codes: 0 installed or unchanged, 3 deferred, 4 refused (signature), 1 internal error.
//!
//! Paths come from the password database, never `$HOME` or an argument: the bundle is
//! `<passwd home>/Applications/Astrolabe.app/Contents/Helpers`.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use astrolabe_protocol::{OperatorRequest, OperatorResponse};
use sha2::{Digest, Sha256};

/// The trio, in record order.
pub const HELPERS: [&str; 3] = ["astrolabe-relay", "astrolabe-ctl", "astrolabe-hook"];
/// Each helper's key in a record line.
const RECORD_KEYS: [&str; 3] = ["relay", "ctl", "hook"];
/// The team in the Developer ID certificate's subject (OU), as in `scripts/fork/verify-helpers`.
pub const TEAM: &str = "5H883FMW6H";
/// The one `codesign` this runs. Never looked up on `PATH`.
const CODESIGN: &str = "/usr/bin/codesign";
/// How long the bundled relay gets to answer `--version`.
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a stopped idle relay gets to let go of `relay.lock` (it waits up to 5 s for its
/// tasks and writers).
const STOP_WAIT: Duration = Duration::from_secs(15);
/// The read/write timeout for the `status` and `stop` requests on `operator.sock`.
const SOCKET_TIMEOUT: Duration = Duration::from_secs(3);

/// The code requirement a helper named `name` must satisfy. The same text as
/// `scripts/fork/verify-helpers` (a test reads that script and compares), so the release
/// check and the install check cannot drift apart.
pub fn requirement(name: &str) -> String {
    format!(
        "=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{TEAM}\" and identifier \"{name}\""
    )
}

// ---- pure decision -------------------------------------------------------------------------

/// A relay version, `major.minor.patch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u64, pub u64, pub u64);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut next = || -> Option<u64> {
            let p = parts.next()?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            p.parse().ok()
        };
        let v = Version(next()?, next()?, next()?);
        parts.next().is_none().then_some(v)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// What the bundled relay's `--version` says about its build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildId {
    pub version: Version,
    /// The 12-hex git revision, or `unknown`.
    pub rev: String,
    /// HEAD's commit time in Unix seconds; `0` when the build had no git.
    pub built: u64,
}

/// `astrolabe-relay --version` output: `astrolabe-relay <version> (<rev>, <unix commit time>)`.
pub fn parse_version_output(out: &str) -> Result<BuildId, String> {
    let line = out.trim_end_matches('\n');
    let bad = || {
        format!(
            "unexpected --version output {line:?}, expected \"astrolabe-relay <x.y.z> (<rev>, <unix time>)\""
        )
    };
    if line.contains('\n') {
        return Err(bad());
    }
    let rest = line.strip_prefix("astrolabe-relay ").ok_or_else(bad)?;
    let (version, rev) = rest.split_once(' ').ok_or_else(bad)?;
    let (rev, built) = rev
        .strip_prefix('(')
        .and_then(|r| r.strip_suffix(')'))
        .and_then(|r| r.split_once(", "))
        .ok_or_else(bad)?;
    let rev_ok =
        rev == "unknown" || (rev.len() == 12 && rev.bytes().all(|b| b.is_ascii_hexdigit()));
    if !rev_ok {
        return Err(bad());
    }
    let built = parse_unix_time(built).ok_or_else(bad)?;
    Ok(BuildId {
        version: Version::parse(version).ok_or_else(bad)?,
        rev: rev.to_string(),
        built,
    })
}

/// Decimal Unix seconds, digits only.
fn parse_unix_time(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// One helper's SHA-256 per slot, in [`HELPERS`] order; `None` when absent (on disk) or
/// not recorded (an older record line).
pub type Trio = [Option<String>; 3];

/// The trio inside Astrolabe.app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundledTrio {
    pub version: Version,
    pub rev: String,
    /// HEAD's commit time at build, Unix seconds; `0` when unknown (built without git).
    pub built: u64,
    pub hashes: [String; 3],
}

/// Who put the installed trio there, as far as the record says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    /// A release: the app, `stack upgrade`, `stack rollback`, or the retired `daily-update`.
    Release,
    /// A local build: `scripts/install.sh`, or a trio the record does not describe.
    Dev,
}

/// The last record line that changed what is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledRecord {
    pub provenance: Provenance,
    pub actor: String,
    pub version: Option<Version>,
    /// The build's git revision as recorded (full or 12 hex), when the line has one.
    pub rev: Option<String>,
    /// The build's commit time, Unix seconds; `None` for a line without `built=` (an older
    /// line, or the retired `daily-update`'s) or with `built=0`.
    pub built: Option<u64>,
    pub hashes: Trio,
}

/// What is installed in `~/.local/bin` now, and the record that describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The SHA-256 of each installed file, read from disk.
    pub files: Trio,
    pub record: Option<InstalledRecord>,
}

/// Whether a relay runs, and how many sessions it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayState {
    /// Nothing answers on `operator.sock` and `relay.lock` is free.
    NotRunning,
    /// A relay answers (or holds `relay.lock`). `sessions` is live sessions plus pending
    /// approvals; `None` when it could not be read, which counts as live.
    Running { sessions: Option<u32> },
}

/// Who runs the installer; written into the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    App,
    StackUpgrade,
    Cli,
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Actor::App => "app",
            Actor::StackUpgrade => "stack-upgrade",
            Actor::Cli => "cli",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub actor: Actor,
    /// Install over a dev build (`--force-dev`).
    pub force_dev: bool,
    /// Stop a relay with no live session and install (`stack upgrade`; `--stop-idle`). The
    /// app never passes it: it runs the installer only when the relay is down.
    pub stop_idle: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeferReason {
    Held,
    DevBuild(String),
    /// The bundled (version, build time) is below the installed one. `installed_built` is
    /// `None` when the record has no build time, and only the versions were compared.
    Downgrade {
        installed: Version,
        installed_built: Option<u64>,
        bundled: Version,
        bundled_built: u64,
    },
    /// The bundled relay was built without git (build time 0), so it cannot be ordered
    /// against what is installed.
    UnknownBuildTime,
    LiveSessions(u32),
    SessionsUnknown,
    RelayIdle,
}

impl fmt::Display for DeferReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeferReason::Held => write!(
                f,
                "held: install-hold marker set; run astrolabe-ctl stack release-hold"
            ),
            DeferReason::DevBuild(why) => {
                write!(f, "dev build: {why}; pass --force-dev to replace it")
            }
            DeferReason::Downgrade {
                installed,
                installed_built,
                bundled,
                bundled_built,
            } => {
                let installed_built =
                    installed_built.map_or_else(|| "unknown".to_string(), |t| t.to_string());
                write!(
                    f,
                    "downgrade: bundled {bundled} (built {bundled_built}) is older than installed {installed} (built {installed_built}); use astrolabe-ctl stack rollback to go back"
                )
            }
            DeferReason::UnknownBuildTime => write!(
                f,
                "the bundled relay has no build time (built without git), so it cannot be ordered against the installed one"
            ),
            DeferReason::LiveSessions(n) => {
                write!(f, "relay has {n} live session(s) or pending approval(s)")
            }
            DeferReason::SessionsUnknown => write!(
                f,
                "relay running and its session count could not be read; counted as live"
            ),
            DeferReason::RelayIdle => write!(
                f,
                "relay running, idle; it installs after the relay's idle exit, or with --stop-idle"
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Unchanged,
    Install,
    StopIdleThenInstall,
    Defer(DeferReason),
}

/// Whether the installed files are exactly the bundled trio.
pub fn same_trio(files: &Trio, bundled: &[String; 3]) -> bool {
    files
        .iter()
        .zip(bundled)
        .all(|(f, b)| f.as_deref() == Some(b.as_str()))
}

/// The provenance of what is installed: the record's, unless the files on disk are not the
/// ones it describes (or there is no record), which reads as a dev build.
pub fn provenance(installed: &Installed) -> Result<Provenance, String> {
    let Some(record) = &installed.record else {
        return Err("the installed relay has no install record".into());
    };
    for (i, recorded) in record.hashes.iter().enumerate() {
        if let Some(recorded) = recorded
            && installed.files[i].as_deref() != Some(recorded.as_str())
        {
            return Err(format!(
                "installed {} does not match the install record",
                HELPERS[i]
            ));
        }
    }
    match record.provenance {
        Provenance::Release => Ok(Provenance::Release),
        Provenance::Dev => Err(format!("installed by {}", record.actor)),
    }
}

/// Whether the bundled trio would replace the installed one with an older build, by
/// (version, build time) in tuple order. A record without a build time skips only the time
/// half, and one without a version (a retired `daily-update` line) skips the check; each skip is
/// named in `log`.
fn downgrade(
    record: Option<&InstalledRecord>,
    bundled: &BundledTrio,
    log: &mut dyn FnMut(String),
) -> Option<DeferReason> {
    let record = record?;
    let Some(v) = record.version else {
        log("install record has no version or build time (a legacy record); the downgrade check was skipped".into());
        return None;
    };
    let older = match record.built {
        Some(t) => (bundled.version, bundled.built) < (v, t),
        None => {
            log(
                "install record has no build time (a legacy record); compared the versions only"
                    .into(),
            );
            bundled.version < v
        }
    };
    older.then_some(DeferReason::Downgrade {
        installed: v,
        installed_built: record.built,
        bundled: bundled.version,
        bundled_built: bundled.built,
    })
}

/// What to do. `installed` is `None` when none of the trio is in `~/.local/bin`. `log`
/// gets a line for each ordering check it had to skip.
pub fn decide(
    installed: Option<&Installed>,
    bundled: &BundledTrio,
    held: bool,
    relay: RelayState,
    mode: Mode,
    log: &mut dyn FnMut(String),
) -> Action {
    if let Some(inst) = installed {
        if same_trio(&inst.files, &bundled.hashes) {
            return Action::Unchanged;
        }
        if held {
            return Action::Defer(DeferReason::Held);
        }
        if let Err(why) = provenance(inst)
            && !mode.force_dev
        {
            return Action::Defer(DeferReason::DevBuild(why));
        }
        // Never install blind: a bundled build with no time cannot be ordered.
        if bundled.built == 0 {
            return Action::Defer(DeferReason::UnknownBuildTime);
        }
        if let Some(why) = downgrade(inst.record.as_ref(), bundled, log) {
            return Action::Defer(why);
        }
    } else if held {
        return Action::Defer(DeferReason::Held);
    }
    match relay {
        RelayState::NotRunning => Action::Install,
        RelayState::Running { sessions: None } => Action::Defer(DeferReason::SessionsUnknown),
        RelayState::Running { sessions: Some(n) } if n > 0 => {
            Action::Defer(DeferReason::LiveSessions(n))
        }
        RelayState::Running { sessions: Some(_) } if mode.stop_idle => Action::StopIdleThenInstall,
        RelayState::Running { sessions: Some(_) } => Action::Defer(DeferReason::RelayIdle),
    }
}

// ---- the install record --------------------------------------------------------------------

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hash_field(v: &str) -> Result<Option<String>, String> {
    match v {
        "-" => Ok(None),
        h if is_sha256(h) => Ok(Some(h.to_string())),
        other => Err(format!("not a SHA-256: {other:?}")),
    }
}

/// One record line. `Ok(Some)` for a line that changed what is installed, `Ok(None)` for a
/// known line that did not (deferred, refused, unchanged, …), `Err` for a line this cannot read.
///
/// Three shapes are read:
/// - this installer's: `<utc> <outcome> actor=<a> version=<v> rev=<r> [built=<unix>] … reason=<text>`;
/// - the retired `daily-update`'s, still on existing Macs: `<utc> release rev=<sha> astrolabe-relay=<sha> astrolabe-ctl=<sha> astrolabe-hook=<sha>`
///   (a release install, version unknown);
/// - the old `scripts/install.sh`'s: `<utc> install|rollback rev=<sha> astrolabe-relay=<sha> astrolabe-ctl=<sha> [launchd=1 plist=<sha>]`
///   (a dev build).
pub fn parse_record_line(line: &str) -> Result<Option<InstalledRecord>, String> {
    let line = line.trim_end();
    // The reason is free text and goes last; split it off before reading key=value fields.
    let (head, _reason) = match line.find(" reason=") {
        Some(i) => (&line[..i], Some(&line[i + 8..])),
        None => (line, None),
    };
    let mut words = head.split(' ');
    let stamp = words.next().unwrap_or_default();
    if stamp.len() != 20 || !stamp.ends_with('Z') || stamp.as_bytes().get(10) != Some(&b'T') {
        return Err(format!("no UTC timestamp at the start: {stamp:?}"));
    }
    let outcome = words.next().ok_or("no outcome")?;
    let mut fields: Vec<(&str, &str)> = Vec::new();
    for w in words {
        let (k, v) = w
            .split_once('=')
            .ok_or_else(|| format!("not key=value: {w:?}"))?;
        fields.push((k, v));
    }
    let get = |k: &str| fields.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);

    if let Some(actor) = get("actor") {
        let provenance = if actor == "install.sh" {
            Provenance::Dev
        } else {
            Provenance::Release
        };
        let changed = match outcome {
            "installed" | "rollback" => true,
            "unchanged" | "deferred" | "refused" | "error" | "release-hold" => false,
            other => return Err(format!("unknown outcome {other:?}")),
        };
        let version = match get("version").ok_or("no version=")? {
            "unknown" | "-" => None,
            v => Some(Version::parse(v).ok_or_else(|| format!("bad version {v:?}"))?),
        };
        let built = match get("built") {
            None | Some("-") => None,
            Some(t) => match parse_unix_time(t).ok_or_else(|| format!("bad built {t:?}"))? {
                0 => None,
                t => Some(t),
            },
        };
        let mut hashes: Trio = Default::default();
        for (i, key) in RECORD_KEYS.iter().enumerate() {
            hashes[i] = hash_field(get(key).ok_or_else(|| format!("no {key}="))?)?;
        }
        if !changed {
            return Ok(None);
        }
        return Ok(Some(InstalledRecord {
            provenance,
            actor: actor.to_string(),
            version,
            rev: rev_field(get("rev")),
            built,
            hashes,
        }));
    }

    let (provenance, actor) = match outcome {
        "release" => (Provenance::Release, "daily-update"),
        "install" | "rollback" => (Provenance::Dev, "install.sh"),
        other => return Err(format!("unknown outcome {other:?} in an old-format line")),
    };
    let mut hashes: Trio = Default::default();
    for (i, name) in HELPERS.iter().enumerate() {
        if let Some(v) = get(name) {
            hashes[i] = hash_field(v)?;
        }
    }
    if hashes[0].is_none() {
        return Err("an old-format line without astrolabe-relay=".into());
    }
    Ok(Some(InstalledRecord {
        provenance,
        actor: actor.to_string(),
        version: None,
        rev: rev_field(get("rev")),
        built: None,
        hashes,
    }))
}

/// A record's `rev=` when it names a commit (hex); `unknown`, `-` or anything else is none.
fn rev_field(v: Option<&str>) -> Option<String> {
    v.filter(|r| !r.is_empty() && r.len() <= 40 && r.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_string)
}

/// The last line of `text` that changed what is installed. A line it cannot read is skipped
/// and named in `log`, never fatal.
pub fn last_installed(text: &str, log: &mut dyn FnMut(String)) -> Option<InstalledRecord> {
    let mut last = None;
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_record_line(line) {
            Ok(Some(r)) => last = Some(r),
            Ok(None) => {}
            Err(e) => log(format!("install record line {} skipped: {e}", n + 1)),
        }
    }
    last
}

/// A record field value: no space or control character can split the line.
fn field(v: &str) -> String {
    let out: String = v
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._:+-/".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() { "-".into() } else { out }
}

/// One record line (no newline).
#[allow(clippy::too_many_arguments)]
pub fn record_line(
    stamp: &str,
    outcome: &str,
    actor: Actor,
    version: Option<Version>,
    rev: &str,
    built: u64,
    hashes: &Trio,
    app: &str,
    reason: &str,
) -> String {
    let v = version.map_or("unknown".to_string(), |v| v.to_string());
    let h = |i: usize| hashes[i].clone().unwrap_or_else(|| "-".into());
    let reason: String = reason
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!(
        "{stamp} {outcome} actor={} version={} rev={} built={built} relay={} ctl={} hook={} app={} reason={}",
        actor.as_str(),
        field(&v),
        field(rev),
        h(0),
        h(1),
        h(2),
        field(app),
        reason
    )
}

/// UTC `YYYY-MM-DDTHH:MM:SSZ` for `secs` since the epoch.
pub fn utc_stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn now_stamp() -> String {
    utc_stamp(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

// ---- outcomes ------------------------------------------------------------------------------

/// What one installer run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    Unchanged(String),
    Deferred(String),
    Refused(String),
    Error(String),
}

impl Outcome {
    pub fn word(&self) -> &'static str {
        match self {
            Outcome::Installed => "installed",
            Outcome::Unchanged(_) => "unchanged",
            Outcome::Deferred(_) => "deferred",
            Outcome::Refused(_) => "refused",
            Outcome::Error(_) => "error",
        }
    }

    pub fn exit_code(&self) -> u8 {
        match self {
            Outcome::Installed | Outcome::Unchanged(_) => 0,
            Outcome::Deferred(_) => 3,
            Outcome::Refused(_) => 4,
            Outcome::Error(_) => 1,
        }
    }

    pub fn reason(&self) -> &str {
        match self {
            Outcome::Installed => "installed the bundled relay",
            Outcome::Unchanged(r)
            | Outcome::Deferred(r)
            | Outcome::Refused(r)
            | Outcome::Error(r) => r,
        }
    }
}

// ---- the I/O side --------------------------------------------------------------------------

/// Where the installer reads and writes.
#[derive(Debug, Clone)]
pub struct Paths {
    /// `Astrolabe.app`.
    pub app: PathBuf,
    /// `Astrolabe.app/Contents/Helpers`.
    pub helpers: PathBuf,
    /// `~/.local/bin`.
    pub bin: PathBuf,
    /// `~/.local/state/astrolabe`.
    pub state: PathBuf,
}

impl Paths {
    /// This account's paths, from the password database.
    pub fn for_account() -> Result<Self, String> {
        Ok(Self::under_home(&account_home()?))
    }

    fn under_home(home: &Path) -> Self {
        let app = home.join("Applications/Astrolabe.app");
        Paths {
            helpers: app.join("Contents/Helpers"),
            app,
            bin: home.join(".local/bin"),
            state: home.join(".local/state/astrolabe"),
        }
    }

    /// A scratch home for tests.
    #[cfg(test)]
    pub fn for_tests(home: &Path) -> Self {
        Self::under_home(home)
    }

    fn record_file(&self) -> PathBuf {
        self.state.join("installed")
    }
    fn hold_marker(&self) -> PathBuf {
        self.state.join("install-hold")
    }
}

/// The account's home directory from the password database (never `$HOME`).
pub fn account_home() -> Result<PathBuf, String> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;
    let mut size = 4096;
    loop {
        let mut buf = vec![0u8; size];
        // SAFETY: an all-zero passwd is a valid out-parameter; getpwuid_r fills it with
        // pointers into buf.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call and buf.len() is its true size.
        let rc = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                &mut pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut found,
            )
        };
        if rc == libc::ERANGE && size < (1 << 20) {
            size *= 2;
            continue;
        }
        if rc != 0 || found.is_null() || pwd.pw_dir.is_null() {
            return Err(format!("passwd lookup for this uid failed (rc {rc})"));
        }
        // SAFETY: pw_dir points into buf, NUL-terminated, and buf outlives this borrow.
        let dir = unsafe { CStr::from_ptr(pwd.pw_dir) };
        let home = PathBuf::from(OsStr::from_bytes(dir.to_bytes()));
        if !home.is_absolute() {
            return Err(format!("passwd home {} is not absolute", home.display()));
        }
        return Ok(home);
    }
}

/// Checks a staged helper's code signature.
pub trait Verifier {
    /// `Ok` when `file` satisfies [`requirement`] for `name`.
    fn verify(&self, file: &Path, name: &str) -> Result<(), VerifyError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// The signature does not meet the requirement.
    Refused(String),
    /// `codesign` could not run.
    Internal(String),
}

/// `/usr/bin/codesign --verify --strict -R <requirement> <file>`.
pub struct Codesign;

impl Verifier for Codesign {
    fn verify(&self, file: &Path, name: &str) -> Result<(), VerifyError> {
        let out = Command::new(CODESIGN)
            .args(["--verify", "--strict", "-R"])
            .arg(requirement(name))
            .arg(file)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| VerifyError::Internal(format!("could not run {CODESIGN}: {e}")))?;
        if out.status.success() {
            return Ok(());
        }
        let msg = String::from_utf8_lossy(&out.stderr)
            .trim()
            .replace('\n', "; ");
        Err(VerifyError::Refused(format!(
            "{name} does not satisfy the requirement (Developer ID, team {TEAM}, identifier {name}): {msg}"
        )))
    }
}

/// Runs `<helpers>/astrolabe-relay --version` (the bundled one, never the installed one) with a
/// timeout and returns its stdout.
pub fn bundled_version_output(relay: &Path) -> Result<String, String> {
    let mut child = Command::new(relay)
        .arg("--version")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not run {} --version: {e}", relay.display()))?;
    let deadline = Instant::now() + VERSION_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut s) = child.stdout.take() {
                    let _ = s.read_to_string(&mut out);
                }
                if !status.success() {
                    return Err(format!("{} --version exited {status}", relay.display()));
                }
                return Ok(out);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{} --version did not exit within {}s",
                    relay.display(),
                    VERSION_TIMEOUT.as_secs()
                ));
            }
            Err(e) => {
                return Err(format!(
                    "waiting for {} --version failed: {e}",
                    relay.display()
                ));
            }
        }
    }
}

/// The installer's inputs that tests replace.
pub struct Installer<'a> {
    pub paths: Paths,
    pub verifier: &'a dyn Verifier,
    /// Returns `astrolabe-relay --version` output for the bundled relay at the given path.
    pub version_of: &'a dyn Fn(&Path) -> Result<String, String>,
}

impl Installer<'static> {
    /// The real installer for this account.
    pub fn for_account() -> Result<Self, String> {
        Ok(Installer {
            paths: Paths::for_account()?,
            verifier: &Codesign,
            version_of: &bundled_version_output,
        })
    }
}

fn log(msg: &str) {
    eprintln!("[astrolabe-ctl] {msg}");
}

/// Creates the state dir (0700) and opens a file in it with `O_NOFOLLOW`.
fn open_state_file(paths: &Paths, name: &str, append: bool) -> std::io::Result<File> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&paths.state)?;
    let mut o = OpenOptions::new();
    o.create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    if append {
        o.append(true);
    } else {
        o.read(true).write(true).truncate(false);
    }
    o.open(paths.state.join(name))
}

/// Takes an exclusive `flock` without waiting. `Ok(None)`: someone else holds it.
fn try_flock(file: File) -> std::io::Result<Option<File>> {
    // SAFETY: the fd belongs to `file`, which is open for the duration of the call.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(Some(file));
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        return Ok(None);
    }
    Err(err)
}

/// Appends one record line. A failure is logged; it never changes the outcome.
fn append_record(paths: &Paths, line: &str) {
    match open_state_file(paths, "installed", true)
        .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()))
    {
        Ok(()) => log(&format!("recorded: {line}")),
        Err(e) => log(&format!(
            "could not append to {}: {e}; the line was: {line}",
            paths.record_file().display()
        )),
    }
}

/// SHA-256 of a regular file, or `None` when absent. A symlink or other non-file reads as a
/// value that matches no hash, so it is never "unchanged".
fn hash_installed(path: &Path) -> std::io::Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(m) if !m.file_type().is_file() => {
            Ok(Some(format!("not-a-regular-file:{:?}", m.file_type())))
        }
        Ok(_) => hash_file(path).map(Some),
    }
}

/// SHA-256 of a regular file opened with `O_NOFOLLOW`.
fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(std::io::Error::other(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `CFBundleShortVersionString` from the app's Info.plist, or `unknown`.
fn app_version(app: &Path) -> String {
    let Ok(text) = fs::read_to_string(app.join("Contents/Info.plist")) else {
        return "unknown".into();
    };
    let key = "<key>CFBundleShortVersionString</key>";
    text.find(key)
        .map(|i| &text[i + key.len()..])
        .and_then(|rest| {
            let rest = rest.trim_start();
            let rest = rest.strip_prefix("<string>")?;
            rest.find("</string>").map(|j| rest[..j].to_string())
        })
        .unwrap_or_else(|| "unknown".into())
}

/// Sends one request on `operator.sock` and reads the answer.
fn operator_request(sock: &Path, req: &OperatorRequest) -> Result<OperatorResponse, String> {
    let stream =
        UnixStream::connect(sock).map_err(|e| format!("connect {}: {e}", sock.display()))?;
    stream
        .set_read_timeout(Some(SOCKET_TIMEOUT))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(SOCKET_TIMEOUT))
        .map_err(|e| e.to_string())?;
    let line = serde_json::to_string(req).map_err(|e| e.to_string())? + "\n";
    (&stream)
        .write_all(line.as_bytes())
        .map_err(|e| format!("write: {e}"))?;
    let mut answer = String::new();
    BufReader::new(&stream)
        .read_line(&mut answer)
        .map_err(|e| format!("read: {e}"))?;
    serde_json::from_str(answer.trim()).map_err(|e| format!("unreadable answer {answer:?}: {e}"))
}

/// Live sessions plus pending approvals from a `status` answer; `None` when unreadable.
fn session_count(resp: &OperatorResponse) -> Option<u32> {
    if !resp.ok {
        return None;
    }
    let data = resp.data.as_ref()?;
    let live = data.get("liveSessions")?.as_u64()?;
    let pending = data.get("pendingApprovals")?.as_u64()?;
    u32::try_from(live + pending).ok()
}

/// Whether a relay runs, without ever starting one: a `status` request when `operator.sock`
/// answers, else `relay.lock`. When nothing runs, the returned `relay.lock` is held, so no
/// relay can start serving while the trio is swapped (a relay that starts meanwhile waits up
/// to 10 s for the lock).
fn probe_relay(paths: &Paths) -> (RelayState, Option<File>) {
    let sock = paths.state.join("operator.sock");
    // The probe connection is closed before the status request opens its own.
    let probe = UnixStream::connect(&sock).map(drop);
    match probe {
        Ok(()) => {
            let state = match operator_request(&sock, &OperatorRequest::Status) {
                Ok(resp) => {
                    let n = session_count(&resp);
                    if n.is_none() {
                        log(&format!(
                            "relay status gave no session count: {:?}",
                            resp.error
                        ));
                    }
                    RelayState::Running { sessions: n }
                }
                Err(e) => {
                    log(&format!("relay status failed: {e}"));
                    RelayState::Running { sessions: None }
                }
            };
            (state, None)
        }
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            match open_state_file(paths, "relay.lock", false).and_then(try_flock) {
                Ok(Some(lock)) => (RelayState::NotRunning, Some(lock)),
                Ok(None) => {
                    log(
                        "relay.lock is held and nothing answers on operator.sock (a relay starting or stopping)",
                    );
                    (RelayState::Running { sessions: None }, None)
                }
                Err(e) => {
                    log(&format!("could not check relay.lock: {e}"));
                    (RelayState::Running { sessions: None }, None)
                }
            }
        }
        Err(e) => {
            log(&format!("could not connect to {}: {e}", sock.display()));
            (RelayState::Running { sessions: None }, None)
        }
    }
}

/// The relay feature that makes `stop_if_idle` safe to send (`astrolabe_protocol::FEATURES`).
pub const STOP_IF_IDLE: &str = "stop_if_idle";

/// The `features` list from a `status` answer; empty for a relay older than the list.
pub fn features(resp: &OperatorResponse) -> Vec<String> {
    resp.data
        .as_ref()
        .and_then(|d| d.get("features"))
        .and_then(|f| f.as_array())
        .map(|f| {
            f.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Why an idle relay was not stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StopRefused {
    /// It has live sessions or pending approvals (`n`, when the relay said).
    NotIdle(Option<u32>),
    /// Anything else; the text says what.
    Other(String),
}

impl fmt::Display for StopRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StopRefused::NotIdle(Some(n)) => {
                write!(f, "relay has {n} live session(s) or pending approval(s)")
            }
            StopRefused::NotIdle(None) => f.write_str("relay is not idle"),
            StopRefused::Other(why) => f.write_str(why),
        }
    }
}

/// What an idle relay that cannot stop safely defers with.
pub const CANNOT_STOP_SAFELY: &str =
    "relay running, idle; this relay cannot stop safely, it exits on its own after 10 idle minutes";

/// What a read-only look at the relay found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayPeek {
    pub state: RelayState,
    /// The relay's pid, from its `status` answer.
    pub pid: Option<u32>,
}

/// Whether a relay runs, changing nothing: a `status` request when `operator.sock` answers,
/// else not running. Unlike the installer's probe it never creates the state directory or
/// `relay.lock`, and never takes a lock. Like every `operator.sock` client here it never
/// starts a relay.
pub fn peek_relay(paths: &Paths) -> RelayPeek {
    let sock = paths.state.join("operator.sock");
    match UnixStream::connect(&sock).map(drop) {
        Ok(()) => match operator_request(&sock, &OperatorRequest::Status) {
            Ok(resp) => RelayPeek {
                state: RelayState::Running {
                    sessions: session_count(&resp),
                },
                pid: resp
                    .data
                    .as_ref()
                    .and_then(|d| d.get("relayPid"))
                    .and_then(|v| v.as_u64())
                    .and_then(|p| u32::try_from(p).ok()),
            },
            Err(e) => {
                log(&format!("relay status failed: {e}"));
                RelayPeek {
                    state: RelayState::Running { sessions: None },
                    pid: None,
                }
            }
        },
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            RelayPeek {
                state: RelayState::NotRunning,
                pid: None,
            }
        }
        Err(e) => {
            log(&format!("could not connect to {}: {e}", sock.display()));
            RelayPeek {
                state: RelayState::Running { sessions: None },
                pid: None,
            }
        }
    }
}

/// The install record's text; empty when there is none yet.
pub fn read_record_text(paths: &Paths) -> Result<String, String> {
    match fs::read_to_string(paths.record_file()) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!(
            "cannot read {}: {e}",
            paths.record_file().display()
        )),
    }
}

/// Whether the install hold marker is set.
pub fn is_held(paths: &Paths) -> bool {
    exists_no_follow(&paths.hold_marker())
}

/// Stops an idle relay and waits for its `relay.lock`, which is returned held. Only
/// `stop_if_idle` is sent, and only to a relay whose `status` lists it in `features`: that
/// relay checks for live sessions under its state lock in the same step that sets
/// `stopping`, so a session that starts meanwhile is never killed. A relay without it (whose
/// `stop` kills every session, and which would not parse `stop_if_idle`) is left to its own
/// idle exit.
fn stop_idle_relay(paths: &Paths) -> Result<File, StopRefused> {
    let sock = paths.state.join("operator.sock");
    let status = operator_request(&sock, &OperatorRequest::Status)
        .map_err(|e| StopRefused::Other(format!("relay status failed: {e}")))?;
    match session_count(&status) {
        Some(0) => {}
        Some(n) => return Err(StopRefused::NotIdle(Some(n))),
        None => {
            return Err(StopRefused::Other(
                "relay session count could not be read; counted as live".into(),
            ));
        }
    }
    if !features(&status).iter().any(|f| f == STOP_IF_IDLE) {
        return Err(StopRefused::Other(CANNOT_STOP_SAFELY.into()));
    }
    let resp = operator_request(&sock, &OperatorRequest::StopIfIdle)
        .map_err(|e| StopRefused::Other(format!("stop_if_idle failed: {e}")))?;
    if !resp.ok {
        if resp.code.as_deref() == Some("not_idle") {
            let n = resp.data.as_ref().and_then(|d| {
                let live = d.get("liveSessions")?.as_u64()?;
                let pending = d.get("pendingApprovals")?.as_u64()?;
                u32::try_from(live + pending).ok()
            });
            return Err(StopRefused::NotIdle(n));
        }
        return Err(StopRefused::Other(format!(
            "relay refused stop_if_idle: {}",
            resp.error.unwrap_or_default()
        )));
    }
    let deadline = Instant::now() + STOP_WAIT;
    loop {
        let sock_down = matches!(
            UnixStream::connect(&sock).map_err(|e| e.kind()),
            Err(std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused)
        );
        if sock_down
            && let Ok(Some(lock)) = open_state_file(paths, "relay.lock", false).and_then(try_flock)
        {
            return Ok(lock);
        }
        if Instant::now() >= deadline {
            return Err(StopRefused::Other(format!(
                "the stopped relay did not let go of relay.lock within {}s",
                STOP_WAIT.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn exists_no_follow(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

fn sibling(dir: &Path, name: &str, suffix: &str) -> PathBuf {
    dir.join(format!("{name}{suffix}"))
}

/// Copies `src` to a new `dst` (`O_CREAT|O_EXCL|O_NOFOLLOW`, mode 0755) and returns the
/// copy's SHA-256.
fn copy_new(src: &Path, dst: &Path) -> std::io::Result<String> {
    let mut from = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(src)?;
    if !from.metadata()?.is_file() {
        return Err(std::io::Error::other(format!(
            "{} is not a regular file",
            src.display()
        )));
    }
    let mut to = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dst)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        to.write_all(&buf[..n])?;
    }
    to.sync_all()?;
    Ok(hex(&h.finalize()))
}

fn remove_staged(paths: &Paths) {
    for name in HELPERS {
        for suffix in [".next", ".prev.next"] {
            let p = sibling(&paths.bin, name, suffix);
            // Only regular files this run (or an interrupted one) staged; never a symlink's target.
            if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_file()) {
                let _ = fs::remove_file(&p);
            }
        }
    }
}

fn short(h: &Option<String>) -> &str {
    h.as_deref().unwrap_or("none")
}

/// Stages, verifies and swaps the bundled trio into `~/.local/bin`. On any failure the
/// staged files are removed and the installed trio is kept.
fn stage_verify_swap(inst: &Installer<'_>, bundled: &BundledTrio, installed: &Trio) -> Outcome {
    let paths = &inst.paths;
    if let Err(e) = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(&paths.bin)
    {
        return Outcome::Error(format!("could not create {}: {e}", paths.bin.display()));
    }
    // debt: copies into ~/.local/bin because trust is path-pinned; delete when cameronsjo/herdr-app#462 ships
    for (i, name) in HELPERS.iter().enumerate() {
        let next = sibling(&paths.bin, name, ".next");
        let step = |what: &str| {
            format!(
                "helper={name} step=stage bundled={} installed={}: {what}",
                bundled.hashes[i],
                short(&installed[i])
            )
        };
        match fs::symlink_metadata(&next) {
            Ok(m) if m.file_type().is_file() => {
                log(&step("removing a .next left by an interrupted run"));
                if let Err(e) = fs::remove_file(&next) {
                    remove_staged(paths);
                    return Outcome::Error(step(&format!("could not remove the old .next: {e}")));
                }
            }
            Ok(_) => {
                remove_staged(paths);
                let msg = step(&format!(
                    "{} exists and is not a regular file",
                    next.display()
                ));
                log(&msg);
                return Outcome::Refused(msg);
            }
            Err(_) => {}
        }
        match copy_new(&paths.helpers.join(name), &next) {
            Ok(h) if h == bundled.hashes[i] => log(&step("staged")),
            Ok(h) => {
                remove_staged(paths);
                let msg = step(&format!(
                    "the bundled file changed while installing (copy is {h})"
                ));
                log(&msg);
                return Outcome::Error(msg);
            }
            Err(e) => {
                remove_staged(paths);
                let msg = step(&format!("staging {} failed: {e}", next.display()));
                log(&msg);
                // A symlink planted at .next (O_NOFOLLOW gives ELOOP) is a refusal, not an I/O fault.
                if e.raw_os_error() == Some(libc::ELOOP)
                    || e.kind() == std::io::ErrorKind::AlreadyExists
                {
                    return Outcome::Refused(msg);
                }
                return Outcome::Error(msg);
            }
        }
    }
    for (i, name) in HELPERS.iter().enumerate() {
        let next = sibling(&paths.bin, name, ".next");
        let line = |what: &str| {
            format!(
                "helper={name} step=verify bundled={} installed={}: {what}",
                bundled.hashes[i],
                short(&installed[i])
            )
        };
        match inst.verifier.verify(&next, name) {
            Ok(()) => log(&line("signature ok")),
            Err(VerifyError::Refused(why)) => {
                remove_staged(paths);
                let msg = line(&why);
                log(&msg);
                return Outcome::Refused(msg);
            }
            Err(VerifyError::Internal(why)) => {
                remove_staged(paths);
                let msg = line(&why);
                log(&msg);
                return Outcome::Error(msg);
            }
        }
    }
    // .prev: every installed helper is linked aside first, then each .next is renamed over
    // its target. A rename never leaves a missing-file window.
    let mut backed = Vec::new();
    for name in HELPERS {
        let target = paths.bin.join(name);
        if !exists_no_follow(&target) {
            continue;
        }
        let tmp = sibling(&paths.bin, name, ".prev.next");
        let _ = fs::remove_file(&tmp);
        if let Err(e) = fs::hard_link(&target, &tmp) {
            remove_staged(paths);
            return Outcome::Error(format!(
                "helper={name} step=swap: could not link {} aside: {e}",
                target.display()
            ));
        }
        backed.push(name);
    }
    for name in &backed {
        let tmp = sibling(&paths.bin, name, ".prev.next");
        if let Err(e) = fs::rename(&tmp, sibling(&paths.bin, name, ".prev")) {
            remove_staged(paths);
            return Outcome::Error(format!(
                "helper={name} step=swap: could not keep .prev: {e}"
            ));
        }
    }
    let mut moved: Vec<&str> = Vec::new();
    for (i, name) in HELPERS.iter().enumerate() {
        let next = sibling(&paths.bin, name, ".next");
        let target = paths.bin.join(name);
        if let Err(e) = fs::rename(&next, &target) {
            let msg = format!(
                "helper={name} step=swap bundled={} installed={}: rename failed: {e}; putting the old trio back",
                bundled.hashes[i],
                short(&installed[i])
            );
            log(&msg);
            for m in &moved {
                let prev = sibling(&paths.bin, m, ".prev");
                let back = sibling(&paths.bin, m, ".next");
                let restored = if backed.contains(m) {
                    fs::hard_link(&prev, &back).and_then(|()| fs::rename(&back, paths.bin.join(m)))
                } else {
                    fs::remove_file(paths.bin.join(m))
                };
                if let Err(e) = restored {
                    log(&format!(
                        "helper={m} step=swap: could not put the old file back: {e}"
                    ));
                }
            }
            remove_staged(paths);
            return Outcome::Error(msg);
        }
        log(&format!(
            "helper={name} step=swap bundled={} installed={}: installed",
            bundled.hashes[i],
            short(&installed[i])
        ));
        moved.push(name);
    }
    Outcome::Installed
}

/// What Astrolabe.app carries, against what is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bundle {
    /// No `Contents/Helpers` in Astrolabe.app; the text says where it looked.
    Absent(String),
    /// The installed files are the bundled trio (its version is not read).
    SameAsInstalled,
    /// A different trio: the bundled relay passed its signature check and gave its version.
    Differs(BundledTrio),
}

/// The installed trio's hashes and the bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Survey {
    pub files: Trio,
    pub bundle: Bundle,
}

/// Reads the bundle and the installed trio and, when they differ, checks the bundled relay's
/// signature and then runs its `--version` (never the installed relay). Changes nothing.
/// `record_hashes` gets the bundled hashes as soon as they are read. `Err` is the outcome to
/// report: `Refused` for a signature, `Error` for anything else.
pub fn survey_trio(inst: &Installer<'_>, record_hashes: &mut Trio) -> Result<Survey, Outcome> {
    let paths = &inst.paths;
    // What is installed, read first so a status with no bundle still shows it.
    let mut files: Trio = Default::default();
    for (i, name) in HELPERS.iter().enumerate() {
        match hash_installed(&paths.bin.join(name)) {
            Ok(h) => files[i] = h,
            Err(e) => {
                return Err(Outcome::Error(format!(
                    "helper={name}: cannot read the installed copy: {e}"
                )));
            }
        }
    }
    // The bundle.
    if !paths.helpers.is_dir() {
        return Ok(Survey {
            files,
            bundle: Bundle::Absent(format!(
                "no Astrolabe.app relay at {}",
                paths.helpers.display()
            )),
        });
    }
    let mut bundled_hashes: [String; 3] = Default::default();
    for (i, name) in HELPERS.iter().enumerate() {
        match hash_file(&paths.helpers.join(name)) {
            Ok(h) => bundled_hashes[i] = h,
            Err(e) => {
                return Err(Outcome::Error(format!(
                    "helper={name} step=verify: cannot read the bundled copy: {e}"
                )));
            }
        }
    }
    *record_hashes = bundled_hashes.clone().map(Some);
    if same_trio(&files, &bundled_hashes) {
        return Ok(Survey {
            files,
            bundle: Bundle::SameAsInstalled,
        });
    }
    // The bundled relay's version. Its signature is checked before it is run.
    let relay = paths.helpers.join(HELPERS[0]);
    match inst.verifier.verify(&relay, HELPERS[0]) {
        Ok(()) => {}
        Err(VerifyError::Refused(why)) => {
            return Err(Outcome::Refused(format!(
                "helper={} step=verify bundled={}: {why}",
                HELPERS[0], bundled_hashes[0]
            )));
        }
        Err(VerifyError::Internal(why)) => return Err(Outcome::Error(why)),
    }
    let id = match (inst.version_of)(&relay).and_then(|o| parse_version_output(&o)) {
        Ok(v) => v,
        Err(e) => return Err(Outcome::Error(format!("bundled relay version: {e}"))),
    };
    Ok(Survey {
        files,
        bundle: Bundle::Differs(BundledTrio {
            version: id.version,
            rev: id.rev,
            built: id.built,
            hashes: bundled_hashes,
        }),
    })
}

/// `astrolabe-ctl stack install-relay`: installs the trio bundled in Astrolabe.app when
/// [`decide`] says so. Never starts a relay.
pub fn install_relay(inst: &Installer<'_>, mode: Mode) -> Outcome {
    install_relay_report(inst, mode).outcome
}

/// One installer run's outcome, and the live session count when it deferred for one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub outcome: Outcome,
    /// Live sessions plus pending approvals that made the install wait, when known.
    pub live_sessions: Option<u32>,
}

/// [`install_relay`] with the live session count; `stack upgrade` calls this in-process.
pub fn install_relay_report(inst: &Installer<'_>, mode: Mode) -> Report {
    let paths = &inst.paths;
    let mut live_sessions = None;
    let app = app_version(&paths.app);
    let mut record_version = None;
    let mut record_rev = "-".to_string();
    let mut record_built = 0;
    let mut record_hashes: Trio = Default::default();
    let outcome = (|| {
        // 1. One installer at a time, held across the relay check and the swap.
        let _install_lock = match open_state_file(paths, "install.lock", false).map(try_flock) {
            Ok(Ok(Some(l))) => l,
            Ok(Ok(None)) => {
                return Outcome::Deferred("lock taken: another install is running".into());
            }
            Ok(Err(e)) | Err(e) => {
                return Outcome::Error(format!("could not take install.lock: {e}"));
            }
        };
        // 2-4. The bundle, what is installed, and the bundled relay's version.
        let survey = match survey_trio(inst, &mut record_hashes) {
            Ok(s) => s,
            Err(o) => return o,
        };
        let files = survey.files;
        let bundled = match survey.bundle {
            Bundle::Absent(why) => return Outcome::Unchanged(why),
            Bundle::SameAsInstalled => {
                return Outcome::Unchanged("installed trio is the bundled trio".into());
            }
            Bundle::Differs(b) => b,
        };
        record_version = Some(bundled.version);
        record_rev = bundled.rev.clone();
        record_built = bundled.built;
        // 5. The record, the hold marker, the relay.
        let text = match fs::read_to_string(paths.record_file()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                return Outcome::Error(format!(
                    "cannot read {}: {e}",
                    paths.record_file().display()
                ));
            }
        };
        let record = last_installed(&text, &mut |m| log(&m));
        let installed = files.iter().any(Option::is_some).then(|| Installed {
            files: files.clone(),
            record,
        });
        let held = exists_no_follow(&paths.hold_marker());
        let (relay_state, relay_lock) = probe_relay(paths);
        let action = decide(
            installed.as_ref(),
            &bundled,
            held,
            relay_state,
            mode,
            &mut |m| {
                log(&m);
            },
        );
        log(&format!(
            "bundled {} ({}, built {}) relay={} ctl={} hook={}; installed relay={} ctl={} hook={}; relay {relay_state:?}; decision {action:?}",
            bundled.version,
            bundled.rev,
            bundled.built,
            bundled.hashes[0],
            bundled.hashes[1],
            bundled.hashes[2],
            short(&files[0]),
            short(&files[1]),
            short(&files[2])
        ));
        let _relay_lock = match action {
            Action::Unchanged => {
                return Outcome::Unchanged("installed trio is the bundled trio".into());
            }
            Action::Defer(why) => {
                if let DeferReason::LiveSessions(n) = why {
                    live_sessions = Some(n);
                }
                return Outcome::Deferred(why.to_string());
            }
            Action::Install => relay_lock,
            Action::StopIdleThenInstall => match stop_idle_relay(paths) {
                Ok(lock) => Some(lock),
                Err(StopRefused::NotIdle(n)) => {
                    live_sessions = n;
                    return Outcome::Deferred(StopRefused::NotIdle(n).to_string());
                }
                Err(StopRefused::Other(why)) => return Outcome::Deferred(why),
            },
        };
        stage_verify_swap(inst, &bundled, &files)
    })();
    let reason = outcome.reason().to_string();
    // The bundled trio: for "installed" and "unchanged" it is also what is installed now.
    append_record(
        paths,
        &record_line(
            &now_stamp(),
            outcome.word(),
            mode.actor,
            record_version,
            &record_rev,
            record_built,
            &record_hashes,
            &app,
            &reason,
        ),
    );
    log(&format!("install-relay: {} ({})", outcome.word(), reason));
    Report {
        outcome,
        live_sessions,
    }
}

/// `astrolabe-ctl stack rollback`: puts every `.prev` back and sets the hold marker, so no
/// installer replaces the rolled-back trio until `stack release-hold`. Refuses while a relay
/// runs (stop it first). The `.prev` trio was installed before, so it is not re-verified (it
/// can predate Developer ID signing).
pub fn rollback(paths: &Paths, actor: Actor) -> Outcome {
    let app = app_version(&paths.app);
    let mut hashes: Trio = Default::default();
    let mut restored: Option<InstalledRecord> = None;
    let outcome = (|| {
        let _install_lock = match open_state_file(paths, "install.lock", false).map(try_flock) {
            Ok(Ok(Some(l))) => l,
            Ok(Ok(None)) => {
                return Outcome::Deferred("lock taken: another install is running".into());
            }
            Ok(Err(e)) | Err(e) => {
                return Outcome::Error(format!("could not take install.lock: {e}"));
            }
        };
        for (i, name) in HELPERS.iter().enumerate() {
            match hash_installed(&sibling(&paths.bin, name, ".prev")) {
                Ok(Some(h)) if is_sha256(&h) => hashes[i] = Some(h),
                Ok(_) => {
                    return Outcome::Error(format!("no regular {}.prev to roll back to", name));
                }
                Err(e) => return Outcome::Error(format!("cannot read {name}.prev: {e}")),
            }
        }
        let (relay_state, _relay_lock) = probe_relay(paths);
        if relay_state != RelayState::NotRunning {
            return Outcome::Deferred(
                "a relay is running; stop it with astrolabe-ctl stop (it ends live sessions), then roll back".into(),
            );
        }
        // Carry the restored trio's version, rev and build time onto the rollback line, so the
        // downgrade check still has something to compare once the hold is released.
        restored = read_record_text(paths)
            .ok()
            .and_then(|text| record_for_trio(&text, &hashes));
        if restored.is_none() {
            log(
                "rollback: no record line matches the .prev trio; the rollback line carries no version, so the next install skips the downgrade check",
            );
        }
        for name in HELPERS {
            let next = sibling(&paths.bin, name, ".next");
            if exists_no_follow(&next) {
                remove_staged(paths);
                if exists_no_follow(&next) {
                    return Outcome::Refused(format!(
                        "helper={name} step=stage: {} exists and is not a regular file",
                        next.display()
                    ));
                }
            }
            if let Err(e) = copy_new(&sibling(&paths.bin, name, ".prev"), &next) {
                remove_staged(paths);
                return Outcome::Error(format!("helper={name} step=stage: {e}"));
            }
        }
        // The hold goes in before the swap, so a rolled-back trio is never left unheld. A
        // hold that was already set stays if the swap fails; one this run wrote goes again.
        let marker = paths.hold_marker();
        let was_held = exists_no_follow(&marker);
        if let Err(e) = open_state_file(paths, "install-hold", false).and_then(|mut f| {
            f.write_all(format!("{} rollback actor={}\n", now_stamp(), actor.as_str()).as_bytes())
        }) {
            remove_staged(paths);
            return Outcome::Error(format!(
                "could not write the hold marker: {e}; nothing rolled back"
            ));
        }
        for name in HELPERS {
            if let Err(e) = fs::rename(sibling(&paths.bin, name, ".next"), paths.bin.join(name)) {
                remove_staged(paths);
                if !was_held {
                    let _ = fs::remove_file(&marker);
                }
                return Outcome::Error(format!(
                    "helper={name} step=swap: {e}; the trio may be mixed, run rollback again"
                ));
            }
            log(&format!("helper={name} step=swap: restored from .prev"));
        }
        Outcome::Installed
    })();
    let reason = match &outcome {
        Outcome::Installed => "rolled back to .prev; install-hold set".to_string(),
        other => other.reason().to_string(),
    };
    let word = if outcome == Outcome::Installed {
        "rollback"
    } else {
        outcome.word()
    };
    append_record(
        paths,
        &record_line(
            &now_stamp(),
            word,
            actor,
            restored.as_ref().and_then(|r| r.version),
            restored
                .as_ref()
                .and_then(|r| r.rev.as_deref())
                .unwrap_or("-"),
            restored.as_ref().and_then(|r| r.built).unwrap_or(0),
            &hashes,
            &app,
            &reason,
        ),
    );
    log(&format!("rollback: {word} ({reason})"));
    outcome
}

/// The newest install record whose three hashes equal `hashes`: the line that put that trio
/// in place. Unparseable lines are skipped, as everywhere else.
pub fn record_for_trio(text: &str, hashes: &Trio) -> Option<InstalledRecord> {
    text.lines()
        .rev()
        .filter_map(|l| parse_record_line(l).ok().flatten())
        .find(|r| &r.hashes == hashes)
}

/// The line `astrolabe-ctl stack rollback` prints for `outcome`.
pub fn rollback_line(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Installed => "rollback: rolled back to the previous relay; installs are held until `astrolabe-ctl stack release-hold`".to_string(),
        other => format!("{}: {}", other.word(), other.reason()),
    }
}

/// `astrolabe-ctl stack release-hold`: removes the hold marker.
pub fn release_hold(paths: &Paths, actor: Actor) -> Outcome {
    let marker = paths.hold_marker();
    let outcome = match fs::remove_file(&marker) {
        Ok(()) => Outcome::Unchanged("install-hold released".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Outcome::Unchanged("no install-hold was set".into())
        }
        Err(e) => Outcome::Error(format!("could not remove {}: {e}", marker.display())),
    };
    let word = if outcome.exit_code() == 0 {
        "release-hold"
    } else {
        outcome.word()
    };
    append_record(
        paths,
        &record_line(
            &now_stamp(),
            word,
            actor,
            None,
            "-",
            0,
            &Default::default(),
            &app_version(&paths.app),
            outcome.reason(),
        ),
    );
    log(&format!("release-hold: {}", outcome.reason()));
    outcome
}

#[cfg(test)]
pub(crate) mod tests;
