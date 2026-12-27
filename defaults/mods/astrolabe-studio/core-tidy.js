// FORK(astrolabe-studio): Studio's shared core, tidying up: where every part goes so that a board reads well. Wired
// parts run one way in steps, a part sits level with the middle of what it is wired to, wires cross as little as they
// can, and each box closes around what it holds. Both Studios run this file, by the same rules as core-board.js: no
// import, and only `export function` at the start of a line. Numbers and ids go in, never a part's text.
// Places count quarter cells: a part's slot is 4 by 4, and a box sits on whole cells.

const CELL = 4, SPAN_MAX = 12;
const WORDS_ROOM = 24; // px kept free around the words on a wire
const WORDS_TALL = 34; // px two lines of those words take
const SWEEPS = 12, FEWER = 6, LANES = 2500; // rounds of putting a step in order, and with more parts and lanes than that
const STACK_MAX = 8, NAME_CELLS_MAX = 3;
const TURNED_PULL = 0.05; // a wire that runs back hardly moves the parts it joins
const KEEP_WAY = 1.25, ACROSS = 1.1; // how much better the other direction has to fit before the board turns

function cmp(a, b) { return a < b ? -1 : a > b ? 1 : 0; }
function up(v, unit) { return Math.ceil(v / unit - 1e-9) * unit + 0; }
function near(v, unit) { return Math.round(v / unit) * unit + 0; }
function whole(v) { return Math.floor(v / CELL) * CELL + 0; }
function other(way) { return way === "x" ? "y" : "x"; }
function mid(n, axis, size) { return n[axis] + (n.box ? n[size] : 1) * CELL / 2; }
function sum(list) { return list.reduce((n, v) => n + v, 0); }

// Positions as close as they can be to the wanted ones, in order, each at least room[i] after the one before it.
function settle(want, room) {
  let off = 0, blocks = [];
  want.forEach((w, i) => {
    if (i) off += room[i];
    let b = { total: w - off, n: 1, from: i };
    while (blocks.length && blocks[blocks.length - 1].total / blocks[blocks.length - 1].n >= b.total / b.n) {
      const p = blocks.pop();
      b = { total: p.total + b.total, n: p.n + b.n, from: p.from };
    }
    blocks.push(b);
  });
  let out = [], at = 0, k = 0;
  want.forEach((w, i) => {
    if (i) at += room[i];
    while (k + 1 < blocks.length && blocks[k + 1].from <= i) k++;
    out.push(blocks[k].total / blocks[k].n + at);
  });
  return out;
}

// How many pairs of a list are in falling order, counted while it is sorted, so that a full board stays quick.
function turned(list) {
  if (list.length < 2) return 0;
  const half = list.length >> 1, a = list.slice(0, half), b = list.slice(half);
  let n = turned(a) + turned(b), i = 0, j = 0, k = 0;
  while (i < a.length && j < b.length) if (b[j] < a[i]) { n += a.length - i; list[k++] = b[j++]; } else list[k++] = a[i++];
  while (i < a.length) list[k++] = a[i++];
  while (j < b.length) list[k++] = b[j++];
  return n;
}

