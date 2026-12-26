//! `browser.markdown` (CAM-2836): the page as markdown. `markdown.js` runs in
//! the engine's isolated world and converts the page's DOM; this side picks
//! the scope, checks the answer and puts front matter on top. The front
//! matter's address is Herdr's own record of the page, never the page's word.
#![cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The converter, an arrow function taking the scope.
const CONVERTER: &str = include_str!("markdown.js");

/// The main scope's script: Defuddle on an inert copy of the page, our pass
/// and final check, and `CONVERTER` as the fallback. `markdown-script.js` has
/// three placeholders; `main_script` fills them, and the bun test
/// (`scripts/fork/browser-markdown.test.ts`) fills them the same way.
const MAIN_SCRIPT: &str = include_str!("markdown-script.js");
const MAIN: &str = include_str!("markdown-main.js");
/// Vendored by `scripts/fork/vendor-defuddle`; `defuddle/SOURCE.md` pins it.
const DEFUDDLE: &str = include_str!("defuddle/index.full.js");

/// What part of the page becomes markdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The article: the page's frame (nav, footers, ads, share rows) dropped.
    Main,
    /// Everything visible.
    Page,
    /// What the person selected.
    Selection,
}

impl Scope {
    pub fn name(self) -> &'static str {
        match self {
            Scope::Main => "main",
            Scope::Page => "page",
            Scope::Selection => "selection",
        }
    }

    /// `scope` from a command's args; missing means `main`.
    pub fn from_args(args: &Value) -> Result<Scope, String> {
        match args.get("scope") {
            None | Some(Value::Null) => Ok(Scope::Main),
            Some(Value::String(s)) => match s.as_str() {
                "main" => Ok(Scope::Main),
                "page" => Ok(Scope::Page),
                "selection" => Ok(Scope::Selection),
                other => Err(format!("browser.markdown: scope {other:?} is not \"main\", \"page\" or \"selection\"")),
            },
            Some(_) => Err("browser.markdown: scope must be \"main\", \"page\" or \"selection\"".to_owned()),
        }
    }
}

/// Where a converted page goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The clipboard.
    Copy,
    /// A new file in the clips folder.
    File,
    /// A new file in the clips folder, opened in the Doc pane.
    Doc,
    /// A new file in the clips folder, handed to a new agent in a project
    /// (`astrolabe-projects`' `clip` command starts it).
    Agent,
}

impl Target {
    pub fn name(self) -> &'static str {
        match self {
            Target::Copy => "copy",
            Target::File => "file",
            Target::Doc => "doc",
            Target::Agent => "agent",
        }
    }

    /// `to` from a command's args; missing means `copy`.
    pub fn from_args(args: &Value) -> Result<Target, String> {
        match args.get("to") {
            None | Some(Value::Null) => Ok(Target::Copy),
            Some(Value::String(s)) => match s.as_str() {
                "copy" => Ok(Target::Copy),
                "file" => Ok(Target::File),
                "doc" => Ok(Target::Doc),
                "agent" => Ok(Target::Agent),
                other => Err(format!("browser.markdown: to {other:?} is not \"copy\", \"file\", \"doc\" or \"agent\"")),
            },
            Some(_) => Err("browser.markdown: to must be \"copy\", \"file\", \"doc\" or \"agent\"".to_owned()),
        }
    }
}

/// For `to: "agent"`: the `astrolabe-projects` command that starts the new agent,
/// `clip:<project>:<grant>:<shown>` (the window adds `:<check>`, `path_check` of the saved file), from the `project`, `grant` and `shown` args (what
/// the menu's row showed; the projects mod checks them against its own parse of
/// projects.json, as a palette start). Only the shape is checked here.
pub fn agent_command(args: &Value) -> Result<String, String> {
    let field = |k: &str| args.get(k).and_then(Value::as_str).ok_or_else(|| format!("browser.markdown: to \"agent\" needs {k}"));
    let (project, grant, shown) = (field("project")?, field("grant")?, field("shown")?);
    let name_ok = (1..=40).contains(&project.len()) && project.trim() == project && project.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ' ' | '-'));
    if !name_ok {
        return Err("browser.markdown: project must be a projects.json name (letters, digits, . _ - and spaces)".to_owned());
    }
    if grant.len() != 8 || !grant.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("browser.markdown: grant must be 8 lowercase hex digits".to_owned());
    }
    let shown_ok = shown.len() > 1 && shown.len() <= 12_001 && shown.starts_with('=') && shown[1..].bytes().all(|b| b.is_ascii_alphanumeric() || b"%._~!*'()-".contains(&b));
    if !shown_ok {
        return Err("browser.markdown: shown must be what the projects list showed (=<encoded fields>)".to_owned());
    }
    Ok(format!("clip:{project}:{grant}:{shown}"))
}

