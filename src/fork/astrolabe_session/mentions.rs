//! FORK(astrolabe-session): Composer `@` file-mention extraction, bounded
//! workspace file scanning with short-lived caching, fuzzy ranking, and
//! clipboard paste attachment staging.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Maximum directory recursion depth when scanning `cwd` for `@` mentions.
pub const MAX_SCAN_DEPTH: usize = 6;

/// Maximum number of files collected in a single bounded `cwd` scan.
pub const MAX_SCAN_FILES: usize = 400;

/// Maximum number of directories visited in a single bounded `cwd` scan.
pub const MAX_SCAN_DIRS: usize = 500;

/// Maximum number of directory entries inspected in a single bounded `cwd` scan.
pub const MAX_SCAN_ENTRIES: usize = 4_000;

/// Maximum number of ranked `@` mention candidates shown in the popup.
pub const MAX_MENTION_RESULTS: usize = 8;

/// Short in-memory TTL for cached `cwd` file lists.
const CACHE_TTL: Duration = Duration::from_secs(10);

/// Maximum distinct `cwd` entries kept in the cache.
const MAX_CACHED_CWDS: usize = 8;

/// Directory names skipped during bounded workspace scanning.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".worktrees",
    ".next",
    ".nuxt",
    ".cache",
    ".turbo",
    ".parcel-cache",
    ".svelte-kit",
    ".venv",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".gradle",
    ".zig-cache",
    "zig-out",
    "__pycache__",
];

/// Active `@<query>` token at the end of the composer input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveMention {
    /// Byte offset of the leading `@` in the composer string.
    pub start: usize,
    /// Query substring immediately following `@` (may be empty right after typing `@`).
    pub query: String,
}

/// Extracts an active `@<query>` token at the end of `text`, when `@` is
/// preceded by start-of-string or whitespace and `<query>` contains no
/// whitespace.
pub fn active_mention_token(text: &str) -> Option<ActiveMention> {
    if text.is_empty() {
        return None;
    }
    // Find the last whitespace boundary; the active token is the trailing non-whitespace run.
    let token_start = text
        .rfind(char::is_whitespace)
        .map(|idx| idx + text[idx..].chars().next().map_or(0, char::len_utf8))
        .unwrap_or(0);
    let token = &text[token_start..];
    let query = token.strip_prefix('@')?;
    // Ignore nested `@` inside the query (e.g. `@foo@bar`).
    if query.contains('@') {
        return None;
    }
    Some(ActiveMention { start: token_start, query: query.to_owned() })
}

/// Replaces the active trailing `@<query>` token in `text` with `@<path> `.
pub fn replace_active_mention(text: &str, path: &str) -> String {
    if let Some(m) = active_mention_token(text) {
        let mut out = String::with_capacity(m.start + path.len() + 2);
        out.push_str(&text[..m.start]);
        out.push('@');
        out.push_str(path);
        out.push(' ');
        out
    } else {
        format!("{text}@{path} ")
    }
}

/// Files dropped on Chat, as the mentions typed for them: from `cwd` where they are in it, else whole.
/// None when one is on another machine than the agent, or has a character that hides, breaks a line or ends the quotes:
/// it would read as another file's name, or as words of the person's own.
pub fn dropped_mentions(dropped: &herdr_shell::DraggedPaths, cwd: Option<&str>) -> Option<String> {
    if dropped.on.is_some() || dropped.paths.is_empty() {
        return None;
    }
    let mut out = String::new();
    for path in &dropped.paths {
        // `@"a (agent)"` is an agent's.
        if path.ends_with(" (agent)") || path.chars().any(|c| c == '"' || c.is_control() || crate::fork::astrolabe_card::hidden(c)) {
            return None;
        }
        let inside = cwd.map(|cwd| cwd.trim_end_matches(['/', '\\'])).filter(|cwd| !cwd.is_empty()).and_then(|cwd| path.strip_prefix(cwd)?.strip_prefix(['/', '\\']));
        let path = inside.filter(|rest| !rest.is_empty()).unwrap_or(path);
        // "@~/a" is the home folder, and "@agent-a" an agent.
        let odd = !path.starts_with(['/', '\\']) && (path.starts_with("agent-") || path.starts_with(|c: char| !c.is_alphanumeric() && !"._".contains(c)));
        let path = if odd { format!("./{path}") } else { path.to_owned() };
        // A name with a space ends at it unless it is in quotes.
        out += &if path.contains(char::is_whitespace) { format!("@\"{path}\" ") } else { format!("@{path} ") };
    }
    Some(out)
}

