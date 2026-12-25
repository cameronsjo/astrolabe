use std::collections::HashSet;
use std::os::fd::AsRawFd;
use std::path::PathBuf;

/// The Astrolabe GUI bundle path below the account's passwd home directory. The
/// executable keeps upstream's name, `Herdr`: installed apps' in-app updater looks for it.
const ASTROLABE_GUI_EXE_SUFFIX: &str = "Applications/Astrolabe.app/Contents/MacOS/Herdr";
/// The same bundle once a build names its executable after the app. Accepted ahead of
/// that build, so the installed relay does not refuse the first app that has it.
const RENAMED_GUI_EXE_SUFFIX: &str = "Applications/Astrolabe.app/Contents/MacOS/Astrolabe";
/// Legacy Herdr Browser GUI bundle path kept during the Astrolabe rename transition.
const LEGACY_GUI_EXE_SUFFIX: &str = "Applications/Herdr Browser.app/Contents/MacOS/Herdr";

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

/// Reads the peer PID from a connected Unix domain socket on Linux (`SO_PEERCRED`).
#[cfg(target_os = "linux")]
pub fn peer_pid<T: AsRawFd>(stream: &T) -> std::io::Result<u32> {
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
    Ok(cred.pid as u32)
}

/// The parent of `pid` from `/proc/<pid>/stat` on Linux, or `None` when it can't be read.
#[cfg(target_os = "linux")]
pub fn parent_pid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_stat_ppid(&stat)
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
            Some(home) => vec![
                home.join(ASTROLABE_GUI_EXE_SUFFIX),
                home.join(RENAMED_GUI_EXE_SUFFIX),
                home.join(LEGACY_GUI_EXE_SUFFIX),
            ],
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

/// Off macOS there is no audit token, so no peer can be identified and every approval is
/// refused.
#[cfg(not(target_os = "macos"))]
pub fn peer_identity<T: AsRawFd>(_stream: &T) -> Result<PeerIdentity, String> {
    Err("peer identity needs a macOS audit token; approvals are refused on this platform".into())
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
