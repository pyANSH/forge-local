// What the code pages on the phone work out without a browser: node --test tests/code-page.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

// As text, because Node can't know from the folder that the page's files are modules.
const load = (name) => import(`data:text/javascript;base64,${readFileSync(new URL(`../app/ui/${name}`, import.meta.url)).toString("base64")}`);
const P = await load("code-parts.js");
const tools = await load("vendor/codemirror.js");
const file = (path, more = {}) => ({ path, old_path: null, kind: "changed", plus: 10, minus: 0, group: "code", binary: false, secret: false, stamp: "a", ...more });
const store = (most = Infinity) => {
  const all = new Map();
  return { get length() { return all.size; }, key: (n) => [...all.keys()][n], getItem: (k) => all.get(k) ?? null, removeItem: (k) => all.delete(k), setItem: (k, v) => { if (all.size >= most && !all.has(k)) throw new Error("full"); all.set(k, v); } };
};

test("code comes first, then tests, settings and docs, and what tools made last", () => {
  const files = [file("package-lock.json", { group: "generated", plus: 900 }), file("README.md", { group: "docs" }), file("tests/a.test.ts", { group: "test" }), file("config/a.json", { group: "config" }), file("src/b/small.ts", { plus: 1 }), file("src/a/big.ts", { plus: 90 }), file("src/b/more.ts", { plus: 5 }), file("logo.png", { binary: true, plus: null, minus: null }), file("src/a/gone.ts", { kind: "deleted", plus: 0, minus: 500 })];
  assert.deepEqual(P.inOrder(files).map((f) => f.path), ["src/a/big.ts", "src/b/more.ts", "src/b/small.ts", "src/a/gone.ts", "logo.png", "tests/a.test.ts", "config/a.json", "README.md", "package-lock.json"]);
  // What the rest stands on is read before it. A group nobody knows counts as code.
  assert.deepEqual(P.inOrder([file("src/page.ts", { plus: 99 }), file("db/schema.sql", { plus: 3 }), file("x", { group: "new" })]).map((f) => f.path)[0], "db/schema.sql");
});

test("the reading time leaves out what nobody reads", () => {
  assert.equal(P.minutesFor([file("a.lock", { group: "generated", plus: 9000 }), file("a.png", { binary: true }), file(".env", { secret: true })]), 0);
  const hour = P.minutesFor([file("a.ts", { plus: 1500 })]);
  assert.ok(hour > 40 && hour < 70, `${hour}`);
  assert.equal(P.minutesFor([file("a.ts", { plus: 1500 })]), P.minutesFor([file("a.ts", { plus: 90000 })]));
  assert.deepEqual([0.2, 4.4, 23, 58, 130].map(P.timeWords), ["about a minute", "about 4 minutes", "about 25 minutes", "about an hour", "about 2 hours"]);
  assert.deepEqual([10, 300, 9000, 200000].map((s) => P.ago(1e6 - s, 1e6)), ["just now", "5 min ago", "3 h ago", "2 days ago"]);
});

test("a few letters find a file, fast enough to type", () => {
  const paths = ["src/cart/cart.ts", "src/cart/discounts.ts", "src/pages/Checkout.tsx", "tests/cart.test.ts", ...Array.from({ length: 20000 }, (_, n) => `packages/zone${n % 50}/lib/thing-${n}.ts`)];
  const first = (typed) => P.fuzzy(typed, paths)[0]?.path;
  assert.equal(first("cart.ts"), "src/cart/cart.ts");
  assert.equal(first("chkout"), "src/pages/Checkout.tsx");
  assert.equal(first("cart test"), "tests/cart.test.ts");
  assert.equal(first("thing-19999"), "packages/zone49/lib/thing-19999.ts");
  assert.equal(first("qqqq"), undefined);
  const [hit] = P.fuzzy("disc", paths);
  assert.equal(hit.at.map((n) => hit.path[n]).join(""), "disc");
  const began = performance.now();
  for (const typed of ["t", "th", "thi", "thin", "tlg9"]) P.fuzzy(typed, paths);
  assert.ok(performance.now() - began < 2000, "five letters in two seconds, also on a slow machine");
});

test("indentation is squeezed, and never fills the screen", () => {
  assert.equal(P.stepOf(["a {", "    b {", "        c", "    }", "}"]), 4);
  assert.equal(P.stepOf(["a {", "  b {", "    c", "  }", "}"]), 2);
  assert.equal(P.stepOf(["a", "b"]), 4);
  assert.equal(P.columns("\t\tx"), 8);
  assert.equal(P.columns("  \tx"), 4);
  assert.equal(P.squeeze(4, 4), 1.5);
  assert.equal(P.squeeze(P.columns("    x"), 2), 3);
  const widths = [0, 4, 8, 16, 32, 64, 400].map((n) => P.squeeze(n, 4));
  assert.deepEqual(widths, [...widths].sort((a, b) => a - b));
  assert.ok(widths.at(-1) <= 14);
});

