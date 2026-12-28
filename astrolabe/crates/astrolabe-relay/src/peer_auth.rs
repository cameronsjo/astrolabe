use std::collections::HashSet;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use astrolabe_protocol::{ShownText, canonical_json_bytes, is_valid_node_id};
use serde::{Deserialize, Serialize};

/// The Astrolabe GUI bundle path below the account's passwd home directory. The
/// executable keeps upstream's name, `Herdr`: installed apps' in-app updater looks for it.
#[cfg(any(target_os = "macos", test))]
const ASTROLABE_GUI_EXE_SUFFIX: &str = "Applications/Astrolabe.app/Contents/MacOS/Herdr";
/// The same bundle once a build names its executable after the app. Accepted ahead of
/// that build, so the installed relay does not refuse the first app that has it.
#[cfg(any(target_os = "macos", test))]
const RENAMED_GUI_EXE_SUFFIX: &str = "Applications/Astrolabe.app/Contents/MacOS/Astrolabe";
/// Legacy Herdr Browser GUI bundle path kept during the Astrolabe rename transition.
#[cfg(any(target_os = "macos", test))]
const LEGACY_GUI_EXE_SUFFIX: &str = "Applications/Herdr Browser.app/Contents/MacOS/Herdr";
/// Per-user Astrolabe GUI executable paths accepted on Linux.
#[cfg(target_os = "linux")]
const LINUX_GUI_EXE_SUFFIXES: &[&str] = &[
    ".local/lib/astrolabe/astrolabe",
    ".local/bin/astrolabe-gui",
];

/// File name storing enrolled remote desktop/mobile device records inside `state_dir`.
pub const ENROLLED_DEVICES_FILE: &str = "enrolled-devices.json";
/// Maximum size of [`ENROLLED_DEVICES_FILE`] in bytes.
pub const MAX_ENROLLED_DEVICES_BYTES: usize = 64 * 1024;

/// Role separating the local GUI peer from remotely enrolled desktop and mobile clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerRole {
    LocalGui,
    EnrolledDesktop,
    EnrolledMobile,
}

impl PeerRole {
    pub fn can_approve_or_deny(self) -> bool {
        true
    }

    pub fn can_start_session(self) -> bool {
        true
    }

    /// Only the local GUI may connect directly to `session.sock`.
    pub fn can_connect_local_session_sock(self) -> bool {
        matches!(self, Self::LocalGui)
    }
}

/// Enrolled remote peer record loaded from `<state_dir>/enrolled-devices.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct EnrolledDeviceRecord {
    pub device_id: String,
    pub role: PeerRole,
    pub public_key_hex: String,
    pub enrolled_at_ms: u64,
    pub revoked: bool,
    pub boot_epoch: u64,
}

/// Strict registry of enrolled remote desktop/mobile peers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrolledDeviceRegistry {
    records: std::collections::BTreeMap<String, EnrolledDeviceRecord>,
}

