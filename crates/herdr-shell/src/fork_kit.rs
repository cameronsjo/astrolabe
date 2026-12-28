//! FORK(astrolabe-kit): one package every application may import by name, from a folder the host picks.
//! An application's modules are otherwise its own files and its manifest's Git packages, so code that
//! many applications share had to be copied into each. The kit joins the Git packages where they are
//! registered, and follows their rules: its own imports stay in its folder, and each version of an
//! application gets its own copy of its modules, as it had with files of its own.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::dependencies::MaterializedDependency;

thread_local! {
    static KIT: RefCell<Option<(String, PathBuf, String)>> = const { RefCell::new(None) };
}

/// Lets every application loaded on this thread from now on import `name`, which is `entry` in `root`.
pub fn set(name: &str, root: &Path, entry: &str) {
    KIT.set(Some((name.to_owned(), root.to_path_buf(), entry.to_owned())));
}

/// Adds the kit to an application's packages. One of its own with that name stays.
/// Without the folder the import fails as any unknown name does.
pub(crate) fn add(mut packages: BTreeMap<String, MaterializedDependency>) -> BTreeMap<String, MaterializedDependency> {
    KIT.with_borrow(|kit| {
        let Some((name, root, entry)) = kit else { return };
        let Ok(root) = root.canonicalize() else { return };
        packages.entry(name.clone()).or_insert_with(|| MaterializedDependency { entry: root.join(entry), root });
    });
    packages
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShellRuntime;

    fn write(root: &Path, file: &str, source: &str) {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, source).unwrap();
    }

    #[test]
    fn an_application_imports_the_kit_and_sees_an_edit_to_it() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root, "kit/kit.js", "export * from './part.js';");
        write(root, "kit/part.js", "export const word = 'one'; export const state = {};");
        // What each application read comes back as the error it stops with.
        const MAIN: &str = "import { word, state } from 'kit'; state.n = (state.n ?? 0) + 1; throw new Error(`read ${word} ${state.n}`);";
        write(root, "a/main.js", MAIN);
        write(root, "b/main.js", MAIN);
        let runtime = ShellRuntime::new_isolated().unwrap();
        let read = |name: &str| runtime.load_app(&root.join(name), "main.js").err().unwrap().to_string();
        assert!(read("a").contains("cannot resolve module `kit`"), "no kit was named yet");
        set("kit", &root.join("kit"), "kit.js");
        write(root, "a/main.js", &format!("{MAIN} // edited"));
        assert!(read("a").contains("read one 1"), "{}", read("a"));
        assert!(read("b").contains("read one 1"), "each application has its own copy of the kit's state: {}", read("b"));
        write(root, "kit/part.js", "export const word = 'second'; export const state = {};");
        assert!(read("a").contains("read second 1"), "{}", read("a"));
        write(root, "secret.js", "export const word = 'outside';");
        write(root, "kit/part.js", "export { word } from '../secret.js'; export const state = {};");
        assert!(read("a").contains("resolves outside"), "the kit's own imports stay in its folder: {}", read("a"));
        assert!(!root.join("a/node_modules").exists(), "nothing is written into the application");
    }
}
