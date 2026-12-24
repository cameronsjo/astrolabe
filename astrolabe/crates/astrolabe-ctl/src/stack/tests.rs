use super::*;
use crate::install::tests::{
    Accept, bin_bytes, bundle, fake_relay_with, home, installed_old, record_lines, v02,
};
use crate::install::{LineTrio, Paths, Version, record_line};
use std::fs;
use std::sync::Mutex;

// ---- fixtures ------------------------------------------------------------------------------
//
// Captured read-only on a Mac with `spctl`, `xattr`, `brew outdated --json=v2` (trimmed to
// one formula and one cask), `hc --version`, `forgectl --version`, `cadence-hooks --version`
// and `curl` of the feed and of a host that does not resolve. Their exit codes, as captured:
// spctl 3 (both), xattr 1, curl failure 6, every other 0. `Herdr --version` was not captured;
// its text below is the shape `src/main.rs` prints.

fn fx(name: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stack")
            .join(name),
    )
    .unwrap()
}

/// A command that printed `text` on stdout only.
fn out(code: i32, text: &str) -> CmdOut {
    CmdOut {
        code: Some(code),
        stdout: text.to_string(),
        stderr: String::new(),
    }
}

/// A command that printed `text` on stderr only, as `spctl`, `xattr` and a failing `curl` do.
fn err(code: i32, text: &str) -> CmdOut {
    CmdOut {
        code: Some(code),
        stdout: String::new(),
        stderr: text.to_string(),
    }
}

fn found(version: &str, spctl: &str) -> Option<ToolFound> {
    Some(ToolFound {
        path: PathBuf::from("/opt/homebrew/bin/tool"),
        version: Ok(out(0, &fx(version))),
        spctl: Ok(err(3, &fx(spctl))),
        xattr: Ok(err(1, &fx("xattr-no-quarantine.txt"))),
    })
}

const H: [&str; 3] = ["a", "b", "c"];

fn files() -> Trio {
    H.map(|c| Some(c.repeat(64)))
}

fn record(outcome: &str, version: Version, stamp: &str, reason: &str) -> String {
    record_of(outcome, version, stamp, reason, files())
}

fn record_of(outcome: &str, version: Version, stamp: &str, reason: &str, hashes: Trio) -> String {
    let trio = LineTrio {
        version: Some(version),
        rev: Some("abcdef123456".into()),
        built: BUILT,
        hashes,
        dev: false,
    };
    record_line(
        stamp,
        outcome,
        Actor::App,
        &trio,
        "0.1.21-fork-000300",
        reason,
    ) + "\n"
}

/// The record of a 0.2.0 install, then a refusal of the bundle `hashes`.
fn refusal_of(hashes: Trio, reason: &str) -> String {
    record("installed", Version(0, 2, 0), "2026-12-16T10:00:00Z", "x")
        + &record_of(
            "refused",
            Version(0, 3, 0),
            "2026-12-16T11:00:00Z",
            reason,
            hashes,
        )
}

/// The installed build's commit time in the fixtures' record lines.
const BUILT: u64 = 1_765_000_000;

fn bundled(v: Version) -> BundledTrio {
    BundledTrio {
        version: v,
        rev: "abcdef123456".into(),
        built: BUILT + 60,
        hashes: H.map(|c| c.repeat(63) + "f"),
    }
}

/// The Mac the plan's Done-check describes: app one build behind, relay current,
/// herdr-core from the app, forgectl not notarized, cadence-hooks current.
fn sjomba() -> ProbeResults {
    ProbeResults {
        app: AppProbe {
            installed: Some(Ok(out(0, "herdr-app 0.1.21-fork-000300\n"))),
            feed: Ok(out(0, &fx("latest.json"))),
        },
        relay: RelayProbe {
            trio: Ok(Survey {
                files: files(),
                bundle: Bundle::SameAsInstalled,
            }),
            bundled: files(),
            record_text: Ok(record(
                "installed",
                Version(0, 2, 0),
                "2026-12-16T10:00:00Z",
                "installed the bundled relay",
            )),
            held: false,
            state: RelayState::NotRunning,
            started_secs: None,
        },
        herdr_core: Some(Ok(out(0, &fx("hc-version.txt")))),
        brew_outdated: Ok(out(0, &fx("brew-outdated.json"))),
        forgectl: ToolProbe {
            name: "forgectl",
            found: found("forgectl-version.txt", "spctl-forgectl.txt"),
        },
        cadence_hooks: ToolProbe {
            name: "cadence-hooks",
            found: found("cadence-hooks-version.txt", "spctl-cadence-hooks.txt"),
        },
    }
}

fn get<'a>(rows: &'a [Row], name: &str) -> &'a Row {
    rows.iter().find(|r| r.name == name).unwrap()
}

// ---- parsers -------------------------------------------------------------------------------