impl EnrolledDeviceRegistry {
    /// Loads `<state_dir>/enrolled-devices.json` strictly via `read_private_file_strict` plus
    /// `0600` mode check. Missing file returns an empty registry. Rejects `LocalGui` entries,
    /// invalid or duplicate device IDs, `bootEpoch == 0`, malformed or all-zero or duplicate
    /// public key hex (outside 64..=130 ASCII hex chars or odd length), symlinks, non-`0600`
    /// files, wrong owner uid, and invalid JSON.
    pub fn load_strict(state_dir: &Path, euid: u32) -> Result<Self, String> {
        use std::os::unix::fs::MetadataExt;
        let path = state_dir.join(ENROLLED_DEVICES_FILE);
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("{}: cannot inspect: {e}", path.display())),
            Ok(meta) => {
                if meta.mode() & 0o077 != 0 {
                    return Err(format!(
                        "{}: must be private (mode 0600), got {:o}",
                        path.display(),
                        meta.mode() & 0o777
                    ));
                }
            }
        }
        let Some(bytes) =
            crate::start_policy::read_private_file_strict(&path, euid, MAX_ENROLLED_DEVICES_BYTES)?
        else {
            return Ok(Self::default());
        };
        let list: Vec<EnrolledDeviceRecord> = serde_json::from_slice(&bytes)
            .map_err(|e| format!("{}: invalid JSON: {e}", path.display()))?;
        let mut records = std::collections::BTreeMap::new();
        let mut seen_keys = HashSet::new();
        for mut rec in list {
            if rec.role == PeerRole::LocalGui {
                return Err(format!(
                    "{}: device {:?} must not declare local_gui role",
                    path.display(),
                    rec.device_id
                ));
            }
            if !is_valid_node_id(&rec.device_id) {
                return Err(format!(
                    "{}: invalid device_id {:?}",
                    path.display(),
                    rec.device_id
                ));
            }
            if rec.boot_epoch == 0 {
                return Err(format!(
                    "{}: device {:?} must have bootEpoch >= 1",
                    path.display(),
                    rec.device_id
                ));
            }
            let key_len = rec.public_key_hex.len();
            if !(64..=130).contains(&key_len)
                || key_len % 2 != 0
                || !rec.public_key_hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(format!(
                    "{}: device {:?} has invalid publicKeyHex (expected even 64..=130 ASCII hex chars)",
                    path.display(),
                    rec.device_id
                ));
            }
            rec.public_key_hex.make_ascii_lowercase();
            if rec.public_key_hex.bytes().all(|b| b == b'0') {
                return Err(format!(
                    "{}: device {:?} must not use an all-zero publicKeyHex",
                    path.display(),
                    rec.device_id
                ));
            }
            if !seen_keys.insert(rec.public_key_hex.clone()) {
                return Err(format!(
                    "{}: duplicate publicKeyHex in enrolled devices registry",
                    path.display()
                ));
            }
            if records.insert(rec.device_id.clone(), rec).is_some() {
                return Err(format!(
                    "{}: duplicate device_id in enrolled devices registry",
                    path.display()
                ));
            }
        }
        Ok(Self { records })
    }

    /// Returns the enrolled record only if present, not revoked, and bound to `expected_boot_epoch`.
    pub fn active_device(
        &self,
        device_id: &str,
        expected_boot_epoch: u64,
    ) -> Option<&EnrolledDeviceRecord> {
        let rec = self.records.get(device_id)?;
        (!rec.revoked && rec.boot_epoch == expected_boot_epoch).then_some(rec)
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// Builds deterministic, domain-separated signing bytes binding an enrolled-device approval to
/// `target_node_id`, `device_id`, `boot_epoch`, `approval_id`, `option_id`, and a `shown` v3
/// card (requiring `v == Some(3)` and `cwd.is_some()`).
pub fn canonical_shown_v3_signing_bytes(
    target_node_id: &str,
    device_id: &str,
    boot_epoch: u64,
    approval_id: &str,
    option_id: &str,
    shown: &ShownText,
) -> Result<Vec<u8>, String> {
    if !is_valid_node_id(target_node_id) {
        return Err(format!("invalid target_node_id {target_node_id:?}"));
    }
    if !is_valid_node_id(device_id) {
        return Err(format!("invalid device_id {device_id:?}"));
    }
    if boot_epoch == 0 {
        return Err("boot_epoch must be >= 1".into());
    }
    if approval_id.is_empty() || option_id.is_empty() {
        return Err("approval_id and option_id must not be empty".into());
    }
    if shown.v != Some(3) {
        return Err("enrolled approval signing requires shown v3".into());
    }
    let Some(cwd) = shown.cwd.as_deref() else {
        return Err("enrolled approval signing requires shown.cwd".into());
    };
    let payload = serde_json::json!({
        "domain": "astrolabe-enrolled-approve-v1",
        "nodeId": target_node_id,
        "deviceId": device_id,
        "bootEpoch": boot_epoch,
        "id": approval_id,
        "optionId": option_id,
        "shown": {
            "v": 3,
            "cwd": cwd,
            "title": shown.title,
            "detail": shown.detail,
            "option_label": shown.option_label,
            "session_id": shown.session_id,
            "harness": shown.harness,
            "kind": shown.kind,
        }
    });
    Ok(canonical_json_bytes(&payload))
}

/// Reads the peer PID from a connected Unix domain socket on macOS (`LOCAL_PEERPID`).
#[cfg(target_os = "macos")]
pub fn peer_pid<T: AsRawFd>(stream: &T) -> std::io::Result<u32> {
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: `pid` is a valid, aligned pid_t and `len` holds its exact size, which is what
    // LOCAL_PEERPID writes; the fd is a live socket borrowed from `stream`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&mut pid as *mut libc::pid_t).cast::<libc::c_void>(),
            &mut len,
        )
    };
    if rc != 0 || pid <= 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(pid as u32)
}

#[cfg(target_os = "macos")]
pub fn parent_pid(pid: u32) -> Option<u32> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is a zeroed proc_bsdinfo and `size` is its exact size.
    let rc = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast::<libc::c_void>(),
            size,
        )
    };
    if rc <= 0 || info.pbi_ppid == 0 {
        return None;
    }
    Some(info.pbi_ppid)
}