fn should_skip_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

/// Scans `cwd` up to `max_depth` levels and `max_files` files, skipping
/// version-control, build, hidden-build directories, and all symlinks, with
/// hard caps on visited directories and inspected entries.
/// Returns sorted forward-slash relative paths.
pub fn scan_files(cwd: &Path, max_depth: usize, max_files: usize) -> Vec<String> {
    scan_files_with_limits(cwd, max_depth, max_files, MAX_SCAN_DIRS, MAX_SCAN_ENTRIES)
}

/// Bounded workspace scanner with explicit directory and entry inspection caps.
pub fn scan_files_with_limits(
    cwd: &Path,
    max_depth: usize,
    max_files: usize,
    max_dirs: usize,
    max_entries: usize,
) -> Vec<String> {
    if max_files == 0 || max_dirs == 0 || max_entries == 0 || !cwd.is_dir() {
        return Vec::new();
    }
    let mut results = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(cwd.to_path_buf(), 0)];
    let mut dirs_visited = 0usize;
    let mut entries_inspected = 0usize;

    while let Some((dir, depth)) = stack.pop() {
        if results.len() >= max_files || dirs_visited >= max_dirs || entries_inspected >= max_entries {
            break;
        }
        dirs_visited += 1;
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs = Vec::new();
        let mut files = Vec::new();

        for entry in entries.flatten() {
            if entries_inspected >= max_entries {
                break;
            }
            entries_inspected += 1;
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            // Never follow symlinks.
            if ft.is_symlink() {
                continue;
            }
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if ft.is_dir() {
                if depth < max_depth && !should_skip_dir(name) {
                    subdirs.push(entry.path());
                }
            } else if ft.is_file() {
                if name == ".DS_Store" {
                    continue;
                }
                if let Ok(rel) = entry.path().strip_prefix(cwd) {
                    let normalized = rel.to_string_lossy().replace('\\', "/");
                    files.push(normalized);
                }
            }
        }

        files.sort();
        for f in files {
            results.push(f);
            if results.len() >= max_files {
                break;
            }
        }
        if results.len() < max_files && dirs_visited < max_dirs && entries_inspected < max_entries {
            subdirs.sort();
            // Push in reverse so lexicographically earlier dirs are popped first.
            for sub in subdirs.into_iter().rev() {
                stack.push((sub, depth + 1));
            }
        }
    }

    results.sort();
    results
}

/// Computes a fuzzy match score for `query` against `candidate` (case-insensitive
/// subsequence). Higher is better; `None` means no match.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let q_chars: Vec<char> = query.to_lowercase().chars().collect();
    let c_chars: Vec<char> = candidate.to_lowercase().chars().collect();
    let basename_start = c_chars.iter().rposition(|&c| c == '/').map(|i| i + 1).unwrap_or(0);

    let mut score: i32 = 0;
    let mut qi = 0usize;
    let mut prev_match: Option<usize> = None;
    let mut run: i32 = 0;

    for (ci, &ch) in c_chars.iter().enumerate() {
        if qi < q_chars.len() && ch == q_chars[qi] {
            let is_boundary = ci == 0
                || ci == basename_start
                || matches!(c_chars[ci - 1], '/' | '_' | '-' | '.' | ' ');
            if prev_match == Some(ci.saturating_sub(1)) && prev_match.is_some() {
                run += 1;
            } else {
                run = 0;
            }
            score += 10;
            if is_boundary {
                score += 15;
            }
            if ci >= basename_start {
                score += 6;
            }
            score += run * 8;
            if let Some(prev) = prev_match {
                let gap = (ci - prev).saturating_sub(1) as i32;
                score -= gap.min(8);
            }
            prev_match = Some(ci);
            qi += 1;
        }
    }

    if qi == q_chars.len() {
        // Mild preference for shorter paths on equal match quality.
        score -= (c_chars.len() as i32).min(120) / 4;
        Some(score)
    } else {
        None
    }
}

