//! Tests for the relay installer: the pure `decide` table, the record parser (both old
//! shapes and the new one), and the I/O wrapper in a scratch home with an injected
//! signature check and version reader (no relay binary is ever run here).

use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Serializes the tests that touch a scratch home or spawn a process. A child forked by one
/// test thread holds every inheritable fd until it execs, `install.lock` included, so a
/// parallel test can read its own lock as taken. Test-only: the installer runs alone.
pub(crate) fn io_serial() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const H1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const H3: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const H4: &str = "4444444444444444444444444444444444444444444444444444444444444444";

fn trio(a: &str, b: &str, c: &str) -> Trio {
    [Some(a.into()), Some(b.into()), Some(c.into())]
}

/// HEAD commit times of two builds, an hour apart.
const T1: u64 = 1_765_000_000;
const T2: u64 = T1 + 3600;

fn bundled(version: Version) -> BundledTrio {
    bundled_at(version, T1)
}

fn bundled_at(version: Version, built: u64) -> BundledTrio {
    BundledTrio {
        version,
        rev: "abcdef123456".into(),
        built,
        hashes: [H1.into(), H2.into(), H3.into()],
    }
}

/// A release install whose record carries `version` and no build time (as before `built=`).
fn release(files: Trio, version: Option<Version>) -> Installed {
    release_at(files, version, None)
}

fn release_at(files: Trio, version: Option<Version>, built: Option<u64>) -> Installed {
    Installed {
        record: Some(InstalledRecord {
            provenance: Provenance::Release,
            actor: "app".into(),
            version,
            rev: Some("0123456789ab".into()),
            built,
            hashes: files.clone(),
        }),
        files,
    }
}

/// `decide` with its skip notes dropped.
fn decide_quiet(
    installed: Option<&Installed>,
    bundled: &BundledTrio,
    held: bool,
    relay: RelayState,
    mode: Mode,
) -> Action {
    decide(installed, bundled, held, relay, mode, &mut |_| {})
}

const APP: Mode = Mode {
    actor: Actor::App,
    force_dev: false,
    stop_idle: false,
};
const DOWN: RelayState = RelayState::NotRunning;
const V1: Version = Version(0, 1, 0);
const V2: Version = Version(0, 2, 0);

/// One `decide` row: name, installed, bundled, held, relay, mode, expected action.
type Case = (
    &'static str,
    Option<Installed>,
    BundledTrio,
    bool,
    RelayState,
    Mode,
    Action,
);

#[test]
fn decide_table() {
    let old = trio(H4, H4, H4);
    let dev = Installed {
        record: Some(InstalledRecord {
            provenance: Provenance::Dev,
            actor: "install.sh".into(),
            version: None,
            rev: None,
            built: None,
            hashes: old.clone(),
        }),
        files: old.clone(),
    };
    let upgrade = Mode {
        stop_idle: true,
        ..APP
    };
    let cases: Vec<Case> = vec![
        (
            "none installed",
            None,
            bundled(V1),
            false,
            DOWN,
            APP,
            Action::Install,
        ),
        (
            "same version, all three match",
            Some(release(trio(H1, H2, H3), Some(V1))),
            bundled(V1),
            false,
            DOWN,
            APP,
            Action::Unchanged,
        ),
        (
            "bundled newer, no relay",
            Some(release(old.clone(), Some(V1))),
            bundled(V2),
            false,
            DOWN,
            APP,
            Action::Install,
        ),
        (
            "bundled newer, relay idle, stack upgrade",
            Some(release(old.clone(), Some(V1))),
            bundled(V2),
            false,
            RelayState::Running { sessions: Some(0) },
            upgrade,
            Action::StopIdleThenInstall,
        ),
        (
            "bundled newer, relay idle, app",
            Some(release(old.clone(), Some(V1))),
            bundled(V2),
            false,
            RelayState::Running { sessions: Some(0) },
            APP,
            Action::Defer(DeferReason::RelayIdle),
        ),
        (
            "bundled newer, live sessions",
            Some(release(old.clone(), Some(V1))),
            bundled(V2),
            false,
            RelayState::Running { sessions: Some(2) },
            upgrade,
            Action::Defer(DeferReason::LiveSessions(2)),
        ),
        (
            "bundled newer, session count unreadable",
            Some(release(old.clone(), Some(V1))),
            bundled(V2),
            false,
            RelayState::Running { sessions: None },
            upgrade,
            Action::Defer(DeferReason::SessionsUnknown),
        ),
        (
            "bundled older",
            Some(release(old.clone(), Some(V2))),
            bundled(V1),
            false,
            DOWN,
            APP,
            Action::Defer(DeferReason::Downgrade {
                installed: V2,
                installed_built: None,
                bundled: V1,
                bundled_built: T1,
            }),
        ),
        (
            "installed by install.sh",
            Some(dev.clone()),
            bundled(V2),
            false,
            DOWN,
            APP,
            Action::Defer(DeferReason::DevBuild("installed by install.sh".into())),
        ),
        (
            "installed by install.sh, --force-dev",
            Some(dev),
            bundled(V2),
            false,
            DOWN,
            Mode {
                force_dev: true,
                ..APP
            },
            Action::Install,
        ),
        (
            "hold marker",
            Some(release(old.clone(), Some(V1))),
            bundled(V2),
            true,
            DOWN,
            APP,
            Action::Defer(DeferReason::Held),
        ),
        (
            "hold marker, nothing installed",
            None,
            bundled(V2),
            true,
            DOWN,
            APP,
            Action::Defer(DeferReason::Held),
        ),
        (
            "two hashes match, one differs",
            Some(release(trio(H1, H2, H4), Some(V1))),
            bundled(V1),
            false,
            DOWN,
            APP,
            Action::Install,
        ),
        (
            "old release, version unknown, hashes differ",
            Some(release(old.clone(), None)),
            bundled(V1),
            false,
            DOWN,
            APP,
            Action::Install,
        ),
        (
            "files differ from their record",
            Some(Installed {
                files: old.clone(),
                record: release(trio(H1, H1, H1), Some(V1)).record,
            }),
            bundled(V2),
            false,
            DOWN,
            APP,
            Action::Defer(DeferReason::DevBuild(
                "installed astrolabe-relay does not match the install record".into(),
            )),
        ),
        (
            "files with no record",
            Some(Installed {
                files: old.clone(),
                record: None,
            }),
            bundled(V2),
            false,
            DOWN,
            APP,
            Action::Defer(DeferReason::DevBuild(
                "the installed relay has no install record".into(),
            )),
        ),
    ];
    for (name, installed, b, held, relay, mode, want) in cases {
        assert_eq!(
            decide_quiet(installed.as_ref(), &b, held, relay, mode),
            want,
            "{name}"
        );
    }
}

