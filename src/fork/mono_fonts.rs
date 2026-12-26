//! FORK(font-picker): which font families are monospace, for the terminal font picker.
//!
//! A terminal draws every character in a cell as wide as the font's widest
//! ASCII glyph (`font_cell_metrics` in `src/terminal.rs`, as Ghostty does), so
//! a proportional font spreads its letters apart. The settings page asks
//! `monoFonts()` (one seam in `src/mods.rs`) and lists only these families for
//! the terminal; the interface font picker still lists them all.
//!
//! A family counts as monospace when a handful of narrow and wide letters all
//! advance the same. Checking loads each family, so it runs on its own thread
//! once per font list and the answer is kept until fonts are added.

use std::sync::{Arc, Mutex, OnceLock};

use gpui::{TextSystem, font, px};
use herdr_shell::{HostError, HostValue};

/// Narrow, wide and punctuation characters: a monospace font gives them one advance.
const PROBE: &[char] = &['i', 'l', 'm', 'M', 'W', '0', '.', ' '];

static TEXT_SYSTEM: OnceLock<Arc<TextSystem>> = OnceLock::new();

/// The last list checked and its monospace families.
static CHECKED: Mutex<Option<(Vec<String>, Arc<Vec<String>>)>> = Mutex::new(None);

/// Keeps the app's text system for the checks; called where `fonts()` is read.
pub fn note(cx: &gpui::App) {
    let _ = TEXT_SYSTEM.set(cx.text_system().clone());
}

/// Whether `family` is installed and its probe characters share one advance.
pub fn is_monospace(ts: &TextSystem, family: &str) -> bool {
    let id = ts.resolve_font(&font(family.to_owned()));
    // `resolve_font` falls back to another family when this one can't load.
    if ts.get_font_for_id(id).is_none_or(|f| f.family.as_ref() != family) {
        return false;
    }
    let size = px(100.0);
    let mut widths = PROBE.iter().map(|&c| ts.advance(id, size, c).map(|s| f32::from(s.width)));
    let Some(Ok(first)) = widths.next() else { return false };
    // Within 1%: rounding in the font's units, never a real difference in width.
    first > 0.0 && widths.all(|w| w.is_ok_and(|w| (w - first).abs() <= first * 0.01))
}

/// The monospace families in `names`, in the same order.
pub fn monospace(ts: &TextSystem, names: &[String]) -> Vec<String> {
    // `resolve_font` panics when neither the family nor any of GPUI's fallbacks
    // loads (a Linux box without them): that family is left out, the rest checked.
    let check = |n: &String| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| is_monospace(ts, n))).unwrap_or(false);
    names.iter().filter(|n| check(n)).cloned().collect()
}

fn cached(names: &[String]) -> Option<Arc<Vec<String>>> {
    CHECKED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(of, _)| of == names).map(|(_, mono)| mono.clone())
}

fn reply(mono: &[String]) -> HostValue {
    HostValue::Array(mono.iter().map(|n| n.clone().into()).collect())
}

/// The `monoFonts()` host call: `names` (the `fonts()` list) narrowed to monospace families.
pub fn future(names: Vec<String>) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    let (tx, rx) = async_channel::bounded(1);
    if let Some(mono) = cached(&names) {
        let _ = tx.send_blocking(Ok(mono));
    } else if let Some(ts) = TEXT_SYSTEM.get().cloned() {
        let check = move || {
            // One check at a time: a second call waits and then finds the answer kept.
            static RUNNING: Mutex<()> = Mutex::new(());
            let _running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
            let mono = cached(&names).unwrap_or_else(|| {
                let started = std::time::Instant::now();
                let mono = Arc::new(monospace(&ts, &names));
                tracing::info!(families = names.len(), monospace = mono.len(), ms = started.elapsed().as_millis() as u64, "font picker: checked which fonts are monospace");
                *CHECKED.lock().unwrap_or_else(|e| e.into_inner()) = Some((names, mono.clone()));
                mono
            });
            let _ = tx.send_blocking(Ok(mono));
        };
        if let Err(e) = std::thread::Builder::new().name("mono-fonts".into()).spawn(check) {
            tracing::warn!("font picker: cannot start the monospace check: {e}");
        }
    } else {
        let _ = tx.send_blocking(Err("the window has not read its fonts yet"));
    }
    async move {
        match rx.recv().await {
            Ok(Ok(mono)) => Ok(reply(&mono)),
            Ok(Err(e)) => Err(HostError::new(e)),
            Err(_) => Err(HostError::new("the monospace font check stopped")),
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::borrow::Cow;

    fn bundled() -> TextSystem {
        let system = TextSystem::new(Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(crate::settings::DEFAULT_FONT)));
        system.add_fonts(crate::settings::BUNDLED_FONTS.iter().map(|f| Cow::Borrowed(*f)).collect()).unwrap();
        system
    }

    #[test]
    fn only_monospace_families_are_kept() {
        let ts = bundled();
        let names: Vec<String> = ["Geist", "Geist Mono", "JetBrains Mono", "Symbols Nerd Font"].map(String::from).into();
        assert_eq!(monospace(&ts, &names), ["Geist Mono", "JetBrains Mono"]);
    }
}
