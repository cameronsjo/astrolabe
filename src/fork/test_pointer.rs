//! FORK(test-pointer): Space-independent pointer input for automated tests of
//! sandboxed/test copies (`herdr-app pointer move|click|drag`).
//!
//! Security boundary:
//! - The gate runs inside the **window process** and never trusts fields from
//!   the control socket client.
//! - Input is accepted only when BOTH:
//!   1. `HERDR_APP_SANDBOX` is non-empty OR `HERDR_APP_TEST_INPUT=1`, AND
//!   2. `ASTROLABE_HOME` or `HERDR_APP_HOME` is explicitly set, non-empty, and
//!      resolves to a path different from the user's default app directories
//!      (`~/.config/astrolabe` and `~/.config/herdr-app`, plus `$XDG_CONFIG_HOME`
//!      equivalents when set).

use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

pub const MAX_COORD: f32 = 16_384.0;
pub const MAX_STEPS: u32 = 200;
pub const DEFAULT_STEPS: u32 = 12;
pub const MAX_COUNT: u32 = 3;
pub const DEFAULT_COUNT: u32 = 1;
pub const REFUSAL_MSG: &str = "pointer input is enabled only in test copies";

pub const USAGE: &str = "\
usage: herdr-app pointer move <x> <y>
       herdr-app pointer click <x> <y> [1|2|3|left|middle|right] [--count N] [--shift] [--ctrl] [--alt] [--cmd]
       herdr-app pointer drag <x0> <y0> <x1> <y1> [1|2|3|left|middle|right] [--steps N] [--shift] [--ctrl] [--alt] [--cmd]";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

impl Button {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw.to_ascii_lowercase().as_str() {
            "1" | "left" => Ok(Self::Left),
            "2" | "middle" => Ok(Self::Middle),
            "3" | "right" => Ok(Self::Right),
            _ => Err(format!(
                "invalid button {raw:?}: expected 1|2|3|left|middle|right"
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Middle => "middle",
            Self::Right => "right",
        }
    }

