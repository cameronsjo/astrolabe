//! What a session start may ask for. The relay holds these lists, not the caller: a start
//! never reaches a permission-skipping mode, and no caller-supplied value becomes a flag.

use astrolabe_protocol::HarnessKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Claude Code `--permission-mode` values a start may ask for: the modes a person would pick
/// that still ask before risky tool use. `default` is the name older Claude Code builds use
/// for `manual`. `bypassPermissions` and `dontAsk` (not a mode a person picks for an
/// attended session) are refused, as is anything not listed.
pub const CLAUDE_PERMISSION_MODES: &[&str] = &["default", "manual", "plan", "acceptEdits", "auto"];

/// Claude Code's `--effort` levels.
pub const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

pub fn is_effort(effort: &str) -> bool {
    CLAUDE_EFFORTS.contains(&effort)
}

/// Longest model name a start accepts, in bytes.
pub const MODEL_MAX_LEN: usize = 128;

/// Flags that make a harness skip its permission checks. No start argv may contain one.
pub const PERMISSION_SKIPPING_FLAGS: &[&str] = &[
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "bypassPermissions",
];

/// Checks a requested permission mode for `harness`.
/// - Claude Code: [`CLAUDE_PERMISSION_MODES`].
/// - Codex: [`crate::codex_app::CODEX_SANDBOX_MODES`] (`read-only`, `workspace-write`).
/// - Pi and ACP: no `permission_mode` accepted.
pub fn check_permission_mode(harness: HarnessKind, mode: Option<&str>) -> Result<(), String> {
    let Some(mode) = mode else { return Ok(()) };
    match harness {
        HarnessKind::Pi => Err("permission_mode is Claude Code only; Pi has none".into()),
        HarnessKind::Acp => Err("permission_mode is not allowed for ACP sessions".into()),
        HarnessKind::Codex => crate::codex_app::check_sandbox_mode(Some(mode)).map(|_| ()),
        HarnessKind::ClaudeCode if CLAUDE_PERMISSION_MODES.contains(&mode) => Ok(()),
        HarnessKind::ClaudeCode => Err(format!(
            "permission_mode {mode:?} is not allowed; allowed: {}",
            CLAUDE_PERMISSION_MODES.join(", ")
        )),
    }
}

/// Checks an optional ACP preset name against the fixed allowlist.
pub fn check_preset(harness: HarnessKind, preset: Option<&str>) -> Result<(), String> {
    let Some(preset) = preset else { return Ok(()) };
    match harness {
        HarnessKind::Acp => crate::acp::resolve_preset(Some(preset)).map(|_| ()),
        _ => Err(format!("preset is only allowed for ACP sessions, not {harness:?}")),
    }
}

/// Checks a requested model name: starts with a letter or digit, then letters, digits and
/// `. - _ : / [ ]`, at most [`MODEL_MAX_LEN`] bytes. So it can never be read as a flag.
pub fn check_model(model: Option<&str>) -> Result<(), String> {
    let Some(model) = model else { return Ok(()) };
    let ok = model.len() <= MODEL_MAX_LEN
        && model
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_:/[]".contains(c));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "model {model:?} is not allowed; it must start with a letter or digit, use only letters, digits and . - _ : / [ ], and be at most {MODEL_MAX_LEN} characters"
        ))
    }
}

/// The Claude Code permission mode a start runs in when the caller names none. Always passed,
/// so the child never inherits a `defaultMode` from a user or env-selected settings file.
pub const CLAUDE_DEFAULT_MODE: &str = "default";

/// `--settings` for every Claude child: the permission-skipping mode is disabled outright,
/// whatever any other settings file says.
pub const CLAUDE_START_SETTINGS: &str =
    r#"{"permissions":{"disableBypassPermissionsMode":"disable"}}"#;

/// Why a start's folder was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRefused {
    pub message: String,
    /// The resolved folder, when the only thing wrong is that nobody has allowed it.
    pub could_allow: Option<PathBuf>,
}

impl From<String> for FolderRefused {
    fn from(message: String) -> Self {
        Self {
            message,
            could_allow: None,
        }
    }
}