#[test]
fn captured_outputs_parse() {
    assert_eq!(
        parse_spctl(&err(3, &fx("spctl-forgectl.txt"))),
        Ok(Gatekeeper::Unnotarized)
    );
    assert_eq!(
        parse_spctl(&err(3, &fx("spctl-cadence-hooks.txt"))),
        Ok(Gatekeeper::NotAnApp)
    );
    assert_eq!(
        parse_spctl(&out(0, "/x/app: accepted\nsource=Notarized Developer ID\n")),
        Ok(Gatekeeper::Accepted)
    );
    assert!(matches!(
        parse_spctl(&out(3, "/x/tool: rejected\nsource=no usable signature\n")),
        Ok(Gatekeeper::Rejected(_))
    ));
    assert!(parse_spctl(&out(1, "spctl: something new\n")).is_err());
    assert_eq!(
        parse_xattr(&err(1, &fx("xattr-no-quarantine.txt"))),
        Ok(false)
    );
    assert_eq!(parse_xattr(&out(0, "0081;6762a1b2;Safari;\n")), Ok(true));
    assert!(parse_xattr(&out(1, "xattr: [Errno 13] Permission denied\n")).is_err());
    let brew = out(0, &fx("brew-outdated.json"));
    assert_eq!(parse_outdated(&brew, "forgectl"), Ok(None));
    assert_eq!(parse_outdated(&brew, "age"), Ok(Some("1.4.0".into())));
    assert_eq!(
        parse_outdated(&brew, "1password-cli"),
        Ok(Some("2.43.0".into()))
    );
    assert!(parse_outdated(&out(1, "Error: boom"), "forgectl").is_err());
    assert_eq!(
        find_version(&fx("forgectl-version.txt")).as_deref(),
        Some("0.72.0")
    );
    assert_eq!(
        find_version(&fx("cadence-hooks-version.txt")).as_deref(),
        Some("0.143.0")
    );
    assert_eq!(
        find_version(&fx("hc-version.txt")).as_deref(),
        Some("0.1.23")
    );
    assert_eq!(
        parse_feed(&out(0, &fx("latest.json"))).as_deref(),
        Ok("0.1.21-fork-000323")
    );
    let failure = parse_feed(&err(6, &fx("feed-failure.txt"))).unwrap_err();
    assert!(failure.contains("Could not resolve host"), "{failure}");
}

/// brew and Herdr can print a warning on stderr; JSON and versions are read from stdout only.
#[test]
fn a_stderr_warning_does_not_corrupt_json_or_versions() {
    let warn = "Warning: some-tap/some-cask has been deprecated\n";
    let with_warning = |code: i32, stdout: &str| CmdOut {
        code: Some(code),
        stdout: stdout.to_string(),
        stderr: warn.to_string(),
    };
    let brew = with_warning(0, &fx("brew-outdated.json"));
    assert_eq!(parse_outdated(&brew, "forgectl"), Ok(None));
    assert_eq!(parse_outdated(&brew, "age"), Ok(Some("1.4.0".into())));
    let mut p = sjomba();
    p.brew_outdated = Ok(brew);
    p.app.installed = Some(Ok(with_warning(0, "herdr-app 0.1.21-fork-000300\n")));
    p.herdr_core = Some(Ok(with_warning(0, &fx("hc-version.txt"))));
    let rows = rows(&p);
    assert_eq!(get(&rows, "Astrolabe").installed, "0.1.21-fork-000300");
    assert_eq!(get(&rows, "Astrolabe").state, State::UpdateReady);
    assert_eq!(get(&rows, "herdr-core").installed, "0.1.23");
    assert_eq!(get(&rows, "cadence-hooks").state, State::Current);
    assert_eq!(get(&rows, "forgectl").state, State::NotNotarized);
    assert_eq!(status_exit(&rows), 0, "{rows:?}");
    // Error messages still carry stderr.
    let failed = parse_outdated(&with_warning(1, ""), "forgectl").unwrap_err();
    assert!(failed.contains("deprecated"), "{failed}");
}

#[test]
fn times_and_versions() {
    assert_eq!(parse_etime("   05:07\n"), Some(307));
    assert_eq!(parse_etime("01:02:03"), Some(3723));
    assert_eq!(parse_etime("2-01:02:03"), Some(2 * 86_400 + 3723));
    assert_eq!(parse_etime("bogus"), None);
    for secs in [0, 1_765_000_000, 1_797_000_123] {
        assert_eq!(parse_utc_stamp(&install::utc_stamp(secs)), Some(secs));
    }
    assert_eq!(parse_utc_stamp("2026-13-01T00:00:00Z"), None);
    assert!(newer("0.1.21-fork-000323", "0.1.21-fork-000300"));
    assert!(newer("0.2.0", "0.1.21-fork-000323"));
    assert!(!newer("0.1.21-fork-000300", "0.1.21-fork-000300"));
    assert!(!newer("0.1.21-fork-000300", "0.1.21-fork-000323"));
}

/// The feed here is the one the app's updater reads.
#[test]
fn the_feed_is_the_app_updaters() {
    let src = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../src/fork/update.rs"),
    )
    .unwrap();
    assert!(
        src.contains(&format!("\"{FEED_URL}\"")),
        "MANIFEST_URL moved"
    );
}

// ---- rows ----------------------------------------------------------------------------------

