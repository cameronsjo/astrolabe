//! FORK(word-colors): inference-only 10-tag orthographic Tok2Vec W8A8 model.
//!
//! Loads the compact `PP10` v1 binary (`prose_pos_10t_i8.bin`, 502,348 bytes):
//! 5 hash-embedding tables (NORM, PREFIX-2, SUFFIX-3, SUFFIX-4, SHAPE) followed
//! by 4 residual MaxoutWindowEncoder layers (W=48, P=3) and a 10-tag head.

use super::symbols::string_id;

pub(super) const WIDTH: usize = 48;
pub(super) const PIECES: usize = 3;
pub(super) const DEPTH: usize = 3;
pub(super) const NTAGS: usize = 10;
pub(super) const NEMBED: usize = 5;
pub(super) const NV: [usize; NEMBED] = [4500, 500, 1500, 1000, 500];
pub(super) const SEEDS: [u32; NEMBED] = [8, 9, 10, 11, 12];
const EPS: f32 = 1e-8;
const PAD: usize = 4;

pub(super) const TAG_PLAIN: usize = 0;
pub(super) const TAG_NOUN: usize = 1;
pub(super) const TAG_VERB_ACTION: usize = 2;
pub(super) const TAG_VERB_BE: usize = 3;
pub(super) const TAG_VERB_AUX: usize = 4;
pub(super) const TAG_VERB_CONTRACTED: usize = 5;
pub(super) const TAG_ADJ: usize = 6;
pub(super) const TAG_ADV: usize = 7;
pub(super) const TAG_CONJ: usize = 8;

const MAGIC: &[u8; 4] = b"PP10";

/// Thinc's specialized `MurmurHash3_x86_128_uint64` over a single `u64`.
#[inline]
fn thinc_hash(val: u64, seed: u32) -> [u32; 4] {
    let mut h1 = val
        .wrapping_mul(0x87c3_7b91_1142_53d5)
        .rotate_left(31)
        .wrapping_mul(0x4cf5_ad43_2745_937f);
    h1 ^= seed as u64;
    h1 ^= 8;
    let mut h2 = (seed as u64) ^ 8;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);

    h1 ^= h1 >> 33;
    h1 = h1.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h1 ^= h1 >> 33;
    h1 = h1.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h1 ^= h1 >> 33;

    h2 ^= h2 >> 33;
    h2 = h2.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h2 ^= h2 >> 33;
    h2 = h2.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h2 ^= h2 >> 33;

    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    [h1 as u32, (h1 >> 32) as u32, h2 as u32, (h2 >> 32) as u32]
}

/// spaCy StringStore hash: MurmurHash64A over UTF-8 bytes with seed 1.
#[inline]
fn hash_string(s: &str) -> u64 {
    const M: u64 = 0xc6a4_a793_5bd1_e995;
    const R: u32 = 47;
    let data = s.as_bytes();
    let mut h: u64 = 1u64 ^ (data.len() as u64).wrapping_mul(M);
    let nblocks = data.len() / 8;
    for i in 0..nblocks {
        let mut k = u64::from_le_bytes(data[i * 8..i * 8 + 8].try_into().unwrap());
        k = k.wrapping_mul(M);
        k ^= k >> R;
        k = k.wrapping_mul(M);
        h ^= k;
        h = h.wrapping_mul(M);
    }
    let rem = &data[nblocks * 8..];
    if !rem.is_empty() {
        let mut buf = [0u8; 8];
        buf[..rem.len()].copy_from_slice(rem);
        h ^= u64::from_le_bytes(buf);
        h = h.wrapping_mul(M);
    }
    h ^= h >> R;
    h = h.wrapping_mul(M);
    h ^= h >> R;
    h
}

fn orth_shape(text: &str) -> String {
    if text.chars().count() >= 100 {
        return "LONG".to_string();
    }
    let mut out = String::with_capacity(text.len().min(16));
    let mut last = '\0';
    let mut run = 0usize;
    for c in text.chars() {
        let m = if c.is_alphabetic() {
            if c.is_uppercase() { 'X' } else { 'x' }
        } else if c.is_numeric() {
            'd'
        } else {
            c
        };
        if m == last {
            run += 1;
        } else {
            run = 1;
            last = m;
        }
        if run <= 4 {
            out.push(m);
        }
    }
    out
}