    fn to_gpui(self) -> gpui::MouseButton {
        match self {
            Self::Left => gpui::MouseButton::Left,
            Self::Middle => gpui::MouseButton::Middle,
            Self::Right => gpui::MouseButton::Right,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub cmd: bool,
}

impl PointerMods {
    fn to_gpui(self) -> gpui::Modifiers {
        gpui::Modifiers {
            shift: self.shift,
            control: self.ctrl,
            alt: self.alt,
            platform: self.cmd,
            function: false,
        }
    }

    fn to_json(self) -> Value {
        json!({
            "shift": self.shift,
            "ctrl": self.ctrl,
            "alt": self.alt,
            "cmd": self.cmd,
        })
    }

    fn from_json(value: Option<&Value>) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let obj = value
            .as_object()
            .ok_or_else(|| "pointer mods must be an object".to_owned())?;
        let flag = |key: &str| -> Result<bool, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(false),
                Some(Value::Bool(b)) => Ok(*b),
                Some(_) => Err(format!("pointer modifier {key:?} must be a boolean")),
            }
        };
        for key in obj.keys() {
            if !matches!(key.as_str(), "shift" | "ctrl" | "alt" | "cmd") {
                return Err(format!("unknown pointer modifier {key:?}"));
            }
        }
        Ok(Self {
            shift: flag("shift")?,
            ctrl: flag("ctrl")?,
            alt: flag("alt")?,
            cmd: flag("cmd")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PointerAction {
    Move {
        x: f32,
        y: f32,
        mods: PointerMods,
    },
    Click {
        x: f32,
        y: f32,
        button: Button,
        count: u32,
        mods: PointerMods,
    },
    Drag {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        button: Button,
        steps: u32,
        mods: PointerMods,
    },
}

fn validate_coord(value: f64, name: &str) -> Result<f32, String> {
    if !value.is_finite() || value < 0.0 || value > f64::from(MAX_COORD) {
        return Err(format!(
            "{name} coordinate must be finite and in 0..={MAX_COORD}, got {value}"
        ));
    }
    let out = value as f32;
    Ok(if out == 0.0 { 0.0 } else { out })
}

fn parse_coord(raw: &str, name: &str) -> Result<f32, String> {
    let parsed: f64 = raw
        .parse()
        .map_err(|_| format!("invalid {name} coordinate: {raw:?}"))?;
    validate_coord(parsed, name)
}

fn parse_bounded_u32(raw: &str, flag: &str, min: u32, max: u32) -> Result<u32, String> {
    let parsed: u32 = raw
        .parse()
        .map_err(|_| format!("invalid {flag} value {raw:?}: expected integer in {min}..={max}"))?;
    if parsed < min || parsed > max {
        return Err(format!("{flag} must be in {min}..={max}, got {parsed}"));
    }
    Ok(parsed)
}

fn json_coord(obj: &serde_json::Map<String, Value>, key: &str) -> Result<f32, String> {
    let raw = obj
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("missing or invalid {key} coordinate"))?;
    validate_coord(raw, key)
}

fn json_button(value: Option<&Value>) -> Result<Button, String> {
    match value {
        None | Some(Value::Null) => Ok(Button::Left),
        Some(Value::String(s)) => Button::parse(s),
        Some(Value::Number(n)) => match n.as_u64() {
            Some(1) => Ok(Button::Left),
            Some(2) => Ok(Button::Middle),
            Some(3) => Ok(Button::Right),
            _ => Err(format!("invalid button {n}: expected 1|2|3|left|middle|right")),
        },
        Some(other) => Err(format!(
            "invalid button {other}: expected 1|2|3|left|middle|right"
        )),
    }
}

fn json_bounded_u32(
    value: Option<&Value>,
    name: &str,
    default: u32,
    min: u32,
    max: u32,
) -> Result<u32, String> {
    let Some(value) = value else {
        return Ok(default);
    };
    if value.is_null() {
        return Ok(default);
    }
    let raw = value
        .as_u64()
        .ok_or_else(|| format!("{name} must be an integer in {min}..={max}"))?;
    if raw < u64::from(min) || raw > u64::from(max) {
        return Err(format!("{name} must be in {min}..={max}, got {raw}"));
    }
    Ok(raw as u32)
}

/// Parses `herdr-app pointer ...` CLI args into the JSON payload sent under
/// `"pointer"`. Returns `Ok(None)` for `--help` / `-h`.
pub fn parse_cli(args: &[String]) -> Result<Option<Value>, String> {
    if matches!(args, [flag] if flag == "--help" || flag == "-h") {
        return Ok(None);
    }
    let Some((op, rest)) = args.split_first() else {
        return Err(USAGE.to_owned());
    };
    match op.as_str() {
        "move" => {
            if rest.len() != 2 {
                return Err("usage: herdr-app pointer move <x> <y>".to_owned());
            }
            let x = parse_coord(&rest[0], "x")?;
            let y = parse_coord(&rest[1], "y")?;
            Ok(Some(json!({ "op": "move", "x": x, "y": y })))
        }
        "click" => {
            if rest.len() < 2 {
                return Err(
                    "usage: herdr-app pointer click <x> <y> [1|2|3|left|middle|right] [--count N] [--shift] [--ctrl] [--alt] [--cmd]"
                        .to_owned(),
                );
            }
            let x = parse_coord(&rest[0], "x")?;
            let y = parse_coord(&rest[1], "y")?;
            let (button, count, mods) = parse_tail(&rest[2..], false)?;
            Ok(Some(json!({
                "op": "click",
                "x": x,
                "y": y,
                "button": button.as_str(),
                "count": count.unwrap_or(DEFAULT_COUNT),
                "mods": mods.to_json(),
            })))
        }
        "drag" => {
            if rest.len() < 4 {
                return Err(
                    "usage: herdr-app pointer drag <x0> <y0> <x1> <y1> [1|2|3|left|middle|right] [--steps N] [--shift] [--ctrl] [--alt] [--cmd]"
                        .to_owned(),
                );
            }
            let x0 = parse_coord(&rest[0], "x0")?;
            let y0 = parse_coord(&rest[1], "y0")?;
            let x1 = parse_coord(&rest[2], "x1")?;
            let y1 = parse_coord(&rest[3], "y1")?;
            let (button, steps, mods) = parse_tail(&rest[4..], true)?;
            Ok(Some(json!({
                "op": "drag",
                "x0": x0,
                "y0": y0,
                "x1": x1,
                "y1": y1,
                "button": button.as_str(),
                "steps": steps.unwrap_or(DEFAULT_STEPS),
                "mods": mods.to_json(),
            })))
        }
        other => Err(format!(
            "unknown pointer operation {other:?}: expected move, click, or drag"
        )),
    }
}

fn parse_tail(args: &[String], is_drag: bool) -> Result<(Button, Option<u32>, PointerMods), String> {
    let mut button: Option<Button> = None;
    let mut extra: Option<u32> = None;
    let mut mods = PointerMods::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--shift" => mods.shift = true,
            "--ctrl" => mods.ctrl = true,
            "--alt" => mods.alt = true,
            "--cmd" => mods.cmd = true,
            "--count" if !is_drag => {
                let raw = it
                    .next()
                    .ok_or_else(|| "--count needs a value".to_owned())?;
                extra = Some(parse_bounded_u32(raw, "--count", 1, MAX_COUNT)?);
            }
            "--steps" if is_drag => {
                let raw = it
                    .next()
                    .ok_or_else(|| "--steps needs a value".to_owned())?;
                extra = Some(parse_bounded_u32(raw, "--steps", 1, MAX_STEPS)?);
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown pointer flag {flag:?}"));
            }
            positional if button.is_none() => {
                button = Some(Button::parse(positional)?);
            }
            unexpected => {
                return Err(format!("unexpected pointer argument {unexpected:?}"));
            }
        }
    }
    Ok((button.unwrap_or(Button::Left), extra, mods))
}

/// Validates and parses the `"pointer"` JSON payload inside the window process.
pub fn parse_request(raw: &Value) -> Result<PointerAction, String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "pointer request must be an object".to_owned())?;
    let op = obj
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "pointer request missing op".to_owned())?;
    match op {
        "move" => Ok(PointerAction::Move {
            x: json_coord(obj, "x")?,
            y: json_coord(obj, "y")?,
            mods: PointerMods::from_json(obj.get("mods"))?,
        }),
        "click" => Ok(PointerAction::Click {
            x: json_coord(obj, "x")?,
            y: json_coord(obj, "y")?,
            button: json_button(obj.get("button"))?,
            count: json_bounded_u32(obj.get("count"), "count", DEFAULT_COUNT, 1, MAX_COUNT)?,
            mods: PointerMods::from_json(obj.get("mods"))?,
        }),
        "drag" => Ok(PointerAction::Drag {
            x0: json_coord(obj, "x0")?,
            y0: json_coord(obj, "y0")?,
            x1: json_coord(obj, "x1")?,
            y1: json_coord(obj, "y1")?,
            button: json_button(obj.get("button"))?,
            steps: json_bounded_u32(obj.get("steps"), "steps", DEFAULT_STEPS, 1, MAX_STEPS)?,
            mods: PointerMods::from_json(obj.get("mods"))?,
        }),
        other => Err(format!(
            "unknown pointer operation {other:?}: expected move, click, or drag"
        )),
    }
}