/// The plan's Done-check item 1: one row each for Astrolabe, relay, herdr-core, forgectl and
/// cadence-hooks (installed, latest, state), a numbered next step under the table for every
/// row not `current`, exit 0; forgectl reads `not notarized` with the forgectl issue as its
/// next step, and herdr-core reads `managed by app`.
#[test]
fn done_check_item_1() {
    let rows = rows(&sjomba());
    let table = render_table(&rows);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(
        lines[0].split_whitespace().collect::<Vec<_>>(),
        ["name", "installed", "latest", "state"]
    );
    let names = [
        "Astrolabe",
        "relay",
        "herdr-core",
        "forgectl",
        "cadence-hooks",
    ];
    for (i, name) in names.iter().enumerate() {
        let r = &rows[i];
        assert_eq!(r.name, *name);
        let line = lines[i + 1];
        assert!(line.starts_with(name), "{line}");
        assert!(
            line.contains(&r.installed) && line.contains(&r.latest),
            "{line}"
        );
        assert!(line.ends_with(r.state.as_str()), "{line}");
    }
    let not_current: Vec<&Row> = rows.iter().filter(|r| r.state != State::Current).collect();
    let steps_at = lines.iter().position(|l| *l == "Next steps:").unwrap();
    let steps = &lines[steps_at + 1..];
    assert_eq!(steps.len(), not_current.len(), "{table}");
    for (i, r) in not_current.iter().enumerate() {
        assert!(
            steps[i].starts_with(&format!("{}. {}: ", i + 1, r.name)),
            "{table}"
        );
    }
    assert_eq!(status_exit(&rows), 0);
    let forgectl = get(&rows, "forgectl");
    assert_eq!(forgectl.state, State::NotNotarized);
    assert!(
        forgectl
            .next
            .as_deref()
            .unwrap()
            .contains("cameronsjo/forgectl#1658")
    );
    assert_eq!(get(&rows, "herdr-core").state, State::ManagedByApp);
    assert_eq!(get(&rows, "herdr-core").latest, "-");
    assert_eq!(get(&rows, "cadence-hooks").state, State::Current);
    assert_eq!(get(&rows, "relay").state, State::Current);
    assert_eq!(get(&rows, "Astrolabe").state, State::UpdateReady);
    assert!(table.contains("Astrolabe 0.1.21-fork-000323 is ready: use Restart in Astrolabe"));

    let json: serde_json::Value = serde_json::from_str(&render_json(&rows)).unwrap();
    let j = json["rows"].as_array().unwrap();
    assert_eq!(j.len(), 5);
    assert_eq!(j[3]["state"], "not notarized");
    assert_eq!(j[0]["latest"], "0.1.21-fork-000323");
}