/// Reads the peer credentials (`pid`, `uid`, `gid`) from a connected Unix socket on Linux.
#[cfg(target_os = "linux")]
fn peer_ucred<T: AsRawFd>(stream: &T) -> std::io::Result<libc::ucred> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` is a valid, aligned ucred and `len` holds its exact size, which is what
    // SO_PEERCRED writes; the fd is a live socket borrowed from `stream`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast::<libc::c_void>(),
            &mut len,
        )
    };
    if rc != 0 || cred.pid <= 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(cred)
}

/// Reads the peer PID from a connected Unix domain socket on Linux (`SO_PEERCRED`).
#[cfg(target_os = "linux")]
pub fn peer_pid<T: AsRawFd>(stream: &T) -> std::io::Result<u32> {
    Ok(peer_ucred(stream)?.pid as u32)
}

/// The parent of `pid` from `/proc/<pid>/stat` on Linux, or `None` when it can't be read.
#[cfg(target_os = "linux")]
pub fn parent_pid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_stat_ppid(&stat)
}

/// The process start time (field 22) from `/proc/<pid>/stat` on Linux.
#[cfg(target_os = "linux")]
fn proc_starttime(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_stat_starttime(&stat)
}

/// The `ppid` field of a `/proc/<pid>/stat` line. The command name (field 2) is in
/// parentheses and may itself hold spaces or `)`, so fields are counted after the last `)`.
#[cfg(any(target_os = "linux", test))]
fn parse_stat_ppid(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // After the name: state, then ppid.
    let ppid: u32 = rest.split_whitespace().nth(1)?.parse().ok()?;
    (ppid != 0).then_some(ppid)
}

/// The `starttime` field (field 22, index 19 after the command name's closing `)`) of a
/// `/proc/<pid>/stat` line. Zero and malformed values return `None`.
#[cfg(any(target_os = "linux", test))]
pub fn parse_stat_starttime(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace()
        .nth(19)?
        .parse::<u64>()
        .ok()
        .filter(|&t| t > 0)
}

/// Validates a Linux `(pid, uid, starttime_before, exe_link, starttime_after)` snapshot so a
/// PID reuse between `SO_PEERCRED` and `/proc/<pid>/exe` fails closed.
pub fn verify_linux_peer_snapshot(
    pid: i32,
    peer_uid: u32,
    expected_uid: u32,
    t0: Option<u64>,
    exe_link: Result<&Path, &str>,
    t1: Option<u64>,
) -> Result<PeerIdentity, String> {
    use std::os::unix::ffi::OsStrExt;

    if pid <= 0 {
        return Err(format!("invalid peer pid {pid}"));
    }
    if peer_uid != expected_uid {
        return Err(format!(
            "peer pid {pid} uid {peer_uid} does not match expected uid {expected_uid}"
        ));
    }
    let t0 = t0
        .filter(|&t| t > 0)
        .ok_or_else(|| format!("peer pid {pid}: unreadable starttime before exe lookup"))?;
    let exe = exe_link.map_err(|e| format!("peer pid {pid}: exe lookup failed: {e}"))?;
    if !exe.is_absolute() {
        return Err(format!(
            "peer pid {pid}: exe path is not absolute: {}",
            exe.display()
        ));
    }
    if exe.as_os_str().as_bytes().ends_with(b" (deleted)") {
        return Err(format!(
            "peer pid {pid}: exe path points to a deleted binary: {}",
            exe.display()
        ));
    }
    let t1 = t1
        .filter(|&t| t > 0)
        .ok_or_else(|| format!("peer pid {pid}: unreadable starttime after exe lookup"))?;
    if t0 != t1 {
        return Err(format!(
            "peer pid {pid}: starttime changed during exe lookup ({t0} != {t1})"
        ));
    }
    Ok(PeerIdentity {
        pid: pid as u32,
        exe: exe.to_path_buf(),
    })
}

/// The executable path of `pid` (`proc_pidpath`), or `None` when it can't be read. Display
/// and attribution data only: a pid can be reused, so it is never a security check alone.
#[cfg(target_os = "macos")]
pub fn pid_exe(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buf` is writable for exactly the length passed.
    let n = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Verifies that `pid` is NOT in `blocked_ancestors` (e.g. `astrolabe-relay` itself or any
/// active agent PID) and has no ancestor in `blocked_ancestors` (up to 64 hops).
/// Used for non-approval operator requests only; Approve and Deny use [`decide_approver`].
pub fn verify_not_agent_descendant(
    pid: u32,
    blocked_ancestors: &HashSet<u32>,
    parent_fn: impl Fn(u32) -> Option<u32>,
) -> Result<(), String> {
    let mut cur = Some(pid);
    let mut seen = HashSet::new();
    for _ in 0..64 {
        let Some(p) = cur else { break };
        if blocked_ancestors.contains(&p) {
            return Err(format!(
                "peer pid {pid} rejected: descendant of blocked agent/relay pid {p}"
            ));
        }
        if !seen.insert(p) || p <= 1 {
            break;
        }
        cur = parent_fn(p);
    }
    Ok(())
}

/// An `operator.sock` peer, identified from its audit token at connect time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerIdentity {
    pub pid: u32,
    /// Executable path, resolved through the audit token (bound to that exact process).
    pub exe: PathBuf,
}

/// Who may resolve approvals: a peer whose executable path is exactly one of
/// `allowed_exes`. Not configurable from the environment in any build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApproverPolicy {
    allowed_exes: Vec<PathBuf>,
}

impl ApproverPolicy {
    /// The production policy: only the Astrolabe (or legacy Herdr Browser during rename
    /// transition) GUI process, at the per-user install path under the account's passwd home
    /// directory (where the person installs it). The system `/Applications` copy is not
    /// accepted: that directory is writable by the admin group.
    /// If the passwd lookup fails the list is empty and every approval is refused.
    pub fn herdr_gui() -> Self {
        let allowed_exes = match passwd_home_dir() {
            Some(home) => {
                #[cfg(target_os = "macos")]
                {
                    vec![
                        home.join(ASTROLABE_GUI_EXE_SUFFIX),
                        home.join(RENAMED_GUI_EXE_SUFFIX),
                        home.join(LEGACY_GUI_EXE_SUFFIX),
                    ]
                }
                #[cfg(target_os = "linux")]
                {
                    LINUX_GUI_EXE_SUFFIXES
                        .iter()
                        .map(|s| home.join(s))
                        .collect()
                }
                #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                {
                    let _ = home;
                    Vec::new()
                }
            }
            None => {
                crate::relay_log!(
                    "[astrolabe-relay] passwd home lookup failed for uid {}; approver policy is empty, every approve/deny will be refused",
                    current_uid()
                );
                Vec::new()
            }
        };
        Self { allowed_exes }
    }

    /// A policy with an explicit executable list, for tests that resolve approvals from the
    /// test process itself. Compiled only into test builds.
    #[cfg(any(test, feature = "test-approver-policy"))]
    pub fn exact_for_tests(allowed_exes: Vec<PathBuf>) -> Self {
        Self { allowed_exes }
    }

    pub fn allowed_exes(&self) -> &[PathBuf] {
        &self.allowed_exes
    }
}

/// Decides whether `peer` may resolve an approval under `policy`: its executable path must
/// equal an allowed path byte for byte. Refusals name the expected and actual paths.
pub fn decide_approver(peer: &PeerIdentity, policy: &ApproverPolicy) -> Result<(), String> {
    decide_gui_peer(peer, policy, "approval refused", "approve or deny")
}

/// Decides whether `peer` may start a session (`session_new`): the same exact-executable
/// check as [`decide_approver`], so only the herdr-app GUI itself may. `astrolabe-ctl` is
/// refused even as the GUI's child, for the reason Approve refuses it: a pane agent can
/// write a mod whose `exec` runs `astrolabe-ctl` as a direct child of the GUI.
pub fn decide_starter(peer: &PeerIdentity, policy: &ApproverPolicy) -> Result<(), String> {
    decide_gui_peer(peer, policy, "session start refused", "start a session")
}

