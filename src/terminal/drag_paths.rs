//! Routing and pasting paths without treating another machine's files as local.

use herdr_shell::DraggedPaths;
use std::path::PathBuf;

fn validate_paths(paths: impl IntoIterator<Item = impl AsRef<str>>) -> Result<(), &'static str> {
    let mut any = false;
    for path in paths {
        any = true;
        let path = path.as_ref();
        // Even inside shell quotes, a newline becomes Enter in an unbracketed paste.
        if path.is_empty() || path.chars().any(char::is_control) {
            return Err("Paths containing control characters cannot be pasted safely");
        }
    }
    if any { Ok(()) } else { Err("No files were dropped") }
}

pub(super) fn same_machine(paths: &DraggedPaths, target: &str) -> Result<bool, &'static str> {
    validate_paths(&paths.paths)?;
    match paths.on.as_deref() {
        None => Ok(false),
        Some(source) if target.split_once('/').map(|(machine, _)| machine) == Some(source) => Ok(true),
        Some(_) => Err("Drop these files into a terminal on their own machine. Copying from another machine is not supported yet."),
    }
}

/// FORK(drag-files): what dropping these on the terminal at `target` does, while they are held; None when it takes none of them.
pub(super) fn drop_says(paths: &DraggedPaths, target: &str) -> Option<String> {
    let (same, n) = (same_machine(paths, target).ok()?, paths.paths.len());
    match target.split_once('/') {
        // A file of this computer's goes there first, so that is what it says.
        Some((machine, _)) if !same => {
            let n = paths.paths.iter().filter(|p| upload_refusal(std::path::Path::new(p)).is_none()).count();
            (n > 0).then(|| if n == 1 { format!("Copy it to {machine} and type its path") } else { format!("Copy {n} files to {machine} and type their paths") })
        }
        _ => Some(if n == 1 { "Type its path here".into() } else { format!("Type {n} paths here") }),
    }
}

pub(super) fn validate_upload(paths: &[PathBuf]) -> Result<(), &'static str> {
    validate_paths(paths.iter().map(|p| p.to_string_lossy()))
}

/// Why this one item can't be copied to another machine; the rest of a drop still goes.
pub(super) fn upload_refusal(path: &std::path::Path) -> Option<&'static str> {
    path.is_dir().then_some("Copying local folders to another machine is not supported yet. Drop the folder into a terminal on this computer instead.")
}

/// Paths as the destination shell reads them, with a trailing space, never Enter.
pub(super) fn quote_paths(paths: impl IntoIterator<Item = String>, target: &str, local_windows: bool) -> Result<String, &'static str> {
    let paths: Vec<_> = paths.into_iter().collect();
    validate_paths(&paths)?;
    // Remote Files and file transfers currently target Unix machines, even from Windows.
    let local_windows = local_windows && !target.contains('/');
    let quote = |p: String| {
        // FORK(text-menu): Files also lists a Windows machine's folders from here; the path says so.
        let drive = p.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && p.as_bytes().get(1) == Some(&b':');
        let windows = local_windows || drive || p.starts_with(r"\\");
        if p.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@%~".contains(c) || (!windows && c == ',')) {
            return p;
        }
        // FORK(text-menu): a name in a repo is anyone's. PowerShell closes a string at a curly quote too, and
        // fish reads \' and \\ inside quotes, so a backslash goes outside them, where every shell reads it alike.
        let quoted: String = p.chars().map(|c| match c {
            '\'' | '\u{2018}'..='\u{201b}' if windows => format!("{c}{c}"),
            '\'' | '\\' if !windows => format!("'\\{c}'"),
            c => c.to_string(),
        }).collect();
        format!("'{quoted}'")
    };
    let mut out = paths.into_iter().map(quote).collect::<Vec<_>>().join(" ");
    out.push(' ');
    Ok(out)
}