const rows = (before, after) => {
  const { rows, marks } = P.compare(before, after, tools);
  return { said: rows.text.map((l, n) => " -+~"[rows.kind[n]] + l), marks: [...marks].map(([n, all]) => all.map(([a, b]) => rows.text[n].slice(a, b))), rows };
};
test("a change is what is gone, then what is new, with its words marked", () => {
  const { said, marks, rows: r } = rows("a\nconst price = 5000;\nb\n", "a\nconst price = 4500;\nb\n");
  assert.deepEqual(said, [" a", "-const price = 5000;", "+const price = 4500;", " b"]);
  assert.deepEqual(marks, [["5000"], ["4500"]]);
  assert.deepEqual([r.old, r.new], [[1, 2, 0, 3], [1, 0, 2, 3]]);
  assert.deepEqual(rows("a\r\nb\r\n", "a\nb\n").said, [" a", " b"], "the ends of lines are no change");
  assert.deepEqual(rows("if (x) {\n  first();\n}\n", "try {\n  if (x) {\n    first();\n  }\n}\n").said.filter((l) => l.startsWith("~")), ["~  if (x) {", "~    first();"], "a line that only moved sideways says so");
  // A new function begins at its own line, not at the bracket of the one before it.
  assert.deepEqual(rows("f() {\n  a;\n}\n\nh() {\n  c;\n}\n", "f() {\n  a;\n}\n\ng() {\n  b;\n}\n\nh() {\n  c;\n}\n").said.filter((l) => l[0] === "+"), ["+g() {", "+  b;", "+}", "+"]);
});

test("both texts come back out of the rows, whatever they are", () => {
  let seed = 7;
  const some = (n) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % n; };
  for (let round = 0; round < 300; round++) {
    const a = Array.from({ length: some(40) }, () => " ".repeat(some(3) * 2) + "abcdef"[some(6)]);
    const b = a.flatMap((l) => [[l], [], [l, "x" + some(4)], [`  ${l}`]][Math.min(some(9), 3)]);
    const { rows: r } = P.compare(a.join("\n"), b.join("\n"), tools);
    const side = (numbers) => numbers.filter(Boolean);
    assert.deepEqual(side(r.old), side(r.old).map((_, n) => n + 1));
    assert.deepEqual(r.text.filter((_, n) => r.new[n]), P.linesOf(b.join("\n")));
    assert.deepEqual(r.text.filter((_, n) => r.kind[n] === P.GONE || r.kind[n] === P.SAME), P.linesOf(a.join("\n")).filter((_, n) => r.kind[r.old.indexOf(n + 1)] !== P.MOVED));
    // Every row is in a fold, or on screen. No fold hides a change.
    for (const f of P.foldsOf(r.kind)) for (let n = f.from; n < f.to; n++) assert.ok(r.kind[n] === P.SAME || r.kind[n] === P.MOVED);
    assert.equal(P.stopsOf(r.kind).length > 0, r.kind.some((k) => k === P.GONE || k === P.NEW));
  }
});

test("a reader is told which function a line is in", () => {
  const at = (path, text, line) => P.around(P.outlineOf(P.linesOf(text), path), line).map(P.called);
  const ts = "export class Cart {\n  private lines = [];\n\n  async load(id: string): Promise<void> {\n    if (id) {\n      go();\n    }\n  }\n}\n\nexport const sum = (a: number) => {\n  return a;\n};\n\nother();\n";
  assert.deepEqual(at("a.ts", ts, 6), ["class Cart", "function load"]);
  assert.deepEqual(at("a.ts", ts, 2), ["class Cart"]);
  assert.deepEqual(at("a.ts", ts, 12), ["function sum"]);
  assert.deepEqual(at("a.ts", ts, 15), []);
  assert.deepEqual(at("a.rs", "impl<T> Show for Stock<T> {\n    pub fn take(\n        &self,\n    ) -> u32 {\n        1\n    }\n}\n", 5), ["impl Stock", "function take"]);
  // A call with brackets over several lines begins nothing where functions have a word of their own.
  const calls = "fn a() {\n    let (x, y): (u8, u8) = match z {\n        _ => each(plan.iter(), |(n, m)| {\n            1\n        }),\n    };\n    Ok(match n {\n        _ => 1,\n    })\n}\n";
  assert.deepEqual(P.outlineOf(P.linesOf(calls), "a.rs").map((o) => o.name), ["a"]);
  assert.equal(P.defines("    once(store, |error| {", "once", "run.rs"), false);
  assert.equal(P.defines("pub fn once(store: &Store) {", "once", "run.rs"), true);
  assert.deepEqual(at("a.py", "class A:\n    def run(self):\n        return 1\n\nx = 2\n", 3), ["class A", "function run"]);
  assert.deepEqual(at("a.go", "func (s *Server) Run() error {\n\treturn nil\n}\n", 2), ["function Run"]);
  assert.deepEqual(at("a.md", "# One\ntext\n## Two\nmore\n", 4), ["One", "Two"]);
  const makes = [["export function load(id) {", "load"], ["const load = 1;", "load"], ["pub fn load() {", "load"], ["  load: string;", "nothing"], ["class Cart {", "Cart"]];
  assert.deepEqual(makes.map(([l, w]) => P.defines(l, w, "a.ts")), [true, true, true, false, true]);
  assert.deepEqual(["import { load } from './a';", "  await load(1);", "return load;"].map((l) => P.defines(l, "load", "a.ts")), [false, false, false]);
  assert.deepEqual([P.wordAt("a.getName()", 4)?.word, P.wordAt("a  b", 2), P.wordAt("x = 42", 5)], ["getName", null, null]);
});

