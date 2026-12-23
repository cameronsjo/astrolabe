//! FORK(terminal-perf): offline benchmark harness for the Ghostty VT bridge,
//! sprite classification, row shaping (`row_ops`), and GPUI grid painting.
//!
//! Run with:
//! `HERDR_TERMINAL_PERF_BENCH=1 ./target/release/herdr-app`
//!
//! Measures `CLOCK_THREAD_CPUTIME_ID` (on-CPU thread time, immune to OS
//! scheduler preemption on busy machines), macOS retired instructions via
//! `proc_pid_rusage` v6 (`ri_instructions`), and wall-clock `p50`/`p95`/range.

use crate::vt::{Frame, Vt};
use std::rc::Rc;
use std::time::Instant;

pub const BENCH_COLS: u16 = 180;
pub const BENCH_ROWS: u16 = 55;

#[derive(Clone, Copy, Debug)]
pub struct Spread {
    pub p50: f64,
    pub p95: f64,
    pub min: f64,
    pub max: f64,
}

impl Spread {
    pub fn from_samples(samples: &mut [f64]) -> Self {
        if samples.is_empty() {
            return Self { p50: 0.0, p95: 0.0, min: 0.0, max: 0.0 };
        }
        samples.sort_by(|a, b| a.total_cmp(b));
        let n = samples.len();
        let p50 = samples[n / 2];
        let p95 = samples[(n * 95 / 100).min(n - 1)];
        Self { p50, p95, min: samples[0], max: samples[n - 1] }
    }
}

#[derive(Clone, Debug)]
pub struct BenchResult {
    pub name: &'static str,
    pub ops_per_sample: usize,
    pub samples: usize,
    pub cpu_us: Spread,
    pub wall_us: Spread,
    pub instr_per_op: Option<f64>,
    pub work_note: String,
    pub checksum: u64,
}

impl BenchResult {
    pub fn print(&self) {
        let instr = match self.instr_per_op {
            Some(i) => format!("{:>9.1} K", i / 1_000.0),
            None => "      n/a  ".to_owned(),
        };
        println!(
            "{:<22} n={:<3} cpu p50={:>8.1} p95={:>8.1} [{:>7.1}..{:>7.1}] us/op | wall p50={:>8.1} p95={:>8.1} us/op | instr={} | {} (chk={:016x})",
            self.name,
            self.samples,
            self.cpu_us.p50,
            self.cpu_us.p95,
            self.cpu_us.min,
            self.cpu_us.max,
            self.wall_us.p50,
            self.wall_us.p95,
            instr,
            self.work_note,
            self.checksum,
        );
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name,
            "ops_per_sample": self.ops_per_sample,
            "samples": self.samples,
            "cpu_us": { "p50": self.cpu_us.p50, "p95": self.cpu_us.p95, "min": self.cpu_us.min, "max": self.cpu_us.max },
            "wall_us": { "p50": self.wall_us.p50, "p95": self.wall_us.p95, "min": self.wall_us.min, "max": self.wall_us.max },
            "instr_per_op": self.instr_per_op,
            "work_note": self.work_note,
            "checksum": format!("{:016x}", self.checksum),
        })
    }
}

#[cfg(unix)]
pub fn thread_cpu_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    if rc != 0 {
        return 0;
    }
    (ts.tv_sec as u64) * 1_000_000_000 + (ts.tv_nsec as u64)
}

#[cfg(not(unix))]
pub fn thread_cpu_ns() -> u64 {
    0
}

#[cfg(target_os = "macos")]
pub fn process_instructions() -> Option<u64> {
    unsafe extern "C" {
        fn proc_pid_rusage(pid: libc::c_int, flavor: libc::c_int, buffer: *mut u64) -> libc::c_int;
    }
    // rusage_info_v6: 16-byte uuid (2 u64s), then u64 fields; index 29 is ri_instructions.
    let mut buf = [0u64; 64];
    let rc = unsafe { proc_pid_rusage(libc::getpid(), 6, buf.as_mut_ptr()) };
    (rc == 0).then_some(buf[2 + 29])
}

#[cfg(not(target_os = "macos"))]
pub fn process_instructions() -> Option<u64> {
    None
}