/// 5 orthographic hash feature columns: [NORM, PREFIX-2, SUFFIX-3, SUFFIX-4, SHAPE].
/// Zero heap allocations on the ASCII fast path.
#[inline]
fn orth_features(text: &str, norm: &str) -> [u64; NEMBED] {
    let sid = |s: &str| string_id(s, hash_string);
    if text.is_ascii() {
        let b = text.as_bytes();
        let len = b.len();
        let pref2 = &text[..2.min(len)];
        let suf3 = &text[len.saturating_sub(3)..];
        let suf4 = &text[len.saturating_sub(4)..];
        if len >= 100 {
            return [sid(norm), sid(pref2), sid(suf3), sid(suf4), sid("LONG")];
        }
        let mut sbuf = [0u8; 32];
        let mut slen = 0usize;
        let mut last = 0u8;
        let mut run = 0usize;
        let mut overflow = false;
        for &ch in b {
            let m = if ch.is_ascii_alphabetic() {
                if ch.is_ascii_uppercase() { b'X' } else { b'x' }
            } else if ch.is_ascii_digit() {
                b'd'
            } else {
                ch
            };
            if m == last {
                run += 1;
            } else {
                run = 1;
                last = m;
            }
            if run <= 4 {
                if slen < sbuf.len() {
                    sbuf[slen] = m;
                    slen += 1;
                } else {
                    overflow = true;
                    break;
                }
            }
        }
        if !overflow {
            // Every byte in `sbuf[..slen]` is ASCII (`X`, `x`, `d`, or an ASCII input byte).
            let shape = std::str::from_utf8(&sbuf[..slen]).unwrap_or("");
            return [sid(norm), sid(pref2), sid(suf3), sid(suf4), sid(shape)];
        }
        let shape = orth_shape(text);
        return [sid(norm), sid(pref2), sid(suf3), sid(suf4), sid(&shape)];
    }
    let pref2: String = text.chars().take(2).collect();
    let n = text.chars().count();
    let suf3: String = text.chars().skip(n.saturating_sub(3)).collect();
    let suf4: String = text.chars().skip(n.saturating_sub(4)).collect();
    let shape = orth_shape(text);
    [
        sid(norm),
        sid(&pref2),
        sid(&suf3),
        sid(&suf4),
        sid(&shape),
    ]
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h as u32) & 0x8000) << 16;
    let exp = ((h >> 10) & 0x1f) as i32;
    let mant = (h & 0x03ff) as u32;
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let mut m = mant;
        let mut e = -14i32;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03ff;
        let f_exp = ((e + 127) as u32) << 23;
        return f32::from_bits(sign | f_exp | (m << 13));
    }
    if exp == 31 {
        return f32::from_bits(sign | 0x7f80_0000 | (mant << 13));
    }
    let f_exp = ((exp - 15 + 127) as u32) << 23;
    f32::from_bits(sign | f_exp | (mant << 13))
}

#[inline]
fn quantize_row_i8(src: &[f32], dst: &mut [i8]) -> f32 {
    let mut max_abs = 0f32;
    for &v in src {
        let a = v.abs();
        if a > max_abs {
            max_abs = a;
        }
    }
    if max_abs == 0.0 {
        dst.fill(0);
        return 0.0;
    }
    let scale = max_abs / 127.0;
    let inv = 1.0 / scale;
    for (o, &v) in dst.iter_mut().zip(src.iter()) {
        *o = (v * inv).round().clamp(-127.0, 127.0) as i8;
    }
    scale
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "dotprod")]
unsafe fn dot_i8_neon(a: &[i8], b: &[i8]) -> i32 {
    use std::arch::aarch64::*;
    let mut acc0 = vdupq_n_s32(0);
    let mut acc1 = vdupq_n_s32(0);
    let n = a.len();
    let chunks32 = n / 32;
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    for i in 0..chunks32 {
        let off = i * 32;
        // SAFETY: `off + 32 <= n`, both slices have length `n`, and caller checked `dotprod`.
        unsafe {
            let va0 = vld1q_s8(ap.add(off));
            let vb0 = vld1q_s8(bp.add(off));
            std::arch::asm!(
                "sdot {acc:v}.4s, {va:v}.16b, {vb:v}.16b",
                acc = inout(vreg) acc0,
                va = in(vreg) va0,
                vb = in(vreg) vb0,
                options(pure, nomem, nostack),
            );
            let va1 = vld1q_s8(ap.add(off + 16));
            let vb1 = vld1q_s8(bp.add(off + 16));
            std::arch::asm!(
                "sdot {acc:v}.4s, {va:v}.16b, {vb:v}.16b",
                acc = inout(vreg) acc1,
                va = in(vreg) va1,
                vb = in(vreg) vb1,
                options(pure, nomem, nostack),
            );
        }
    }
    let rem = chunks32 * 32;
    if n - rem >= 16 {
        // SAFETY: `rem + 16 <= n`, both slices have length `n`, and caller checked `dotprod`.
        unsafe {
            let va = vld1q_s8(ap.add(rem));
            let vb = vld1q_s8(bp.add(rem));
            std::arch::asm!(
                "sdot {acc:v}.4s, {va:v}.16b, {vb:v}.16b",
                acc = inout(vreg) acc0,
                va = in(vreg) va,
                vb = in(vreg) vb,
                options(pure, nomem, nostack),
            );
        }
    }
    vaddvq_s32(vaddq_s32(acc0, acc1))
}