/// Decides whether `peer` may connect to `session.sock`: the same exact-executable check
/// as [`decide_approver`] and [`decide_starter`], so only the herdr-app GUI itself may.
pub fn decide_session_client(peer: &PeerIdentity, policy: &ApproverPolicy) -> Result<(), String> {
    decide_gui_peer(
        peer,
        policy,
        "session socket refused",
        "connect to session.sock",
    )
}

/// The one exact-executable check behind [`decide_approver`] and [`decide_starter`].
fn decide_gui_peer(
    peer: &PeerIdentity,
    policy: &ApproverPolicy,
    refused: &str,
    action: &str,
) -> Result<(), String> {
    if policy
        .allowed_exes
        .iter()
        .any(|allowed| allowed.as_os_str() == peer.exe.as_os_str())
    {
        return Ok(());
    }
    let expected: Vec<String> = policy
        .allowed_exes
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    Err(format!(
        "{refused}: only the herdr-app GUI may {action} (policy: peer exe must be one of {expected:?}); peer pid {} exe {:?}",
        peer.pid,
        peer.exe.display().to_string()
    ))
}

fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// The current user's home directory from the passwd database (never `$HOME`, which the
/// caller's environment controls).
pub(crate) fn passwd_home_dir() -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;

    let uid = current_uid();
    let mut buf = vec![0u8; 4096];
    // SAFETY: `pwd` is a zeroed passwd struct, `buf` outlives the call and its length is
    // passed exactly, and `result` is a valid out-pointer.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe {
        libc::getpwuid_r(
            uid,
            &mut pwd,
            buf.as_mut_ptr().cast::<libc::c_char>(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
        return None;
    }
    // SAFETY: getpwuid_r succeeded, so pw_dir points at a NUL-terminated string inside `buf`.
    let dir = unsafe { CStr::from_ptr(pwd.pw_dir) };
    let path = PathBuf::from(OsStr::from_bytes(dir.to_bytes()));
    path.is_absolute().then_some(path)
}

#[cfg(target_os = "macos")]
mod ffi {
    /// `audit_token_t` from <bsm/audit.h>: eight 32-bit words.
    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default)]
    pub struct AuditToken {
        pub val: [u32; 8],
    }

    unsafe extern "C" {
        /// libproc (libSystem): path of the process the token names, or <= 0 when that exact
        /// process (pid + pidversion) no longer exists.
        pub fn proc_pidpath_audittoken(
            token: *mut AuditToken,
            buffer: *mut libc::c_void,
            buffersize: u32,
        ) -> libc::c_int;
    }

    #[link(name = "bsm")]
    unsafe extern "C" {
        pub fn audit_token_to_pid(token: AuditToken) -> libc::pid_t;
    }
}