// ---------- one connected group, in steps ----------
// items: {id, m, c, box, atM, atC}: sizes and present places along the main and the cross direction.
// edges: {a, b, oa, ob, level, room}: item ids, where along the cross direction each end is, whether the two stand
// level by their middles instead, as boxes do, and the gap its words need.
// Returns id -> {m, c}, the smallest of each being 0 or a little more, with boxes on whole cells.
function steps(items, edges, gaps) {
  const known = new Map(items.map((it) => [it.id, it]));
  const order = items.slice().sort((p, q) => p.atM - q.atM || p.atC - q.atC || cmp(p.id, q.id));
  const into = new Map(items.map((it) => [it.id, 0]));
  edges.forEach((e) => { into.set(e.b, into.get(e.b) + 1); });
  const starts = order.filter((it) => into.get(it.id) === 0).concat(order);
  // A wire that closes a circle is turned round for the counting of steps, and only for that.
  const out = new Map(items.map((it) => [it.id, []]));
  edges.forEach((e) => { out.get(e.a).push(e); });
  out.forEach((list) => { list.sort((p, q) => { const a = known.get(p.b), b = known.get(q.b); return a.atM - b.atM || a.atC - b.atC || cmp(a.id, b.id); }); });
  const seen = new Map(), done = [], back = new Set();
  starts.forEach((start) => {
    if (seen.has(start.id)) return;
    seen.set(start.id, 1);
    const stack = [{ id: start.id, i: 0 }];
    while (stack.length) {
      const top = stack[stack.length - 1], list = out.get(top.id);
      if (top.i >= list.length) { seen.set(top.id, 2); done.push(top.id); stack.pop(); continue; }
      const e = list[top.i++];
      if (seen.get(e.b) === 1) back.add(e);
      else if (!seen.has(e.b)) { seen.set(e.b, 1); stack.push({ id: e.b, i: 0 }); }
    }
  });
  const runs = edges.map((e) => back.has(e) ? { a: e.b, b: e.a, oa: e.ob, ob: e.oa, level: e.level, room: e.room, pull: TURNED_PULL } : { a: e.a, b: e.b, oa: e.oa, ob: e.ob, level: e.level, room: e.room, pull: 1 });
  const after = new Map(items.map((it) => [it.id, []])), before = new Map(items.map((it) => [it.id, []]));
  runs.forEach((e) => { after.get(e.a).push(e.b); before.get(e.b).push(e.a); });
  // done holds each part after everything it leads to, the turned wires aside, so the walk is repeated until it rests.
  const step = new Map(items.map((it) => [it.id, 0]));
  for (let again = true, turn = 0; again && turn <= items.length; turn++) {
    again = false;
    done.slice().reverse().forEach((id) => {
      after.get(id).forEach((b) => { if (step.get(b) <= step.get(id)) { step.set(b, step.get(id) + 1); again = true; } });
    });
  }
  // A part that nothing leads to stands right before the first part it leads to.
  items.forEach((it) => {
    if (!before.get(it.id).length && after.get(it.id).length) step.set(it.id, Math.min.apply(null, after.get(it.id).map((b) => step.get(b))) - 1);
  });
  const low = Math.min.apply(null, Array.from(step.values()));
  let columns = [], cells = new Map();
  const put = (cell, k) => { while (columns.length <= k) columns.push([]); cell.k = k; cell.up = []; cell.down = []; columns[k].push(cell); return cell; };
  order.forEach((it) => { cells.set(it.id, put({ it: it, c: it.c, want: it.atC + it.c / 2, key: it.id }, step.get(it.id) - low)); });
  // A wire over several steps keeps a lane open in each step it passes, so it does not run behind a card.
  const joins = [];
  runs.forEach((e, n) => {
    let a = cells.get(e.a), b = cells.get(e.b), prev = a, from = e.oa;
    // A long wire that runs back goes around the parts, so it needs no lane between them.
    if (e.pull < 1 && b.k - a.k > 1) return;
    for (let k = a.k + 1; k < b.k; k++) {
      const lane = put({ it: null, c: gaps.lane, want: a.want + (b.want - a.want) * (k - a.k) / (b.k - a.k), key: "" + n }, k);
      joins.push({ p: prev, q: lane, op: from, oq: gaps.lane / 2, room: k === a.k + 1 ? e.room : 0, pull: e.pull });
      prev = lane;
      from = gaps.lane / 2;
    }
    joins.push({ p: prev, q: b, op: from, oq: e.ob, room: prev === a ? e.room : 0, pull: e.pull, level: e.level && prev === a });
  });
  joins.forEach((j) => { j.by = j.level ? (j.p.c - j.q.c) / 2 : j.op - j.oq; });
  joins.forEach((j) => { j.p.down.push(j); j.q.up.push(j); });

  const rounds = sum(columns.map((col) => col.length)) > LANES ? FEWER : SWEEPS;
  // ----- the order inside each step -----
  columns.forEach((col) => { col.sort((p, q) => p.want - q.want || cmp(p.key, q.key)); });
  const number = () => { columns.forEach((col) => { col.forEach((cell, i) => { cell.i = i; }); }); };
  const crossings = () => {
    let n = 0;
    columns.forEach((col) => {
      const list = [];
      col.forEach((cell) => { cell.down.forEach((j) => { list.push([cell.i + j.op / (cell.c + 1), j.q.i + j.oq / (j.q.c + 1)]); }); });
      n += turned(list.sort((p, q) => p[0] - q[0] || p[1] - q[1]).map((v) => v[1]));
    });
    return n;
  };
  number();
  let best = columns.map((col) => col.slice()), fewest = crossings();
  for (let s = 0; s < rounds && fewest > 0; s++) {
    const down = s % 2 === 0;
    for (let x = 1; x < columns.length; x++) {
      const col = columns[down ? x : columns.length - 1 - x];
      col.forEach((cell) => {
        const list = down ? cell.up : cell.down;
        cell.pull = list.length ? sum(list.map((j) => down ? j.p.i + j.op / (j.p.c + 1) : j.q.i + j.oq / (j.q.c + 1))) / list.length : cell.i;
      });
      col.sort((p, q) => p.pull - q.pull || p.i - q.i);
      col.forEach((cell, i) => { cell.i = i; });
    }
    const now = crossings();
    if (now < fewest) { fewest = now; best = columns.map((c) => c.slice()); }
  }
  columns = best;
  number();

  // ----- where along the cross direction -----
  const gapOf = (p, q) => !p.it || !q.it ? 0 : p.it.box || q.it.box ? gaps.box : gaps.card;
  const rooms = columns.map((col) => col.map((cell, i) => i ? col[i - 1].c + gapOf(col[i - 1], cell) : 0));
  columns.forEach((col, k) => { let at = 0; col.forEach((cell, i) => { at += rooms[k][i]; cell.at = at; }); });
  const wish = (cell, sides) => {
    let total = 0, weight = 0;
    if (sides !== "down") cell.up.forEach((j) => { total += (j.p.at + j.by) * j.pull; weight += j.pull; });
    if (sides !== "up") cell.down.forEach((j) => { total += (j.q.at - j.by) * j.pull; weight += j.pull; });
    return weight ? total / weight : cell.at;
  };
  const place = (k, sides) => {
    settle(columns[k].map((cell) => wish(cell, sides)), rooms[k]).forEach((at, i) => { columns[k][i].at = at; });
  };
  let last = columns.length - 1, k;
  for (let r = 0; r < rounds; r++) {
    if (r % 2 === 0) for (k = 1; k <= last; k++) place(k, r < rounds - 4 ? "up" : "both");
    else for (k = last - 1; k >= 0; k--) place(k, r < rounds - 4 ? "down" : "both");
  }
  // Onto the grid: the steps with a box first, on whole cells, then the rest around them.
  const held = columns.map((col) => col.some((cell) => cell.it && cell.it.box));
  const snap = (k) => {
    let end = -Infinity;
    columns[k].forEach((cell, i) => {
      const unit = cell.it && cell.it.box ? CELL : 1;
      let at = near(cell.at, unit);
      if (i && at < end + rooms[k][i]) at = up(end + rooms[k][i], unit);
      cell.at = at;
      end = at;
    });
  };
  held.forEach((yes, k) => { if (yes) snap(k); });
  for (let r = 0; r < 2; r++) held.forEach((yes, k) => { if (!yes) place(k, "both"); });
  held.forEach((yes, k) => { if (!yes) snap(k); });

  // ----- where along the main direction -----
  let places = new Map(), main = 0, lowC = Infinity;
  columns.forEach((col, k) => {
    const real = col.filter((cell) => cell.it);
    if (held[k]) main = up(main, CELL);
    const size = real.length ? Math.max.apply(null, real.map((cell) => cell.it.m)) : 0;
    real.forEach((cell) => {
      const free = size - cell.it.m;
      places.set(cell.it.id, { m: main + (cell.it.box ? whole(free / 2) : Math.floor(free / 2)), c: cell.at });
      lowC = Math.min(lowC, cell.at);
    });
    let need = gaps.step;
    col.forEach((cell) => {
      cell.down.forEach((j) => { need = Math.max(need, j.room); });
      // A fan needs room to open.
      if (cell.down.length > 2) need = Math.max(need, gaps.fan);
    });
    if (k < last) columns[k + 1].forEach((cell) => { if (cell.up.length > 2) need = Math.max(need, gaps.fan); });
    main += size + need;
  });
  const base = whole(lowC);
  places.forEach((p) => { p.c -= base; });
  return places;
}