/// FNV-1a over a path's UTF-16 units, as `astrolabe-projects/projects.js` `fnv` (a JS
/// string's `charCodeAt`): ties the `clip` command to the file it hands over, so a page
/// saved by another browser at the same moment is never the one an agent gets.
pub fn path_check(path: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for unit in path.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

/// The clips folder: the setting (`~/` is `home`), else `~/Documents/Clips`.
/// A relative setting is refused: there is no folder it would be relative to.
pub fn clips_folder(setting: Option<&str>, home: &Path) -> Result<PathBuf, String> {
    match setting.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(home.join("Documents").join("Clips")),
        Some("~") => Ok(home.to_path_buf()),
        Some(s) if s.starts_with("~/") => Ok(home.join(&s[2..])),
        Some(s) if Path::new(s).is_absolute() => Ok(PathBuf::from(s)),
        Some(s) => Err(format!("browser.clips_folder {s:?} is not an absolute path or ~/…")),
    }
}

/// A file name from a page title: lowercase words joined by `-`, at most 80
/// characters and 120 bytes (APFS allows 255), never empty, never hidden,
/// never a path.
pub fn file_stem(title: &str) -> String {
    let mut out = String::new();
    for ch in title.chars().flat_map(char::to_lowercase) {
        let next = if ch.is_alphanumeric() {
            ch
        } else if !out.is_empty() && !out.ends_with('-') {
            '-'
        } else {
            continue;
        };
        if out.chars().count() >= 80 || out.len() + next.len_utf8() > 120 {
            break;
        }
        out.push(next);
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "page".to_owned() } else { out.to_owned() }
}

/// Validates an optional explicit output path for `browser.markdown` (`to: "file"` or `"doc"`).
/// Expands `~/` against `home`, rejects bare `~`, relative paths, `..`, control chars,
/// and any extension other than `.md` or `.markdown` (case-insensitive).
pub fn resolve_output_path(raw: Option<&str>, to: Target, home: &Path) -> Result<Option<PathBuf>, String> {
    let Some(raw) = raw else { return Ok(None) };
    if !matches!(to, Target::File | Target::Doc) {
        return Err(format!("browser.markdown: path is only allowed with to \"file\" or \"doc\", not \"{}\"", to.name()));
    }
    if raw.is_empty() || raw.chars().any(char::is_control) {
        return Err("browser.markdown: path must be a non-empty path without control characters".to_owned());
    }
    if raw == "~" {
        return Err("browser.markdown: path must be a .md or .markdown file, not bare \"~\"".to_owned());
    }
    let (expanded, rel_check) = match raw.strip_prefix("~/") {
        Some(rest) if !rest.is_empty() => {
            if rest.starts_with('/') || rest.starts_with('\\') || Path::new(rest).is_absolute() {
                return Err(format!("browser.markdown: path {raw:?} must not start with an absolute path after ~/"));
            }
            (home.join(rest), Path::new(rest))
        }
        Some(_) => return Err("browser.markdown: path after ~/ must not be empty".to_owned()),
        None => (PathBuf::from(raw), Path::new(raw)),
    };
    if !expanded.is_absolute() {
        return Err(format!("browser.markdown: path {raw:?} must be absolute or start with ~/"));
    }
    if rel_check.components().any(|c| matches!(c, std::path::Component::ParentDir))
        || expanded.components().any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(format!("browser.markdown: path {raw:?} must not contain '..'"));
    }
    if raw.ends_with('/') || raw.ends_with('\\') {
        return Err(format!("browser.markdown: path {raw:?} must name a .md or .markdown file"));
    }
    let ext_ok = expanded
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"));
    if !ext_ok || expanded.file_stem().is_none_or(|s| s.is_empty()) {
        return Err(format!("browser.markdown: path {raw:?} must end in .md or .markdown"));
    }
    Ok(Some(expanded))
}

