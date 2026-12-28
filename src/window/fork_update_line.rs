//! FORK(update-line): after an app update, a layout can say "Updated to X" as a
//! quiet line in its sidebar instead of the frame's floating pill. The layout
//! option `update_line` (a switch, off when missing) turns the pill's
//! "Updated to" state off, and (CAM-2829, below) its waiting-update state. The
//! window publishes the version just updated to as the shared value
//! [`SHARED_KEY`] (`{"version": "..."}`, or null), which the sidebar mod draws
//! and clears when its "What's new" is clicked.
//!
//! CAM-2829 adds the build that waits and the build that runs. While a
//! downloaded app update waits for the app to quit, [`READY_KEY`] is
//! `{"version": "..."}` (else null) and the line says "Astrolabe build 124 is
//! ready · Quit to update" (a fork build named as What's new names it), whose click runs `app.update` (the pill's Restart); with the
//! line in the layout the pill drops its "is ready" state and Restart, keeping
//! only a herdr-core offer. [`BUILD_KEY`] is `{"version", "sha", "latest"}`,
//! which the foot's Settings tooltip reads ("Astrolabe build 124 · a1b2c3d ·
//! latest").
//!
//! `src/window.rs` carries six seams: the `mod` line, the publish at window
//! open, the pill's "Updated to" check, and in `poll` the pill's label and the
//! state publish, and in the pill the waiting version.

use super::*;

/// The layout option's key.
const OPTION: &str = "update_line";

/// The shared value the sidebar reads.
pub(super) const SHARED_KEY: &str = "fork.updated";

/// The shared value for a window that did (`Some(version)`) or did not update
/// this launch.
pub(super) fn updated_value(version: Option<&str>) -> Value {
    version.map_or(Value::Null, |v| json!({ "version": v }))
}

/// The shared value for a downloaded build waiting for the app to quit.
pub(super) const READY_KEY: &str = "fork.update_ready";

/// The shared value naming the running build.
pub(super) const BUILD_KEY: &str = "fork.build";

/// The shared value for a build that is (`Some(version)`) or isn't waiting.
pub(super) fn ready_value(version: Option<&str>) -> Value {
    version.map_or(Value::Null, |v| json!({ "version": v }))
}

/// The commit this build was made from, cut to 7 characters: `ASTROLABE_BUILD_SHA`
/// or CI's `GITHUB_SHA` at compile time, if either is a hex commit id. None for
/// a build from source that set neither.
pub(super) fn short_sha(sha: Option<&str>) -> Option<String> {
    let sha = sha?.trim();
    (sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then(|| sha[..7].to_ascii_lowercase())
}

fn build_sha() -> Option<String> {
    short_sha(option_env!("ASTROLABE_BUILD_SHA").or(option_env!("GITHUB_SHA")))
}

/// The running build, from `crate::update::status()`: its version, commit and
/// whether it is the latest. Latest only when this app checks for updates, the
/// update mode isn't Off (an old check would go stale), its last check worked,
/// and nothing newer is offered, downloading or waiting; a build that can't know
/// says nothing either way.
pub(super) fn build_value(status: &Value, sha: Option<String>) -> Value {
    let app = &status["app"];
    let none = |key: &str| app[key].is_null();
    let latest = app["updates"] == json!(true)
        && status["mode"] != json!("off")
        && !status["checked"].is_null()
        && status["check_failed"] != json!(true)
        && none("ready")
        && none("available")
        && app["downloading"] != json!(true);
    json!({ "version": app["version"].as_str().unwrap_or(env!("CARGO_PKG_VERSION")), "sha": sha, "latest": latest })
}

/// Publishes the waiting build and the running one. Cheap when nothing moved:
/// a shared value set to what it holds wakes no mod.
pub(super) fn publish_state() {
    mods::set_shared(READY_KEY.to_owned(), ready_value(crate::update::ready().as_deref()));
    mods::set_shared(BUILD_KEY.to_owned(), build_value(&crate::update::status(), build_sha()));
}

/// The pill's words with the app's waiting build left out: upstream's
/// `update_label` for a herdr-core offer alone, or nothing.
pub(super) fn label_without_app(core: Option<&str>) -> Option<String> {
    core.map(|c| format!("herdr-core {c} is available"))
}

/// The pill's label, given upstream's: while an app update waits (`app_ready`)
/// and the layout draws the line, the line says it, so the pill keeps only a
/// herdr-core offer (`core`, read only then). Otherwise upstream's, unchanged.
pub(super) fn pill_label(line_in_layout: bool, app_ready: bool, label: Option<String>, core: impl FnOnce() -> Option<String>) -> Option<String> {
    if line_in_layout && app_ready { core() } else { label }
}

/// The waiting version the pill offers Restart for, given upstream's: none
/// while the layout's line offers Quit to update, else upstream's, unchanged.
pub(super) fn pill_ready(line_in_layout: bool, version: Option<String>) -> Option<String> {
    version.filter(|_| !line_in_layout)
}

/// Set once the first window of this launch has published.
static PUBLISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Publishes whether this launch followed an app update, once a launch: a later
/// window must not bring back a line the person already cleared. A stale value
/// from an earlier launch is cleared, since shared values outlive the app.
pub(super) fn publish(updated: bool) {
    if !PUBLISHED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        mods::set_shared(SHARED_KEY.to_owned(), updated_value(updated.then_some(env!("CARGO_PKG_VERSION"))));
    }
    // A waiting build or a version from an earlier launch is stale until the first poll.
    publish_state();
}

