use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    OutsideAllowedRoots(String),
    SymlinkDenied(String),
    InstructionWriteRequiresConfirm(String),
    StaleCas { expected: String, actual: String },
    NotFound(String),
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshot {
    pub path: String,
    pub content: String,
    pub sha256: String,
    pub is_instruction_file: bool,
}

/// FIPS 180-4 SHA-256 hex digest using the workspace `sha2` crate (zero full-buffer copy).
pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for &b in &digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Returns true if `path` is an agent instruction file requiring explicit write confirmation.
pub fn is_instruction_file(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && matches!(name, "AGENTS.md" | "CLAUDE.md" | "GEMINI.md")
    {
        return true;
    }
    for comp in path.components() {
        if let Component::Normal(seg) = comp
            && matches!(seg.to_str(), Some(".pi" | ".claude"))
        {
            return true;
        }
    }
    false
}

/// Ancestor-canonicalized containment check refusing symlink targets and escapes outside `allowed_roots`.
pub fn resolve_within_roots(target: &Path, allowed_roots: &[PathBuf]) -> Result<PathBuf, FileError> {
    if allowed_roots.is_empty() {
        return Err(FileError::OutsideAllowedRoots(
            "no allowed roots configured".into(),
        ));
    }

    let abs = if target.is_absolute() {
        target.to_path_buf()
    } else {
        return Err(FileError::OutsideAllowedRoots(format!(
            "path must be absolute: {}",
            target.display()
        )));
    };

    // Refuse if the final path itself is a symlink (checked via symlink_metadata).
    if let Ok(meta) = fs::symlink_metadata(&abs)
        && meta.file_type().is_symlink()
    {
        return Err(FileError::SymlinkDenied(abs.display().to_string()));
    }

    // Canonicalize the parent directory so symlinks in ancestors cannot escape allowed roots.
    let parent = abs
        .parent()
        .ok_or_else(|| FileError::OutsideAllowedRoots(abs.display().to_string()))?;
    let file_name = abs
        .file_name()
        .ok_or_else(|| FileError::OutsideAllowedRoots(abs.display().to_string()))?;
    let canon_parent = fs::canonicalize(parent)
        .map_err(|e| FileError::NotFound(format!("{}: {e}", parent.display())))?;
    let resolved = canon_parent.join(file_name);

    // Double-check resolved final target is not a symlink either.
    if let Ok(meta) = fs::symlink_metadata(&resolved)
        && meta.file_type().is_symlink()
    {
        return Err(FileError::SymlinkDenied(resolved.display().to_string()));
    }

    for root in allowed_roots {
        if let Ok(canon_root) = fs::canonicalize(root)
            && resolved.starts_with(&canon_root)
        {
            return Ok(resolved);
        }
    }

    Err(FileError::OutsideAllowedRoots(resolved.display().to_string()))
}

fn open_nofollow_read(path: &Path) -> Result<File, FileError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(code) if code == libc::ELOOP => FileError::SymlinkDenied(path.display().to_string()),
            Some(code) if code == libc::ENOENT => FileError::NotFound(path.display().to_string()),
            _ => FileError::Io(e.to_string()),
        })
}

/// Read a file within `allowed_roots` using `O_NOFOLLOW` and return its content + SHA-256 ETag.
pub fn read_file_checked(path: &Path, allowed_roots: &[PathBuf]) -> Result<FileSnapshot, FileError> {
    let resolved = resolve_within_roots(path, allowed_roots)?;
    let mut file = open_nofollow_read(&resolved)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| FileError::Io(e.to_string()))?;
    let sha256 = sha256_hex(&bytes);
    let content = String::from_utf8(bytes)
        .map_err(|e| FileError::Io(format!("non-UTF8 file: {e}")))?;
    Ok(FileSnapshot {
        path: resolved.display().to_string(),
        content,
        sha256,
        is_instruction_file: is_instruction_file(&resolved),
    })
}

