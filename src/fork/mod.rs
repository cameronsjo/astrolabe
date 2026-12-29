//! FORK: features the fork adds that aren't the browser pane. Each lives in
//! its own module here and reaches upstream code through `FORK(<feature>)`
//! seams only (`CLAUDE.md` § Merge-friendly by construction).

pub mod a11y;
pub mod add_font; // FORK(custom-look)
pub mod app_home;
pub mod app_notify;
pub mod approval;
pub mod arrange;
pub mod astrolabe;
#[cfg(unix)]
pub mod astrolabe_autostart;
pub mod astrolabe_card;
pub mod astrolabe_context;
pub mod astrolabe_modal;
pub mod astrolabe_question;
pub mod astrolabe_requester;
pub mod astrolabe_session;
pub mod atmosphere; // FORK(atmosphere)
pub mod hardware;
pub mod harness_alerts;
pub mod held_close; // FORK(held-close)
pub mod attention;
pub mod ask_host; // FORK(ask-answer)
pub mod bold;
pub mod cli_name; // FORK(astrolabe-name)
pub mod commands_sheet; // FORK(cheatsheet)
pub mod confirm_words; // FORK(confirm-words)
pub mod crash;
pub mod custom_look; // FORK(custom-look)
pub mod drop_hint; // FORK(drag-files)
pub mod exec_stop; // FORK(exec-stop)
pub mod frame_names;
pub mod guard;
pub mod keys_fill;
pub mod kit; // FORK(mod-kit)
pub mod look; // FORK(astrolabe-chat)
pub mod mermaid;
pub mod mod_pane_title; // FORK(mod-pane-title): manifest title fallback & per-copy setPaneTitle
pub mod mod_threads; // FORK(test-threads)
pub mod mono_fonts;
pub mod no_telemetry; // FORK(no-telemetry)
pub mod panel_bench;
pub mod proxy;
// Not wired yet: the review-item follower and panes use it next (docs/fork/review-items.md).
#[allow(dead_code)]
pub mod review;
#[allow(dead_code)]
pub mod review_folder;
pub mod review_host;
pub mod scenes; // FORK(scenes)
pub mod scrollbar; // FORK(scrollbar)
pub mod session_timeline;
pub mod session_timeline_view;
pub mod spaces;
pub mod spend; // FORK(spend)
pub mod terminal_perf; // FORK(terminal-perf): VT/renderer benchmark & fast paths
pub mod test_pointer; // FORK(test-pointer)
pub mod text_look; // FORK(text-look)
pub mod text_menu; // FORK(text-menu)
pub mod row_menu; // FORK(text-menu): a mod's own rows
pub mod tokens;
#[cfg(test)]
mod ui_fonts; // FORK(ui-fonts)
pub mod untrusted;
pub mod update;
pub mod voice; // FORK(say)
