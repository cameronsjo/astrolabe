// FORK(astrolabe-dials): what the Astrolabe dials draw with: points and arcs on a circle, and one
// color mixed into another. Pure, and handed gpui-kit's PathBuilder, so tests run it on plain values.
// Each mod that draws with it keeps a byte-for-byte copy (scripts/fork/astrolabe-sky.test.ts holds them equal).

// "#rrggbb" as [r, g, b], else null.
export function rgb(hex) {
  const m = /^#([0-9a-fA-F]{6})(?:[0-9a-fA-F]{2})?$/.exec(hex ?? "");
  return m ? [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16)) : null;
}

// `a` mixed into `b` by `k` (0 = all b, 1 = all a), as "#rrggbb"; `b` when either can't be read.
export function mix(a, b, k) {
  const x = rgb(a), y = rgb(b);
  if (!x || !y) return b;
  return `#${x.map((v, i) => Math.round(v * k + y[i] * (1 - k)).toString(16).padStart(2, "0")).join("")}`;
}

// The point `r` from (cx, cy) at `deg`.
export function polar(cx, cy, r, deg) {
  const a = ((deg - 90) * Math.PI) / 180;
  return [cx + r * Math.cos(a), cy + r * Math.sin(a)];
}

// Where each step of an arc from `a0` to `a1` ends, a quarter circle at most: a half circle drawn as
// one arc can round off into a flatter one, and a whole one can come out empty. Once round is the most.
export function quarters(a0, a1) {
  const span = Math.min(360, a1 - a0), n = Math.max(1, Math.ceil(span / 90));
  return Array.from({ length: n }, (_v, i) => a0 + (span * (i + 1)) / n);
}

// Paths on a circle, built with gpui-kit's PathBuilder.
//   arc: a stroke `width` wide along the circle, from `a0` to `a1` degrees. disc: the circle filled.
//   point4: a four-point star turned to `deg`.
export function strokes(PathBuilder) {
  const sweep = (path, cx, cy, r, a0, a1) => quarters(a0, a1).reduce((p, deg) => p.arc_to(r, r, 0, false, true, ...polar(cx, cy, r, deg)), path);
  return {
    arc: (cx, cy, r, a0, a1, width) => sweep(PathBuilder.stroke(width).move_to(...polar(cx, cy, r, a0)), cx, cy, r, a0, a1).build(),
    disc: (cx, cy, r) => sweep(PathBuilder.fill().move_to(...polar(cx, cy, r, 0)), cx, cy, r, 0, 360).close().build(),
    point4: (cx, cy, r, deg) => PathBuilder.fill().add_polygon(Array.from({ length: 8 }, (_v, i) => polar(cx, cy, i % 2 ? r * 0.28 : r, deg + i * 45)), true).build(),
  };
}
