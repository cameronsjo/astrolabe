use crate::adapters::pi_rpc_args;
use astrolabe_protocol::HarnessKind;
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

pub const WARM_IDLE_TTL: Duration = Duration::from_secs(10 * 60);
/// How long a warm `switch_session` may take before the relay gives up and spawns cold.
pub const SWITCH_TIMEOUT: Duration = Duration::from_secs(3);
/// First refill retry delay after a failure; it doubles per consecutive failure.
pub const REFILL_BACKOFF_BASE: Duration = Duration::from_secs(2);
pub const REFILL_BACKOFF_MAX: Duration = Duration::from_secs(5 * 60);

/// Request id of the `switch_session` frame the relay sends to a warm process.
const SWITCH_REQ_ID: &str = "astrolabe_switch";

/// Keeps a warm process's pid in the relay's blocked-pid set while it exists, and removes
/// it when dropped, so a recycled pid never stays blocked. `disarm` hands the pid to the
/// session lifecycle task, which removes it when the session ends.
pub struct PidGuard {
    pid: u32,
    set: Arc<Mutex<HashSet<u32>>>,
    armed: bool,
}

impl PidGuard {
    pub fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PidGuard {
    fn drop(&mut self) {
        if self.armed {
            match self.set.lock() {
                Ok(mut g) => g.remove(&self.pid),
                Err(poisoned) => poisoned.into_inner().remove(&self.pid),
            };
        }
    }
}

pub struct WarmProcess {
    pub harness: HarnessKind,
    pub pid: u32,
    pub cwd: PathBuf,
    pub spawned_at: Instant,
    pub child: Child,
    pub stdin: ChildStdin,
    pub stdout: BufReader<ChildStdout>,
    pub pid_guard: Option<PidGuard>,
}

impl WarmProcess {
    /// Adds this process's pid to `set` (the peers the operator socket refuses to treat as
    /// an approver) from the moment it exists, not only once it serves a session.
    pub fn block_pid(&mut self, set: &Arc<Mutex<HashSet<u32>>>) {
        if self.pid == 0 {
            return;
        }
        match set.lock() {
            Ok(mut g) => g.insert(self.pid),
            Err(poisoned) => poisoned.into_inner().insert(self.pid),
        };
        self.pid_guard = Some(PidGuard {
            pid: self.pid,
            set: Arc::clone(set),
            armed: true,
        });
    }

    /// True when the child has already exited (or its status cannot be read).
    pub fn has_exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Loads `session_path` into this idle `pi --mode rpc` process. `Ok` only when Pi
    /// answers `success: true` and did not cancel the switch; the reason otherwise.
    pub async fn switch_session(
        &mut self,
        session_path: &Path,
        timeout: Duration,
    ) -> Result<(), String> {
        let cmd = pi_switch_session_command(SWITCH_REQ_ID, session_path);
        self.send_json_line(&cmd)
            .await
            .map_err(|e| format!("switch_session write failed: {e}"))?;
        let wait = async {
            loop {
                match self.read_json_line().await {
                    Ok(Some(frame))
                        if frame.get("type").and_then(|v| v.as_str()) == Some("response")
                            && frame.get("id").and_then(|v| v.as_str()) == Some(SWITCH_REQ_ID) =>
                    {
                        return Ok(frame);
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => return Err("warm process closed stdout".to_string()),
                    Err(e) => return Err(format!("switch_session read failed: {e}")),
                }
            }
        };
        let frame = match tokio::time::timeout(timeout, wait).await {
            Ok(res) => res?,
            Err(_) => return Err(format!("switch_session timed out after {} ms", timeout.as_millis())),
        };
        if frame.get("success").and_then(|v| v.as_bool()) != Some(true) {
            let why = frame
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("success was not true");
            return Err(format!("switch_session refused: {why}"));
        }
        if frame.pointer("/data/cancelled").and_then(|v| v.as_bool()) == Some(true) {
            return Err("switch_session cancelled by pi".to_string());
        }
        Ok(())
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.spawned_at) >= WARM_IDLE_TTL
    }

    pub async fn send_json_line(&mut self, value: &serde_json::Value) -> std::io::Result<()> {
        let mut line = serde_json::to_string(value)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await?;
        self.stdin.flush().await
    }