test("only long quiet parts are folded, and the function a change is in stays in sight", () => {
  const { SAME: s, NEW: n } = P;
  const kinds = (quiet) => [n, ...Array(quiet).fill(s), n];
  assert.deepEqual(P.foldsOf(kinds(15)), [], "9 hidden lines aren't worth a bar");
  assert.deepEqual(P.foldsOf(kinds(16)), [{ from: 4, to: 14 }]);
  assert.deepEqual(P.foldsOf(kinds(40), [20]), [{ from: 4, to: 20 }, { from: 21, to: 38 }]);
  assert.deepEqual(P.foldsOf(kinds(40), [36]), [{ from: 4, to: 36 }]);
  assert.deepEqual(P.foldsOf(Array(50).fill(s)), []);
});

test("data without spaces is cut early, a long sentence late, and the change stays in sight", () => {
  const data = `x = "${"abcdef0123456789".repeat(100)}";`;
  const shown = (text, mark) => { let at = 0, out = ""; for (const [a, b] of P.cutsOf(text, mark)) { assert.ok(a >= at && b > a && b <= text.length); out += text.slice(at, a); at = b; } return out + text.slice(at); };
  assert.ok(shown(data).length < 200, `${shown(data).length}`);
  assert.ok(shown(`<path d="${"M10 3.5 L5 8 ".repeat(200)}"/>`).length < 300);
  assert.deepEqual(P.cutsOf("some words ".repeat(100)), []);
  const words = "some words ".repeat(1000);
  assert.equal(shown(words).length, 1500);
  assert.ok(shown(`${"many words ".repeat(500)}HERE${" and more".repeat(500)}`, 5500).includes("HERE"));
  assert.ok(shown(`${"a".repeat(900)}HERE${"b".repeat(900)}`, 900).includes("HERE"));
});

test("when a file changes again, only what is new counts as unread", () => {
  const before = "a\nb\nc\n", first = "a\nB\nc\nnew()\n}\n", then = "a\nB\nc\nnew()\n}\nmore()\n}\n";
  const one = P.compare(before, first, tools).rows, two = P.compare(before, then, tools).rows;
  const marks = P.marksOf(one);
  assert.equal(marks.length, 4 * one.kind.filter((k) => k === P.NEW || k === P.GONE).length);
  assert.ok(!marks.includes("new"), "marks, not text");
  assert.equal(P.unread(one, [marks], tools).size, 0);
  const fresh = [...P.unread(two, [marks], tools)];
  assert.equal(fresh.length, 2);
  assert.ok(fresh.some((n) => two.text[n] === "more()"));
  assert.equal(P.unread(two, [], tools).size, two.kind.filter((k) => k === P.NEW || k === P.GONE).length);
  // Read in two halves is read.
  assert.equal(P.unread(one, [P.marksOf(one, (n) => n < 3), P.marksOf(one, (n) => n >= 3)], tools).size, 0);
  const mem = P.memory(store(), "k", "shop", "p");
  const undo = mem.read("work", file("a.ts"), true, marks);
  assert.deepEqual(mem.seen("a.ts"), [marks]);
  undo();
  assert.deepEqual([mem.seen("a.ts"), mem.state("work", file("a.ts"))], [[], "new"]);
  mem.read("work", file("a.ts"), true, "x".repeat(20000));
  assert.deepEqual(mem.seen("a.ts"), [], "huge ones aren't kept");
});