fn frame_checksum(frame: &Frame) -> (u64, usize) {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut non_empty = 0usize;
    for row in &frame.rows {
        for c in row.iter() {
            if !c.text.is_empty() {
                non_empty += 1;
                for &b in c.text.as_bytes() {
                    h ^= b as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
            }
            h ^= (c.fg.0 as u64) << 16 | (c.fg.1 as u64) << 8 | c.fg.2 as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    (h, non_empty)
}

/// Deterministic styled terminal line covering ASCII, indentation spaces,
/// ANSI 16, truecolor bold gold (#dbbb6f), box drawing, braille spinners,
/// Nerd Font PUA icons, paths, and UTF-8.
fn styled_line(i: usize) -> Vec<u8> {
    const SPIN: [&str; 6] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴"];
    const PATHS: [&str; 4] = [
        "src/terminal.rs:2621",
        "src/vt.rs:1866",
        "src/sprites.rs:159",
        "vendor/gpui-pre/src/scene.rs:312",
    ];
    let mut s = String::with_capacity(240);
    match i % 6 {
        0 => {
            s.push_str(&format!(
                "\x1b[38;2;219;187;111;1m{} \u{f07c} {}\x1b[0m  │  \x1b[32m+42\x1b[0m \x1b[31m-18\x1b[0m  \x1b[2m// check frame dirty flags & row identity cache\x1b[0m  →  日本語テスト\r\n",
                SPIN[i % SPIN.len()],
                PATHS[i % PATHS.len()],
            ));
        }
        1 => {
            s.push_str(&format!(
                "    \x1b[34mfn\x1b[0m \x1b[1;33mrow_ops_{i}\x1b[0m(\x1b[36mrow\x1b[0m: &[vt::Cell], \x1b[36mcell\x1b[0m: Size<Pixels>) -> Vec<RowOp> {{ \x1b[38;5;245m/* line {i} */\x1b[0m }}\r\n"
            ));
        }
        2 => {
            s.push_str(&format!(
                "  ┌──────────────────────────────────────────────────────────────────────────────────┐  \x1b[48;2;56;62;74;38;2;232;230;225m status {:04} \x1b[0m\r\n",
                i
            ));
        }
        3 => {
            s.push_str(&format!(
                "  │ \x1b[35mlet\x1b[0m value = \x1b[32m\"compacted diff payload for agent turn #{i} with spaces and colors\"\x1b[0m;              │\r\n"
            ));
        }
        4 => {
            s.push_str(&format!(
                "\x1b[48;2;38;64;46;38;2;210;240;215m+ {:05}   keep_rows(last, &frame.rows, cursor, |row, col| row_ops(row, cell, col, window));         \x1b[0m\r\n",
                i
            ));
        }
        _ => {
            s.push_str(&format!(
                "\x1b[48;2;72;40;44;38;2;245;205;205m- {:05}   let mut ops = Vec::with_capacity(row.len()); // old path decoded 180 cells via FFI      \x1b[0m\r\n",
                i
            ));
        }
    }
    s.into_bytes()
}

/// Alternate-screen TUI frame (box-drawing splits, PUA icons, highlighted code, status line).
fn tui_screen_bytes(tick: usize, partial_only: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(if partial_only { 512 } else { 12_000 });
    const SPIN: [&str; 6] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴"];
    if !partial_only {
        out.extend_from_slice(b"\x1b[H");
        for r in 0..BENCH_ROWS as usize - 2 {
            if r == 0 || r == BENCH_ROWS as usize - 3 {
                out.extend_from_slice(b"\x1b[0;38;5;242m\xe2\x94\x8c");
                for _ in 0..BENCH_COLS as usize - 2 {
                    out.extend_from_slice(b"\xe2\x94\x80");
                }
                out.extend_from_slice(b"\xe2\x94\x90\r\n");
            } else {
                let line = styled_line(r + tick);
                out.extend_from_slice(b"\x1b[2K");
                out.extend_from_slice(&line[..line.len().saturating_sub(2)]);
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    let s = format!(
        "\x1b[{};1H\x1b[2K\x1b[48;2;49;53;64;38;2;219;187;111;1m {} \u{f0e7} Astrolabe TUI tick={}  │  \x1b[0;48;2;49;53;64;38;2;154;162;179m180x55 alt-screen  \x1b[32mOK\x1b[0m\
         \x1b[{};1H\x1b[2K\x1b[2m  step {} — rendering dirty rows only\x1b[0m",
        BENCH_ROWS - 1,
        SPIN[tick % SPIN.len()],
        tick,
        BENCH_ROWS,
        tick
    );
    out.extend_from_slice(s.as_bytes());
    out
}

pub fn build_bench_vt_content(lines: usize) -> Vec<u8> {
    let mut buf = Vec::with_capacity(lines * 180);
    for i in 0..lines {
        buf.extend_from_slice(&styled_line(i));
    }
    buf
}

fn measure_samples<F>(name: &'static str, ops_per_sample: usize, warmup: usize, samples: usize, mut f: F) -> BenchResult
where
    F: FnMut(usize) -> (u64, usize),
{
    for w in 0..warmup {
        let _ = f(w);
    }
    let mut cpu_us = Vec::with_capacity(samples);
    let mut wall_us = Vec::with_capacity(samples);
    let mut last_chk = 0u64;
    let mut total_work = 0usize;
    let i0 = process_instructions();
    for s in 0..samples {
        let c0 = thread_cpu_ns();
        let w0 = Instant::now();
        let (chk, work) = f(warmup + s);
        let wd = w0.elapsed().as_nanos() as f64;
        let cd = thread_cpu_ns().saturating_sub(c0) as f64;
        last_chk = chk;
        total_work += work;
        cpu_us.push(cd / 1_000.0 / ops_per_sample as f64);
        wall_us.push(wd / 1_000.0 / ops_per_sample as f64);
    }
    let i1 = process_instructions();
    let instr_per_op = match (i0, i1) {
        (Some(a), Some(b)) => Some(b.saturating_sub(a) as f64 / (samples * ops_per_sample) as f64),
        _ => None,
    };
    BenchResult {
        name,
        ops_per_sample,
        samples,
        cpu_us: Spread::from_samples(&mut cpu_us),
        wall_us: Spread::from_samples(&mut wall_us),
        instr_per_op,
        work_note: format!("items/sample={}", total_work / samples.max(1)),
        checksum: last_chk,
    }
}

pub fn bench_vt_and_sprites() -> Vec<BenchResult> {
    let mut results = Vec::new();

    // 1. scroll_history: 5,000 styled lines, 200 up + 200 down single-line steps.
    {
        let mut vt = Vt::new(BENCH_COLS, BENCH_ROWS);
        let data = build_bench_vt_content(5_000);
        for chunk in data.chunks(16 * 1024) {
            vt.write(chunk);
        }
        let _ = vt.frame();
        let mut step_idx = 0usize;
        let res = measure_samples("vt.scroll_history", 10, 2, 40, |_| {
            let mut chk = 0u64;
            let mut non_empty = 0usize;
            let mut reused = 0usize;
            let mut prev_ptrs: Vec<*const Vec<crate::vt::Cell>> = Vec::new();
            for _ in 0..10 {
                let delta = if (step_idx / 200) % 2 == 0 { -1 } else { 1 };
                vt.scroll_viewport(delta);
                let frame = vt.frame();
                if !prev_ptrs.is_empty() {
                    for row in &frame.rows {
                        let p = Rc::as_ptr(row);
                        if prev_ptrs.contains(&p) {
                            reused += 1;
                        }
                    }
                }
                prev_ptrs = frame.rows.iter().map(Rc::as_ptr).collect();
                let (c, ne) = frame_checksum(&frame);
                chk ^= c;
                non_empty += ne;
                step_idx += 1;
            }
            assert!(non_empty > 0, "scroll_history frame must be non-empty");
            (chk, non_empty / 10 + reused / 1000 * 0)
        });
        results.push(res);
    }

    // 2. stream_flood: 2 MB of SGR-colored output in 16 KB chunks, shows_change() + frame() per chunk.
    {
        let mut payload = Vec::with_capacity(2 * 1024 * 1024 + 4096);
        let mut i = 0usize;
        while payload.len() < 2 * 1024 * 1024 {
            payload.extend_from_slice(&styled_line(i));
            i += 1;
        }
        let chunks: Vec<&[u8]> = payload.chunks(16 * 1024).collect();
        let mut vt = Vt::new(BENCH_COLS, BENCH_ROWS);
        let _ = vt.frame();
        // Pre-seed scrollback so viewport moves on every chunk.
        for c in chunks.iter().take(8) {
            vt.write(c);
            let _ = vt.frame();
        }
        let mut idx = 0usize;
        let res = measure_samples("vt.stream_flood_16k", 1, 2, 120, |_| {
            let chunk = chunks[idx % chunks.len()];
            idx += 1;
            vt.write(chunk);
            let changed = vt.shows_change();
            assert!(changed, "stream_flood chunk must report changed");
            let frame = vt.frame();
            frame_checksum(&frame)
        });
        results.push(res);
    }

    // 3. tui_partial: alternate-screen 180x55 with only 2 status/spinner rows rewritten.
    {
        let mut vt = Vt::new(BENCH_COLS, BENCH_ROWS);
        vt.write(b"\x1b[?1049h");
        vt.write(&tui_screen_bytes(0, false));
        let _ = vt.frame();
        let partials: Vec<Vec<u8>> = (1..=105).map(|t| tui_screen_bytes(t, true)).collect();
        let mut idx = 0usize;
        let res = measure_samples("vt.tui_partial", 1, 5, 100, |_| {
            vt.write(&partials[idx % partials.len()]);
            idx += 1;
            let _ = vt.shows_change();
            let frame = vt.frame();
            frame_checksum(&frame)
        });
        results.push(res);
    }

    // 4. tui_full: alternate-screen 180x55 with all 55 rows rewritten.
    {
        let mut vt = Vt::new(BENCH_COLS, BENCH_ROWS);
        vt.write(b"\x1b[?1049h");
        vt.write(&tui_screen_bytes(0, false));
        let _ = vt.frame();
        let fulls: Vec<Vec<u8>> = (1..=65).map(|t| tui_screen_bytes(t, false)).collect();
        let mut idx = 0usize;
        let res = measure_samples("vt.tui_full", 1, 5, 60, |_| {
            vt.write(&fulls[idx % fulls.len()]);
            idx += 1;
            let _ = vt.shows_change();
            let frame = vt.frame();
            frame_checksum(&frame)
        });
        results.push(res);
    }

    // 5. sprites.is_sprite on a realistic mix of cell strings (ASCII, box, block, braille, PUA, CJK).
    {
        let corpus: [&str; 16] = [
            "a", " ", "e", "t", "r", "s", "0", ":",
            "─", "│", "┌", "█", "▀", "⠋", "\u{f07c}", "日",
        ];
        let res = measure_samples("sprites.is_sprite", 10_000, 3, 30, |_| {
            let mut hits = 0usize;
            let mut chk = 0u64;
            for i in 0..10_000 {
                let s = corpus[i & 15];
                if crate::sprites::is_sprite(s) {
                    hits += 1;
                    chk = chk.wrapping_add(i as u64);
                }
            }
            (chk, hits)
        });
        results.push(res);
    }

    // 6. Scrollback with minimum_contrast=3.0 (exercises readable() contrast path).
    {
        let mut vt = Vt::new(BENCH_COLS, BENCH_ROWS);
        let mut theme = crate::vt::theme();
        theme.minimum_contrast = 3.0;
        vt.set_theme(theme);
        let data = build_bench_vt_content(1_000);
        for chunk in data.chunks(16 * 1024) {
            vt.write(chunk);
        }
        let _ = vt.frame();
        let mut step_idx = 0usize;
        let res = measure_samples("vt.scroll_contrast3", 10, 2, 30, |_| {
            let mut chk = 0u64;
            let mut non_empty = 0usize;
            for _ in 0..10 {
                let delta = if (step_idx / 150) % 2 == 0 { -1 } else { 1 };
                vt.scroll_viewport(delta);
                let frame = vt.frame();
                let (c, ne) = frame_checksum(&frame);
                chk ^= c;
                non_empty += ne;
                step_idx += 1;
            }
            (chk, non_empty / 10)
        });
        results.push(res);
    }

    results
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StageTimers {
    pub vt_ns: u64,
    pub ops_ns: u64,
    pub bg_ns: u64,
    pub sprite_ns: u64,
    pub text_ns: u64,
    pub deco_ns: u64,
    pub bg_ops: usize,
    pub sprite_ops: usize,
    pub text_runs: usize,
}

#[derive(Clone, Copy, Debug)]
enum BenchMode {
    Idle,
    RowOpsUncached,
    Draw1Cached,
    Draw1Scrolled,
    Draw4Scrolled,
}

struct BenchState {
    mode: BenchMode,
    panes: Vec<crate::terminal::BenchPane>,
    last_out: (u64, usize),
    record_timers: bool,
    timers: StageTimers,
}

pub fn bench_row_ops_and_paint(_results: &mut Vec<BenchResult>) {
    // Run inside an offscreen GPUI window so macOS CoreText, MetalAtlas, BoundsTree,
    // and Scene::finish are real on every individual Window::draw.
    use gpui::{AppContext as _, Styled as _};
    let app = gpui_platform::application();
    #[cfg(target_os = "macos")]
    let app = app.with_activation_policy(gpui::ActivationPolicy::Prohibited);
    app.run(move |cx| {
        let fonts = crate::settings::BUNDLED_FONTS.iter().map(|f| std::borrow::Cow::Borrowed(*f)).collect();
        let _ = cx.text_system().add_fonts(fonts);
        crate::settings::note_fonts(cx.text_system().all_font_names());
        let mut s = (*crate::settings::get()).clone();
        s.font_size = 13.0;
        s.colors.insert(crate::fork::bold::KEY.into(), "#dbbb6f".into());
        crate::settings::set(s);
        // Large enough to hold a 2x2 grid of four 180x55 panes without clipping.
        let bounds = gpui::Bounds::new(gpui::point(gpui::px(0.0), gpui::px(0.0)), gpui::size(gpui::px(3000.0), gpui::px(2000.0)));
        let state = std::rc::Rc::new(std::cell::RefCell::new(BenchState {
            mode: BenchMode::Idle,
            panes: Vec::new(),
            last_out: (0, 0),
            record_timers: false,
            timers: StageTimers::default(),
        }));
        let state_view = state.clone();
        struct BenchView {
            state: std::rc::Rc<std::cell::RefCell<BenchState>>,
        }
        impl gpui::Render for BenchView {
            fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
                let state = self.state.clone();
                gpui::canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| {
                        let mut st = state.borrow_mut();
                        if st.panes.is_empty() {
                            let origins = [
                                gpui::point(gpui::px(8.0), gpui::px(8.0)),
                                gpui::point(gpui::px(1480.0), gpui::px(8.0)),
                                gpui::point(gpui::px(8.0), gpui::px(980.0)),
                                gpui::point(gpui::px(1480.0), gpui::px(980.0)),
                            ];
                            for (i, origin) in origins.into_iter().enumerate() {
                                st.panes.push(crate::terminal::BenchPane::new(origin, 1_000, 15 + i * 2, window));
                            }
                        }
                        let mode = st.mode;
                        let record = st.record_timers;
                        let mut out = (0u64, 0usize);
                        match mode {
                            BenchMode::Idle => {}
                            BenchMode::RowOpsUncached => {
                                out = st.panes[0].row_ops_uncached(window);
                            }
                            BenchMode::Draw1Cached => {
                                out = st.panes[0].paint(false, None, window, cx);
                            }
                            BenchMode::Draw1Scrolled => {
                                if record {
                                    let mut timers = st.timers;
                                    out = st.panes[0].paint(true, Some(&mut timers), window, cx);
                                    st.timers = timers;
                                } else {
                                    out = st.panes[0].paint(true, None, window, cx);
                                }
                            }
                            BenchMode::Draw4Scrolled => {
                                let (mut chk, mut cnt) = (0u64, 0usize);
                                for pane in &mut st.panes {
                                    let (c, n) = pane.paint(true, None, window, cx);
                                    chk = chk.wrapping_add(c);
                                    cnt += n;
                                }
                                out = (chk, cnt);
                            }
                        }
                        st.last_out = out;
                    },
                )
                .size_full()
            }
        }
        let handle = cx
            .open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| BenchView { state: state_view }),
            )
            .expect("open offscreen bench window");
        let any: gpui::AnyWindowHandle = handle.into();
        let draw_once = |cx: &mut gpui::App| {
            cx.update_window(any, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("update_window draw");
        };

        let mut all = Vec::new();

        // 1. row_ops uncached (cold CoreText shaping of all 55 rows).
        all.push(measure_samples("term.row_ops_uncached", 1, 2, 20, |_| {
            state.borrow_mut().mode = BenchMode::RowOpsUncached;
            draw_once(cx);
            state.borrow().last_out
        }));

        // 2. draw_1pane_cached: one full Window::draw + Scene::finish on a cached 180x55 pane.
        all.push(measure_samples("term.draw_1pane_cached", 1, 3, 30, |_| {
            state.borrow_mut().mode = BenchMode::Draw1Cached;
            draw_once(cx);
            state.borrow().last_out
        }));

        // 3. draw_1pane_scrolled: scroll_viewport(±1) before Window::draw, then full draw + stage split.
        {
            state.borrow_mut().timers = StageTimers::default();
            all.push(measure_samples("term.draw_1pane_scrolled", 1, 3, 30, |i| {
                {
                    let mut st = state.borrow_mut();
                    st.mode = BenchMode::Draw1Scrolled;
                    st.record_timers = i >= 3;
                    st.panes[0].scroll_step();
                }
                draw_once(cx);
                state.borrow().last_out
            }));
            let t = state.borrow().timers;
            println!(
                "stage_split (30 frames avg cpu us): vt.frame={:.1}  keep+row_ops={:.1}  bg={:.1} ({}/f)  sprite={:.1} ({}/f)  text+icon={:.1} ({}/f)  deco={:.1}",
                t.vt_ns as f64 / 30_000.0,
                t.ops_ns as f64 / 30_000.0,
                t.bg_ns as f64 / 30_000.0,
                t.bg_ops / 30,
                t.sprite_ns as f64 / 30_000.0,
                t.sprite_ops / 30,
                t.text_ns as f64 / 30_000.0,
                t.text_runs / 30,
                t.deco_ns as f64 / 30_000.0,
            );
        }

        // 4. draw_4panes_scrolled: four 180x55 panes scrolling in one Window::draw + Scene::finish.
        all.push(measure_samples("term.draw_4panes_scrolled", 1, 3, 25, |_| {
            {
                let mut st = state.borrow_mut();
                st.mode = BenchMode::Draw4Scrolled;
                st.record_timers = false;
                for pane in &mut st.panes {
                    pane.scroll_step();
                }
            }
            draw_once(cx);
            state.borrow().last_out
        }));

        for r in &all {
            r.print();
        }
        if let Ok(path) = std::env::var("HERDR_TERMINAL_PERF_JSON") {
            let mut combined: Vec<serde_json::Value> = Vec::new();
            if let Ok(prev) = std::fs::read_to_string(&path)
                && let Ok(serde_json::Value::Array(arr)) = serde_json::from_str(&prev)
            {
                combined = arr;
            }
            for r in all.drain(..) {
                combined.push(r.to_json());
            }
            let _ = std::fs::write(&path, serde_json::to_string_pretty(&combined).unwrap_or_default());
        }
        std::process::exit(0);
    });
}

pub fn bench_main() -> i32 {
    println!("=== astrolabe terminal perf bench ({}x{} grid) ===", BENCH_COLS, BENCH_ROWS);
    let vt_results = bench_vt_and_sprites();
    for r in &vt_results {
        r.print();
    }
    if let Ok(path) = std::env::var("HERDR_TERMINAL_PERF_JSON") {
        let json: Vec<serde_json::Value> = vt_results.iter().map(BenchResult::to_json).collect();
        let _ = std::fs::write(&path, serde_json::to_string_pretty(&json).unwrap_or_default());
    }
    if std::env::var_os("HERDR_TERMINAL_PERF_VT_ONLY").is_some() {
        return 0;
    }
    let mut paint_results = Vec::new();
    bench_row_ops_and_paint(&mut paint_results);
    0
}

// ============================================================================
// Slice 1 & 2: Ghostty VT frame cache & bulk CELLS_RAW row decoder
// ============================================================================

use crate::vt::{Cell, Rgb, Theme, Underline};
use ghostty_sys::*;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

const VT_ROW_CACHE_MAX: usize = 512;

struct CachedVtRow {
    row: Rc<Vec<Cell>>,
    selection: Option<(u16, u16)>,
    with: (u16, u64),
    content_gen: u64,
    bold_fg: Rgb,
    min_contrast_bits: u32,
    inline_raws: Option<Box<[GhosttyCell]>>,
}

struct VtPerfState {
    content_gen: u64,
    alt_screen: bool,
    rows: HashMap<[u64; 2], CachedVtRow>,
    order: VecDeque<[u64; 2]>,
}

impl VtPerfState {
    fn new() -> Self {
        Self { content_gen: 0, alt_screen: false, rows: HashMap::new(), order: VecDeque::new() }
    }

    fn clear_rows(&mut self) {
        self.rows.clear();
        self.order.clear();
    }

    fn insert(&mut self, id: [u64; 2], entry: CachedVtRow) {
        if !self.rows.contains_key(&id) {
            if self.rows.len() >= VT_ROW_CACHE_MAX {
                while let Some(old) = self.order.pop_front() {
                    if self.rows.remove(&old).is_some() {
                        break;
                    }
                }
            }
            self.order.push_back(id);
        }
        self.rows.insert(id, entry);
    }
}

thread_local! {
    // Vt holds Rc/RefCell and is !Send, so per-Vt state stays thread-local and lock-free.
    static VT_STATES: RefCell<HashMap<usize, VtPerfState>> = RefCell::new(HashMap::new());
}

/// Record a terminal content mutation (write/resize/theme change).
pub fn vt_note_mutation(term: GhosttyTerminal, clear_cache: bool) {
    let key = term as usize;
    VT_STATES.with(|states| {
        let mut map = states.borrow_mut();
        let st = map.entry(key).or_insert_with(VtPerfState::new);
        st.content_gen = st.content_gen.wrapping_add(1);
        if clear_cache {
            st.clear_rows();
        }
    });
}

/// Remove per-terminal cached state when `Vt` drops.
pub fn vt_forget(term: GhosttyTerminal) {
    let key = term as usize;
    VT_STATES.with(|states| {
        states.borrow_mut().remove(&key);
    });
}

/// Matches `Vt::drawable()` color hashing identically without re-fetching colors.
pub fn hash_render_colors(c: &GhosttyRenderStateColors) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    let rgb = |h: &mut std::hash::DefaultHasher, x: GhosttyColorRgb| (x.r, x.g, x.b).hash(h);
    for x in [c.background, c.foreground].into_iter().chain(c.palette).chain(c.cursor_has_value.then_some(c.cursor)) {
        rgb(&mut h, x);
    }
    h.finish()
}

/// Returns whether a raw `GhosttyCell == 0` is verified empty, unstyled, and narrow.
fn zero_cell_is_empty_narrow() -> bool {
    static VERIFIED: OnceLock<bool> = OnceLock::new();
    *VERIFIED.get_or_init(|| unsafe {
        let zero: GhosttyCell = 0;
        let mut has_styling = true;
        let mut tag: GhosttyCellContentTag = GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME;
        let mut wide: GhosttyCellWide = GHOSTTY_CELL_WIDE_WIDE;
        let mut cp: u32 = 1;
        ghostty_cell_get(zero, GHOSTTY_CELL_DATA_HAS_STYLING, &mut has_styling as *mut _ as *mut c_void) == GHOSTTY_SUCCESS
            && ghostty_cell_get(zero, GHOSTTY_CELL_DATA_CONTENT_TAG, &mut tag as *mut _ as *mut c_void) == GHOSTTY_SUCCESS
            && ghostty_cell_get(zero, GHOSTTY_CELL_DATA_WIDE, &mut wide as *mut _ as *mut c_void) == GHOSTTY_SUCCESS
            && ghostty_cell_get(zero, GHOSTTY_CELL_DATA_CODEPOINT, &mut cp as *mut _ as *mut c_void) == GHOSTTY_SUCCESS
            && !has_styling
            && tag == GHOSTTY_CELL_CONTENT_CODEPOINT
            && wide == GHOSTTY_CELL_WIDE_NARROW
            && cp == 0
    })
}

/// Matches `src/vt.rs::preserves_graphics_color` using zero-alloc `sprites::is_sprite`.
#[inline]
fn preserves_graphics_color_fast(text: &str) -> bool {
    crate::sprites::is_sprite(text)
        || text.chars().next().is_some_and(|c| matches!(c as u32,
            0x2500..=0x259f | 0xe0b0..=0xe0d7 | 0x1fb00..=0x1fbff | 0x1cc00..=0x1cebf))
}

#[inline]
fn readable_fast(fg: Rgb, bg: Rgb, minimum: f32) -> Rgb {
    if minimum <= 1.0 || crate::vt::contrast(fg, bg) >= minimum {
        return fg;
    }
    let (light, dark) = (Rgb(0xf2, 0xf2, 0xf4), Rgb(0x1b, 0x1b, 0x1e));
    if crate::vt::contrast(light, bg) >= crate::vt::contrast(dark, bg) { light } else { dark }
}

/// Reads all viewport rows using:
/// 1. `content_gen`-aware row identity cache (skips re-reads on pure viewport scrolls)
/// 2. `GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW` inline-row `memcmp` cache hit after writes
/// 3. Bulk raw `u64` fast decoding for unstyled/empty/single-codepoint/bg-only cells,
///    falling back lazily to `ROW_DATA_CELLS` + `row_cells_select` + UTF-8 stack buffer
///    for styled or multi-codepoint grapheme cells.
///
/// # Safety
/// `rows_it` and `cells` must be valid render-state handles for `term` from the
/// current `ghostty_render_state_update` snapshot.
#[allow(clippy::too_many_arguments)]
pub unsafe fn vt_read_frame_rows(
    term: GhosttyTerminal,
    rows_it: GhosttyRenderStateRowIterator,
    cells: GhosttyRenderStateRowCells,
    cols: u16,
    rows_cap: u16,
    all_dirty: bool,
    with: (u16, u64),
    alt_screen: bool,
    held_expired: bool,
    fg_default: Rgb,
    palette: &[GhosttyColorRgb; 256],
    theme: &Theme,
) -> Vec<Rc<Vec<Cell>>> {
    let key = term as usize;
    let bold_fg = crate::fork::bold::fg(true, fg_default);
    let min_contrast_bits = theme.minimum_contrast.to_bits();
    let check_contrast = theme.minimum_contrast > 1.0;
    let default_unselected_fg = if check_contrast {
        readable_fast(fg_default, theme.bg, theme.minimum_contrast)
    } else {
        fg_default
    };
    let zero_empty = zero_cell_is_empty_narrow();

    let mut st = VT_STATES
        .with(|states| states.borrow_mut().remove(&key))
        .unwrap_or_else(VtPerfState::new);
    if held_expired {
        st.content_gen = st.content_gen.wrapping_add(1);
    }
    if st.alt_screen != alt_screen {
        st.clear_rows();
        st.alt_screen = alt_screen;
    }
    let content_gen = st.content_gen;
    let mut out = Vec::with_capacity(rows_cap as usize);

    unsafe {
        while ghostty_render_state_row_iterator_next(rows_it) {
            let mut sel = GhosttyRenderStateRowSelection { size: std::mem::size_of::<GhosttyRenderStateRowSelection>(), ..Default::default() };
            let selected = ghostty_render_state_row_get(rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, &mut sel as *mut _ as *mut c_void)
                == GHOSTTY_SUCCESS;
            let selection = selected.then_some((sel.start_x, sel.end_x));
            let mut id = GhosttyRenderStateRowId::default();
            let known = ghostty_render_state_row_get(rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_ID, &mut id as *mut _ as *mut c_void) == GHOSTTY_SUCCESS;
            let mut row_dirty = true;
            if !all_dirty {
                ghostty_render_state_row_get(rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY, &mut row_dirty as *mut _ as *mut c_void);
            }

            let cached = if known { st.rows.get_mut(&id.bits) } else { None };
            // Fast path A: clean row or pure viewport scroll where content_gen didn't advance.
            if let Some(entry) = cached
                && (!row_dirty || entry.content_gen == content_gen)
                && entry.selection == selection
                && entry.with == with
                && entry.bold_fg == bold_fg
                && entry.min_contrast_bits == min_contrast_bits
            {
                out.push(entry.row.clone());
                continue;
            }

            // Try bulk CELLS_RAW view (1 FFI call per row).
            let mut raw_view = GhosttyCellsView { ptr: std::ptr::null(), len: 0 };
            let has_raw = ghostty_render_state_row_get(rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW, &mut raw_view as *mut _ as *mut c_void)
                == GHOSTTY_SUCCESS
                && !raw_view.ptr.is_null();
            if has_raw {
                let raw_slice = std::slice::from_raw_parts(raw_view.ptr, raw_view.len);

                // Fast path B: DIRTY_FULL after write, inline-only row identical via memcmp.
                if known
                    && let Some(entry) = st.rows.get_mut(&id.bits)
                    && entry.selection == selection
                    && entry.with == with
                    && entry.bold_fg == bold_fg
                    && entry.min_contrast_bits == min_contrast_bits
                    && let Some(prev_raws) = entry.inline_raws.as_deref()
                    && prev_raws == raw_slice
                {
                    entry.content_gen = content_gen;
                    out.push(entry.row.clone());
                    continue;
                }

                // Slice 2: decode directly from raw u64s; lazily bind ROW_DATA_CELLS only if needed.
                let mut row_cells_ready = false;
                let mut all_inline = true;
                let mut row = Vec::with_capacity(raw_slice.len().max(cols as usize));
                let mut utf8_buf = [0u8; 4];

                for (x_idx, &raw) in raw_slice.iter().enumerate() {
                    let x = x_idx as u16;
                    let is_sel = selected && x >= sel.start_x && x <= sel.end_x;
                    let selection_bg = is_sel.then_some(theme.selection_bg);

                    // Case 2a: verified 0u64 empty unstyled narrow cell.
                    if zero_empty && raw == 0 && !is_sel {
                        row.push(Cell {
                            text: String::new(),
                            fg: default_unselected_fg,
                            bg: None,
                            selection_bg: None,
                            bold: false,
                            italic: false,
                            faint: false,
                            underline: None,
                            underline_color: None,
                            strike: false,
                            wide: false,
                        });
                        continue;
                    }

                    let mut has_styling = false;
                    let mut content_tag: GhosttyCellContentTag = GHOSTTY_CELL_CONTENT_CODEPOINT;
                    ghostty_cell_get(raw, GHOSTTY_CELL_DATA_HAS_STYLING, &mut has_styling as *mut _ as *mut c_void);
                    ghostty_cell_get(raw, GHOSTTY_CELL_DATA_CONTENT_TAG, &mut content_tag as *mut _ as *mut c_void);

                    if !has_styling && content_tag != GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
                        // Case 2b: 100% of state lives inside `raw: u64`.
                        let mut wide: GhosttyCellWide = GHOSTTY_CELL_WIDE_NARROW;
                        ghostty_cell_get(raw, GHOSTTY_CELL_DATA_WIDE, &mut wide as *mut _ as *mut c_void);

                        let bg = match content_tag {
                            GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE => {
                                let mut idx: u8 = 0;
                                ghostty_cell_get(raw, GHOSTTY_CELL_DATA_COLOR_PALETTE, &mut idx as *mut _ as *mut c_void);
                                Some(Rgb::from(palette[idx as usize]))
                            }
                            GHOSTTY_CELL_CONTENT_BG_COLOR_RGB => {
                                let mut rgb = GhosttyColorRgb::default();
                                ghostty_cell_get(raw, GHOSTTY_CELL_DATA_COLOR_RGB, &mut rgb as *mut _ as *mut c_void);
                                Some(Rgb::from(rgb))
                            }
                            _ => None,
                        };

                        let mut text = String::new();
                        if content_tag == GHOSTTY_CELL_CONTENT_CODEPOINT
                            && wide != GHOSTTY_CELL_WIDE_SPACER_TAIL
                            && wide != GHOSTTY_CELL_WIDE_SPACER_HEAD
                        {
                            let mut cp: u32 = 0;
                            ghostty_cell_get(raw, GHOSTTY_CELL_DATA_CODEPOINT, &mut cp as *mut _ as *mut c_void);
                            if cp != 0 && cp != 0x10EEEE && let Some(ch) = char::from_u32(cp) {
                                text.push_str(ch.encode_utf8(&mut utf8_buf));
                            }
                        }

                        let fg = if check_contrast {
                            if preserves_graphics_color_fast(&text) {
                                fg_default
                            } else if !is_sel && bg.is_none() {
                                default_unselected_fg
                            } else {
                                readable_fast(fg_default, selection_bg.or(bg).unwrap_or(theme.bg), theme.minimum_contrast)
                            }
                        } else {
                            fg_default
                        };

                        row.push(Cell {
                            text,
                            fg,
                            bg,
                            selection_bg,
                            bold: false,
                            italic: false,
                            faint: false,
                            underline: None,
                            underline_color: None,
                            strike: false,
                            wide: wide == GHOSTTY_CELL_WIDE_WIDE,
                        });
                        continue;
                    }

                    // Case 2c: styled or multi-codepoint grapheme cell.
                    all_inline = false;
                    if !row_cells_ready {
                        let mut c_handle = cells;
                        ghostty_render_state_row_get(rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &mut c_handle as *mut _ as *mut c_void);
                        row_cells_ready = true;
                    }
                    ghostty_render_state_row_cells_select(cells, x);
                    row.push(read_styled_cell(cells, raw, fg_default, palette, theme, selection_bg));
                }

                let rc = match known.then(|| st.rows.get(&id.bits)).flatten() {
                    Some(prev) if *prev.row == row => prev.row.clone(),
                    _ => Rc::new(row),
                };
                if known {
                    st.insert(
                        id.bits,
                        CachedVtRow {
                            row: rc.clone(),
                            selection,
                            with,
                            content_gen,
                            bold_fg,
                            min_contrast_bits,
                            inline_raws: all_inline.then(|| raw_slice.into()),
                        },
                    );
                }
                out.push(rc);
                continue;
            }

            // Fallback if CELLS_RAW is ever unavailable.
            let mut c_handle = cells;
            ghostty_render_state_row_get(rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &mut c_handle as *mut _ as *mut c_void);
            let mut row = Vec::with_capacity(cols as usize);
            let mut x: u16 = 0;
            while ghostty_render_state_row_cells_next(cells) {
                let mut raw: GhosttyCell = 0;
                ghostty_render_state_row_cells_get(cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &mut raw as *mut _ as *mut c_void);
                let is_sel = selected && x >= sel.start_x && x <= sel.end_x;
                row.push(read_styled_cell(cells, raw, fg_default, palette, theme, is_sel.then_some(theme.selection_bg)));
                x += 1;
            }
            let rc = match known.then(|| st.rows.get(&id.bits)).flatten() {
                Some(prev) if *prev.row == row => prev.row.clone(),
                _ => Rc::new(row),
            };
            if known {
                st.insert(
                    id.bits,
                    CachedVtRow { row: rc.clone(), selection, with, content_gen, bold_fg, min_contrast_bits, inline_raws: None },
                );
            }
            out.push(rc);
        }
    }

    VT_STATES.with(|states| {
        states.borrow_mut().insert(key, st);
    });
    out
}

/// Decodes a styled or multi-codepoint cell using a stack UTF-8 buffer (heap fallback only > 64 bytes).
unsafe fn read_styled_cell(
    c: GhosttyRenderStateRowCells,
    raw: GhosttyCell,
    fg_default: Rgb,
    palette: &[GhosttyColorRgb; 256],
    theme: &Theme,
    selection_bg: Option<Rgb>,
) -> Cell {
    unsafe {
        let mut wide: GhosttyCellWide = GHOSTTY_CELL_WIDE_NARROW;
        ghostty_cell_get(raw, GHOSTTY_CELL_DATA_WIDE, &mut wide as *mut _ as *mut c_void);

        let mut style = GhosttyStyle { size: std::mem::size_of::<GhosttyStyle>(), ..Default::default() };
        ghostty_render_state_row_cells_get(c, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &mut style as *mut _ as *mut c_void);

        let mut fg = GhosttyColorRgb::default();
        let fg = if ghostty_render_state_row_cells_get(c, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR, &mut fg as *mut _ as *mut c_void)
            == GHOSTTY_SUCCESS
        {
            Rgb::from(fg)
        } else {
            crate::fork::bold::fg(style.bold, fg_default)
        };
        let mut bg = GhosttyColorRgb::default();
        let bg = (ghostty_render_state_row_cells_get(c, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR, &mut bg as *mut _ as *mut c_void)
            == GHOSTTY_SUCCESS)
            .then(|| Rgb::from(bg));

        let (mut fg, mut bg) = (fg, bg);
        if style.inverse {
            let new_fg = bg.unwrap_or(theme.bg);
            bg = Some(fg);
            fg = new_fg;
        }
        let mut text = String::new();
        if wide != GHOSTTY_CELL_WIDE_SPACER_TAIL && wide != GHOSTTY_CELL_WIDE_SPACER_HEAD && !style.invisible {
            let mut stack = [0u8; 64];
            let mut buf = GhosttyBuffer { ptr: stack.as_mut_ptr(), cap: stack.len(), len: 0 };
            let rc = ghostty_render_state_row_cells_get(c, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8, &mut buf as *mut _ as *mut c_void);
            if rc == GHOSTTY_SUCCESS {
                if buf.len > 0 && let Ok(s) = std::str::from_utf8(&stack[..buf.len]) {
                    text.push_str(s);
                }
            } else if rc == GHOSTTY_OUT_OF_SPACE && buf.len > 0 {
                let mut heap = vec![0u8; buf.len];
                buf.ptr = heap.as_mut_ptr();
                buf.cap = heap.len();
                buf.len = 0;
                if ghostty_render_state_row_cells_get(c, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8, &mut buf as *mut _ as *mut c_void) == GHOSTTY_SUCCESS
                    && let Ok(s) = std::str::from_utf8(&heap[..buf.len])
                {
                    text.push_str(s);
                }
            }
        }

        if text.starts_with('\u{10eeee}') {
            text.clear();
            style.underline = 0;
            style.strikethrough = false;
        }

        if theme.minimum_contrast > 1.0 && !preserves_graphics_color_fast(&text) {
            fg = readable_fast(fg, selection_bg.or(bg).unwrap_or(theme.bg), theme.minimum_contrast);
        }

        let underline = match style.underline as GhosttySgrUnderline {
            GHOSTTY_SGR_UNDERLINE_NONE => None,
            GHOSTTY_SGR_UNDERLINE_DOUBLE => Some(Underline::Double),
            GHOSTTY_SGR_UNDERLINE_CURLY => Some(Underline::Curly),
            GHOSTTY_SGR_UNDERLINE_DOTTED => Some(Underline::Dotted),
            GHOSTTY_SGR_UNDERLINE_DASHED => Some(Underline::Dashed),
            _ => Some(Underline::Single),
        };
        let underline_color = underline.and_then(|_| match style.underline_color.tag {
            GHOSTTY_STYLE_COLOR_PALETTE => Some(Rgb::from(palette[style.underline_color.value.palette as usize])),
            GHOSTTY_STYLE_COLOR_RGB => Some(Rgb::from(style.underline_color.value.rgb)),
            _ => None,
        });

        Cell {
            text,
            fg,
            bg,
            selection_bg,
            bold: style.bold,
            italic: style.italic,
            faint: style.faint,
            underline,
            underline_color,
            strike: style.strikethrough,
            wide: wide == GHOSTTY_CELL_WIDE_WIDE,
        }
    }
}

// ============================================================================
// Slice 3: Zero-alloc sprite painting & bounded cross-frame row cache
// ============================================================================

/// Generated from `src/sprites.rs` for U+2500..=U+257F (up, right, down, left).
const BOX_LINES: [[u8; 4]; 128] = [
    [0,1,0,1], [0,2,0,2], [1,0,1,0], [2,0,2,0], [0,1,0,1], [0,2,0,2], [1,0,1,0], [2,0,2,0],
    [0,1,0,1], [0,2,0,2], [1,0,1,0], [2,0,2,0], [0,1,1,0], [0,2,1,0], [0,1,2,0], [0,2,2,0],
    [0,0,1,1], [0,0,1,2], [0,0,2,1], [0,0,2,2], [1,1,0,0], [1,2,0,0], [2,1,0,0], [2,2,0,0],
    [1,0,0,1], [1,0,0,2], [2,0,0,1], [2,0,0,2], [1,1,1,0], [1,2,1,0], [2,1,1,0], [1,1,2,0],
    [2,1,2,0], [2,2,1,0], [1,2,2,0], [2,2,2,0], [1,0,1,1], [1,0,1,2], [2,0,1,1], [1,0,2,1],
    [2,0,2,1], [2,0,1,2], [1,0,2,2], [2,0,2,2], [0,1,1,1], [0,1,1,2], [0,2,1,1], [0,2,1,2],
    [0,1,2,1], [0,1,2,2], [0,2,2,1], [0,2,2,2], [1,1,0,1], [1,1,0,2], [1,2,0,1], [1,2,0,2],
    [2,1,0,1], [2,1,0,2], [2,2,0,1], [2,2,0,2], [1,1,1,1], [1,1,1,2], [1,2,1,1], [1,2,1,2],
    [2,1,1,1], [1,1,2,1], [2,1,2,1], [2,1,1,2], [2,2,1,1], [1,1,2,2], [1,2,2,1], [2,2,1,2],
    [1,2,2,2], [2,1,2,2], [2,2,2,1], [2,2,2,2], [0,1,0,1], [0,2,0,2], [1,0,1,0], [2,0,2,0],
    [0,3,0,3], [3,0,3,0], [0,3,1,0], [0,1,3,0], [0,3,3,0], [0,0,1,3], [0,0,3,1], [0,0,3,3],
    [1,3,0,0], [3,1,0,0], [3,3,0,0], [1,0,0,3], [3,0,0,1], [3,0,0,3], [1,3,1,0], [3,1,3,0],
    [3,3,3,0], [1,0,1,3], [3,0,3,1], [3,0,3,3], [0,3,1,3], [0,1,3,1], [0,3,3,3], [1,3,0,3],
    [3,1,0,1], [3,3,0,3], [1,3,1,3], [3,1,3,1], [3,3,3,3], [0,1,1,0], [0,0,1,1], [1,0,0,1],
    [1,1,0,0], [0,0,0,0], [0,0,0,0], [0,0,0,0], [0,0,0,1], [1,0,0,0], [0,1,0,0], [0,0,1,0],
    [0,0,0,2], [2,0,0,0], [0,2,0,0], [0,0,2,0], [0,2,0,1], [1,0,2,0], [0,1,0,2], [2,0,1,0],
];

/// Whether a sprite can be coalesced across adjacent same-color cells in a row.
#[inline]
pub fn is_coalescable_sprite(text: &str) -> bool {
    matches!(text, "─" | "━" | "▀" | "▄" | "█")
}

/// Fast ASCII check to skip RTL fallback when a row has no non-ASCII RTL characters.
#[inline]
pub fn row_has_rtl(cells: &[Cell]) -> bool {
    cells.iter().any(|c| !c.text.is_ascii() && c.text.chars().any(|ch| !ch.is_ascii() && matches!(
        unicode_bidi::bidi_class(ch),
        unicode_bidi::BidiClass::R
            | unicode_bidi::BidiClass::AL
            | unicode_bidi::BidiClass::AN
            | unicode_bidi::BidiClass::RLE
            | unicode_bidi::BidiClass::RLO
            | unicode_bidi::BidiClass::RLI
            | unicode_bidi::BidiClass::FSI
    )))
}

#[inline]
fn box_lines_fast(c: char) -> Option<[u8; 4]> {
    let code = c as u32;
    if !(0x2500..=0x257F).contains(&code) || (0x2571..=0x2573).contains(&code) {
        return None;
    }
    Some(BOX_LINES[(code - 0x2500) as usize])
}

#[inline]
fn blocks_stack(c: char) -> Option<([[f32; 4]; 3], usize, f32)> {
    let e = 1.0 / 8.0;
    let mut rects = [[0.0f32; 4]; 3];
    let mut len = 1usize;
    let mut alpha = 1.0f32;
    let push_quad = |cond: bool, r: [f32; 4], out: &mut [[f32; 4]; 3], n: &mut usize| {
        if cond {
            out[*n] = r;
            *n += 1;
        }
    };
    match c {
        '▀' => rects[0] = [0.0, 0.0, 1.0, 0.5],
        '▁'..='█' => {
            let n = (c as u32 - '▁' as u32 + 1) as f32;
            rects[0] = [0.0, 1.0 - n * e, 1.0, 1.0];
        }
        '▉'..='▏' => {
            let n = (8 - (c as u32 - '▉' as u32 + 1)) as f32;
            rects[0] = [0.0, 0.0, n * e, 1.0];
        }
        '▐' => rects[0] = [0.5, 0.0, 1.0, 1.0],
        '░' => { rects[0] = [0.0, 0.0, 1.0, 1.0]; alpha = 0.25; }
        '▒' => { rects[0] = [0.0, 0.0, 1.0, 1.0]; alpha = 0.5; }
        '▓' => { rects[0] = [0.0, 0.0, 1.0, 1.0]; alpha = 0.75; }
        '▔' => rects[0] = [0.0, 0.0, 1.0, e],
        '▕' => rects[0] = [1.0 - e, 0.0, 1.0, 1.0],
        '▖' | '▗' | '▘' | '▙' | '▚' | '▛' | '▜' | '▝' | '▞' | '▟' => {
            len = 0;
            let (ul, ur, ll, lr) = match c {
                '▖' => (false, false, true, false),
                '▗' => (false, false, false, true),
                '▘' => (true, false, false, false),
                '▙' => (true, false, true, true),
                '▚' => (true, false, false, true),
                '▛' => (true, true, true, false),
                '▜' => (true, true, false, true),
                '▝' => (false, true, false, false),
                '▞' => (false, true, true, false),
                _ => (false, true, true, true),
            };
            push_quad(ul, [0.0, 0.0, 0.5, 0.5], &mut rects, &mut len);
            push_quad(ur, [0.5, 0.0, 1.0, 0.5], &mut rects, &mut len);
            push_quad(ll, [0.0, 0.5, 0.5, 1.0], &mut rects, &mut len);
            push_quad(lr, [0.5, 0.5, 1.0, 1.0], &mut rects, &mut len);
        }
        _ => return None,
    }
    Some((rects, len, alpha))
}

#[inline]
fn braille_stack(c: char, width: i32, height: i32) -> Option<([[i32; 4]; 8], usize)> {
    if !('\u{2800}'..='\u{28FF}').contains(&c) {
        return None;
    }
    let mut dot = (width / 4).min(height / 8);
    let (mut xs, ys) = (width / 4, height / 8);
    let (mut xm, ym) = (xs / 2, ys / 2);
    let mut xr = width - 2 * xm - xs - 2 * dot;
    let mut yr = height - 2 * ym - 3 * ys - 4 * dot;
    if xr >= 2 && yr >= 4 && dot == 0 {
        dot += 1;
        xr -= 2;
        yr -= 4;
    }
    if xr >= 2 && xm == 0 {
        xm = 1;
        xr -= 2;
    }
    if yr >= 2 && ym == 0 {
        yr -= 2;
    }
    if xr >= 1 {
        xs += 1;
        xr -= 1;
    }
    if yr >= 3 {
        yr -= 3;
    }
    if xr >= 2 {
        xm += 1;
        xr -= 2;
    }
    if yr >= 2 {
        yr -= 2;
    }
    if xr >= 2 && yr >= 4 {
        dot += 1;
    }
    let mut rects = [[0i32; 4]; 8];
    let mut len = 0usize;
    for (bit, col, row) in [(0, 0, 0), (1, 0, 1), (2, 0, 2), (3, 1, 0), (4, 1, 1), (5, 1, 2), (6, 0, 3), (7, 1, 3)] {
        if (c as u32) & (1 << bit) != 0 {
            let x = xm + col * (dot + xs);
            let y = ((2 * row + 1) * height - 4 * dot + 4) / 8;
            rects[len] = [x, y, x + dot, y + dot];
            len += 1;
        }
    }
    Some((rects, len))
}

/// Paints a horizontal run of coalescable sprites using exact start/end cell edges
/// (`left_x = at(start_col).x`, `right_x = at(end_col).x + cell.width`) so outer
/// device-pixel snapping matches single-cell painting bit-for-bit.
#[inline]
pub fn paint_sprite_span_edges(
    text: &str,
    left_x: gpui::Pixels,
    right_x: gpui::Pixels,
    top_y: gpui::Pixels,
    cell_size: gpui::Size<gpui::Pixels>,
    color: gpui::Hsla,
    window: &mut gpui::Window,
) {
    use gpui::{Bounds, fill, point, px, size};
    let scale = window.scale_factor();
    let snap = |v: f32| (v * scale).round() / scale;
    let (x0, x1, y) = (f32::from(left_x), f32::from(right_x), f32::from(top_y));
    let (cw, ch) = (f32::from(cell_size.width), f32::from(cell_size.height));
    let rect = |a0: f32, b0: f32, a1: f32, b1: f32, window: &mut gpui::Window| {
        let (a0, b0, a1, b1) = (snap(a0), snap(b0), snap(a1), snap(b1));
        if a1 > a0 && b1 > b0 {
            window.paint_quad(fill(Bounds::new(point(px(a0), px(b0)), size(px(a1 - a0), px(b1 - b0))), color));
        }
    };
    match text {
        "─" | "━" => {
            let light = (cw / 8.0).round().max(1.0 / scale);
            let t = if text == "━" { light * 2.0 } else { light };
            let cy = snap(y + ch / 2.0);
            rect(x0, cy - t / 2.0, x1, cy + t / 2.0, window);
        }
        "▀" => rect(x0, y, x1, y + ch * 0.5, window),
        "▄" => rect(x0, y + ch * 0.5, x1, y + ch, window),
        "█" => rect(x0, y, x1, y + ch, window),
        _ => paint_sprite(text, Bounds::new(point(left_x, top_y), size(right_x - left_x, cell_size.height)), color, window),
    }
}

/// Zero-alloc replacement for `sprites::paint`.
pub fn paint_sprite(text: &str, cell: gpui::Bounds<gpui::Pixels>, color: gpui::Hsla, window: &mut gpui::Window) {
    use gpui::{Bounds, PathBuilder, fill, point, px, size};
    let Some(c) = text.chars().next() else { return };
    let scale = window.scale_factor();
    let snap = |v: f32| (v * scale).round() / scale;
    let (x, y, w, h) = (
        f32::from(cell.origin.x),
        f32::from(cell.origin.y),
        f32::from(cell.size.width),
        f32::from(cell.size.height),
    );
    let mut rect = |x0: f32, y0: f32, x1: f32, y1: f32, color: gpui::Hsla| {
        let (x0, y0, x1, y1) = (snap(x0), snap(y0), snap(x1), snap(y1));
        if x1 > x0 && y1 > y0 {
            window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))), color));
        }
    };

    let (dx, dy) = ((x * scale).round(), (y * scale).round());
    let (dw, dh) = (((x + w) * scale).round() - dx, ((y + h) * scale).round() - dy);
    if let Some((dots, len)) = braille_stack(c, dw as i32, dh as i32) {
        for &[x0, y0, x1, y1] in &dots[..len] {
            rect(
                (dx + x0 as f32) / scale,
                (dy + y0 as f32) / scale,
                (dx + x1 as f32) / scale,
                (dy + y1 as f32) / scale,
                color,
            );
        }
        return;
    }
    if c == '\u{23FA}' {
        let d = snap((w * 0.62).min(h * 0.5));
        let (x0, y0) = (snap(x + (w - d) / 2.0), snap(y + (h - d) / 2.0));
        window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(d), px(d))), color).corner_radii(px(d / 2.0)));
        return;
    }
    if ('\u{E0B0}'..='\u{E0BF}').contains(&c) {
        let line = (w / 8.0).round().max(1.0 / scale);
        let solid = (c as u32).is_multiple_of(2);
        let ext = if solid { 1.0 / scale } else { 0.0 };
        let p = |px_: f32, py_: f32| point(px(x + px_ * w + (px_ - 0.5) * 2.0 * ext), px(y + py_ * h));
        let mut path = if solid { PathBuilder::fill() } else { PathBuilder::stroke(px(line)) };
        const K: f32 = 0.552_284_8;
        match c {
            '\u{E0B0}' | '\u{E0B1}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 0.5), p(0.0, 1.0)], solid),
            '\u{E0B2}' | '\u{E0B3}' => path.add_polygon(&[p(1.0, 0.0), p(0.0, 0.5), p(1.0, 1.0)], solid),
            '\u{E0B4}' | '\u{E0B5}' => {
                path.move_to(p(0.0, 0.0));
                path.cubic_bezier_to(p(1.0, 0.5), p(K, 0.0), p(1.0, 0.5 - K / 2.0));
                path.cubic_bezier_to(p(0.0, 1.0), p(1.0, 0.5 + K / 2.0), p(K, 1.0));
                if solid { path.close(); }
            }
            '\u{E0B6}' | '\u{E0B7}' => {
                path.move_to(p(1.0, 0.0));
                path.cubic_bezier_to(p(0.0, 0.5), p(1.0 - K, 0.0), p(0.0, 0.5 - K / 2.0));
                path.cubic_bezier_to(p(1.0, 1.0), p(0.0, 0.5 + K / 2.0), p(1.0 - K, 1.0));
                if solid { path.close(); }
            }
            '\u{E0B8}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)], true),
            '\u{E0BA}' => path.add_polygon(&[p(1.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)], true),
            '\u{E0BC}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0)], true),
            '\u{E0BE}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0)], true),
            '\u{E0B9}' | '\u{E0BF}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 1.0)], false),
            _ => path.add_polygon(&[p(0.0, 1.0), p(1.0, 0.0)], false),
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
        return;
    }
    if let Some((rects, len, alpha)) = blocks_stack(c) {
        let mut color = color;
        color.a *= alpha;
        for &[x0, y0, x1, y1] in &rects[..len] {
            rect(x + x0 * w, y + y0 * h, x + x1 * w, y + y1 * h, color);
        }
        return;
    }
    let light = (w / 8.0).round().max(1.0 / scale);
    let (cx, cy) = (snap(x + w / 2.0), snap(y + h / 2.0));
    let arc = match c {
        '╭' => Some((1.0f32, 1.0f32)),
        '╮' => Some((-1.0, 1.0)),
        '╯' => Some((-1.0, -1.0)),
        '╰' => Some((1.0, -1.0)),
        _ => None,
    };
    if let Some((sx, sy)) = arc {
        let (x0, x1) = (snap(cx - light / 2.0), snap(cx + light / 2.0));
        let (y0, y1) = (snap(cy - light / 2.0), snap(cy + light / 2.0));
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let ex = snap(if sx > 0.0 { x + w } else { x });
        let ey = snap(if sy > 0.0 { y + h } else { y });
        let (r, k) = ((ex - cx).abs().min((ey - cy).abs()), 0.25);
        let mut path = PathBuilder::stroke(px(x1 - x0));
        path.move_to(point(px(cx), px(ey)));
        path.line_to(point(px(cx), px(cy + sy * r)));
        path.cubic_bezier_to(point(px(cx + sx * r), px(cy)), point(px(cx), px(cy + sy * k * r)), point(px(cx + sx * k * r), px(cy)));
        path.line_to(point(px(ex), px(cy)));
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
        return;
    }
    let dashes = match c {
        '┄' => Some((3u8, false, true)),
        '┅' => Some((3, true, true)),
        '┆' => Some((3, false, false)),
        '┇' => Some((3, true, false)),
        '┈' => Some((4, false, true)),
        '┉' => Some((4, true, true)),
        '┊' => Some((4, false, false)),
        '┋' => Some((4, true, false)),
        '╌' => Some((2, false, true)),
        '╍' => Some((2, true, true)),
        '╎' => Some((2, false, false)),
        '╏' => Some((2, true, false)),
        _ => None,
    };
    if let Some((n, heavy, horizontal)) = dashes {
        let t = if heavy { light * 2.0 } else { light };
        let (len, from) = if horizontal { (w, x) } else { (h, y) };
        let gap = (len / (2.0 * n as f32)).min(light.max(4.0 / scale));
        let dash = (len - gap * n as f32) / n as f32;
        let mut at = from + if horizontal { gap / 2.0 } else { 0.0 };
        for _ in 0..n {
            if horizontal {
                rect(at, cy - t / 2.0, at + dash, cy + t / 2.0, color);
            } else {
                rect(cx - t / 2.0, at, cx + t / 2.0, at + dash, color);
            }
            at += dash + gap;
        }
        return;
    }
    let Some(dirs) = box_lines_fast(c) else { return };
    let thick = |k: u8| if k == 2 { light * 2.0 } else { light };
    let cover = |k: u8| if k == 3 { light * 1.5 } else { thick(k) / 2.0 };
    let start = |before: u8, after: u8, double: bool| -> f32 {
        match (before, after) {
            (3, _) if double => light / 2.0,
            (0, 0) => 0.0,
            (0, k) | (k, _) => -cover(k),
        }
    };
    for (i, sign, horizontal) in [(0usize, -1.0f32, false), (1, 1.0, true), (2, 1.0, false), (3, -1.0, true)] {
        let k = dirs[i];
        if k == 0 {
            continue;
        }
        let (side_a, side_b) = if horizontal { (dirs[0], dirs[2]) } else { (dirs[3], dirs[1]) };
        let (segs, seg_len): ([(f32, f32, u8, u8); 2], usize) = if k == 3 {
            ([(-light, light, side_a, side_b), (light, light, side_b, side_a)], 2)
        } else {
            let (a, b) = if side_a >= side_b { (side_a, side_b) } else { (side_b, side_a) };
            ([(0.0, thick(k), a, b), (0.0, 0.0, 0, 0)], 1)
        };
        for &(off, t, before, after) in &segs[..seg_len] {
            let near = start(before, after, k == 3);
            let (c_mid, edge) = if horizontal {
                (cx, if sign > 0.0 { x + w } else { x })
            } else {
                (cy, if sign > 0.0 { y + h } else { y })
            };
            let from = c_mid + sign * near;
            let (a0, a1) = if sign > 0.0 { (from, edge) } else { (edge, from) };
            if horizontal {
                rect(a0, cy + off - t / 2.0, a1, cy + off + t / 2.0, color);
            } else {
                rect(cx + off - t / 2.0, a0, cx + off + t / 2.0, a1, color);
            }
        }
    }
}

