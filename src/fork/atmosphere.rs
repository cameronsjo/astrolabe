//! FORK(atmosphere): pass-through GPUI Metal glass atmospheres over panes
//! (Linear CAM-3698).
//!
//! `pane.atmosphere` renders decorative particle presets (`"embers"`,
//! `"shimmer"`, `"frost"`, `"snow"`, or `"off"`) in a zero-hitbox `.absolute()`
//! `gpui::canvas` over the target pane so clicks, selection, scrolling, and
//! hover pass straight through. Active bouts live in a fork-side thread-local
//! table keyed by `(WindowId, pane_id)` so no upstream struct, enum, or
//! signature widens.
//!
//! Frame discipline:
//! - Zero background timers or redraws when idle (`BOUTS` empty).
//! - Unfocused start requests skip inserting a bout cleanly (`"unfocused": true`,
//!   zero frames), while a bout already visible when the window loses focus
//!   completes its `350 ms` exit sweep so no frozen particles remain on screen,
//!   then schedules zero background redraws while unfocused.
//! - Typing any key in the window (`clearsOnTyping`) or losing window focus
//!   transitions every active bout in that window into a `350 ms` thinning
//!   lateral sweep fade-out (`EXIT_MS = 350`, `EXIT_ACROSS = 0.5`) that drops
//!   out of `BOUTS` when finished.
//! - Respects macOS Reduce motion (`crate::fork::a11y`): skips particle
//!   animation cleanly when Reduce motion is active.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, Context, Hsla, IntoElement as _, ParentElement as _, PathBuilder, Pixels,
    Point, Styled as _, Window, WindowId, canvas, div, fill, point, px, size,
};
use serde_json::{Value, json};

use crate::model::Model;

/// Bounds for user-supplied `seconds` on `pane.atmosphere`.
pub const MIN_SECONDS: f64 = 0.5;
pub const MAX_SECONDS: f64 = 120.0;

/// Typing-polite & focus-loss exit sweep duration (`350 ms`) and lateral stagger (`0.5`).
pub const EXIT_MS: u64 = 350;
pub const EXIT_ACROSS: f32 = 0.5;

/// Cap per-frame simulation `dt` so a paused window never leaps particles across the screen.
const MAX_STEP_DT: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    Embers,
    Shimmer,
    Frost,
    Snow,
}

#[derive(Clone, Copy, Debug)]
pub struct PresetSpec {
    pub default_seconds: f64,
    pub count: usize,
    pub starts_scattered: bool,
    pub dims: bool,
    pub shrinks: bool,
    pub cools: bool,
    pub layers: u8,
    pub fade_in_s: f32,
    pub tail_fade_s: f32,
}

impl Preset {
    pub fn parse(raw: &str) -> Result<Option<Self>, String> {
        match raw {
            "embers" => Ok(Some(Self::Embers)),
            "shimmer" => Ok(Some(Self::Shimmer)),
            "frost" => Ok(Some(Self::Frost)),
            "snow" => Ok(Some(Self::Snow)),
            "off" => Ok(None),
            other => Err(format!(
                "pane.atmosphere: unknown preset {other:?}; expected \"embers\", \"shimmer\", \"frost\", \"snow\" or \"off\""
            )),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Embers => "embers",
            Self::Shimmer => "shimmer",
            Self::Frost => "frost",
            Self::Snow => "snow",
        }
    }

    pub const fn spec(self) -> PresetSpec {
        match self {
            Self::Embers => PresetSpec {
                default_seconds: 8.0,
                count: 38,
                starts_scattered: false,
                dims: true,
                shrinks: true,
                cools: true,
                layers: 2,
                fade_in_s: 0.12,
                tail_fade_s: 1.4,
            },
            Self::Shimmer => PresetSpec {
                default_seconds: 10.0,
                count: 32,
                starts_scattered: true,
                dims: false,
                shrinks: false,
                cools: false,
                layers: 2,
                fade_in_s: 0.35,
                tail_fade_s: 1.5,
            },
            Self::Frost => PresetSpec {
                default_seconds: 6.0,
                count: 30,
                starts_scattered: false,
                dims: true,
                shrinks: true,
                cools: false,
                layers: 2,
                fade_in_s: 0.18,
                tail_fade_s: 1.2,
            },
            Self::Snow => PresetSpec {
                default_seconds: 30.0,
                count: 56,
                starts_scattered: true,
                dims: false,
                shrinks: false,
                cools: false,
                layers: 4,
                fade_in_s: 0.45,
                tail_fade_s: 1.8,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OffTarget {
    FocusedOrAll,
    Pane(String),
    All,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParsedRequest {
    Start {
        preset: Preset,
        pane: Option<String>,
        seconds: f64,
    },
    Off {
        target: OffTarget,
    },
}

/// Validates and clamps a finite positive duration in seconds into `[0.5, 120.0]`.
pub fn validate_seconds(raw: f64) -> Result<f64, String> {
    if !raw.is_finite() || raw <= 0.0 {
        return Err("pane.atmosphere: seconds must be a finite positive number".into());
    }
    Ok(raw.clamp(MIN_SECONDS, MAX_SECONDS))
}

fn parse_optional_seconds(args: &Value, default_seconds: f64) -> Result<f64, String> {
    match args.get("seconds") {
        None | Some(Value::Null) => Ok(default_seconds),
        Some(Value::Number(n)) => n
            .as_f64()
            .ok_or_else(|| "pane.atmosphere: seconds must be a finite positive number".to_owned())
            .and_then(validate_seconds),
        Some(_) => Err("pane.atmosphere: seconds must be a finite positive number".into()),
    }
}

fn parse_optional_pane(args: &Value) -> Result<Option<String>, String> {
    match args.get("pane") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_owned()))
            }
        }
        Some(_) => Err("pane.atmosphere: argument pane must be a string (or null to omit it)".into()),
    }
}

/// Parses `pane.atmosphere` JSON arguments into a validated [`ParsedRequest`].
pub fn parse_request(args: &Value) -> Result<ParsedRequest, String> {
    if !args.is_object() {
        return Err("pane.atmosphere: arguments must be an object".into());
    }
    let preset_raw = match args.get("preset") {
        None | Some(Value::Null) => return Err("pane.atmosphere needs preset".into()),
        Some(Value::String(s)) if s.trim().is_empty() => return Err("pane.atmosphere needs preset".into()),
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err("pane.atmosphere: preset must be a string".into()),
    };
    let pane = parse_optional_pane(args)?;
    match Preset::parse(preset_raw)? {
        Some(preset) => {
            if pane.as_deref() == Some("all") {
                return Err("pane.atmosphere: pane \"all\" is only valid with preset \"off\"".into());
            }
            let seconds = parse_optional_seconds(args, preset.spec().default_seconds)?;
            Ok(ParsedRequest::Start { preset, pane, seconds })
        }
        None => {
            // Still validate `seconds` if supplied so malformed inputs never pass silently.
            let _ = parse_optional_seconds(args, MIN_SECONDS)?;
            let target = match pane {
                None => OffTarget::FocusedOrAll,
                Some(p) if p == "all" => OffTarget::All,
                Some(p) => OffTarget::Pane(p),
            };
            Ok(ParsedRequest::Off { target })
        }
    }
}

/// Simple RGB in linear-ish `0.0..=1.0` sRGB components for clean thermal/palette interpolation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RgbColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl RgbColor {
    const fn hex(rgb: u32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
            g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
            b: (rgb & 0xFF) as f32 / 255.0,
        }
    }

    fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
        }
    }

    fn to_hsla(self, alpha: f32) -> Hsla {
        gpui::Rgba {
            r: self.r.clamp(0.0, 1.0),
            g: self.g.clamp(0.0, 1.0),
            b: self.b.clamp(0.0, 1.0),
            a: alpha.clamp(0.0, 1.0),
        }
        .into()
    }
}