/// Each state from fixtures. A row that is not `current` always has a next step, and a
/// failed probe is `unknown`, never `current`.
#[test]
fn rows_per_state() {
    let mut cases: Vec<(&str, State, Row)> = Vec::new();
    let mut add = |label: &'static str, want: State, p: ProbeResults, name: &str| {
        cases.push((label, want, get(&rows(&p), name).clone()));
    };

    let mut p = sjomba();
    p.app.feed = Ok(out(0, r#"{"version":"0.1.21-fork-000300"}"#));
    add("app current", State::Current, p, "Astrolabe");
    add(
        "app update ready",
        State::UpdateReady,
        sjomba(),
        "Astrolabe",
    );
    let mut p = sjomba();
    p.app.installed = None;
    add("app missing", State::Missing, p, "Astrolabe");
    let mut p = sjomba();
    p.app.feed = Ok(err(6, &fx("feed-failure.txt")));
    add("app feed failure", State::Unknown, p, "Astrolabe");
    let mut p = sjomba();
    p.app.feed = Err("curl timed out after 10s".into());
    add("app feed timeout", State::Unknown, p, "Astrolabe");

    let differs = |p: &mut ProbeResults| {
        p.relay.trio = Ok(Survey {
            files: files(),
            bundle: Bundle::Differs(bundled(Version(0, 3, 0))),
        });
        p.relay.bundled = bundled(Version(0, 3, 0)).hashes.map(Some);
    };
    add("relay current", State::Current, sjomba(), "relay");
    let mut p = sjomba();
    differs(&mut p);
    add("relay pending, no relay", State::InstallPending, p, "relay");
    let mut p = sjomba();
    differs(&mut p);
    p.relay.state = RelayState::Running { sessions: Some(2) };
    add(
        "relay pending, live sessions",
        State::InstallPending,
        p,
        "relay",
    );
    let mut p = sjomba();
    p.relay.state = RelayState::Running { sessions: Some(0) };
    p.relay.started_secs = Some(parse_utc_stamp("2026-12-16T09:59:00Z").unwrap());
    add(
        "relay pending, started before install",
        State::InstallPending,
        p,
        "relay",
    );
    let mut p = sjomba();
    differs(&mut p);
    p.relay.held = true;
    add("relay held", State::Held, p, "relay");
    let mut p = sjomba();
    differs(&mut p);
    p.relay.record_text = Ok(refusal_of(
        p.relay.bundled.clone(),
        "helper=astrolabe-ctl step=verify: ad hoc",
    ));
    add("relay install refused", State::InstallRefused, p, "relay");
    let mut p = sjomba();
    p.relay.trio = Err(Outcome::Refused(
        "helper=astrolabe-relay step=verify: ad hoc".into(),
    ));
    add("relay bundle unsigned", State::Unknown, p, "relay");
    let mut p = sjomba();
    p.relay.trio = Err(Outcome::Error("bundled relay version: timed out".into()));
    add("relay bundle unreadable", State::Unknown, p, "relay");
    let mut p = sjomba();
    p.relay.trio = Ok(Survey {
        files: Default::default(),
        bundle: Bundle::Absent("no Astrolabe.app relay".into()),
    });
    add("relay missing", State::Missing, p, "relay");
    let mut p = sjomba();
    p.relay.trio = Ok(Survey {
        files: Default::default(),
        bundle: Bundle::Differs(bundled(Version(0, 3, 0))),
    });
    p.relay.record_text = Ok(String::new());
    add(
        "relay not installed, bundle present",
        State::InstallPending,
        p,
        "relay",
    );
    let mut p = sjomba();
    p.relay.trio = Ok(Survey {
        files: files(),
        bundle: Bundle::Differs(BundledTrio {
            built: BUILT - 60,
            ..bundled(Version(0, 2, 0))
        }),
    });
    add("relay bundle built earlier", State::Held, p, "relay");
    let mut p = sjomba();
    p.relay.trio = Ok(Survey {
        files: files(),
        bundle: Bundle::Differs(BundledTrio {
            built: 0,
            ..bundled(Version(0, 3, 0))
        }),
    });
    add("relay bundle without build time", State::Held, p, "relay");

    let mut p = sjomba();
    p.herdr_core = None;
    add("herdr-core missing", State::Missing, p, "herdr-core");
    let mut p = sjomba();
    p.herdr_core = Some(Err("could not run hc".into()));
    add("herdr-core unreadable", State::Unknown, p, "herdr-core");
    add("herdr-core", State::ManagedByApp, sjomba(), "herdr-core");

    add(
        "forgectl not notarized",
        State::NotNotarized,
        sjomba(),
        "forgectl",
    );
    let mut p = sjomba();
    p.forgectl.found.as_mut().unwrap().xattr = Ok(out(0, "0081;6762a1b2;Safari;\n"));
    add("forgectl quarantined", State::Blocked, p, "forgectl");
    let mut p = sjomba();
    p.forgectl.found.as_mut().unwrap().version = Ok(out(137, ""));
    add("forgectl --version fails", State::Blocked, p, "forgectl");
    let mut p = sjomba();
    p.forgectl.found.as_mut().unwrap().spctl = Ok(out(1, "spctl: a verdict nobody has seen\n"));
    add("forgectl spctl unrecognized", State::Unknown, p, "forgectl");
    let mut p = sjomba();
    p.forgectl.found = None;
    add("forgectl missing", State::Missing, p, "forgectl");
    let mut p = sjomba();
    p.forgectl.found.as_mut().unwrap().spctl =
        Ok(out(0, "/x: accepted\nsource=Notarized Developer ID\n"));
    p.brew_outdated = Ok(out(
        0,
        r#"{"formulae":[],"casks":[{"name":"cameronsjo/tap/forgectl","installed_versions":["0.72.0"],"current_version":"0.73.0"}]}"#,
    ));
    add("forgectl update ready", State::UpdateReady, p, "forgectl");
    add(
        "cadence-hooks current",
        State::Current,
        sjomba(),
        "cadence-hooks",
    );
    let mut p = sjomba();
    p.brew_outdated = Err("brew not found".into());
    add(
        "cadence-hooks brew failed",
        State::Unknown,
        p,
        "cadence-hooks",
    );

    let mut p = sjomba();
    p.brew_outdated = Err("brew not found".into());
    add(
        "forgectl not notarized, brew failed",
        State::Unknown,
        p,
        "forgectl",
    );
    let mut p = sjomba();
    p.brew_outdated = Ok(out(
        0,
        r#"{"formulae":[],"casks":[{"name":"cameronsjo/tap/forgectl","installed_versions":["0.72.0"],"current_version":"0.73.0"}]}"#,
    ));
    let r = rows(&p).remove(3);
    assert_eq!(r.state, State::NotNotarized, "{r:?}");
    assert_eq!(r.latest, "0.73.0", "{r:?}");
    assert!(
        r.next.as_deref().is_some_and(|n| {
            n.starts_with("brew upgrade forgectl; ") && n.contains(FORGECTL_NOTARIZE_ISSUE)
        }),
        "{r:?}"
    );

    for (label, want, r) in &cases {
        assert_eq!(r.state, *want, "{label}: {r:?}");
        if r.state != State::Current {
            assert!(r.next.is_some(), "{label}: no next step");
        }
        if r.state == State::Unknown {
            assert!(r.reason.is_some(), "{label}: unknown without a reason");
        }
    }
    let live = &cases
        .iter()
        .find(|c| c.0 == "relay pending, live sessions")
        .unwrap()
        .2;
    assert!(
        live.reason.as_deref().unwrap().contains("2 live session"),
        "{live:?}"
    );
    let refused = &cases
        .iter()
        .find(|c| c.0 == "relay install refused")
        .unwrap()
        .2;
    assert!(
        refused.reason.as_deref().unwrap().contains("ad hoc"),
        "{refused:?}"
    );
    assert_eq!(
        status_exit(&[cases
            .iter()
            .find(|c| c.1 == State::Unknown)
            .unwrap()
            .2
            .clone()]),
        1
    );
}

// ---- status and upgrade against a scratch home ---------------------------------------------

/// Answers every probe from the fixtures and records what was run.
struct Fixtures {
    calls: Mutex<Vec<String>>,
}

impl Runner for Fixtures {
    fn run(&self, prog: &Path, args: &[&str], _: Duration) -> Result<CmdOut, String> {
        let call = format!("{} {}", prog.display(), args.join(" "));
        self.calls.lock().unwrap().push(call.clone());
        let base = prog.file_name().unwrap().to_string_lossy().into_owned();
        let last = args.last().copied().unwrap_or_default();
        Ok(match base.as_str() {
            "Herdr" => out(0, "herdr-app 0.1.21-fork-000300\n"),
            "curl" => out(0, &fx("latest.json")),
            "hc" => out(0, &fx("hc-version.txt")),
            "brew" => out(0, &fx("brew-outdated.json")),
            "forgectl" => out(0, &fx("forgectl-version.txt")),
            "cadence-hooks" => out(0, &fx("cadence-hooks-version.txt")),
            "spctl" if last.ends_with("forgectl") => err(3, &fx("spctl-forgectl.txt")),
            "spctl" => err(3, &fx("spctl-cadence-hooks.txt")),
            "xattr" => err(1, &fx("xattr-no-quarantine.txt")),
            "ps" => out(0, "   05:00\n"),
            _ => return Err(format!("unexpected command {call}")),
        })
    }
}

/// A search path holding stand-ins for the brew programs and `hc` (only their names matter).
fn tools(home: &Path) -> Vec<PathBuf> {
    let dir = home.join("tools");
    fs::create_dir_all(&dir).unwrap();
    for name in ["hc", "brew", "forgectl", "cadence-hooks"] {
        fs::write(dir.join(name), "").unwrap();
        fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    vec![dir]
}

fn with_ctx<T>(p: &Paths, f: impl FnOnce(&Ctx<'_>) -> T) -> (T, Vec<String>) {
    let runner = Fixtures {
        calls: Mutex::new(Vec::new()),
    };
    let helpers = p.helpers.clone();
    let bin = p.bin.clone();
    // Only the bundled relay's --version may run, never the installed one.
    let version_of = move |path: &Path| {
        assert!(
            !path.starts_with(&bin),
            "ran the installed relay {}",
            path.display()
        );
        assert!(path.starts_with(&helpers), "ran {}", path.display());
        v02(path)
    };
    let home = p.app.parent().unwrap().parent().unwrap().to_path_buf();
    let ctx = Ctx {
        installer: Installer {
            paths: p.clone(),
            verifier: &Accept,
            version_of: &version_of,
        },
        runner: &runner,
        search: tools(&home),
        now: &SystemTime::now,
    };
    let got = f(&ctx);
    (got, runner.calls.into_inner().unwrap())
}

fn state_files(p: &Paths) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(&p.state)
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// With no relay running, `status` and `upgrade --dry-run` create nothing: no state
/// directory, so no `operator.sock`, `relay.lock` or record line.
#[test]
fn status_and_dry_run_with_no_relay_leave_no_operator_sock() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = Paths::for_tests(&h);
    let ((st, code), _) = with_ctx(&p, |ctx| status(ctx, false));
    assert_eq!(code, 0, "{st}");
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, true, false));
    assert!(rep.lines[0].starts_with("dry run"), "{rep:?}");
    assert!(!p.state.join("operator.sock").exists());
    assert!(
        !p.state.exists(),
        "the state directory was created: {:?}",
        state_files(&p)
    );

    // With a bundle and an older installed trio: the dry run says what it would do, and
    // still changes nothing.
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let before = (bin_bytes(&p), record_lines(&p), state_files(&p));
    let ((st, _), calls) = with_ctx(&p, |ctx| status(ctx, false));
    assert!(st.contains("install pending"), "{st}");
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, true, false));
    assert!(
        rep.lines
            .iter()
            .any(|l| l == "relay: would install the bundled relay 0.2.0"),
        "{rep:?}"
    );
    assert!(
        rep.lines
            .contains(&"NEEDS: forgectl is not notarized (cameronsjo/forgectl#1658)".to_string())
    );
    assert_eq!(rep.exit_code(), 3);
    assert_eq!((bin_bytes(&p), record_lines(&p), state_files(&p)), before);
    assert!(!p.state.join("operator.sock").exists());
    assert!(
        !calls.iter().any(|c| c.contains("/.local/bin/")),
        "{calls:?}"
    );
    fs::remove_dir_all(h).unwrap();
}