pub(super) fn unavailable(body: &str) {
    crate::mods::request(crate::mods::Request::OpenOverlay {
        id: crate::mods::new_overlay_id(),
        spec: serde_json::json!({"kind":"toast", "notification":{"title":"File drop unavailable", "body":body, "level":"info"}}),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(on: Option<&str>) -> DraggedPaths {
        DraggedPaths { paths: vec!["/work/中文 O'Brien/notes.txt".into(), "/work/a folder".into()], on: on.map(str::to_owned) }
    }

    #[test]
    fn local_sources_keep_existing_local_or_upload_handling() {
        assert_eq!(same_machine(&paths(None), "t1"), Ok(false));
        assert_eq!(same_machine(&paths(None), "remote/t1"), Ok(false));
    }

    #[test]
    fn remote_paths_are_pasted_only_on_their_source_machine() {
        assert_eq!(same_machine(&paths(Some("remote")), "remote/t1"), Ok(true));
        for target in ["t1", "another/t1", "remote-copy/t1"] {
            assert!(same_machine(&paths(Some("remote")), target).is_err(), "{target}");
        }
    }

    #[test]
    fn dropped_paths_are_typed_as_the_shell_reads_them() {
        let q = |v: &[&str]| quote_paths(v.iter().map(|s| s.to_string()), "t1", false).unwrap();
        assert_eq!(q(&["/tmp/shot.png"]), "/tmp/shot.png ");
        assert_eq!(q(&["/tmp/my shot.png", "/a/b"]), "'/tmp/my shot.png' /a/b ");
        assert_eq!(q(&["/tmp/it's.png"]), "'/tmp/it'\\''s.png' ");
        assert_eq!(q(&["/tmp/a,b.txt"]), "/tmp/a,b.txt ");
    }

    // FORK(drag-files)
    #[test]
    fn a_terminal_says_what_a_drop_on_it_does() {
        let one = |on: Option<&str>| DraggedPaths { paths: vec!["/work/a.txt".into()], on: on.map(str::to_owned) };
        assert_eq!(drop_says(&one(None), "t1").unwrap(), "Type its path here");
        assert_eq!(drop_says(&paths(Some("box")), "box/t1").unwrap(), "Type 2 paths here");
        assert_eq!(drop_says(&one(None), "box/t1").unwrap(), "Copy it to box and type its path");
        assert_eq!(drop_says(&one(Some("box")), "t1"), None);
        let folder = DraggedPaths { paths: vec![std::env::temp_dir().to_string_lossy().into_owned()], on: None };
        assert!(drop_says(&folder, "t1").is_some() && drop_says(&folder, "box/t1").is_none());
        let both = DraggedPaths { paths: vec!["/work/a.txt".into(), std::env::temp_dir().to_string_lossy().into_owned()], on: None };
        assert_eq!(drop_says(&both, "box/t1").unwrap(), "Copy it to box and type its path"); // a folder stays here
    }

    // FORK(text-menu)
    #[test]
    fn a_name_cannot_leave_its_quotes_in_fish_or_powershell() {
        let q = |p: &str, windows| quote_paths(vec![p.into()], "t1", windows).unwrap();
        assert_eq!(q(r"/r/a\';touch x;#", false), r"'/r/a'\\''\'';touch x;#' ");
        assert_eq!(q("C:/r/a\u{2019};calc;\u{2018}b", true), "'C:/r/a\u{2019}\u{2019};calc;\u{2018}\u{2018}b' ");
        // A Windows machine seen from a Mac.
        let far = quote_paths(vec![r"C:\r\x’;calc;#".into()], "box/t1", false).unwrap();
        assert_eq!(far, "'C:\\r\\x\u{2019}\u{2019};calc;#' ");
    }

    #[test]
    fn remote_paths_use_posix_quoting_from_either_viewer() {
        for local_windows in [false, true] {
            assert_eq!(
                quote_paths(vec!["/remote/O'Brien.png".into()], "remote/t1", local_windows).unwrap(),
                "'/remote/O'\\''Brien.png' ",
            );
        }
    }

    #[test]
    fn powershell_paths_quote_apostrophes_and_commas() {
        let q = |p: &str| quote_paths(vec![p.into()], "t1", true).unwrap();
        assert_eq!(q("C:/Project/O'Brien.png"), "'C:/Project/O''Brien.png' ");
        assert_eq!(q("C:/Project/a,b.txt"), "'C:/Project/a,b.txt' ");
        assert_eq!(q("C:/Project/notes.txt"), "C:/Project/notes.txt ");
        assert_eq!(q("C:\\Project\\a,b.txt"), "'C:\\Project\\a,b.txt' ");
    }

    #[test]
    fn path_pastes_quote_special_names_without_enter_in_either_paste_mode() {
        let files = paths(None);
        for local_windows in [false, true] {
            for target in ["t1", "remote/t1"] {
                let text = quote_paths(files.paths.clone(), target, local_windows).unwrap();
                let apostrophe = if local_windows && target == "t1" { "''" } else { "'\\''" };
                assert_eq!(text, format!("'/work/中文 O{apostrophe}Brien/notes.txt' '/work/a folder' "));
                let mut vt = crate::vt::Vt::new(80, 24);
                for bracketed in [false, true] {
                    if bracketed { vt.write(b"\x1b[?2004h"); }
                    let bytes = vt.paste_bytes(&text);
                    assert!(!bytes.contains(&b'\r') && !bytes.contains(&b'\n'));
                    let expected = if bracketed { format!("\x1b[200~{text}\x1b[201~").into_bytes() } else { text.as_bytes().to_vec() };
                    assert_eq!(bytes, expected);
                }
            }
        }
    }

    #[test]
    fn control_characters_are_rejected_at_the_shared_paste_boundary() {
        for path in ["/work/a\nb", "/work/a\rb", "/work/\x1b[201~", "/work/\tfile", "/work/\x7ffile", ""] {
            let files = DraggedPaths { paths: vec![path.into()], on: None };
            assert!(same_machine(&files, "t1").is_err(), "{path:?}");
            assert!(validate_upload(&[PathBuf::from(path)]).is_err(), "{path:?}");
            for target in ["t1", "remote/t1"] {
                for local_windows in [false, true] {
                    assert!(quote_paths(files.paths.clone(), target, local_windows).is_err(), "{path:?}");
                    assert!(quote_paths(vec!["/work/safe.txt".into(), path.into()], target, local_windows).is_err(), "{path:?}");
                }
            }
        }
        assert!(same_machine(&DraggedPaths { paths: vec![], on: None }, "t1").is_err());
        assert!(quote_paths(vec![], "t1", false).is_err());
        assert!(validate_upload(&[]).is_err());
    }

    #[test]
    fn folder_uploads_are_refused_one_by_one() {
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = Scratch(std::env::temp_dir().join(format!("herdr-paths-{}-{stamp}", std::process::id())));
        std::fs::create_dir(&root.0).unwrap();
        let file = root.0.join("O'Brien 中文.txt");
        std::fs::write(&file, "test").unwrap();
        assert!(validate_upload(&[file.clone(), root.0.clone()]).is_ok());
        assert_eq!(upload_refusal(&file), None);
        let error = upload_refusal(&root.0).unwrap();
        assert!(error.contains("Copying local folders"));
        // Reject only the transfer: local and same-machine remote folder paths still paste.
        assert!(quote_paths(vec![root.0.to_string_lossy().into_owned()], "t1", cfg!(windows)).is_ok());
        assert!(quote_paths(vec!["/remote/a folder".into()], "remote/t1", true).is_ok());
        #[cfg(unix)]
        {
            let link = root.0.join("folder-link");
            std::os::unix::fs::symlink(&root.0, &link).unwrap();
            assert_eq!(upload_refusal(&link), Some(error));
        }
    }
}
