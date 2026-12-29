//! FORK(frame-names): the `frame-` id prefix comes only from the shipped frame
//! folder (CAM-2572). A user mod's id is its folder name, and several readers
//! treat any `frame-` id as one of the app's own mods (key cleanup, the
//! missing-mod check for layouts, overlay windows that outlive a layout,
//! telemetry). `mods::scan` hands the user scan here before it adds the frame
//! folder, so a user folder named `frame-...` is never loaded under that id.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// The prefix `mods::scan` gives the frame folder's mods.
pub const PREFIX: &str = "frame-";

/// Names already logged, so a rescan does not repeat the line.
static LOGGED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Whether a user mod folder's id is reserved for the shipped frame mods.
/// Case-sensitive, as every reader of the prefix is: `Frame-x` is an ordinary
/// user id that nothing treats as the frame's.
pub fn reserved(id: &str) -> bool {
    id.starts_with(PREFIX)
}

/// Drops every user mod whose id starts with `frame-`, logging each once.
pub fn refuse_user_frame_names<T>(found: &mut BTreeMap<String, T>) {
    found.retain(|id, _| {
        if !reserved(id) {
            return true;
        }
        let first = LOGGED.lock().map(|mut seen| seen.insert(id.clone())).unwrap_or(true);
        if first {
            tracing::warn!(
                "mod {id:?} not loaded: the {PREFIX:?} prefix is reserved for the app's own frame mods; rename its folder in mods/ to load it"
            );
        }
        false
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_lowercase_prefix_is_reserved() {
        for id in ["frame-x", "frame-palette", "frame-", "frame-settings"] {
            assert!(reserved(id), "{id}");
        }
        for id in ["frame", "frames", "Frame-x", "my-frame-x", "framex", ""] {
            assert!(!reserved(id), "{id}");
        }
    }

    /// A user folder named `frame-x` is skipped by the scan, with one log line
    /// across rescans; a normal user mod beside it and the shipped frame mods
    /// still load. Runs in a child with its own app home.
    #[test]
    fn the_scan_skips_a_user_frame_folder_and_logs_why() {
        const CHILD: &str = "ASTROLABE_TEST_FRAME_NAMES_SCAN";
        let me = "fork::frame_names::tests::the_scan_skips_a_user_frame_folder_and_logs_why";
        if std::env::var_os(CHILD).is_none() {
            let home = crate::test_tmp().join(format!("herdr-frame-names-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", me, "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .env("HERDR_APP_HOME", &home)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&home);
            let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert!(out.status.success() && log.contains("1 passed"), "{log}");
            let line = "mod \"frame-x\" not loaded: the \"frame-\" prefix is reserved";
            assert_eq!(log.matches(line).count(), 1, "one log line for frame-x across two scans:\n{log}");
            assert!(!log.contains("mod \"my-mod\" not loaded"), "{log}");
            return;
        }
        let _ = tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).try_init();
        let home = crate::mods::app_dir();
        assert!(std::env::var_os("HERDR_APP_HOME").is_some_and(|h| home == std::path::Path::new(&h)), "never the real app home");
        crate::mods::write_workspace().unwrap();
        for name in ["frame-x", "my-mod", "Frame-y"] {
            let dir = crate::mods::mods_dir().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("main.js"), "export default () => null;\n").unwrap();
        }
        let found = crate::mods::scan(&Default::default());
        assert!(!found.contains_key("frame-x"), "a user frame-x folder loaded");
        assert!(found.keys().all(|id| !reserved(id) || found[id].dir.starts_with(crate::mods::frame_dir())), "a frame- id from outside the frame folder");
        assert_eq!(found["my-mod"].dir, crate::mods::mods_dir().join("my-mod"));
        assert_eq!(found["Frame-y"].dir, crate::mods::mods_dir().join("Frame-y"), "only the exact prefix is refused");
        assert_eq!(found["frame-palette"].dir, crate::mods::frame_dir().join("palette"), "the shipped frame mods still load");
        let again = crate::mods::scan(&found);
        assert!(!again.contains_key("frame-x"));
        assert!(again.contains_key("my-mod"));
    }
}
