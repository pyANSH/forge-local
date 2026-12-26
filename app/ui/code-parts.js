// What the code pages work out by themselves: orders, differences, folds, names, drafts. Nothing here touches the page,
// so tests/code-page.mjs can run it.

// ---- what to read, and in which order ----

export const GROUPS = [["code", "Code"], ["test", "Tests"], ["config", "Settings"], ["docs", "Docs"], ["generated", "Made by tools"]];
const folderOf = (path) => path.slice(0, path.lastIndexOf("/") + 1);
export const nameOf = (path) => path.slice(path.lastIndexOf("/") + 1);
const sizeOf = (f) => (f.plus ?? 0) + (f.minus ?? 0);
/** What the rest of a change stands on comes first. */
const isBase = (path) => /(^|\/)(migrations?|schemas?|types?|models?|entities|proto)(\/|\.|$)|\.(d\.ts|proto|prisma|sql|graphql)$/i.test(path);

/** Code first and what tools made last. Inside that, folders stay together, the one with the most changes first. */
export function inOrder(files) {
  const group = (f) => { const at = GROUPS.findIndex(([g]) => g === f.group); return at < 0 ? 0 : at; };
  const folders = new Map();
  for (const f of files) {
    const key = `${group(f)} ${folderOf(f.path)}`;
    const all = folders.get(key) ?? { size: 0, base: false };
    folders.set(key, { size: all.size + sizeOf(f), base: all.base || isBase(f.path) });
  }
  const of = (f) => folders.get(`${group(f)} ${folderOf(f.path)}`);
  // A picture or a deleted file says little, so it doesn't stand before the code.
  const quiet = (f) => (f.binary || f.kind === "deleted" ? 1 : 0);
  return [...files].sort((a, b) => group(a) - group(b) || quiet(a) - quiet(b) || of(b).base - of(a).base || of(b).size - of(a).size || folderOf(a.path).localeCompare(folderOf(b.path))
    || isBase(b.path) - isBase(a.path) || sizeOf(b) - sizeOf(a) || a.path.localeCompare(b.path));
}