/// Positive control for the test above: a relay on this state dir's `operator.sock` is
/// found, gets only `status`, and its live sessions show in the row and the NEEDS line.
#[test]
fn status_and_dry_run_read_a_running_relay_with_status_only() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let ops = fake_relay_with(&p, 2, &["stop_if_idle"], None);
    let ((st, _), _) = with_ctx(&p, |ctx| status(ctx, false));
    assert!(st.contains("waits for 2 live session"), "{st}");
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, true, false));
    assert!(
        rep.lines.contains(
            &"NEEDS: relay waits for 2 live sessions; run astrolabe-ctl stack upgrade after"
                .to_string()
        ),
        "{rep:?}"
    );
    assert!(ops.lock().unwrap().iter().all(|o| o == "status"), "{ops:?}");
    fs::remove_dir_all(h).unwrap();
}

#[test]
fn upgrade_defers_for_live_sessions_and_installs_over_an_idle_relay() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let ops = fake_relay_with(&p, 2, &["stop_if_idle"], None);
    let before = bin_bytes(&p);
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, false, false));
    assert_eq!(
        rep.lines,
        [
            "NEEDS: relay waits for 2 live sessions; run astrolabe-ctl stack upgrade after",
            "NEEDS: Astrolabe 0.1.21-fork-000323 is ready: use Restart in Astrolabe",
            "NEEDS: forgectl is not notarized (cameronsjo/forgectl#1658)",
            "cadence-hooks: 0.143.0 runs",
        ]
    );
    assert_eq!(rep.exit_code(), 3);
    assert_eq!(bin_bytes(&p), before);
    assert!(!ops.lock().unwrap().iter().any(|o| o.starts_with("stop")));
    fs::remove_dir_all(&h).unwrap();

    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let ops = fake_relay_with(&p, 0, &["stop_if_idle"], None);
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, false, false));
    assert_eq!(
        rep.lines[0], "relay: installed: installed the bundled relay",
        "{rep:?}"
    );
    assert_eq!(rep.exit_code(), 3, "forgectl still needs notarizing");
    assert!(ops.lock().unwrap().contains(&"stop_if_idle".to_string()));
    assert!(!ops.lock().unwrap().contains(&"stop".to_string()));
    assert!(
        record_lines(&p)
            .last()
            .unwrap()
            .contains(" installed actor=stack-upgrade ")
    );
    fs::remove_dir_all(h).unwrap();
}

