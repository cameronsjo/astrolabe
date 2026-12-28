//! FORK(custom-look): `addFont(path)`, behind Settings' "Add a font file". It copies a font file into
//! the app home's `fonts/`, where every start loads it from, and loads it now, so the font lists have
//! it without a restart.

use std::{fs, io::Write as _, path::{Path, PathBuf}};

use herdr_shell::{HostError, HostResult, HostValue};

/// Larger than any one family in use (Noto Sans CJK's collection is about 20 MB).
const MAX_BYTES: u64 = 64 << 20;

/// The first bytes of a TrueType, OpenType or collection file.
fn is_font(bytes: &[u8]) -> bool {
    [&[0, 1, 0, 0][..], b"true", b"OTTO", b"ttcf"].iter().any(|magic| bytes.starts_with(magic))
}

/// Copies `from` into `dir` and says where it is. The same file again keeps the copy that is there;
/// another file by the same name gets a number.
fn keep(from: &Path, dir: &Path) -> Result<PathBuf, String> {
    let extension = from.extension().and_then(|e| e.to_str()).map(str::to_lowercase);
    let stem = from.file_stem().and_then(|s| s.to_str());
    let (Some(stem), Some(extension @ ("ttf" | "otf" | "ttc"))) = (stem, extension.as_deref()) else {
        return Err("Not a font file. Choose a .ttf, .otf or .ttc file.".into());
    };
    let failed = |e: std::io::Error| format!("Can't add the font: {e}");
    let meta = fs::metadata(from).map_err(failed)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("That file is too large for a font.".into());
    }
    let bytes = fs::read(from).map_err(failed)?;
    if !is_font(&bytes) {
        return Err("That file isn't a font this app can read.".into());
    }
    fs::create_dir_all(dir).map_err(failed)?;
    for n in 1..100 {
        let name = if n == 1 { format!("{stem}.{extension}") } else { format!("{stem}-{n}.{extension}") };
        let to = dir.join(name);
        match fs::File::create_new(&to) {
            Ok(mut file) => {
                return file.write_all(&bytes).map(|()| to.clone()).map_err(|e| {
                    let _ = fs::remove_file(&to); // half a font would load as a broken one at every start
                    failed(e)
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if fs::read(&to).is_ok_and(|there| there == bytes) {
                    return Ok(to);
                }
            }
            Err(e) => return Err(failed(e)),
        }
    }
    Err("There are too many fonts by that name.".into())
}

/// The host call. Resolves to the family names it added (none when the app had them already).
pub fn add(path: &str) -> HostResult {
    keep(Path::new(path), &crate::mods::app_dir().join("fonts")).map_err(HostError::new)?;
    let added = herdr_shell::with_current_app(|cx| {
        let before = cx.text_system().all_font_names();
        if crate::settings::load_home_fonts(cx) {
            crate::mods::note_fonts(cx);
        }
        let mut names = cx.text_system().all_font_names();
        names.retain(|name| !before.contains(name) && !name.starts_with('.'));
        names.sort();
        names.dedup();
        names
    });
    let added = added.ok_or_else(|| HostError::new("The font is added. It shows after a restart."))?;
    Ok(HostValue::Array(added.into_iter().map(HostValue::Str).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_font_is_copied_once_and_other_files_are_refused() {
        let root = crate::test_tmp().join(format!("herdr-add-font-{}", std::process::id()));
        let (from, dir) = (root.join("from"), root.join("fonts"));
        fs::create_dir_all(&from).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            fs::write(from.join(name), bytes).unwrap();
            from.join(name)
        };
        let font = file("Mine.TTF", include_bytes!("../../assets/fonts/Geist.ttf"));
        assert_eq!(keep(&font, &dir), Ok(dir.join("Mine.ttf")));
        assert_eq!(keep(&font, &dir), Ok(dir.join("Mine.ttf")), "the same file is there already");
        let other = file("Mine.ttf", b"OTTO another");
        assert_eq!(keep(&other, &dir), Ok(dir.join("Mine-2.ttf")));
        for (name, bytes) in [("page.html", &b"OTTO"[..]), ("fake.ttf", b"<html>"), ("none", b"OTTO")] {
            assert!(keep(&file(name, bytes), &dir).is_err(), "{name}");
        }
        assert!(keep(&from.join("gone.ttf"), &dir).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&root);
    }
}