// ---------- a whole board, or what one box holds ----------
// nodes: {id, x, y, w, h, box, inside, name}: places in quarter cells, sizes in cells, name the length of its name.
// links: {from, to, words}: words the px its words are wide, or 0. way: "x" runs to the right, "y" runs down.
// now: the way the wires run before. When the board turns, what was side by side ends up one above the other.
function solve(nodes, links, way, now, px) {
  const known = new Map(nodes.map((n) => [n.id, n]));
  const kids = new Map();
  nodes.forEach((n) => {
    const p = n.inside !== null && known.has(n.inside) ? n.inside : null;
    if (!kids.has(p)) kids.set(p, []);
    kids.get(p).push(n);
  });
  const pathOf = (id) => { const list = []; for (let n = known.get(id); n; n = n.inside === null ? null : known.get(n.inside)) list.unshift(n.id); return list; };
  const wires = links.filter((l) => l.from !== l.to && known.has(l.from) && known.has(l.to))
    .map((l) => ({ from: l.from, to: l.to, words: l.words, a: pathOf(l.from), b: pathOf(l.to) }));
  const size = { x: "w", y: "h" };

  // {w, h} in quarter cells and spots: id -> {x, y, w?, h?} for every part at any depth, counted from the group's corner.
  // way: how this group's own wires run. now: how they run before. A box may run down in a board that runs across.
  function group(parent, depth, way, now) {
    const M = way, C = other(way), stepM = px.step[way === "x" ? 0 : 1], nowM = now, nowC = other(now);
    const gaps = way === "x" ? { card: 0, box: 2, lane: 2, step: 1, fan: 2 } : { card: 1, box: 2, lane: 2, step: 1, fan: 2 };
    const here = kids.get(parent) || [], inner = new Map();
    const items = here.map((n) => {
      const it = { id: n.id, w: CELL, h: CELL, box: n.box, x: n.x, y: n.y, was: { x: n.box ? n.w * CELL : CELL, y: n.box ? n.h * CELL : CELL } };
      if (n.box) {
        const held = kids.has(n.id) ? closed(n, depth + 1, way, now) : { w: n.w * CELL, h: n.h * CELL, spots: new Map() };
        inner.set(n.id, held);
        it.w = held.w;
        it.h = held.h;
      }
      return it;
    });
    // Boxes drawn alike, in one line and of one size, stay alike.
    const alike = new Map();
    here.forEach((n) => {
      if (!n.box) return;
      const key = [n[nowC], n.w, n.h].join(" ");
      if (!alike.has(key)) alike.set(key, []);
      alike.get(key).push(n.id);
    });
    alike.forEach((list) => {
      if (list.length < 2) return;
      const w = Math.max.apply(null, list.map((id) => inner.get(id).w)), h = Math.max.apply(null, list.map((id) => inner.get(id).h));
      list.forEach((id) => { grow(inner.get(id), w, h); });
      items.forEach((it) => { if (list.indexOf(it.id) >= 0) { it.w = w; it.h = h; } });
    });
    const ids = new Map(items.map((it) => [it.id, it]));
    // Where in an item a wire really ends: the middle of the part inside it, or of the item itself.
    const end = (it, id, axis) => {
      if (it.id === id || !inner.has(it.id)) return it[size[axis]] / 2;
      const s = inner.get(it.id).spots.get(id);
      return s[axis] + (s[size[axis]] ? s[size[axis]] * CELL : CELL) / 2;
    };
    const edges = [], outward = new Set(), pairs = new Set();
    wires.forEach((l) => {
      const a = ids.get(l.a[depth]), b = ids.get(l.b[depth]);
      if (a && b && a !== b) {
        const pad = l.words ? Math.ceil(((way === "x" ? l.words : WORDS_TALL) + WORDS_ROOM - px.gap[way === "x" ? 0 : 1]) / stepM) : 0;
        let e = { a: a.id, b: b.id, oa: end(a, l.from, C), ob: end(b, l.to, C), level: a.box && b.box, room: pad };
        // Boxes drawn one before the other were put so on purpose: a wire that runs back between them does not swap them.
        if ((a.box || b.box) && b[nowM] + b.was[nowM] <= a[nowM]) e = { a: e.b, b: e.a, oa: e.ob, ob: e.oa, level: e.level, room: pad };
        edges.push(e);
        pairs.add(a.id);
        pairs.add(b.id);
      } else if (a && !b) outward.add(a.id);
      else if (b && !a) outward.add(b.id);
    });
    let spots = new Map(), cross = 0, far = 0;
    const add = (id, m, c) => { const p = {}; p[M] = m; p[C] = c; spots.set(id, p); };
    const next = () => { if (cross > 0) cross = up(cross + (way === "x" ? 2 : 1), CELL); };

    // Wired parts, group by group, the topmost first.
    const root = new Map(items.map((it) => [it.id, it.id]));
    const find = (id) => { while (root.get(id) !== id) id = root.get(id); return id; };
    edges.forEach((e) => { root.set(find(e.a), find(e.b)); });
    const sets = new Map();
    items.forEach((it) => {
      if (!pairs.has(it.id)) return;
      const r = find(it.id);
      if (!sets.has(r)) sets.set(r, []);
      sets.get(r).push(it);
    });
    const firstC = (list) => Math.min.apply(null, list.map((it) => it[nowC]));
    Array.from(sets.values()).sort((p, q) => firstC(p) - firstC(q) || cmp(p[0].id, q[0].id)).forEach((list) => {
      const mine = new Set(list.map((it) => it.id));
      const at = steps(list.map((it) => ({ id: it.id, m: it[size[M]], c: it[size[C]], box: it.box, atM: it[nowM], atC: it[nowC] })), edges.filter((e) => mine.has(e.a)), gaps);
      next();
      let most = 0;
      at.forEach((p, id) => {
        add(id, p.m, cross + p.c);
        most = Math.max(most, p.c + ids.get(id)[size[C]]);
        far = Math.max(far, p.m + ids.get(id)[size[M]]);
      });
      cross += most;
    });

    // Parts wired only to something outside this box stand in one line across the flow, so their wires leave side by side.
    const line = items.filter((it) => !pairs.has(it.id) && outward.has(it.id)).sort((p, q) => p[nowC] - q[nowC] || p[nowM] - q[nowM] || cmp(p.id, q.id));
    if (line.length) {
      next();
      let lines = Math.ceil(line.length / STACK_MAX), per = Math.ceil(line.length / lines), m0 = 0, tall = 0;
      for (let i = 0; i < line.length; i += per) {
        let part = line.slice(i, i + per), wide = Math.max.apply(null, part.map((it) => it[size[M]])), c0 = 0;
        part.forEach((it, n) => {
          if (n) c0 += it.box || part[n - 1].box ? gaps.box : gaps.card;
          if (it.box) c0 = up(c0, CELL);
          add(it.id, m0 + (it.box ? whole((wide - it[size[M]]) / 2) : Math.floor((wide - it[size[M]]) / 2)), cross + c0);
          c0 += it[size[C]];
        });
        tall = Math.max(tall, c0);
        far = Math.max(far, m0 + wide);
        m0 = up(m0 + wide + 1, CELL);
      }
      cross += tall;
    }

    // Parts with no wire at all, in rows, in the order they are read now.
    const loose = items.filter((it) => !pairs.has(it.id) && !outward.has(it.id)).sort((p, q) => near(p.y, CELL) - near(q.y, CELL) || p.x - q.x || p.y - q.y || cmp(p.id, q.id));
    if (loose.length) {
      let w = way === "x" ? far : cross, h = way === "x" ? cross : far;
      const gap = parent === null ? 1 : 0, room = sum(loose.map((it) => (it.w + gap) * (it.h + gap)));
      // Inside a box they keep as many side by side as were drawn, so a list stays a list.
      const abreast = parent === null ? 0 : new Set(loose.map((it) => near(it.x, CELL))).size;
      const drawn = abreast && loose.length / abreast <= SPAN_MAX ? sum(loose.map((it) => it.w).sort((p, q) => q - p).slice(0, abreast)) : 0;
      const limit = drawn ? Math.max(drawn, Math.max.apply(null, loose.map((it) => it.w))) : Math.max(w, up(Math.sqrt(room * (parent === null ? 1.6 : 1)), CELL), Math.max.apply(null, loose.map((it) => it.w)));
      if (h > 0) h = loose.some((it) => it.box) ? up(h + 2, CELL) : h + 1;
      let x = 0, high = 0;
      loose.forEach((it) => {
        let at = it.box ? up(x, CELL) : x;
        if (at > 0 && at + it.w > limit) { h += up(high + (parent === null ? 1 : 0), CELL); at = 0; high = 0; }
        spots.set(it.id, { x: at, y: h });
        w = Math.max(w, at + it.w);
        high = Math.max(high, it.h);
        x = at + it.w + gap;
      });
      h += high;
      if (way === "x") { far = w; cross = h; } else { cross = w; far = h; }
    }
    // What the boxes hold goes along with them.
    inner.forEach((held, id) => {
      const at = spots.get(id);
      at.w = held.w / CELL;
      at.h = held.h / CELL;
      held.spots.forEach((s, k) => { const p = { x: at.x + s.x, y: at.y + s.y }; if (s.w) { p.w = s.w; p.h = s.h; } spots.set(k, p); });
    });
    // full: one of its boxes covers the whole group.
    const wide = way === "x" ? far : cross, tallest = way === "x" ? cross : far;
    const full = items.some((it) => it.box && it.w === wide && it.h === tallest);
    return { w: wide, h: tallest, spots: spots, boxes: inner.size > 0, full: full };
  }
  // A box drawn close around what it holds, with that in the middle of it. When that would be larger than a box may
  // be, the box keeps its size and its parts keep their places.
  function closed(n, depth, way, now) {
    // Its own wires say how it was drawn. One drawn the other way than the board around it stays the other way.
    const mine = [];
    wires.forEach((l) => {
      const a = l.a[depth - 1] === n.id && l.a[depth], b = l.b[depth - 1] === n.id && l.b[depth];
      if (a && b && a !== b) mine.push({ from: a, to: b });
    });
    const drawn = wayNow(nodes, mine, now, px), held = group(n.id, depth, drawn === now ? way : other(way), drawn);
    // The room its name takes above them: whole cells when it holds a box, which sits on those.
    const head = held.boxes ? up(px.head ?? 0, CELL) : px.head ?? 0;
    let w = Math.max(up(held.w, CELL) / CELL, Math.min(NAME_CELLS_MAX, Math.ceil((n.name * 8 + 60) / (px.step[0] * CELL)))), h = up(held.h + head, CELL) / CELL;
    if (w * h === 1) w = 2;
    // Two boxes on the same cells would not say which holds which.
    if (held.full && w * CELL === held.w && h * CELL === held.h) w++;
    if (w > SPAN_MAX || h > SPAN_MAX) {
      const spots = new Map();
      nodes.forEach((o) => { if (o !== n && pathOf(o.id).indexOf(n.id) >= 0) spots.set(o.id, o.box ? { x: o.x - n.x, y: o.y - n.y, w: o.w, h: o.h } : { x: o.x - n.x, y: o.y - n.y }); });
      return { w: n.w * CELL, h: n.h * CELL, spots: spots };
    }
    return grow(held, w * CELL, h * CELL, head);
  }
  // More room around what a group holds, with that in the middle of it, or `head` from its top if that is lower.
  function grow(held, w, h, head = 0) {
    const half = held.boxes ? (v) => whole(v / 2) : (v) => Math.floor(v / 2);
    const dx = half(w - held.w), dy = Math.max(head, half(h - held.h));
    held.spots.forEach((s) => { s.x += dx; s.y += dy; });
    held.w = w;
    held.h = h;
    return held;
  }
  return group(null, 0, way, now || way);
}

