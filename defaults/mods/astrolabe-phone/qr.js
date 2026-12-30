// A QR code of a short text, as rows of booleans (true is dark). Byte mode, error correction L, versions
// 1 to 10 (up to 271 bytes), after ISO/IEC 18004. scripts/fork/astrolabe-phone.test.ts holds it to codes
// another encoder made.

// Per version: error-correction bytes a block, then [blocks, data bytes in each].
const BLOCKS = [null,
  [7, [1, 19]], [10, [1, 34]], [15, [1, 55]], [20, [1, 80]], [26, [1, 108]],
  [18, [2, 68]], [20, [2, 78]], [24, [2, 97]], [30, [2, 116]], [18, [2, 68], [2, 69]]];
// The rows and columns the alignment squares sit on.
const ALIGNED = [null, [], [6, 18], [6, 22], [6, 26], [6, 30], [6, 34], [6, 22, 38], [6, 24, 42], [6, 26, 46], [6, 28, 50]];
const MASKS = [
  (r, c) => (r + c) % 2 === 0, (r) => r % 2 === 0, (_r, c) => c % 3 === 0, (r, c) => (r + c) % 3 === 0,
  (r, c) => (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0, (r, c) => ((r * c) % 2) + ((r * c) % 3) === 0,
  (r, c) => (((r * c) % 2) + ((r * c) % 3)) % 2 === 0, (r, c) => (((r + c) % 2) + ((r * c) % 3)) % 2 === 0,
];

// Multiplying in the field the error correction is worked out in.
function times(a, b) {
  let out = 0;
  for (; b; b >>= 1) {
    if (b & 1) out ^= a;
    a = a & 128 ? (a << 1) ^ 0x11d : a << 1;
  }
  return out;
}

function correction(data, length) {
  let by = [1]; // the generator, highest power first
  for (let i = 0, root = 1; i < length; i++, root = times(root, 2)) {
    const next = [...by, 0];
    by.forEach((b, j) => { next[j + 1] ^= times(b, root); });
    by = next;
  }
  const left = [...data, ...Array(length).fill(0)];
  for (let i = 0; i < data.length; i++) {
    const first = left[i];
    if (first) by.forEach((b, j) => { left[i + j] ^= times(b, first); });
  }
  return left.slice(data.length);
}

// `value` followed by the remainder that protects it (format and version numbers).
function guarded(value, by, bits) {
  let left = value << bits;
  for (let top = 31 - Math.clz32(left); left && top >= bits; top = 31 - Math.clz32(left)) left ^= by << (top - bits);
  return (value << bits) | left;
}

function codewords(bytes, version) {
  const [length, ...groups] = BLOCKS[version];
  const room = groups.reduce((sum, [n, size]) => sum + n * size, 0);
  const bits = [];
  const put = (value, count) => { for (let i = count - 1; i >= 0; i--) bits.push((value >> i) & 1); };
  put(4, 4);
  put(bytes.length, version < 10 ? 8 : 16);
  for (const b of bytes) put(b, 8);
  put(0, Math.min(4, room * 8 - bits.length));
  while (bits.length % 8) bits.push(0);
  const data = [];
  for (let i = 0; i < bits.length; i += 8) data.push(bits.slice(i, i + 8).reduce((n, b) => n * 2 + b, 0));
  for (let pad = 0xec; data.length < room; pad ^= 0xec ^ 0x11) data.push(pad);
  const blocks = [];
  let at = 0;
  for (const [n, size] of groups) for (let i = 0; i < n; i++, at += size) blocks.push(data.slice(at, at + size));
  const checks = blocks.map((b) => correction(b, length));
  const across = (rows) => Array.from({ length: Math.max(...rows.map((r) => r.length)) }, (_, i) => rows.filter((r) => i < r.length).map((r) => r[i])).flat();
  return [...across(blocks), ...across(checks)];
}

// Everything but the data: `fixed` marks the squares the data goes around.
function frame(version) {
  const side = 17 + 4 * version;
  const dark = Array.from({ length: side }, () => Array(side).fill(false));
  const fixed = Array.from({ length: side }, () => Array(side).fill(false));
  const set = (r, c, on) => { if (r >= 0 && c >= 0 && r < side && c < side) { dark[r][c] = on; fixed[r][c] = true; } };
  for (const [r0, c0] of [[3, 3], [3, side - 4], [side - 4, 3]]) {
    for (let r = -4; r <= 4; r++) for (let c = -4; c <= 4; c++) set(r0 + r, c0 + c, ![2, 4].includes(Math.max(Math.abs(r), Math.abs(c))));
  }
  for (let i = 8; i < side - 8; i++) { set(6, i, i % 2 === 0); set(i, 6, i % 2 === 0); }
  const at = ALIGNED[version], last = at.at(-1);
  for (const r0 of at) for (const c0 of at) {
    if ((r0 === 6 && (c0 === 6 || c0 === last)) || (r0 === last && c0 === 6)) continue; // under a corner square
    for (let r = -2; r <= 2; r++) for (let c = -2; c <= 2; c++) set(r0 + r, c0 + c, Math.max(Math.abs(r), Math.abs(c)) !== 1);
  }
  if (version >= 7) {
    const number = guarded(version, 0x1f25, 12);
    for (let i = 0; i < 18; i++) {
      const on = ((number >> i) & 1) === 1, far = side - 11 + (i % 3), near = Math.floor(i / 3);
      set(far, near, on);
      set(near, far, on);
    }
  }
  format(set, side, 0);
  return { size: side, dark, fixed };
}

function format(set, size, mask) {
  const number = guarded((1 << 3) | mask, 0x537, 10) ^ 0x5412; // 1 is level L
  const bit = (i) => ((number >> i) & 1) === 1;
  for (let i = 0; i < 6; i++) { set(i, 8, bit(i)); set(8, 14 - i - 9, bit(i + 9)); }
  set(7, 8, bit(6));
  set(8, 8, bit(7));
  set(8, 7, bit(8));
  for (let i = 0; i < 8; i++) set(8, size - 1 - i, bit(i));
  for (let i = 8; i < 15; i++) set(size - 15 + i, 8, bit(i));
  set(size - 8, 8, true);
}

// How hard a code is to read, lower is better: the standard's four rules.
function penalty(rows) {
  const size = rows.length;
  let score = 0, darks = 0;
  const lines = [...rows, ...rows.map((_, c) => rows.map((row) => row[c]))];
  for (const line of lines) {
    for (let i = 0, run = 0; i < size; i++) {
      run = i && line[i] === line[i - 1] ? run + 1 : 1;
      if (run === 5) score += 3;
      else if (run > 5) score += 1;
    }
    const text = line.map((on) => (on ? "1" : "0")).join("");
    for (let i = 0; i + 11 <= size; i++) {
      const part = text.slice(i, i + 11);
      if (part === "10111010000" || part === "00001011101") score += 40;
    }
  }
  for (let r = 0; r < size; r++) for (let c = 0; c < size; c++) {
    if (rows[r][c]) darks += 1;
    if (r && c && rows[r][c] === rows[r - 1][c] && rows[r][c] === rows[r][c - 1] && rows[r][c] === rows[r - 1][c - 1]) score += 3;
  }
  return score + 10 * Math.floor(Math.abs((darks * 20) / (size * size) - 10));
}

// The code for `text` (plain ASCII). mask: one of the eight patterns, or null for the easiest to read.
export function qr(text, mask = null) {
  const bytes = [...text].map((ch) => ch.charCodeAt(0));
  if (bytes.some((b) => b > 126 || b < 32)) throw new Error("a code holds plain text only");
  const version = BLOCKS.findIndex((b, v) => b && b.slice(1).reduce((sum, [n, size]) => sum + n * size, 0) >= bytes.length + (v < 10 ? 2 : 3));
  if (version < 0) throw new Error("too long for a code");
  const { size, dark, fixed } = frame(version);
  const words = codewords(bytes, version);
  let i = 0;
  for (let right = size - 1; right > 0; right -= 2) {
    if (right === 6) right = 5; // the dotted line has this column
    const up = ((right + 1) & 2) === 0;
    for (let step = 0; step < size; step++) for (const c of [right, right - 1]) {
      const r = up ? size - 1 - step : step;
      if (fixed[r][c]) continue;
      dark[r][c] = i < words.length * 8 && ((words[i >> 3] >> (7 - (i & 7))) & 1) === 1;
      i += 1;
    }
  }
  const masked = (m) => {
    const rows = dark.map((row, r) => row.map((on, c) => (fixed[r][c] ? on : on !== MASKS[m](r, c))));
    format((r, c, on) => { rows[r][c] = on; }, size, m);
    return rows;
  };
  if (mask !== null) return masked(mask);
  return MASKS.map((_, m) => masked(m)).reduce((best, rows) => (penalty(rows) < penalty(best) ? rows : best));
}