/// Returns up to `limit` fuzzy-matched relative paths from `files`, ranked best first.
pub fn rank_file_mentions(files: &[String], query: &str, limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    if query.is_empty() {
        return files.iter().take(limit).cloned().collect();
    }
    let mut scored: Vec<(i32, usize, &str)> = files
        .iter()
        .filter_map(|f| fuzzy_score(query, f).map(|s| (s, f.len(), f.as_str())))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(b.2)));
    scored.into_iter().take(limit).map(|(_, _, s)| s.to_owned()).collect()
}

/// Short-lived per-`cwd` cache of scanned workspace files for `@` mentions.
#[derive(Default)]
pub struct FileMentionCache {
    entries: HashMap<PathBuf, (Instant, Vec<String>)>,
}

impl FileMentionCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true when `cwd` is absent from the cache or older than `CACHE_TTL`.
    pub fn needs_scan(&self, cwd: &Path) -> bool {
        match self.entries.get(cwd) {
            Some((at, _)) => Instant::now().duration_since(*at) >= CACHE_TTL,
            None => true,
        }
    }

    /// Stores a background-scanned file list for `cwd`.
    pub fn insert_scan(&mut self, cwd: PathBuf, files: Vec<String>) {
        if self.entries.len() >= MAX_CACHED_CWDS && !self.entries.contains_key(&cwd) {
            self.entries.clear();
        }
        self.entries.insert(cwd, (Instant::now(), files));
    }

    /// Pure in-memory fuzzy ranking against the cached file list for `cwd` (never touches disk).
    pub fn cached_matches(&self, cwd: &Path, query: &str) -> Vec<String> {
        let files = self
            .entries
            .get(cwd)
            .map(|(_, f)| f.as_slice())
            .unwrap_or(&[]);
        rank_file_mentions(files, query, MAX_MENTION_RESULTS)
    }

    /// Returns top `MAX_MENTION_RESULTS` fuzzy-matched relative paths under `cwd`.
    pub fn matches(&mut self, cwd: &Path, query: &str) -> Vec<String> {
        if self.needs_scan(cwd) {
            let files = scan_files(cwd, MAX_SCAN_DEPTH, MAX_SCAN_FILES);
            self.insert_scan(cwd.to_path_buf(), files);
        }
        self.cached_matches(cwd, query)
    }
}

/// A file or pasted image staged above the composer before send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedAttachment {
    pub id: u64,
    pub label: String,
    pub path: PathBuf,
    pub byte_size: Option<u64>,
    pub is_image: bool,
}

impl StagedAttachment {
    /// Display caption for the attachment chip (label + optional byte size).
    pub fn chip_caption(&self) -> String {
        match self.byte_size {
            Some(bytes) => format!("{} ({})", self.label, format_byte_size(bytes)),
            None => self.label.clone(),
        }
    }
}

/// Formats a byte count into a compact human-readable size string.
pub fn format_byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", (bytes + 512) / 1024)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Removes the staged attachment with `id`, returning true if one was removed.
pub fn remove_attachment(attachments: &mut Vec<StagedAttachment>, id: u64) -> bool {
    let before = attachments.len();
    attachments.retain(|a| a.id != id);
    attachments.len() != before
}

/// Prepends `[Attached: <path>]` lines for each staged attachment to `prompt`.
/// Returns an empty string when both `attachments` and trimmed `prompt` are empty.
pub fn format_prompt_with_attachments(prompt: &str, attachments: &[StagedAttachment]) -> String {
    let trimmed = prompt.trim();
    if attachments.is_empty() {
        return trimmed.to_owned();
    }
    let mut lines: Vec<String> = attachments
        .iter()
        .map(|a| format!("[Attached: {}]", a.path.display()))
        .collect();
    if !trimmed.is_empty() {
        lines.push(trimmed.to_owned());
    }
    lines.join("\n")
}

