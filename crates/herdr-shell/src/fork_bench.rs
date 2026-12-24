//! FORK(panel-bench): which mod's script render took how long, for `scripts/fork/panel-bench`.
//! Off until [`start`]; the app's `src/fork/panel_bench.rs` starts it and reads [`take`].

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// One mod's script renders since the last [`take`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Renders {
    pub count: u64,
    pub total_us: u64,
    pub max_us: u64,
}

static ON: AtomicBool = AtomicBool::new(false);
static TOTAL_US: AtomicU64 = AtomicU64::new(0);
static RENDERS: Mutex<BTreeMap<String, Renders>> = Mutex::new(BTreeMap::new());

pub fn start() {
    ON.store(true, Relaxed);
}

/// When a script render starts; nothing while the bench is off.
pub(crate) fn begin() -> Option<Instant> {
    ON.load(Relaxed).then(Instant::now)
}

/// That render ended. `application` is the policy's name for the mod (its props may follow).
pub(crate) fn end(began: Option<Instant>, application: &str) {
    let Some(began) = began else { return };
    let us = began.elapsed().as_micros() as u64;
    TOTAL_US.fetch_add(us, Relaxed);
    let name = application.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).next().unwrap_or_default();
    let mut all = RENDERS.lock().unwrap_or_else(|e| e.into_inner());
    let r = all.entry(name.to_owned()).or_default();
    r.count += 1;
    r.total_us += us;
    r.max_us = r.max_us.max(us);
}

/// Microseconds spent in script renders since the start.
pub fn total_us() -> u64 {
    TOTAL_US.load(Relaxed)
}

/// Each mod's renders since the last call.
pub fn take() -> BTreeMap<String, Renders> {
    std::mem::take(&mut *RENDERS.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_add_up_under_the_mods_name() {
        end(None, "astrolabe-doc");
        assert!(take().is_empty(), "nothing is kept while the bench is off");
        let began = Some(Instant::now());
        end(began, "astrolabe-doc");
        end(began, "astrolabe-doc:{\"file\":\"plan.md\"}");
        let all = take();
        assert_eq!(all.keys().collect::<Vec<_>>(), ["astrolabe-doc"]);
        assert_eq!(all["astrolabe-doc"].count, 2);
        assert!(take().is_empty());
    }
}
