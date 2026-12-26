//! FORK(astrolabe-name): puts the app's own name on PATH. An installed
//! `Astrolabe.app` links `~/.local/bin/astrolabe` to its executable, so the
//! command is called what the app is called. `herdr-app` stays as it is: scripts,
//! mods and other tools call it, and both names run the same program.
//! Upstream's `core_bin/cli_link.rs` does the same for `herdr-app`, and only for
//! a bundle named `Herdr.app`, so the two never touch each other's link.

#[cfg(any(target_os = "macos", all(test, unix)))]
use std::io;
use std::path::Path;

/// An executable inside a bundle named `Astrolabe.app`, under either name it
/// may have (`Herdr` today; see [`exe_name`]).
#[cfg(any(target_os = "macos", all(test, unix)))]
fn ours(exe: &Path) -> bool {
    exe.is_absolute() && EXE_NAMES.iter().any(|n| exe.ends_with(format!("Astrolabe.app/Contents/MacOS/{n}")))
}

/// The names the bundle's executable may have, the newer one first.
pub const EXE_NAMES: [&str; 2] = ["Astrolabe", "Herdr"];

/// The executable's name in this bundle. Builds call it `Herdr`, upstream's name;
/// an app that already looks for both can update to a build that calls it
/// `Astrolabe`.
pub fn exe_name(bundle: &Path) -> &'static str {
    EXE_NAMES.into_iter().find(|n| bundle.join("Contents/MacOS").join(n).is_file()).unwrap_or("Herdr")
}

/// Links `<home>/.local/bin/astrolabe` to `exe`. Leaves a file, or a link to
/// anything but an `Astrolabe.app`, alone.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn ensure(home: &Path, exe: &Path) -> io::Result<()> {
    // Not from a disk image, a quarantined copy or a build folder: those go away.
    if !ours(exe) || exe.starts_with("/Volumes") || exe.components().any(|c| c.as_os_str() == "AppTranslocation" || c.as_os_str() == "target") {
        return Ok(());
    }
    let link = home.join(".local/bin/astrolabe");
    match std::fs::symlink_metadata(&link) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let target = std::fs::read_link(&link)?;
            if target == exe || !ours(&target) {
                return Ok(());
            }
            std::fs::remove_file(&link)?;
        }
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    std::fs::create_dir_all(link.parent().unwrap_or(home))?;
    std::os::unix::fs::symlink(exe, link)
}

/// Runs [`ensure`] for this process, off the main thread. A failure is logged:
/// the app works without the command.
#[cfg(target_os = "macos")]
pub fn install() {
    let spawned = std::thread::Builder::new().name("astrolabe-cli-link".into()).spawn(|| {
        // Canonical: started through a link, the executable's path is the link's.
        let result = std::env::current_exe().and_then(|exe| exe.canonicalize()).and_then(|exe| ensure(&crate::mods::home(), &exe));
        if let Err(e) = result {
            tracing::warn!("cannot install the astrolabe command: {e}");
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("cannot start the astrolabe command's setup: {e}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("astrolabe-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn links_the_command_and_repairs_only_its_own_link() {
        let home = scratch("link");
        let exe = home.join("Applications/Astrolabe.app/Contents/MacOS/Herdr");
        let link = home.join(".local/bin/astrolabe");
        for _ in 0..2 {
            ensure(&home, &exe).unwrap();
            assert_eq!(std::fs::read_link(&link).unwrap(), exe);
        }
        // The executable changed its name, or the app moved: follow it.
        let renamed = home.join("Applications/Astrolabe.app/Contents/MacOS/Astrolabe");
        ensure(&home, &renamed).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), renamed);

        std::fs::remove_file(&link).unwrap();
        let foreign = home.join("someone-elses/astrolabe");
        symlink(&foreign, &link).unwrap();
        ensure(&home, &exe).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), foreign);

        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "a program of the person's own").unwrap();
        ensure(&home, &exe).unwrap();
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "a program of the person's own");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn no_link_from_a_copy_that_goes_away_or_another_app() {
        let home = scratch("skip");
        for exe in [
            "/Volumes/Astrolabe/Astrolabe.app/Contents/MacOS/Herdr",
            "/private/var/folders/AppTranslocation/x/d/Astrolabe.app/Contents/MacOS/Herdr",
            "/work/target/browser-dev-webkit/Astrolabe.app/Contents/MacOS/Herdr",
            "/Applications/Herdr.app/Contents/MacOS/Herdr",
            "/Applications/Astrolabe.app/Contents/MacOS/Other",
        ] {
            ensure(&home, Path::new(exe)).unwrap();
            assert!(home.join(".local/bin/astrolabe").symlink_metadata().is_err(), "{exe}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn finds_the_executable_under_either_name() {
        let app = scratch("exe").join("Astrolabe.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        assert_eq!(exe_name(&app), "Herdr");
        std::fs::write(app.join("Contents/MacOS/Herdr"), "").unwrap();
        assert_eq!(exe_name(&app), "Herdr");
        std::fs::write(app.join("Contents/MacOS/Astrolabe"), "").unwrap();
        assert_eq!(exe_name(&app), "Astrolabe");
        std::fs::remove_dir_all(app.parent().unwrap()).unwrap();
    }
}