/** Rough minutes to read these files with care. What tools made isn't read. */
export function minutesFor(files) {
  const pace = { code: 1, test: 0.6, config: 0.6, docs: 0.5 };
  let seconds = 0;
  for (const f of files) {
    if (f.group === "generated" || f.binary || f.secret) continue;
    // A deleted file takes one look. After 1500 lines nobody reads every line any more.
    const lines = f.kind === "deleted" ? 0 : Math.min(f.plus ?? 0, 1500) * 2.2 + Math.min(f.minus ?? 0, 1500) * 0.7;
    seconds += 8 + lines * (pace[f.group] ?? 1);
  }
  return seconds / 60;
}
export function timeWords(minutes) {
  if (minutes < 1.5) return "about a minute";
  if (minutes < 10) return `about ${Math.round(minutes)} minutes`;
  if (minutes < 55) return `about ${Math.round(minutes / 5) * 5} minutes`;
  const half = Math.round(minutes / 30) / 2;
  return half === 1 ? "about an hour" : `about ${half} hours`;
}
export const count = (n, one, many = `${one}s`) => `${n.toLocaleString("en")} ${n === 1 ? one : many}`;
export function ago(at, now = Date.now() / 1000) {
  const s = Math.max(0, now - at);
  if (s < 90) return "just now";
  if (s < 5400) return `${Math.round(s / 60)} min ago`;
  if (s < 129600) return `${Math.round(s / 3600)} h ago`;
  return count(Math.round(s / 86400), "day") + " ago";
}
/** Which lines a comment is about: "line 3", "lines 3 to 7". */
export const lineWords = ({ line, to }) => (to > line ? `lines ${line} to ${to}` : `line ${line}`);
/** A text that was broken into short lines for a terminal, as whole paragraphs. Lists and quoted lines stay as they are. */
export const flowing = (text) => text.replace(/([^\n])\n(?=[^\s\d*•>#|`-])/g, "$1 ");

// ---- the difference ----

/** The lines of a text, split where CodeMirror splits it too. */
export function linesOf(text) {
  const lines = text.split(/\r\n?|\n/);
  if (lines.length > 1 && lines.at(-1) === "") lines.pop();
  return lines;
}

export const SAME = 0, GONE = 1, NEW = 2, MOVED = 3; // MOVED: only the spaces around it differ

/**
 * Both texts as one list of rows, the way it is read: what is gone, then what is new. `tools` is the diff of CodeMirror.
 * Rows: kind, the line numbers on both sides (0: not there), and the text. `marks`: changed words, by row.
 * `late`: the two are so different that no good answer was found in time. The marks are left out when time is up.
 */
export function compare(before, after, tools, limit = 900) {
  const began = Date.now();
  const a = linesOf(before), b = linesOf(after);
  const parts = tidy(lineDiff(a, b, tools, limit), a, b);
  const late = Date.now() - began >= limit, busy = () => Date.now() - began >= limit;
  const rows = { kind: [], old: [], new: [], text: [] };
  const put = (kind, i, j) => { rows.kind.push(kind); rows.old.push(i < 0 ? 0 : i + 1); rows.new.push(j < 0 ? 0 : j + 1); rows.text.push(j < 0 ? a[i] : b[j]); };
  const marks = new Map();
  let i = 0, j = 0;
  const change = (toA, toB) => {
    if (toA > i && toB > j && !busy()) markWords(marks, rows.kind.length, a.slice(i, toA), b.slice(j, toB), tools);
    for (; i < toA; i++) put(GONE, i, -1);
    for (; j < toB; j++) put(NEW, -1, j);
  };
  for (const p of parts) {
    while (i < p.fromA) put(SAME, i++, j++);
    for (const [x, y] of busy() ? [] : shifted(a, b, p, tools)) {
      change(x, y);
      put(MOVED, i++, j++);
    }
    change(p.toA, p.toB);
  }
  while (j < b.length) put(SAME, i++, j++);
  return { rows, marks, late };
}

/** Every different line becomes one letter, so the diff for letters finds lines. */
function lineDiff(a, b, tools, limit) {
  const letters = new Map();
  const word = (lines) => lines.map((l) => {
    let n = letters.get(l);
    if (n == null) { n = letters.size + 33; letters.set(l, n); }
    return String.fromCharCode(n < 0xd800 ? n : n + 0x800);
  }).join("");
  return tools.diff(word(a), word(b), { timeout: limit }).map(({ fromA, toA, fromB, toB }) => ({ fromA, toA, fromB, toB }));
}

const indent = (l) => /^\s*/.exec(l)[0].length;
/** The same change can often start at one of several lines. The one that begins a block reads best. */
function tidy(parts, a, b) {
  parts.forEach((p, n) => {
    const added = p.fromA === p.toA;
    if (!added && p.fromB !== p.toB) return;
    const [lines, from, to] = added ? [b, p.fromB, p.toB] : [a, p.fromA, p.toA];
    const other = added ? "A" : "B";
    const low = n ? p[`from${other}`] - parts[n - 1][`to${other}`] : p[`from${other}`];
    const high = (n + 1 < parts.length ? parts[n + 1][`from${other}`] : (added ? a : b).length) - p[`from${other}`];
    const cost = (s) => { const l = lines[from + s]; return l.trim() ? indent(l) * 4 + (/^\s*[})\]]/.test(l) ? 3 : 0) : indent(lines.slice(from + s, to + s).find((x) => x.trim()) ?? "") * 4 + 1; };
    let best = 0;
    for (let s = -1; s >= -low && lines[from + s] === lines[to + s]; s--) if (cost(s) < cost(best)) best = s;
    for (let s = 1; s <= high && lines[from + s - 1] === lines[to + s - 1]; s++) if (cost(s) < cost(best)) best = s;
    for (const k of ["fromA", "toA", "fromB", "toB"]) p[k] += best;
  });
  return parts;
}

/** Pairs of lines inside a change that only moved to the right or left. */
function shifted(a, b, p, tools) {
  if (p.fromA === p.toA || p.fromB === p.toB || p.toA - p.fromA > 4000 || p.toB - p.fromB > 4000) return [];
  const bare = (lines) => lines.map((l) => l.trim());
  const x = bare(a.slice(p.fromA, p.toA)), y = bare(b.slice(p.fromB, p.toB));
  const pairs = [];
  let i = 0, j = 0;
  const run = (to) => {
    const found = [];
    for (; i < to; i++, j++) found.push([p.fromA + i, p.fromB + j]);
    // A lonely bracket or empty line is a chance hit, not a line that moved.
    if (found.some(([k]) => /\w.*\w/.test(a[k]))) pairs.push(...found);
  };
  for (const d of lineDiff(x, y, tools, 100)) { run(d.fromA); i = d.toA; j = d.toB; }
  run(x.length);
  return pairs;
}