/// A hold defers `upgrade`; `upgrade --release-hold` releases it (recorded as
/// `release-hold`) and then installs; `--dry-run --release-hold` only says so.
#[test]
fn upgrade_release_hold_releases_then_installs() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let marker = p.state.join("install-hold");
    fs::write(&marker, "x").unwrap();
    let before = bin_bytes(&p);

    // Held, no flag: deferred, nothing changes.
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, false, false));
    assert!(
        rep.lines[0].starts_with("NEEDS: relay install deferred: held"),
        "{rep:?}"
    );
    assert_eq!(bin_bytes(&p), before);
    assert!(marker.exists());

    // Dry run with the flag: says it would release and install, changes nothing.
    let snapshot = (bin_bytes(&p), record_lines(&p), state_files(&p));
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, true, true));
    assert_eq!(
        rep.lines[..2],
        [
            "dry run: nothing is installed, stopped or recorded",
            "relay: would release the install-hold (as astrolabe-ctl stack release-hold)",
        ],
        "{rep:?}"
    );
    assert!(
        rep.lines
            .contains(&"relay: would install the bundled relay 0.2.0".to_string()),
        "{rep:?}"
    );
    assert_eq!((bin_bytes(&p), record_lines(&p), state_files(&p)), snapshot);
    assert!(marker.exists());

    // The flag: the hold goes, its line is recorded, then the install runs.
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, false, true));
    assert_eq!(
        rep.lines[..2],
        [
            "relay: install-hold released",
            "relay: installed: installed the bundled relay",
        ],
        "{rep:?}"
    );
    assert!(!marker.exists());
    assert_ne!(bin_bytes(&p), before);
    let lines = record_lines(&p);
    let tail = &lines[lines.len() - 3..];
    assert!(
        tail[0].contains(" release-hold actor=stack-upgrade "),
        "{tail:?}"
    );
    assert!(
        tail[1].contains(" started actor=stack-upgrade "),
        "{tail:?}"
    );
    assert!(
        tail[2].contains(" installed actor=stack-upgrade "),
        "{tail:?}"
    );
    fs::remove_dir_all(h).unwrap();
}