#[test]
fn live_sessions_are_never_stopped_whatever_the_mode() {
    let inst = release(trio(H4, H4, H4), Some(V1));
    for force_dev in [false, true] {
        for stop_idle in [false, true] {
            for n in [1, 7, u32::MAX] {
                let mode = Mode {
                    actor: Actor::StackUpgrade,
                    force_dev,
                    stop_idle,
                };
                let got = decide_quiet(
                    Some(&inst),
                    &bundled(V2),
                    false,
                    RelayState::Running { sessions: Some(n) },
                    mode,
                );
                assert_eq!(
                    got,
                    Action::Defer(DeferReason::LiveSessions(n)),
                    "{mode:?} n={n}"
                );
            }
        }
    }
}

/// The downgrade check orders by (version, build time): every release has version 0.1.0, so
/// the build time is what tells an older app's relay from a newer one.
#[test]
fn decide_orders_by_version_then_build_time() {
    let old = trio(H4, H4, H4);
    let cases: Vec<(&str, Installed, BundledTrio, Action, bool)> = vec![
        (
            "same version, older build time",
            release_at(old.clone(), Some(V1), Some(T2)),
            bundled_at(V1, T1),
            Action::Defer(DeferReason::Downgrade {
                installed: V1,
                installed_built: Some(T2),
                bundled: V1,
                bundled_built: T1,
            }),
            false,
        ),
        (
            "same version, newer build time",
            release_at(old.clone(), Some(V1), Some(T1)),
            bundled_at(V1, T2),
            Action::Install,
            false,
        ),
        (
            "same version and time, hashes differ",
            release_at(old.clone(), Some(V1), Some(T1)),
            bundled_at(V1, T1),
            Action::Install,
            false,
        ),
        (
            "newer version, older build time",
            release_at(old.clone(), Some(V1), Some(T2)),
            bundled_at(V2, T1),
            Action::Install,
            false,
        ),
        (
            "older version, newer build time",
            release_at(old.clone(), Some(V2), Some(T1)),
            bundled_at(V1, T2),
            Action::Defer(DeferReason::Downgrade {
                installed: V2,
                installed_built: Some(T1),
                bundled: V1,
                bundled_built: T2,
            }),
            false,
        ),
        (
            "legacy record (daily-update): no version, no time",
            release_at(old.clone(), None, None),
            bundled_at(V1, T1),
            Action::Install,
            true,
        ),
        (
            "record without a build time: versions only",
            release_at(old.clone(), Some(V1), None),
            bundled_at(V1, T1),
            Action::Install,
            true,
        ),
        (
            "bundled built without git, over a known-time install",
            release_at(old.clone(), Some(V1), Some(T1)),
            bundled_at(V1, 0),
            Action::Defer(DeferReason::UnknownBuildTime),
            false,
        ),
        (
            "bundled built without git, over a legacy install",
            release_at(old.clone(), None, None),
            bundled_at(V2, 0),
            Action::Defer(DeferReason::UnknownBuildTime),
            false,
        ),
    ];
    for (name, installed, b, want, logs_a_skip) in cases {
        let mut notes = Vec::new();
        let got = decide(Some(&installed), &b, false, DOWN, APP, &mut |m| {
            notes.push(m)
        });
        assert_eq!(got, want, "{name}");
        assert_eq!(!notes.is_empty(), logs_a_skip, "{name}: {notes:?}");
        if logs_a_skip {
            assert!(notes[0].contains("legacy record"), "{name}: {notes:?}");
        }
    }
    // Nothing installed: nothing to order against, so a timeless bundle still installs.
    assert_eq!(
        decide_quiet(None, &bundled_at(V1, 0), false, DOWN, APP),
        Action::Install
    );
}