// Artificer palette anchors (matched to defaults/themes/{artificer,astrolabe}-*.json).
const EMBER_HOT: RgbColor = RgbColor::hex(0xF5EAD0); // white-gold forge core
const EMBER_GOLD: RgbColor = RgbColor::hex(0xE6C778); // burnished Artificer gold
const EMBER_AMBER: RgbColor = RgbColor::hex(0xDB9B54); // warm amber-copper
const EMBER_COPPER: RgbColor = RgbColor::hex(0xC45C3E); // cooling deep Artificer copper

const SHIMMER_GOLD_BRIGHT: RgbColor = RgbColor::hex(0xF0D896);
const SHIMMER_GOLD_WARM: RgbColor = RgbColor::hex(0xDBBB6F);
const SHIMMER_EMERALD: RgbColor = RgbColor::hex(0x8FBF9B);
const SHIMMER_SAGE: RgbColor = RgbColor::hex(0x6FAE82);

const FROST_ICE: RgbColor = RgbColor::hex(0xDCE8F8);
const FROST_SILVER_BLUE: RgbColor = RgbColor::hex(0xB0C8E6);
const FROST_RIME: RgbColor = RgbColor::hex(0x9BC1BF);

const SNOW_PURE: RgbColor = RgbColor::hex(0xF4F6FA);
const SNOW_SILVER: RgbColor = RgbColor::hex(0xDCE4F2);
const SNOW_MIST: RgbColor = RgbColor::hex(0xB8CAD4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleShape {
    Spark,
    Diamond,
    Star4,
    Crystal,
    SoftDot,
}

#[derive(Clone, Copy, Debug)]
pub struct Particle {
    /// Normalized pane coordinates (`0.0..=1.0` inside the pane box).
    pub x: f32,
    pub y: f32,
    /// Normalized velocity in pane-fractions per second (`vy < 0` rises, `vy > 0` falls).
    pub vx: f32,
    pub vy: f32,
    /// Base radius in logical pixels at zoom 1.0.
    pub radius_px: f32,
    pub base_alpha: f32,
    pub age_s: f32,
    pub lifetime_s: f32,
    /// Stagger delay before first launch for rim-emitted presets (`embers`, `frost`).
    pub delay_s: f32,
    pub sway_amp: f32,
    pub sway_freq: f32,
    pub phase: f32,
    pub spin: f32,
    /// Parallax depth layer (`0..layers`, `0` farthest back, `layers - 1` crisp foreground).
    pub layer: u8,
    /// Deterministic `[0.0, 1.0)` thinning threshold during `clearsOnTyping` sweep.
    pub thin_rank: f32,
    pub tint: RgbColor,
    pub shape: ParticleShape,
}

#[derive(Clone, Copy, Debug)]
pub struct SampledParticle {
    pub x: f32,
    pub y: f32,
    pub radius_px: f32,
    pub alpha: f32,
    pub color: RgbColor,
    pub rotation: f32,
    pub layer: u8,
    pub shape: ParticleShape,
}

/// Fast deterministic SplitMix64 PRNG so particle fields are 100% reproducible from a seed.
#[derive(Clone, Copy, Debug)]
struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as u32) as f32 / ((1u32 << 24) as f32)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }
}

fn seed_for(window: WindowId, pane: &str, preset: Preset, seq: u64) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325 ^ window.as_u64() ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for b in pane.as_bytes().iter().chain(preset.as_str().as_bytes()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}

/// Thermal cooling curve for rising embers (`heat_loss` in `0.0..=1.0`, `0` hot at bottom rim,
/// `1` cooled high in the pane).
pub fn ember_color(heat_loss: f32) -> RgbColor {
    let t = heat_loss.clamp(0.0, 1.0);
    if t < 0.28 {
        EMBER_HOT.lerp(EMBER_GOLD, t / 0.28)
    } else if t < 0.65 {
        EMBER_GOLD.lerp(EMBER_AMBER, (t - 0.28) / 0.37)
    } else {
        EMBER_AMBER.lerp(EMBER_COPPER, (t - 0.65) / 0.35)
    }
}

/// One active atmosphere bout on a pane.
#[derive(Clone, Debug)]
pub struct Bout {
    pub preset: Preset,
    pub duration: Duration,
    started_at: Instant,
    last_step_at: Instant,
    exit_started_at: Option<Instant>,
    rng: Rng,
    particles: Vec<Particle>,
}

impl Bout {
    pub fn new(preset: Preset, seconds: f64, seed: u64, now: Instant) -> Self {
        let clamped = seconds.clamp(MIN_SECONDS, MAX_SECONDS);
        let spec = preset.spec();
        let mut rng = Rng::new(seed);
        let mut particles = Vec::with_capacity(spec.count);
        for i in 0..spec.count {
            particles.push(seed_particle(preset, i, spec.count, &mut rng, true));
        }
        Self {
            preset,
            duration: Duration::from_secs_f64(clamped),
            started_at: now,
            last_step_at: now,
            exit_started_at: None,
            rng,
            particles,
        }
    }

    #[cfg(test)]
    pub fn particles(&self) -> &[Particle] {
        &self.particles
    }

    /// Transitions this bout into the `350 ms` typing/focus-loss exit sweep if not already exiting.
    pub fn begin_exit(&mut self, now: Instant) -> bool {
        if self.exit_started_at.is_some() {
            return false;
        }
        self.exit_started_at = Some(now);
        true
    }

    pub fn is_finished(&self, now: Instant) -> bool {
        if now.saturating_duration_since(self.started_at) >= self.duration {
            return true;
        }
        if let Some(exit_at) = self.exit_started_at
            && now.saturating_duration_since(exit_at) >= Duration::from_millis(EXIT_MS)
        {
            return true;
        }
        false
    }

    /// Steps particle positions forward to `now` in bounded sub-steps.
    pub fn step_to(&mut self, now: Instant) {
        let raw_dt = now.saturating_duration_since(self.last_step_at).as_secs_f32();
        self.last_step_at = now;
        if raw_dt <= 0.0 {
            return;
        }
        let elapsed_s = now.saturating_duration_since(self.started_at).as_secs_f32();
        let duration_s = self.duration.as_secs_f32();
        let spec = self.preset.spec();
        let emitting = self.exit_started_at.is_none()
            && elapsed_s < (duration_s - spec.tail_fade_s).max(duration_s * 0.55);

        let mut remaining = raw_dt.min(0.25);
        while remaining > 0.0 {
            let dt = remaining.min(MAX_STEP_DT);
            remaining -= dt;
            self.step_slice(dt, elapsed_s, emitting);
        }
    }

    fn step_slice(&mut self, dt: f32, elapsed_s: f32, emitting: bool) {
        let preset = self.preset;
        let count = self.particles.len();
        for (i, p) in self.particles.iter_mut().enumerate() {
            if p.delay_s > 0.0 {
                if dt < p.delay_s {
                    p.delay_s -= dt;
                    continue;
                }
                let leftover = dt - p.delay_s;
                p.delay_s = 0.0;
                advance_one(preset, p, leftover, elapsed_s);
            } else {
                advance_one(preset, p, dt, elapsed_s);
            }

            let out_of_bounds = match preset {
                Preset::Embers => p.age_s >= p.lifetime_s || p.y < -0.06,
                Preset::Frost => p.age_s >= p.lifetime_s || p.y > 0.72,
                Preset::Shimmer => p.age_s >= p.lifetime_s,
                Preset::Snow => p.y > 1.05,
            };

            if out_of_bounds && emitting {
                *p = match preset {
                    Preset::Snow => {
                        let mut next = seed_particle(preset, i, count, &mut self.rng, false);
                        next.layer = p.layer;
                        apply_snow_layer(&mut next, p.layer, &mut self.rng);
                        next.y = -0.03 - self.rng.range(0.0, 0.04);
                        next
                    }
                    Preset::Shimmer => {
                        let mut next = seed_particle(preset, i, count, &mut self.rng, false);
                        next.age_s = 0.0;
                        next
                    }
                    Preset::Embers | Preset::Frost => {
                        let mut next = seed_particle(preset, i, count, &mut self.rng, false);
                        next.delay_s = 0.0;
                        next
                    }
                };
            }
        }
    }