fn non_empty_os(value: Option<&OsStr>) -> Option<&OsStr> {
    // Match `app_home::resolve_app_dir` / `mods::app_dir`: non-empty only, no trimming,
    // so a whitespace-only ASTROLABE_HOME never silently falls through to HERDR_APP_HOME.
    value.filter(|v| !v.is_empty())
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                // Drop `..` directly after root/prefix (`/..` is `/`).
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(component),
            },
            other => out.push(other),
        }
    }
    out
}

fn normalize_for_compare(path: &Path) -> Option<PathBuf> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    if let Ok(canonical) = std::fs::canonicalize(&abs) {
        return Some(canonical);
    }
    // Path does not exist yet: normalize `.` / `..` first (Path::file_name returns
    // None for `..`), then walk up ancestors to canonicalize existing prefixes
    // (e.g. /var -> /private/var on macOS) and resolve dangling symlinks via
    // `read_link` with a hop cap (loops fail closed).
    let mut current = lexical_normalize(&abs);
    let mut remaining_hops = 16usize;
    'resolve: loop {
        if let Ok(canonical) = std::fs::canonicalize(&current) {
            return Some(canonical);
        }
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        let mut cursor = current.as_path();
        loop {
            if let Ok(canonical) = std::fs::canonicalize(cursor) {
                let mut joined = canonical;
                for part in tail.into_iter().rev() {
                    joined.push(part);
                }
                return Some(lexical_normalize(&joined));
            }
            if std::fs::symlink_metadata(cursor).is_ok_and(|m| m.file_type().is_symlink()) {
                if remaining_hops == 0 {
                    return None;
                }
                remaining_hops -= 1;
                let target = std::fs::read_link(cursor).ok()?;
                let mut next = if target.is_absolute() {
                    target
                } else {
                    cursor.parent().unwrap_or_else(|| Path::new("/")).join(target)
                };
                for part in tail.into_iter().rev() {
                    next.push(part);
                }
                current = lexical_normalize(&next);
                continue 'resolve;
            }
            let Some(name) = cursor.file_name() else {
                return Some(lexical_normalize(&current));
            };
            tail.push(name.to_os_string());
            let Some(parent) = cursor.parent() else {
                return Some(lexical_normalize(&current));
            };
            cursor = parent;
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(target_os = "macos") {
        // Note: existing dirs are canonicalized by APFS; Unicode NFC/NFD folding
        // is not performed for nonexistent paths.
        let a_str = a.to_string_lossy().to_lowercase();
        let b_str = b.to_string_lossy().to_lowercase();
        a_str == b_str
    } else {
        a == b
    }
}