/** A number counts as a whole, and a bracket or comma at the end that both sides have isn't part of the change. */
function neat({ fromA, toA, fromB, toB }, x, y) {
  const digit = /\d/;
  while (toA > fromA && toB > fromB && x[toA - 1] === y[toB - 1] && /[^\w\n]/.test(x[toA - 1])) { toA--; toB--; }
  while (fromA < toA && fromB < toB && x[fromA] === y[fromB] && /[^\w\n]/.test(x[fromA])) { fromA++; fromB++; }
  if (toA > fromA && toB > fromB) {
    while (digit.test(x[toA]) && x[toA] === y[toB] && (digit.test(x[toA - 1]) || digit.test(y[toB - 1]))) { toA++; toB++; }
    while (digit.test(x[fromA - 1]) && x[fromA - 1] === y[fromB - 1] && (digit.test(x[fromA]) || digit.test(y[fromB]))) { fromA--; fromB--; }
  }
  return { fromA, toA, fromB, toB };
}

/** The changed words of two blocks of lines, as long as the blocks have enough in common for that to say something. */
function markWords(marks, row, gone, fresh, tools) {
  const x = gone.join("\n"), y = fresh.join("\n");
  if (x.length + y.length > 20000) return;
  const changes = tools.presentableDiff(x, y, { timeout: 40 }).map((c) => neat(c, x, y));
  const kept = x.length - changes.reduce((n, c) => n + c.toA - c.fromA, 0);
  if (kept < Math.min(x.length, y.length) * 0.45) return;
  const side = (lines, first, from, to, other, end) => {
    let at = 0;
    lines.forEach((line, n) => {
      const all = [];
      for (const c of changes) {
        const s = Math.max(c[from], at + indent(line));
        let e = Math.min(c[to], at + line.length);
        // When whole lines follow, the end of this one is often the same on the other side.
        const last = c[to] > e ? /\W*$/.exec(line.slice(Math.max(s - at, 0)))[0] : "";
        if (last && last.length < e - s && other.startsWith(last, c[end])) e -= last.length;
        if (s < e) all.push([s - at, e - at]);
      }
      // A line that is new nearly everywhere needs no marks.
      if (all.length && all.reduce((n, [s, e]) => n + e - s, 0) < line.trim().length * 0.75) marks.set(first + n, all);
      at += line.length + 1;
    });
  };
  side(gone, row, "fromA", "toA", y, "toB");
  side(fresh, row + gone.length, "fromB", "toB", x, "toA");
}

/** Where a reader stops: the changes, with neighbours a few lines apart as one. In rows, the end not included. */
export function stopsOf(kinds, near = 6) {
  const stops = [];
  kinds.forEach((k, n) => {
    if (k !== GONE && k !== NEW) return;
    const last = stops.at(-1);
    if (last && n - last.to <= near) last.to = n + 1; else stops.push({ from: n, to: n + 1 });
  });
  return stops;
}

/** The bar of a fold is two lines high, so fewer than this aren't worth it. */
export const LEAST = 10;
/** Which unchanged rows are folded away: all but a few beside each change, and those in `heads`. */
export function foldsOf(kinds, heads = [], keep = 3) {
  const folds = [];
  const still = (n) => kinds[n] === SAME || kinds[n] === MOVED;
  for (let n = 0; n < kinds.length;) {
    if (!still(n)) { n++; continue; }
    let end = n;
    while (end < kinds.length && still(end)) end++;
    const from = n === 0 ? 0 : n + keep, to = end === kinds.length ? end : end - keep;
    if (!(from === 0 && to === kinds.length)) {
      let begin = from;
      for (const cut of [...heads.filter((h) => h >= from && h < to).sort((a, b) => a - b), to]) {
        if (cut - begin >= LEAST) folds.push({ from: begin, to: cut });
        begin = cut + 1;
      }
    }
    n = end;
  }
  return folds;
}