// Which way the wires run now, by the middles of what they join: usual unless most of them clearly run the other way.
function wayNow(nodes, links, usual, px) {
  let known = new Map(nodes.map((n) => [n.id, n])), across = 0, along = 0;
  links.forEach((l) => {
    const a = known.get(l.from), b = known.get(l.to);
    if (!a || !b) return;
    const dx = Math.abs(mid(a, "x", "w") - mid(b, "x", "w")) * px.step[0], dy = Math.abs(mid(a, "y", "h") - mid(b, "y", "h")) * px.step[1];
    if (dx >= dy) across++; else along++;
  });
  if (usual === "y") return across > along * 1.5 ? "x" : "y";
  return along > across * 1.5 ? "y" : "x";
}
// view: {w, h} in px, the room the board has on screen. px: this Studio's own sizes, { step: [x, y] a quarter cell,
// gap: [x, y] what is empty between two parts in neighbouring cells, head: the quarter cells a box keeps free at its
// top for its name, none when left out }. Returns {way, w, h, spots} with places from 0, 0.
export function planTidy(nodes, links, view, px) {
  // Only wires between the outermost parts count for the board; those inside a box count for that box.
  const known = new Map(nodes.map((n) => [n.id, n]));
  const top = (id) => { let n = known.get(id); while (n && n.inside !== null && known.has(n.inside)) n = known.get(n.inside); return n && n.id; };
  let now = wayNow(nodes, links.map((l) => ({ from: top(l.from), to: top(l.to) })).filter((l) => l.from !== l.to), "x", px), best = null;
  ["x", "y"].forEach((way) => {
    const got = solve(nodes, links, way, now, px);
    const fits = Math.min(1, view.w / (got.w * px.step[0] + 60), view.h / (got.h * px.step[1] + 60));
    const score = fits * (way === now ? KEEP_WAY : 1) * (way === "x" ? ACROSS : 1);
    if (best === null || score > best.score) best = { way: way, score: score, w: got.w, h: got.h, spots: got.spots };
  });
  return best;
}
