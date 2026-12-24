//! FORK(astrolabe-chat): the look a theme names, for the fork's native views: the colors `parts.js`
//! reads (`needs`, `needs_fill`, `needs_ink`, `hue1..3`) and the track parts drawn with them. A theme
//! without all six has no look, and every view then draws as it always has. Nothing here asks which
//! theme is on.

use std::{cell::RefCell, collections::HashMap};

use gpui::{Hsla, IntoElement, ParentElement as _, PathBuilder, Pixels, Styled as _, WindowId, canvas, div, point, px};

use crate::{fork::tokens, layout::HeaderContent};

/// The project colors in the order spaces take them (`parts.js` `PROJECT_TOKENS`; a test holds them equal).
const PROJECT_TOKENS: [&str; 6] = ["ansi6", "ansi3", "ansi4", "ansi5", "ansi2", "ansi1"];

/// Reading sizes, for a page of prose rather than rows: what you asked, and the answer.
pub const ASKED: Pixels = px(16.);
pub const SAID: Pixels = px(15.);
/// Lines of an answer, open enough to read at length.
pub const SAID_LINE: Pixels = px(24.);

/// The track's column at the left of a page, and where its line runs in it.
pub const TRACK: Pixels = px(48.);
const LINE_LEFT: f32 = 21.;
const LINE: f32 = 3.;
const CENTER: f32 = LINE_LEFT + LINE / 2.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// "It needs you", as text and marks. Never used for anything else.
    pub needs: Hsla,
    /// The color of this view's project.
    pub hue: Hsla,
}

/// The look, with `space`'s project color, or `None` when the theme names none.
pub fn look(space: Option<&str>) -> Option<Look> {
    let named = |name: &str| crate::settings::try_color(name);
    let needs = named("needs")?;
    named("needs_fill")?;
    named("needs_ink")?;
    let hues = [named("hue1")?, named("hue2")?, named("hue3")?];
    let token = space.and_then(|id| crate::mods::shared("space.colors")?.get(id)?.as_str().map(str::to_owned));
    Some(Look { needs, hue: hue_index(token.as_deref()).map_or_else(|| crate::settings::color("dim"), |ix| hues[ix]) })
}

/// Whether the theme names the look.
pub fn on() -> bool {
    look(None).is_some()
}

/// The height of a header `content` draws: at least two lines with the look for `sheet-pane`'s, which
/// names an agent's steps under their marks. Another layout's own headers keep theirs.
pub fn header_height(content: &HeaderContent, height: f32) -> f32 {
    let names_steps = matches!(content, HeaderContent::Mod { name, .. } if name == "sheet-pane");
    if names_steps && height > 0. && on() { height.max(44.) } else { height }
}

/// Which of the three hues a project color draws in: the first for a project with no color yet, and
/// none for one picked by hand, as in `parts.js` `spaceHue`.
fn hue_index(token: Option<&str>) -> Option<usize> {
    token.map_or(Some(0), |t| PROJECT_TOKENS.iter().position(|p| *p == t).map(|ix| ix % 3))
}

thread_local! {
    /// The space each shown session is in, by window: a native view can't ask the model while it draws.
    static SPACES: RefCell<HashMap<(WindowId, String), String>> = RefCell::default();
}

/// Notes the space of every session `window` shows (`(session, space)`), replacing what was noted.
pub fn note_spaces<'a>(window: WindowId, shown: impl Iterator<Item = (&'a str, &'a str)>) {
    SPACES.with_borrow_mut(|map| {
        map.retain(|(w, _), _| *w != window);
        map.extend(shown.map(|(session, space)| ((window, session.to_owned()), space.to_owned())));
    });
}

pub fn space_of(window: WindowId, session: &str) -> Option<String> {
    SPACES.with_borrow(|map| map.get(&(window, session.to_owned())).cloned())
}

/// What stands on the track beside one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Only the line runs by (the agent's words).
    Pass,
    /// Something you said: a ring in the text color.
    You,
    /// A step the agent took: a tick off the line.
    Step,
    /// A helper it sent: a branch that leaves the line and comes back.
    Branch,
    /// It waits for you: the star.
    Held,
    /// What comes next: a hollow dot on a faint line.
    Next,
}