#[cfg(target_os = "macos")]
fn peer_token<T: AsRawFd>(stream: &T) -> Result<ffi::AuditToken, String> {
    let mut token = ffi::AuditToken::default();
    let mut len = std::mem::size_of::<ffi::AuditToken>() as libc::socklen_t;
    // SAFETY: `token` is a valid 32-byte audit_token_t and `len` holds its exact size, which
    // is what LOCAL_PEERTOKEN writes; the fd is a live socket borrowed from `stream`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERTOKEN,
            (&mut token as *mut ffi::AuditToken).cast::<libc::c_void>(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(format!(
            "getsockopt(LOCAL_PEERTOKEN) failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    if len as usize != std::mem::size_of::<ffi::AuditToken>() {
        return Err(format!(
            "getsockopt(LOCAL_PEERTOKEN) returned {len} bytes, expected {}",
            std::mem::size_of::<ffi::AuditToken>()
        ));
    }
    Ok(token)
}

/// Resolves the executable of the exact process `token` names. Fails when that process has
/// exited, even if its PID was reused, because the lookup checks the token's pidversion.
#[cfg(target_os = "macos")]
fn exe_for_token(token: &ffi::AuditToken) -> Result<PathBuf, String> {
    use std::os::unix::ffi::OsStringExt;

    let mut token = *token;
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `token` is a valid audit token, `buf` is writable for its full length, and the
    // length passed is that length.
    let n = unsafe {
        ffi::proc_pidpath_audittoken(&mut token, buf.as_mut_ptr().cast(), buf.len() as u32)
    };
    if n <= 0 {
        return Err(format!(
            "proc_pidpath_audittoken failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    buf.truncate(n as usize);
    Ok(PathBuf::from(std::ffi::OsString::from_vec(buf)))
}

/// Identifies the peer of a connected Unix socket by audit token. The executable path comes
/// from the token-bound lookup, so a peer that exits and has its PID reused fails here
/// instead of being misidentified.
#[cfg(target_os = "macos")]
pub fn peer_identity<T: AsRawFd>(stream: &T) -> Result<PeerIdentity, String> {
    let token = peer_token(stream)?;
    // SAFETY: audit_token_to_pid reads the token by value and has no other preconditions.
    let pid = unsafe { ffi::audit_token_to_pid(token) };
    if pid <= 0 {
        return Err(format!("audit token names invalid pid {pid}"));
    }
    let exe = exe_for_token(&token).map_err(|e| format!("peer pid {pid}: {e}"))?;
    Ok(PeerIdentity {
        pid: pid as u32,
        exe,
    })
}

/// The process that connected to `egress.sock`, as its audit token names it at accept: the
/// exact process (pid and pid version), not only a pid that may since have been reused.
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy)]
pub struct EgressPeer {
    pid: u32,
    token: ffi::AuditToken,
}

#[cfg(target_os = "macos")]
impl EgressPeer {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// True while the exact process that connected still exists. A pid that was reused
    /// after it exited does not count. Together with "that pid is an un-exited relay child
    /// now", this proves the connector is that child.
    pub fn still_alive(&self) -> bool {
        exe_for_token(&self.token).is_ok()
    }
}

/// Reads the egress peer's audit token at accept, before any request byte.
#[cfg(target_os = "macos")]
pub fn egress_peer<T: AsRawFd>(stream: &T) -> Result<EgressPeer, String> {
    let token = peer_token(stream)?;
    // SAFETY: audit_token_to_pid reads the token by value and has no other preconditions.
    let pid = unsafe { ffi::audit_token_to_pid(token) };
    if pid <= 0 {
        return Err(format!("audit token names invalid pid {pid}"));
    }
    Ok(EgressPeer {
        pid: pid as u32,
        token,
    })
}

/// Obtains a kernel-pinned pidfd for the socket peer on Linux 6.5+ (`SO_PEERPIDFD`),
/// eliminating PID reuse races between `connect()` and subsequent `/proc` inspection.
#[cfg(target_os = "linux")]
fn peer_pidfd<T: AsRawFd>(stream: &T) -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::FromRawFd;
    let mut fd: libc::c_int = -1;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `fd` is a valid c_int matching `len`, which SO_PEERPIDFD writes with a fresh fd.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERPIDFD,
            (&mut fd as *mut libc::c_int).cast::<libc::c_void>(),
            &mut len,
        )
    };
    if rc != 0 || fd < 0 {
        return Err(format!(
            "getsockopt(SO_PEERPIDFD) failed (requires Linux 6.5+): {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: kernel just returned a new owned pidfd descriptor.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// Returns `true` while the exact process pinned by `pidfd` has not exited.
#[cfg(target_os = "linux")]
fn pidfd_is_alive(pidfd: &std::os::fd::OwnedFd) -> bool {
    let mut pfd = libc::pollfd {
        fd: pidfd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` points to a single initialized pollfd struct with a live borrowed fd.
    let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
    rc == 0
}

/// Identifies a Linux Unix-socket peer using `SO_PEERPIDFD` (Linux 6.5+) plus `SO_PEERCRED`
/// and bracketed `(starttime, /proc/<pid>/exe, starttime)` checks to eliminate PID reuse races.
/// Fails closed if `SO_PEERPIDFD` is unavailable.
#[cfg(target_os = "linux")]
pub fn peer_identity<T: AsRawFd>(stream: &T) -> Result<PeerIdentity, String> {
    let pidfd = peer_pidfd(stream)?;
    if !pidfd_is_alive(&pidfd) {
        return Err("peer exited before identity check".into());
    }
    let cred = peer_ucred(stream).map_err(|e| format!("getsockopt(SO_PEERCRED) failed: {e}"))?;
    let pid = cred.pid as u32;
    let t0 = proc_starttime(pid);
    let exe_res = std::fs::read_link(format!("/proc/{pid}/exe"));
    let t1 = proc_starttime(pid);
    if !pidfd_is_alive(&pidfd) {
        return Err(format!("peer pid {pid} exited during exe lookup"));
    }
    match exe_res {
        Ok(exe) => verify_linux_peer_snapshot(cred.pid, cred.uid, current_uid(), t0, Ok(&exe), t1),
        Err(e) => {
            let msg = e.to_string();
            verify_linux_peer_snapshot(cred.pid, cred.uid, current_uid(), t0, Err(&msg), t1)
        }
    }
}

/// The process that connected to `egress.sock` on Linux, pinned by `SO_PEERPIDFD` (Linux 6.5+).
#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub struct EgressPeer {
    pid: u32,
    pidfd: std::sync::Arc<std::os::fd::OwnedFd>,
}

#[cfg(target_os = "linux")]
impl EgressPeer {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn still_alive(&self) -> bool {
        pidfd_is_alive(&self.pidfd)
    }
}

/// Reads the egress peer's `SO_PEERPIDFD` + `SO_PEERCRED` at accept on Linux, before any
/// request byte. Fails closed on kernels lacking `SO_PEERPIDFD` (< 6.5).
#[cfg(target_os = "linux")]
pub fn egress_peer<T: AsRawFd>(stream: &T) -> Result<EgressPeer, String> {
    let pidfd = peer_pidfd(stream)?;
    let cred = peer_ucred(stream).map_err(|e| format!("getsockopt(SO_PEERCRED) failed: {e}"))?;
    if cred.uid != current_uid() {
        return Err(format!(
            "egress peer pid {} uid {} != relay uid {}",
            cred.pid,
            cred.uid,
            current_uid()
        ));
    }
    if !pidfd_is_alive(&pidfd) {
        return Err(format!("egress peer pid {} already exited", cred.pid));
    }
    Ok(EgressPeer {
        pid: cred.pid as u32,
        pidfd: std::sync::Arc::new(pidfd),
    })
}

/// Off macOS and Linux there is no supported peer attestation, so every approval is refused.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn peer_identity<T: AsRawFd>(_stream: &T) -> Result<PeerIdentity, String> {
    Err("peer identity is unsupported on this platform; approvals are refused".into())
}

/// The relay's sockets are the control on who may send operator requests (on Linux the only
/// one): `mode` must be exactly `0600` and `owner` the relay's own uid.
pub fn check_private_socket(mode: u32, owner: u32, euid: u32) -> Result<(), String> {
    let perm = mode & 0o777;
    if perm != 0o600 {
        return Err(format!("socket mode is {perm:o}, expected 600"));
    }
    if owner != euid {
        return Err(format!(
            "socket owner is uid {owner}, expected the relay's uid {euid}"
        ));
    }
    Ok(())
}

/// [`check_private_socket`] on the socket file at `path`, for the relay's own uid.
pub fn verify_private_socket(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path)?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    check_private_socket(meta.mode(), meta.uid(), euid)
        .map_err(|e| std::io::Error::other(format!("{}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_ppid_is_read_after_the_last_paren() {
        assert_eq!(parse_stat_ppid("42 (bash) S 7 42 42 0 -1"), Some(7));
        assert_eq!(parse_stat_ppid("42 (a) b) S 9 42"), Some(9));
        assert_eq!(parse_stat_ppid("1 (init) S 0 1 1"), None);
        assert_eq!(parse_stat_ppid("garbage"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_peer_pid_and_parent_are_read() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        assert_eq!(peer_pid(&a).unwrap(), std::process::id());
        assert_eq!(
            parent_pid(std::process::id()),
            Some(std::os::unix::process::parent_id())
        );
    }

    #[test]
    fn a_socket_must_be_0600_and_owned_by_the_relay() {
        assert_eq!(check_private_socket(0o140600, 501, 501), Ok(()));
        for mode in [0o140666, 0o140660, 0o140700, 0o140644, 0o140400] {
            assert!(check_private_socket(mode, 501, 501).is_err(), "{mode:o}");
        }
        assert!(check_private_socket(0o140600, 0, 501).is_err());
    }

    #[test]
    fn verify_private_socket_reads_a_real_socket_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("astrolabe-sockmode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("operator.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        verify_private_socket(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
        let err = verify_private_socket(&path).unwrap_err().to_string();
        assert!(err.contains("expected 600"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    use std::collections::HashMap;

    #[test]
    fn rejects_agent_descendant_and_allows_operator() {
        let parents: HashMap<u32, u32> = [(500, 400), (400, 300), (300, 1), (900, 1)].into();
        let blocked: HashSet<u32> = [300].into();

        assert!(verify_not_agent_descendant(500, &blocked, |p| parents.get(&p).copied()).is_err());
        assert!(verify_not_agent_descendant(900, &blocked, |p| parents.get(&p).copied()).is_ok());
    }

    fn gui_policy() -> ApproverPolicy {
        ApproverPolicy::exact_for_tests(vec![
            PathBuf::from("/Users/op/Applications/Astrolabe.app/Contents/MacOS/Herdr"),
            PathBuf::from("/Users/op/Applications/Astrolabe.app/Contents/MacOS/Astrolabe"),
            PathBuf::from("/Users/op/Applications/Herdr Browser.app/Contents/MacOS/Herdr"),
        ])
    }

    fn peer(exe: &str) -> PeerIdentity {
        PeerIdentity {
            pid: 4242,
            exe: PathBuf::from(exe),
        }
    }

    #[test]
    fn decide_approver_accepts_only_the_gui_exe() {
        let policy = gui_policy();
        let rows: &[(&str, bool)] = &[
            (
                "/Users/op/Applications/Astrolabe.app/Contents/MacOS/Herdr",
                true,
            ),
            ("/Applications/Astrolabe.app/Contents/MacOS/Herdr", false),
            (
                "/Users/op/Applications/Astrolabe.app/Contents/MacOS/Astrolabe",
                true,
            ),
            (
                "/Applications/Astrolabe.app/Contents/MacOS/Astrolabe",
                false,
            ),
            (
                "/Users/op/Applications/Astrolabe.app/Contents/MacOS/astrolabe",
                false,
            ),
            (
                "/Users/op/Applications/Astrolabe.app/Contents/Helpers/Astrolabe",
                false,
            ),
            (
                "/Users/op/Applications/Herdr Browser.app/Contents/MacOS/Astrolabe",
                false,
            ),
            ("/Users/op/.local/bin/astrolabe", false),
            (
                "/Users/op/Applications/Astrolabe.app/Contents/MacOS/Herdr2",
                false,
            ),
            (
                "/Users/other/Applications/Astrolabe.app/Contents/MacOS/Herdr",
                false,
            ),
            (
                "/Users/op/Applications/Herdr Browser.app/Contents/MacOS/Herdr",
                true,
            ),
            // The system copy: not where the app is installed, admin-group writable.
            (
                "/Applications/Herdr Browser.app/Contents/MacOS/Herdr",
                false,
            ),
            // astrolabe-ctl, whether a pane agent or a rogue mod's exec started it
            ("/Users/op/.local/bin/astrolabe-ctl", false),
            ("/bin/zsh", false),
            ("/Users/op/.local/bin/herdr-core", false),
            ("/Users/op/.local/bin/claude", false),
            (
                "/Users/op/Applications/Herdr Browser.app/Contents/MacOS/Herdr2",
                false,
            ),
            (
                "/tmp/Users/op/Applications/Herdr Browser.app/Contents/MacOS/Herdr",
                false,
            ),
            (
                "/Users/op/Applications/Herdr Browser.app/Contents/MacOS/Herdr/",
                false,
            ),
            (
                "/Users/op/Applications/Herdr Browser.app/Contents/MacOS/./Herdr",
                false,
            ),
            (
                "/Users/other/Applications/Herdr Browser.app/Contents/MacOS/Herdr",
                false,
            ),
            ("", false),
        ];
        for (exe, want) in rows {
            let got = decide_approver(&peer(exe), &policy);
            assert_eq!(got.is_ok(), *want, "exe {exe:?}: {got:?}");
        }
    }

    #[test]
    fn ctl_peer_is_refused_and_the_refusal_names_policy_and_paths() {
        let err = decide_approver(&peer("/Users/op/.local/bin/astrolabe-ctl"), &gui_policy())
            .expect_err("astrolabe-ctl must never approve");
        assert!(err.contains("herdr-app GUI"), "{err}");
        assert!(
            err.contains("/Users/op/Applications/Herdr Browser.app/Contents/MacOS/Herdr"),
            "{err}"
        );
        assert!(err.contains("astrolabe-ctl"), "{err}");
    }

    #[test]
    fn empty_policy_refuses_everyone() {
        let policy = ApproverPolicy::exact_for_tests(Vec::new());
        assert!(
            decide_approver(
                &peer("/Users/op/Applications/Herdr Browser.app/Contents/MacOS/Herdr"),
                &policy
            )
            .is_err()
        );
    }

    #[test]
    fn production_policy_is_only_the_per_user_gui_path() {
        let policy = ApproverPolicy::herdr_gui();
        let home = passwd_home_dir().expect("passwd home");
        #[cfg(target_os = "macos")]
        {
            assert_eq!(
                policy.allowed_exes(),
                &[
                    home.join(ASTROLABE_GUI_EXE_SUFFIX),
                    home.join(RENAMED_GUI_EXE_SUFFIX),
                    home.join(LEGACY_GUI_EXE_SUFFIX)
                ]
            );
            let system = peer("/Applications/Herdr Browser.app/Contents/MacOS/Herdr");
            assert!(
                decide_approver(&system, &policy).is_err(),
                "the admin-writable /Applications copy must not approve"
            );
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(
                policy.allowed_exes(),
                &[
                    home.join(".local/lib/astrolabe/astrolabe"),
                    home.join(".local/bin/astrolabe-gui"),
                ]
            );
            let system = peer("/usr/bin/astrolabe");
            assert!(decide_approver(&system, &policy).is_err());
        }
    }

    #[test]
    fn stat_starttime_and_linux_peer_snapshot_fail_closed() {
        // Fields after `)`: state(3) ppid(4) ... starttime(22 = index 19).
        let stat = "1234 (weird ) name) S 10 1234 1234 0 -1 4194304 100 0 0 0 1 2 3 4 20 0 1 0 98765 0 0";
        assert_eq!(parse_stat_starttime(stat), Some(98765));
        assert_eq!(parse_stat_starttime("1234 (x) S 1 2 3"), None);
        let zero_start = "1234 (x) S 10 1234 1234 0 -1 4194304 100 0 0 0 1 2 3 4 20 0 1 0 0 0 0";
        assert_eq!(parse_stat_starttime(zero_start), None);

        let exe = Path::new("/home/op/.local/lib/astrolabe/astrolabe");
        let ok = verify_linux_peer_snapshot(1234, 1000, 1000, Some(98765), Ok(exe), Some(98765))
            .expect("valid snapshot");
        assert_eq!(ok.pid, 1234);
        assert_eq!(ok.exe, exe);

        assert!(verify_linux_peer_snapshot(0, 1000, 1000, Some(1), Ok(exe), Some(1)).is_err());
        assert!(verify_linux_peer_snapshot(1234, 1001, 1000, Some(1), Ok(exe), Some(1)).is_err());
        assert!(verify_linux_peer_snapshot(1234, 1000, 1000, None, Ok(exe), Some(1)).is_err());
        assert!(verify_linux_peer_snapshot(1234, 1000, 1000, Some(1), Err("ENOENT"), Some(1)).is_err());
        assert!(verify_linux_peer_snapshot(1234, 1000, 1000, Some(1), Ok(Path::new("rel/bin")), Some(1)).is_err());
        assert!(verify_linux_peer_snapshot(1234, 1000, 1000, Some(1), Ok(Path::new("/home/op/bin (deleted)")), Some(1)).is_err());
        assert!(verify_linux_peer_snapshot(1234, 1000, 1000, Some(1), Ok(exe), Some(2)).is_err());
    }

    #[test]
    fn peer_roles_and_enrolled_device_registry_enforce_strict_checks() {
        assert!(PeerRole::LocalGui.can_approve_or_deny());
        assert!(PeerRole::EnrolledDesktop.can_approve_or_deny());
        assert!(PeerRole::EnrolledMobile.can_approve_or_deny());
        assert!(PeerRole::LocalGui.can_start_session());
        assert!(PeerRole::EnrolledDesktop.can_start_session());
        assert!(PeerRole::EnrolledMobile.can_start_session());
        assert!(PeerRole::LocalGui.can_connect_local_session_sock());
        assert!(!PeerRole::EnrolledDesktop.can_connect_local_session_sock());
        assert!(!PeerRole::EnrolledMobile.can_connect_local_session_sock());

        use std::os::unix::fs::PermissionsExt;
        let dir = crate::start_policy::test_base()
            .join(format!("astro-enrolled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let uid = unsafe { libc::geteuid() };

        // Absent file returns empty registry.
        assert!(EnrolledDeviceRegistry::load_strict(&dir, uid).unwrap().is_empty());

        let file = dir.join(ENROLLED_DEVICES_FILE);
        let key_hex = "ab".repeat(32);
        let key_hex_2 = "cd".repeat(32);
        let write = |content: &str| {
            std::fs::write(&file, content).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        write(
            &serde_json::json!([
                {
                    "deviceId": "phone-1",
                    "role": "enrolled_mobile",
                    "publicKeyHex": key_hex,
                    "enrolledAtMs": 100,
                    "revoked": false,
                    "bootEpoch": 7
                },
                {
                    "deviceId": "desk-revoked",
                    "role": "enrolled_desktop",
                    "publicKeyHex": key_hex_2,
                    "enrolledAtMs": 101,
                    "revoked": true,
                    "bootEpoch": 7
                }
            ])
            .to_string(),
        );
        let reg = EnrolledDeviceRegistry::load_strict(&dir, uid).unwrap();
        assert_eq!(reg.len(), 2);
        assert!(reg.active_device("phone-1", 7).is_some());
        assert!(reg.active_device("phone-1", 8).is_none());
        assert!(reg.active_device("desk-revoked", 7).is_none());

        // Reject LocalGui role, dup ids, dup keys (case-insensitive), all-zero key, bootEpoch 0, bad hex, non-0600, symlink.
        for bad in [
            serde_json::json!([{
                "deviceId": "local-bad", "role": "local_gui", "publicKeyHex": key_hex,
                "enrolledAtMs": 1, "revoked": false, "bootEpoch": 1
            }])
            .to_string(),
            serde_json::json!([
                {"deviceId": "dup", "role": "enrolled_mobile", "publicKeyHex": key_hex, "enrolledAtMs": 1, "revoked": false, "bootEpoch": 1},
                {"deviceId": "dup", "role": "enrolled_desktop", "publicKeyHex": key_hex_2, "enrolledAtMs": 2, "revoked": false, "bootEpoch": 1}
            ])
            .to_string(),
            serde_json::json!([
                {"deviceId": "dev-a", "role": "enrolled_mobile", "publicKeyHex": key_hex, "enrolledAtMs": 1, "revoked": false, "bootEpoch": 1},
                {"deviceId": "dev-b", "role": "enrolled_desktop", "publicKeyHex": key_hex.to_ascii_uppercase(), "enrolledAtMs": 2, "revoked": false, "bootEpoch": 1}
            ])
            .to_string(),
            serde_json::json!([{
                "deviceId": "zero-key", "role": "enrolled_mobile", "publicKeyHex": "0".repeat(64),
                "enrolledAtMs": 1, "revoked": false, "bootEpoch": 1
            }])
            .to_string(),
            serde_json::json!([{
                "deviceId": "epoch-zero", "role": "enrolled_mobile", "publicKeyHex": key_hex,
                "enrolledAtMs": 1, "revoked": false, "bootEpoch": 0
            }])
            .to_string(),
            serde_json::json!([{
                "deviceId": "bad-hex", "role": "enrolled_mobile", "publicKeyHex": "zz",
                "enrolledAtMs": 1, "revoked": false, "bootEpoch": 1
            }])
            .to_string(),
            serde_json::json!([{
                "deviceId": "odd-hex", "role": "enrolled_mobile", "publicKeyHex": "a".repeat(65),
                "enrolledAtMs": 1, "revoked": false, "bootEpoch": 1
            }])
            .to_string(),
        ] {
            write(&bad);
            assert!(EnrolledDeviceRegistry::load_strict(&dir, uid).is_err(), "{bad}");
        }

        write("[]");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(EnrolledDeviceRegistry::load_strict(&dir, uid).is_err());

        std::fs::remove_file(&file).unwrap();
        let target = dir.join("other.json");
        std::fs::write(&target, "[]").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&target, &file).unwrap();
        assert!(EnrolledDeviceRegistry::load_strict(&dir, uid).is_err());

        // Signing bytes require shown v3 with cwd, target_node_id, and boot_epoch >= 1.
        let v2 = ShownText {
            v: None,
            title: "Bash".into(),
            detail: "ls".into(),
            option_label: "Allow once".into(),
            session_id: "cc-1".into(),
            harness: "claude-code".into(),
            kind: "tool".into(),
            cwd: None,
        };
        assert!(canonical_shown_v3_signing_bytes("node-a", "phone-1", 7, "apr_1", "allow", &v2).is_err());
        let v3_no_cwd = ShownText { v: Some(3), ..v2.clone() };
        assert!(canonical_shown_v3_signing_bytes("node-a", "phone-1", 7, "apr_1", "allow", &v3_no_cwd).is_err());
        let v3 = ShownText { v: Some(3), cwd: Some("/w".into()), ..v2 };
        assert!(canonical_shown_v3_signing_bytes("../bad", "phone-1", 7, "apr_1", "allow", &v3).is_err());
        assert!(canonical_shown_v3_signing_bytes("node-a", "phone-1", 0, "apr_1", "allow", &v3).is_err());
        let b1 = canonical_shown_v3_signing_bytes("node-a", "phone-1", 7, "apr_1", "allow", &v3).unwrap();
        let b2 = canonical_shown_v3_signing_bytes("node-a", "phone-1", 7, "apr_1", "allow", &v3).unwrap();
        assert_eq!(b1, b2);
        let b3 = canonical_shown_v3_signing_bytes("node-a", "phone-1", 8, "apr_1", "allow", &v3).unwrap();
        assert_ne!(b1, b3);
        let b_other_node = canonical_shown_v3_signing_bytes("node-b", "phone-1", 7, "apr_1", "allow", &v3).unwrap();
        assert_ne!(b1, b_other_node);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn peer_identity_resolves_own_exe_and_stale_token_fails() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().expect("socketpair");
        let me = peer_identity(&a).expect("identity of own peer");
        assert_eq!(me.pid, std::process::id());
        let own = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert_eq!(me.exe.canonicalize().unwrap(), own);

        let mut token = peer_token(&a).expect("token");
        assert!(exe_for_token(&token).is_ok());
        // val[7] is the pidversion; a bumped one names a process that no longer exists.
        token.val[7] = token.val[7].wrapping_add(1);
        assert!(
            exe_for_token(&token).is_err(),
            "stale token must not resolve"
        );
    }

    /// An egress peer is the exact process that connected: once it exits, it no longer
    /// counts as alive, whatever process later holds its pid.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_egress_peer_is_gone_once_the_connecting_process_exits() {
        use std::io::Write;
        let path = format!("/tmp/astro-peer-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
        let mut child = std::process::Command::new("/usr/bin/perl")
            .args([
                "-MIO::Socket::UNIX",
                "-e",
                r#"my $c = IO::Socket::UNIX->new(Peer => $ARGV[0]) or die; <STDIN>;"#,
                &path,
            ])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("spawn perl");
        let (stream, _) = listener.accept().expect("accept");
        let peer = egress_peer(&stream).expect("peer");
        assert_eq!(peer.pid(), child.id());
        assert!(peer.still_alive());
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        child.wait().expect("wait");
        assert!(
            !peer.still_alive(),
            "an exited connector must not count as alive"
        );
        let _ = std::fs::remove_file(&path);
    }
}