/// Returns true if the path's extension looks like an image file.
pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tiff" | "tif"
            )
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_mention_token_extracts_at_start_or_after_whitespace() {
        assert_eq!(
            active_mention_token("@"),
            Some(ActiveMention { start: 0, query: String::new() })
        );
        assert_eq!(
            active_mention_token("@src/main"),
            Some(ActiveMention { start: 0, query: "src/main".into() })
        );
        assert_eq!(
            active_mention_token("look at @view.rs"),
            Some(ActiveMention { start: 8, query: "view.rs".into() })
        );
        assert_eq!(
            active_mention_token("line one\n@foo"),
            Some(ActiveMention { start: 9, query: "foo".into() })
        );
        // Email-like or mid-word `@` is ignored.
        assert_eq!(active_mention_token("user@example.com"), None);
        // Trailing space ends the mention token.
        assert_eq!(active_mention_token("check @src/main.rs "), None);
        assert_eq!(active_mention_token(""), None);
        assert_eq!(active_mention_token("@a@b"), None);
    }

    #[test]
    fn replace_active_mention_substitutes_trailing_token_with_space() {
        assert_eq!(
            replace_active_mention("inspect @vie", "src/fork/astrolabe_session/view.rs"),
            "inspect @src/fork/astrolabe_session/view.rs "
        );
        assert_eq!(replace_active_mention("@", "Cargo.toml"), "@Cargo.toml ");
    }

    struct TestTempDir(PathBuf);
    impl TestTempDir {
        fn new(tag: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "herdr-mentions-{tag}-{}-{stamp}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn scan_files_respects_depth_cap_skip_dirs_and_symlinks() {
        let dir = TestTempDir::new("scan");
        let root = dir.path();

        std::fs::create_dir_all(root.join("src/nested")).unwrap();
        std::fs::create_dir_all(root.join(".git/objects")).unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(root.join(".worktrees/wt1")).unwrap();
        std::fs::create_dir_all(root.join(".next/cache")).unwrap();

        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::write(root.join("src/main.rs"), "").unwrap();
        std::fs::write(root.join("src/nested/mod.rs"), "").unwrap();
        std::fs::write(root.join(".git/objects/abc"), "").unwrap();
        std::fs::write(root.join("target/debug/bin"), "").unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "").unwrap();
        std::fs::write(root.join(".worktrees/wt1/foo.rs"), "").unwrap();
        std::fs::write(root.join(".next/cache/x"), "").unwrap();

        #[cfg(unix)]
        {
            let _ = std::os::unix::fs::symlink(root.join("Cargo.toml"), root.join("link.toml"));
        }

        let files = scan_files(root, MAX_SCAN_DEPTH, MAX_SCAN_FILES);
        assert_eq!(files, vec!["Cargo.toml", "src/main.rs", "src/nested/mod.rs"]);

        // Max files cap is enforced.
        let capped = scan_files(root, MAX_SCAN_DEPTH, 2);
        assert_eq!(capped.len(), 2);

        // Max depth = 0 scans only root files.
        let shallow = scan_files(root, 0, MAX_SCAN_FILES);
        assert_eq!(shallow, vec!["Cargo.toml"]);
    }

    #[test]
    fn scan_files_respects_dir_and_entry_caps() {
        let dir = TestTempDir::new("caps");
        let root = dir.path();

        for i in 0..10 {
            let sub = root.join(format!("dir_{i:02}"));
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join("a.rs"), "").unwrap();
            std::fs::write(sub.join("b.rs"), "").unwrap();
        }

        // Dir cap = 3 visits root + 2 subdirs -> at most 4 files.
        let dir_capped = scan_files_with_limits(root, MAX_SCAN_DEPTH, MAX_SCAN_FILES, 3, MAX_SCAN_ENTRIES);
        assert!(dir_capped.len() <= 4, "expected <= 4 files under dir cap, got {}", dir_capped.len());

        // Entry cap = 5 stops cleanly even with plenty of dir/file budget.
        let entry_capped = scan_files_with_limits(root, MAX_SCAN_DEPTH, MAX_SCAN_FILES, MAX_SCAN_DIRS, 5);
        assert!(entry_capped.len() <= 5, "expected <= 5 files under entry cap, got {}", entry_capped.len());
    }

    #[test]
    fn rank_file_mentions_prefers_boundary_and_basename_matches() {
        let files = vec![
            "docs/overview.md".to_owned(),
            "src/fork/astrolabe_session/view.rs".to_owned(),
            "src/view_helper.rs".to_owned(),
            "src/very_important_extra_wide.rs".to_owned(),
        ];
        let ranked = rank_file_mentions(&files, "view", MAX_MENTION_RESULTS);
        assert!(ranked.len() >= 2);
        // Direct basename match (`view.rs` / `view_helper.rs`) ranks above scattered subsequence.
        assert!(
            ranked[0] == "src/view_helper.rs" || ranked[0] == "src/fork/astrolabe_session/view.rs",
            "unexpected top rank: {ranked:?}"
        );
        assert_eq!(rank_file_mentions(&files, "zzz", MAX_MENTION_RESULTS), Vec::<String>::new());
    }

    #[test]
    fn dropped_files_are_mentioned_from_the_agents_folder() {
        let says = |paths: &[&str], on: Option<&str>| {
            let paths = paths.iter().map(|p| p.to_string()).collect();
            dropped_mentions(&herdr_shell::DraggedPaths { paths, on: on.map(str::to_owned) }, Some("/r/app/"))
        };
        assert_eq!(says(&["/r/app/src/a.rs", "/r/app/my notes.md"], None).unwrap(), "@src/a.rs @\"my notes.md\" ");
        assert_eq!(says(&["/r/apples/a.rs", "/r/app"], None).unwrap(), "@/r/apples/a.rs @/r/app ");
        for refused in ["/r/app/a\nb", "/r/app/a\u{202e}b", "/r/app/a\u{200b}b", "/r/app/a\" then \"b", "/r/app/me (agent)"] {
            assert_eq!(says(&["/r/app/a.rs", refused], None), None, "{refused:?}");
        }
        assert_eq!(says(&["/r/app/~/.x", "/r/app/agent-a", "/r/app/.env.example", "/r/app/_a"], None).unwrap(), "@./~/.x @./agent-a @.env.example @_a ");
        assert_eq!(says(&["\\\\srv\\a.rs"], None).unwrap(), "@\\\\srv\\a.rs ");
        assert_eq!(says(&["/r/app/a.rs"], Some("server")), None);
        assert_eq!(says(&[], None), None);
    }

    #[test]
    fn attachments_format_and_remove_cleanly() {
        let mut list = vec![
            StagedAttachment {
                id: 1,
                label: "shot.png".into(),
                path: PathBuf::from("/tmp/astrolabe-paste-1.png"),
                byte_size: Some(2048),
                is_image: true,
            },
            StagedAttachment {
                id: 2,
                label: "notes.md".into(),
                path: PathBuf::from("/tmp/notes.md"),
                byte_size: Some(512),
                is_image: false,
            },
        ];
        assert_eq!(list[0].chip_caption(), "shot.png (2 KB)");
        assert_eq!(list[1].chip_caption(), "notes.md (512 B)");

        let formatted = format_prompt_with_attachments("please inspect", &list);
        assert_eq!(
            formatted,
            "[Attached: /tmp/astrolabe-paste-1.png]\n[Attached: /tmp/notes.md]\nplease inspect"
        );

        assert!(remove_attachment(&mut list, 1));
        assert!(!remove_attachment(&mut list, 999));
        assert_eq!(list.len(), 1);
        assert_eq!(
            format_prompt_with_attachments("   ", &list),
            "[Attached: /tmp/notes.md]"
        );
        assert_eq!(format_prompt_with_attachments("   ", &[]), "");
    }
}