#[inline]
fn dot_i8(a: &[i8], b: &[i8]) -> i32 {
    debug_assert_eq!(a.len(), b.len());
    debug_assert_eq!(a.len() % 16, 0);
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("dotprod") {
        // SAFETY: guarded by runtime feature check for `dotprod`.
        return unsafe { dot_i8_neon(a, b) };
    }
    let mut acc = 0i32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        acc += (x as i32) * (y as i32);
    }
    acc
}

struct QMat {
    q: Vec<i8>,
    scales: Vec<f32>,
}

impl QMat {
    fn read_from(buf: &[u8], at: &mut usize, rows: usize, cols: usize) -> Self {
        let mut scales = Vec::with_capacity(rows);
        for _ in 0..rows {
            let sh = u16::from_le_bytes([buf[*at], buf[*at + 1]]);
            *at += 2;
            scales.push(f16_to_f32(sh));
        }
        let n = rows * cols;
        let q: Vec<i8> = buf[*at..*at + n].iter().map(|&b| b as i8).collect();
        *at += n;
        Self { q, scales }
    }
}

struct QMaxout {
    w: QMat,
    b: Vec<f32>,
    ni: usize,
}

struct QLayerNorm {
    g: Vec<f32>,
    b: Vec<f32>,
}

/// Reusable scratch buffers for W8A8 compact inference.
pub(super) struct Scratch10 {
    feats: Vec<[u64; NEMBED]>,
    x0: Vec<f32>,
    emb: Vec<f32>,
    x: Vec<f32>,
    w: Vec<f32>,
    y: Vec<f32>,
    xq: Vec<i8>,
    x_scales: Vec<f32>,
}

impl Scratch10 {
    pub(super) fn new(max_tokens: usize) -> Self {
        let m = max_tokens + 2 * PAD;
        let max_ni = WIDTH * NEMBED;
        Self {
            feats: Vec::with_capacity(max_tokens),
            x0: vec![0f32; max_tokens * max_ni],
            emb: vec![0f32; max_tokens * WIDTH],
            x: vec![0f32; m * WIDTH],
            w: vec![0f32; m * WIDTH * 3],
            y: vec![0f32; m * WIDTH],
            xq: vec![0i8; m * max_ni],
            x_scales: vec![0f32; m],
        }
    }

    fn ensure(&mut self, n: usize) {
        let m = n + 2 * PAD;
        let max_ni = WIDTH * NEMBED;
        if self.x0.len() < n * max_ni {
            self.x0.resize(n * max_ni, 0.0);
        }
        if self.emb.len() < n * WIDTH {
            self.emb.resize(n * WIDTH, 0.0);
        }
        if self.x.len() < m * WIDTH {
            self.x.resize(m * WIDTH, 0.0);
        }
        if self.w.len() < m * WIDTH * 3 {
            self.w.resize(m * WIDTH * 3, 0.0);
        }
        if self.y.len() < m * WIDTH {
            self.y.resize(m * WIDTH, 0.0);
        }
        if self.xq.len() < m * max_ni {
            self.xq.resize(m * max_ni, 0);
        }
        if self.x_scales.len() < m {
            self.x_scales.resize(m, 0.0);
        }
    }
}

pub(super) struct CompactModel10 {
    e: [QMat; NEMBED],
    mx: [QMaxout; DEPTH + 1],
    ln: [QLayerNorm; DEPTH + 1],
    sm_w: QMat,
    sm_b: Vec<f32>,
}