// ---- record lines --------------------------------------------------------------------------

#[test]
fn reads_daily_update_release_lines_as_a_release_of_unknown_version() {
    let line = format!(
        "2026-12-17T03:05:40Z release rev=269bb486702df5ff1f4bb6b23c1ffb021f3f743f astrolabe-relay={H1} astrolabe-ctl={H2} astrolabe-hook={H3}"
    );
    let r = parse_record_line(&line).unwrap().unwrap();
    assert_eq!(r.provenance, Provenance::Release);
    assert_eq!(r.version, None);
    assert_eq!(r.hashes, trio(H1, H2, H3));
}

#[test]
fn reads_old_install_sh_lines_as_a_dev_build() {
    for line in [
        format!(
            "2026-12-01T10:00:00Z install rev=0123456789abcdef0123456789abcdef01234567 astrolabe-relay={H1} astrolabe-ctl={H2}"
        ),
        format!(
            "2026-12-01T10:00:00Z install rev=unknown astrolabe-relay={H1} astrolabe-ctl={H2} launchd=1 plist={H4}"
        ),
        format!(
            "2026-12-01T10:00:00Z rollback rev=unknown astrolabe-relay={H1} astrolabe-ctl={H2}"
        ),
    ] {
        let r = parse_record_line(&line).unwrap().unwrap();
        assert_eq!(r.provenance, Provenance::Dev, "{line}");
        assert_eq!(r.hashes, [Some(H1.into()), Some(H2.into()), None], "{line}");
    }
}

#[test]
fn new_lines_round_trip_and_only_installs_change_state() {
    let line = record_line(
        "2026-12-17T04:00:00Z",
        "installed",
        Actor::App,
        Some(V2),
        "abcdef123456",
        T1,
        &trio(H1, H2, H3),
        "0.9.3",
        "installed the bundled relay",
    );
    assert_eq!(
        line,
        format!(
            "2026-12-17T04:00:00Z installed actor=app version=0.2.0 rev=abcdef123456 built={T1} relay={H1} ctl={H2} hook={H3} app=0.9.3 reason=installed the bundled relay"
        )
    );
    let r = parse_record_line(&line).unwrap().unwrap();
    assert_eq!(
        (r.provenance, r.version, r.built, r.rev.as_deref(), r.hashes),
        (
            Provenance::Release,
            Some(V2),
            Some(T1),
            Some("abcdef123456"),
            trio(H1, H2, H3)
        )
    );
    // A line from before `built=`, and one with an unknown time, read as no build time.
    for older in [
        line.replace(&format!(" built={T1}"), ""),
        line.replace(&format!("built={T1}"), "built=0"),
    ] {
        assert_eq!(
            parse_record_line(&older).unwrap().unwrap().built,
            None,
            "{older}"
        );
    }
    assert!(parse_record_line(&line.replace(&format!("built={T1}"), "built=soon")).is_err());

    let deferred = record_line(
        "2026-12-17T04:00:00Z",
        "deferred",
        Actor::App,
        Some(V2),
        "abcdef123456",
        T1,
        &trio(H1, H2, H3),
        "x y",
        "relay has 2 live session(s)\nreason=forged",
    );
    assert!(!deferred.contains('\n'));
    assert_eq!(parse_record_line(&deferred).unwrap(), None);
    // A value with a space cannot add a field.
    assert!(deferred.contains(" app=x_y "), "{deferred}");

    let dev = format!(
        "2026-12-17T04:00:00Z installed actor=install.sh version=0.1.0 rev=abc relay={H1} ctl={H2} hook={H3} app=- reason=dev install launchd=1 plist={H4}"
    );
    assert_eq!(
        parse_record_line(&dev).unwrap().unwrap().provenance,
        Provenance::Dev
    );
}