/// Bounded 512-entry cross-frame cache for evicted `PaintedRow` drawings.
/// Retains `Rc<Vec<Cell>>` to guarantee `Rc::as_ptr` is never reused (ABA-proof).
pub const PAINTED_ROW_CACHE_MAX: usize = 512;

pub struct RowOpCache<T> {
    with_key: u64,
    by_ptr: HashMap<(*const Vec<Cell>, Option<usize>), (Rc<Vec<Cell>>, T)>,
    order: VecDeque<(*const Vec<Cell>, Option<usize>)>,
}

impl<T> Default for RowOpCache<T> {
    fn default() -> Self {
        Self { with_key: 0, by_ptr: HashMap::new(), order: VecDeque::new() }
    }
}

impl<T> RowOpCache<T> {
    pub fn ensure_with(&mut self, with_key: u64) {
        if self.with_key != with_key {
            self.by_ptr.clear();
            self.order.clear();
            self.with_key = with_key;
        }
    }

    pub fn take_by_ptr(&mut self, cells: &Rc<Vec<Cell>>, cursor: Option<usize>) -> Option<T> {
        let key = (Rc::as_ptr(cells), cursor);
        self.by_ptr.remove(&key).map(|(_, ops)| ops)
    }

    pub fn insert(&mut self, cells: Rc<Vec<Cell>>, cursor: Option<usize>, ops: T) {
        let key = (Rc::as_ptr(&cells), cursor);
        if self.by_ptr.contains_key(&key) {
            return;
        }
        if self.by_ptr.len() >= PAINTED_ROW_CACHE_MAX {
            while let Some(old) = self.order.pop_front() {
                if self.by_ptr.remove(&old).is_some() {
                    break;
                }
            }
        }
        self.order.push_back(key);
        self.by_ptr.insert(key, (cells, ops));
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.by_ptr.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_sprite_exhaustive_equivalence() {
        for raw in 0u32..=0x10FFFF {
            let Some(c) = char::from_u32(raw) else { continue };
            let mut buf = [0u8; 4];
            let s = c.encode_utf8(&mut buf);
            assert_eq!(crate::sprites::is_sprite(s), crate::sprites::is_sprite_legacy(s), "mismatch at U+{raw:04X}");
        }
        for multi in ["", " ", "a", "─│", "⠁⠂", "⠁\u{FE0F}", "⏺!", "abc"] {
            assert_eq!(crate::sprites::is_sprite(multi), crate::sprites::is_sprite_legacy(multi), "mismatch for {multi:?}");
        }
        assert!(is_coalescable_sprite("─"));
        assert!(is_coalescable_sprite("━"));
        assert!(is_coalescable_sprite("▀"));
        assert!(is_coalescable_sprite("▄"));
        assert!(is_coalescable_sprite("█"));
        assert!(!is_coalescable_sprite("│"));
        assert!(!is_coalescable_sprite("╭"));
    }

    #[test]
    fn box_lines_and_blocks_cover_all_sprites() {
        for code in (0x2500u32..=0x2570).chain(0x2574..=0x257F) {
            let c = char::from_u32(code).unwrap();
            assert!(box_lines_fast(c).is_some(), "missing box line U+{code:04X}");
        }
        for code in 0x2571u32..=0x2573 {
            let c = char::from_u32(code).unwrap();
            assert!(box_lines_fast(c).is_none(), "unexpected box line U+{code:04X}");
        }
        for code in 0x2580u32..=0x259F {
            let c = char::from_u32(code).unwrap();
            let (rects, len, alpha) = blocks_stack(c).expect("block entry");
            assert!(len >= 1 && len <= rects.len() && alpha > 0.0 && alpha <= 1.0);
        }
        for code in 0x2800u32..=0x28FF {
            let c = char::from_u32(code).unwrap();
            let (rects, len) = braille_stack(c, 8, 22).expect("braille entry");
            assert!(len <= rects.len());
        }
    }

    #[test]
    fn row_op_cache_bounds_and_invalidates_on_with_change() {
        let mut cache: RowOpCache<usize> = RowOpCache::default();
        cache.ensure_with(1);
        let mut kept_refs = Vec::new();
        for i in 0..600 {
            let cells = Rc::new(vec![Cell { text: format!("{i}"), ..Default::default() }]);
            kept_refs.push(cells.clone());
            cache.insert(cells, None, i);
        }
        assert!(cache.len() <= PAINTED_ROW_CACHE_MAX);
        assert_eq!(cache.take_by_ptr(&kept_refs[599], None), Some(599));
        assert_eq!(cache.take_by_ptr(&kept_refs[0], None), None);
        cache.ensure_with(2);
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.take_by_ptr(&kept_refs[598], None), None);
    }