// ---- what somebody has read before ----

const LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
/** Four letters for a changed line, from which nobody gets it back. */
function markOf(kind, text) {
  let n = 0x811c9dc5 ^ kind;
  for (let k = 0; k < text.length; k++) n = Math.imul(n ^ text.charCodeAt(k), 0x01000193);
  n ^= n >>> 15;
  return LETTERS[n & 63] + LETTERS[(n >> 6) & 63] + LETTERS[(n >> 12) & 63] + LETTERS[(n >> 18) & 63];
}
const isChange = (kind) => kind === GONE || kind === NEW;
/** The marks of the changed lines, or of those that `which` picks, one after the other. */
export const marksOf = ({ kind, text }, which = () => true) => kind.map((k, n) => (isChange(k) && which(n) ? markOf(k, text[n]) : "")).join("");
/** The rows of a change that are in none of these lists of marks. Compared in their order: a bracket is everywhere. */
export function unread({ kind, text }, lists, tools) {
  const at = kind.flatMap((k, n) => (isChange(k) ? [n] : []));
  const now = at.map((n) => markOf(kind[n], text[n]));
  let left = new Set(at);
  for (const list of lists) {
    const fresh = new Set();
    for (const { fromB, toB } of lineDiff(list.match(/.{4}/g) ?? [], now, tools, 200)) for (let n = fromB; n < toB; n++) if (left.has(at[n])) fresh.add(at[n]);
    left = fresh;
  }
  return left;
}

// ---- long lines ----

/** Data: a long piece without a space, or the numbers of a drawing. */
const DATA = /\S{200,}|[\dMmLlHhVvCcSsQqTtAaZzEe.,+-][\dMmLlHhVvCcSsQqTtAaZzEe\s.,+-]{199,}/g;
/** The parts of a line that are left out at first: [[from, to]]. `mark`: where its first change is, which stays in sight. */
export function cutsOf(text, mark = 0, most = 1500, piece = 120) {
  if (text.length <= 200) return [];
  const cuts = [];
  for (const { 0: { length }, index } of text.matchAll(DATA)) {
    const end = index + length;
    const from = mark > index + piece - 20 && mark < end ? mark - 40 : index;
    for (const [a, b] of [[index, from], [from + piece, end]]) if (b - a >= 60) cuts.push([a, b]);
  }
  const hidden = cuts.reduce((n, [a, b]) => n + b - a, 0);
  if (text.length - hidden <= most + 200) return cuts;
  let begin = Math.max(0, Math.min(mark - 200, text.length - most));
  if (begin < 100) begin = 0;
  const out = begin ? [[0, begin]] : [];
  let at = begin, room = most;
  for (const [a, b] of [...cuts, [text.length, text.length]]) {
    if (b <= at) continue;
    const from = Math.max(a, at);
    if (from - at >= room) { out.push([at + room, text.length]); break; }
    room -= from - at;
    if (b > from) out.push([from, b]);
    at = b;
  }
  return out;
}

// ---- indentation ----

/** How many columns one step to the right is in this file. */
export function stepOf(lines) {
  const seen = new Map();
  let last = 0;
  for (const l of lines.slice(0, 3000)) {
    if (!l.trim() || /^\s*\*/.test(l)) continue;
    const now = columns(l);
    const step = Math.abs(now - last);
    if (step > 1 && step <= 8) seen.set(step, (seen.get(step) ?? 0) + 1);
    last = now;
  }
  return [...seen].sort((x, y) => y[1] - x[1])[0]?.[0] ?? 4;
}
/** A tab counts as four. */
export function columns(line) {
  let n = 0;
  for (const c of line) { if (c === "\t") n += 4 - (n % 4); else if (c === " " || c === "\u00a0") n++; else break; }
  return n;
}
/** The room an indentation gets, in letters: a step takes one and a half, and half of that once it gets deep. */
export function squeeze(cols, step) {
  const steps = cols / step;
  return Math.min(steps <= 6 ? steps * 1.5 : 9 + (steps - 6) * 0.75, 14);
}

// ---- names in the code ----

