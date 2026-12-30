//! FORK(mod-kit): one package every application may import by name, from a folder the host picks.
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
    static SHARED: RefCell<Option<(String, PathBuf)>> = const { RefCell::new(None) };
}

/// Lets every application loaded on this thread from now on import `name`, which is `entry` in `root`.
pub fn set(name: &str, root: &Path, entry: &str) {
    KIT.set(Some((name.to_owned(), root.to_path_buf(), entry.to_owned())));
}

/// Lets every application loaded on this thread import `<prefix><helper>` from `root/<helper>.js`.
pub fn set_shared(prefix: &str, root: &Path) {
    SHARED.set(Some((prefix.to_owned(), root.to_path_buf())));
}

/// Canonical `(prefix, root)` for shared QuickJS helper modules (`SharedJsModules`).
pub(crate) fn shared() -> Option<(String, PathBuf)> {
    SHARED.with_borrow(|slot| {
        let (prefix, root) = slot.as_ref()?;
        Some((prefix.clone(), root.canonicalize().ok()?))
    })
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

    #[test]
    fn shared_js_modules_isolate_per_app_evaluation_and_track_hot_reload_sources() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root, "shared/tokens.js", "export const BODY = 13;");
        write(
            root,
            "shared/actions.js",
            "import { BODY } from './tokens.js'; export const state = { count: 0 }; export const bump = () => `${BODY}:${++state.count}`;",
        );
        const APP: &str = "import { bump } from 'astrolabe/actions.js'; import { BODY } from 'astrolabe/tokens'; throw new Error(`got ${bump()}/${BODY}`);";
        write(root, "mod-a/main.js", APP);
        write(root, "mod-b/main.js", APP);

        let runtime = ShellRuntime::new_isolated().unwrap();
        set_shared("astrolabe/", &root.join("shared"));

        let run = |dir: &str| runtime.load_app(&root.join(dir), "main.js").err().unwrap().to_string();
        let a1 = run("mod-a");
        let b1 = run("mod-b");
        assert!(a1.contains("got 13:1/13"), "mod-a isolated evaluation: {a1}");
        assert!(b1.contains("got 13:1/13"), "mod-b gets its own module evaluation (no cross-mod state bleed): {b1}");

        // Hot-reload: editing transitive shared/tokens.js invalidates source cache and reloads new values.
        write(root, "shared/tokens.js", "export const BODY = 15;");
        let a2 = run("mod-a");
        assert!(a2.contains("got 15:1/15"), "shared module edit seen on reload: {a2}");

        // Traversal outside shared/ is rejected.
        write(root, "outside.js", "export const x = 1;");
        write(root, "mod-escape/main.js", "import { x } from 'astrolabe/../outside.js';");
        let esc = run("mod-escape");
        assert!(esc.contains("resolves outside"), "traversal blocked: {esc}");
    }
}