/// Fail-closed check evaluating whether the running window process is an
/// isolated test copy. Never consults client-supplied JSON fields.
pub fn is_test_copy_allowed(
    sandbox: Option<&OsStr>,
    test_input: Option<&OsStr>,
    astrolabe_home: Option<&OsStr>,
    herdr_app_home: Option<&OsStr>,
    xdg_config_home: Option<&OsStr>,
    os_home: Option<&Path>,
) -> bool {
    let explicit_mode = non_empty_os(sandbox).is_some()
        || test_input.is_some_and(|v| v == OsStr::new("1"));
    if !explicit_mode {
        return false;
    }
    // Match `app_home::resolve_app_dir`: ASTROLABE_HOME wins over HERDR_APP_HOME.
    let Some(explicit_home) = non_empty_os(astrolabe_home).or_else(|| non_empty_os(herdr_app_home))
    else {
        return false;
    };
    let Some(os_home) = os_home.filter(|h| !h.as_os_str().is_empty()) else {
        return false;
    };
    let Some(active) = normalize_for_compare(Path::new(explicit_home)) else {
        return false;
    };

    let mut default_roots = vec![os_home.join(".config")];
    if let Some(xdg) = non_empty_os(xdg_config_home) {
        default_roots.push(PathBuf::from(xdg));
    }
    for root in default_roots {
        for name in ["astrolabe", "herdr-app"] {
            let Some(default_dir) = normalize_for_compare(&root.join(name)) else {
                return false;
            };
            if same_path(&active, &default_dir) {
                return false;
            }
        }
    }
    true
}

pub fn is_test_copy_allowed_now() -> bool {
    let sandbox = std::env::var_os("HERDR_APP_SANDBOX");
    let test_input = std::env::var_os("HERDR_APP_TEST_INPUT");
    let astrolabe_home = std::env::var_os("ASTROLABE_HOME");
    let herdr_app_home = std::env::var_os("HERDR_APP_HOME");
    let xdg_config_home = std::env::var_os("XDG_CONFIG_HOME");
    let os_home = std::env::home_dir();
    is_test_copy_allowed(
        sandbox.as_deref(),
        test_input.as_deref(),
        astrolabe_home.as_deref(),
        herdr_app_home.as_deref(),
        xdg_config_home.as_deref(),
        os_home.as_deref(),
    )
}

fn mouse_move(
    x: f32,
    y: f32,
    pressed_button: Option<Button>,
    mods: PointerMods,
) -> gpui::PlatformInput {
    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
        position: gpui::point(gpui::px(x), gpui::px(y)),
        pressed_button: pressed_button.map(Button::to_gpui),
        modifiers: mods.to_gpui(),
    })
}

fn mouse_down(
    x: f32,
    y: f32,
    button: Button,
    click_count: usize,
    mods: PointerMods,
) -> gpui::PlatformInput {
    gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
        button: button.to_gpui(),
        position: gpui::point(gpui::px(x), gpui::px(y)),
        modifiers: mods.to_gpui(),
        click_count,
        first_mouse: false,
    })
}

fn mouse_up(
    x: f32,
    y: f32,
    button: Button,
    click_count: usize,
    mods: PointerMods,
) -> gpui::PlatformInput {
    gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
        button: button.to_gpui(),
        position: gpui::point(gpui::px(x), gpui::px(y)),
        modifiers: mods.to_gpui(),
        click_count,
    })
}