/// Whether the pill may say "Updated to": not while the layout draws the line,
/// nor once the line's What's new cleared it (so a layout switch can't bring the
/// pill back for an update already seen).
pub(super) fn pill_says_updated(line_in_layout: bool, shared_value: Option<&Value>) -> bool {
    !line_in_layout && shared_value.is_some_and(|v| !v.is_null())
}

impl AppWindow {
    /// The pill's "Updated to" state, given upstream's own `success`: off when the
    /// layout draws the line, or once the line was cleared.
    pub(super) fn update_pill_success(&self, success: bool) -> bool {
        success && pill_says_updated(self.update_line_in_layout(), mods::shared(SHARED_KEY).as_ref())
    }

    /// The pill's label, given upstream's: while an app update waits and the
    /// layout draws the line, the line says it, so the pill keeps only a
    /// herdr-core offer.
    pub(super) fn update_pill_label(&self, label: Option<String>) -> Option<String> {
        pill_label(self.update_line_in_layout(), crate::update::ready().is_some(), label, || {
            let core = crate::update::core();
            label_without_app(core.ready.as_deref().filter(|_| !core.updating && core.managed.is_none()))
        })
    }

    /// The waiting version the pill offers Restart for, given upstream's: none
    /// while the layout's line offers Quit to update.
    pub(super) fn update_pill_ready(&self, version: Option<String>) -> Option<String> {
        pill_ready(self.update_line_in_layout(), version)
    }