/// Writes `text` to the explicit file `path`, creating parent directories (`0o700` on unix),
/// refusing final-component symlinks (`symlink_metadata` + `O_NOFOLLOW` on unix) and existing files
/// (`create_new(true)`, `0o600` on unix). System-prefix symlinked ancestors such as macOS
/// `/tmp` -> `/private/tmp` are intentionally allowed.
pub fn save_at(path: &Path, text: &str) -> Result<PathBuf, String> {
    use std::io::Write as _;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| format!("browser.markdown: path {} has no parent directory", path.display()))?;
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    let mut file = std::fs::OpenOptions::new();
    file.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        folder.mode(0o700);
        file.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    folder.create(parent).map_err(|e| format!("couldn't make folder {}: {e}", parent.display()))?;
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => return Err(format!("couldn't write {}: file already exists", path.display())),
        Err(e) => return Err(format!("couldn't check {}: {e}", path.display())),
    }
    let mut f = file.open(path).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
    if let Err(e) = f.write_all(text.as_bytes()) {
        drop(f);
        let _ = std::fs::remove_file(path);
        return Err(format!("couldn't write {}: {e}", path.display()));
    }
    Ok(path.to_path_buf())
}

/// Writes `text` to a new file in `dir` named after `title`, never over
/// another file: `name.md`, `name-2.md`, … Makes `dir` first.
pub fn save(dir: &Path, title: &str, text: &str) -> Result<PathBuf, String> {
    use std::io::Write as _;
    // Folders it makes and files it writes are the person's alone, like the app home.
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    let mut file = std::fs::OpenOptions::new();
    file.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        folder.mode(0o700);
        file.mode(0o600);
    }
    folder.create(dir).map_err(|e| format!("couldn't make the clips folder {}: {e}", dir.display()))?;
    let stem = file_stem(title);
    for n in 1..1000 {
        let path = dir.join(if n == 1 { format!("{stem}.md") } else { format!("{stem}-{n}.md") });
        match file.open(&path) {
            Ok(mut f) => {
                f.write_all(text.as_bytes()).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("couldn't write {}: {e}", path.display())),
        }
    }
    Err(format!("{stem}.md and 998 numbered copies already exist in {}", dir.display()))
}

/// The script body the engine runs (WebKit's `callAsyncJavaScript`): it
/// answers a JSON string, as the engine's other isolated-world calls do.
pub fn script(scope: Scope) -> String {
    if scope == Scope::Main {
        return main_script();
    }
    format!(
        "try {{ const r = ({CONVERTER})({scope:?}); const d = new Date(); r.clipped = `${{d.getFullYear()}}-${{String(d.getMonth() + 1).padStart(2, \"0\")}}-${{String(d.getDate()).padStart(2, \"0\")}}`; return JSON.stringify(r); }} catch (e) {{ return JSON.stringify({{ error: String(e && e.message || e) }}); }}",
        scope = scope.name()
    )
}

/// The main scope's script. The bundle goes in last, so no placeholder is
/// ever looked for inside it.
fn main_script() -> String {
    MAIN_SCRIPT.replacen("/*@MAIN@*/", MAIN, 1).replacen("/*@BUILTIN@*/", CONVERTER, 1).replacen("/*@DEFUDDLE@*/", DEFUDDLE, 1)
}

/// A converted page, ready for the clipboard or a file.
#[derive(Debug, PartialEq, Eq)]
pub struct Converted {
    pub text: String,
    /// The page title, one plain line (may be empty): the file's name.
    pub title: String,
    pub words: usize,
    pub truncated: bool,
}