/// Dispatches pointer input directly through GPUI's window event path so it
/// works regardless of macOS Space visibility and never moves the OS cursor.
pub fn dispatch(window: &mut gpui::Window, cx: &mut gpui::App, action: &PointerAction) {
    // Ensure hitboxes are current even if the window is occluded on another Space.
    window.draw(cx).clear(cx);
    match *action {
        PointerAction::Move { x, y, mods } => {
            window.dispatch_event(mouse_move(x, y, None, mods), cx);
        }
        PointerAction::Click {
            x,
            y,
            button,
            count,
            mods,
        } => {
            window.dispatch_event(mouse_move(x, y, None, mods), cx);
            // Redraw once after hover so hover-revealed controls expose hitboxes.
            window.draw(cx).clear(cx);
            for click_count in 1..=count {
                window.dispatch_event(mouse_down(x, y, button, click_count as usize, mods), cx);
                window.dispatch_event(mouse_up(x, y, button, click_count as usize, mods), cx);
            }
        }
        PointerAction::Drag {
            x0,
            y0,
            x1,
            y1,
            button,
            steps,
            mods,
        } => {
            window.dispatch_event(mouse_move(x0, y0, None, mods), cx);
            // Redraw after hovering start so hover-revealed drag handles expose hitboxes.
            window.draw(cx).clear(cx);
            window.dispatch_event(mouse_down(x0, y0, button, 1, mods), cx);
            let steps = steps.max(1);
            let mut drew_after_drag = false;
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                let x = x0 + (x1 - x0) * t;
                let y = y0 + (y1 - y0) * t;
                window.dispatch_event(mouse_move(x, y, Some(button), mods), cx);
                let moved_past_threshold = (x - x0).hypot(y - y0) > 2.0;
                if (!drew_after_drag && moved_past_threshold) || i == steps {
                    window.draw(cx).clear(cx);
                    drew_after_drag = moved_past_threshold;
                }
            }
            window.dispatch_event(mouse_up(x1, y1, button, 1, mods), cx);
        }
    }
    // Redraw immediately so hitboxes reflect resulting menus/state before replying,
    // then mark dirty so the compositor schedules a present; `AnyWindowHandle::update`
    // flushes queued GPUI effects on return.
    window.refresh();
    window.draw(cx).clear(cx);
    window.refresh();
}