    /// Whether the layout draws "Updated to" itself.
    fn update_line_in_layout(&self) -> bool {
        let options = self.chrome.resolve_options(self.person.layouts.get(&self.layout_name).unwrap_or(&Value::Null));
        options.get(OPTION).and_then(Value::as_bool) == Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{build_value, label_without_app, pill_label, pill_ready, pill_says_updated, ready_value, short_sha, updated_value};
    use serde_json::{Value, json};

    /// `crate::update::status()`'s shape, with the parts `build_value` reads.
    fn status(app: Value, checked: Value, failed: bool) -> Value {
        json!({ "app": app, "mode": "notify", "checked": checked, "check_failed": failed })
    }

    fn app(ready: Value, available: Value, downloading: bool, updates: bool) -> Value {
        json!({ "version": "0.1.21", "ready": ready, "available": available, "downloading": downloading, "updates": updates })
    }

    #[test]
    fn the_ready_value_names_the_waiting_version_or_is_null() {
        assert_eq!(ready_value(Some("0.1.22")), json!({ "version": "0.1.22" }));
        assert!(ready_value(None).is_null());
    }

    #[test]
    fn the_short_sha_is_seven_hex_characters_or_none() {
        assert_eq!(short_sha(Some("A1B2C3D4E5F60718293a4b5c6d7e8f9012345678")).as_deref(), Some("a1b2c3d"));
        assert_eq!(short_sha(Some(" a1b2c3d\n")).as_deref(), Some("a1b2c3d"));
        for bad in [None, Some(""), Some("a1b2c3"), Some("not-a-sha-at-all")] {
            assert_eq!(short_sha(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_build_is_latest_only_after_a_good_check_found_nothing_newer() {
        let sha = || Some("a1b2c3d".to_owned());
        let latest = build_value(&status(app(Value::Null, Value::Null, false, true), json!(1_700_000_000), false), sha());
        assert_eq!(latest, json!({ "version": "0.1.21", "sha": "a1b2c3d", "latest": true }));
        let not = |s: Value| build_value(&s, sha())["latest"] == json!(false);
        assert!(not(status(app(json!("0.1.22"), Value::Null, false, true), json!(1), false)), "a build waits");
        assert!(not(status(app(Value::Null, json!("0.1.22"), false, true), json!(1), false)), "one is offered");
        assert!(not(status(app(Value::Null, Value::Null, true, true), json!(1), false)), "one is downloading");
        assert!(not(status(app(Value::Null, Value::Null, false, true), Value::Null, false)), "never checked");
        assert!(not(status(app(Value::Null, Value::Null, false, true), json!(1), true)), "the last check failed");
        assert!(not(status(app(Value::Null, Value::Null, false, false), json!(1), false)), "a build that doesn't update can't know");
        let mut off = status(app(Value::Null, Value::Null, false, true), json!(1), false);
        off["mode"] = json!("off");
        assert!(not(off), "nothing checks any more");
        assert!(build_value(&status(app(Value::Null, Value::Null, false, true), json!(1), false), None)["sha"].is_null());
    }

    #[test]
    fn with_the_switch_off_both_pill_methods_pass_upstreams_value_through() {
        let up = || Some("0.1.22 is ready".to_owned());
        let core = || Some("herdr-core 0.5.0 is available".to_owned());
        for app_ready in [true, false] {
            assert_eq!(pill_label(false, app_ready, up(), core), up(), "app_ready {app_ready}");
            assert_eq!(pill_label(false, app_ready, None, core), None, "app_ready {app_ready}");
        }
        assert_eq!(pill_ready(false, Some("0.1.22".to_owned())).as_deref(), Some("0.1.22"));
        assert_eq!(pill_ready(false, None), None);
    }

    #[test]
    fn with_the_switch_on_the_pill_leaves_a_waiting_build_to_the_line() {
        let up = || Some("0.1.22 is ready".to_owned());
        assert_eq!(pill_label(true, true, up(), || None), None);
        assert_eq!(pill_label(true, true, up(), || Some("herdr-core 0.5.0 is available".to_owned())).as_deref(), Some("herdr-core 0.5.0 is available"));
        assert_eq!(pill_label(true, false, up(), || panic!("core is read only while a build waits")), up(), "no app build waits");
        assert_eq!(pill_ready(true, Some("0.1.22".to_owned())), None);
    }

    #[test]
    fn without_the_app_the_pill_keeps_only_a_core_offer() {
        assert_eq!(label_without_app(Some("0.5.0")).as_deref(), Some("herdr-core 0.5.0 is available"));
        assert_eq!(label_without_app(None), None);
    }

    #[test]
    fn the_shared_value_names_the_version_or_is_null() {
        assert_eq!(updated_value(Some("0.1.21")), serde_json::json!({ "version": "0.1.21" }));
        assert!(updated_value(None).is_null());
    }

    #[test]
    fn the_pill_says_updated_only_without_the_line_and_until_cleared() {
        let set = json!({ "version": "0.1.21" });
        assert!(pill_says_updated(false, Some(&set)));
        assert!(!pill_says_updated(true, Some(&set)), "the layout's sidebar says it");
        assert!(!pill_says_updated(false, Some(&Value::Null)), "cleared by What's new");
        assert!(!pill_says_updated(false, None));
    }
}