/// Held from the SHA-256 check to the rename, so two saves of one file can't both pass the check.
/// Each HTTP save runs on its own blocking thread. Another program's write can still land in between.
static WRITES: Mutex<()> = Mutex::new(());

/// Puts `bytes` at `target` through a file of its own beside it, which is gone again on any error.
fn replace_file(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = target
        .parent()
        .ok_or_else(|| std::io::Error::other("missing parent dir"))?;
    let (tmp, mut file) = loop {
        let tmp = parent.join(format!(
            ".astrolabe-doc-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // `create_new` follows no link and takes over no file, such as one a killed relay left.
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    };
    let done = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&tmp, target));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// Atomically write a file within `allowed_roots` with SHA-256 CAS and instruction-file write confirmation.
pub fn write_file_cas(
    path: &Path,
    new_content: &str,
    expected_sha256: Option<&str>,
    confirm_instruction_write: bool,
    allowed_roots: &[PathBuf],
) -> Result<FileSnapshot, FileError> {
    let resolved = resolve_within_roots(path, allowed_roots)?;
    let instruction = is_instruction_file(&resolved);
    if instruction && !confirm_instruction_write {
        return Err(FileError::InstructionWriteRequiresConfirm(
            resolved.display().to_string(),
        ));
    }

    // Reading a pipe or a device can wait for ever, and every other save would wait with it.
    if fs::symlink_metadata(&resolved).is_ok_and(|m| !m.is_file()) {
        return Err(FileError::Io(format!("not a regular file: {}", resolved.display())));
    }
    let _writing = WRITES.lock().unwrap_or_else(PoisonError::into_inner);

    // Verify CAS against current on-disk content (opened with O_NOFOLLOW).
    match open_nofollow_read(&resolved) {
        Ok(mut existing) => {
            let mut bytes = Vec::new();
            existing
                .read_to_end(&mut bytes)
                .map_err(|e| FileError::Io(e.to_string()))?;
            let actual = sha256_hex(&bytes);
            if let Some(expected) = expected_sha256
                && expected != actual
            {
                return Err(FileError::StaleCas {
                    expected: expected.to_string(),
                    actual,
                });
            }
        }
        Err(FileError::NotFound(_)) => {
            if let Some(expected) = expected_sha256
                && !expected.is_empty()
            {
                return Err(FileError::StaleCas {
                    expected: expected.to_string(),
                    actual: String::new(),
                });
            }
        }
        Err(e) => return Err(e),
    }

    replace_file(&resolved, new_content.as_bytes()).map_err(|e| FileError::Io(e.to_string()))?;

    let sha256 = sha256_hex(new_content.as_bytes());
    Ok(FileSnapshot {
        path: resolved.display().to_string(),
        content: new_content.to_string(),
        sha256,
        is_instruction_file: instruction,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn round_trips_exact_bytes_and_rejects_stale_cas_symlink_and_unconfirmed_instruction_write() {
        let base = std::env::temp_dir().join(format!("astrolabe-files-{}", std::process::id()));
        let outside = std::env::temp_dir().join(format!("astrolabe-outside-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let roots = vec![base.clone()];
        let doc = base.join("note.md");
        let original = "# Title\n\n- item 1\n- `code` & _nuance_\n";
        fs::write(&doc, original).unwrap();

        let snap = read_file_checked(&doc, &roots).unwrap();
        assert_eq!(snap.content, original);
        assert!(!snap.is_instruction_file);

        // Stale CAS -> rejected
        let stale = write_file_cas(&doc, "new", Some("deadbeef"), false, &roots);
        assert!(matches!(stale, Err(FileError::StaleCas { .. })));

        // Matching CAS -> succeeds and preserves exact bytes
        let updated = format!("{original}Line 2\n");
        let snap2 = write_file_cas(&doc, &updated, Some(&snap.sha256), false, &roots).unwrap();
        assert_eq!(fs::read_to_string(&doc).unwrap(), updated);
        assert_eq!(snap2.sha256, sha256_hex(updated.as_bytes()));

        // Symlink pointing outside allowed roots -> rejected
        let secret = outside.join("secret.txt");
        fs::write(&secret, "top-secret").unwrap();
        let link = base.join("escape.md");
        symlink(&secret, &link).unwrap();
        let sym_res = read_file_checked(&link, &roots);
        assert!(matches!(sym_res, Err(FileError::SymlinkDenied(_))));

        // Instruction file write without confirmation -> rejected; with confirmation -> allowed
        let agents_md = base.join("AGENTS.md");
        fs::write(&agents_md, "# Rules\n").unwrap();
        let unconfirmed = write_file_cas(&agents_md, "# Updated\n", None, false, &roots);
        assert!(matches!(
            unconfirmed,
            Err(FileError::InstructionWriteRequiresConfirm(_))
        ));
        let confirmed = write_file_cas(&agents_md, "# Updated\n", None, true, &roots).unwrap();
        assert!(confirmed.is_instruction_file);
        assert_eq!(fs::read_to_string(&agents_md).unwrap(), "# Updated\n");

        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&outside);
    }

    /// A fresh folder of this test's own, as the only allowed root.
    fn scratch(tag: &str) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("astrolabe-files-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        (dir.clone(), vec![dir])
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".astrolabe-doc-"))
            .collect()
    }

    #[test]
    fn saves_at_once_in_one_folder_each_keep_their_own_text() {
        let (dir, roots) = scratch("beside");
        for round in 0..20 {
            let gate = std::sync::Barrier::new(8);
            std::thread::scope(|s| {
                for n in 0..8 {
                    let (dir, roots, gate) = (&dir, &roots, &gate);
                    s.spawn(move || {
                        let text = format!("doc {n} round {round}\n").repeat(2000);
                        gate.wait();
                        write_file_cas(&dir.join(format!("{n}.md")), &text, None, false, roots).unwrap();
                    });
                }
            });
            for n in 0..8 {
                let want = format!("doc {n} round {round}\n").repeat(2000);
                assert!(fs::read_to_string(dir.join(format!("{n}.md"))).unwrap() == want, "{n}.md holds another save's text");
            }
        }
        assert_eq!(leftovers(&dir), Vec::<String>::new());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn of_saves_at_once_from_one_version_only_the_first_lands() {
        let (dir, roots) = scratch("same");
        let doc = dir.join("note.md");
        for _ in 0..20 {
            fs::write(&doc, "start").unwrap();
            let start = sha256_hex(b"start");
            let gate = std::sync::Barrier::new(8);
            let results: Vec<_> = std::thread::scope(|s| {
                let saves: Vec<_> = (0..8)
                    .map(|n| {
                        let (doc, roots, gate, start) = (&doc, &roots, &gate, &start);
                        s.spawn(move || {
                            gate.wait();
                            write_file_cas(doc, &format!("save {n}"), Some(start), false, roots)
                        })
                    })
                    .collect();
                saves.into_iter().map(|t| t.join().unwrap()).collect()
            });
            let landed: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
            assert_eq!(landed.len(), 1, "{results:?}");
            assert_eq!(fs::read_to_string(&doc).unwrap(), landed[0].content);
            assert!(results.iter().all(|r| matches!(r, Ok(_) | Err(FileError::StaleCas { .. }))), "{results:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_over_a_pipe_is_refused_and_holds_up_no_other() {
        let (dir, roots) = scratch("pipe");
        let pipe = dir.join("pipe.md");
        let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: `name` is a valid C string for the whole call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(matches!(write_file_cas(&pipe, "text", None, false, &roots), Err(FileError::Io(_))));
        write_file_cas(&dir.join("note.md"), "text", None, false, &roots).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_that_fails_leaves_no_file_behind() {
        let (dir, _) = scratch("failed");
        let target = dir.join("folder");
        fs::create_dir_all(target.join("full")).unwrap();
        assert!(replace_file(&target, b"text").is_err());
        assert_eq!(leftovers(&dir), Vec::<String>::new());
        let _ = fs::remove_dir_all(&dir);
    }
}