impl CompactModel10 {
    pub(super) fn from_bytes(buf: &[u8]) -> Self {
        assert!(&buf[0..4] == MAGIC, "bad PP10 magic");
        let mut at = 4usize;
        let mut read_u32 = || {
            let v = u32::from_le_bytes(buf[at..at + 4].try_into().unwrap());
            at += 4;
            v
        };
        assert_eq!(read_u32(), 1);
        assert_eq!(read_u32() as usize, WIDTH);
        assert_eq!(read_u32() as usize, PIECES);
        assert_eq!(read_u32() as usize, DEPTH);
        assert_eq!(read_u32() as usize, NTAGS);
        assert_eq!(read_u32() as usize, NEMBED);
        for &nv in &NV {
            assert_eq!(read_u32() as usize, nv);
        }
        let read_f32_vec = |buf: &[u8], at: &mut usize, n: usize| -> Vec<f32> {
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(f32::from_le_bytes(buf[*at..*at + 4].try_into().unwrap()));
                *at += 4;
            }
            v
        };
        let e: [QMat; NEMBED] =
            std::array::from_fn(|c| QMat::read_from(buf, &mut at, NV[c], WIDTH));
        let mut mx_v = Vec::with_capacity(DEPTH + 1);
        let mut ln_v = Vec::with_capacity(DEPTH + 1);
        for i in 0..=DEPTH {
            let ni = if i == 0 { WIDTH * NEMBED } else { WIDTH * 3 };
            let w = QMat::read_from(buf, &mut at, WIDTH * PIECES, ni);
            let b = read_f32_vec(buf, &mut at, WIDTH * PIECES);
            mx_v.push(QMaxout { w, b, ni });
            let g = read_f32_vec(buf, &mut at, WIDTH);
            let lb = read_f32_vec(buf, &mut at, WIDTH);
            ln_v.push(QLayerNorm { g, b: lb });
        }
        let sm_w = QMat::read_from(buf, &mut at, NTAGS, WIDTH);
        let sm_b = read_f32_vec(buf, &mut at, NTAGS);
        assert_eq!(at, buf.len(), "trailing bytes in PP10 model");
        Self {
            e,
            mx: mx_v.try_into().ok().unwrap(),
            ln: ln_v.try_into().ok().unwrap(),
            sm_w,
            sm_b,
        }
    }

    fn maxout_w8a8(
        &self,
        layer: usize,
        x: &[f32],
        out: &mut [f32],
        n: usize,
        xq: &mut [i8],
        x_scales: &mut [f32],
    ) {
        let m = &self.mx[layer];
        let ni = m.ni;
        let wq = &m.w.q;
        let ws = &m.w.scales;
        let mb = &m.b;
        for t in 0..n {
            x_scales[t] = quantize_row_i8(&x[t * ni..(t + 1) * ni], &mut xq[t * ni..(t + 1) * ni]);
        }
        for t in 0..n {
            out[t * WIDTH..(t + 1) * WIDTH].fill(f32::NEG_INFINITY);
        }
        for o in 0..WIDTH {
            for p in 0..PIECES {
                let row_idx = o * PIECES + p;
                let w_row = &wq[row_idx * ni..(row_idx + 1) * ni];
                let w_scale = ws[row_idx];
                let bias = mb[row_idx];
                for t in 0..n {
                    let x_row = &xq[t * ni..(t + 1) * ni];
                    let dot = dot_i8(x_row, w_row);
                    let acc = bias + (dot as f32) * (x_scales[t] * w_scale);
                    let dst = &mut out[t * WIDTH + o];
                    if acc > *dst {
                        *dst = acc;
                    }
                }
            }
        }
    }

    fn layernorm(&self, layer: usize, buf: &mut [f32], n: usize) {
        let l = &self.ln[layer];
        let inv_w = 1.0 / (WIDTH as f32);
        for t in 0..n {
            let row = &mut buf[t * WIDTH..(t + 1) * WIDTH];
            let mut sum = 0f32;
            for &v in row.iter() {
                sum += v;
            }
            let mean = sum * inv_w;
            let mut vs = 0f32;
            for &v in row.iter() {
                let d = v - mean;
                vs += d * d;
            }
            let inv = 1.0 / (vs * inv_w + EPS).sqrt();
            for j in 0..WIDTH {
                row[j] = (row[j] - mean) * inv * l.g[j] + l.b[j];
            }
        }
    }

    pub(super) fn tag_into(
        &self,
        words: &[(&str, &str)],
        sc: &mut Scratch10,
        out_ids: &mut Vec<usize>,
    ) {
        out_ids.clear();
        let n = words.len();
        if n == 0 {
            return;
        }
        sc.ensure(n);
        sc.feats.clear();
        for &(txt, nm) in words {
            sc.feats.push(orth_features(txt, nm));
        }

        let x0_len = n * WIDTH * NEMBED;
        sc.x0[..x0_len].fill(0.0);
        for (t, f) in sc.feats.iter().enumerate() {
            for c in 0..NEMBED {
                let keys = thinc_hash(f[c], SEEDS[c]);
                let base = t * WIDTH * NEMBED + c * WIDTH;
                let mat = &self.e[c];
                let nv_c = NV[c];
                for k in keys {
                    let r = k as usize % nv_c;
                    let s = mat.scales[r];
                    if s == 0.0 {
                        continue;
                    }
                    let row = &mat.q[r * WIDTH..(r + 1) * WIDTH];
                    for j in 0..WIDTH {
                        sc.x0[base + j] += (row[j] as f32) * s;
                    }
                }
            }
        }

        self.maxout_w8a8(
            0,
            &sc.x0[..x0_len],
            &mut sc.emb[..n * WIDTH],
            n,
            &mut sc.xq,
            &mut sc.x_scales,
        );
        self.layernorm(0, &mut sc.emb[..n * WIDTH], n);

        let m = n + 2 * PAD;
        sc.x[..m * WIDTH].fill(0.0);
        sc.x[PAD * WIDTH..(PAD + n) * WIDTH].copy_from_slice(&sc.emb[..n * WIDTH]);

        for i in 1..=DEPTH {
            for t in 0..m {
                let dst = t * WIDTH * 3;
                if t > 0 {
                    let left = (t - 1) * WIDTH;
                    sc.w[dst..dst + WIDTH].copy_from_slice(&sc.x[left..left + WIDTH]);
                } else {
                    sc.w[dst..dst + WIDTH].fill(0.0);
                }
                let mid = t * WIDTH;
                sc.w[dst + WIDTH..dst + 2 * WIDTH].copy_from_slice(&sc.x[mid..mid + WIDTH]);
                if t + 1 < m {
                    let right = (t + 1) * WIDTH;
                    sc.w[dst + 2 * WIDTH..dst + 3 * WIDTH]
                        .copy_from_slice(&sc.x[right..right + WIDTH]);
                } else {
                    sc.w[dst + 2 * WIDTH..dst + 3 * WIDTH].fill(0.0);
                }
            }
            self.maxout_w8a8(
                i,
                &sc.w[..m * WIDTH * 3],
                &mut sc.y[..m * WIDTH],
                m,
                &mut sc.xq,
                &mut sc.x_scales,
            );
            self.layernorm(i, &mut sc.y[..m * WIDTH], m);
            for j in 0..m * WIDTH {
                sc.x[j] += sc.y[j];
            }
        }

        let hidden = &sc.x[PAD * WIDTH..(PAD + n) * WIDTH];
        for t in 0..n {
            sc.x_scales[t] = quantize_row_i8(
                &hidden[t * WIDTH..(t + 1) * WIDTH],
                &mut sc.xq[t * WIDTH..(t + 1) * WIDTH],
            );
        }
        for t in 0..n {
            let txt = words[t].0;
            if txt.eq_ignore_ascii_case("its") {
                out_ids.push(TAG_PLAIN);
                continue;
            }
            let allow_contracted = txt.contains('\'') || txt.contains('’');
            let x_row = &sc.xq[t * WIDTH..(t + 1) * WIDTH];
            let xs = sc.x_scales[t];
            let mut best = 0usize;
            let mut bv = f32::NEG_INFINITY;
            for k in 0..NTAGS {
                if k == TAG_VERB_CONTRACTED && !allow_contracted {
                    continue;
                }
                let w_row = &self.sm_w.q[k * WIDTH..(k + 1) * WIDTH];
                let dot = dot_i8(x_row, w_row);
                let acc = self.sm_b[k] + (dot as f32) * (xs * self.sm_w.scales[k]);
                if acc > bv {
                    bv = acc;
                    best = k;
                }
            }
            out_ids.push(best);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::dot_i8;

    fn dot_i8_scalar(a: &[i8], b: &[i8]) -> i32 {
        a.iter().zip(b.iter()).map(|(&x, &y)| (x as i32) * (y as i32)).sum()
    }

    #[test]
    fn dot_i8_matches_scalar_reference() {
        for len in [16usize, 48, 96, 288] {
            let a: Vec<i8> = (0..len)
                .map(|i| (((i * 37 + 13) % 255) as i32 - 127) as i8)
                .collect();
            let b: Vec<i8> = (0..len)
                .map(|i| (((i * 53 + 7) % 255) as i32 - 127) as i8)
                .collect();
            assert_eq!(dot_i8(&a, &b), dot_i8_scalar(&a, &b), "mismatch at len {len}");

            let lo = vec![-127i8; len];
            let hi = vec![127i8; len];
            assert_eq!(dot_i8(&lo, &lo), dot_i8_scalar(&lo, &lo), "lo*lo at len {len}");
            assert_eq!(dot_i8(&lo, &hi), dot_i8_scalar(&lo, &hi), "lo*hi at len {len}");
        }
    }
}