/// The track beside a row, `top` down to the middle of the row's first line. `first`: the line
/// starts at the stop rather than above it.
pub fn track(look: Look, stop: Stop, top: f32, first: bool) -> impl IntoElement {
    let ground = crate::settings::color("background");
    let faint = crate::settings::color("border");
    let line = if stop == Stop::Next { faint } else { look.hue };
    let dot = |size: f32, width: f32, ring: Hsla| {
        div()
            .absolute()
            .left(px(CENTER - size / 2.))
            .top(px(top - size / 2.))
            .size(px(size))
            .rounded(tokens::radius::PILL)
            .border(px(width))
            .border_color(ring)
            .bg(ground)
    };
    let mut column = div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(TRACK)
        .child(div().absolute().left(px(LINE_LEFT)).top(px(if first { top } else { 0. })).bottom_0().w(px(LINE)).bg(line));
    column = match stop {
        Stop::Pass => column,
        Stop::You => column.child(dot(15., 3., crate::settings::color("foreground"))),
        Stop::Next => column.child(dot(11., 2., crate::settings::color("dim"))),
        Stop::Step => column.child(div().absolute().left(px(CENTER)).top(px(top - LINE / 2.)).w(px(11.)).h(px(LINE)).bg(look.hue)),
        Stop::Branch => column
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                        let mut path = PathBuilder::stroke(px(2.5));
                        path.move_to(at(CENTER, top - 22.));
                        path.line_to(at(CENTER + 12.5, top - 11.));
                        path.line_to(at(CENTER + 12.5, top + 11.));
                        path.line_to(at(CENTER, top + 22.));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, look.hue);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(dot(10., 2.5, look.hue).left(px(CENTER + 12.5 - 5.))),
        // The ground behind the star, so the line stops short of its points.
        Stop::Held => column
            .child(div().absolute().left(px(CENTER - 13.)).top(px(top - 13.)).size(px(26.)).rounded(tokens::radius::PILL).bg(ground))
            .child(star(26., look.needs).absolute().left(px(CENTER - 13.)).top(px(top - 13.))),
    };
    column
}

/// The four-point star the sidebar marks "needs you" with.
pub fn star(size: f32, color: Hsla) -> gpui::Svg {
    gpui::svg().data(include_bytes!("../../defaults/mods/astrolabe-agents/star.svg")).flex_none().size(px(size)).text_color(color)
}

/// Where a step of a plan stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepAt {
    Done,
    Now,
    Todo,
}

/// The steps a line of `room` stops shows: all of them, or those around the one going on.
pub fn window_of(steps: &[StepAt], room: usize) -> std::ops::Range<usize> {
    if steps.len() <= room {
        return 0..steps.len();
    }
    let find = |on: fn(&StepAt) -> bool| steps.iter().position(on);
    let now = find(|s| *s == StepAt::Now).or_else(|| find(|s| *s != StepAt::Done)).unwrap_or(steps.len());
    // The one going on sits second from the end, so what comes next still shows.
    let end = (now + 2).clamp(room, steps.len());
    end - room..end
}

/// A plan as a line of named stops, filled as far as it is done. `held`: the step going on waits for you.
pub fn step_line(look: Look, steps: &[(String, StepAt)], held: bool) -> gpui::Div {
    let faint = crate::settings::color("input");
    let dim = crate::settings::color("dim");
    let ground = crate::settings::color("background");
    let last = steps.len().saturating_sub(1);
    div().flex().flex_row().children(steps.iter().enumerate().map(|(i, (name, at))| {
        let half = |left: bool, color: Hsla| {
            let bar = div().absolute().top(px(6.)).h(px(2.)).w(gpui::relative(0.5)).bg(color);
            if left { bar.left_0() } else { bar.right_0() }
        };
        let reached = *at != StepAt::Todo;
        let mark = match at {
            StepAt::Now if held => div().child(star(14., look.needs)),
            StepAt::Now => div().size(px(10.)).rounded(tokens::radius::PILL).border(px(2.)).border_color(look.hue).bg(ground),
            StepAt::Done => div().size(px(8.)).rounded(tokens::radius::PILL).bg(look.hue),
            StepAt::Todo => div().size(px(8.)).rounded(tokens::radius::PILL).border(px(1.5)).border_color(faint).bg(ground),
        };
        let mut stop = div().relative().flex().flex_col().items_center().flex_1().min_w(px(0.)).max_w(px(96.)).gap(px(1.));
        if i > 0 {
            stop = stop.child(half(true, if reached { look.hue } else { faint }));
        }
        if i < last {
            stop = stop.child(half(false, if *at == StepAt::Done { look.hue } else { faint }));
        }
        stop.child(div().relative().h(px(14.)).flex().items_center().justify_center().child(mark)).child(
            div()
                .w_full()
                .px(px(3.))
                .text_center()
                .truncate()
                .text_size(tokens::text::META)
                .text_color(match at {
                    StepAt::Now if held => look.needs,
                    StepAt::Now => crate::settings::color("foreground"),
                    _ => dim,
                })
                .child(name.clone()),
        )
    }))
}