const NOT_NAMES = new Set("let const var if else for while switch catch return function await new throw typeof do try with super this match loop unless elif until case in of and or not using lock foreach sizeof defer select go assert print expect".split(" "));
const BEFORE = String.raw`(?:(?:export|default|declare|public|private|protected|internal|static|final|abstract|async|override|open|sealed|partial|data|readonly|virtual|inline|suspend|extern(?:\s+"[^"]*")?|unsafe|pub(?:\([^)]*\))?|const(?=\s+(?:fn|unsafe|async))|@\w+(?:\([^)]*\))?)\s+)*`;
const NAMED = new RegExp(String.raw`^\s*${BEFORE}(class|interface|enum(?:\s+class)?|struct|trait|mod|module|namespace|function\s*\*?|fn|func|fun|def|object|protocol|extension|actor|type|record|union|macro_rules!)\s*(?:\([^)]*\)\s*|<[^>]*>\s*|(?<=[\s*!]))([\w$.]+)`);
const IMPL = /^\s*(?:unsafe\s+)?impl\b(?:<.*?>(?=\s))?\s*(?:.*?\bfor\s+)?([\w:]+)/;
const ARROW = /^\s*(?:export\s+)?(?:default\s+)?(?:const|let|var)\s+([\w$]+)[^=]*=\s*(?:(?:async\s*)?(?:\([^)]*\)?[^=]*(?:=>|$)|[\w$]+\s*=>|function\b)|(?:React\.)?(?:useCallback|memo|forwardRef|\w*[Hh]andler)\b.*\()/;
const METHOD = new RegExp(String.raw`^\s+(${BEFORE}(?:get\s+|set\s+)?)(?:\*\s*)?(#?[\w$]+)\s*(?:<[^>]*>)?\s*\((?:.*\{\s*|[^)]*)$`);
const TYPED = /^\s*(?!return\b|else\b|new\b|throw\b|await\b|typedef\b)(?:[\w:<>[\],.&*?~@]+\s+)+[&*]*(~?[\w:]+)\s*\((?:[^;]*\)[^;=]*\{?|[^;)]*)\s*$/;
const CASE = /^\s*(describe|test|it|suite)(?:\.\w+)*\s*\(\s*(["'`])(.+?)\2/;
const KINDS = { fn: "function", func: "function", fun: "function", def: "function", mod: "module", "macro_rules!": "macro" };

const endingOf = (path) => { const n = nameOf(path).toLowerCase(); return n.startsWith("dockerfile") ? "dockerfile" : n.split(".").pop(); };
const FAMILIES = {
  marks: ["md", "mdx", "markdown"], style: ["css", "scss", "sass", "less"], toml: ["toml", "ini", "cfg"], json: ["json", "jsonc", "json5"], yaml: ["yml", "yaml"], shell: ["sh", "bash", "zsh"], sql: ["sql"],
  indented: ["py", "pyi", "rb", "rake"], said: ["rs", "go", "kt", "kts", "swift", "scala", "zig", "php"], typed: ["java", "cs", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "dart", "m", "mm"], none: ["txt", "lock", "csv", "log", "svg", "html", "xml", "dockerfile"],
};
const familyOf = (path) => Object.keys(FAMILIES).find((f) => FAMILIES[f].includes(endingOf(path))) ?? "code";

/** Longer ones are data. Some of the patterns take far more time for each letter more, and there are thousands of lines. */
const LONGEST = 300;
/** What a line begins, if anything: { kind, name }. */
function begins(line, family) {
  if (line.length > LONGEST) return null;
  let m;
  const is = (kind, name) => ({ kind, name });
  if (family === "none") return null;
  if (family === "marks") return (m = /^(#{1,6})\s+(.+?)\s*#*$/.exec(line)) && { ...is("part", m[2]), level: m[1].length };
  if (family === "style") return (m = /^\s*([^\s{}/*][^{};]*?)\s*\{/.exec(line)) && is("rule", m[1]);
  if (family === "toml") return (m = /^\s*\[+([^\]]+)\]/.exec(line)) && m[1].trim() && is("part", m[1].trim());
  if (family === "json") return (m = /^\s*"([^"]+)"\s*:\s*[[{]\s*$/.exec(line)) && is("part", m[1]);
  if (family === "yaml") return (m = /^\s*(?:-\s+)?([\w./-]+):\s*(?:[|>][-+]?)?\s*$/.exec(line)) && is("part", m[1]);
  if (family === "shell") return (m = /^\s*(?:function\s+)?([\w-]+)\s*\(\)\s*[{(]?/.exec(line)) && is("function", m[1]);
  if (family === "sql") return (m = /^\s*create\s+(?:or\s+replace\s+)?(?:unique\s+|temp(?:orary)?\s+|materialized\s+)*(table|view|function|index|type|trigger|procedure)\s+(?:if\s+not\s+exists\s+)?([\w."]+)/i.exec(line)) && is(m[1].toLowerCase(), m[2]);
  if (family !== "said" && (m = CASE.exec(line))) return is(m[1] === "describe" || m[1] === "suite" ? "tests" : "test", `"${m[3]}"`);
  if ((m = NAMED.exec(line)) && !NOT_NAMES.has(m[2])) { const word = m[1].replace(/[\s*]+$/, "").split(/\s/)[0]; return is(KINDS[word] ?? word, m[2]); }
  if (family === "indented") return null;
  if ((m = IMPL.exec(line))) return is("impl", m[1]);
  // Where a word always says that a function begins, a name with a bracket is only a call.
  if (family === "said") return null;
  if ((m = ARROW.exec(line))) return is("function", m[1]);
  if ((m = METHOD.exec(line)) && !NOT_NAMES.has(m[2]) && (m[1].trim() || (/\{\s*$/.test(line) && !/=>/.test(line)))) return is("function", m[2]);
  if (family === "typed" && (m = TYPED.exec(line)) && !NOT_NAMES.has(m[1])) return is("function", m[1]);
  return null;
}

/** The functions, classes and parts of a file, with the lines they reach over: [{ kind, name, line, end, depth }], from 1. */
export function outlineOf(lines, path) {
  const family = familyOf(path);
  const found = [], open = [];
  let fenced = false;
  lines.forEach((text, n) => {
    if (!text.trim() || text.length > LONGEST) return;
    if (family === "marks" && /^\s*(```|~~~)/.test(text)) fenced = !fenced;
    const it = fenced ? null : begins(text, family);
    const at = family === "marks" ? it?.level ?? 99 : family === "toml" ? (it ? 0 : 99) : columns(text);
    // Directives and labels stand at the left without ending what they are in.
    const loose = (family === "typed" && /^\s*#/.test(text)) || (at === 0 && ["code", "said"].includes(family) && /^#(?!\[)/.test(text));
    while (open.length && !loose && at <= open.at(-1).at) {
      const last = open.at(-1);
      const more = at === last.at && !it && /^\s*[)\]{>]|^\s*(where|extends|implements|with|throws)\b/.test(text) && !/^\s*[)\]]+;?,?$/.test(text);
      if (more) break;
      last.end = at === last.at && !it && /^\s*(?:[})\]]|end\b)/.test(text) ? n + 1 : last.lastSeen;
      open.pop();
    }
    for (const o of open) o.lastSeen = n + 1;
    if (it) {
      const item = { ...it, at, line: n + 1, end: n + 1, lastSeen: n + 1, depth: open.length };
      found.push(item);
      open.push(item);
    }
  });
  for (const o of open) o.end = o.lastSeen;
  return found.map(({ kind, name, line, end, depth }) => ({ kind, name, line, end, depth }));
}
/** What a line is inside of, the outermost first. */
export const around = (outline, line) => outline.filter((o) => o.line <= line && line <= o.end && o.end > o.line);
export const called = (o) => (o.kind === "part" || o.kind === "rule" ? o.name : `${o.kind} ${o.name}`);

const WORD = /[\p{L}\p{N}_$]/u;
/** The word at a place in a line, or null. */
export function wordAt(text, column) {
  let from = column, to = column;
  while (from > 0 && WORD.test(text[from - 1])) from--;
  while (to < text.length && WORD.test(text[to])) to++;
  const word = text.slice(from, to);
  return /[\p{L}_$]/u.test(word) ? { word, from, to } : null;
}

const plain = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
/** Does this line look like the place where the word is made? */
export function defines(text, word, path = "") {
  if (text.length > LONGEST) return false;
  const w = `(?<![\\w$])${plain(word)}(?![\\w$])`;
  const it = begins(text, familyOf(path) === "none" ? "code" : familyOf(path));
  if (it && it.name.split(/[.:]+/).pop() === word) return true;
  if (/^\s*(import|from|use|export\s*[*{]|#include|require)\b/.test(text)) return false;
  return new RegExp(`^\\s*${BEFORE}(?:const|let|var|val|static|type|typedef|define|#define)\\s+(?:mut\\s+)?${w}`).test(text)
    || new RegExp(`^\\s*(?:const|let|var)\\s*[{[][^=]*${w}[^=]*[}\\]]\\s*=`).test(text)
    || new RegExp(`^${w}\\s*(?::[^=]+)?=(?!=)`).test(text)
    || (/^(css|scss|less)$/.test(endingOf(path)) && new RegExp(`^\\s*[.#]?${w}[^;]*\\{`).test(text));
}

// ---- finding a file ----

const lower = new WeakMap();
/** The best files for a few typed letters: [{ path, at: [places of the letters] }]. */
export function fuzzy(typed, paths, most = 60) {
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return paths.slice(0, most).map((path) => ({ path, at: [] }));
  if (!lower.has(paths)) lower.set(paths, paths.map((p) => p.toLowerCase()));
  const small = lower.get(paths);
  const hits = [];
  for (let n = 0; n < small.length; n++) {
    let score = 0;
    const at = [];
    for (const w of words) {
      const s = fits(w, small[n], paths[n], at);
      if (s < 0) { score = -1; break; }
      score += s;
    }
    if (score >= 0) hits.push({ path: paths[n], at, score: score - small[n].length / 10 });
  }
  return hits.sort((a, b) => b.score - a.score || a.path.localeCompare(b.path)).slice(0, most).map(({ path, at }) => ({ path, at: at.sort((x, y) => x - y) }));
}
const starts = (path, n) => n === 0 || /[/._\- ]/.test(path[n - 1]) || (/[A-Z]/.test(path[n]) && !/[A-Z]/.test(path[n - 1]));
function fits(word, small, path, at) {
  const name = small.lastIndexOf("/") + 1;
  let whole = small.indexOf(word, name);
  if (whole < 0) whole = small.indexOf(word);
  if (whole >= 0) {
    for (let k = 0; k < word.length; k++) at.push(whole + k);
    return (whole >= name ? 200 : 100) + (starts(path, whole) ? 40 : 0) + (whole === name && small.length === name + word.length ? 60 : 0);
  }
  // The letters in their order, in the name if they are there. The beginnings of words count more.
  for (const from of name ? [name, 0] : [0]) {
    const found = [];
    let n = from, score = from ? 60 : 0;
    for (const letter of word) {
      let next = small.indexOf(letter, n);
      if (next < 0) break;
      if (next !== n || !found.length) for (let k = next; k >= 0; k = small.indexOf(letter, k + 1)) if (starts(path, k)) { if (canEnd(small, k + 1, word, found.length + 1)) next = k; break; }
      score += (next === n && found.length ? 6 : 0) + (starts(path, next) ? 8 : 0) - Math.min(next - n, 10) / 3;
      found.push(next);
      n = next + 1;
    }
    if (found.length === word.length) { at.push(...found); return Math.max(score, 0); }
  }
  return -1;
}
function canEnd(small, n, word, k) {
  for (; k < word.length; k++) { n = small.indexOf(word[k], n) + 1; if (!n) return false; }
  return true;
}

// ---- what is remembered about a place: read files, drafts, where the reader was ----

const PREFIX = "code of ";
/** Kept on this device, by computer, project and place. It holds no code besides the lines a comment is about. */
export function memory(storage, computer, project, place) {
  const key = PREFIX + JSON.stringify([computer, project, place]);
  let all;
  try { all = JSON.parse(storage.getItem(key)); } catch { /* broken: begin again */ }
  all = { read: {}, lines: {}, notes: [], note: "", last: null, copied: null, left: null, begun: 0, ...all };
  /** Somebody did something here, instead of only looking. */
  const busy = () => { all.begun = Date.now(); save(); };
  const save = () => {
    all.at = Date.now();
    const put = () => storage.setItem(key, JSON.stringify(all));
    try { put(); } catch { forget(storage, key, 5); try { put(); } catch { /* full of other things */ } }
  };
  return {
    /** "new", "read", or "again" when it changed since it was read. */
    state: (of, f) => { const seen = all.read[f.path] ?? {}; return Object.values(seen).includes(f.stamp) ? "read" : seen[of] ? "again" : "new"; },
    /** The same change counts as read also after it was committed: its stamp stays. `lines`: the marks of what was read.
     *  Returns what takes it back. */
    read: (of, f, yes = true, lines = "") => {
      const before = JSON.stringify([all.read[f.path], all.lines[f.path]]);
      const seen = (all.read[f.path] ??= {});
      if (yes) seen[of] = f.stamp; else for (const k in seen) if (k === of || seen[k] === f.stamp) delete seen[k];
      // A commit stays what it is. And what is huge would push everything else out of the storage.
      if (!yes) delete all.lines[f.path];
      else if (["work", "branch"].includes(of)) (all.lines[f.path] ??= {})[of] = lines.length > 12000 ? "" : lines;
      busy();
      return () => { [all.read[f.path], all.lines[f.path]] = JSON.parse(before).map((x) => x ?? undefined); save(); };
    },
    /** The marks of what was read in a file, to tell what is new in it. */
    seen: (path) => Object.values(all.lines[path] ?? {}).filter(Boolean),
    /** Those that were not sent yet, or all of them. */
    notes: (sent = false) => all.notes.filter((n) => sent || !n.sent),
    write: (note) => {
      const old = all.notes.find((n) => n.id === note.id);
      if (old) Object.assign(old, note);
      else all.notes.push({ ...note, id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}` });
      busy();
      return old ?? all.notes.at(-1);
    },
    erase: (gone) => { all.notes = all.notes.filter((n) => n.id !== gone); save(); },
    /** They stay to be seen for a while, but aren't sent again. What was only copied can be copied once more. */
    sent: (ids, of = null) => { for (const n of all.notes) if (ids.includes(n.id)) Object.assign(n, { sent: Date.now(), copied: Boolean(of) }); all.copied = of && { of, ids, note: all.note, at: Date.now() }; all.note = ""; all.notes = [...all.notes.filter((n) => !n.sent), ...all.notes.filter((n) => n.sent).slice(-60)]; save(); },
    get note() { return all.note; },
    set note(text) { all.note = text; busy(); },
    get last() { return all.last; },
    set last(where) { all.last = where; busy(); },
    /** The review that was copied last: { of, note, notes }. */
    get copied() { return all.copied && { ...all.copied, notes: all.notes.filter((n) => all.copied.ids.includes(n.id)) }; },
    /** How many files of the review were left when somebody last looked, and what it was about. */
    get left() { return all.left; },
    set left(left) { if (JSON.stringify(left) !== JSON.stringify(all.left)) { all.left = left; save(); } },
    get begun() { return all.begun; },
  };
}
/** The reviews that somebody began and didn't end: comments that wait, or files left in a place that still has changes.
 *  The one touched last comes first: [{ place, notes, left, of }]. After a week without comments it was given up. */
export function begunIn(places, storage, computer, project, now = Date.now()) {
  return places.flatMap((place) => {
    if (!storage.getItem(PREFIX + JSON.stringify([computer, project, place.id]))) return [];
    const mem = memory(storage, computer, project, place.id);
    const waiting = mem.notes(), { of, n } = mem.left ?? {};
    const left = n > 0 && now - mem.begun < 7 * 864e5 && (place.changed !== 0 || place.ahead > 0) ? n : 0; // Not counted yet is not nothing.
    return waiting.length || left || mem.note.trim() ? [{ place, notes: waiting.length, left, of: waiting.at(-1)?.of ?? of, at: mem.begun }] : [];
  }).sort((a, b) => b.at - a.at);
}
/** Forgets what is known about places nobody opened for long, except where a draft waits. */
export function forget(storage, except = "", keep = 40) {
  const known = [];
  for (let n = 0; n < storage.length; n++) {
    const key = storage.key(n);
    if (!key.startsWith(PREFIX) || key === except) continue;
    let all = {};
    try { all = JSON.parse(storage.getItem(key)) ?? {}; } catch { /* broken */ }
    if (!(all.notes ?? []).some((x) => !x.sent)) known.push([key, all.at ?? 0]);
  }
  for (const [key] of known.sort((a, b) => b[1] - a[1]).slice(keep)) storage.removeItem(key);
}