#[test]
fn unreadable_lines_are_skipped_and_logged_never_fatal() {
    let text = format!(
        "2026-12-16T23:02:54Z release rev=abe5 astrolabe-relay={H1} astrolabe-ctl={H2} astrolabe-hook={H3}\n\
         garbage\n\
         2026-12-17T00:00:00Z release astrolabe-relay=nothex\n\
         2026-12-17T00:00:00Z installed actor=app version=9 rev=x relay={H1} ctl={H2} hook={H3} app=- reason=r\n\
         2026-12-17T00:00:00Z sideways actor=app version=0.1.0 rev=x relay={H1} ctl={H2} hook={H3} app=- reason=r\n\
         2026-12-17T01:00:00Z deferred actor=app version=0.2.0 rev=x relay={H4} ctl={H4} hook={H4} app=- reason=live\n\n"
    );
    let mut logged = Vec::new();
    let last = last_installed(&text, &mut |m| logged.push(m)).unwrap();
    assert_eq!(
        last.hashes,
        trio(H1, H2, H3),
        "the deferred line does not change what is installed"
    );
    assert_eq!(logged.len(), 4, "{logged:?}");
    assert!(logged[0].contains("line 2"), "{logged:?}");
}

#[test]
fn version_output_parses_only_the_relay_shape() {
    assert_eq!(
        parse_version_output("astrolabe-relay 0.1.0 (abcdef123456, 1765000000)\n").unwrap(),
        BuildId {
            version: V1,
            rev: "abcdef123456".into(),
            built: T1
        }
    );
    assert_eq!(
        parse_version_output("astrolabe-relay 1.20.3 (unknown, 0)").unwrap(),
        BuildId {
            version: Version(1, 20, 3),
            rev: "unknown".into(),
            built: 0
        }
    );
    for bad in [
        "",
        "astrolabe-relay 0.1.0 (abcdef123456)",
        "astrolabe-relay 0.1.0 (abcdef123456, )",
        "astrolabe-relay 0.1.0 (abcdef123456, -1)",
        "astrolabe-relay 0.1.0 (abcdef123456,1765000000)",
        "astrolabe-relay 0.1.0 (abcdef123456, 17650x0000)",
        "astrolabe-relay 0.1 (abcdef123456)",
        "astrolabe-relay 0.1.0",
        "astrolabe-ctl 0.1.0 (abcdef123456)",
        "astrolabe-relay 0.1.0 (xyz)",
        "astrolabe-relay 0.1.0 (abcdef123456)\nmore",
        "astrolabe-relay -1.0.0 (abcdef123456)",
    ] {
        assert!(parse_version_output(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn utc_stamps() {
    assert_eq!(utc_stamp(0), "1970-01-01T00:00:00Z");
    assert_eq!(utc_stamp(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(utc_stamp(1798761599), "2026-12-31T23:59:59Z");
}

/// The release check (`scripts/fork/verify-helpers`) and this installer pin the same text.
#[test]
fn the_requirement_is_the_one_verify_helpers_checks() {
    let _io = crate::install::tests::io_serial();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/fork/verify-helpers");
    let text = fs::read_to_string(&script).unwrap_or_else(|e| panic!("{}: {e}", script.display()));
    let team = text
        .lines()
        .find_map(|l| l.strip_prefix("team="))
        .expect("team= line");
    assert_eq!(team, TEAM);
    let line = text
        .lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("requirement=\""))
        .expect("requirement= line");
    let shell = line
        .strip_suffix('"')
        .expect("closing quote")
        .replace("\\\"", "\"");
    for name in HELPERS {
        let from_script = shell.replace("$team", TEAM).replace("$name", name);
        assert_eq!(requirement(name), from_script, "{name}");
    }
}

// ---- the wrapper, in a scratch home --------------------------------------------------------

static N: AtomicUsize = AtomicUsize::new(0);

/// A short scratch home under /tmp, so operator.sock stays under the socket path limit.
pub(crate) fn home() -> PathBuf {
    let dir = PathBuf::from(format!(
        "/tmp/acl-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a bundled trio whose bytes carry `tag`; returns the paths.
pub(crate) fn bundle(home: &Path, tag: &str) -> Paths {
    let p = Paths::for_tests(home);
    fs::create_dir_all(&p.helpers).unwrap();
    for name in HELPERS {
        fs::write(p.helpers.join(name), format!("#!/bin/sh\n# {name} {tag}\n")).unwrap();
        fs::set_permissions(p.helpers.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    p
}

/// Installs an "old" trio and a release record line for it.
pub(crate) fn installed_old(p: &Paths, record: &str) {
    fs::create_dir_all(&p.bin).unwrap();
    let mut hashes: Trio = Default::default();
    for (i, name) in HELPERS.iter().enumerate() {
        fs::write(p.bin.join(name), format!("old {name}\n")).unwrap();
        hashes[i] = Some(hash_file(&p.bin.join(name)).unwrap());
    }
    fs::create_dir_all(&p.state).unwrap();
    let line = match record {
        "release" => format!(
            "2026-12-17T03:05:40Z release rev=269bb486702df5ff1f4bb6b23c1ffb021f3f743f astrolabe-relay={} astrolabe-ctl={} astrolabe-hook={}\n",
            hashes[0].as_ref().unwrap(),
            hashes[1].as_ref().unwrap(),
            hashes[2].as_ref().unwrap()
        ),
        "install.sh" => format!(
            "2026-12-01T10:00:00Z install rev=unknown astrolabe-relay={} astrolabe-ctl={}\n",
            hashes[0].as_ref().unwrap(),
            hashes[1].as_ref().unwrap()
        ),
        other => panic!("{other}"),
    };
    fs::write(p.record_file(), line).unwrap();
}

pub(crate) fn bin_bytes(p: &Paths) -> Vec<Option<Vec<u8>>> {
    HELPERS
        .iter()
        .flat_map(|n| {
            [
                fs::read(p.bin.join(n)).ok(),
                fs::read(sibling(&p.bin, n, ".prev")).ok(),
            ]
        })
        .collect()
}

pub(crate) fn record_lines(p: &Paths) -> Vec<String> {
    fs::read_to_string(p.record_file())
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

pub(crate) struct Accept;
impl Verifier for Accept {
    fn verify(&self, _: &Path, _: &str) -> Result<(), VerifyError> {
        Ok(())
    }
}

/// Refuses every staged `.next` (an ad hoc signature), accepts the bundled source.
struct RefuseStaged;
impl Verifier for RefuseStaged {
    fn verify(&self, file: &Path, name: &str) -> Result<(), VerifyError> {
        if file.to_string_lossy().ends_with(".next") {
            Err(VerifyError::Refused(format!(
                "{name}: code object is not signed by Developer ID (ad hoc)"
            )))
        } else {
            Ok(())
        }
    }
}

pub(crate) fn v02(_: &Path) -> Result<String, String> {
    Ok("astrolabe-relay 0.2.0 (abcdef123456, 1765000000)\n".into())
}

fn run(p: &Paths, verifier: &dyn Verifier, mode: Mode) -> Outcome {
    let inst = Installer {
        paths: p.clone(),
        verifier,
        version_of: &v02,
    };
    install_relay(&inst, mode)
}

const CLI: Mode = Mode {
    actor: Actor::Cli,
    force_dev: false,
    stop_idle: false,
};

#[test]
fn installs_over_an_old_release_keeps_prev_and_then_is_unchanged() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    assert_eq!(run(&p, &Accept, CLI), Outcome::Installed);
    for name in HELPERS {
        assert_eq!(
            fs::read(p.bin.join(name)).unwrap(),
            fs::read(p.helpers.join(name)).unwrap(),
            "{name}"
        );
        assert_eq!(
            fs::read_to_string(sibling(&p.bin, name, ".prev")).unwrap(),
            format!("old {name}\n")
        );
        assert!(!exists_no_follow(&sibling(&p.bin, name, ".next")));
    }
    let last = record_lines(&p).pop().unwrap();
    assert!(
        last.contains(" installed actor=cli version=0.2.0 rev=abcdef123456 "),
        "{last}"
    );
    assert_eq!(
        run(&p, &Accept, CLI),
        Outcome::Unchanged("installed trio is the bundled trio".into())
    );
    assert!(
        record_lines(&p)
            .pop()
            .unwrap()
            .contains(" unchanged actor=cli ")
    );
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn installs_into_an_empty_home() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    assert_eq!(
        run(
            &p,
            &Accept,
            Mode {
                actor: Actor::App,
                ..CLI
            }
        ),
        Outcome::Installed
    );
    assert_eq!(
        fs::read(p.bin.join("astrolabe-hook")).unwrap(),
        fs::read(p.helpers.join("astrolabe-hook")).unwrap()
    );
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn an_ad_hoc_helper_is_refused_and_the_installed_trio_is_byte_identical() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let before = bin_bytes(&p);
    let got = run(&p, &RefuseStaged, CLI);
    assert!(
        matches!(&got, Outcome::Refused(m) if m.contains("step=verify") && m.contains("helper=astrolabe-relay")),
        "{got:?}"
    );
    assert_eq!(got.exit_code(), 4);
    assert_eq!(bin_bytes(&p), before);
    for name in HELPERS {
        assert!(
            !exists_no_follow(&sibling(&p.bin, name, ".next")),
            "{name}.next left behind"
        );
    }
    assert!(
        record_lines(&p)
            .pop()
            .unwrap()
            .contains(" refused actor=cli ")
    );
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn a_pre_existing_next_symlink_is_refused_and_its_target_untouched() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let victim = h.join("victim");
    fs::write(&victim, "keep me").unwrap();
    symlink(&victim, sibling(&p.bin, "astrolabe-ctl", ".next")).unwrap();
    let before = bin_bytes(&p);
    let got = run(&p, &Accept, CLI);
    assert!(matches!(got, Outcome::Refused(_)), "{got:?}");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep me");
    assert_eq!(bin_bytes(&p), before);
    assert!(
        fs::symlink_metadata(sibling(&p.bin, "astrolabe-ctl", ".next"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn a_held_install_lock_defers() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let _held = open_state_file(&p, "install.lock", false)
        .and_then(try_flock)
        .unwrap()
        .unwrap();
    let before = bin_bytes(&p);
    let got = run(&p, &Accept, CLI);
    assert_eq!(
        got,
        Outcome::Deferred("lock taken: another install is running".into())
    );
    assert_eq!(got.exit_code(), 3);
    assert_eq!(bin_bytes(&p), before);
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn hold_marker_defers_until_release_hold() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    fs::write(p.hold_marker(), "x").unwrap();
    assert!(matches!(run(&p, &Accept, CLI), Outcome::Deferred(m) if m.starts_with("held")));
    assert_eq!(release_hold(&p, Actor::Cli).exit_code(), 0);
    assert!(!exists_no_follow(&p.hold_marker()));
    assert_eq!(run(&p, &Accept, CLI), Outcome::Installed);
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn a_dev_build_is_kept_unless_forced() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "install.sh");
    let before = bin_bytes(&p);
    assert!(matches!(run(&p, &Accept, CLI), Outcome::Deferred(m) if m.starts_with("dev build")));
    assert_eq!(bin_bytes(&p), before);
    assert_eq!(
        run(
            &p,
            &Accept,
            Mode {
                force_dev: true,
                ..CLI
            }
        ),
        Outcome::Installed
    );
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn an_unreadable_bundled_version_is_an_error_and_keeps_the_trio() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let before = bin_bytes(&p);
    let garbled = |_: &Path| Ok::<_, String>("astrolabe-relay something\n".into());
    let inst = Installer {
        paths: p.clone(),
        verifier: &Accept,
        version_of: &garbled,
    };
    let got = install_relay(&inst, CLI);
    assert!(
        matches!(&got, Outcome::Error(m) if m.contains("bundled relay version")),
        "{got:?}"
    );
    assert_eq!(got.exit_code(), 1);
    assert_eq!(bin_bytes(&p), before);
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn no_app_is_unchanged() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = Paths::for_tests(&h);
    let got = run(&p, &Accept, CLI);
    assert!(
        matches!(&got, Outcome::Unchanged(m) if m.contains("no Astrolabe.app")),
        "{got:?}"
    );
    assert_eq!(record_lines(&p).len(), 1);
    fs::remove_dir_all(h).unwrap();
}

/// A stand-in relay on operator.sock. It answers `status` with `live` sessions and, when
/// `features` is not empty, that `features` list (an older relay sends none). `stop_if_idle`
/// is refused `not_idle` with `refuse_not_idle` sessions when set, else it stops. Every op it
/// was sent is recorded.
pub(crate) fn fake_relay_with(
    p: &Paths,
    live: u32,
    features: &'static [&'static str],
    refuse_not_idle: Option<u32>,
) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    fs::create_dir_all(&p.state).unwrap();
    let sock = p.state.join("operator.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = ops.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { return };
            let mut line = String::new();
            if BufReader::new(&conn).read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let req: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
            let op = req["op"].as_str().unwrap_or_default().to_string();
            seen.lock().unwrap().push(op.clone());
            let (answer, stops) = match op.as_str() {
                "status" => {
                    let mut data =
                        serde_json::json!({ "liveSessions": live, "pendingApprovals": 0 });
                    if !features.is_empty() {
                        data["features"] = serde_json::json!(features);
                    }
                    (serde_json::json!({ "ok": true, "data": data }), false)
                }
                "stop_if_idle" if refuse_not_idle.is_some() => (
                    serde_json::json!({
                        "ok": false,
                        "error": "stop_if_idle: not idle",
                        "code": "not_idle",
                        "data": { "liveSessions": refuse_not_idle, "pendingApprovals": 0 }
                    }),
                    false,
                ),
                "stop" | "stop_if_idle" => (
                    serde_json::json!({ "ok": true, "data": { "stopping": true, "killedSessions": 0 } }),
                    true,
                ),
                _ => (
                    serde_json::json!({ "ok": false, "error": "unknown op" }),
                    false,
                ),
            };
            let _ = (&conn).write_all(format!("{answer}\n").as_bytes());
            if stops {
                // A stopping relay removes its socket and exits.
                let _ = fs::remove_file(&sock);
                return;
            }
        }
    });
    ops
}

/// A current relay (it advertises `stop_if_idle`); returns the ops it was sent.
fn fake_relay(p: &Paths, live: u32) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    fake_relay_with(p, live, &["error_hints", "stop_if_idle"], None)
}

/// Whether anything asked the fake relay to stop. Read straight from its op list, which it
/// fills before it answers, so the answer the installer waited for is already in it. (A
/// polling thread here once lost the race on a slow CI runner.)
fn asked_to_stop(ops: &std::sync::Mutex<Vec<String>>) -> bool {
    ops.lock().unwrap().iter().any(|o| o.starts_with("stop"))
}

const UPGRADE: Mode = Mode {
    actor: Actor::StackUpgrade,
    stop_idle: true,
    force_dev: false,
};

fn report(p: &Paths, verifier: &dyn Verifier, mode: Mode) -> Report {
    let inst = Installer {
        paths: p.clone(),
        verifier,
        version_of: &v02,
    };
    install_relay_report(&inst, mode)
}

/// An idle relay that does not list `stop_if_idle` would ignore it or stop every session
/// with `stop`, so it gets neither: the install waits for its own idle exit.
#[test]
fn an_idle_relay_without_stop_if_idle_is_never_sent_a_stop() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let ops = fake_relay_with(&p, 0, &[], None);
    let before = bin_bytes(&p);
    let got = report(&p, &Accept, UPGRADE);
    assert_eq!(got.outcome, Outcome::Deferred(CANNOT_STOP_SAFELY.into()));
    assert_eq!(got.outcome.exit_code(), 3);
    assert_eq!(
        *ops.lock().unwrap(),
        vec!["status", "status"],
        "only status was sent"
    );
    assert_eq!(bin_bytes(&p), before);
    fs::remove_dir_all(h).unwrap();
}

/// A session that starts between the idle status and the stop: the relay refuses
/// `stop_if_idle` `not_idle`, and the install defers with the relay's count.
#[test]
fn a_not_idle_refusal_defers_with_the_count_and_installs_nothing() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let ops = fake_relay_with(&p, 0, &["stop_if_idle"], Some(1));
    let before = bin_bytes(&p);
    let got = report(&p, &Accept, UPGRADE);
    assert!(
        matches!(&got.outcome, Outcome::Deferred(m) if m.contains("1 live session")),
        "{got:?}"
    );
    assert_eq!(got.live_sessions, Some(1));
    assert!(
        !ops.lock().unwrap().iter().any(|o| o == "stop"),
        "a plain stop was sent"
    );
    assert_eq!(bin_bytes(&p), before);
    assert!(record_lines(&p).last().unwrap().contains(" deferred "));
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn a_relay_with_live_sessions_is_never_stopped_or_replaced() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let stopped = fake_relay(&p, 2);
    let before = bin_bytes(&p);
    let got = run(
        &p,
        &Accept,
        Mode {
            actor: Actor::StackUpgrade,
            stop_idle: true,
            force_dev: false,
        },
    );
    assert!(
        matches!(&got, Outcome::Deferred(m) if m.contains("2 live session")),
        "{got:?}"
    );
    assert!(
        !asked_to_stop(&stopped),
        "a stop was sent to a relay with live sessions"
    );
    assert_eq!(bin_bytes(&p), before);
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn an_idle_relay_defers_without_stop_idle() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let stopped = fake_relay(&p, 0);
    let got = run(
        &p,
        &Accept,
        Mode {
            actor: Actor::App,
            ..CLI
        },
    );
    assert!(
        matches!(&got, Outcome::Deferred(m) if m.starts_with("relay running, idle")),
        "{got:?}"
    );
    assert!(!asked_to_stop(&stopped));
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn an_idle_relay_is_stopped_then_installed_with_stop_idle() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let stopped = fake_relay(&p, 0);
    let got = run(
        &p,
        &Accept,
        Mode {
            actor: Actor::StackUpgrade,
            stop_idle: true,
            force_dev: false,
        },
    );
    assert_eq!(got, Outcome::Installed);
    assert!(
        asked_to_stop(&stopped),
        "the idle relay was not asked to stop"
    );
    fs::remove_dir_all(h).unwrap();
}

/// A rollback shares `Outcome::Installed` with an install, so it needs its own words.
#[test]
fn a_rollback_says_it_rolled_back_and_that_installs_are_held() {
    assert_eq!(
        rollback_line(&Outcome::Installed),
        "rollback: rolled back to the previous relay; installs are held until `astrolabe-ctl stack release-hold`"
    );
    // Every other outcome prints as before.
    assert_eq!(
        rollback_line(&Outcome::Deferred("a relay is running".into())),
        "deferred: a relay is running"
    );
    assert_eq!(Outcome::Installed.exit_code(), 0);
}

#[test]
fn rollback_carries_the_restored_trios_version_and_build_time() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v1");
    assert_eq!(run(&p, &Accept, CLI), Outcome::Installed);
    let first = parse_record_line(&record_lines(&p).pop().unwrap())
        .unwrap()
        .unwrap();
    bundle(&h, "v2");
    assert_eq!(run(&p, &Accept, CLI), Outcome::Installed);
    assert_eq!(rollback(&p, Actor::Cli), Outcome::Installed);
    let last = record_lines(&p).pop().unwrap();
    let rolled = parse_record_line(&last).unwrap().unwrap();
    assert_eq!(rolled.hashes, first.hashes, "{last}");
    // Without these, the downgrade check is skipped once the hold is released.
    assert!(
        first.version.is_some() && first.built.is_some(),
        "{first:?}"
    );
    assert_eq!(rolled.version, first.version, "{last}");
    assert_eq!(rolled.built, first.built, "{last}");
    assert_eq!(rolled.rev, first.rev, "{last}");
    assert_eq!(
        record_for_trio(&read_record_text(&p).unwrap(), &first.hashes).map(|r| r.hashes),
        Some(first.hashes.clone()),
    );
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn rollback_restores_all_three_and_holds() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    assert_eq!(run(&p, &Accept, CLI), Outcome::Installed);
    assert_eq!(rollback(&p, Actor::Cli), Outcome::Installed);
    for name in HELPERS {
        assert_eq!(
            fs::read_to_string(p.bin.join(name)).unwrap(),
            format!("old {name}\n"),
            "{name}"
        );
    }
    assert!(exists_no_follow(&p.hold_marker()));
    let last = record_lines(&p).pop().unwrap();
    assert!(last.contains(" rollback actor=cli "), "{last}");
    // The rolled-back trio is what the record now describes, and the hold keeps it.
    let again = run(&p, &Accept, CLI);
    assert!(
        matches!(&again, Outcome::Deferred(m) if m.starts_with("held")),
        "{again:?}"
    );
    fs::remove_dir_all(h).unwrap();
}

/// A hold marker that cannot be written stops the rollback before the swap: the installed trio
/// stays as it was, so no rolled-back trio is ever left unheld.
#[test]
fn rollback_writes_the_hold_before_the_swap() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    assert_eq!(run(&p, &Accept, CLI), Outcome::Installed);
    let before = bin_bytes(&p);
    // Every file rollback opens already exists, so only creating install-hold fails.
    for name in ["install.lock", "relay.lock"] {
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p.state.join(name))
            .unwrap();
    }
    fs::set_permissions(&p.state, fs::Permissions::from_mode(0o500)).unwrap();
    let got = rollback(&p, Actor::Cli);
    fs::set_permissions(&p.state, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(&got, Outcome::Error(m) if m.contains("hold marker")),
        "{got:?}"
    );
    assert_eq!(bin_bytes(&p), before, "the trio was swapped with no hold");
    assert!(!exists_no_follow(&p.hold_marker()));
    for name in HELPERS {
        assert!(!exists_no_follow(&sibling(&p.bin, name, ".next")), "{name}");
    }
    // With the directory writable again, the rollback goes through and holds.
    assert_eq!(rollback(&p, Actor::Cli), Outcome::Installed);
    assert!(exists_no_follow(&p.hold_marker()));
    fs::remove_dir_all(h).unwrap();
}

/// The real `codesign` refuses an ad hoc signed file against the Developer ID requirement.
#[test]
fn real_codesign_refuses_an_ad_hoc_signature() {
    let _io = crate::install::tests::io_serial();
    if !Path::new(CODESIGN).exists() {
        eprintln!("skipped: {CODESIGN} is absent on this machine (not macOS)");
        return;
    }
    let h = home();
    let f = h.join("astrolabe-relay");
    fs::copy("/usr/bin/true", &f).unwrap();
    let signed = Command::new(CODESIGN)
        .args(["--force", "--sign", "-"])
        .arg(&f)
        .output()
        .unwrap();
    assert!(
        signed.status.success(),
        "ad hoc signing failed: {}",
        String::from_utf8_lossy(&signed.stderr)
    );
    // Positive control: the ad hoc signature itself is valid, so only the requirement refuses it.
    let plain = Command::new(CODESIGN)
        .args(["--verify", "--strict"])
        .arg(&f)
        .output()
        .unwrap();
    assert!(
        plain.status.success(),
        "{}",
        String::from_utf8_lossy(&plain.stderr)
    );
    match Codesign.verify(&f, "astrolabe-relay") {
        Err(VerifyError::Refused(m)) => assert!(m.contains(TEAM), "{m}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    fs::remove_dir_all(h).unwrap();
}