impl std::fmt::Display for FolderRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Checks the folder a start asks for and returns the path to start in, with symlinks
/// resolved. The folder must be a directory owned by `euid`, with no path component
/// writable by another user, and inside one of `allowed_roots`, or be one of
/// `allowed_folders` itself (never a folder under one); with no roots configured, only
/// `default_cwd` itself is accepted beside those.
pub fn check_folder(
    requested: &Path,
    default_cwd: &Path,
    allowed_roots: &[PathBuf],
    allowed_folders: &[PathBuf],
    euid: u32,
) -> Result<PathBuf, FolderRefused> {
    if !requested.is_absolute() {
        return Err(format!(
            "folder must be an absolute path: {}",
            requested.display()
        )
        .into());
    }
    let folder = requested
        .canonicalize()
        .ok()
        .filter(|c| c.is_dir())
        .ok_or_else(|| format!("folder is not a directory: {}", requested.display()))?;

    let inside = if allowed_roots.is_empty() {
        default_cwd.canonicalize().is_ok_and(|d| d == folder)
    } else {
        allowed_roots
            .iter()
            .filter_map(|r| r.canonicalize().ok())
            .any(|root| folder.starts_with(&root))
    };
    // Compared with the resolved path, so a link put where an allowed folder was doesn't pass.
    if !inside && !allowed_folders.contains(&folder) {
        // One that fails the checks below can't be allowed either, so it is refused for that.
        check_owned_tree(&folder, euid)?;
        let roots: Vec<String> = if allowed_roots.is_empty() {
            vec![format!(
                "{} (the default folder; no allowed_roots set)",
                default_cwd.display()
            )]
        } else {
            allowed_roots
                .iter()
                .map(|r| r.display().to_string())
                .collect()
        };
        return Err(FolderRefused {
            message: format!(
                "folder {} is not inside an allowed root; allowed: {roots:?}",
                folder.display()
            ),
            could_allow: Some(folder),
        });
    }

    check_owned_tree(&folder, euid)?;
    Ok(folder)
}

/// A resolved directory and every ancestor (itself included) pass `check_component`, and
/// the directory itself is owned by `euid`. The ancestors run first, so their owner rule is
/// reachable with only the caller's own files; the last check also refuses a root-owned
/// directory. Shared by the start folder and the Claude config dir.
fn check_owned_tree(folder: &Path, euid: u32) -> Result<(), String> {
    for dir in folder.ancestors() {
        let m = std::fs::metadata(dir).map_err(|e| format!("folder {}: {e}", dir.display()))?;
        check_component(folder, dir, m.uid(), m.mode(), euid)?;
    }
    let meta =
        std::fs::metadata(folder).map_err(|e| format!("folder {}: {e}", folder.display()))?;
    if meta.uid() != euid {
        return Err(format!(
            "folder {} is owned by uid {}, not the relay's uid {euid}",
            folder.display(),
            meta.uid()
        ));
    }
    Ok(())
}

/// One path component of a start folder: not writable by group or other, and owned by the
/// relay's uid or root.
fn check_component(
    folder: &Path,
    dir: &Path,
    uid: u32,
    mode: u32,
    euid: u32,
) -> Result<(), String> {
    if mode & 0o022 != 0 {
        return Err(format!(
            "folder {}: {} is writable by another user (mode {:o})",
            folder.display(),
            dir.display(),
            mode & 0o777
        ));
    }
    if uid != euid && uid != 0 {
        return Err(format!(
            "folder {}: {} is owned by uid {uid}, not the relay's uid or root",
            folder.display(),
            dir.display(),
        ));
    }
    Ok(())
}

/// Reads a small operator file from the relay's state dir, refusing it unless it is a
/// regular file owned by `euid` and not writable by group or other. `Ok(None)` when absent.
fn read_private_file(path: &Path, euid: u32) -> Result<Option<Vec<u8>>, String> {
    read_private_file_capped(path, euid, usize::MAX)
}

