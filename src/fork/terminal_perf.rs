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
