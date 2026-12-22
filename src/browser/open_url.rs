//! FORK(browser-links): links a program in a terminal opens. New local
//! terminals get `BROWSER=<app home>/bin/open-link.js`, which runs `herdr-app
//! open-url <url>`; that asks the window (`browser.open_link`), and the
//! `browser-links` mod decides, as for a click. Whatever goes wrong (no window,
//! no answer), the link opens with `/usr/bin/open`, as without `$BROWSER`.
//!
//! The script is both sh and JavaScript, and its name ends in `.js`: Vite and
//! Create React App run a `$BROWSER` that ends in `.js` with node, and hand
//! any other to `open -a`, which takes only apps. gh, Python and git run it.

use std::path::Path;

/// `herdr-app open-url <url>`.
pub const VERB: &str = "open-url";

/// The web link among a program's arguments: the last, since Vite passes its
/// own arguments first.
fn web_link(args: &[String]) -> Option<&str> {
    args.iter().rev().map(String::as_str).find(|a| is_web(a))
}

/// Whether `url` is an http(s) url.
fn is_web(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, rest)| !rest.is_empty() && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")))
}

/// `herdr-app open-url <url>`: 0 when the window took the link, else what `open` answers.
#[cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]
pub fn main(args: &[String]) -> i32 {
    use std::process::{Command, Stdio};
    if let Some(url) = web_link(args) {
        // `do` in its own process: it finds the calling terminal, and its answer is JSON nobody asked for.
        let asked = std::env::current_exe().and_then(|exe| {
            Command::new(exe)
                .args(["do", "browser.open_link", &serde_json::json!({ "url": url }).to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
        });
        if asked.is_ok_and(|s| s.success()) {
            return 0;
        }
    }
    // Not a web link (a file, `mailto:`), or no window to ask. An option would mean something else to `open`.
    let Some(target) = web_link(args).or(args.last().map(String::as_str)).filter(|a| !a.starts_with('-')) else {
        eprintln!("usage: herdr-app open-url <url>");
        return 2;
    };
    match Command::new("/usr/bin/open").arg(target).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("herdr-app: cannot run open: {e}");
            1
        }
    }
}

fn sh_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The script for the app at `exe` with its home at `home`. `None` when either
/// can't be written on one line.
pub fn script(exe: &str, home: &str) -> Option<String> {
    if exe.is_empty() || [exe, home].iter().any(|p| p.contains(['\n', '\r', '\u{2028}', '\u{2029}'])) {
        return None;
    }
    let (exe, home) = (sh_quoted(exe), sh_quoted(home));
    // Line 2 is all sh runs. To JavaScript it is a string and a comment.
    Some(format!(
        r#"#!/bin/sh
":" //; for url; do :; done; case "$url" in -*) exit 2;; esac; [ -x {exe} ] && exec /usr/bin/env HERDR_APP_HOME={home} {exe} {VERB} "$url"; exec /usr/bin/open "$url"
// Written by Herdr for each new terminal: links from programs open where Settings > Browser says.
import("node:child_process").then(({{ spawn }}) => {{
  spawn("/bin/sh", [process.argv[1], process.argv[process.argv.length - 1]], {{ stdio: "ignore" }});
}});
"#
    ))
}

/// Writes the script under `home` and returns its path for `$BROWSER`. `None`
/// when programs would misread the path (they split `$BROWSER` at spaces and
/// `:`, and Python fills in `%s`) or it can't be written.
#[cfg(unix)]
pub fn install(exe: &str, home: &Path) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let path = home.join("bin").join("open-link.js");
    let shown = path.to_str().filter(|p| !p.contains(|c: char| c.is_whitespace() || matches!(c, ':' | '%' | '\'' | '"' | '\\')))?.to_owned();
    let text = script(exe, home.to_str()?)?;
    if std::fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
        let written = std::fs::create_dir_all(path.parent()?).and_then(|()| crate::persist::write_atomic(&path, &text));
        if let Err(e) = written {
            tracing::warn!("browser: cannot write {}: {e}", path.display());
            return None;
        }
    }
    let mode = std::fs::metadata(&path).ok()?.permissions().mode();
    if mode & 0o777 != 0o700 && let Err(e) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)) {
        tracing::warn!("browser: cannot make {} runnable: {e}", path.display());
        return None;
    }
    Some(shown)
}

/// `BROWSER` for a new local terminal, unless Herdr itself was started with one.
/// Another Herdr's script (this one was started in its terminal) doesn't count.
#[cfg(all(target_os = "macos", feature = "browser-pane"))]
pub fn terminal_env() -> Option<(String, String)> {
    if std::env::var_os("BROWSER").is_some_and(|b| !b.is_empty() && !Path::new(&b).ends_with("bin/open-link.js")) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    Some(("BROWSER".to_owned(), install(exe.to_str()?, &crate::mods::app_dir())?))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn the_link_is_the_last_web_url() {
        assert_eq!(web_link(&strings(&["--open", "http://localhost:5173/"])), Some("http://localhost:5173/"));
        assert_eq!(web_link(&strings(&["https://a.test", "https://b.test"])), Some("https://b.test"));
        for none in [&["file:///tmp/a.html"][..], &["-a", "Calculator"], &["https://"], &[]] {
            assert_eq!(web_link(&strings(none)), None, "{none:?}");
        }
        assert!(is_web("HTTPS://a.test") && !is_web("javascript:alert(1)"));
    }

    #[test]
    fn the_script_hands_the_last_argument_to_the_app() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("herdr-open-link-{}", std::process::id()));
        // A quote and a space in the app's path: only the script's own path must be plain.
        let exe = home.join("It's an app");
        let out = home.join("out");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(&exe, format!("#!/bin/sh\nprintf '%s|' \"$HERDR_APP_HOME\" \"$@\" >'{}'\n", out.display())).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = install(exe.to_str().unwrap(), &home).unwrap();
        let url = "http://localhost:5173/?a=1&b=$(touch no)'\"";
        assert!(std::process::Command::new(&script).args(["--open", url]).status().unwrap().success());
        assert_eq!(std::fs::read_to_string(&out).unwrap(), format!("{}|open-url|{url}|", home.display()));
        // The script's own `open` must not read an option.
        assert_eq!(std::process::Command::new(&script).arg("-aCalculator").status().unwrap().code(), Some(2));
        // A second terminal finds it as it is.
        assert_eq!(install(exe.to_str().unwrap(), &home).as_deref(), Some(script.as_str()));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_home_programs_would_misread_gets_no_browser() {
        for home in ["/tmp/a b", "/tmp/a:b", "/tmp/a%sb"] {
            assert_eq!(install("/Apps/Herdr", Path::new(home)), None, "{home}");
        }
        assert_eq!(script("/Apps/He\nrdr", "/h"), None);
    }
}
