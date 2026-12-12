//! FORK(astrolabe-brand): Astrolabe's default config home (`~/.config/astrolabe` or
//! `$XDG_CONFIG_HOME/astrolabe`), with a safe one-time migration from `~/.config/herdr-app`
//! when `astrolabe` does not exist yet.
//!
//! Security invariants:
//! - Never follows symlinks when migrating (symlinked source dir or entries are skipped).
//! - Creates the destination directory with mode `0700` on Unix.
//! - Skips Unix sockets (`herdr-app.sock`) and never overwrites an existing `astrolabe` dir.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Once;

/// Resolves the app's home: `$ASTROLABE_HOME` -> `$HERDR_APP_HOME` ->
/// `<config_root>/astrolabe` (performing a one-time non-destructive migration
/// from `<config_root>/herdr-app` when `<config_root>/astrolabe` does not yet exist).
pub fn resolve_app_dir(config_root: impl FnOnce() -> PathBuf) -> PathBuf {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = env("ASTROLABE_HOME").or_else(|| env("HERDR_APP_HOME")) {
        return dir;
    }
    default_app_dir(&config_root())
}

/// Returns `<config_root>/astrolabe`, performing a one-time non-destructive migration
/// from `<config_root>/herdr-app` when `<config_root>/astrolabe` does not yet exist.
pub fn default_app_dir(config_root: &Path) -> PathBuf {
    let target = config_root.join("astrolabe");
    static MIGRATED: Once = Once::new();
    MIGRATED.call_once(|| {
        let legacy = config_root.join("herdr-app");
        let _ = migrate_if_needed(&legacy, &target);
    });
    target
}

/// One-time non-destructive copy of `legacy` → `target` when `target` does not exist
/// and `legacy` is a real (non-symlink) directory. Returns `Ok(true)` if migrated.
pub fn migrate_if_needed(legacy: &Path, target: &Path) -> std::io::Result<bool> {
    if fs::symlink_metadata(target).is_ok() {
        return Ok(false);
    }
    let Ok(meta) = fs::symlink_metadata(legacy) else {
        return Ok(false);
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(false);
    }
    copy_dir_no_symlinks(legacy, target, 0)?;
    Ok(true)
}

const MAX_MIGRATE_DEPTH: usize = 16;

fn copy_dir_no_symlinks(src: &Path, dst: &Path, depth: usize) -> std::io::Result<()> {
    if depth > MAX_MIGRATE_DEPTH {
        return Ok(());
    }
    create_dir_private(dst)?;
    for entry in fs::read_dir(src)? {
        let Ok(entry) = entry else { continue };
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        if ft.is_dir() {
            let _ = copy_dir_no_symlinks(&src_path, &dst_path, depth + 1);
        } else if ft.is_file() {
            let _ = fs::copy(&src_path, &dst_path);
        }
        // Sockets (e.g. herdr-app.sock), FIFOs, and device nodes are skipped.
    }
    Ok(())
}

fn create_dir_private(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = crate::test_tmp().join(format!("astrolabe-home-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn migrates_legacy_herdr_app_dir_once_and_preserves_original() {
        let root = scratch("migrate");
        let legacy = root.join("herdr-app");
        let target = root.join("astrolabe");
        fs::create_dir_all(legacy.join("layouts")).unwrap();
        fs::write(legacy.join("settings.json"), r#"{"theme":"artificer-dark"}"#).unwrap();
        fs::write(legacy.join("layouts/main.json"), "{}").unwrap();

        assert!(migrate_if_needed(&legacy, &target).unwrap());
        assert_eq!(fs::read_to_string(target.join("settings.json")).unwrap(), r#"{"theme":"artificer-dark"}"#);
        assert_eq!(fs::read_to_string(target.join("layouts/main.json")).unwrap(), "{}");
        // Legacy directory stays intact.
        assert!(legacy.join("settings.json").exists());

        // Second call is a no-op and never overwrites target edits.
        fs::write(target.join("settings.json"), r#"{"theme":"updated"}"#).unwrap();
        assert!(!migrate_if_needed(&legacy, &target).unwrap());
        assert_eq!(fs::read_to_string(target.join("settings.json")).unwrap(), r#"{"theme":"updated"}"#);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o700);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_legacy_dir_and_skips_symlinked_entries() {
        let root = scratch("symlinks");
        let real = root.join("real");
        let legacy = root.join("herdr-app");
        let target = root.join("astrolabe");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("secret.txt"), "nope").unwrap();
        std::os::unix::fs::symlink(&real, &legacy).unwrap();

        assert!(!migrate_if_needed(&legacy, &target).unwrap());
        assert!(!target.exists());

        // Now test a real legacy dir containing a symlinked file.
        fs::remove_file(&legacy).unwrap();
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("keys.json"), "{}").unwrap();
        std::os::unix::fs::symlink(real.join("secret.txt"), legacy.join("link.txt")).unwrap();

        assert!(migrate_if_needed(&legacy, &target).unwrap());
        assert!(target.join("keys.json").exists());
        assert!(!target.join("link.txt").exists());

        let _ = fs::remove_dir_all(&root);
    }
}
