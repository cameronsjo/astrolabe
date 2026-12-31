//! FORK(mod-kit): `import { … } from "astrolabe"`, the shared parts as one module any mod can use:
//! sizes and motion, marks, buttons that work and stop, toolbars, row menus and keys, filter, find, times.
//! The kit is a folder of plain files, `mods/astrolabe-kit`, put back on every start like any shipped mod.
//!
//! Some parts need the app's side: it sends Tab, ⌘., ⌘F and letters only to a mod that reads them, and
//! draws no header over one that draws its own. A mod with its own copy of a part says so by having the
//! file; one that uses the kit, by the name it imports.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::mods::Found;

/// The kit's types, a file beside `herdr.d.ts` in the app home. A test holds them to what the kit exports.
pub const TYPES: (&str, &str) = ("astrolabe.d.ts", include_str!("../../defaults/astrolabe.d.ts"));

const FOLDER: &str = "astrolabe-kit";

/// The parts the app has a side of, and the names that bring each into use.
const PARTS: [(&str, &[&str]); 5] = [
    ("actions.js", &["action", "actions", "load", "commands"]),
    ("rowkeys.js", &["rows"]),
    ("rowfilter.js", &["Filter"]),
    ("find.js", &["Find"]),
    ("toolbar.js", &["headRow"]),
];

thread_local! {
    /// The parts each mod folder imports, as bits in the order of `PARTS`, for the files as of that time.
    static USES: RefCell<HashMap<PathBuf, (SystemTime, u8)>> = RefCell::new(HashMap::new());
}

pub fn install(mods: &Path) {
    herdr_shell::fork_kit::set("astrolabe", &mods.join(FOLDER), "kit.js");
    if let Some(app_home) = mods.parent() {
        herdr_shell::fork_kit::set_shared("astrolabe/", &app_home.join("shared"));
    }
}

/// Whether the mod uses the shared part `file`: it has a copy, or imports it from the kit.
pub fn has(found: &Found, file: &str) -> bool {
    found.dir.join(file).is_file() || imports(found, file)
}

/// Whether the mod imports the part `file` from the kit.
pub fn imports(found: &Found, file: &str) -> bool {
    let Some(bit) = PARTS.iter().position(|(part, _)| *part == file) else { return false };
    let uses = USES.with_borrow_mut(|uses| match uses.get(&found.dir) {
        Some((stamp, bits)) if *stamp == found.stamp => *bits,
        _ => {
            let bits = read(&found.dir);
            uses.insert(found.dir.clone(), (found.stamp, bits));
            bits
        }
    });
    uses & (1 << bit) != 0
}

fn read(dir: &Path) -> u8 {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path());
    files.filter(|path| path.extension().is_some_and(|e| e == "js"))
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .fold(0, |bits, source| bits | parts_in(&source))
}

/// The parts one file's `import { … } from "astrolabe"` or `import … from "astrolabe/<part>"` names.
fn parts_in(source: &str) -> u8 {
    let mut bits = 0;
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        if !code.starts_with("import ") && !code.starts_with("import{") && !code.starts_with("import*") {
            continue;
        }
        for (bit, (file, _)) in PARTS.iter().enumerate() {
            let stem = file.strip_suffix(".js").unwrap_or(file);
            for spec in [format!("astrolabe/{file}"), format!("astrolabe/{stem}")] {
                if code.contains(&format!("\"{spec}\"")) || code.contains(&format!("'{spec}'")) {
                    bits |= 1 << bit;
                }
            }
        }
    }
    for (at, _) in source.match_indices("astrolabe") {
        // Read backwards from the module's name, so that how the import is laid out doesn't matter.
        let quoted = |quote: char| source[..at].ends_with(quote) && source[at + "astrolabe".len()..].starts_with(quote);
        if !quoted('"') && !quoted('\'') {
            continue;
        }
        let Some(before) = source[..at - 1].trim_end().strip_suffix("from") else { continue };
        let Some((before, names)) = before.trim_end().strip_suffix('}').and_then(|s| s.rsplit_once('{')) else { continue };
        let Some(before) = before.trim_end().strip_suffix("import") else { continue };
        if before.lines().last().is_some_and(|line| !before.ends_with('\n') && line.contains("//")) {
            continue;
        }
        for name in without_comments(names).split(',').filter_map(|name| name.split_whitespace().next()) {
            for (bit, (_, exports)) in PARTS.iter().enumerate() {
                if exports.contains(&name) {
                    bits |= 1 << bit;
                }
            }
        }
    }
    bits
}

fn without_comments(names: &str) -> String {
    let lines: String = names.lines().flat_map(|line| [line.split("//").next().unwrap_or(""), "\n"]).collect();
    let mut pieces = lines.split("/*");
    let first = pieces.next().unwrap_or("").to_owned();
    pieces.fold(first, |kept, piece| kept + piece.split_once("*/").map_or("", |(_, after)| after))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(source: &str) -> Vec<&'static str> {
        let bits = parts_in(source);
        PARTS.iter().enumerate().filter(|(bit, _)| bits & (1 << bit) != 0).map(|(_, (file, _))| *file).collect()
    }

    #[test]
    fn a_mod_uses_the_parts_it_imports_from_the_kit() {
        assert_eq!(used("import { View } from \"gpui-kit\";\nimport {\n  TEXT, load as reads,\n  rows,\n} from 'astrolabe';\n"), ["actions.js", "rowkeys.js"]);
        assert_eq!(used("import { Filter, Find, headRow } from \"astrolabe\";"), ["rowfilter.js", "find.js", "toolbar.js"]);
        assert_eq!(used("import {\n  TEXT, // sizes, action\n  rows, // the list\n  /* keys */ commands,\n} from \"astrolabe\";"), ["actions.js", "rowkeys.js"]);
        assert_eq!(used("import{rows}from\"astrolabe\""), ["rowkeys.js"]);
        assert_eq!(used("import { View } from \"gpui-kit\"; import { Find } from \"astrolabe\";"), ["find.js"]);
        assert!(used("const name = \"astrolabe\"; const { rows } = {};").is_empty());
        assert!(used("import { TEXT, lift } from \"astrolabe\";").is_empty(), "sizes alone ask nothing of the app");
        assert!(used("// import { rows } from \"astrolabe\";\nimport { rows } from \"./mine.js\";\nimport { rows } from \"astrolabe-other\";").is_empty());
        assert_eq!(used("import { commands } from \"astrolabe/actions.js\";\nimport { Filter } from 'astrolabe/rowfilter';\n// import { Find } from \"astrolabe/find.js\";"), ["actions.js", "rowfilter.js"]);
    }

    #[test]
    fn an_edit_is_read_again() {
        let dir = std::env::temp_dir().join(format!("astrolabe-kit-uses-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut found = Found { dir: dir.clone(), hint: Default::default(), has_view: true, link_rules: [].into(), stamp: SystemTime::UNIX_EPOCH, manifest_error: None };
        std::fs::write(dir.join("main.js"), "import { TEXT } from \"astrolabe\";").unwrap();
        assert!(!has(&found, "rowkeys.js"));
        std::fs::write(dir.join("main.js"), "import { rows } from \"astrolabe\";").unwrap();
        found.stamp = SystemTime::now();
        assert!(has(&found, "rowkeys.js") && !has(&found, "find.js"));
        std::fs::write(dir.join("find.js"), "").unwrap();
        assert!(has(&found, "find.js") && !imports(&found, "find.js"), "its own copy counts too");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