/// Same checks as [`read_private_file`], also refusing files larger than `max_bytes`
/// before allocating the buffer. Opens with `O_NOFOLLOW | O_NONBLOCK` and checks `fstat`
/// on the open descriptor to avoid symlink-swap TOCTOU and blocking on FIFOs.
pub(crate) fn read_private_file_capped(
    path: &Path,
    euid: u32,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                let raw = e.raw_os_error();
                #[cfg(any(
                    target_os = "macos",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd"
                ))]
                let is_symlink = raw == Some(libc::ELOOP) || raw == Some(libc::EFTYPE);
                #[cfg(not(any(
                    target_os = "macos",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd"
                )))]
                let is_symlink = raw == Some(libc::ELOOP);
                if is_symlink {
                    return Err("not a regular file (symlink)".into());
                }
                return Err(e.to_string());
            }
        }
    };
    #[cfg(not(unix))]
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    if meta.uid() != euid {
        return Err(format!(
            "owned by uid {}, not the relay's uid {euid}",
            meta.uid()
        ));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(format!(
            "writable by another user (mode {:o})",
            meta.mode() & 0o777
        ));
    }
    if meta.len() > max_bytes as u64 {
        return Err(format!(
            "file is {} bytes, over the {max_bytes}-byte limit",
            meta.len()
        ));
    }
    let mut buf = Vec::new();
    let limit = max_bytes.saturating_add(1) as u64;
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > max_bytes {
        return Err(format!("file exceeds the {max_bytes}-byte limit"));
    }
    Ok(Some(buf))
}

/// Verifies that every ancestor directory of `path` is a real directory (no symlink
/// components), not writable by group or other, and owned by `euid` or root.
fn check_no_symlink_ancestors(target: &Path, euid: u32) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| format!("path {} has no parent directory", target.display()))?;
    for dir in parent.ancestors() {
        let meta =
            std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!("ancestor {} is a symlink", dir.display()));
        }
        if !meta.is_dir() {
            return Err(format!("ancestor {} is not a directory", dir.display()));
        }
        check_component(target, dir, meta.uid(), meta.mode(), euid)?;
    }
    Ok(())
}

/// Same checks as [`read_private_file_capped`], and also refuses any symlink,
/// group/other-writable, or non-(`euid`|root) ancestor directory along `path`.
pub(crate) fn read_private_file_strict(
    path: &Path,
    euid: u32,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, String> {
    if !path.is_absolute() {
        return Err(format!("path must be absolute: {}", path.display()));
    }
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(_) => {}
        Err(e) => return Err(e.to_string()),
    }
    check_no_symlink_ancestors(path, euid)?;
    read_private_file_capped(path, euid, max_bytes)
}

/// Checks a regular executable file for stdio MCP connectors: must not be a symlink,
/// must be owned by `euid` or root, executable, not writable by group or other, and every
/// ancestor directory along its un-canonicalized path must be a non-symlink directory
/// owned by `euid` or root and not writable by group or other.
///
/// Opens the leaf with `O_RDONLY | O_NOFOLLOW | O_NONBLOCK` and checks `fstat` (execute-only
/// binaries are refused). Note that passing a path string in ACP `mcpServers` retains a
/// residual load-to-exec TOCTOU window until the ACP child executes it.
pub(crate) fn check_private_executable(path: &Path, euid: u32) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!("executable path must be absolute: {}", path.display()));
    }
    check_no_symlink_ancestors(path, euid)
        .map_err(|e| format!("executable {}: {e}", path.display()))?;
    #[cfg(unix)]
    let meta = {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|e| {
                let raw = e.raw_os_error();
                #[cfg(any(
                    target_os = "macos",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd"
                ))]
                let is_symlink = raw == Some(libc::ELOOP) || raw == Some(libc::EFTYPE);
                #[cfg(not(any(
                    target_os = "macos",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd"
                )))]
                let is_symlink = raw == Some(libc::ELOOP);
                if is_symlink {
                    format!("executable {} is a symlink", path.display())
                } else {
                    format!("executable {}: {e}", path.display())
                }
            })?;
        file.metadata()
            .map_err(|e| format!("executable {}: {e}", path.display()))?
    };
    #[cfg(not(unix))]
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("executable {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("executable {} is not a regular file", path.display()));
    }
    if meta.uid() != euid && meta.uid() != 0 {
        return Err(format!(
            "executable {} is owned by uid {}, not the relay's uid or root",
            path.display(),
            meta.uid()
        ));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(format!(
            "executable {} is writable by another user (mode {:o})",
            path.display(),
            meta.mode() & 0o777
        ));
    }
    if meta.mode() & 0o111 == 0 {
        return Err(format!("executable {} is not executable", path.display()));
    }
    Ok(path.to_path_buf())
}