/// "3:05 PM" on this computer's clock, "Dec 23, 3:05 PM" on another day, or `None` for no time (or
/// where the clock can't be asked).
pub fn clock(ms: u64) -> Option<String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    clock_at(ms, u64::try_from(now).ok()?)
}

fn clock_at(ms: u64, now: u64) -> Option<String> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let secs = |ms: u64| i64::try_from(ms / 1000).ok().filter(|s| *s > 0);
    let (date, hour, minute) = local_time(secs(ms)?)?;
    let time = format!("{}:{minute:02} {}", if hour % 12 == 0 { 12 } else { hour % 12 }, if hour < 12 { "AM" } else { "PM" });
    if secs(now).and_then(local_time).is_some_and(|(today, ..)| today == date) {
        return Some(time);
    }
    let month = MONTHS.get(usize::try_from(date.1).ok()?)?;
    Some(format!("{month} {}, {time}", date.2))
}

/// A year, month (from 0) and day.
type Date = (i32, i32, i32);

#[cfg(unix)]
fn local_time(secs: i64) -> Option<(Date, i32, i32)> {
    let at = libc::time_t::try_from(secs).ok()?;
    let mut out = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: both pointers are valid for the call, and `out` is read only when it says it wrote it.
    let tm = unsafe {
        if libc::localtime_r(&at, out.as_mut_ptr()).is_null() {
            return None;
        }
        out.assume_init()
    };
    Some(((tm.tm_year, tm.tm_mon, tm.tm_mday), tm.tm_hour, tm.tm_min))
}

#[cfg(not(unix))]
fn local_time(_: i64) -> Option<(Date, i32, i32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_colors_match_the_mods() {
        let js = include_str!("../../defaults/mods/astrolabe-agents/parts.js");
        let line = js.lines().find(|l| l.starts_with("const PROJECT_TOKENS = ")).expect("parts.js names the project colors");
        let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        assert_eq!(quoted, PROJECT_TOKENS);
        assert_eq!([hue_index(Some("ansi6")), hue_index(Some("ansi3")), hue_index(Some("ansi4")), hue_index(Some("ansi5"))], [Some(0), Some(1), Some(2), Some(0)]);
        assert_eq!([hue_index(None), hue_index(Some("#123456"))], [Some(0), None]);
    }

    #[test]
    fn a_theme_that_names_no_look_has_none() {
        assert!(look(None).is_none() && look(Some("s1")).is_none() && !on());
    }

    #[test]
    fn a_theme_without_the_look_keeps_its_header_height() {
        let head = |name: &str| HeaderContent::Mod { name: name.into(), props: serde_json::Value::Null };
        assert_eq!([header_height(&head("sheet-pane"), 32.), header_height(&head("win98"), 25.)], [32., 25.]);
    }

    #[test]
    fn a_long_plan_shows_the_steps_around_the_one_going_on() {
        use StepAt::*;
        let plan = |done: usize, all: usize| (0..all).map(|i| if i < done { Done } else if i == done { Now } else { Todo }).collect::<Vec<_>>();
        assert_eq!(window_of(&plan(1, 4), 5), 0..4);
        assert_eq!(window_of(&plan(0, 9), 5), 0..5);
        assert_eq!(window_of(&plan(5, 9), 5), 2..7);
        assert_eq!(window_of(&plan(8, 9), 5), 4..9);
        assert_eq!(window_of(&plan(9, 9), 5), 4..9);
        assert_eq!(window_of(&[Todo, Done, Done, Done, Now, Todo], 2), 4..6);
        assert_eq!(window_of(&[], 5), 0..0);
    }

    #[test]
    fn a_window_keeps_only_the_sessions_it_shows() {
        let (a, b) = (WindowId::from(1), WindowId::from(2));
        note_spaces(a, [("s1", "x"), ("s2", "y")].into_iter());
        note_spaces(b, [("s1", "z")].into_iter());
        note_spaces(a, [("s2", "x")].into_iter());
        assert_eq!([space_of(a, "s1"), space_of(a, "s2"), space_of(b, "s1")], [None, Some("x".into()), Some("z".into())]);
    }

    #[cfg(unix)]
    #[test]
    fn the_clock_reads_in_twelve_hours() {
        const AT: u64 = 1_764_878_000_000;
        assert_eq!(clock(0), None);
        let noon = clock_at(AT, AT + 1).unwrap();
        let later = clock_at(AT, AT + 3 * 86_400_000).unwrap();
        assert!(later.starts_with("Dec ") && later.ends_with(&noon), "{later}");
        assert!(noon.ends_with("AM") || noon.ends_with("PM"), "{noon}");
        assert!(!noon.starts_with("0:"), "{noon}");
    }
}