/// Server-side entry point called from `Request::Control` when a client sends
/// `{ "pointer": ... }`.
pub fn handle_control<C: gpui::AppContext>(
    window: gpui::AnyWindowHandle,
    cx: &mut C,
    raw: &Value,
) -> Value {
    if !is_test_copy_allowed_now() {
        return json!({ "error": REFUSAL_MSG });
    }
    let action = match parse_request(raw) {
        Ok(action) => action,
        Err(err) => return json!({ "error": err }),
    };
    match window.update(cx, |_, window, cx| dispatch(window, cx, &action)) {
        Ok(()) => json!({ "ok": true }),
        Err(err) => json!({ "error": format!("cannot dispatch pointer input: {err:#}") }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_owned()).collect()
    }

    #[test]
    fn cli_parsing_supports_move_click_drag_and_modifiers() {
        assert_eq!(parse_cli(&s(&["--help"])), Ok(None));
        assert_eq!(parse_cli(&s(&["-h"])), Ok(None));
        assert!(parse_cli(&s(&[])).is_err());
        assert!(parse_cli(&s(&["warp", "10", "20"])).is_err());

        let mv = parse_cli(&s(&["move", "12.5", "34"])).unwrap().unwrap();
        assert_eq!(
            parse_request(&mv).unwrap(),
            PointerAction::Move {
                x: 12.5,
                y: 34.0,
                mods: PointerMods::default(),
            }
        );
        assert!(parse_cli(&s(&["move", "10", "20", "30"])).is_err());

        let click = parse_cli(&s(&[
            "click", "100", "200", "right", "--count", "2", "--shift", "--cmd",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            parse_request(&click).unwrap(),
            PointerAction::Click {
                x: 100.0,
                y: 200.0,
                button: Button::Right,
                count: 2,
                mods: PointerMods {
                    shift: true,
                    ctrl: false,
                    alt: false,
                    cmd: true,
                },
            }
        );

        let click_num = parse_cli(&s(&["click", "10", "20", "2"])).unwrap().unwrap();
        assert_eq!(
            parse_request(&click_num).unwrap(),
            PointerAction::Click {
                x: 10.0,
                y: 20.0,
                button: Button::Middle,
                count: 1,
                mods: PointerMods::default(),
            }
        );

        let drag = parse_cli(&s(&[
            "drag", "10", "20", "110", "120", "3", "--steps", "20", "--ctrl", "--alt",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            parse_request(&drag).unwrap(),
            PointerAction::Drag {
                x0: 10.0,
                y0: 20.0,
                x1: 110.0,
                y1: 120.0,
                button: Button::Right,
                steps: 20,
                mods: PointerMods {
                    shift: false,
                    ctrl: true,
                    alt: true,
                    cmd: false,
                },
            }
        );
    }

    #[test]
    fn cli_and_server_reject_out_of_bounds_and_invalid_inputs() {
        for bad in [
            vec!["move", "NaN", "10"],
            vec!["move", "inf", "10"],
            vec!["move", "-1", "10"],
            vec!["move", "16385", "10"],
            vec!["click", "10", "20", "4"],
            vec!["click", "10", "20", "side"],
            vec!["click", "10", "20", "--count", "0"],
            vec!["click", "10", "20", "--count", "4"],
            vec!["click", "10", "20", "--count"],
            vec!["click", "10", "20", "--steps", "5"],
            vec!["click", "10", "20", "--bogus"],
            vec!["drag", "1", "2", "3"],
            vec!["drag", "1", "2", "3", "4", "--steps", "0"],
            vec!["drag", "1", "2", "3", "4", "--steps", "201"],
            vec!["drag", "1", "2", "3", "4", "--count", "2"],
        ] {
            assert!(parse_cli(&s(&bad)).is_err(), "expected error for {bad:?}");
        }

        for bad_json in [
            json!({ "op": "click", "x": -0.5, "y": 10 }),
            json!({ "op": "click", "x": 16384.1, "y": 10 }),
            json!({ "op": "click", "x": "10", "y": 10 }),
            json!({ "op": "click", "x": 10, "y": 10, "button": "extra" }),
            json!({ "op": "click", "x": 10, "y": 10, "count": 4 }),
            json!({ "op": "click", "x": 10, "y": 10, "mods": { "shift": "yes" } }),
            json!({ "op": "drag", "x0": 0, "y0": 0, "x1": 10, "y1": 10, "steps": 0 }),
            json!({ "op": "drag", "x0": 0, "y0": 0, "x1": 10, "y1": 10, "steps": 201 }),
            json!({ "op": "wheel", "x": 0, "y": 0 }),
        ] {
            assert!(
                parse_request(&bad_json).is_err(),
                "expected server validation error for {bad_json}"
            );
        }
    }

    #[test]
    fn test_copy_gate_fails_closed_for_non_isolated_or_missing_env() {
        let root = crate::test_tmp().join(format!("herdr-test-pointer-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let user_home = root.join("user");
        let real_astrolabe = user_home.join(".config/astrolabe");
        let real_herdr = user_home.join(".config/herdr-app");
        let sandbox_home = root.join("sandbox-home");
        std::fs::create_dir_all(&real_astrolabe).unwrap();
        std::fs::create_dir_all(&real_herdr).unwrap();
        std::fs::create_dir_all(&sandbox_home).unwrap();

        #[cfg(unix)]
        let link_to_real = {
            let p = root.join("alias-astrolabe");
            std::os::unix::fs::symlink(&real_astrolabe, &p).unwrap();
            p
        };

        // Missing mode env vars.
        assert!(!is_test_copy_allowed(
            None,
            None,
            None,
            Some(sandbox_home.as_os_str()),
            None,
            Some(&user_home),
        ));
        // Wrong HERDR_APP_TEST_INPUT value.
        assert!(!is_test_copy_allowed(
            None,
            Some(OsStr::new("true")),
            None,
            Some(sandbox_home.as_os_str()),
            None,
            Some(&user_home),
        ));
        // Empty HERDR_APP_SANDBOX.
        assert!(!is_test_copy_allowed(
            Some(OsStr::new("")),
            None,
            None,
            Some(sandbox_home.as_os_str()),
            None,
            Some(&user_home),
        ));
        // Mode set, but no explicit home.
        assert!(!is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            None,
            None,
            None,
            Some(&user_home),
        ));
        // Explicit home points to real default astrolabe dir.
        assert!(!is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            Some(real_astrolabe.as_os_str()),
            None,
            None,
            Some(&user_home),
        ));
        // ASTROLABE_HOME overrides HERDR_APP_HOME and points to real dir.
        assert!(!is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            Some(real_astrolabe.as_os_str()),
            Some(sandbox_home.as_os_str()),
            None,
            Some(&user_home),
        ));
        // Explicit home points to real legacy herdr-app dir.
        assert!(!is_test_copy_allowed(
            None,
            Some(OsStr::new("1")),
            None,
            Some(real_herdr.as_os_str()),
            None,
            Some(&user_home),
        ));
        // Lexical dot-dot pointing to real default dir.
        let dotdot = real_astrolabe.join("sub/..");
        assert!(!is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            None,
            Some(dotdot.as_os_str()),
            None,
            Some(&user_home),
        ));
        // Symlink pointing to real default dir.
        #[cfg(unix)]
        assert!(!is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            None,
            Some(link_to_real.as_os_str()),
            None,
            Some(&user_home),
        ));
        // XDG_CONFIG_HOME default dir rejected.
        let xdg = root.join("xdg");
        let xdg_app = xdg.join("astrolabe");
        assert!(!is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            None,
            Some(xdg_app.as_os_str()),
            Some(xdg.as_os_str()),
            Some(&user_home),
        ));
        // Missing OS home fails closed.
        assert!(!is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            None,
            Some(sandbox_home.as_os_str()),
            None,
            None,
        ));
        // Allowed with HERDR_APP_SANDBOX + isolated home.
        assert!(is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            None,
            Some(sandbox_home.as_os_str()),
            None,
            Some(&user_home),
        ));
        // Allowed with HERDR_APP_TEST_INPUT=1 + isolated ASTROLABE_HOME.
        assert!(is_test_copy_allowed(
            None,
            Some(OsStr::new("1")),
            Some(sandbox_home.as_os_str()),
            None,
            None,
            Some(&user_home),
        ));
        // Whitespace-only ASTROLABE_HOME does NOT fall through to HERDR_APP_HOME.
        assert!(is_test_copy_allowed(
            Some(OsStr::new("smoke")),
            None,
            Some(OsStr::new(" ")),
            Some(real_astrolabe.as_os_str()),
            None,
            Some(&user_home),
        ));
        // Leading `..` after root normalizes to `/` instead of `/..`.
        assert_eq!(lexical_normalize(Path::new("/../../tmp/a")), PathBuf::from("/tmp/a"));
        // Dangling leaf symlink pointing to a nonexistent default dir fails closed.
        #[cfg(unix)]
        {
            let ghost_user = root.join("ghost-user");
            let ghost_default = ghost_user.join(".config/astrolabe");
            let dangling = root.join("dangling-astrolabe");
            std::os::unix::fs::symlink(&ghost_default, &dangling).unwrap();
            assert!(!is_test_copy_allowed(
                Some(OsStr::new("smoke")),
                None,
                None,
                Some(dangling.as_os_str()),
                None,
                Some(&ghost_user),
            ));
            // Symlink loop fails closed.
            let loop_a = root.join("loop-a");
            let loop_b = root.join("loop-b");
            std::os::unix::fs::symlink(&loop_b, &loop_a).unwrap();
            std::os::unix::fs::symlink(&loop_a, &loop_b).unwrap();
            assert!(!is_test_copy_allowed(
                Some(OsStr::new("smoke")),
                None,
                None,
                Some(loop_a.as_os_str()),
                None,
                Some(&user_home),
            ));
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[derive(Clone)]
    struct DragPayload;

    struct DragPreview;

    impl gpui::Render for DragPreview {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    struct PointerSink {
        events: Arc<Mutex<Vec<String>>>,
    }

    impl gpui::Render for PointerSink {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::prelude::*;
            let ev_left_down = self.events.clone();
            let ev_left_up = self.events.clone();
            let ev_right_down = self.events.clone();
            let ev_right_up = self.events.clone();
            let ev_move = self.events.clone();
            let ev_drag = self.events.clone();
            let ev_drop = self.events.clone();

            gpui::div()
                .flex()
                .flex_row()
                .size_full()
                .child(
                    gpui::div()
                        .id("source")
                        .w(gpui::px(120.))
                        .h(gpui::px(120.))
                        .on_mouse_down(gpui::MouseButton::Left, move |e, _, _| {
                            ev_left_down.lock().unwrap().push(format!(
                                "down:left:{}:shift={}",
                                e.click_count, e.modifiers.shift
                            ));
                        })
                        .on_mouse_up(gpui::MouseButton::Left, move |e, _, _| {
                            ev_left_up
                                .lock()
                                .unwrap()
                                .push(format!("up:left:{}", e.click_count));
                        })
                        .on_mouse_down(gpui::MouseButton::Right, move |e, _, _| {
                            ev_right_down
                                .lock()
                                .unwrap()
                                .push(format!("down:right:{}", e.click_count));
                        })
                        .on_mouse_up(gpui::MouseButton::Right, move |e, _, _| {
                            ev_right_up
                                .lock()
                                .unwrap()
                                .push(format!("up:right:{}", e.click_count));
                        })
                        .on_drag(DragPayload, move |_, _, _, cx| {
                            ev_drag.lock().unwrap().push("drag:start".to_owned());
                            cx.new(|_| DragPreview)
                        }),
                )
                .child(
                    gpui::div()
                        .id("target")
                        .w(gpui::px(180.))
                        .h(gpui::px(120.))
                        .on_drop(move |_: &DragPayload, _, _| {
                            ev_drop.lock().unwrap().push("drop:ok".to_owned());
                        }),
                )
                .on_mouse_move(move |e, _, _| {
                    if let Some(btn) = e.pressed_button {
                        ev_move.lock().unwrap().push(format!(
                            "move:{btn:?}:{:.0}:{:.0}",
                            f32::from(e.position.x),
                            f32::from(e.position.y)
                        ));
                    }
                })
        }
    }

    #[gpui::test]
    fn gpui_dispatch_triggers_left_click_right_click_and_drag_handlers(
        cx: &mut gpui::TestAppContext,
    ) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let (_view, cx) = cx.add_window_view(|_, _| PointerSink {
            events: sink_events,
        });

        // Left double-click with shift.
        cx.update(|window, cx| {
            dispatch(
                window,
                cx,
                &PointerAction::Click {
                    x: 40.0,
                    y: 40.0,
                    button: Button::Left,
                    count: 2,
                    mods: PointerMods {
                        shift: true,
                        ..Default::default()
                    },
                },
            );
        });
        {
            let got = std::mem::take(&mut *events.lock().unwrap());
            assert!(
                got.contains(&"down:left:1:shift=true".to_owned()),
                "missing first left down: {got:?}"
            );
            assert!(
                got.contains(&"down:left:2:shift=true".to_owned()),
                "missing second left down: {got:?}"
            );
            assert!(got.contains(&"up:left:1".to_owned()), "missing first left up: {got:?}");
            assert!(got.contains(&"up:left:2".to_owned()), "missing second left up: {got:?}");
        }

        // Right click.
        cx.update(|window, cx| {
            dispatch(
                window,
                cx,
                &PointerAction::Click {
                    x: 40.0,
                    y: 40.0,
                    button: Button::Right,
                    count: 1,
                    mods: PointerMods::default(),
                },
            );
        });
        {
            let got = std::mem::take(&mut *events.lock().unwrap());
            assert_eq!(got, vec!["down:right:1", "up:right:1"]);
        }

        // Drag from source (40, 40) to target (200, 40) in 4 steps.
        cx.update(|window, cx| {
            dispatch(
                window,
                cx,
                &PointerAction::Drag {
                    x0: 40.0,
                    y0: 40.0,
                    x1: 200.0,
                    y1: 40.0,
                    button: Button::Left,
                    steps: 4,
                    mods: PointerMods::default(),
                },
            );
        });
        {
            let got = std::mem::take(&mut *events.lock().unwrap());
            assert!(
                got.contains(&"down:left:1:shift=false".to_owned()),
                "missing drag down: {got:?}"
            );
            let drag_moves = got.iter().filter(|e| e.starts_with("move:Left:")).count();
            // Step 1 is consumed by GPUI's `on_drag` starter (`drag:start`), so the
            // remaining 3 stepped moves bubble to `on_mouse_move`.
            assert_eq!(drag_moves, 3, "expected 3 bubbled drag moves after drag start: {got:?}");
            assert!(
                got.contains(&"move:Left:200:40".to_owned()),
                "missing final stepped drag move: {got:?}"
            );
            assert!(
                got.contains(&"drag:start".to_owned()),
                "missing GPUI drag start: {got:?}"
            );
            assert!(
                got.contains(&"drop:ok".to_owned()),
                "missing GPUI drop handler: {got:?}"
            );
        }
    }
}