    /// Evaluates visible particles at `now`, applying preset lifecycle (cooling, dimming,
    /// shrinking, twinkling) and the `350 ms` `clearsOnTyping` thinning lateral sweep.
    pub fn sample(&self, now: Instant, out: &mut Vec<SampledParticle>) {
        out.clear();
        if self.is_finished(now) {
            return;
        }
        let elapsed_s = now.saturating_duration_since(self.started_at).as_secs_f32();
        let duration_s = self.duration.as_secs_f32();
        let spec = self.preset.spec();

        // At frame 0 (`elapsed_s == 0`), start from a small nonzero floor so the first painted
        // frame already draws faint emerging glints instead of an empty batch.
        let bout_in = if spec.fade_in_s > 0.0 {
            (elapsed_s / spec.fade_in_s).clamp(0.15, 1.0)
        } else {
            1.0
        };
        let time_left = (duration_s - elapsed_s).max(0.0);
        let bout_out = if spec.tail_fade_s > 0.0 && time_left < spec.tail_fade_s {
            (time_left / spec.tail_fade_s).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let bout_env = bout_in * bout_out;
        if bout_env <= 0.001 {
            return;
        }

        let exit_t = self.exit_started_at.map(|at| {
            (now.saturating_duration_since(at).as_secs_f32() / (EXIT_MS as f32 / 1000.0))
                .clamp(0.0, 1.0)
        });

        for p in &self.particles {
            if p.delay_s > 0.0 {
                continue;
            }
            let life_t = (p.age_s / p.lifetime_s.max(0.05)).clamp(0.0, 1.0);
            let rise = (1.0 - p.y).clamp(0.0, 1.0);
            let progress = if spec.cools {
                life_t.max(rise * 0.85).clamp(0.0, 1.0)
            } else {
                life_t
            };
            let color = if spec.cools { ember_color(progress) } else { p.tint };
            let shrink_factor = if spec.shrinks {
                let rate = if spec.cools { 0.62 } else { 0.38 };
                1.0 - rate * progress
            } else {
                1.0
            };
            let dim_factor = if spec.dims {
                let power = if spec.cools { 1.35 } else { 1.25 };
                (1.0 - progress).powf(power)
            } else {
                1.0
            };

            let (mut radius, mut alpha) = match self.preset {
                Preset::Embers => {
                    if life_t >= 1.0 || p.y < -0.06 {
                        continue;
                    }
                    let ignite = (p.age_s / 0.08).clamp(0.25, 1.0);
                    (p.radius_px * shrink_factor, p.base_alpha * ignite * dim_factor * bout_out)
                }
                Preset::Shimmer => {
                    if life_t >= 1.0 {
                        continue;
                    }
                    let bell = (life_t * std::f32::consts::PI).sin();
                    let twinkle = 0.58 + 0.42 * (p.phase + elapsed_s * p.sway_freq * 1.4).sin();
                    (
                        p.radius_px * shrink_factor * (0.85 + 0.25 * twinkle),
                        p.base_alpha * dim_factor * bell * twinkle * bout_env,
                    )
                }
                Preset::Frost => {
                    if life_t >= 1.0 || p.y > 0.75 {
                        continue;
                    }
                    let arrive = (p.age_s / 0.14).clamp(0.25, 1.0);
                    (p.radius_px * shrink_factor, p.base_alpha * arrive * dim_factor * bout_out)
                }
                Preset::Snow => {
                    if p.y > 1.06 || p.y < -0.06 {
                        continue;
                    }
                    (p.radius_px * shrink_factor, p.base_alpha * dim_factor * bout_env)
                }
            };

            let mut x = p.x;
            if let Some(et) = exit_t {
                // Lateral left-to-right clearing wave across the pane (`EXIT_ACROSS = 0.5`):
                // the left prompt region clears in 175 ms, sweeping smoothly right by 350 ms.
                let span = (1.0 - EXIT_ACROSS).max(0.05);
                let local_t = ((et - x.clamp(0.0, 1.0) * EXIT_ACROSS) / span).clamp(0.0, 1.0);
                // Progressive thinning: higher-rank motes drop early as the sweep passes.
                if local_t >= 1.0 || p.thin_rank < local_t * 0.65 {
                    continue;
                }
                let sweep_ease = local_t * local_t;
                x += sweep_ease * 0.065;
                radius *= 1.0 - 0.35 * local_t;
                alpha *= (1.0 - local_t).powi(2);
            }

            if alpha <= 0.008 || radius <= 0.15 {
                continue;
            }
            // Adjust pale highlights slightly only when drawn on light theme paper: `sample` keeps
            // pure preset colors so thermal cooling tests inspect unmodified RGB values.
            let clamped_color = RgbColor {
                r: color.r.clamp(0.0, 1.0),
                g: color.g.clamp(0.0, 1.0),
                b: color.b.clamp(0.0, 1.0),
            };
            out.push(SampledParticle {
                x,
                y: p.y,
                radius_px: radius,
                alpha: alpha.clamp(0.0, 1.0),
                color: clamped_color,
                rotation: p.phase + elapsed_s * p.spin,
                layer: p.layer,
                shape: p.shape,
            });
        }
    }
}

fn advance_one(preset: Preset, p: &mut Particle, dt: f32, elapsed_s: f32) {
    p.age_s += dt;
    let sway = (p.phase + (elapsed_s + p.age_s) * p.sway_freq).sin() * p.sway_amp;
    p.x += (p.vx + sway) * dt;
    p.y += p.vy * dt;
    match preset {
        Preset::Shimmer | Preset::Snow => {
            if p.x < -0.03 {
                p.x += 1.06;
            } else if p.x > 1.03 {
                p.x -= 1.06;
            }
            if preset == Preset::Shimmer {
                if p.y < 0.02 {
                    p.y += 0.96;
                } else if p.y > 0.98 {
                    p.y -= 0.96;
                }
            }
        }
        Preset::Embers | Preset::Frost => {
            p.x = p.x.clamp(-0.04, 1.04);
        }
    }
}

fn apply_snow_layer(p: &mut Particle, layer: u8, rng: &mut Rng) {
    p.layer = layer;
    match layer {
        // 2 fine sub-pixel translucent background layers:
        0 => {
            p.shape = ParticleShape::SoftDot;
            p.radius_px = rng.range(0.75, 1.25);
            p.base_alpha = rng.range(0.16, 0.26);
            p.vy = rng.range(0.035, 0.055);
            p.vx = rng.range(-0.008, 0.008);
            p.sway_amp = rng.range(0.006, 0.014);
            p.tint = SNOW_MIST.lerp(SNOW_SILVER, rng.f32());
        }
        1 => {
            p.shape = ParticleShape::SoftDot;
            p.radius_px = rng.range(1.25, 1.75);
            p.base_alpha = rng.range(0.25, 0.36);
            p.vy = rng.range(0.062, 0.092);
            p.vx = rng.range(-0.012, 0.012);
            p.sway_amp = rng.range(0.010, 0.020);
            p.tint = SNOW_SILVER;
        }
        // 2 crisp foreground crystal layers:
        2 => {
            p.shape = ParticleShape::Crystal;
            p.radius_px = rng.range(2.05, 2.85);
            p.base_alpha = rng.range(0.42, 0.56);
            p.vy = rng.range(0.108, 0.148);
            p.vx = rng.range(-0.016, 0.016);
            p.sway_amp = rng.range(0.016, 0.028);
            p.tint = SNOW_SILVER.lerp(SNOW_PURE, 0.6);
        }
        _ => {
            p.shape = ParticleShape::Crystal;
            p.radius_px = rng.range(2.95, 4.10);
            p.base_alpha = rng.range(0.56, 0.72);
            p.vy = rng.range(0.165, 0.225);
            p.vx = rng.range(-0.022, 0.022);
            p.sway_amp = rng.range(0.022, 0.038);
            p.tint = SNOW_PURE;
        }
    }
}

fn seed_particle(preset: Preset, index: usize, total: usize, rng: &mut Rng, initial: bool) -> Particle {
    let spec = preset.spec();
    let total_f = (total.max(1)) as f32;
    let stratified_x = ((index as f32 + rng.range(0.12, 0.88)) / total_f).clamp(0.0, 1.0);
    let phase = rng.range(0.0, TAU);
    let thin_rank = rng.f32();
    let scattered_y = if initial && spec.starts_scattered {
        Some(0.04 + (((index * 11 + 3) % total.max(1)) as f32 + rng.range(0.12, 0.88)) / total_f * 0.92)
    } else {
        None
    };

    match preset {
        Preset::Embers => {
            let is_glint = index % 4 == 0;
            let layer = u8::from(is_glint) % spec.layers.max(1);
            let lifetime_s = rng.range(1.8, 3.5);
            // Keep the first wave live at frame 0 so the bottom rim lights immediately.
            let delay_s = if initial && index >= 8 {
                rng.range(0.04, 1.15)
            } else {
                0.0
            };
            Particle {
                x: 0.04 + stratified_x * 0.92,
                y: scattered_y.unwrap_or_else(|| 1.0 + rng.range(-0.01, 0.035)),
                vx: rng.range(-0.028, 0.028),
                vy: -rng.range(0.17, 0.37),
                radius_px: if is_glint { rng.range(2.6, 4.4) } else { rng.range(1.2, 2.8) },
                base_alpha: if is_glint { rng.range(0.62, 0.84) } else { rng.range(0.52, 0.78) },
                age_s: 0.0,
                lifetime_s,
                delay_s,
                sway_amp: rng.range(0.010, 0.026),
                sway_freq: rng.range(1.6, 3.4),
                phase,
                spin: rng.range(-0.8, 0.8),
                layer,
                thin_rank,
                tint: EMBER_GOLD,
                shape: if is_glint { ParticleShape::Diamond } else { ParticleShape::Spark },
            }
        }
        Preset::Shimmer => {
            let is_star = index % 2 == 0;
            let is_emerald = index % 5 == 1 || index % 5 == 3;
            let tint = match (is_emerald, rng.f32() > 0.5) {
                (false, true) => SHIMMER_GOLD_BRIGHT,
                (false, false) => SHIMMER_GOLD_WARM,
                (true, true) => SHIMMER_EMERALD,
                (true, false) => SHIMMER_SAGE,
            };
            let lifetime_s = rng.range(3.2, 5.8);
            let y = scattered_y.unwrap_or_else(|| rng.range(0.06, 0.94));
            let age_s = if initial { rng.range(0.12, 0.82) * lifetime_s } else { 0.0 };
            Particle {
                x: 0.05 + stratified_x * 0.90,
                y,
                vx: rng.range(-0.016, 0.016),
                vy: rng.range(-0.022, 0.010),
                radius_px: if is_star { rng.range(3.0, 5.2) } else { rng.range(1.2, 2.3) },
                base_alpha: if is_star { rng.range(0.46, 0.72) } else { rng.range(0.28, 0.48) },
                age_s,
                lifetime_s,
                delay_s: 0.0,
                sway_amp: rng.range(0.006, 0.016),
                sway_freq: rng.range(1.1, 2.4),
                phase,
                spin: rng.range(-0.35, 0.35),
                layer: u8::from(is_star) % spec.layers.max(1),
                thin_rank,
                tint,
                shape: if is_star { ParticleShape::Star4 } else { ParticleShape::SoftDot },
            }
        }
        Preset::Frost => {
            let is_crystal = index % 3 == 0;
            let tint = match index % 3 {
                0 => FROST_ICE,
                1 => FROST_SILVER_BLUE,
                _ => FROST_RIME,
            };
            let lifetime_s = rng.range(1.6, 2.9);
            let delay_s = if initial && index >= 8 {
                rng.range(0.03, 0.85)
            } else {
                0.0
            };
            Particle {
                x: 0.04 + stratified_x * 0.92,
                y: scattered_y.unwrap_or_else(|| rng.range(-0.025, 0.02)),
                vx: rng.range(-0.018, 0.018),
                vy: rng.range(0.085, 0.205),
                radius_px: if is_crystal { rng.range(2.4, 3.9) } else { rng.range(1.0, 1.9) },
                base_alpha: if is_crystal { rng.range(0.42, 0.62) } else { rng.range(0.26, 0.44) },
                age_s: 0.0,
                lifetime_s,
                delay_s,
                sway_amp: rng.range(0.010, 0.024),
                sway_freq: rng.range(1.3, 2.6),
                phase,
                spin: rng.range(-0.7, 0.7),
                layer: u8::from(is_crystal) % spec.layers.max(1),
                thin_rank,
                tint,
                shape: if is_crystal { ParticleShape::Crystal } else { ParticleShape::SoftDot },
            }
        }
        Preset::Snow => {
            let layer_count = usize::from(spec.layers.max(1));
            let layer = ((index * layer_count) / total.max(1)).min(layer_count - 1) as u8;
            let y = scattered_y.unwrap_or(-0.03);
            let mut p = Particle {
                x: 0.02 + stratified_x * 0.96,
                y,
                vx: 0.0,
                vy: 0.08,
                radius_px: 1.5,
                base_alpha: 0.35,
                age_s: 0.0,
                lifetime_s: 120.0,
                delay_s: 0.0,
                sway_amp: 0.015,
                sway_freq: rng.range(0.9, 1.9),
                phase,
                spin: rng.range(-0.6, 0.6),
                layer,
                thin_rank,
                tint: SNOW_PURE,
                shape: ParticleShape::SoftDot,
            };
            apply_snow_layer(&mut p, layer, rng);
            p
        }
    }
}

thread_local! {
    /// Active atmosphere bouts keyed by `(WindowId, pane_id)`. Kept fork-side so no upstream
    /// model, layout, or window struct widens.
    static BOUTS: RefCell<HashMap<(WindowId, String), Bout>> = RefCell::default();
    static SEQ: Cell<u64> = const { Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    static CLOCK_OFFSET: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    /// Defaults to `Some(false)` in unit/window tests so tests stay deterministic even if the
    /// developer's Mac has Accessibility Reduce motion enabled; `with_reduce_motion` tests both.
    static REDUCE_MOTION_OVERRIDE: Cell<Option<bool>> = const { Cell::new(Some(false)) };
}

#[cfg(not(test))]
fn clock_now() -> Instant {
    Instant::now()
}

#[cfg(test)]
fn clock_now() -> Instant {
    Instant::now() + CLOCK_OFFSET.with(Cell::get)
}

fn is_reduced_motion() -> bool {
    #[cfg(test)]
    if let Some(override_val) = REDUCE_MOTION_OVERRIDE.with(Cell::get) {
        return override_val;
    }
    crate::fork::a11y::calm()
        || crate::mods::shared(crate::fork::a11y::REDUCE_MOTION_KEY) == Some(Value::Bool(true))
}

fn refresh_reduce_motion() {
    #[cfg(test)]
    if REDUCE_MOTION_OVERRIDE.with(Cell::get).is_some() {
        return;
    }
    crate::fork::a11y::publish_reduce_motion();
}

fn is_model_pane(model: &Model, pane: &str) -> bool {
    model
        .tab_of(pane)
        .and_then(|tab| tab.root.find(pane))
        .is_some_and(|node| node.is_pane())
}

/// Pure model-checked command execution so unit tests and `AppWindow::dispatch` run one path.
pub(crate) fn apply_request(
    window_id: WindowId,
    window_active: bool,
    args: &Value,
    focused_pane: Option<String>,
    model: &Model,
    now: Instant,
) -> Result<(Value, bool), String> {
    match parse_request(args)? {
        ParsedRequest::Off { target } => match target {
            OffTarget::All => {
                let cleared = clear_window(window_id);
                Ok((json!({ "ok": true, "preset": "off", "pane": "all", "cleared": cleared }), cleared > 0))
            }
            OffTarget::Pane(pane) => {
                if !is_model_pane(model, &pane) {
                    return Err(format!("pane.atmosphere: no pane {pane:?}"));
                }
                let removed = clear_pane(window_id, &pane);
                Ok((json!({ "ok": true, "preset": "off", "pane": pane, "cleared": usize::from(removed) }), removed))
            }
            OffTarget::FocusedOrAll => {
                if let Some(pane) = focused_pane.filter(|p| is_model_pane(model, p)) {
                    let removed = clear_pane(window_id, &pane);
                    Ok((json!({ "ok": true, "preset": "off", "pane": pane, "cleared": usize::from(removed) }), removed))
                } else {
                    let cleared = clear_window(window_id);
                    Ok((json!({ "ok": true, "preset": "off", "cleared": cleared }), cleared > 0))
                }
            }
        },
        ParsedRequest::Start { preset, pane, seconds } => {
            let target = pane
                .or(focused_pane)
                .ok_or_else(|| "pane.atmosphere: no focused pane".to_owned())?;
            if !is_model_pane(model, &target) {
                return Err(format!("pane.atmosphere: no pane {target:?}"));
            }
            refresh_reduce_motion();
            if is_reduced_motion() {
                let removed = clear_pane(window_id, &target);
                return Ok((
                    json!({
                        "ok": true,
                        "pane": target,
                        "preset": preset.as_str(),
                        "seconds": seconds,
                        "reduced_motion": true,
                    }),
                    removed,
                ));
            }
            if !window_active {
                let removed = clear_pane(window_id, &target);
                return Ok((
                    json!({
                        "ok": true,
                        "pane": target,
                        "preset": preset.as_str(),
                        "seconds": seconds,
                        "unfocused": true,
                    }),
                    removed,
                ));
            }
            let seq = SEQ.with(|s| {
                let next = s.get().wrapping_add(1);
                s.set(next);
                next
            });
            let seed = seed_for(window_id, &target, preset, seq);
            let bout = Bout::new(preset, seconds, seed, now);
            BOUTS.with_borrow_mut(|map| {
                map.insert((window_id, target.clone()), bout);
            });
            Ok((
                json!({
                    "ok": true,
                    "pane": target,
                    "preset": preset.as_str(),
                    "seconds": seconds,
                }),
                true,
            ))
        }
    }
}

/// Runs `pane.atmosphere` from `AppWindow::dispatch`.
pub(crate) fn run_command<V: 'static>(
    args: &Value,
    focused_pane: Option<String>,
    model: &Model,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Result<Value, String> {
    let win_id = window.window_handle().window_id();
    let (reply, changed) = apply_request(
        win_id,
        window.is_window_active(),
        args,
        focused_pane,
        model,
        clock_now(),
    )?;
    if changed {
        cx.notify();
    }
    Ok(reply)
}

/// Clears one pane's active bout in `window_id`, returning whether one was active.
pub fn clear_pane(window_id: WindowId, pane: &str) -> bool {
    BOUTS.with_borrow_mut(|map| map.remove(&(window_id, pane.to_owned())).is_some())
}

/// Clears every active bout in `window_id`, returning how many were removed.
pub fn clear_window(window_id: WindowId) -> usize {
    BOUTS.with_borrow_mut(|map| {
        let before = map.len();
        map.retain(|(w, _), _| *w != window_id);
        before - map.len()
    })
}

/// Transitions every active non-exiting bout in `window_id` into the `350 ms` exit sweep.
pub fn begin_exit_window_at(window_id: WindowId, now: Instant) -> bool {
    BOUTS.with_borrow_mut(|map| {
        if map.is_empty() {
            return false;
        }
        let mut transitioned = false;
        for ((w, _), bout) in map.iter_mut() {
            if *w == window_id && bout.begin_exit(now) {
                transitioned = true;
            }
        }
        transitioned
    })
}

/// Steps and prunes active bouts in `window_id` at `now`. When `window_active` is false, active
/// bouts transition into the `350 ms` exit state and drop out once finished.
pub fn step_window_at(window_id: WindowId, window_active: bool, now: Instant) -> usize {
    if is_reduced_motion() {
        clear_window(window_id);
        return 0;
    }
    BOUTS.with_borrow_mut(|map| {
        if map.is_empty() {
            return 0;
        }
        if !window_active {
            for ((w, _), bout) in map.iter_mut() {
                if *w == window_id {
                    let _ = bout.begin_exit(now);
                }
            }
        }
        map.retain(|(w, _), bout| {
            if *w != window_id {
                return true;
            }
            if bout.is_finished(now) {
                return false;
            }
            bout.step_to(now);
            !bout.is_finished(now)
        });
        map.keys().filter(|(w, _)| *w == window_id).count()
    })
}

/// Number of active bouts in `window_id`.
#[cfg(test)]
pub fn active_count(window_id: WindowId) -> usize {
    BOUTS.with_borrow(|map| map.keys().filter(|(w, _)| *w == window_id).count())
}

/// Installs keydown (`clearsOnTyping`), window-deactivation, and release cleanup hooks for `window`.
pub(crate) fn observe_window<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    let win_id = window.window_handle().window_id();
    let weak = cx.weak_entity();
    let key_sub = cx.intercept_keystrokes(move |event, window, _| {
        if window.window_handle().window_id() == win_id
            && !event.keystroke.is_modifier_key()
            && weak.upgrade().is_some()
            && begin_exit_window_at(win_id, clock_now())
        {
            window.refresh();
        }
    });
    cx.observe_window_activation(window, move |_, window, _| {
        if !window.is_window_active() && begin_exit_window_at(win_id, clock_now()) {
            window.refresh();
        }
    })
    .detach();
    cx.on_release(move |_, _| {
        drop(key_sub);
        clear_window(win_id);
    })
    .detach();
}

/// Advances and prunes active bouts for `window` at the top of `AppWindow::render`.
pub(crate) fn tick_window(window: &mut Window, model: &Model) {
    let has_any = BOUTS.with_borrow(|map| !map.is_empty());
    if !has_any {
        return;
    }
    let win_id = window.window_handle().window_id();
    BOUTS.with_borrow_mut(|map| {
        map.retain(|(w, pane), _| *w != win_id || is_model_pane(model, pane));
    });
    let _ = step_window_at(win_id, window.is_window_active(), clock_now());
}

/// Wraps a rendered pane element with a zero-hitbox pass-through Metal `gpui::canvas` overlay
/// when an atmosphere is active on `pane_id`. Returns `inner` untouched when idle.
pub(crate) fn wrap_pane(pane_id: &str, inner: AnyElement) -> AnyElement {
    let active_for_pane = BOUTS.with_borrow(|map| {
        !map.is_empty() && map.keys().any(|(_, p)| p == pane_id)
    });
    if !active_for_pane || is_reduced_motion() {
        return inner;
    }
    let pane = pane_id.to_owned();
    div()
        .flex()
        .size_full()
        .relative()
        .overflow_hidden()
        .child(inner)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    paint_pane(window.window_handle().window_id(), &pane, bounds, window);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}

fn adapt_for_ground(color: RgbColor, preset: Preset, light_ground: bool) -> RgbColor {
    if !light_ground {
        return color;
    }
    match preset {
        Preset::Frost | Preset::Snow => color.lerp(RgbColor::hex(0x52749E), 0.48),
        Preset::Embers => color.lerp(RgbColor::hex(0xB8562E), 0.28),
        Preset::Shimmer => color.lerp(RgbColor::hex(0x8C6518), 0.24),
    }
}

fn paint_pane(window_id: WindowId, pane: &str, bounds: Bounds<Pixels>, window: &mut Window) {
    if is_reduced_motion() {
        clear_window(window_id);
        return;
    }
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if width < 2.0 || height < 2.0 {
        return;
    }
    let now = clock_now();
    let mut drawn = Vec::new();
    let state = BOUTS.with_borrow_mut(|map| {
        let key = (window_id, pane.to_owned());
        let Some(bout) = map.get(&key) else {
            return None;
        };
        if bout.is_finished(now) {
            map.remove(&key);
            return None;
        }
        let preset = bout.preset;
        let exiting = bout.exit_started_at.is_some();
        bout.sample(now, &mut drawn);
        Some((preset, exiting))
    });
    let Some((preset, exiting)) = state else {
        return;
    };

    // Sort back-to-front by parallax layer so foreground crystals paint crisp over fine mist.
    drawn.sort_by_key(|p| p.layer);

    let zoom = crate::settings::zoom().max(0.5);
    let light_ground = crate::settings::color("background").l > 0.55;
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);