    #[test]
    fn vt_fast_decoder_matches_legacy_read_cell() {
        let payload = concat!(
            "\x1b[0mplain ASCII   \x1b[1mBOLD\x1b[0m \x1b[1;31mBRED\x1b[0m ",
            "\x1b[38;2;219;187;111;48;2;38;64;46;3;2;9mSTYLED\x1b[0m ",
            "\x1b[7mINV\x1b[0m \x1b[8mHIDDEN\x1b[0m ",
            "\x1b[4mU1\x1b[0m \x1b[4:2mU2\x1b[0m \x1b[4:3;58;2;255;0;128mUC\x1b[0m ",
            "\x1b[4:4;58;5;196mUD\x1b[0m \x1b[4:5mUDA\x1b[0m\r\n",
            "wide: 界 😀 e\u{301} ",
            "long: a", "\u{301}", "\u{302}", "\u{303}", "\u{304}", "\u{305}", "\u{306}",
            "\u{307}", "\u{308}", "\u{309}", "\u{30a}", "\u{30b}", "\u{30c}", "\u{30d}",
            "\u{30e}", "\u{30f}", "\u{310}", "\u{311}", "\u{312}", "\u{313}", " ",
            "│─┌┐└┘█▀▄░▒▓⠋ \u{f07c} \u{10eeee}\r\n",
            "\x1b[48;5;236m   \x1b[48;2;10;20;30m   \x1b[0m tail\r\n",
            "row4 line for scrollback testing\r\n",
            "row5 line for scrollback testing\r\n",
            "row6 line for scrollback testing",
        );

        let mut theme_map = crate::settings::Theme::new();
        theme_map.insert(crate::fork::bold::KEY.into(), "#dbbb6f".into());
        crate::fork::bold::refresh(&theme_map);

        for min_contrast in [1.0f32, 3.0f32] {
            let mut vt_fast = Vt::new(80, 4);
            let mut vt_legacy = Vt::new(80, 4);
            let mut t = crate::vt::theme();
            t.minimum_contrast = min_contrast;
            vt_fast.set_theme(t.clone());
            vt_legacy.set_theme(t);
            vt_fast.write(payload.as_bytes());
            vt_legacy.write(payload.as_bytes());
            vt_fast
                .select_at(
                    Some(crate::vt::CellPosition { row: 0, col: 2 }),
                    Some(crate::vt::CellPosition { row: 1, col: 10 }),
                    "cell",
                )
                .unwrap();
            vt_legacy
                .select_at(
                    Some(crate::vt::CellPosition { row: 0, col: 2 }),
                    Some(crate::vt::CellPosition { row: 1, col: 10 }),
                    "cell",
                )
                .unwrap();

            let assert_eq_frames = |label: &str, fast: &Frame, legacy: &Frame| {
                assert_eq!(fast.rows.len(), legacy.rows.len(), "{label} row count");
                for (y, (f_row, l_row)) in fast.rows.iter().zip(&legacy.rows).enumerate() {
                    assert_eq!(f_row.len(), l_row.len(), "{label} row {y} len");
                    for (x, (fc, lc)) in f_row.iter().zip(l_row.iter()).enumerate() {
                        assert!(
                            fc == lc,
                            "{label} min_contrast={min_contrast} mismatch at ({x},{y}): fast={:?} legacy={:?}",
                            (&fc.text, fc.fg, fc.bg, fc.selection_bg, fc.bold, fc.italic, fc.faint, fc.underline, fc.underline_color, fc.strike, fc.wide),
                            (&lc.text, lc.fg, lc.bg, lc.selection_bg, lc.bold, lc.italic, lc.faint, lc.underline, lc.underline_color, lc.strike, lc.wide),
                        );
                    }
                }
            };

            let fast = vt_fast.frame();
            let legacy = vt_legacy.frame_legacy_for_test();
            assert_eq_frames("initial", &fast, &legacy);

            // Scrollback up/down preserves exact cells and Rc identity.
            vt_fast.scroll_viewport(-2);
            vt_legacy.scroll_viewport(-2);
            let scrolled1 = vt_fast.frame();
            let legacy1 = vt_legacy.frame_legacy_for_test();
            assert_eq_frames("scroll_up", &scrolled1, &legacy1);

            vt_fast.scroll_viewport(1);
            vt_legacy.scroll_viewport(1);
            let scrolled2 = vt_fast.frame();
            let legacy2 = vt_legacy.frame_legacy_for_test();
            assert_eq_frames("scroll_down", &scrolled2, &legacy2);
            assert!(
                Rc::ptr_eq(&scrolled1.rows[1], &scrolled2.rows[0]),
                "scrollback row must preserve Rc identity via content_gen cache"
            );

            // Streaming write keeps parity (exercises Fast path B inline memcmp).
            let more = b"\r\nstreamed unstyled line and \x1b[32mgreen\x1b[0m";
            vt_fast.write(more);
            vt_legacy.write(more);
            assert_eq_frames("stream_write", &vt_fast.frame(), &vt_legacy.frame_legacy_for_test());

            // Changing bold color without set_theme invalidates cached bold rows.
            let mut other = crate::settings::Theme::new();
            other.insert(crate::fork::bold::KEY.into(), "#123456".into());
            crate::fork::bold::refresh(&other);
            assert_eq_frames("bold_refresh", &vt_fast.frame(), &vt_legacy.frame_legacy_for_test());
            crate::fork::bold::refresh(&theme_map);
        }
        crate::fork::bold::refresh(&crate::settings::Theme::new());
    }
}