    pub async fn read_json_line(&mut self) -> std::io::Result<Option<serde_json::Value>> {
        let mut line = String::new();
        loop {
            line.clear();
            let n = self.stdout.read_line(&mut line).await?;
            if n == 0 {
                return Ok(None);
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                return Ok(Some(val));
            }
        }
    }

    pub async fn shutdown(mut self) {
        drop(self.stdin);
        let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
        let _ = self.child.kill().await;
    }
}

/// Spawns a warm `pi --mode rpc` process (executable `bin`) ready for `<100 ms`
/// `switch_session`. Dropping it kills it.
pub async fn spawn_warm_pi(bin: &Path, cwd: &Path) -> std::io::Result<WarmProcess> {
    let mut cmd = Command::new(bin);
    cmd.args(pi_rpc_args(None))
        .current_dir(cwd)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let pid = child.id().unwrap_or(0);
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::other("pi stdin unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("pi stdout unavailable"))?;
    Ok(WarmProcess {
        harness: HarnessKind::Pi,
        pid,
        cwd: cwd.to_path_buf(),
        spawned_at: Instant::now(),
        child,
        stdin,
        stdout: BufReader::new(stdout),
        pid_guard: None,
    })
}

/// Retry delay after `failures` consecutive failed refills or switches: none for zero,
/// then `REFILL_BACKOFF_BASE` doubling each time, capped at `REFILL_BACKOFF_MAX`.
pub fn refill_backoff(failures: u32) -> Duration {
    if failures == 0 {
        return Duration::ZERO;
    }
    let shift = (failures - 1).min(16);
    REFILL_BACKOFF_BASE
        .saturating_mul(1u32 << shift)
        .min(REFILL_BACKOFF_MAX)
}

/// At most one idle `pi --mode rpc` process, ready to take over a session. The relay
/// refills it after it is consumed; repeated failures back off instead of respawning in a loop.
#[derive(Default)]
pub struct WarmPool {
    enabled: bool,
    warm: Option<WarmProcess>,
    spawning: bool,
    failures: u32,
    retry_at: Option<Instant>,
}

impl WarmPool {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn is_warm(&self) -> bool {
        self.warm.is_some()
    }

    /// Pid of the idle warm process, if any.
    pub fn warm_pid(&self) -> Option<u32> {
        self.warm.as_ref().map(|w| w.pid)
    }

    /// Working directory of the idle warm process, if any.
    pub fn warm_cwd(&self) -> Option<&Path> {
        self.warm.as_ref().map(|w| w.cwd.as_path())
    }

    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Takes the warm process for a session, or says why there is none. An expired or
    /// exited process is dropped (which kills it) and counts as a miss.
    pub fn take(&mut self, now: Instant) -> Result<WarmProcess, String> {
        if !self.enabled {
            return Err("warm pool disabled".into());
        }
        let Some(mut wp) = self.warm.take() else {
            return Err("warm pool empty".into());
        };
        if wp.is_expired(now) {
            return Err("warm process expired".into());
        }
        if wp.has_exited() {
            self.note_failure(now);
            return Err("warm process had exited".into());
        }
        Ok(wp)
    }

    /// Drops the warm process once it outlives `WARM_IDLE_TTL` or has died, so the next
    /// refill replaces it. A death counts as a failure for backoff.
    pub fn sweep(&mut self, now: Instant) {
        let Some(wp) = self.warm.as_mut() else { return };
        if wp.is_expired(now) {
            self.warm = None;
        } else if wp.has_exited() {
            self.warm = None;
            self.note_failure(now);
        }
    }

    /// True when a refill should start now: enabled, empty, none in flight, and past any backoff.
    pub fn wants_refill(&self, now: Instant) -> bool {
        self.enabled
            && self.warm.is_none()
            && !self.spawning
            && self.retry_at.is_none_or(|t| now >= t)
    }

    pub fn begin_refill(&mut self) {
        self.spawning = true;
    }

    /// Stores a refilled process, or records the failure and its backoff.
    pub fn finish_refill(&mut self, res: std::io::Result<WarmProcess>, now: Instant) {
        self.spawning = false;
        match res {
            Ok(wp) if self.enabled && self.warm.is_none() => {
                self.warm = Some(wp);
            }
            Ok(_) => {}
            Err(e) => {
                crate::relay_log!("[astrolabe-relay] warm pi refill failed: {e}");
                self.note_failure(now);
            }
        }
    }

    /// A switch that worked: the pool is healthy again.
    pub fn note_success(&mut self) {
        self.failures = 0;
        self.retry_at = None;
    }

    /// A failed refill, switch, or dead warm process: delay the next refill.
    pub fn note_failure(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        self.retry_at = Some(now + refill_backoff(self.failures));
    }

    /// Duration until the warm pool next needs attention (`WARM_IDLE_TTL` expiry, `retry_at`
    /// backoff deadline, or `Duration::ZERO` if an immediate refill is wanted). Returns `None`
    /// when disabled or already spawning.
    pub fn next_wake_delay(&self, now: Instant) -> Option<Duration> {
        if !self.enabled || self.spawning {
            return None;
        }
        if let Some(wp) = &self.warm {
            let expires_at = wp.spawned_at + WARM_IDLE_TTL;
            return Some(expires_at.saturating_duration_since(now));
        }
        if let Some(retry_at) = self.retry_at {
            return Some(retry_at.saturating_duration_since(now));
        }
        Some(Duration::ZERO)
    }

    /// Stops refilling and drops the warm process (relay shutdown).
    pub fn close(&mut self) {
        self.enabled = false;
        self.warm = None;
    }
}

pub fn pi_switch_session_command(req_id: &str, session_path: &Path) -> serde_json::Value {
    json!({
        "id": req_id,
        "type": "switch_session",
        "sessionPath": session_path.to_string_lossy(),
    })
}

pub fn claude_initialize_request(req_id: &str) -> serde_json::Value {
    json!({
        "type": "control_request",
        "request_id": req_id,
        "request": { "subtype": "initialize" }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_pi_switch_session_and_claude_initialize_frames() {
        let sw = pi_switch_session_command("sw1", Path::new("/tmp/ses.jsonl"));
        assert_eq!(sw["type"], "switch_session");
        assert_eq!(sw["sessionPath"], "/tmp/ses.jsonl");

        let init = claude_initialize_request("init1");
        assert_eq!(init["type"], "control_request");
        assert_eq!(init["request"]["subtype"], "initialize");
    }

    #[test]
    fn refill_backoff_doubles_and_caps() {
        assert_eq!(refill_backoff(0), Duration::ZERO);
        assert_eq!(refill_backoff(1), Duration::from_secs(2));
        assert_eq!(refill_backoff(2), Duration::from_secs(4));
        assert_eq!(refill_backoff(3), Duration::from_secs(8));
        assert_eq!(refill_backoff(40), REFILL_BACKOFF_MAX);
        assert_eq!(refill_backoff(u32::MAX), REFILL_BACKOFF_MAX);
    }

    #[test]
    fn repeated_failures_delay_the_next_refill_and_success_clears_it() {
        let t0 = Instant::now();
        let mut pool = WarmPool::new(true);
        assert!(pool.wants_refill(t0));
        pool.begin_refill();
        assert!(!pool.wants_refill(t0), "one refill in flight at a time");
        pool.finish_refill(Err(std::io::Error::other("no pi")), t0);
        assert!(!pool.wants_refill(t0 + Duration::from_secs(1)), "backing off");
        assert!(pool.wants_refill(t0 + Duration::from_secs(2)));
        pool.begin_refill();
        pool.finish_refill(Err(std::io::Error::other("no pi")), t0);
        assert_eq!(pool.failures(), 2);
        assert!(!pool.wants_refill(t0 + Duration::from_secs(3)), "second failure waits 4 s");
        assert!(pool.wants_refill(t0 + Duration::from_secs(4)));
        pool.note_success();
        assert!(pool.wants_refill(t0));
        assert_eq!(pool.failures(), 0);
    }

    #[test]
    fn a_disabled_or_closed_pool_never_refills_and_reports_why() {
        let now = Instant::now();
        let mut off = WarmPool::new(false);
        assert!(!off.wants_refill(now));
        assert_eq!(off.take(now).err().as_deref(), Some("warm pool disabled"));
        let mut on = WarmPool::new(true);
        assert_eq!(on.take(now).err().as_deref(), Some("warm pool empty"));
        on.close();
        assert!(!on.wants_refill(now));
    }
}