    for p in &drawn {
        let cx_px = ox + p.x * width;
        let cy_px = oy + p.y * height;
        let r = (p.radius_px * zoom).max(0.5);
        let rgb = adapt_for_ground(p.color, preset, light_ground);
        paint_particle(window, point(px(cx_px), px(cy_px)), r, rgb, p.alpha, p.rotation, p.shape);
    }

    // Schedule the next frame while a visible pane's bout is live in a focused window, OR while
    // finishing a bounded 350 ms exit sweep so focus loss wipes the framebuffer clean before stopping.
    if window.is_window_active() || exiting {
        window.request_animation_frame();
    }
}

fn paint_circle(window: &mut Window, center: Point<Pixels>, radius: f32, color: Hsla) {
    let d = radius * 2.0;
    let origin = point(center.x - px(radius), center.y - px(radius));
    window.paint_quad(fill(Bounds::new(origin, size(px(d), px(d))), color).corner_radii(px(radius)));
}

fn paint_particle(
    window: &mut Window,
    center: Point<Pixels>,
    r: f32,
    rgb: RgbColor,
    alpha: f32,
    rotation: f32,
    shape: ParticleShape,
) {
    match shape {
        ParticleShape::SoftDot => {
            paint_circle(window, center, r * 1.85, rgb.to_hsla(alpha * 0.20));
            paint_circle(window, center, r, rgb.to_hsla(alpha));
        }
        ParticleShape::Spark => {
            paint_circle(window, center, r * 2.15, rgb.to_hsla(alpha * 0.24));
            let core = rgb.lerp(EMBER_HOT, 0.38);
            paint_circle(window, center, r, core.to_hsla(alpha));
        }
        ParticleShape::Diamond => {
            paint_circle(window, center, r * 1.65, rgb.to_hsla(alpha * 0.18));
            let (cx_f, cy_f) = (f32::from(center.x), f32::from(center.y));
            let verts = [
                point(px(cx_f), px(cy_f - r * 1.25)),
                point(px(cx_f + r * 0.82), px(cy_f)),
                point(px(cx_f), px(cy_f + r * 1.25)),
                point(px(cx_f - r * 0.82), px(cy_f)),
            ];
            let mut path = PathBuilder::fill();
            path.add_polygon(&verts, true);
            if let Ok(built) = path.build() {
                window.paint_path(built, rgb.to_hsla(alpha));
            }
        }
        ParticleShape::Star4 => {
            paint_circle(window, center, r * 1.75, rgb.to_hsla(alpha * 0.16));
            let (cx_f, cy_f) = (f32::from(center.x), f32::from(center.y));
            let w = r * 0.26;
            let verts = [
                point(px(cx_f), px(cy_f - r)),
                point(px(cx_f + w), px(cy_f - w)),
                point(px(cx_f + r), px(cy_f)),
                point(px(cx_f + w), px(cy_f + w)),
                point(px(cx_f), px(cy_f + r)),
                point(px(cx_f - w), px(cy_f + w)),
                point(px(cx_f - r), px(cy_f)),
                point(px(cx_f - w), px(cy_f - w)),
            ];
            let mut path = PathBuilder::fill();
            path.add_polygon(&verts, true);
            if let Ok(built) = path.build() {
                window.paint_path(built, rgb.to_hsla(alpha));
            }
            paint_circle(window, center, (r * 0.28).max(0.5), RgbColor::hex(0xFFF9E8).to_hsla((alpha * 1.1).min(0.95)));
        }
        ParticleShape::Crystal => {
            paint_circle(window, center, r * 1.45, rgb.to_hsla(alpha * 0.15));
            let (cx_f, cy_f) = (f32::from(center.x), f32::from(center.y));
            let stroke_w = (r * 0.26).clamp(0.75, 1.35);
            let mut path = PathBuilder::stroke(px(stroke_w));
            for arm in 0..3 {
                let angle = rotation + (arm as f32) * (std::f32::consts::PI / 3.0);
                let (sin_a, cos_a) = angle.sin_cos();
                let dx = cos_a * r;
                let dy = sin_a * r;
                path.move_to(point(px(cx_f - dx), px(cy_f - dy)));
                path.line_to(point(px(cx_f + dx), px(cy_f + dy)));
            }
            if let Ok(built) = path.build() {
                window.paint_path(built, rgb.to_hsla(alpha));
            }
            paint_circle(window, center, (r * 0.34).max(0.5), rgb.to_hsla((alpha * 1.15).min(0.92)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tab;
    use gpui::{InteractiveElement as _, StatefulInteractiveElement as _, TestAppContext, WindowOptions};
    use std::rc::Rc;

    fn reset_test_state() {
        BOUTS.with_borrow_mut(HashMap::clear);
        CLOCK_OFFSET.with(|c| c.set(Duration::ZERO));
        REDUCE_MOTION_OVERRIDE.with(|r| r.set(Some(false)));
    }

    fn with_reduce_motion<R>(enabled: bool, f: impl FnOnce() -> R) -> R {
        let prev = REDUCE_MOTION_OVERRIDE.with(|r| r.replace(Some(enabled)));
        let out = f();
        REDUCE_MOTION_OVERRIDE.with(|r| r.set(prev));
        out
    }

    fn two_pane_model() -> Model {
        let mut model = Model::default();
        model.add_space("s1", "alpha", "/", Tab::new("t1", "", "p1", "term-1"));
        assert!(model.split("p1", crate::layout::Axis::Row, "p2", "term-2"));
        model.select_tab("t1");
        model.focus_pane("p1");
        model
    }

    #[test]
    fn preset_parsing_and_seconds_validation() {
        reset_test_state();
        for (name, expected, default_s) in [
            ("embers", Preset::Embers, 8.0),
            ("shimmer", Preset::Shimmer, 10.0),
            ("frost", Preset::Frost, 6.0),
            ("snow", Preset::Snow, 30.0),
        ] {
            let parsed = parse_request(&json!({ "preset": name })).unwrap();
            assert_eq!(
                parsed,
                ParsedRequest::Start { preset: expected, pane: None, seconds: default_s }
            );
        }
        assert_eq!(
            parse_request(&json!({ "preset": "off" })).unwrap(),
            ParsedRequest::Off { target: OffTarget::FocusedOrAll }
        );
        assert_eq!(
            parse_request(&json!({ "preset": "off", "pane": "all" })).unwrap(),
            ParsedRequest::Off { target: OffTarget::All }
        );
        assert_eq!(
            parse_request(&json!({ "preset": "off", "pane": "p2" })).unwrap(),
            ParsedRequest::Off { target: OffTarget::Pane("p2".into()) }
        );

        // Clamping finite positive seconds into [0.5, 120.0].
        assert_eq!(validate_seconds(0.05).unwrap(), MIN_SECONDS);
        assert_eq!(validate_seconds(0.5).unwrap(), 0.5);
        assert_eq!(validate_seconds(14.25).unwrap(), 14.25);
        assert_eq!(validate_seconds(120.0).unwrap(), 120.0);
        assert_eq!(validate_seconds(999.0).unwrap(), MAX_SECONDS);
        assert_eq!(
            parse_request(&json!({ "preset": "embers", "pane": "p2", "seconds": 0.1 })).unwrap(),
            ParsedRequest::Start { preset: Preset::Embers, pane: Some("p2".into()), seconds: 0.5 }
        );
        assert_eq!(
            parse_request(&json!({ "preset": "snow", "seconds": 400 })).unwrap(),
            ParsedRequest::Start { preset: Preset::Snow, pane: None, seconds: 120.0 }
        );

        // Reject NaN, ±Infinity, zero, negative, non-numeric seconds, unknown presets, and bad shapes.
        for bad_seconds in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -0.0, -1.5, -500.0] {
            assert!(validate_seconds(bad_seconds).is_err(), "{bad_seconds} should fail");
        }
        for bad_args in [
            json!("embers"),
            json!({}),
            json!({ "preset": "" }),
            json!({ "preset": 42 }),
            json!({ "preset": "confetti" }),
            json!({ "preset": "EMBERS" }),
            json!({ "preset": "embers", "pane": "all" }),
            json!({ "preset": "embers", "seconds": "NaN" }),
            json!({ "preset": "embers", "seconds": "Infinity" }),
            json!({ "preset": "embers", "seconds": "5" }),
            json!({ "preset": "embers", "seconds": 0 }),
            json!({ "preset": "embers", "seconds": -4 }),
            json!({ "preset": "embers", "seconds": true }),
            json!({ "preset": "off", "seconds": -1 }),
        ] {
            assert!(parse_request(&bad_args).is_err(), "{bad_args} should be rejected");
        }
    }

    #[test]
    fn starts_scattered_seeding_is_deterministic_and_covers_pane_height() {
        reset_test_state();
        let now = Instant::now();
        let a = Bout::new(Preset::Snow, 30.0, 0xA570_1ABE, now);
        let b = Bout::new(Preset::Snow, 30.0, 0xA570_1ABE, now);
        assert_eq!(a.particles().len(), b.particles().len());
        for (pa, pb) in a.particles().iter().zip(b.particles().iter()) {
            assert_eq!((pa.x, pa.y, pa.vx, pa.vy, pa.layer), (pb.x, pb.y, pb.vx, pb.vy, pb.layer));
        }

        // `startsScattered` presets (`shimmer`, `snow`) populate top, middle, and bottom thirds at t=0.
        for scattered in [Preset::Shimmer, Preset::Snow] {
            assert!(scattered.spec().starts_scattered);
            let bout = Bout::new(scattered, scattered.spec().default_seconds, 77, now);
            let top = bout.particles().iter().filter(|p| p.y < 0.33).count();
            let mid = bout.particles().iter().filter(|p| (0.33..0.66).contains(&p.y)).count();
            let bot = bout.particles().iter().filter(|p| p.y >= 0.66).count();
            assert!(top >= 6 && mid >= 6 && bot >= 6, "{scattered:?} not scattered: {top}/{mid}/{bot}");
        }

        // Rim-origin presets (`embers`, `frost`) are NOT scattered at t=0.
        let embers = Bout::new(Preset::Embers, 8.0, 77, now);
        assert!(!Preset::Embers.spec().starts_scattered);
        assert!(embers.particles().iter().all(|p| p.y >= 0.98), "embers spawn at bottom rim");

        let frost = Bout::new(Preset::Frost, 6.0, 77, now);
        assert!(!Preset::Frost.spec().starts_scattered);
        assert!(frost.particles().iter().all(|p| p.y <= 0.03), "frost spawns at top rim");

        // Snow has 4 distinct parallax layers with strictly increasing downward drift & radius bands.
        let layer_mean_vy = |layer: u8| -> f32 {
            let matching: Vec<f32> = a.particles().iter().filter(|p| p.layer == layer).map(|p| p.vy).collect();
            assert!(!matching.is_empty(), "missing snow layer {layer}");
            matching.iter().sum::<f32>() / matching.len() as f32
        };
        assert!(layer_mean_vy(0) > 0.0);
        assert!(layer_mean_vy(0) < layer_mean_vy(1));
        assert!(layer_mean_vy(1) < layer_mean_vy(2));
        assert!(layer_mean_vy(2) < layer_mean_vy(3));
    }

    #[test]
    fn upward_embers_cool_dim_and_shrink_while_frost_and_snow_drift_downward() {
        reset_test_state();
        let t0 = Instant::now();
        let mut embers = Bout::new(Preset::Embers, 8.0, 1234, t0);
        assert!(embers.particles().iter().all(|p| p.vy < 0.0), "all embers rise (vy < 0)");

        // Track an immediately-active ember (`delay_s == 0`) from ignition at t=0.10s to t=1.20s.
        let t_early = t0 + Duration::from_millis(100);
        embers.step_to(t_early);
        let p_early = embers.particles()[0];
        let mut sampled_early = Vec::new();
        embers.sample(t_early, &mut sampled_early);
        let s_early = sampled_early[0];

        let t_later = t0 + Duration::from_millis(1200);
        embers.step_to(t_later);
        let p_later = embers.particles()[0];
        let mut sampled_later = Vec::new();
        embers.sample(t_later, &mut sampled_later);
        let s_later = sampled_later[0];

        assert!(p_later.y < p_early.y, "ember rose upward: {} -> {}", p_early.y, p_later.y);
        assert!(s_later.radius_px < s_early.radius_px, "ember shrank: {} -> {}", s_early.radius_px, s_later.radius_px);
        assert!(s_later.alpha < s_early.alpha, "ember dimmed: {} -> {}", s_early.alpha, s_later.alpha);
        // Cooling from white-gold/burnished-gold toward deep copper reduces green & blue channels.
        assert!(
            s_later.color.g < s_early.color.g && s_later.color.b < s_early.color.b,
            "ember cooled toward copper: {:?} -> {:?}",
            s_early.color,
            s_later.color
        );

        // Frost and Snow drift downward (`vy > 0`, `y` increases).
        for downward in [Preset::Frost, Preset::Snow] {
            let mut bout = Bout::new(downward, 10.0, 4321, t0);
            assert!(bout.particles().iter().all(|p| p.vy > 0.0));
            let y0 = bout.particles()[0].y;
            bout.step_to(t0 + Duration::from_millis(300));
            assert!(bout.particles()[0].y > y0, "{downward:?} drifted downward");
        }
    }

    #[test]
    fn clears_on_typing_sweeps_laterally_and_empties_state_at_350ms() {
        reset_test_state();
        let model = two_pane_model();
        let win = WindowId::from(7);
        let t0 = Instant::now();

        apply_request(win, true, &json!({ "preset": "shimmer" }), model.focused_pane(), &model, t0).unwrap();
        assert_eq!(active_count(win), 1);

        let mut initial = Vec::new();
        BOUTS.with_borrow(|m| m.get(&(win, "p1".into())).unwrap().sample(t0 + Duration::from_millis(100), &mut initial));
        assert!(!initial.is_empty());

        // Trigger typing sweep at t = 100ms.
        let t_type = t0 + Duration::from_millis(100);
        assert!(begin_exit_window_at(win, t_type));
        assert!(!begin_exit_window_at(win, t_type + Duration::from_millis(10)), "idempotent while exiting");

        // Halfway through exit (175ms into 350ms, `EXIT_ACROSS = 0.5`): left side is thinner/dimmer,
        // boutique sweep is still active.
        let t_mid = t_type + Duration::from_millis(180);
        assert_eq!(step_window_at(win, true, t_mid), 1);
        let mut mid = Vec::new();
        BOUTS.with_borrow(|m| m.get(&(win, "p1".into())).unwrap().sample(t_mid, &mut mid));
        assert!(mid.len() < initial.len(), "thinning reduced visible count: {} -> {}", initial.len(), mid.len());
        // With `EXIT_ACROSS = 0.5`, at exit_t >= 0.514 every particle left of x=0.02 has local_t == 1.0 (cleared).
        assert!(mid.iter().all(|p| p.x > 0.02), "left edge cleared first by lateral sweep");

        // At 350ms after typing, `step_window_at` prunes the finished bout so active count drops to 0.
        let t_done = t_type + Duration::from_millis(EXIT_MS);
        assert_eq!(step_window_at(win, true, t_done), 0);
        assert_eq!(active_count(win), 0);
    }

    #[test]
    fn off_clears_target_pane_or_all_panes_and_reduced_motion_is_clean_noop() {
        reset_test_state();
        let model = two_pane_model();
        let win = WindowId::from(11);
        let t0 = Instant::now();

        // Start on focused pane p1 and explicit pane p2.
        apply_request(win, true, &json!({ "preset": "embers" }), model.focused_pane(), &model, t0).unwrap();
        apply_request(win, true, &json!({ "preset": "frost", "pane": "p2" }), model.focused_pane(), &model, t0).unwrap();
        assert_eq!(active_count(win), 2);

        // `"off"` without `pane` clears focused pane p1, leaving p2 active.
        let (reply, changed) = apply_request(win, true, &json!({ "preset": "off" }), model.focused_pane(), &model, t0).unwrap();
        assert!(changed);
        assert_eq!(reply["pane"], "p1");
        assert_eq!(active_count(win), 1);

        // Re-light p1, then `"off"` with `"pane": "all"` clears the whole window.
        apply_request(win, true, &json!({ "preset": "snow" }), model.focused_pane(), &model, t0).unwrap();
        assert_eq!(active_count(win), 2);
        let (reply, changed) = apply_request(win, true, &json!({ "preset": "off", "pane": "all" }), model.focused_pane(), &model, t0).unwrap();
        assert!(changed);
        assert_eq!(reply["cleared"], 2);
        assert_eq!(active_count(win), 0);

        // Unknown target pane is cleanly rejected.
        assert!(apply_request(win, true, &json!({ "preset": "embers", "pane": "missing" }), model.focused_pane(), &model, t0).is_err());
        assert!(apply_request(win, true, &json!({ "preset": "off", "pane": "missing" }), model.focused_pane(), &model, t0).is_err());

        // Unfocused window skips inserting a new bout cleanly.
        let (reply, changed) = apply_request(win, false, &json!({ "preset": "embers" }), model.focused_pane(), &model, t0).unwrap();
        assert!(!changed);
        assert_eq!(reply["unfocused"], true);
        assert_eq!(active_count(win), 0);

        // Reduced motion skips particle insertion cleanly and clears any prior bout on that pane.
        apply_request(win, true, &json!({ "preset": "embers" }), model.focused_pane(), &model, t0).unwrap();
        assert_eq!(active_count(win), 1);
        with_reduce_motion(true, || {
            let (reply, _) = apply_request(win, true, &json!({ "preset": "shimmer" }), model.focused_pane(), &model, t0).unwrap();
            assert_eq!(reply["reduced_motion"], true);
            assert_eq!(active_count(win), 0);
        });
    }

    struct HarnessView {
        model: Model,
        clicks: Rc<Cell<usize>>,
        focus: gpui::FocusHandle,
    }

    impl gpui::Render for HarnessView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
            tick_window(window, &self.model);
            let clicks = self.clicks.clone();
            let pane_content = div()
                .id("underlying-pane")
                .track_focus(&self.focus)
                .size_full()
                .on_click(cx.listener(move |_, _, _, _| {
                    clicks.set(clicks.get() + 1);
                }))
                .into_any_element();
            div()
                .flex()
                .size_full()
                .child(wrap_pane("p1", pane_content))
        }
    }

    #[gpui::test]
    fn gpui_pass_through_clicks_typing_fade_and_zero_idle_frames(cx: &mut TestAppContext) {
        reset_test_state();
        let clicks = Rc::new(Cell::new(0));
        let clicks_clone = clicks.clone();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.activate_window();
            observe_window(window, cx);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            HarnessView {
                model: two_pane_model(),
                clicks: clicks_clone,
                focus,
            }
        });
        let win_id = cx.update(|window, _| {
            assert!(window.is_window_active(), "test window starts active");
            window.window_handle().window_id()
        });

        // 1. Idle window schedules zero animation frames.
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(window.simulate_next_frame(cx), 0, "idle window must schedule 0 frames");
        });

        // 2. Start `embers`: focused window schedules animation frames AND passes clicks straight through!
        view.update_in(cx, |this, window, cx| {
            let out = run_command(&json!({ "preset": "embers" }), this.model.focused_pane(), &this.model, window, cx).unwrap();
            assert_eq!(out["pane"], "p1");
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(window.simulate_next_frame(cx) >= 1, "active bout on focused window schedules animation frame");
        });

        // Click right through the active glass overlay onto the pane below.
        cx.simulate_click(point(px(40.0), px(40.0)), gpui::Modifiers::default());
        assert_eq!(clicks.get(), 1, "overlay must pass pointer clicks straight through to the pane");

        // 3. Typing any key triggers `clearsOnTyping` 350ms fade-to-empty removal -> zero frames after 350ms.
        cx.simulate_keystrokes("a");
        CLOCK_OFFSET.with(|c| c.set(Duration::from_millis(180)));
        cx.update(|window, cx| {
            let _ = window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            assert_eq!(active_count(win_id), 1, "still sweeping clear at 180ms");
        });
        CLOCK_OFFSET.with(|c| c.set(Duration::from_millis(400)));
        cx.update(|window, cx| {
            assert!(window.simulate_next_frame(cx) >= 1, "180ms frame requested this final tick");
            window.draw(cx).clear(cx);
            assert_eq!(active_count(win_id), 0, "bout pruned after 350ms sweep");
            assert_eq!(window.simulate_next_frame(cx), 0, "zero frames scheduled once cleared");
        });

        // 4. Reduced motion schedules zero frames.
        with_reduce_motion(true, || {
            view.update_in(cx, |this, window, cx| {
                let out = run_command(&json!({ "preset": "snow" }), this.model.focused_pane(), &this.model, window, cx).unwrap();
                assert_eq!(out["reduced_motion"], true);
            });
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert_eq!(window.simulate_next_frame(cx), 0, "reduced motion must schedule 0 frames");
            });
        });

        // 5. Focus loss sweeps visible particles clear over 350ms to an empty framebuffer, then
        //    schedules zero background animation frames (and unfocused start requests no-op).
        CLOCK_OFFSET.with(|c| c.set(Duration::ZERO));
        view.update_in(cx, |this, window, cx| {
            run_command(&json!({ "preset": "frost" }), this.model.focused_pane(), &this.model, window, cx).unwrap();
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        cx.deactivate_window();
        CLOCK_OFFSET.with(|c| c.set(Duration::from_millis(180)));
        cx.update(|window, cx| {
            assert!(!window.is_window_active());
            let _ = window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            assert!(
                BOUTS.with_borrow(|m| m.get(&(win_id, "p1".into())).is_some_and(|b| b.exit_started_at.is_some())),
                "focus loss transitions active bout into 350ms exit sweep"
            );
        });
        CLOCK_OFFSET.with(|c| c.set(Duration::from_millis(400)));
        cx.update(|window, cx| {
            assert!(window.simulate_next_frame(cx) >= 1, "unfocused exit sweep animates until clear");
            window.draw(cx).clear(cx);
            assert_eq!(active_count(win_id), 0, "focus-loss sweep prunes bout at >= 350ms");
            assert_eq!(window.simulate_next_frame(cx), 0, "zero frames scheduled once unfocused sweep finishes");
        });
        view.update_in(cx, |this, window, cx| {
            let out = run_command(&json!({ "preset": "embers" }), this.model.focused_pane(), &this.model, window, cx).unwrap();
            assert_eq!(out["unfocused"], true);
            assert_eq!(active_count(win_id), 0);
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(window.simulate_next_frame(cx), 0, "unfocused start request must schedule 0 frames");
        });
        let _ = WindowOptions::default();
    }
}