/// Today's apps carry no relay, but `~/.local/bin` holds a trio the retired `daily-update` (or
/// this installer) put there: the row names what is installed and is `current`, never `missing`.
#[test]
fn an_installed_relay_with_no_bundled_one_is_current() {
    let legacy = format!(
        "2026-12-17T03:05:40Z release rev=269bb486702df5ff1f4bb6b23c1ffb021f3f743f astrolabe-relay={} astrolabe-ctl={} astrolabe-hook={}\n",
        "a".repeat(64),
        "b".repeat(64),
        "c".repeat(64)
    );
    let no_bundle = || {
        Ok(Survey {
            files: files(),
            bundle: Bundle::Absent("no Astrolabe.app relay at /x".into()),
        })
    };
    for (label, record_text, want) in [
        ("legacy record", legacy, "rev 269bb486702d"),
        (
            "installer record",
            record(
                "installed",
                Version(0, 2, 0),
                "2026-12-16T10:00:00Z",
                "installed the bundled relay",
            ),
            "0.2.0",
        ),
    ] {
        let mut p = sjomba();
        p.relay.trio = no_bundle();
        p.relay.record_text = Ok(record_text);
        let r = relay_row(&p.relay);
        assert_eq!(
            (r.installed.as_str(), r.latest.as_str(), r.state),
            (want, "-", State::Current),
            "{label}: {r:?}"
        );
        assert!(
            r.next
                .as_deref()
                .is_some_and(|n| n.contains("next Astrolabe update carries the relay")),
            "{label}: {r:?}"
        );
    }
    // Nothing installed and no bundle: the only `missing`.
    let mut p = sjomba();
    p.relay.trio = Ok(Survey {
        files: Default::default(),
        bundle: Bundle::Absent("no Astrolabe.app relay at /x".into()),
    });
    assert_eq!(relay_row(&p.relay).state, State::Missing);
}

// ---- cameronsjo/herdr-app#466 --------------------------------------------------------------

/// A recorded refusal belongs to the bundle it refused, and one about a planted file does not
/// send the person to update the app.
#[test]
fn a_refusal_is_shown_only_for_its_own_bundle_and_names_the_right_step() {
    let b = bundled(Version(0, 3, 0));
    let refused_as = |hashes: Trio, reason: &str| {
        let mut p = sjomba();
        p.relay.trio = Ok(Survey {
            files: files(),
            bundle: Bundle::Differs(b.clone()),
        });
        p.relay.bundled = b.hashes.clone().map(Some);
        p.relay.record_text = Ok(refusal_of(hashes, reason));
        relay_row(&p.relay)
    };
    let own = b.hashes.clone().map(Some);
    let r = refused_as(own.clone(), "helper=astrolabe-ctl step=verify: ad hoc");
    assert_eq!(r.state, State::InstallRefused);
    assert!(r.next.unwrap().contains("update Astrolabe.app"));
    let r = refused_as(
        own,
        "helper=astrolabe-ctl step=stage bundled=x installed=y: /h/.local/bin/astrolabe-ctl.next exists and is not a regular file",
    );
    assert_eq!(r.state, State::InstallRefused);
    let next = r.next.unwrap();
    assert!(
        next.contains("remove the .next file") && !next.contains("update Astrolabe.app"),
        "{next}"
    );
    let r = refused_as(files(), "helper=astrolabe-ctl step=verify: ad hoc");
    assert_eq!(r.state, State::InstallPending, "{r:?}");

    // The bundled relay fails its own check now, and was refused before: both, when it is the
    // same bundle; only today's reason when it is another.
    for (hashes, want, reason) in [
        (b.hashes.clone().map(Some), State::InstallRefused, "earlier"),
        (files(), State::Unknown, "today"),
    ] {
        let mut p = sjomba();
        p.relay.trio = Err(Outcome::Refused("today".into()));
        p.relay.bundled = b.hashes.clone().map(Some);
        p.relay.record_text = Ok(refusal_of(hashes, "earlier"));
        let r = relay_row(&p.relay);
        assert_eq!((r.state, r.reason.as_deref()), (want, Some(reason)));
    }
}

#[test]
fn an_unreadable_feed_version_is_unknown_never_current() {
    for bad in [
        "", "-", "soon", "0.1", "0.1.x", "0.1.21-", "v0.1.21", "0.1.21.4",
    ] {
        let mut p = sjomba();
        p.app.feed = Ok(out(0, &serde_json::json!({ "version": bad }).to_string()));
        let r = app_row(&p.app);
        assert_eq!(r.state, State::Unknown, "{bad:?}: {r:?}");
        assert!(r.reason.unwrap().contains("version"), "{bad:?}");
    }
    for good in ["0.1.21", "0.1.21-fork-000300"] {
        let feed = out(0, &serde_json::json!({ "version": good }).to_string());
        assert_eq!(parse_feed(&feed).as_deref(), Ok(good));
    }
}

/// A mix of two releases names itself and its way out, held or not.
#[test]
fn a_mixed_trio_says_so() {
    let b = bundled(Version(0, 3, 0));
    let new = b.hashes.clone().map(Some);
    let mut p = sjomba();
    p.relay.trio = Ok(Survey {
        files: [new[0].clone(), files()[1].clone(), files()[2].clone()],
        bundle: Bundle::Differs(b.clone()),
    });
    p.relay.record_text = Ok(
        record("installed", Version(0, 2, 0), "2026-12-16T10:00:00Z", "x")
            + &record_of(
                "started",
                Version(0, 3, 0),
                "2026-12-16T11:00:00Z",
                "x",
                new,
            ),
    );
    let r = relay_row(&p.relay);
    assert_eq!(
        (r.state, r.installed.as_str()),
        (State::InstallPending, "mixed")
    );
    assert_eq!(r.reason.as_deref(), Some(MIXED));
    p.relay.held = true;
    let r = relay_row(&p.relay);
    assert_eq!((r.state, r.reason.as_deref()), (State::Held, Some(MIXED)));
    assert!(r.next.unwrap().contains("stack rollback again"));
}

