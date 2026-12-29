//! FORK(custom-look): `addFont(path)`, behind Settings' "Add a font file". It copies a font file into
//! the app home's `fonts/`, where every start loads it from, and loads it now, so the font lists have
//! it without a restart.

use std::{fs, io::Write as _, path::{Path, PathBuf}};

use herdr_shell::{HostError, HostResult, HostValue};

/// Larger than any one family in use (Noto Sans CJK's collection is about 20 MB).
const MAX_BYTES: u64 = 64 << 20;
/// Fonts in one collection.
const MAX_FACES: u32 = 256;

/// A font with a name and letters, all of it in the file: half a download still starts like a font.
fn is_whole(bytes: &[u8], ix: u32) -> bool {
    ttf_parser::Face::parse(bytes, ix).is_ok_and(|face| {
        let inside = |offset: u32, length: u32| u64::from(offset) + u64::from(length) <= bytes.len() as u64;
        face.raw_face().table_records.into_iter().all(|table| inside(table.offset, table.length))
            && face.tables().name.is_some_and(|name| !name.names.is_empty())
            && face.tables().cmap.is_some()
    })
}

/// Whether every font in the file can be read. A broken one kept here would be tried at every start.
fn is_font(bytes: &[u8]) -> bool {
    // A TrueType or OpenType file, or a collection. Not `true`, which macOS's loader takes for an old resource file.
    let kind = [&[0, 1, 0, 0][..], b"OTTO", b"ttcf"].iter().any(|magic| bytes.starts_with(magic));
    let fonts = ttf_parser::fonts_in_collection(bytes).unwrap_or(1);
    kind && (1..=MAX_FACES).contains(&fonts) && (0..fonts).all(|ix| is_whole(bytes, ix))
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
                let same_size = fs::metadata(&to).is_ok_and(|there| there.len() == meta.len());
                if same_size && fs::read(&to).is_ok_and(|there| there == bytes) {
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
        let geist: &[u8] = include_bytes!("../../assets/fonts/Geist.ttf");
        let font = file("Mine.TTF", geist);
        assert_eq!(keep(&font, &dir), Ok(dir.join("Mine.ttf")));
        assert_eq!(keep(&font, &dir), Ok(dir.join("Mine.ttf")), "the same file is there already");
        let other = file("Mine.otf", include_bytes!("../../assets/fonts/Marcellus-Regular.ttf"));
        fs::rename(&other, from.join("Mine.ttf")).unwrap();
        assert_eq!(keep(&from.join("Mine.ttf"), &dir), Ok(dir.join("Mine-2.ttf")));
        // One font whose table list runs past the end of the file.
        let torn = [&b"ttcf\0\x01\0\0\0\0\0\x01\0\0\0\x10"[..], b"\0\x01\0\0\xff\xff\0\0\0\0\0\0"].concat();
        for (name, bytes) in [("page.html", geist), ("none", geist), ("fake.ttf", b"<html>"), ("head.ttf", &geist[..200]), ("half.ttf", &geist[..60_000]), ("torn.ttc", &torn[..])] {
            assert!(keep(&file(name, bytes), &dir).is_err(), "{name}");
        }
        assert!(keep(&from.join("gone.ttf"), &dir).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&root);
    }
}
