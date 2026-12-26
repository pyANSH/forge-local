// The page of code itself: one file, whole or as a difference, drawn by CodeMirror and made for a narrow screen.
import { GONE, LEAST, MOVED, NEW, SAME, around, called, columns, compare, count, cutsOf, foldsOf, lineWords, linesOf, outlineOf, squeeze, stepOf, stopsOf, unread } from "./code-parts.js";

let loading = null;
/** CodeMirror is a megabyte, so it is read when code is first opened. */
export const tools = () => (loading ??= import("./vendor/codemirror.js").catch((e) => { loading = null; throw e; }));

const DATA = 3000; // letters of a line on screen, from which on it is only drawn, not looked at more closely
const still = matchMedia("(prefers-reduced-motion: reduce)");

/**
 * Draws into `host`. `on`: tap(row, word), scrolled(byHand, down), zoomed(size), edit(note), picked(row or null).
 * `inset()` says how much of the top and bottom is covered by bars.
 */
export async function reader(host, { h, inset, on }) {
  const cm = await tools();
  const { Decoration, EditorState, EditorView, StateEffect, StateField, ViewPlugin, WidgetType, ensureSyntaxTree, highlightTree, syntaxTree, tagHighlighter, tags: t } = cm;
  const colours = tagHighlighter([
    { tag: [t.keyword, t.modifier, t.operatorKeyword, t.self, t.null, t.bool], class: "c-key" },
    { tag: [t.string, t.special(t.string), t.regexp, t.character, t.attributeValue, t.url], class: "c-str" },
    { tag: [t.number, t.atom, t.unit, t.color, t.escape, t.constant(t.variableName)], class: "c-num" },
    { tag: [t.typeName, t.className, t.namespace, t.tagName, t.macroName, t.annotation, t.meta, t.labelName], class: "c-type" },
    { tag: [t.function(t.variableName), t.function(t.propertyName), t.definition(t.function(t.variableName)), t.definition(t.function(t.propertyName))], class: "c-fun" },
    { tag: [t.propertyName, t.attributeName, t.definition(t.propertyName)], class: "c-prop" },
    { tag: [t.comment, t.quote], class: "c-note" },
    { tag: [t.operator, t.punctuation, t.processingInstruction, t.contentSeparator], class: "c-sign" },
    { tag: t.heading, class: "c-head" }, { tag: t.strong, class: "c-strong" }, { tag: t.emphasis, class: "c-em" }, { tag: t.link, class: "c-str" },
  ]);

  let doc = null; // what is shown: { path, rows, marks, stops, outline, … }
  let look = { size: 15.5, numbers: true, wrap: true };
  let folds = [], opened = new Set(), notes = [], hits = { all: [], now: -1 }, flash = null;
  let view = null, byHand = false, goingTo = 0;

  // ---- what stands between and inside the lines ----

  class Fold extends WidgetType {
    constructor(fold, text) { super(); Object.assign(this, { fold, text }); }
    eq(o) { return o.text === this.text && o.fold.from === this.fold.from && o.fold.to === this.fold.to; }
    get estimatedHeight() { return 46; }
    toDOM() {
      const { from, to } = this.fold, n = to - from;
      const last = to === doc.rows.kind.length;
      return h("div", { class: "fold" },
        h("button", { type: "button", "aria-label": `Show ${this.text}`, onclick: () => unfold(this.fold, from, to) }, h("i", { "aria-hidden": "true" }), h("span", {}, this.text)),
        n > 50 && h("button", { type: "button", class: "more", "aria-label": last ? "Show the next 20 lines" : "Show the 20 lines before the next change", onclick: () => (last ? unfold(this.fold, from, from + 20) : unfold(this.fold, to - 20, to, true)) }, last ? "20 ↓" : "20 ↑"));
    }
    ignoreEvent() { return true; }
  }
  class Note extends WidgetType {
    constructor(note, lost) { super(); Object.assign(this, { note, lost, key: JSON.stringify([note.id, note.text, note.sent, lost]) }); }
    eq(o) { return o.key === this.key; }
    get estimatedHeight() { return 70; }
    toDOM() {
      const { note, lost } = this;
      return h("div", { class: `note ${note.sent ? "sent" : ""}` }, h("button", { type: "button", onclick: () => on.edit(note) },
        h("b", {}, `Your comment${note.to > note.line ? ` on ${lineWords(note)}` : ""}${note.sent ? (note.copied ? ", copied" : ", sent") : ""}`), lost && h("small", {}, `About a line that isn't here any more: ${firstOf(note)}`), h("span", {}, note.text)));
    }
    ignoreEvent() { return true; }
  }
  class Cut extends WidgetType {
    constructor(row, n) { super(); Object.assign(this, { row, n }); }
    eq(o) { return o.row === this.row && o.n === this.n; }
    toDOM() { return h("button", { type: "button", class: "cut", onclick: () => { opened.add(this.row); lay(); } }, `${count(this.n, "more letter")}`); }
    ignoreEvent() { return true; }
  }

  const again = StateEffect.define(); // colours, hits or the marked line changed
  const layout = StateEffect.define();
  const layoutField = StateField.define({
    create: (state) => arrange(state.doc),
    update: (value, tr) => (tr.effects.some((e) => e.is(layout)) ? arrange(tr.state.doc) : value),
    provide: (f) => EditorView.decorations.from(f),
  });
  function arrange(text) {
    const all = [];
    const hidden = (row) => folds.some((f) => row >= f.from && row < f.to);
    for (const f of folds) all.push(Decoration.replace({ widget: new Fold(f, foldText(f)), block: true }).range(text.line(f.from + 1).from, text.line(f.to).to));
    for (const { note, row, lost } of placed()) {
      const at = row < 0 ? 0 : text.line(row + 1).to;
      if (row < 0 || !hidden(row)) all.push(Decoration.widget({ widget: new Note(note, lost), block: true, side: row < 0 ? -1 : 1 }).range(at));
    }
    for (const [row, cuts] of doc.cuts) {
      if (opened.has(row) || hidden(row)) continue;
      const line = text.line(row + 1);
      for (const [a, b] of cuts) all.push(Decoration.replace({ widget: new Cut(row, b - a) }).range(line.from + a, line.from + b));
    }
    return Decoration.set(all, true);
  }
  function foldText(f) {
    const { kind } = doc.rows;
    const next = f.to < kind.length ? doc.rows.new[f.to] || doc.rows.new.find((n, i) => i > f.to && n) : 0;
    const inside = next ? around(doc.outline, next).at(-1) : null;
    let moved = false, known = false;
    for (let n = f.from; n < f.to; n++) { moved ||= kind[n] === MOVED; known ||= kind[n] === NEW || kind[n] === GONE; }
    return [count(f.to - f.from, "line"), known && "you read this before", moved && !known && "some only moved sideways", inside && `in ${called(inside)}`].filter(Boolean).join(" · ");
  }
  function unfold(fold, from, to, keepBelow) {
    const at = keepBelow && spotOf(fold.to);
    folds = folds.flatMap((f) => (f !== fold && (f.from !== fold.from || f.to !== fold.to) ? [f] : [{ from: f.from, to: from }, { from: to, to: f.to }].filter((x) => x.to - x.from >= LEAST)));
    lay();
    if (at) restore(at);
  }
  const firstOf = (note) => (note.quote ?? "").split("\n")[0].trim();
  /** Drafts below the lines they were written about, also when those moved. */
  function placed() {
    const { rows, whole } = doc;
    return notes.map((note) => {
      if (!note.line) return { note, row: -1 };
      const side = note.side === "old" && !whole ? rows.old : rows.new;
      const same = (n) => rows.text[n]?.trim() === firstOf(note);
      const last = (n) => (note.to > note.line && n >= 0 ? Math.max(n, side.indexOf(side[n] + note.to - note.line)) : n);
      const there = side.indexOf(note.line);
      if (there >= 0 && (same(there) || !note.quote)) return { note, row: last(there) };
      let best = -1;
      rows.text.forEach((_, n) => { if (side[n] && same(n) && (best < 0 || Math.abs(side[n] - note.line) < Math.abs(side[best] - note.line))) best = n; });
      return { note, row: last(best), lost: best < 0 };
    });
  }

  // ---- the lines on screen ----

  const plugin = ViewPlugin.define((v) => {
    const p = { decorations: paint(v), update: (u) => { if (u.docChanged || u.viewportChanged || u.transactions.some((tr) => tr.effects.length)) p.decorations = paint(u.view); } };
    return p;
  }, { decorations: (p) => p.decorations });

  const NAMES = { [SAME]: "", [GONE]: "gone", [NEW]: "new", [MOVED]: "moved" };
  function paint(v) {
    const all = [];
    const { rows, step } = doc;
    for (const { from, to } of v.visibleRanges) {
      for (let at = from; at <= to;) {
        const line = v.state.doc.lineAt(at);
        const row = line.number - 1, text = line.text;
        // Where the beginning is cut off, there is none.
        const space = doc.cuts.get(row)?.[0][0] === 0 && !opened.has(row) ? 0 : /^\s*/.exec(text)[0].length;
        const kind = NAMES[rows.kind[row]];
        const news = doc.fresh && ["gone", "new"].includes(kind) && (doc.fresh.has(row) ? "fresh" : "known");
        all.push(Decoration.line({ class: [kind, news, flash && row >= flash.from && row <= flash.to && "here", row && rows.kind[row] !== rows.kind[row - 1] && "first"].filter(Boolean).join(" "),
          attributes: { "data-n": String(rows.new[row] || rows.old[row]), style: `--in:${squeeze(columns(text), step)}ch` } }).range(line.from));
        // The line's own padding stands for its indentation. The spaces stay, without width, so copying keeps them.
        if (space && space < text.length) all.push(Decoration.mark({ class: "ind" }).range(line.from, line.from + space));
        const [a, b] = [Math.max(from - line.from, space), Math.min(to - line.from, line.length)];
        if (look.wrap && b - a > 20 && b - a <= DATA) for (const [n, name, end = n + 1] of breaks(text.slice(a, b))) all.push(Decoration.mark({ class: name }).range(line.from + a + n, line.from + a + end));
        for (const [x, y, name] of coloured(row, a, b)) all.push(Decoration.mark({ class: name }).range(line.from + x, line.from + y));
        for (const [x, y] of doc.marks.get(row) ?? []) if (y > a && x < b) all.push(Decoration.mark({ class: "word" }).range(line.from + Math.max(x, a), line.from + Math.min(y, b)));
        at = line.to + 1;
      }
      const first = lowest(hits.all, from);
      for (let n = first; n < hits.all.length && hits.all[n].from < to; n++) all.push(Decoration.mark({ class: n === hits.now ? "hit now" : "hit" }).range(hits.all[n].from, hits.all[n].to));
    }
    return Decoration.set(all, true);
  }
  /** Where a long piece without spaces breaks best: before a dot, after a bracket or a comma. And never inside "??=" or after the sign of "&mut". */
  function breaks(text) {
    const found = [];
    for (const { 0: sign, index } of text.matchAll(/(?:\?\?=?|&&|\|\||[=!]==?|[-=]>|[<>+*-]=|--|\+\+)[\w"'`$]?|(?<!\w)[-&][\w"'`$[({]/g)) found.push([index, "tied", index + sign.length]);
    for (const { 0: piece, index } of text.matchAll(/\S{16,}/g)) {
      for (const m of piece.matchAll(/(?<=[\w)\]])\??\.(?=[A-Za-z_$])|(?<=[\w?)])[|&](?=\w)|[([{,;/=](?=[\w"'`$!@{[(])/g)) if (index + m.index) found.push([index + m.index, /[.?]/.test(m[0][0]) ? "brb" : "bra"]);
    }
    return found;
  }
  const lowest = (all, from) => { let a = 0, b = all.length; while (a < b) { const m = (a + b) >> 1; if (all[m].to <= from) a = m + 1; else b = m; } return a; };

  /** The colours come from each side read by itself: a mix of old and new lines is no program. */
  function coloured(row, from, to) {
    const { rows } = doc;
    const side = rows.new[row] ? doc.after : doc.before;
    if (!side?.tree || from >= to) return [];
    const start = side.starts[(rows.new[row] || rows.old[row]) - 1];
    const found = [];
    highlightTree(side.tree, colours, (a, b, name) => found.push([Math.max(a - start, from), Math.min(b - start, to), name]), start + from, start + to);
    return found.filter(([a, b]) => a < b);
  }
  function side(lines, path) {
    const starts = [];
    let at = 0;
    for (const l of lines) { starts.push(at); at += l.length + 1; }
    // A file with enormous lines is data. Its colours would cost seconds and tell nothing.
    if (at > 1_500_000 || lines.some((l) => l.length > 50_000)) return { starts };
    const state = EditorState.create({ doc: lines.join("\n"), extensions: [cm.languageOf(path)].flat() });
    return { starts, state, end: at - 1, done: 0, tree: null };
  }
  /** Reads on in small pieces, first what is on screen. */
  let reading = 0;
  function readOn() {
    clearTimeout(reading);
    const mine = doc;
    const work = () => {
      if (mine !== doc || !view) return;
      const { rows } = doc;
      const last = Math.min(view.state.doc.lineAt(view.viewport.to).number + 80, rows.kind.length) - 1;
      let more = false, news = false;
      for (const [s, numbers] of [[doc.after, rows.new], [doc.before, rows.old]]) {
        if (!s?.state) continue;
        let n = last;
        while (n > 0 && !numbers[n]) n--;
        const want = Math.min(s.end, (s.starts[numbers[n]] ?? s.end) + 2000);
        if (want <= s.done && s.tree) continue;
        const tree = ensureSyntaxTree(s.state, want, 30);
        if (tree) { s.tree = tree; s.done = want; news = true; } else { more = true; if (!s.tree) s.tree = syntaxTree(s.state); }
      }
      if (news) view.dispatch({ effects: again.of(null) });
      if (more) reading = setTimeout(work, 15);
    };
    work();
  }

  // ---- showing a file ----

  /** `old` or `text` may be null: a new file, a deleted one, or one that is only read. `seen`: marks of the lines that
   *  somebody read before. When some of the change is in them, the rest is what there is to read. */
  function show({ path, old = null, text, plain = false, seen = [] }, at) {
    const gone = text == null;
    const whole = plain || old == null || gone;
    let made = null, late = false;
    if (!whole) {
      made = compare(old, text, cm);
      ({ late } = made);
    }
    const lines = linesOf(gone ? old : text);
    if (!made || late) {
      const kind = plain || late ? SAME : gone ? GONE : NEW;
      const numbers = lines.map((_, n) => n + 1);
      const none = lines.map(() => 0);
      made = { rows: { kind: lines.map(() => kind), old: gone ? numbers : none, new: gone ? none : numbers, text: lines }, marks: new Map() };
    }
    const { rows, marks } = made;
    const outline = outlineOf(lines, path);
    const changed = (k) => k === NEW || k === GONE;
    let fresh = !plain && !late && seen.length ? unread(rows, seen, cm) : null;
    const nothing = fresh?.size === 0 && rows.kind.some(changed);
    if (!fresh?.size || fresh.size === rows.kind.filter(changed).length) fresh = null;
    const kinds = fresh ? rows.kind.map((k, n) => (changed(k) && !fresh.has(n) ? SAME : k)) : rows.kind;
    doc = { path, rows, marks, outline, late, gone, fresh, nothing, whole: whole || late, step: stepOf(lines), stops: whole && !fresh ? [] : stopsOf(kinds), cuts: new Map(), after: null, before: null, seen: new Set() };
    // The changed words are in the part of a long line that is shown.
    rows.text.forEach((l, n) => { const cuts = l.length > 200 ? cutsOf(l, marks.get(n)?.[0][0]) : []; if (cuts.length) doc.cuts.set(n, cuts); });
    // Nothing differs but the ends of lines, or only the place of the file.
    doc.same = !whole && !late && !doc.stops.length;
    doc.moved = doc.same && rows.kind.includes(MOVED);
    if (gone) doc.before = side(lines, path);
    else { doc.after = side(lines, path); if (!whole && !late) doc.before = side(linesOf(old), path); }
    folds = doc.stops.length || !doc.whole ? foldsOf(kinds, headsOf(kinds)) : [];
    opened = new Set();
    hits = { all: [], now: -1 };
    flash = null;
    focus = -1;
    build();
    host.classList.toggle("whole", doc.whole);
    host.style.setProperty("--digits", String(Math.max(2, String(lines.length).length)));
    if (at) restore(at); else goTop();
    requestAnimationFrame(watch);
    readOn();
    return doc;
  }
  /** The first lines of the functions and classes that the changes are in. They stay in sight, so nobody has to guess. */
  function headsOf(kinds) {
    const { rows, outline, gone } = doc;
    const numbers = gone ? rows.old : rows.new, heads = new Set();
    for (const { from, to } of doc.stops) {
      for (let n = from, last = null; n < to; n++) if (numbers[n] && kinds[n] !== SAME) {
        const inside = around(outline, numbers[n]).slice(-2);
        if (inside.at(-1) !== last) { last = inside.at(-1); for (const o of inside) heads.add(o.line); }
      }
      // Where something is only gone, the line after it says what it was in.
      let n = to;
      while (n < numbers.length && !numbers[n]) n++;
      if (n < numbers.length) for (const o of around(outline, numbers[n]).slice(-2)) heads.add(o.line);
    }
    return numbers.flatMap((line, n) => (heads.has(line) ? [n] : []));
  }
  function build() {
    const state = EditorState.create({ doc: doc.rows.text.join("\n"), extensions: [
      EditorState.readOnly.of(true), EditorView.editable.of(false), look.wrap ? EditorView.lineWrapping : [], layoutField, plugin,
      EditorView.scrollMargins.of(() => inset()), EditorView.contentAttributes.of({ role: "document", "aria-label": `Code of ${doc.path}` }),
      // CodeMirror would begin to select with the first touch. The phone does that itself, after a long press.
      EditorView.domEventHandlers({ mousedown: () => lastTouch > Date.now() - 1500 }),
    ] });
    if (view) view.setState(state);
    else {
      view = new EditorView({ state, parent: host });
      view.scrollDOM.addEventListener("scroll", scrolled, { passive: true });
      view.contentDOM.addEventListener("click", tapped);
      view.scrollDOM.addEventListener("touchstart", touched, { passive: true });
      view.scrollDOM.addEventListener("touchmove", moved, { passive: false });
      for (const e of ["touchend", "touchcancel"]) view.scrollDOM.addEventListener(e, () => { pinch = null; });
      view.scrollDOM.addEventListener("wheel", () => { byHand = true; }, { passive: true });
    }
  }
  const lay = () => view.dispatch({ effects: layout.of(null) });
  function setLook(next) {
    const at = view && doc && spot();
    const wrap = look.wrap !== next.wrap;
    look = { ...next };
    host.style.setProperty("--size", `${look.size}px`);
    host.classList.toggle("numbers", look.numbers);
    host.classList.toggle("loose", !look.wrap);
    if (!at) return;
    if (wrap) build(); else lay();
    restore(at);
  }

  // ---- places ----

  const top = () => view.scrollDOM.getBoundingClientRect().top;
  /** The row at a height of the screen, and how far its beginning is below the bars. */
  function rowAt(y) {
    const block = view.elementAtHeight(y - view.documentTop);
    return view.state.doc.lineAt(block.from).number - 1;
  }
  const spotOf = (row) => ({ row, y: view.documentTop + view.lineBlockAt(view.state.doc.line(row + 1).from).top - top() - inset().top });
  function spot() {
    let row = rowAt(top() + inset().top + 4);
    const fold = folds.find((f) => row >= f.from && row < f.to);
    if (fold && fold.to < doc.rows.kind.length) row = fold.to;
    return spotOf(row);
  }
  /** Puts a row at the same height again. */
  function restore({ row, y = 0 }) {
    goingTo = Date.now();
    byHand = false;
    row = Math.max(0, Math.min(row, view.state.doc.lines - 1));
    // Out of a fold comes only what is around the row.
    if (folds.some((f) => row >= f.from && row < f.to)) {
      folds = folds.flatMap((f) => (row < f.from || row >= f.to ? [f] : [{ from: f.from, to: row - 10 }, { from: row + 11, to: f.to }].filter((x) => x.to - x.from >= LEAST)));
      lay();
    }
    view.dispatch({ effects: EditorView.scrollIntoView(view.state.doc.line(row + 1).from, { y: "start", yMargin: y }) });
  }
  function goTop() { goingTo = Date.now(); byHand = false; view.scrollDOM.scrollTop = 0; }
  /** Where the reader is, in numbers that mean something in a later version of the file too. */
  const line = () => { const { row, y } = spot(); return { ...(doc.rows.new[row] ? { line: doc.rows.new[row], side: "new" } : { line: doc.rows.old[row], side: "old" }), y: Math.round(y) }; };
  const rowOf = ({ line, side }) => {
    const numbers = side === "old" && !doc.whole ? doc.rows.old : doc.rows.new.some(Boolean) ? doc.rows.new : doc.rows.old;
    let best = 0;
    for (let n = 0; n < numbers.length; n++) if (numbers[n] && numbers[n] <= line) best = n;
    return best;
  };
  /** Shows a line and marks it for a moment. */
  function goTo(row, { y = Math.min(140, view.scrollDOM.clientHeight / 4), mark = true } = {}) {
    if (mark) { const mine = (flash = { from: row, to: row }); setTimeout(() => { if (flash === mine) { flash = null; view?.dispatch({ effects: again.of(null) }); } }, 1600); }
    restore({ row, y });
    view.dispatch({ effects: again.of(null) });
  }

  let focus = -1; // the change the buttons went to last
  const BEFORE = 74; // of the lines before a change stay in sight
  function current() {
    const y = top() + inset().top + BEFORE + 12;
    if (focus >= 0) return focus;
    const row = rowAt(y);
    let n = -1;
    doc.stops.forEach((s, i) => { if (s.from <= row) n = i; });
    return n;
  }
  const bottom = () => top() + view.scrollDOM.clientHeight - inset().bottom;
  const endOf = (row) => view.documentTop + view.lineBlockAt(view.state.doc.line(row + 1).from).bottom;
  /** What one step would do: { go, left } with "page" (there is more to read here), "change", or null at the end. */
  function ahead() {
    const { stops, rows } = doc;
    if (doc.same) return { go: null, left: 0 }; // The text says nothing new.
    if (!stops.length) return { go: endOf(rows.kind.length - 1) > bottom() + 8 ? "page" : null, left: 0 };
    const now = current(), left = stops.length - 1 - now;
    // A change that is taller than the screen is read to its end first.
    if (now >= 0 && endOf(stops[now].to - 1) > bottom() + 8) return { go: "page", left };
    // Who scrolled past the last one has seen them all.
    if (!left || (focus < 0 && endOf(stops.at(-1).to - 1) < top() + inset().top + BEFORE)) return { go: null, left: 0 };
    return { go: "change", left };
  }
  /** One step on, or back. False when there is no further change in this file. */
  function step(by) {
    const room = bottom() - top() - inset().top;
    const now = doc.stops.length ? current() : -1;
    if (by > 0) {
      const { go } = ahead();
      if (go === "page") slide(doc.stops.length ? Math.min(endOf(doc.stops[now].to - 1) - bottom() + 40, room * 0.8) : room * 0.85, now);
      if (go === "change") arrive(now + 1, by);
      return Boolean(go);
    }
    if (!doc.stops.length) {
      if (view.scrollDOM.scrollTop < 8) return false;
      slide(-room * 0.85, -1);
      return true;
    }
    if (now >= 0 && spotOf(doc.stops[now].from).y < BEFORE - 30) { arrive(now, by); return true; }
    if (now < 1) return false;
    arrive(now - 1, by);
    return true;
  }
  /** Remembers which rows were on screen. */
  function watch() {
    if (!view || !doc || !view.scrollDOM.clientHeight) return;
    const last = rowAt(bottom() - 4);
    for (let n = rowAt(top() + inset().top + 4); n <= last; n++) doc.seen.add(n);
  }
  function slide(px, keep) {
    goingTo = Date.now();
    byHand = false;
    view.scrollDOM.scrollBy({ top: px, behavior: still.matches ? "auto" : "smooth" });
    focus = keep;
    on.scrolled(false, false);
  }
  function arrive(n, by) {
    const { from } = doc.stops[n];
    restore({ row: from, y: BEFORE });
    focus = n;
    if (!still.matches && by) view.contentDOM.animate([{ transform: `translateY(${by * 28}px)`, opacity: 0.4 }, { transform: "none", opacity: 1 }], { duration: 190, easing: "cubic-bezier(.2,.8,.3,1)" });
    on.scrolled(false, false);
  }

  // ---- fingers ----

  let last = 0, waiting = false;
  function scrolled() {
    if (waiting) return;
    waiting = true;
    requestAnimationFrame(() => {
      waiting = false;
      if (!view) return;
      const now = view.scrollDOM.scrollTop;
      const hand = byHand && goingTo < Date.now() - 80;
      if (hand) focus = -1;
      const end = now + view.scrollDOM.clientHeight >= view.scrollDOM.scrollHeight - 24;
      on.scrolled(hand, end || now < 24 ? 0 : now - last);
      last = now;
      watch();
      readOn();
    });
  }
  let lastTouch = 0, pinch = null, selecting = false;
  const apart = ([a, b]) => Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
  function touched(e) {
    lastTouch = Date.now();
    byHand = true;
    selecting = !getSelection().isCollapsed;
    if (e.touches.length !== 2) return;
    const y = (e.touches[0].clientY + e.touches[1].clientY) / 2;
    const row = rowAt(y);
    pinch = { apart: apart(e.touches), size: look.size, row, y: view.documentTop + view.lineBlockAt(view.state.doc.line(row + 1).from).top - y, height: view.defaultLineHeight };
  }
  let zooming = false;
  /** Makes the text bigger, not the page, and keeps the line under the fingers there. */
  function moved(e) {
    if (!pinch || e.touches.length !== 2) return;
    e.preventDefault();
    const middle = (e.touches[0].clientY + e.touches[1].clientY) / 2;
    const size = Math.round(Math.max(12, Math.min(26, pinch.size * (apart(e.touches) / pinch.apart))) * 2) / 2;
    if (zooming) return;
    zooming = true;
    requestAnimationFrame(() => {
      zooming = false;
      if (!pinch) return;
      if (size !== look.size) { look.size = size; host.style.setProperty("--size", `${size}px`); on.zoomed(size); }
      // How far into the row the fingers are grows with the text.
      restore({ row: pinch.row, y: middle - top() - inset().top + pinch.y * (size / pinch.size) });
      byHand = true;
    });
  }
  function tapped(e) {
    if (e.target.closest("button")) return;
    // This tap only ends a selection.
    if (selecting || !getSelection().isCollapsed) { selecting = false; getSelection().removeAllRanges(); return; }
    const at = view.posAtCoords({ x: e.clientX, y: e.clientY }, false);
    const l = view.state.doc.lineAt(at);
    const block = view.lineBlockAt(at);
    const y = e.clientY - view.documentTop;
    if (y < block.top || y > block.bottom) return;
    const box = view.coordsAtPos(at, 1), before = view.coordsAtPos(at, -1);
    const near = [box, before].some((b) => b && e.clientY >= b.top - 6 && e.clientY <= b.bottom + 6 && Math.abs(e.clientX - b.left) < view.defaultCharacterWidth * 1.5);
    on.tap(l.number - 1, near ? at - l.from : -1);
  }
  const selected = () => {
    const s = getSelection();
    if (!view || s.isCollapsed || !view.contentDOM.contains(s.anchorNode)) return null;
    const r = s.getRangeAt(0);
    if (!view.contentDOM.contains(r.startContainer)) return null;
    let { from, to } = view.state.selection.main;
    const text = from < to ? view.state.sliceDoc(from, to) : s.toString();
    if (from >= to) {
      from = view.posAtDOM(r.startContainer, r.startOffset);
      to = view.contentDOM.contains(r.endContainer) ? view.posAtDOM(r.endContainer, r.endOffset) : from;
    }
    const row = view.state.doc.lineAt(from).number - 1, end = view.state.doc.lineAt(to);
    // A selection that ends where a line begins has nothing of that line.
    return { row, last: Math.max(row, end.number - (to === end.from ? 2 : 1)), text };
  };

  setLook(look);
  return {
    show, setLook, spot, restore, line, rowOf, goTo, step, ahead, current, selected, goTop,
    get doc() { return doc; },
    /** The number of the last line on screen, and how much of the file is behind the reader, from 0 to 1. */
    far: () => {
      const { rows, gone } = doc, numbers = gone ? rows.old : rows.new;
      let n = rowAt(bottom() - 4);
      while (n > 0 && !numbers[n]) n--;
      const whole = view.lineBlockAt(view.state.doc.length).bottom;
      return { line: numbers[n] || 1, part: Math.max(0, Math.min(1, (bottom() - view.documentTop) / Math.max(1, whole))) };
    },
    /** Marks rows while something about them covers the bottom of the screen. `cover` keeps them above that. */
    hold(from, to = from) {
      const mine = (flash = { from, to });
      view.dispatch({ effects: again.of(null) });
      const before = view.scrollDOM.scrollTop;
      let went = false;
      return {
        cover: (covered) => {
          if (!view) return;
          const hidden = endOf(to) - (top() + view.scrollDOM.clientHeight - covered - 12);
          const by = Math.min(hidden, spotOf(from).y);
          if (by > 0) { went = true; goingTo = Date.now(); byHand = false; view.scrollDOM.scrollTop += by; }
        },
        end: () => {
          if (flash === mine) flash = null;
          if (!view) return;
          if (went) { goingTo = Date.now(); byHand = false; view.scrollDOM.scrollTop = before; }
          view.dispatch({ effects: again.of(null) });
        },
      };
    },
    set notes(all) { notes = all; if (view) lay(); },
    goToStop: (n) => arrive(n < 0 ? doc.stops.length - 1 : n, 0),
    /** What the change somebody went to is in, or else the lines at the top. */
    around: () => {
      const { rows, outline } = doc;
      let stop = focus >= 0 && doc.stops[focus];
      // A comment before a function belongs to the function.
      const says = (n) => /^\s*(\/\/|\/?\*|#(?!\[)|"""|$)/.test(rows.text[n]);
      let begin = stop?.from;
      if (stop) while (begin < stop.to - 1 && says(begin)) begin++;
      // Once its beginning is gone from the screen, the lines that are there count.
      if (stop && spotOf(begin).y < 0) stop = null;
      const row = stop ? begin : Math.min(rowAt(top() + inset().top + view.defaultLineHeight * 1.7), doc.rows.kind.length - 1);
      let n = row;
      while (n < rows.new.length && !(rows.new[n] || (doc.gone && rows.old[n]))) n++;
      return n < rows.new.length ? around(outline, rows.new[n] || rows.old[n]) : [];
    },
    /** Marks what was looked for. Returns how many there are. */
    find: (typed) => {
      const all = [];
      if (typed) {
        const exact = /\p{Lu}/u.test(typed);
        const text = exact ? view.state.doc.toString() : view.state.doc.toString().toLowerCase();
        const what = exact ? typed : typed.toLowerCase();
        for (let n = text.indexOf(what); n >= 0 && all.length < 5000; n = text.indexOf(what, n + what.length)) all.push({ from: n, to: n + what.length });
      }
      const here = typed && view.state.doc.line(spot().row + 1).from;
      hits = { all, now: all.length ? Math.max(0, all.findIndex((x) => x.from >= here)) : -1 };
      return seek(0);
    },
    seek: (by) => seek(by),
    /** Marks a word in one line: a place where it is used. */
    mark: (row, word) => {
      const l = view.state.doc.line(row + 1);
      const n = l.text.indexOf(word);
      hits = { all: n < 0 ? [] : [{ from: l.from + n, to: l.from + n + word.length }], now: 0 };
      view.dispatch({ effects: again.of(null) });
    },
    close: () => { clearTimeout(reading); view?.destroy(); view = null; },
  };
  function seek(by) {
    if (hits.all.length) {
      hits.now = (hits.now + by + hits.all.length) % hits.all.length;
      const row = view.state.doc.lineAt(hits.all[hits.now].from).number - 1;
      const { y } = folds.some((f) => row >= f.from && row < f.to) ? { y: -1 } : spotOf(row);
      const room = view.scrollDOM.clientHeight - inset().top - inset().bottom;
      if (y < 0 || y > room * 0.8) goTo(row, { y: room / 4, mark: false });
    }
    view.dispatch({ effects: again.of(null) });
    return { count: hits.all.length, now: hits.now + 1 };
  }
}