/// The converter's answer as a markdown document: front matter (title, the
/// page's address from Herdr's record, the day it was clipped), then the
/// body. An answer that isn't the converter's shape is an error.
pub fn document(answer: Result<Value, String>, url: &str) -> Result<Converted, String> {
    let v = answer?;
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        return Err(e.to_owned());
    }
    if let Some(via) = v.get("via").and_then(Value::as_str) {
        let why = v.get("why").and_then(Value::as_str).unwrap_or("");
        tracing::debug!("browser.markdown: converted via {} {}", super::log_safe(via), super::log_safe(why));
    }
    let body = v.get("markdown").and_then(Value::as_str).filter(|m| !m.trim().is_empty()).ok_or("the page has no text to convert")?;
    let title = v.get("title").and_then(Value::as_str).map(scalar).unwrap_or_default();
    let clipped = v.get("clipped").and_then(Value::as_str).filter(|d| is_date(d));
    let mut front = String::from("---\n");
    if !title.is_empty() {
        front.push_str(&format!("title: {}\n", quoted(&title)));
    }
    let url = without_userinfo(&scalar(url));
    if !url.is_empty() {
        front.push_str(&format!("source: {}\n", quoted(&url)));
    }
    if let Some(d) = clipped {
        front.push_str(&format!("clipped: {d}\n"));
    }
    // Nothing to say: no front matter at all.
    let front = if front == "---\n" { String::new() } else { front + "---\n\n" };
    let truncated = v.get("truncated").and_then(Value::as_bool).unwrap_or(false);
    Ok(Converted { words: body.split_whitespace().count(), text: front + body.trim() + "\n", title, truncated })
}

/// One line of plain text: control and invisible characters dropped, so a
/// page title can't break out of its front-matter line.
fn scalar(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() && !super::hidden(*c)).collect::<String>().trim().to_owned()
}

/// The address without a `user:password@`, which the copy has no reason to carry.
fn without_userinfo(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_owned() };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest[..end].rfind('@') {
        Some(at) => format!("{scheme}://{}", &rest[at + 1..]),
        None => url.to_owned(),
    }
}

/// A YAML double-quoted scalar. JSON's string syntax is one.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