test("a review that was begun comes before the newest place", () => {
  const kept = store(), day = 864e5;
  const places = [{ id: "new", changed: 1 }, { id: "begun", changed: 12 }, { id: "slow", changed: null }, { id: "done", changed: 3 }, { id: "clean", changed: 0, ahead: 0 }];
  assert.deepEqual(P.begunIn(places, kept, "k", "shop"), []);
  assert.equal(kept.length, 0, "looking leaves nothing behind");
  for (const [id, n] of [["begun", 9], ["slow", 2], ["done", 0], ["clean", 4]]) { const m = P.memory(kept, "k", "shop", id); m.read("work", file("a.ts")); m.left = { of: "work", n }; }
  const found = (now) => P.begunIn(places, kept, "k", "shop", now).map((b) => [b.place.id, b.left, b.notes]).sort();
  assert.deepEqual(found(), [["begun", 9, 0], ["slow", 2, 0]]);
  P.memory(kept, "k", "shop", "clean").write({ of: "work", text: "Wait" });
  assert.deepEqual(found(Date.now() + 8 * day), [["clean", 0, 1]], "after a week only comments count");
});

test("a copied review can be copied again, a sent one can't", () => {
  const mem = P.memory(store(), "k", "shop", "p");
  const { id } = mem.write({ of: "work", path: "a.ts", line: 3, to: 7, text: "Why?" });
  mem.note = "All in all";
  mem.sent([id], "work");
  assert.deepEqual([mem.notes().length, mem.copied.note, mem.copied.notes[0].text, mem.copied.notes[0].copied], [0, "All in all", "Why?", true]);
  mem.sent([mem.write({ of: "work", text: "More" }).id]);
  assert.equal(mem.copied, null);
  assert.deepEqual([{ line: 3 }, { line: 3, to: 7 }].map(P.lineWords), ["line 3", "lines 3 to 7"]);
  assert.equal(P.flowing("One line\ngoes on.\n\n- a\n- b"), "One line goes on.\n\n- a\n- b");
});

test("no line of a file holds up the page", () => {
  const nasty = [`[${" ".repeat(998)}`, `[${" ".repeat(290)}`, "a ".repeat(145), `const x${" ".repeat(280)}`, `  get ${"a".repeat(280)}`, "x<".repeat(145), "(".repeat(290), "M1 ".repeat(400)];
  const began = performance.now();
  for (const path of ["a.toml", "a.ini", "a.java", "a.ts", "a.rs", "a.py", "a.css", "a.sql", "a.md"]) { P.outlineOf(Array.from({ length: 600 }, (_, n) => nasty[n % nasty.length]), path); for (const l of nasty) P.defines(l, "x", path); }
  for (const l of nasty) P.cutsOf(l.repeat(20));
  assert.ok(performance.now() - began < 3000, `${performance.now() - began}`);
  assert.deepEqual(P.outlineOf(["[ one ]", "a = 1", "[[two]]", "b = 2"], "a.toml").map((o) => o.name), ["one", "two"]);
});

test("read files come back when they change, and drafts stay over a restart", () => {
  const kept = store();
  const open = () => P.memory(kept, "k1", "shop", "p1");
  let mem = open();
  const a = file("a.ts", { stamp: "1" });
  assert.equal(mem.state("work", a), "new");
  mem.read("work", a);
  mem = open();
  assert.equal(mem.state("work", a), "read");
  assert.equal(mem.state("work", { ...a, stamp: "2" }), "again");
  assert.equal(mem.state("branch", a), "read", "the same change was read, wherever it is shown");
  assert.equal(mem.state("branch", { ...a, stamp: "2" }), "new");
  mem.read("branch", a);
  mem.read("work", a, false);
  assert.equal(open().state("branch", a), "new");

  const note = mem.write({ of: "work", path: "a.ts", line: 3, side: "new", quote: "x", text: "Why?" });
  mem.write({ ...note, text: "Why so?" });
  mem.note = "All in all";
  mem.last = { of: "work", path: "a.ts", line: 3, side: "new" };
  mem = open();
  assert.deepEqual([mem.notes().map((n) => n.text), mem.note, mem.last.line], [["Why so?"], "All in all", 3]);
  mem.sent([note.id]);
  assert.deepEqual([open().notes().length, open().notes(true).length, open().note], [0, 1, ""]);
  mem.erase(note.id);
  assert.equal(open().notes(true).length, 0);
  assert.equal(P.memory(kept, "k2", "shop", "p1").state("work", a), "new", "another computer is another place");
});

test("a full or broken storage loses old places, never a draft", () => {
  const kept = store(12);
  const place = (n) => P.memory(kept, "k", "shop", `p${n}`);
  place(0).write({ text: "Don't lose me" });
  for (let n = 1; n < 40; n++) place(n).read("work", file("a.ts"));
  assert.equal(place(0).notes().length, 1);
  assert.equal(place(39).state("work", file("a.ts")), "read");
  kept.setItem('code of ["k","shop","p39"]', "{broken");
  assert.equal(place(39).state("work", file("a.ts")), "new");
});