/// The dry run refuses and waits where the real run would.
#[test]
fn the_dry_run_sees_a_bad_helper_a_planted_next_and_a_relay_that_cannot_stop() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let dry = |verifier: &dyn install::Verifier| {
        let runner = Fixtures {
            calls: Mutex::new(Vec::new()),
        };
        let ctx = Ctx {
            installer: Installer {
                paths: p.clone(),
                verifier,
                version_of: &v02,
            },
            runner: &runner,
            search: tools(&h),
            now: &SystemTime::now,
        };
        upgrade(&ctx, true, false)
    };
    let before = (bin_bytes(&p), record_lines(&p), state_files(&p));
    // Line 1 says this old record has no version to compare.
    let ok = dry(&Accept);
    assert_eq!(ok.lines[2], "relay: would install the bundled relay 0.2.0");

    struct BadHook;
    impl install::Verifier for BadHook {
        fn verify(&self, _: &Path, name: &str) -> Result<(), install::VerifyError> {
            if name == "astrolabe-hook" {
                return Err(install::VerifyError::Refused("ad hoc".into()));
            }
            Ok(())
        }
    }
    let rep = dry(&BadHook);
    assert!(
        rep.failed && rep.lines[2].starts_with("relay: would be refused: helper=astrolabe-hook"),
        "{rep:?}"
    );

    let planted = p.bin.join("astrolabe-ctl.next");
    std::os::unix::fs::symlink(h.join("victim"), &planted).unwrap();
    let rep = dry(&Accept);
    assert!(
        rep.failed && rep.lines[2].contains("astrolabe-ctl.next exists"),
        "{rep:?}"
    );
    fs::remove_file(planted).unwrap();
    assert_eq!((bin_bytes(&p), record_lines(&p), state_files(&p)), before);

    fake_relay_with(&p, 0, &[], None);
    let rep = dry(&Accept);
    assert_eq!(
        rep.lines[2],
        format!(
            "NEEDS: relay install deferred: {}",
            install::CANNOT_STOP_SAFELY
        )
    );
    fs::remove_dir_all(h).unwrap();
}

/// A slow `ps` must not make the relay look younger than it is: the clock is read first.
#[test]
fn a_slow_ps_does_not_hide_a_pending_restart() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    fs::create_dir_all(&p.state).unwrap();
    // One relay answer that names a pid.
    let listener = std::os::unix::net::UnixListener::bind(p.state.join("operator.sock")).unwrap();
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        for conn in listener.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(&conn).read_line(&mut line).unwrap_or(0) > 0 {
                let _ = (&conn).write_all(
                    b"{\"ok\":true,\"data\":{\"liveSessions\":0,\"pendingApprovals\":0,\"relayPid\":42}}\n",
                );
            }
        }
    });
    let clock = std::sync::atomic::AtomicU64::new(BUILT);
    struct SlowPs<'a>(&'a std::sync::atomic::AtomicU64);
    impl Runner for SlowPs<'_> {
        fn run(&self, _: &Path, _: &[&str], _: Duration) -> Result<CmdOut, String> {
            self.0.fetch_add(4, std::sync::atomic::Ordering::SeqCst);
            Ok(out(0, "05:00\n"))
        }
    }
    let now = || {
        SystemTime::UNIX_EPOCH
            + Duration::from_secs(clock.load(std::sync::atomic::Ordering::SeqCst))
    };
    let ctx = Ctx {
        installer: Installer {
            paths: p.clone(),
            verifier: &Accept,
            version_of: &v02,
        },
        runner: &SlowPs(&clock),
        search: Vec::new(),
        now: &now,
    };
    assert_eq!(probe_relay_row(&ctx).started_secs, Some(BUILT - 300));
    fs::remove_dir_all(h).unwrap();
}

/// `upgrade --release-hold` while another install runs: the hold stays and nothing claims it
/// was released.
#[test]
fn upgrade_does_not_claim_a_release_it_could_not_make() {
    let _io = crate::install::tests::io_serial();
    let h = home();
    let p = bundle(&h, "v2");
    installed_old(&p, "release");
    let marker = p.state.join("install-hold");
    fs::write(&marker, "x").unwrap();
    let lock = fs::File::create(p.state.join("install.lock")).unwrap();
    lock.lock().unwrap();
    let (rep, _) = with_ctx(&p, |ctx| upgrade(ctx, false, true));
    assert_eq!(
        rep.lines[0],
        "NEEDS: relay: the install-hold was not released: lock taken: another install is running"
    );
    assert!(marker.exists());
    assert_eq!(rep.exit_code(), 3);
    fs::remove_dir_all(h).unwrap();
}