/// `CLAUDE_CONFIG_DIR` for Claude children, from `claude-config-dir.json` in the relay's
/// state dir: a JSON string holding an absolute path. Missing: `None` (the variable is
/// removed from the child's environment). A file that is not private, not a JSON string, or
/// holds a relative path is refused, and so is a named directory that does not exist, is not
/// owned by `euid`, or has a path component writable by another user or owned by anyone but
/// `euid` or root (it holds settings and hooks every Claude child runs). A refusal falls
/// back to `None`, and the reason is returned for the log. The value is the resolved path.
pub fn load_claude_config_dir(path: &Path, euid: u32) -> (Option<PathBuf>, Option<String>) {
    let refuse = |why: String| (None, Some(format!("{}: {why}", path.display())));
    let bytes = match read_private_file(path, euid) {
        Ok(Some(b)) => b,
        Ok(None) => return (None, None),
        Err(e) => return refuse(e),
    };
    let dir: String = match serde_json::from_slice(&bytes) {
        Ok(d) => d,
        Err(e) => return refuse(format!("not a JSON string path: {e}")),
    };
    if !Path::new(&dir).is_absolute() {
        return refuse(format!("{dir:?} is not an absolute path"));
    }
    match check_private_dir(Path::new(&dir), euid) {
        Ok(resolved) => (Some(resolved), None),
        Err(e) => refuse(e),
    }
}

/// Checks `dir` exists, is a directory and not a symlink, and that its resolved path passes
/// the start folder's ownership and mode checks ([`check_owned_tree`]). Returns the resolved
/// path.
pub fn check_private_dir(dir: &Path, euid: u32) -> Result<PathBuf, String> {
    let link = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("{} is not a directory: {e}", dir.display()))?;
    if link.file_type().is_symlink() {
        return Err(format!("{} is a symlink", dir.display()));
    }
    if !link.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    let resolved = dir
        .canonicalize()
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    check_owned_tree(&resolved, euid)?;
    Ok(resolved)
}

/// The operator's list of roots a start may use, from `allowed-roots.json` in the relay's
/// state dir (`0700`): a JSON array of absolute paths. A missing file is an empty list. A
/// file that is unreadable, not owned by `euid`, writable by another user, not a JSON array
/// of strings, or holds a relative path is refused as a whole, so the list falls back to
/// empty (only the default folder) and the reason is returned for the log.
pub fn load_allowed_roots(path: &Path, euid: u32) -> (Vec<PathBuf>, Option<String>) {
    let refuse = |why: String| (Vec::new(), Some(format!("{}: {why}", path.display())));
    let bytes = match read_private_file(path, euid) {
        Ok(Some(b)) => b,
        Ok(None) => return (Vec::new(), None),
        Err(e) => return refuse(e),
    };
    let roots: Vec<String> = match serde_json::from_slice(&bytes) {
        Ok(r) => r,
        Err(e) => return refuse(format!("not a JSON array of paths: {e}")),
    };
    if let Some(rel) = roots.iter().find(|r| !Path::new(r).is_absolute()) {
        return refuse(format!("{rel:?} is not an absolute path"));
    }
    (roots.into_iter().map(PathBuf::from).collect(), None)
}

/// The folders the person allowed for chats in the app, one by one, in the relay's state dir:
/// the relay writes it (`allow_folder`), with [`load_allowed_roots`]'s format and checks.
/// Kept apart from the operator's own roots, which a program never edits.
pub const ALLOWED_FOLDERS_FILE: &str = "allowed-folders.json";