fn is_date(d: &str) -> bool {
    let b = d.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// The toast after a copy.
pub fn copied_note(c: &Converted) -> String {
    let words = if c.words == 1 { "1 word".to_owned() } else { format!("{} words", c.words) };
    if c.truncated { format!("{words}, cut at a million characters") } else { words }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    #[test]
    fn the_main_script_is_markdown_script_filled_with_the_three_files() {
        let s = script(Scope::Main);
        assert!(!s.contains("/*@MAIN@*/") && !s.contains("/*@BUILTIN@*/") && !s.contains("/*@DEFUDDLE@*/"));
        assert!(s.contains(DEFUDDLE) && s.contains(MAIN) && s.contains(CONVERTER));
        assert!(s.starts_with(&MAIN_SCRIPT[..MAIN_SCRIPT.find("/*@DEFUDDLE@*/").unwrap()]));
        assert!(s.contains("return JSON.stringify(r);"));
    }

    #[test]
    fn page_and_selection_scripts_carry_no_bundle() {
        for scope in [Scope::Page, Scope::Selection] {
            let s = script(scope);
            assert!(!s.contains(MAIN) && s.len() < DEFUDDLE.len() / 10, "{scope:?}");
        }
    }

    #[test]
    fn the_vendored_bundle_hashes_to_source_md() {
        let digest = Sha256::digest(DEFUDDLE.as_bytes());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let source = include_str!("defuddle/SOURCE.md");
        assert!(source.contains(&format!("| sha256 | `{hex}` |")), "index.full.js is {hex}; SOURCE.md pins another hash");
    }

    #[test]
    fn a_debug_line_never_needs_the_via_fields() {
        let answer = json!({ "title": "T", "markdown": "x", "via": "builtin", "why": "no article" });
        assert_eq!(document(Ok(answer), "").unwrap().text, "---\ntitle: \"T\"\n---\n\nx\n");
    }

    #[test]
    fn scope_defaults_to_main_and_refuses_others() {
        assert_eq!(Scope::from_args(&json!({})), Ok(Scope::Main));
        assert_eq!(Scope::from_args(&json!({ "scope": "page" })), Ok(Scope::Page));
        assert_eq!(Scope::from_args(&json!({ "scope": "selection" })), Ok(Scope::Selection));
        assert!(Scope::from_args(&json!({ "scope": "all" })).is_err());
        assert!(Scope::from_args(&json!({ "scope": 1 })).is_err());
    }

    #[test]
    fn the_script_calls_the_converter_with_the_scope() {
        let s = script(Scope::Selection);
        assert!(s.contains("(\"selection\")"));
        assert!(s.starts_with("try {"));
        assert!(s.contains("JSON.stringify(r)"));
    }

    #[test]
    fn front_matter_carries_title_source_and_date() {
        let answer = json!({ "title": "Tuning \"Postgres\"", "markdown": "# Tuning\n\nThree changes.", "clipped": "2026-12-10" });
        let c = document(Ok(answer), "https://a.test/p?q=1").unwrap();
        assert_eq!(c.text, "---\ntitle: \"Tuning \\\"Postgres\\\"\"\nsource: \"https://a.test/p?q=1\"\nclipped: 2026-12-10\n---\n\n# Tuning\n\nThree changes.\n");
        assert_eq!(c.words, 4);
        assert!(!c.truncated);
    }

    #[test]
    fn a_title_cannot_break_its_line() {
        let answer = json!({ "title": "a\n---\nevil: 1\u{202e}", "markdown": "x" });
        let c = document(Ok(answer), "").unwrap();
        assert_eq!(c.text, "---\ntitle: \"a---evil: 1\"\n---\n\nx\n");
    }

    #[test]
    fn the_source_drops_userinfo() {
        assert_eq!(without_userinfo("https://u:p@a.test/x@y?q=a@b"), "https://a.test/x@y?q=a@b");
        assert_eq!(without_userinfo("https://a.test/x"), "https://a.test/x");
        assert_eq!(without_userinfo("about:blank"), "about:blank");
    }

    #[test]
    fn a_bad_date_is_left_out() {
        let c = document(Ok(json!({ "markdown": "x", "clipped": "2026-12-10\nevil: 1" })), "").unwrap();
        assert_eq!(c.text, "x\n");
    }

    #[test]
    fn errors_and_empty_pages_are_errors() {
        assert_eq!(document(Ok(json!({ "error": "nothing is selected on the page" })), ""), Err("nothing is selected on the page".to_owned()));
        assert!(document(Ok(json!({ "markdown": "  " })), "").is_err());
        assert!(document(Ok(Value::Null), "").is_err());
        assert_eq!(document(Err("gone".to_owned()), ""), Err("gone".to_owned()));
    }

    #[test]
    fn target_defaults_to_copy() {
        assert_eq!(Target::from_args(&json!({})), Ok(Target::Copy));
        assert_eq!(Target::from_args(&json!({ "to": "doc" })), Ok(Target::Doc));
        assert_eq!(Target::from_args(&json!({ "to": "file" })), Ok(Target::File));
        assert_eq!(Target::from_args(&json!({ "to": "agent" })), Ok(Target::Agent));
        assert!(Target::from_args(&json!({ "to": "mail" })).is_err());
    }

    #[test]
    fn an_agent_start_names_a_project_its_grant_and_what_was_shown() {
        let ok = json!({ "project": "herdr app", "grant": "0123abcd", "shown": "=%5B%22claude%22%5D" });
        assert_eq!(agent_command(&ok).as_deref(), Ok("clip:herdr app:0123abcd:=%5B%22claude%22%5D"));
        let with = |k: &str, v: Value| {
            let mut a = ok.clone();
            a[k] = v;
            agent_command(&a)
        };
        assert!(with("project", json!("a:b")).is_err());
        assert!(with("project", json!("")).is_err());
        assert!(with("project", json!(" app")).is_err());
        assert!(with("project", json!("x".repeat(41))).is_err());
        assert!(with("grant", json!("0123ABCD")).is_err());
        assert!(with("grant", json!("0123abc")).is_err());
        assert!(with("shown", json!("[\"claude\"]")).is_err());
        assert!(with("shown", json!("=a:b")).is_err());
        assert!(with("shown", json!("=")).is_err());
        assert!(agent_command(&json!({ "project": "a", "grant": "0123abcd" })).is_err());
    }

    #[test]
    fn the_path_check_is_fnv_1a_over_utf16_units() {
        // Values from projects.js fnv (node): ASCII, and a path outside the BMP.
        assert_eq!(path_check(""), "811c9dc5");
        assert_eq!(path_check("/h/Clips/page.md"), "752dd7d3");
        assert_eq!(path_check("/h/Clips/caf\u{e9}-\u{1f600}.md"), "658ac91b");
    }

    #[test]
    fn the_clips_folder_is_absolute() {
        let home = Path::new("/Users/me");
        if cfg!(windows) {
            return; // "/tmp/c" isn't absolute there; the feature is macOS-only
        }
        assert_eq!(clips_folder(None, home), Ok(PathBuf::from("/Users/me/Documents/Clips")));
        assert_eq!(clips_folder(Some("  "), home), Ok(PathBuf::from("/Users/me/Documents/Clips")));
        assert_eq!(clips_folder(Some("~/Vault/Clips"), home), Ok(PathBuf::from("/Users/me/Vault/Clips")));
        assert_eq!(clips_folder(Some("/tmp/c"), home), Ok(PathBuf::from("/tmp/c")));
        assert!(clips_folder(Some("Clips"), home).is_err());
    }

    #[test]
    fn file_stems_are_plain() {
        assert_eq!(file_stem("Tuning Postgres for small boxes"), "tuning-postgres-for-small-boxes");
        assert_eq!(file_stem("../../etc/passwd"), "etc-passwd");
        assert_eq!(file_stem(".hidden"), "hidden");
        assert_eq!(file_stem("  ¿?  "), "page");
        assert_eq!(file_stem("Café — Ünïcode"), "café-ünïcode");
        assert!(file_stem(&"a".repeat(500)).chars().count() <= 80);
        assert!(file_stem(&"\u{20000}".repeat(80)).len() <= 120);
    }

    #[test]
    fn save_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("herdr-clips-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = save(&dir, "Same title", "one").unwrap();
        let b = save(&dir, "Same title", "two").unwrap();
        assert_eq!(a.file_name().unwrap(), "same-title.md");
        assert_eq!(b.file_name().unwrap(), "same-title-2.md");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_note_counts_words() {
        let c = Converted { text: String::new(), title: String::new(), words: 1240, truncated: false };
        assert_eq!(copied_note(&c), "1240 words");
        assert_eq!(copied_note(&Converted { words: 1, ..c }), "1 word");
    }

    #[test]
    fn resolve_output_path_validates_target_and_shape() {
        let home = Path::new("/Users/me");
        if cfg!(windows) {
            return;
        }
        assert_eq!(resolve_output_path(None, Target::Copy, home), Ok(None));
        assert_eq!(resolve_output_path(Some("/tmp/out.md"), Target::File, home), Ok(Some(PathBuf::from("/tmp/out.md"))));
        assert_eq!(resolve_output_path(Some("~/notes/out.MARKDOWN"), Target::Doc, home), Ok(Some(PathBuf::from("/Users/me/notes/out.MARKDOWN"))));
        assert!(resolve_output_path(Some("/tmp/out.md"), Target::Copy, home).is_err());
        assert!(resolve_output_path(Some("/tmp/out.md"), Target::Agent, home).is_err());
        assert!(resolve_output_path(Some("relative.md"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("~"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("~/"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("~//tmp/out.md"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("/tmp/../out.md"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("~/../out.md"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("/tmp/out.txt"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("/tmp/.md"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("/tmp/out\n.md"), Target::File, home).is_err());
        assert!(resolve_output_path(Some("/tmp/dir/"), Target::File, home).is_err());
    }

    #[test]
    fn save_at_creates_private_new_file_and_refuses_existing_or_symlink() {
        let dir = std::env::temp_dir().join(format!("herdr-save-at-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let nested = dir.join("sub").join("clip.md");
        let saved = save_at(&nested, "hello").unwrap();
        assert_eq!(saved, nested);
        assert_eq!(std::fs::read_to_string(&nested).unwrap(), "hello");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&nested).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // Existing file refused.
        assert!(save_at(&nested, "overwrite").is_err());
        assert_eq!(std::fs::read_to_string(&nested).unwrap(), "hello");
        // Symlink refused (including dangling symlink).
        #[cfg(unix)]
        {
            let link = dir.join("link.md");
            std::os::unix::fs::symlink(dir.join("target.md"), &link).unwrap();
            assert!(save_at(&link, "via link").is_err());
            assert!(!dir.join("target.md").exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