/// Adds `folder` (resolved) to `file` and returns the whole list. A file that can't be read
/// as the relay wrote it is left alone, and nothing is allowed.
pub fn allow_folder(file: &Path, folder: &Path, euid: u32) -> Result<Vec<PathBuf>, String> {
    // One at a time, so two folders allowed at once both stay in the file.
    static ADDING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _adding = ADDING.lock().unwrap_or_else(|p| p.into_inner());
    let (mut folders, problem) = load_allowed_roots(file, euid);
    if let Some(problem) = problem {
        return Err(format!("cannot add to {problem}"));
    }
    if folders.iter().any(|f| f == folder) {
        return Ok(folders);
    }
    if folder.to_str().is_none() {
        return Err(format!("{} is not valid UTF-8", folder.display()));
    }
    folders.push(folder.to_path_buf());
    let bytes = serde_json::to_vec_pretty(&folders).map_err(|e| e.to_string())?;
    crate::writer::write_atomic(file, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(folders)
}

/// Both checks, for a start or a respawn from the registry.
pub fn check_start(
    harness: HarnessKind,
    model: Option<&str>,
    permission_mode: Option<&str>,
) -> Result<(), String> {
    check_permission_mode(harness, permission_mode)?;
    check_model(model)
}

/// A base for test fixtures that pass the folder checks: the temp dir when every component
/// of it is private to this uid (macOS `$TMPDIR`), else `target/test-scratch`. A shared
/// `/tmp` (mode 1777) fails the ancestor check, so a fixture under it could never pass.
#[cfg(test)]
pub(crate) fn test_base() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    if let Ok(tmp) = check_private_dir(&std::env::temp_dir(), euid) {
        return tmp;
    }
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();
    check_private_dir(&base, euid).unwrap_or_else(|e| {
        panic!("no private test base: neither TMPDIR nor target/ is private ({e}); set TMPDIR to a 0700 dir")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_modes_pass_and_everything_else_is_refused() {
        for m in CLAUDE_PERMISSION_MODES {
            assert_eq!(
                check_permission_mode(HarnessKind::ClaudeCode, Some(m)),
                Ok(()),
                "{m}"
            );
        }
        for m in [
            "bypassPermissions",
            "dontAsk",
            "BypassPermissions",
            "--dangerously-skip-permissions",
            "-x",
            "",
            "plan ",
        ] {
            let err = check_permission_mode(HarnessKind::ClaudeCode, Some(m)).unwrap_err();
            assert!(err.contains("not allowed"), "{m}: {err}");
        }
        assert_eq!(check_permission_mode(HarnessKind::ClaudeCode, None), Ok(()));
    }

    #[test]
    fn pi_takes_no_permission_mode() {
        assert!(check_permission_mode(HarnessKind::Pi, Some("plan")).is_err());
        assert_eq!(check_permission_mode(HarnessKind::Pi, None), Ok(()));
    }

    #[test]
    fn codex_and_acp_enforce_safe_modes_and_presets() {
        assert_eq!(check_permission_mode(HarnessKind::Codex, None), Ok(()));
        assert_eq!(
            check_permission_mode(HarnessKind::Codex, Some("read-only")),
            Ok(())
        );
        assert_eq!(
            check_permission_mode(HarnessKind::Codex, Some("workspace-write")),
            Ok(())
        );
        for bad in ["danger-full-access", "never", "acceptEdits", "manual", ""] {
            assert!(
                check_permission_mode(HarnessKind::Codex, Some(bad)).is_err(),
                "{bad:?} must be refused for Codex"
            );
        }
        assert!(check_permission_mode(HarnessKind::Acp, Some("plan")).is_err());
        assert_eq!(check_permission_mode(HarnessKind::Acp, None), Ok(()));
        assert_eq!(check_preset(HarnessKind::Acp, Some("agy")), Ok(()));
        assert!(check_preset(HarnessKind::Acp, Some("bogus")).is_err());
        assert!(check_preset(HarnessKind::ClaudeCode, Some("agy")).is_err());
    }

    #[test]
    fn model_names_are_a_strict_pattern() {
        for m in [
            "opus",
            "claude-opus-5-5",
            "claude-opus-5-5[1m]",
            "anthropic/claude-sonnet-4.5",
            "ollama:qwen3_32b",
            "4o",
        ] {
            assert_eq!(check_model(Some(m)), Ok(()), "{m}");
        }
        let long = "a".repeat(MODEL_MAX_LEN + 1);
        for m in [
            "-x",
            "--dangerously-skip-permissions",
            ".hidden",
            "",
            "opus model",
            "opus;rm",
            "op$us",
            "opus\n",
            long.as_str(),
        ] {
            assert!(check_model(Some(m)).is_err(), "{m:?} accepted");
        }
        assert_eq!(check_model(Some(&"a".repeat(MODEL_MAX_LEN))), Ok(()));
    }

    fn euid() -> u32 {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() }
    }

    /// A non-root uid that owns `path`: the test user, or, when the tests run as root
    /// (which every component check accepts), a fixed uid `path` is handed to.
    fn non_root_owner(path: &Path) -> u32 {
        if euid() != 0 {
            return euid();
        }
        std::os::unix::fs::chown(path, Some(4242), None).unwrap();
        4242
    }

    fn scratch(tag: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            test_base().join(format!("astrolabe-folder-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn a_folder_inside_an_allowed_root_is_accepted_resolved() {
        let root = scratch("ok");
        let project = root.join("project");
        std::fs::create_dir(&project).unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&project, &link).unwrap();
        let roots = [root.clone()];
        assert_eq!(
            check_folder(&project, &root, &roots, &[], euid()),
            Ok(project.clone())
        );
        // A symlink is resolved, and the session starts in the real path.
        assert_eq!(check_folder(&link, &root, &roots, &[], euid()), Ok(project));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn with_no_roots_only_the_default_folder_is_accepted() {
        let root = scratch("noroots");
        let project = root.join("project");
        std::fs::create_dir(&project).unwrap();
        assert_eq!(check_folder(&root, &root, &[], &[], euid()), Ok(root.clone()));
        let err = check_folder(&project, &root, &[], &[], euid()).unwrap_err().message;
        assert!(err.contains("not inside an allowed root"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_allowed_folder_is_accepted_alone_and_only_as_itself() {
        let root = scratch("chosen");
        let (mine, other) = (root.join("mine"), root.join("other"));
        std::fs::create_dir_all(mine.join("sub")).unwrap();
        std::fs::create_dir(&other).unwrap();
        let chosen = [mine.clone()];
        let check = |f: &Path| check_folder(f, &root, &[], &chosen, euid());
        assert_eq!(check(&mine), Ok(mine.clone()));
        assert_eq!(check(&root), Ok(root.clone()), "the default folder still starts");
        // Not a folder under it, and not another folder: both name what could be allowed.
        for f in [mine.join("sub"), other.clone()] {
            assert_eq!(check(&f).unwrap_err().could_allow, Some(f));
        }
        // A link put where the allowed folder was leads elsewhere, and is refused for that.
        std::fs::remove_dir_all(&mine).unwrap();
        std::os::unix::fs::symlink(&other, &mine).unwrap();
        assert_eq!(check(&mine).unwrap_err().could_allow, Some(other.clone()));
        // One another user can write can't be allowed, and says why.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o777)).unwrap();
        let err = check(&other).unwrap_err();
        assert_eq!(err.could_allow, None);
        assert!(err.message.contains("writable by another user"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn allowing_a_folder_adds_to_a_private_file_and_never_rewrites_a_bad_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("allow-file");
        let file = dir.join(ALLOWED_FOLDERS_FILE);
        let (a, b) = (PathBuf::from("/a"), PathBuf::from("/b"));
        assert_eq!(allow_folder(&file, &a, euid()), Ok(vec![a.clone()]));
        assert_eq!(allow_folder(&file, &b, euid()), Ok(vec![a.clone(), b.clone()]));
        assert_eq!(allow_folder(&file, &a, euid()), Ok(vec![a.clone(), b.clone()]), "once each");
        assert_eq!(load_allowed_roots(&file, euid()), (vec![a.clone(), b], None));
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::write(&file, "{").unwrap();
        assert!(allow_folder(&file, &a, euid()).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_outside_the_roots_is_refused_even_through_a_symlink() {
        let root = scratch("outside-root");
        let other = scratch("outside-other");
        let link = root.join("escape");
        std::os::unix::fs::symlink(&other, &link).unwrap();
        let roots = [root.clone()];
        for f in [&other, &link] {
            let err = check_folder(f, &root, &roots, &[], euid()).unwrap_err().message;
            assert!(err.contains("not inside an allowed root"), "{err}");
        }
        // A sibling whose name only shares the root's prefix is outside it.
        let sibling = PathBuf::from(format!("{}-x", root.display()));
        std::fs::create_dir_all(&sibling).unwrap();
        assert!(check_folder(&sibling, &root, &roots, &[], euid()).is_err());
        let _ = std::fs::remove_dir_all(&sibling);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn a_folder_another_user_can_write_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("writable");
        let open = root.join("open");
        let inner = open.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        let roots = [root.clone()];
        // The folder itself, and a folder below a writable component.
        for f in [&open, &inner] {
            let err = check_folder(f, &root, &roots, &[], euid()).unwrap_err().message;
            assert!(err.contains("writable by another user"), "{err}");
        }
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o775)).unwrap();
        assert!(
            check_folder(&inner, &root, &roots, &[], euid())
                .unwrap_err()
                .message
                .contains("writable")
        );
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            check_folder(&inner, &root, &roots, &[], euid()),
            Ok(inner.clone())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_owned_by_another_uid_is_refused() {
        let root = scratch("owner");
        let roots = [root.clone()];
        let err = check_folder(&root, &root, &roots, &[], euid() + 1).unwrap_err().message;
        assert!(err.contains("is owned by uid"), "{err}");
        // A root-owned folder passes the component check (root may own a parent) but is not
        // the relay's own folder.
        // A fixed non-root relay uid, so the check holds when the tests run as root.
        let slash = [PathBuf::from("/")];
        let err = check_folder(Path::new("/"), Path::new("/"), &slash, &[], 4242).unwrap_err().message;
        assert!(err.contains("is owned by uid 0"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn check_folder_refuses_a_component_owned_by_neither_the_relay_nor_root() {
        // As relay uid euid+1 over the test user's own tree: the first component (the folder
        // itself) is owned by a uid that is neither the relay's nor root.
        let root = scratch("component-owner");
        let sub = root.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let roots = std::slice::from_ref(&root);
        let owner = non_root_owner(&sub);
        let err = check_folder(&sub, &root, roots, &[], owner + 1).unwrap_err().message;
        assert!(
            err.contains(&format!(
                "{} is owned by uid {owner}, not the relay's uid or root",
                sub.display(),
            )),
            "{err}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Writes `claude-config-dir.json` naming `named` in a private state dir and loads it.
    fn load_named(state: &Path, named: &Path) -> (Option<PathBuf>, Option<String>) {
        use std::os::unix::fs::PermissionsExt;
        let file = state.join("claude-config-dir.json");
        std::fs::write(&file, serde_json::to_string(named).unwrap()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        load_claude_config_dir(&file, euid())
    }

    fn assert_refused(got: (Option<PathBuf>, Option<String>), want: &str) {
        assert_eq!(got.0, None, "refused falls back to removal: {got:?}");
        let err = got.1.expect("a refusal carries a reason");
        assert!(err.contains(want), "want {want:?}: {err}");
    }

    #[test]
    fn the_named_claude_config_dir_must_pass_the_start_folder_checks() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        let state = scratch("ccd-named");
        mode(&state, 0o700);
        let cfg = state.join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        mode(&cfg, 0o700);
        assert_eq!(load_named(&state, &cfg), (Some(cfg.clone()), None));

        assert_refused(
            load_named(&state, &state.join("missing")),
            "No such file or directory",
        );

        let link = state.join("cfg-link");
        std::os::unix::fs::symlink(&cfg, &link).unwrap();
        assert_refused(load_named(&state, &link), "is a symlink");

        let file = state.join("plain-file");
        std::fs::write(&file, "").unwrap();
        mode(&file, 0o600);
        assert_refused(load_named(&state, &file), "is not a directory");

        mode(&cfg, 0o770);
        assert_refused(
            load_named(&state, &cfg),
            &format!("{} is writable by another user", cfg.display()),
        );
        mode(&cfg, 0o700);

        let shared = state.join("shared");
        std::fs::create_dir(&shared).unwrap();
        mode(&shared, 0o777);
        let squat = shared.join("cfg");
        std::fs::create_dir(&squat).unwrap();
        mode(&squat, 0o700);
        assert_refused(
            load_named(&state, &squat),
            &format!("{} is writable by another user", shared.display()),
        );
        mode(&shared, 0o755);

        // As relay uid euid+1, a component owned by the test user is neither the relay's nor
        // root's. The file itself must be owned by the relay uid to be read at all, so this
        // case checks the named directory directly.
        let owner = non_root_owner(&cfg);
        let err = check_private_dir(&cfg, owner + 1).unwrap_err();
        assert!(
            err.contains(&format!(
                "{} is owned by uid {owner}, not the relay's uid or root",
                cfg.display(),
            )),
            "{err}"
        );

        // Root owns `/` and every ancestor is fine, but it is not the relay's own directory.
        // A fixed non-root relay uid, so the check holds when the tests run as root.
        let err = check_private_dir(Path::new("/"), 4242).unwrap_err();
        assert!(err.contains("is owned by uid 0"), "{err}");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn allowed_roots_load_only_from_a_private_well_formed_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("roots-file");
        let path = dir.join("allowed-roots.json");
        assert_eq!(
            load_allowed_roots(&path, euid()),
            (Vec::new(), None),
            "missing is empty"
        );

        std::fs::write(&path, r#"["/Users/op/Projects","/w"]"#).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            load_allowed_roots(&path, euid()),
            (
                vec![PathBuf::from("/Users/op/Projects"), PathBuf::from("/w")],
                None
            )
        );

        let refused = |why: &str| {
            let (roots, err) = load_allowed_roots(&path, euid());
            assert!(roots.is_empty(), "{why}: {roots:?}");
            assert!(err.is_some(), "{why}: no reason");
        };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o622)).unwrap();
        refused("group/other writable");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            load_allowed_roots(&path, euid() + 1)
                .1
                .unwrap()
                .contains("owned by uid")
        );
        std::fs::write(&path, r#"["rel/dir"]"#).unwrap();
        refused("relative path");
        std::fs::write(&path, r#"{"roots":["/w"]}"#).unwrap();
        refused("not an array");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_relative_or_non_directory_folder_is_refused() {
        let root = scratch("shape");
        let file = root.join("f");
        std::fs::write(&file, "").unwrap();
        let roots = [root.clone()];
        assert!(
            check_folder(Path::new("rel"), &root, &roots, &[], euid())
                .unwrap_err()
                .message
                .contains("absolute")
        );
        assert!(
            check_folder(&root.join("nope"), &root, &roots, &[], euid())
                .unwrap_err()
                .message
                .contains("not a directory")
        );
        assert!(
            check_folder(&file, &root, &roots, &[], euid())
                .unwrap_err()
                .message
                .contains("not a directory")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod component_tests {
    use super::*;

    #[test]
    fn a_component_owned_by_another_non_root_uid_is_refused() {
        let (folder, dir) = (Path::new("/w/f"), Path::new("/w"));
        assert_eq!(check_component(folder, dir, 501, 0o755, 501), Ok(()));
        assert_eq!(
            check_component(folder, dir, 0, 0o755, 501),
            Ok(()),
            "root-owned is fine"
        );
        let err = check_component(folder, dir, 502, 0o755, 501).unwrap_err();
        assert!(
            err.contains("owned by uid 502, not the relay's uid or root"),
            "{err}"
        );
        let err = check_component(folder, dir, 501, 0o775, 501).unwrap_err();
        assert!(err.contains("writable by another user"), "{err}");
    }

    #[test]
    fn claude_config_dir_loads_only_from_a_private_json_string() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        let dir = test_base().join(format!("astro-ccd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        mode(&dir, 0o700);
        let cfg = dir.join("claude-cfg");
        std::fs::create_dir(&cfg).unwrap();
        mode(&cfg, 0o700);
        let path = dir.join("claude-config-dir.json");
        let write = |body: &str| {
            std::fs::write(&path, body).unwrap();
            mode(&path, 0o600);
        };
        assert_eq!(
            load_claude_config_dir(&path, euid),
            (None, None),
            "missing is none"
        );

        write(&serde_json::to_string(&cfg).unwrap());
        let (got, err) = load_claude_config_dir(&path, euid);
        assert_eq!(
            err, None,
            "a private dir under a private tree loads"
        );
        assert_eq!(got, Some(cfg.canonicalize().unwrap()));

        for (body, why) in [
            (r#""rel/dir""#.to_string(), "not an absolute path"),
            (r#"["/a"]"#.to_string(), "not a JSON string"),
            (
                serde_json::to_string(&dir.join("missing")).unwrap(),
                "is not a directory",
            ),
        ] {
            write(&body);
            let (v, err) = load_claude_config_dir(&path, euid);
            assert_eq!(v, None, "{body}");
            assert!(err.unwrap().contains(why), "{body}");
        }

        // A named dir another user can write is refused: it would hold every child's hooks.
        write(&serde_json::to_string(&cfg).unwrap());
        mode(&cfg, 0o770);
        let (v, err) = load_claude_config_dir(&path, euid);
        assert_eq!(v, None);
        assert!(err.unwrap().contains("writable by another user"));
        mode(&cfg, 0o700);

        mode(&path, 0o620);
        assert!(
            load_claude_config_dir(&path, euid)
                .1
                .unwrap()
                .contains("writable by another user")
        );
        mode(&path, 0o600);
        assert!(
            load_claude_config_dir(&path, euid + 1)
                .1
                .unwrap()
                .contains("owned by uid")
        );
        // A symlink is refused even when its target is a private, well-formed file.
        let link = dir.join("claude-config-dir-link.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let (v, err) = load_claude_config_dir(&link, euid);
        assert_eq!(v, None);
        assert!(err.unwrap().contains("not a regular file"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
