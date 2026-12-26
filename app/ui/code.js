// "Review code": what an agent changed on the computer, read on a phone. It has a layer of its own above the page, so
// nothing that is redrawn there disturbs a reader. Text from the computer is only ever set as text.
import { GONE, GROUPS, NEW, ago, begunIn, called, count, defines, flowing, fuzzy, inOrder, lineWords, marksOf, memory, minutesFor, nameOf, timeWords, wordAt } from "./code-parts.js";
import { reader, tools } from "./code-reader.js";

const SHAPES = {
  back: '<path d="M10 3 5 8l5 5"/>', more: '<path d="M8 3.500v.01M8 8v.01M8 12.500v.01" stroke-width="2.200"/>', down: '<path d="M8 2.500v11M3.500 9 8 13.500 12.500 9"/>', up: '<path d="M8 13.500v-11M3.500 7 8 2.500 12.500 7"/>',
  next: '<path d="M2.500 8h9M8 4.500 11.500 8 8 11.500M14 3.500v9"/>', yes: '<path d="m3 8.500 3.500 3.500L13 4.500"/>', talk: '<path d="M2.500 3.500h11v7.500H8L5 13.500V11H2.500z"/>',
  files: '<path d="M2 4a1 1 0 0 1 1-1h3l1.500 1.500H13a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z"/>', find: '<circle cx="7" cy="7" r="4.500"/><path d="m10.300 10.300 3.700 3.700"/>', outline: '<path d="M3 4h10M5.500 8H13M5.500 12H13"/>',
  close: '<path d="m4 4 8 8M12 4l-8 8"/>', branch: '<circle cx="4.500" cy="3.700" r="1.500"/><circle cx="4.500" cy="12.300" r="1.500"/><circle cx="11.500" cy="5.700" r="1.500"/><path d="M4.500 5.200v5.600M11.500 7.200c0 2.300-7 1.300-7 3.600"/>', open: '<path d="m4 6.500 4 4 4-4"/>', enter: '<path d="m6.500 4 4 4-4 4"/>',
};
const KIND = { added: ["+", "New file"], changed: ["", ""], deleted: ["−", "Deleted"], renamed: ["→", "Renamed"] };
/** What a file is now, when its text doesn't say it. */
const MODE = { executable: "Now executable", "not executable": "No longer executable", link: "Now a link" };
const MINUTE = 60_000;

/** `app` gives what the page has already: h, drawing, toast, copy, ask(op, args, computer), computer(key), redraw(). */
export function codePages(app) {
  const { h, toast, copy } = app;
  const shape = (name) => app.drawing(SHAPES[name], { class: "i" });
  const button = (text, act, kind = "", drawn = null) => h("button", { class: `b ${kind}`, type: "button", onclick: act }, drawn && shape(drawn), text);
  const small = (drawn, label, act, kind = "") => h("button", { class: `round ${kind}`, type: "button", "aria-label": label, title: label, onclick: act }, shape(drawn));

  // ---- the layer, and the way back ----

  const layer = h("div", { id: "code", hidden: true });
  document.body.append(layer);
  const levels = []; // the pages and sheets that are open, the last one on top: { el, sheet, beside, gone, shown }
  const top = () => levels.at(-1);
  let scrollOf = null;

  function push(level) {
    history.pushState({ depth: history.state?.depth ?? 0, code: levels.length + 1 }, "");
    levels.push(level);
    layer.append(level.el);
    arrange(true);
  }
  /** Another one in place of the one on top. */
  function swap(level) {
    const old = levels.pop();
    levels.push(level);
    old.gone?.();
    old.el.remove();
    layer.append(level.el);
    arrange(true);
  }
  let leaving = null;
  /** Goes back, and waits until it is done. */
  const back = (n = 1) => new Promise((done) => { leaving = done; history.go(-n); });
  /** For the page's own "popstate": true when it was about these pages. */
  function came(state) {
    const to = state?.code ?? 0;
    if (!levels.length && !to) return false;
    while (levels.length > to) { const l = levels.pop(); l.gone?.(); l.el.remove(); }
    arrange();
    leaving?.();
    leaving = null;
    return true;
  }
  /** Only what is on top can be touched. What is `beside` a page, such as its search, leaves it usable. */
  function arrange(fresh = false) {
    const open = levels.length > 0;
    layer.hidden = !open;
    for (const e of document.querySelectorAll("#side, #main")) e.inert = open;
    const page = levels.findLastIndex((l) => !l.sheet);
    const live = levels.findLastIndex((l) => !l.beside);
    levels.forEach((l, n) => { l.el.classList.toggle("under", n < page); l.el.inert = n < live; });
    if (!open) { now = null; localStorage.removeItem("code open"); app.redraw(); return; }
    top().shown?.();
    document.activeElement?.blur?.();
    // Coming back doesn't bring the keyboard up again.
    ((fresh && top().el.querySelector("[autofocus]")) || top().el).focus({ preventScroll: true });
  }
  const page = (name, ...inside) => h("section", { class: `page ${name}`, tabindex: "-1" }, inside);
  /** A sheet from below. `tall`: up to the top, for a list with a search. `low`: what it is about stays in sight above it. */
  function sheet(label, inside, { tall = false, low = false, gone, put = push } = {}) {
    const el = h("div", { class: `sheet ${tall ? "tall" : ""} ${low ? "low" : ""}`, tabindex: "-1", role: "dialog", "aria-modal": "true", "aria-label": label },
      h("button", { class: "shade", type: "button", tabindex: "-1", "aria-label": "Close", onclick: () => back() }), h("div", { class: "body" }, inside));
    put({ el, sheet: true, gone });
    return el;
  }
  // The keyboard covers a page without making it smaller on some phones.
  const keys = () => (visualViewport ? Math.max(0, Math.round(innerHeight - visualViewport.height - visualViewport.offsetTop)) : 0);
  const fit = () => layer.style.setProperty("--keys", `${keys()}px`);
  visualViewport?.addEventListener("resize", fit);

  // ---- asking the computer ----

  let now = null; // what is open: { computer, project, places, agents, place, of, base, files, commits, mem }
  const older = (e) => /doesn't know "code_/.test(String(e));
  let strip = null, told = false; // told: somebody closed the word about a lost connection
  async function ask(op, args = {}) {
    const mine = now;
    const answer = await app.ask(op, { project: mine.project, ...args }, mine.computer);
    told = false;
    if (strip?.lost) hush();
    return answer;
  }
  /** Says once, above the bar, what is wrong or new. What is on screen stays. */
  function tell(text, act, act_text = "Try again", lost = true) {
    if (strip?.text === text || (lost && told)) return;
    hush();
    const el = h("div", { class: "strip", role: "status" }, h("span", {}, text), h("button", { type: "button", onclick: () => { hush(); act(); } }, act_text), small("close", "Close this", () => { told ||= lost; hush(); }));
    strip = { el, text, lost };
    layer.append(el);
  }
  function hush() { strip?.el.remove(); strip = null; }
  /** Says what was just done, for a few seconds, with a way back. */
  function done(text, undo) {
    hush();
    tell(text, undo, "Undo", false);
    const mine = strip;
    setTimeout(() => { if (strip === mine) hush(); }, 7000);
  }
  const wrong = (e, act) => tell(older(e) ? olderText(now?.computer) : `${String(e).replace(/^Error: /, "")} What is loaded stays here.`, act);
  const olderText = (key) => `Update Forge on ${app.computer(key)} to read its code here.`;
  const doing = (work) => async (...a) => { try { return await work(...a); } catch (e) { toast(older(e) ? olderText(now?.computer) : String(e)); } };

  const kept = new Map(); // differences that were fetched, the newest last
  function diffOf(file) {
    const { computer, project, place, of } = now;
    const key = JSON.stringify([computer, project, place.id, of, file.path, file.stamp]);
    if (kept.has(key)) return kept.get(key);
    const asked = ask("code_diff", { place: place.id, of, path: file.path });
    kept.set(key, asked);
    asked.catch(() => kept.delete(key));
    for (const old of kept.keys()) { if (kept.size <= 24) break; kept.delete(old); }
    return asked;
  }

  // ---- signs on the pages of Forge ----

  const signs = new Map(); // by computer and project: { at, places, agents, error }
  const signKey = (project, computer) => JSON.stringify([computer, project]);
  let looking = false, wanted = null;
  /** Asks for the places of one project at a time, and seldom. Returns at once. */
  function look(projects, computer) {
    if (!layer.hidden || document.hidden) return;
    // The project that somebody opened comes right after the one that is being asked about.
    if (looking) { if (projects.length === 1) wanted = [projects, computer]; return; }
    // An older Forge says the same for every project. The list of projects can wait longer than one that is open.
    if (projects.length > 1 && projects.some((p) => signs.get(signKey(p, computer))?.error === "older")) return;
    const every = projects.length > 1 ? 5 * MINUTE : MINUTE;
    const due = projects.find((p) => { const s = signs.get(signKey(p, computer)); return Date.now() - (s?.at ?? 0) > (s?.soon ? 6000 : every); });
    if (!due) return;
    looking = true;
    const key = signKey(due, computer);
    app.ask("code_places", { project: due }, computer).then((a) => ({ places: a.places, agents: a.agents ?? [] }), (e) => ({ ...signs.get(key), error: older(e) ? "older" : "away" })).then((sign) => {
      const old = signs.get(key);
      // The computer goes on counting in the older places, so the second answer can know a newer one.
      signs.set(key, { ...sign, at: Date.now(), soon: !old && sign.places?.some((p) => p.git && p.changed == null) });
      looking = false;
      if (JSON.stringify([old?.places, old?.error]) !== JSON.stringify([sign.places, sign.error])) app.redraw();
      const then = wanted;
      wanted = null;
      if (then) look(...then);
    });
  }
  /** The place somebody wants to see first: the newest with something to read. */
  const newest = (places) => places.find((p) => p.changed > 0) ?? places.find((p) => p.ahead > 0) ?? places[0];
  /** The review somebody began last, or else the newest place: { place, begun }. */
  function firstOf(places, project, computer) {
    const [begun] = begunIn(places, localStorage, computer, project);
    return { place: begun?.place ?? newest(places), begun };
  }
  const waits = (begun) => [begun.left > 0 && `${count(begun.left, "file")} left`, begun.notes > 0 && count(begun.notes, "comment")].filter(Boolean).join(" · ") || "a note";
  const branchOf = (p) => p.branch ?? p.name;
  /** On the project's page. */
  function card(project, computer) {
    const sign = signs.get(signKey(project, computer));
    const title = h("h2", {}, "Review code");
    if (sign?.error === "older") return h("div", { class: "card" }, title, h("p", { class: "soft", style: "margin:0" }, olderText(computer)));
    const { place: p, begun } = sign?.places ? firstOf(sign.places, project, computer) : {};
    const words = !sign ? "Looking…" : !p ? "Can't be reached now" : begun ? `Go on: ${branchOf(p)}` : p.git && p.changed == null ? "Changes not counted yet" : p.changed > 0 ? `${count(p.changed, "file")} changed · ${ago(p.at)}` : p.ahead > 0 ? `${count(p.ahead, "new commit")} · ${ago(p.at)}` : p.at ? `Nothing new since ${ago(p.at)}` : "Read the files";
    const others = sign?.places ? sign.places.filter((x) => x !== p && x.changed > 0).length : 0;
    return h("button", { class: "card review", type: "button", "data-focus": "review code", onclick: () => open(project, computer, p && { place: p.id, of: begun?.of }) },
      h("span", { class: "grow" }, title, h("span", { class: "state" }, words), p && (begun || p.branch || others > 0) && h("span", { class: "state" }, [begun ? waits(begun) : p.branch, others > 0 && `${count(others, "other")} changed`].filter(Boolean).join(" · "))),
      !begun && p?.changed > 0 && h("span", { class: "badge on" }, "New"), shape("enter"));
  }
  /** On the list of projects: straight to the code. */
  function sign(project, computer) {
    const places = signs.get(signKey(project, computer))?.places;
    if (!places) return null;
    const { place: p, begun } = firstOf(places, project, computer);
    if (!begun && !(p?.changed > 0 && Date.now() / 1000 - p.at < 7 * 86400)) return null;
    const words = begun ? `Go on · ${begun.left ? `${begun.left} left` : waits(begun)}` : `${count(p.changed, "file")} changed`;
    return h("button", { type: "button", class: "b changed", "data-focus": `review ${project}`, "aria-label": `Review ${project}: ${words}`, onclick: () => open(project, computer, { place: p.id, of: begun?.of }) }, words);
  }

  // ---- the first page: what was done, how much it is ----

  async function open(project, computer, at = {}) {
    const known = signs.get(signKey(project, computer));
    now = { project, computer, places: known?.places ?? [], agents: known?.agents ?? [], place: null, of: "work", files: null, commits: [], mem: null };
    const mine = now;
    const body = h("div", { class: "scroll" });
    const foot = h("div", { class: "foot" });
    const draw = () => { if (now === mine) { drawHeads(body, foot); } };
    mine.draw = draw;
    push({ el: page("heads", h("header", {}, small("back", "Back", () => back()), h("b", {}, project), small("files", "All files", () => browse(), "text")), body, foot), shown: () => draw() });
    tools().catch(() => {});
    if (mine.places.length) choose(mine.places.find((p) => p.id === at?.place) ?? firstOf(mine.places, project, computer).place, at?.of);
    else draw();
    const find = async () => {
      try {
        const a = await ask("code_places");
        if (now !== mine) return;
        Object.assign(mine, { places: a.places, agents: a.agents ?? [] });
        signs.set(signKey(project, computer), { places: a.places, agents: mine.agents, at: Date.now() });
        const same = a.places.find((p) => p.id === (mine.place?.id ?? at?.place));
        if (!a.places.length) mine.error = "There is no code here that Forge can read.";
        else if (!mine.place || !same) await choose(same ?? firstOf(a.places, project, computer).place, same && at?.of);
        else mine.place = same;
        draw();
        // Forge was closed in the middle of it.
        const f = at?.path && mine.files && levels.length === 1 && mine.files.find((x) => x.path === at.path);
        if (f) review(f, at);
        at = null;
      } catch (e) {
        if (now !== mine) return;
        if (mine.files) return wrong(e, find);
        mine.error = older(e) ? olderText(computer) : String(e);
        mine.retry = older(e) ? null : () => { mine.error = null; draw(); find(); };
        draw();
      }
    };
    await find();
    // Older places are counted on the computer after its first answer. One of them can be what somebody came for.
    for (let n = 0; n < 4 && now === mine && mine.places.some((p) => p.git && p.changed == null); n++) {
      await new Promise((done) => setTimeout(done, 3000));
      const a = now === mine && await ask("code_places").catch(() => null);
      if (!a || now !== mine) return;
      mine.places = a.places;
      const best = newest(a.places);
      if (!mine.picked && levels.length === 1 && mine.files && !mine.files.length && best?.changed > 0) await choose(best); else draw();
    }
  }

  async function choose(place, of) {
    const mine = now;
    Object.assign(mine, { place, of: of ?? (place.changed === 0 && place.ahead > 0 ? "branch" : "work"), files: null, commits: [], committed: null, error: null, mem: memory(localStorage, mine.computer, mine.project, place.id) });
    keepOpen();
    mine.draw();
    if (!(place.git ?? (place.branch || place.subject))) { mine.files = []; mine.plain = true; mine.draw(); return; }
    mine.plain = false;
    // What wasn't committed when somebody left may be by now.
    await load(!of || of === "work");
  }
  /** Asks what changed. `anywhere`: when nothing waits to be committed, the whole branch is what counts. */
  async function load(anywhere = false) {
    const mine = now, { place, of } = mine;
    try {
      const a = await ask("code_changes", { place: place.id, of });
      if (now !== mine || mine.place.id !== place.id || mine.of !== of) return;
      // What was read until now can be in a commit since.
      const known = mine.counted === place.id && a.commits?.findIndex((c) => c.id === mine.commits[0]?.id);
      if (known > 0) mine.committed = a.commits.slice(0, known);
      mine.counted = place.id;
      mine.commits = a.commits ?? [];
      mine.base = a.base; // None on the base branch itself: there is no "whole branch", and the commits are just the last ones.
      mine.more = a.more;
      if (anywhere && of === "work" && !a.files.length && mine.base && mine.commits.length) { mine.of = "branch"; return await load(); }
      mine.files = inOrder(a.files);
      mine.error = null;
    } catch (e) {
      if (now !== mine || mine.of !== of) return;
      if (mine.files) return wrong(e, () => load());
      mine.error = older(e) ? olderText(mine.computer) : String(e);
      mine.retry = () => { mine.error = null; mine.draw(); load(anywhere); };
    }
    mine.draw();
    mine.news?.();
  }
  const changes = () => load();
  const queue = () => now.files.filter((f) => f.group !== "generated");
  function keepOpen(more = {}) {
    const { computer, project, place, of } = now;
    localStorage.setItem("code open", JSON.stringify({ computer, project, place: place?.id, of, at: Date.now(), ...more }));
  }

  /** Remembers how much is left of a review that was begun, for the card and the list of places. */
  function tally() {
    const { mem, of, files } = now;
    if (mem?.begun && files) mem.left = { of, n: queue().filter((f) => mem.state(of, f) !== "read").length };
  }
  const show = { tools: false, commits: false, texts: new Set() };
  /** What was said about a commit. A few lines of it at first. */
  function about(c) {
    if (!c?.text) return null;
    const all = show.texts.has(c.id), text = flowing(c.text);
    const long = text.length > 220 || text.split("\n").length > 4;
    return h("div", { class: "about" }, h("p", { class: long && !all ? "short" : "" }, text),
      long && button(all ? "Less" : "More", () => { if (all) show.texts.delete(c.id); else show.texts.add(c.id); now.draw(); }, "link"));
  }
  function drawHeads(body, foot) {
    const { place, files, of, mem, commits, error } = now;
    tally();
    const y = body.scrollTop;
    const parts = [h("h1", {}, "Review code")];
    if (place) {
      parts.push(h("button", { class: "place", type: "button", onclick: pickPlace, "aria-label": `Place: ${place.branch ?? place.name}. Choose another` }, shape("branch"),
        h("span", { class: "grow" }, h("b", {}, place.branch ?? place.name), h("small", {}, [place.branch && place.name, place.at && ago(place.at), now.places.length > 1 && `${now.places.length} places`].filter(Boolean).join(" · "))), now.places.length > 1 && shape("open")));
    }
    if (error) parts.push(h("div", { class: "empty" }, h("p", {}, error), now.retry && button("Try again", now.retry)));
    else if (now.plain) parts.push(h("div", { class: "empty" }, h("p", {}, "This folder has no git, so there is nothing to compare. You can read its files.")));
    else if (!files) parts.push(h("div", { class: "wait", role: "status", "aria-label": "Looking" }, h("i"), h("i"), h("i"), h("i")));
    else {
      parts.push(h("div", { class: "seg", role: "group", "aria-label": "What to read" }, [["work", "Not committed"], (now.base || of === "branch") && ["branch", "Whole branch"], ["one", "One commit"]].filter(Boolean).map(([v, text]) => {
        const on = v === "one" ? !["work", "branch"].includes(of) : of === v;
        return h("button", { type: "button", "aria-pressed": String(on), onclick: () => (v === "one" ? pickCommit() : of !== v && change(v)) }, text);
      })));
      const list = queue();
      const one = commits.find((c) => c.id === of) ?? now.one;
      if (!["work", "branch"].includes(of) && one) parts.push(h("p", { class: "lead" }, one.subject, h("small", {}, [one.who, one.at && ago(one.at)].filter(Boolean).join(" · "))), about(one));
      if (!files.length) parts.push(h("div", { class: "empty" }, h("p", {}, of === "work" ? "Everything is committed here." : of === "branch" ? "This branch has nothing that its base doesn't have." : "This commit changed no files."), of === "work" && commits.length > 0 && button("See the last commit", () => change(commits[0].id))));
      else {
        const sum = (k) => list.reduce((n, f) => n + (f[k] ?? 0), 0);
        const read = list.filter((f) => mem.state(of, f) === "read"), again = list.filter((f) => mem.state(of, f) === "again");
        const left = list.filter((f) => mem.state(of, f) !== "read");
        parts.push(h("div", { class: "size" }, h("b", {}, count(list.length, "file")), sum("plus") > 0 && h("span", { class: "plus" }, `+${sum("plus").toLocaleString("en")}`), sum("minus") > 0 && h("span", { class: "minus" }, `−${sum("minus").toLocaleString("en")}`),
          h("span", {}, left.length ? timeWords(minutesFor(left)) + (read.length ? " left" : "") : "all read")));
        if (read.length || again.length) parts.push(segments(list, null), h("p", { class: "soft" }, [`${read.length} of ${list.length} read`, again.length && `${count(again.length, "file")} changed since you looked`].filter(Boolean).join(" · ")));
      }
      if (["work", "branch"].includes(of) && commits.length) {
        const some = show.commits ? commits : commits.slice(0, 3);
        parts.push(h("h2", {}, !now.base ? "Last commits" : of === "work" ? "Committed before, on this branch" : "What was done"), h("ul", { class: "done" }, some.map((c) => {
          const open = show.texts.has(`done ${c.id}`);
          return h("li", {}, h("button", { type: "button", onclick: () => change(c.id, c) }, c.subject),
            c.text && h("button", { type: "button", class: `round ${open ? "open" : ""}`, "aria-expanded": String(open), "aria-label": `What was said about "${c.subject}"`, onclick: () => { if (open) show.texts.delete(`done ${c.id}`); else show.texts.add(`done ${c.id}`); now.draw(); } }, shape("open")),
            open && about(c));
        })),
          commits.length > some.length && button(`${commits.length - some.length} more`, () => { show.commits = true; now.draw(); }, "link"));
      }
      for (const [group, title] of GROUPS) {
        const all = files.filter((f) => (GROUPS.some(([g]) => g === f.group) ? f.group : "code") === group);
        if (!all.length) continue;
        const folded = group === "generated" && !show.tools;
        parts.push(folded || group === "generated" ? h("button", { class: "fold-files", type: "button", "aria-expanded": String(!folded), onclick: () => { show.tools = !show.tools; now.draw(); } }, h("span", {}, `${title} · ${count(all.length, "file")}`), shape(folded ? "enter" : "open")) : h("h2", {}, title));
        if (!folded) parts.push(h("div", { class: "files" }, all.map(fileRow)));
      }
    }
    if (files && now.more) parts.push(h("p", { class: "soft hint" }, "There are more changed files than fit here."));
    body.replaceChildren(...parts.filter(Boolean));
    body.scrollTop = y;
    const drafts = place ? notesHere().length : 0;
    const list = files ? queue() : [];
    const left = list.filter((f) => mem.state(of, f) !== "read");
    const last = list.findIndex((f) => mem?.last?.of === of && f.path === mem.last.path);
    // On where the reader was, or with the next one when that is read.
    const first = [...list.slice(Math.max(last, 0)), ...list].find((f) => left.includes(f));
    const same = first && first === list[last];
    const begun = last >= 0 && first && (left.length < list.length || mem.last.line > 1 || last > 0);
    foot.replaceChildren(...[
      drafts > 0 ? button(count(drafts, "comment"), () => finish(), "", "talk") : place && copiedHere() && button("Copied", () => finish(), "", "talk"),
      first ? button(begun ? `Continue · ${nameOf(first.path)}` : "Start review", () => review(first, same ? mem.last : null), "main")
        : list.length > 0 ? button(drafts ? "Finish" : "Read it again", () => (drafts ? finish() : review(list[0])), drafts ? "main" : "") : place && files && button("Read the files", () => browse(), "main"),
    ].filter(Boolean));
  }
  const change = (of, one = null) => { Object.assign(now, { of, one, files: null, committed: null }); keepOpen(); now.draw(); return load(); };

  function fileRow(f) {
    const { mem, of } = now;
    const state = mem.state(of, f);
    const drafts = notesHere().filter((n) => n.path === f.path).length;
    const [sign, word] = KIND[f.kind] ?? KIND.changed;
    const folder = f.path.slice(0, -nameOf(f.path).length - 1);
    return h("button", { class: `file ${state}`, type: "button", onclick: () => review(f) },
      h("span", { class: "tick", role: "img", "aria-label": state === "read" ? "Read" : state === "again" ? "Changed since you looked" : "Not read yet" }, state === "read" && shape("yes")),
      h("span", { class: "grow" }, h("b", {}, nameOf(f.path), sign && h("em", { class: f.kind, title: word, "aria-label": word }, f.kind === "renamed" ? "renamed" : word.toLowerCase())),
        h("small", {}, [state === "again" ? "Changed since you looked" : folder || "Main folder", MODE[f.mode]?.toLowerCase()].filter(Boolean).join(" · "))),
      drafts > 0 && h("span", { class: "badge", "aria-label": count(drafts, "comment") }, shape("talk"), String(drafts)),
      f.secret ? h("small", {}, "secret") : f.binary ? h("small", {}, "no text") : h("span", { class: "sizes" }, f.plus > 0 && h("i", { class: "plus" }, `+${f.plus}`), f.minus > 0 && h("i", { class: "minus" }, `−${f.minus}`)));
  }
  /** One short line for each file, as long as they are few. The one that is open fills up on the way through it. */
  function segments(list, current) {
    const { mem, of } = now;
    if (list.length > 40) {
      const read = list.filter((f) => mem.state(of, f) === "read" && f.path !== current).length, here = current ? 1 : 0;
      return h("div", { class: "segments", "aria-hidden": "true" }, h("i", { class: "read", style: `flex:${read}` }), here > 0 && h("i", { class: "now one" }), h("i", { style: `flex:${list.length - read - here}` }));
    }
    return h("div", { class: "segments", "aria-hidden": "true" }, list.map((f) => h("i", { class: `${mem.state(of, f)} ${f.path === current ? "now" : ""}` })));
  }

  function pickPlace() {
    if (now.places.length < 2) return;
    const list = h("div", { class: "list" });
    const box = h("input", { type: "search", placeholder: `Search ${now.places.length} places`, "aria-label": "Search places", autocapitalize: "off", autocomplete: "off", spellcheck: "false", oninput: () => fill() });
    const fill = () => {
      const words = box.value.toLowerCase().split(/\s+/).filter(Boolean);
      const found = now.places.filter((p) => words.every((w) => `${p.name} ${p.branch} ${p.subject}`.toLowerCase().includes(w)));
      const row = (p, begun) => h("button", { type: "button", class: "option", "aria-pressed": String(p.id === now.place?.id), onclick: async () => { await back(); now.picked = true; if (p.id !== now.place?.id) choose(p, begun?.of); } },
        h("span", { class: "grow" }, h("b", {}, branchOf(p)), h("small", {}, begun ? waits(begun) : [p.branch && p.name !== p.branch && p.name, p.main && "main folder", p.subject].filter(Boolean).join(" · "))),
        h("span", { class: "side" }, p.changed > 0 ? h("span", { class: "badge changed" }, count(p.changed, "file")) : p.ahead > 0 ? h("span", { class: "badge" }, count(p.ahead, "commit")) : null, h("small", {}, p.at ? ago(p.at) : "")));
      const begun = begunIn(found, localStorage, now.computer, now.project);
      const rest = found.filter((p) => !begun.some((b) => b.place === p));
      const kind = (p) => (p.changed > 0 || p.ahead > 0 ? 0 : p.git && p.changed == null ? 1 : 2);
      const parts = [["You began", begun.map((b) => row(b.place, b))], ...["Something to read", "Not counted yet", "Nothing to read"].map((title, n) => [title, rest.filter((p) => kind(p) === n).map((p) => row(p))])].filter(([, all]) => all.length);
      list.replaceChildren(...parts.flatMap(([title, all]) => [parts.length > 1 && h("h3", {}, title), ...all]).filter(Boolean), ...(found.length ? [] : [h("p", { class: "soft" }, "No place matches.")]));
    };
    fill();
    sheet("Places", [h("h2", {}, "Where to read"), now.places.length > 6 && h("div", { class: "find" }, shape("find"), box), list], { tall: now.places.length > 6 });
  }
  function pickCommit() {
    if (!now.commits.length) return toast("There are no commits here");
    sheet("Commits", [h("h2", {}, "One commit"), h("div", { class: "list" }, now.commits.map((c) => h("button", { type: "button", class: "option", "aria-pressed": String(c.id === now.of), onclick: async () => { await back(); change(c.id, c); } },
      h("span", { class: "grow" }, h("b", { class: "wrap" }, c.subject), h("small", {}, [c.who, ago(c.at)].join(" · "))))))]);
  }

  // ---- a page with code ----

  const DEFAULT = { size: 15.5, numbers: true, wrap: true };
  let looks = DEFAULT;
  try { looks = { ...DEFAULT, ...JSON.parse(localStorage.getItem("code look")) }; } catch { /* broken: as at first */ }
  const setLooks = (more) => { looks = { ...looks, ...more }; localStorage.setItem("code look", JSON.stringify(looks)); };

  /** The bars around the code, for a review and for a file that is only read. */
  function codePage({ title, bar, more }) {
    const host = h("div", { class: "host" });
    const where = h("span", { class: "inside" }), file = h("span", { class: "name" }), at = h("span", { class: "at" });
    const lead = h("div", { class: "lead" }, title);
    const line = h("div", { class: "progress" });
    const head = h("div", { class: "head" }, h("div", { class: "tools" }, small("back", "Back", () => back()), lead, small("find", "Find in this file", () => findIn(self)), small("more", "More", () => menu(self, more))), line,
      h("div", { class: "where" }, h("div", {}, file, where), at));
    const foot = h("div", { class: "bar" }, bar);
    const picked = h("div", { class: "bar picked", hidden: true });
    const el = page("code", host, head, foot, picked);
    let sum = 0;
    const sizes = new ResizeObserver(() => { for (const [name, e] of [["--head", head], ["--feet", foot], ["--tools", head.firstChild]]) el.style.setProperty(name, `${e.offsetHeight}px`); });
    sizes.observe(head);
    sizes.observe(foot);
    const self = {
      el, host, head, foot, lead, line, code: null, path: null, version: null,
      bars: (yes) => { el.classList.toggle("bare", !yes); sum = 0; },
      async ready() {
        self.code ??= await reader(host, {
          h, inset: () => ({ top: head.offsetHeight - (el.classList.contains("bare") ? head.firstChild.offsetHeight : 0), bottom: foot.offsetHeight }),
          on: {
            tap: (row, column) => lineSheet(self, row, column), edit: (note) => writeNote(self, note),
            zoomed: (size) => { setLooks({ size }); hint(`${size}`); },
            scrolled: (hand, down) => {
              where_();
              if (!down) self.bars(true);
              else if (hand) { sum = Math.sign(sum) === Math.sign(down) ? sum + down : down; if (sum > 36) self.bars(false); else if (sum < -36) self.bars(true); }
              self.moved?.();
            },
          },
        });
        self.code.setLook(looks);
        return self.code;
      },
      /** The name and folder in the line that always stays. */
      name(path, words) {
        self.path = path;
        const folder = path.slice(0, -nameOf(path).length);
        file.replaceChildren(h("b", {}, nameOf(path)), h("small", {}, h("bdi", {}, folder.replace(/\/$/, ""))));
        self.words = words;
        where_();
      },
      message: (text, ...more) => { self.empty(); host.append(h("div", { class: "message" }, h("p", {}, text), more)); },
      empty: () => host.querySelector(".message")?.remove(),
      where: () => where_(),
    };
    let zoom = 0;
    const hint = (text) => { let e = el.querySelector(".zoom"); if (!e) el.append((e = h("div", { class: "zoom", "aria-hidden": "true" }))); e.textContent = text; e.classList.add("show"); clearTimeout(zoom); zoom = setTimeout(() => e.classList.remove("show"), 700); };
    function where_() {
      const doc = self.code?.doc?.path === self.path && !host.classList.contains("away") ? self.code.doc : null;
      const inside = doc ? self.code.around().map(called) : [];
      const words = self.words || "";
      const first = doc?.late || doc?.same; // Without this nobody understands what is on screen.
      where.textContent = (!first && inside.slice(-2).join(" › ")) || (doc && !doc.late && words === self.short ? "" : words);
      const n = doc?.stops.length ? self.code.current() : -1;
      const all = doc?.stops.length, lines = doc?.rows.kind.length, one = doc?.fresh ? "new part" : "change";
      const place = !doc ? "" : all ? (n < 0 ? count(all, one) : `${one} ${n + 1} of ${all}`) : lines > 12 ? `line ${self.code.far().line.toLocaleString("en")} of ${lines.toLocaleString("en")}` : "";
      at.replaceChildren(...[place && h("span", {}, place), self.short && doc && !doc.late && h("span", {}, self.short)].filter(Boolean));
    }
    const choose_ = () => {
      const got = top()?.el === el && self.code?.selected();
      picked.hidden = !got;
      if (!got) return;
      const text = got.text.trim();
      const word = /^[\p{L}_$][\p{L}\p{N}_$]*$/u.test(text) ? text : null;
      self.bars(true);
      picked.replaceChildren(...[button("Comment", () => { getSelection().removeAllRanges(); writeNote(self, noteAt(self, got.row, got.last)); }, "main", "talk"), word && button("Where used", () => { getSelection().removeAllRanges(); uses(word); }, "", "find"), button("Copy", () => { copy(got.text); getSelection().removeAllRanges(); })].filter(Boolean));
    };
    document.addEventListener("selectionchange", choose_);
    self.close = () => { sizes.disconnect(); document.removeEventListener("selectionchange", choose_); self.code?.close(); };
    return self;
  }
  const waitingLines = () => {
    const el = h("div", { class: "wait lines", role: "status", "aria-label": "Fetching" }, [70, 45, 88, 60, 30, 76, 52, 64].map((w) => h("i", { style: `width:${w}%` })));
    // It takes ten seconds and more until it is sure that a computer doesn't answer.
    setTimeout(() => el.isConnected && el.append(h("p", { class: "soft" }, `Still waiting for ${app.computer(now?.computer)}…`)), 4000);
    return el;
  };

  /** What to say instead of a file that has no text for a reader. */
  const noText = (f, name) => (f.secret ? `${name} can hold secrets, so its content stays on the computer.` : f.binary ? `${name} isn't text: a picture, a font or a program.` : f.big ? `${name} is too big to read on a phone.` : null);

  // ---- the review ----

  let session = null;
  function review(file, at = null) {
    const list = () => (file.group === "generated" ? now.files : queue());
    const comments = small("talk", "Comments", () => finish());
    // One button for a thumb that always does the next thing: on to the next change, and at the end on to the next file.
    const next = h("button", { type: "button", class: "b main next", onclick: () => press() });
    const self = codePage({ bar: [small("up", "Previous change", () => before()), next, comments], more: () => [
      [`${commented() ? "Done with this file" : "Looks good"}, without the rest`, () => good(), self.shown && self.does !== "good"],
      ["Skip this file", () => skip(), true],
      ["All changes, also those you read", () => load(self.file, null, []), Boolean(self.code.doc?.fresh)],
      ["The whole file", () => readFile({ path: self.file.path, ...self.code.line(), at: ["work", "branch"].includes(now.of) ? null : now.of }), self.file.kind !== "deleted"],
      ["Comment on the whole file", () => writeNote(self, { path: self.file.path, line: null, side: "new", quote: "", text: "" }, swap), true, true],
      ["Mark as not read", () => { now.mem.read(now.of, self.file, false); draw(); }, now.mem.state(now.of, self.file) === "read"],
    ] });
    self.file = file;
    session = self;
    const mine = now;
    const commented = () => notesHere().some((n) => n.path === self.file.path);
    const position = () => Math.max(0, list().findIndex((f) => f.path === self.file.path));
    function draw() {
      const all = list(), n = position();
      const word = { read: "read", again: "changed again" }[now.mem.state(now.of, self.file)];
      self.lead.replaceChildren(h("span", { "aria-live": "polite" }, `${n + 1} of ${all.length}`), ...(word ? [h("small", { class: word === "read" ? "" : "again" }, word)] : []));
      self.line.replaceChildren(segments(all, self.file.path));
      tally();
      self.moved();
      const drafts = notesHere().length;
      comments.replaceChildren(shape("talk"), ...(drafts ? [h("i", { class: "n" }, String(drafts))] : []));
      comments.setAttribute("aria-label", count(drafts, "comment"));
    }
    self.draw = draw;
    self.moved = () => {
      const { go, left } = seen_() ? self.code.ahead() : { go: null, left: 0 };
      const then = go ? null : self.failed ? following() : unreadAfter()[0];
      const last = go ? "" : then ? `then ${nameOf(then.path)}` : "that was the last file";
      const [does, drawn, text, more] = self.failed ? ["skip", "next", "Skip this file", last] : !go ? ["good", "yes", commented() ? "Done" : "Looks good", last]
        : ["go", "down", go === "page" ? "Read on" : self.code.current() < 0 ? "First change" : self.code.doc.fresh ? "Next new part" : "Next change", left ? `${left} left` : ""];
      self.does = does;
      next.disabled = !self.shown && !self.failed; // What nobody saw isn't read.
      const key = [does, text, more].join();
      if (self.label !== key) { self.label = key; next.replaceChildren(shape(drawn), h("span", {}, text, more && h("small", {}, more))); }
      if (seen_()) self.line.querySelector(".now")?.style.setProperty("--far", `${Math.round(self.code.far().part * 100)}%`);
      clearTimeout(self.saving);
      self.saving = setTimeout(remember, 400);
    };
    const remember = () => {
      if (now !== mine || !self.code?.doc || self.code.doc.path !== self.file.path || !self.shown) return;
      const where = { of: now.of, path: self.file.path, ...self.code.line() };
      now.mem.last = where;
      keepOpen(where);
    };
    /** Is the text of this file on screen? */
    const seen_ = () => self.shown && self.code?.doc?.path === self.file.path && !self.host.classList.contains("away");
    /** `seen`: marks of the lines that were read before. */
    async function load(f, at, seen = null) {
      self.file = f;
      self.shown = self.failed = false;
      self.news_of = null;
      draw();
      const [, kind] = KIND[f.kind] ?? KIND.changed, word = MODE[f.mode] ?? kind;
      self.short = word === "Renamed" ? "" : word;
      self.name(f.path, f.old_path ? `Renamed from ${nameOf(f.old_path)}` : word);
      self.bars(true);
      self.empty();
      const slow = setTimeout(() => { self.host.classList.add("away"); if (!self.host.querySelector(".wait")) self.host.append(waitingLines()); }, 120);
      const done = () => { clearTimeout(slow); self.host.querySelector(".wait")?.remove(); };
      let d;
      try { [d] = await Promise.all([diffOf(f), self.ready()]); } catch (e) {
        done();
        if (now !== mine || self.file !== f) return;
        self.host.classList.add("away");
        self.message(older(e) ? olderText(now.computer) : String(e), button("Try again", () => load(f, at, seen)));
        hush(); // Said once is enough.
        self.failed = true;
        self.moved();
        return;
      }
      done();
      if (now !== mine || self.file !== f || !self.el.isConnected) return;
      seen ??= now.mem.state(now.of, f) === "read" ? [] : now.mem.seen(f.path);
      self.seen = seen;
      if (d.stamp !== f.stamp) f.mode = d.mode;
      f.stamp = d.stamp; // It may have changed since the list was made. What is on screen is what gets read.
      const none = noText(d, nameOf(f.path));
      self.host.classList.toggle("away", Boolean(none));
      if (none) { self.message(none, f.kind === "deleted" && h("p", { class: "soft" }, "It was deleted.")); self.where(); }
      else {
        const doc = self.code.show({ path: f.path, old: d.old, text: d.new, seen });
        self.code.notes = notesFor(f.path);
        // What is new comes first, unless somebody asked for a certain line.
        if (at?.line && !(doc.fresh && at.old)) self.code.goTo(self.code.rowOf(at), { mark: Boolean(at.mark), y: at.mark ? undefined : at.y ?? 0 });
        else if (doc.stops.length) self.code.goToStop(at?.end ? -1 : 0);
        const mode = MODE[f.mode];
        const named = f.old_path && `${doc.same && d.old === d.new && !mode ? "Only the name changed. It was" : "Renamed from"} ${nameOf(f.old_path)}`;
        const ends = doc.same && (doc.moved ? "Only spaces at the beginning or end of lines changed" : d.old !== d.new && "Only the ends of lines changed");
        self.words = [doc.late && "Too different to compare here, so this is the new file", mode, ends, named].filter(Boolean).join(" · ") || kind;
        if (doc.late || doc.same || mode) toast(self.words);
        else if (doc.fresh) toast(`${count(doc.fresh.size, "line")} new since you looked`);
        else if (doc.nothing) toast("Nothing is new since you looked. Some of it is gone.");
        self.where();
      }
      self.shown = true;
      self.moved();
      self.where();
      self.el.focus({ preventScroll: true });
      // The next one is here before it is wanted.
      const all = list(), n = position();
      for (const g of [all[n + 1], all.slice(n + 1).find((x) => now.mem.state(now.of, x) !== "read")]) if (g && !g.secret && !g.binary) diffOf(g).catch(() => {});
    }
    const unreadAfter = () => { const all = list(), n = position(); return [...all.slice(n + 1), ...all.slice(0, n)].filter((f) => now.mem.state(now.of, f) !== "read"); };
    const following = () => list().slice(position() + 1).find((f) => now.mem.state(now.of, f) !== "read");
    let stepped = 0;
    function press() {
      if (self.does === "skip") return skip();
      if (self.does === "go") { self.code.step(1); stepped = Date.now(); self.moved(); self.where(); return; }
      // Two fast taps were meant for the changes, not for the end of the file.
      if (Date.now() - stepped > 450) good();
    }
    function before() {
      if (seen_() && self.code.step(-1)) { self.moved(); self.where(); return; }
      const f = list()[position() - 1];
      if (f) load(f, { end: true }); else toast("This is the first file");
    }
    /** On to the next file. This one stays not read. */
    function skip() {
      const f = following();
      if (f) load(f); else finish();
    }
    function good() {
      const f = self.file, { doc } = self.code ?? {};
      const at = seen_() ? { ...self.code.line(), old: false } : null;
      const undo = now.mem.read(now.of, f, true, doc?.path === f.path && !doc.late ? marksOf(doc.rows) : "");
      if (gone() && now.committed) return follow();
      const [then] = unreadAfter();
      if (then) load(then); else { draw(); finish(); }
      done(`${nameOf(f.path)} is read.`, async () => {
        undo();
        const over = levels.length - 1 - levels.findIndex((l) => l.el === self.el);
        if (over > 0) await back(over);
        load(f, at);
      });
    }
    self.open = (f, at) => load(f, at);
    const gone = () => now.files && !now.files.some((x) => x.path === self.file.path);
    /** The agent committed what somebody was reading: goes on there, with what was read and the comments. */
    async function follow() {
      const { committed, of, files } = now, f = self.file, at = self.code?.doc ? self.code.line() : null;
      const to = committed.length > 1 && now.base ? "branch" : committed[0].id;
      Object.assign(now, { of: to, one: committed[0], committed: null });
      await changes();
      if (now !== mine || !self.el.isConnected) return;
      if (now.files === files) return Object.assign(now, { of, committed }); // No answer, and that was said.
      hush();
      for (const n of now.mem.notes().filter((n) => sameEnd(n.of, of))) now.mem.write({ ...n, of: to });
      keepOpen();
      const same = now.files.find((x) => x.path === f.path);
      const next = same && now.mem.state(to, same) !== "read" ? same : queue().find((x) => now.mem.state(to, x) !== "read");
      if (next) load(next, next === same ? at : null); else finish();
    }
    // An agent may work on while somebody reads.
    self.news = () => {
      if (!now.files) return;
      const f = now.files.find((x) => x.path === self.file.path);
      if (!f && self.news_of === "gone") return;
      if (!f) self.news_of = "gone";
      if (!f) return now.committed ? tell(`${nameOf(self.file.path)} was committed.`, follow, "Read on there", false) : tell(`${nameOf(self.file.path)} isn't changed any more.`, () => back(), "Back", false);
      if (f.stamp !== self.file.stamp && self.news_of !== f.stamp) {
        self.news_of = f.stamp;
        tell(`${nameOf(f.path)} changed just now.`, () => {
          const { code } = self, there = code?.doc?.path === f.path && self.shown;
          // What was on screen until now is known. The rest of the file is as new as what was just written.
          const { rows, fresh, seen } = there ? code.doc : {};
          load(f, there ? { ...code.line(), old: true } : null, there ? [...self.seen.slice(-4), marksOf(rows, (n) => seen.has(n) || (fresh && !fresh.has(n)))].filter(Boolean) : null);
        }, "Show it", false);
      }
      draw();
    };
    now.news = () => self.news();
    push({ el: self.el, shown: () => { draw(); if (self.code?.doc) self.code.notes = notesFor(self.file.path); }, gone: () => { clearTimeout(self.saving); remember(); self.close(); session = null; if (now) { now.news = null; keepOpen(); } hush(); } });
    load(file, at);
  }
  /** Looks for news. A commit stays what it is. */
  const look_again = async () => {
    const mine = now;
    if (document.hidden || !mine?.files || mine.plain || mine.asking || !["work", "branch"].includes(mine.of)) return;
    mine.asking = true;
    try { await load(); } finally { mine.asking = false; }
  };
  setInterval(look_again, 30_000);
  document.addEventListener("visibilitychange", look_again);

  // ---- a line, and comments ----

  /** Work and branch both end at the files as they are now. */
  const sameEnd = (a, b) => a === b || (["work", "branch"].includes(a) && ["work", "branch"].includes(b));
  const notesHere = (sent = false) => now.mem.notes(sent).filter((n) => sameEnd(n.of, now.of));
  const notesFor = (path) => notesHere(true).filter((n) => n.path === path);
  /** About one row, or all from `row` to `last`. Of a mix of old and new lines the new ones count: those the agent can change. */
  function noteAt(self, row, last = row) {
    const { rows, gone } = self.code.doc;
    const all = rows.kind.slice(row, last + 1).map((_, n) => row + n);
    const has = (kind) => all.some((n) => rows.kind[n] === kind);
    const side = gone || (has(GONE) && !has(NEW)) ? "old" : "new";
    const some = all.filter((n) => rows[side][n]);
    const line = rows[side][some[0]], to = rows[side][some.at(-1)];
    return { path: self.path, line, ...(to > line ? { to } : {}), side, quote: some.slice(0, 10).map((n) => rows.text[n].slice(0, 300)).join("\n"), text: "" };
  }
  const whereOf = (note) => `${nameOf(note.path)}, ${note.line ? lineWords(note) : "the whole file"}${note.side === "old" && note.line ? ", as it was before" : ""}`;
  /** Keeps the lines of a note in sight above a sheet, whatever its height and the keyboard do. Returns what ends that. */
  function holdAbove(self, note, el) {
    const doc = self?.code?.doc;
    if (!doc || !note.line || doc.path !== note.path) return () => {};
    const from = self.code.rowOf(note), to = note.to ? self.code.rowOf({ ...note, line: note.to }) : from;
    const held = self.code.hold(from, to), body = el.querySelector(".body");
    const cover = () => held.cover(body.offsetHeight + keys());
    const size = new ResizeObserver(cover);
    size.observe(body);
    size.observe(layer);
    visualViewport?.addEventListener("resize", cover);
    return () => { size.disconnect(); visualViewport?.removeEventListener("resize", cover); held.end(); };
  }
  function lineSheet(self, row, column) {
    const { rows } = self.code.doc;
    const text = rows.text[row];
    const word = column >= 0 ? wordAt(text, column)?.word : null;
    const note = noteAt(self, row);
    const el = sheet(`Line ${note.line}`, [
      h("div", { class: "quote" }, h("small", {}, whereOf(note)), h("code", {}, text.trim().slice(0, 400) || "(an empty line)")),
      h("div", { class: "two" }, button("Comment", () => writeNote(self, note, swap), "main", "talk"), button("Ask the agent", () => writeNote(self, { ...note, text: "Explain this: what does it do, and why is it done this way?" }, swap, true)), button("Copy the line", async () => { copy(text); await back(); })),
      word && h("div", { class: "word" }, h("p", {}, h("code", {}, word)), h("div", { class: "two" }, button("Where is it used", () => uses(word, false, swap)), button("Where is it defined", () => uses(word, true, swap)))),
    ], { low: true, gone: () => letGo() });
    // The line stays in sight above the sheet, and goes back to its place afterwards.
    const letGo = holdAbove(self, note, el);
  }
  function writeNote(self, note, put = push, asks = false) {
    const mem = now.mem, { of } = now;
    const old = note.id ? note.text : "";
    const box = h("textarea", { "aria-label": "Your comment", placeholder: "What should change, or what do you want to know?", autofocus: true, rows: "3", oninput: () => { save.disabled = !box.value.trim(); grow(); } });
    box.value = note.text;
    // As high as what is written, up to a point.
    const grow = () => { box.style.height = "auto"; box.style.height = `${Math.min(box.scrollHeight + 2, 220)}px`; };
    let end = "keep"; // Going back keeps what was written, too. But not a question that nobody touched.
    const save = button("Save", () => { end = "save"; back(); }, "main");
    save.disabled = !note.text.trim();
    let letGo = null;
    const el = sheet("Comment", [
      h("div", { class: "quote" }, h("small", {}, whereOf(note)), note.quote && h("code", {}, note.quote.trim())),
      box,
      asks && h("p", { class: "soft" }, `It answers ${now.agents.includes("t3") ? "in T3 Code " : ""}after you send the review.`),
      h("div", { class: "two" }, button(note.id ? "Delete" : "Cancel", () => { end = "drop"; back(); }, "ghost"), save),
    ], { low: true, put, gone: () => {
      letGo?.();
      const text = box.value.trim();
      const erase = () => { mem.erase(note.id); done("The comment is deleted.", () => { mem.write(note); session?.draw(); if (session?.code?.doc) session.code.notes = notesFor(session.file.path); top()?.shown?.(); }); };
      if (end === "drop") { if (note.id) erase(); }
      else if (end === "keep" && !note.id && text === note.text.trim()) { /* nothing was written */ }
      else if (text && (text !== old || !note.id)) mem.write({ of, ...note, text, sent: undefined, copied: undefined });
      else if (!text && note.id) erase();
      if (self?.code?.doc && now) self.code.notes = notesFor(self.path);
      self?.draw?.();
    } });
    letGo = holdAbove(self, note, el);
    grow();
    box.focus();
    box.setSelectionRange(box.value.length, box.value.length);
  }

  // ---- the end: everything to send ----

  /** The review that was only copied: until something new is written, and for a day, it can be copied once more. */
  function copiedHere() {
    const c = now.mem?.copied;
    return c && sameEnd(c.of, now.of) && (c.notes.length || c.note) && Date.now() - (c.at ?? 0) < 864e5 && !notesHere().length && !now.mem.note.trim() ? c : null;
  }
  function finish() {
    const body = h("div", { class: "scroll" }), foot = h("div", { class: "foot" });
    const mine = now, { mem } = now;
    const all = h("textarea", { "aria-label": "A note about everything", placeholder: "A note about all of it (optional)", rows: "3", oninput: () => { mem.note = all.value; feet(); } });
    all.value = mem.note;
    let said = null, copied = false;
    const feet = () => {
      const notes = notesHere();
      const some = notes.length > 0 || all.value.trim();
      foot.replaceChildren(...(said || !some ? [copiedHere() && button(said ? "Copy again" : "Copy the last review again", () => send("copy", copiedHere()), "", "talk"), button("Done", () => back(levels.length - 1), "main")].filter(Boolean) : [button("Copy", () => send("copy"), now.agents.includes("t3") ? "" : "main"), now.agents.includes("t3") && button("Send to agent", () => send("t3"), "main")].filter(Boolean)));
    };
    /** `again`: a review that was copied before. */
    const send = doing(async (to, again = null) => {
      const notes = again?.notes ?? notesHere(), note = again?.note ?? mem.note;
      for (const b of foot.querySelectorAll("button")) b.disabled = true;
      try {
        const answer = await ask("code_send", { place: mine.place.id, of: mine.of, note: note.trim(), with: to, comments: notes.map(({ path, line, to, side, quote, text }) => ({ path, line, to, side, quote, text })) });
        if (answer.text) await navigator.clipboard.writeText(answer.text); // When that fails they stay unsent.
        if (again) toast("Copied again");
        else { mem.sent(notes.map((n) => n.id), to === "copy" ? mine.of : null); all.value = ""; }
        copied = !answer.said;
        said = answer.said ?? "Paste it to your agent.";
        draw();
      } finally { feet(); }
    });
    const draw = () => {
      const notes = notesHere(), files = queue();
      const left = files.filter((f) => mem.state(now.of, f) !== "read");
      const order = new Map(now.files.map((f, n) => [f.path, n]));
      notes.sort((a, b) => (order.get(a.path) ?? 999) - (order.get(b.path) ?? 999) || (a.line ?? 0) - (b.line ?? 0));
      body.replaceChildren(...[
        h("h1", {}, said ? (copied ? "Copied" : "Sent") : left.length ? "Your comments" : "You read all of it"),
        said ? h("p", { class: "lead" }, said) : h("p", { class: "soft" }, [count(files.length - left.length, "file") + " read", left.length && `${left.length} left`, count(notes.length, "comment")].filter(Boolean).join(" · ")),
        !said && all,
        !said && notes.map((n) => h("div", { class: "draft" }, h("button", { type: "button", class: "at", onclick: () => jump(n) }, n.line ? whereOf(n) : nameOf(n.path), shape("enter")),
          h("button", { type: "button", class: "text", "aria-label": `Edit: ${n.text}`, onclick: () => writeNote(null, n) }, n.quote && h("code", {}, n.quote.split("\n").slice(0, 3).join("\n").trim()), h("span", {}, n.text)))),
        !said && copiedHere() && h("p", { class: "soft hint" }, `Your last review was copied, with ${count(copiedHere().notes.length, "comment")}. You can copy it again until you write a new one.`),
        !said && !notes.length && !copiedHere() && h("p", { class: "soft hint" }, "Tap a line of code to comment on it. Comments wait here until you send them."),
        !said && left.length > 0 && [h("h2", {}, "Not read yet"), h("div", { class: "files" }, left.slice(0, 30).map((f) => h("button", { class: "file new", type: "button", onclick: () => jump({ path: f.path }) }, h("span", { class: "tick" }), h("span", { class: "grow" }, h("b", {}, nameOf(f.path)), h("small", {}, f.path.slice(0, -nameOf(f.path).length - 1))))))],
      ].flat(2).filter(Boolean));
      feet();
    };
    /** To the place of a comment, in the review that is open below, or in a new one. */
    const jump = async (n) => {
      const f = now.files.find((x) => x.path === n.path);
      const at = n.line ? { line: n.line, side: n.side, mark: true } : null;
      if (session) { await back(); if (f) session.open(f, at); else readFile({ path: n.path, ...at }); }
      else if (f) { await back(); review(f, at); }
      else readFile({ path: n.path, ...at });
    };
    push({ el: page("finish", h("header", {}, small("back", "Back", () => back()), h("b", {}, mine.place.branch ?? mine.place.name)), body, foot), shown: draw });
  }

  // ---- reading any file ----

  /** `at`: as it was in that commit. Otherwise as it is on the computer now, which is what searches look through. */
  function readFile({ path, line = null, side = "new", word = null, at = null }, put = push) {
    const mine = now;
    const self = codePage({ title: h("span", {}, "File"), bar: [button("Outline", () => outline(self), "", "outline"), button("In this file", () => findIn(self), "", "find"), button("All files", () => browse(), "", "files")] });
    self.name(path, "");
    const fetch = async () => {
      self.empty();
      const wait = setTimeout(() => { self.host.classList.add("away"); self.host.append(waitingLines()); }, 120);
      try {
        const [f] = await Promise.all([ask("code_file", { place: mine.place.id, path, ...(at ? { at } : {}) }), self.ready()]);
        if (!self.el.isConnected) return;
        const none = noText(f, nameOf(path));
        self.host.classList.toggle("away", Boolean(none));
        if (none) return self.message(none);
        self.code.show({ path, text: f.text, plain: true });
        self.code.notes = notesFor(path);
        self.words = "";
        if (line) { const row = self.code.rowOf({ line, side }); self.code.goTo(row); if (word) self.code.mark(row, word); }
        self.where();
      } catch (e) {
        self.host.classList.add("away");
        self.message(older(e) ? olderText(mine.computer) : String(e), button("Try again", fetch));
      } finally { clearTimeout(wait); self.host.querySelector(".wait")?.remove(); }
    };
    self.draw = () => {};
    put({ el: self.el, shown: () => { if (self.code?.doc) self.code.notes = notesFor(path); }, gone: self.close });
    fetch();
  }

  function menu(self, more) {
    const { code } = self;
    const ready = code?.doc && !self.host.classList.contains("away");
    const size = h("b", { "aria-live": "polite" }, String(looks.size));
    const by = (n) => () => { setLooks({ size: Math.max(12, Math.min(26, looks.size + n)) }); size.textContent = String(looks.size); code?.setLook(looks); };
    const toggle = (label, key) => h("label", { class: "check" }, h("span", { class: "grow" }, label), h("input", { type: "checkbox", checked: looks[key], onchange: (e) => { setLooks({ [key]: e.target.checked }); code?.setLook(looks); } }));
    const act = (text, go, drawn) => h("button", { type: "button", class: "option", onclick: go }, drawn && shape(drawn), h("span", { class: "grow" }, text));
    sheet("More", [
      h("div", { class: "text-size" }, h("span", { class: "grow" }, "Text size"), h("button", { type: "button", class: "b", "aria-label": "Smaller text", onclick: by(-1) }, h("small", {}, "A")), size, h("button", { type: "button", class: "b", "aria-label": "Bigger text", onclick: by(1) }, "A")),
      toggle("Line numbers", "numbers"), toggle("Wrap long lines", "wrap"),
      h("div", { class: "list" }, ready && act("Outline of this file", () => outline(self, swap), "outline"), act("Find in the project", () => browse("text", swap), "find"), act("All files", () => browse("files", swap), "files"),
        (more?.() ?? []).filter(([, , yes = true]) => yes && ready).map(([text, go, , stays]) => act(text, stays ? go : async () => { await back(); go(); }))),
    ]);
  }
  function outline(self, put = push) {
    const all = self.code?.doc?.outline ?? [];
    const here = self.code?.around().at(-1);
    if (!all.length) { toast("No functions or parts were found in this file"); if (put === swap) back(); return; }
    const el = sheet("Outline", [h("h2", {}, "In this file"), h("div", { class: "list" }, all.slice(0, 2000).map((o) => h("button", { type: "button", class: "option", "aria-pressed": String(o === here), style: `padding-left:${12 + Math.min(o.depth, 5) * 16}px`, onclick: async () => {
      await back();
      const { doc } = self.code;
      self.code.goTo(self.code.rowOf({ line: o.line, side: doc.gone ? "old" : "new" }), { y: 20 });
      self.where();
    } }, h("span", { class: "grow" }, h("b", {}, o.name, !["part", "rule"].includes(o.kind) && h("em", {}, o.kind))), h("small", {}, String(o.line)))))], { put });
    el.querySelector("[aria-pressed=true]")?.scrollIntoView({ block: "center" });
  }
  function findIn(self) {
    if (!self.code?.doc) return;
    const n = h("span", { class: "n", role: "status" });
    const said = ({ count: all, now: at }) => { n.textContent = box.value ? (all ? `${at} of ${all}` : "None") : ""; };
    const box = h("input", { type: "search", placeholder: "Find in this file", "aria-label": "Find in this file", autocapitalize: "off", autocomplete: "off", spellcheck: "false", autofocus: true, enterkeyhint: "search", oninput: () => said(self.code.find(box.value)), onkeydown: (e) => { if (e.key === "Enter") { said(self.code.seek(1)); box.blur(); } } });
    const el = h("div", { class: "finder", role: "search" }, small("back", "Close", () => back()), box, n, small("up", "Previous", () => said(self.code.seek(-1))), small("down", "Next", () => said(self.code.seek(1))));
    self.bars(true);
    // Not a sheet over the page: the code below it can still be scrolled.
    push({ el, sheet: true, beside: true, gone: () => self.code?.find("") });
  }

  // ---- every file, and the text in them ----

  const trees = new Map();
  function browse(what = "files", put = push) {
    const mine = now;
    if (!mine.place) return;
    const list = h("div", { class: "scroll list" });
    const state = { what, folder: "", files: null, more: false, text: "" };
    const box = h("input", { type: "search", "aria-label": "Search", autocapitalize: "off", autocomplete: "off", spellcheck: "false", enterkeyhint: "search", oninput: () => { state.text = box.value; draw(); if (state.what === "text") later(); }, onkeydown: (e) => { if (e.key === "Enter") { box.blur(); if (state.what === "text") search(); } } });
    const seg = h("div", { class: "seg", role: "group", "aria-label": "Search in" });
    let timer = 0, asked = 0;
    const later = () => { clearTimeout(timer); timer = setTimeout(search, 450); };
    const search = async () => {
      clearTimeout(timer);
      const text = state.text.trim(), mine_ = ++asked;
      if (text.length < 2) return;
      state.hits = null;
      draw();
      try { const found = await ask("code_find", { place: mine.place.id, text, word: false }); if (mine_ === asked) { state.hits = found; state.of = text; draw(); } } catch (e) { if (mine_ === asked) { state.hits = { hits: [], error: String(e) }; draw(); } }
    };
    const changed = new Set((mine.files ?? []).map((f) => f.path));
    const row = (path, inside, act, kind = "") => h("button", { type: "button", class: `option ${kind}`, onclick: act }, inside, changed.has(path) && h("span", { class: "badge changed" }, "changed"));
    const lettered = (path, at) => { const set = new Set(at); const from = path.lastIndexOf("/") + 1; const part = (a, b) => [...path.slice(a, b)].map((c, i) => (set.has(a + i) ? h("mark", {}, c) : c)); return h("span", { class: "grow" }, h("b", {}, part(from, path.length)), h("small", {}, part(0, Math.max(0, from - 1)))); };
    function draw() {
      seg.replaceChildren(...[["files", "Files"], ["text", "In the code"]].map(([v, t]) => h("button", { type: "button", "aria-pressed": String(state.what === v), onclick: () => { state.what = v; draw(); if (v === "text") search(); box.focus(); } }, t)));
      box.placeholder = state.what === "files" ? "Find a file" : "Find text in the project";
      const { files, folder, text } = state;
      if (state.what === "text") {
        if (text.trim().length < 2) return list.replaceChildren(h("p", { class: "soft" }, "Type two letters or more. With a capital letter, capitals count."));
        if (!state.hits) return list.replaceChildren(waitingLines());
        return list.replaceChildren(...(state.hits.error ? [h("p", {}, state.hits.error), button("Try again", search)] : hitList(state.hits, state.of)));
      }
      if (state.error) return list.replaceChildren(h("p", {}, state.error), button("Try again", fetch));
      if (!files) return list.replaceChildren(waitingLines());
      if (text.trim()) {
        const found = fuzzy(text, files);
        return list.replaceChildren(...found.map(({ path, at }) => row(path, lettered(path, at), () => readFile({ path }))), ...(found.length ? [] : [h("p", { class: "soft" }, "No file matches.")]));
      }
      const folders = new Map(), here = [];
      for (const p of files) {
        if (!p.startsWith(folder)) continue;
        const rest = p.slice(folder.length), cut = rest.indexOf("/");
        if (cut < 0) here.push(p); else folders.set(rest.slice(0, cut), (folders.get(rest.slice(0, cut)) ?? 0) + 1);
      }
      const by = (a, b) => a.localeCompare(b, "en", { numeric: true });
      list.replaceChildren(...[
        folder && h("p", { class: "crumbs" }, folder.slice(0, -1).split("/").join(" / ")),
        [...folders].sort(([a], [b]) => by(a, b)).map(([name, n]) => { const path = `${folder}${name}/`; return h("button", { type: "button", class: "option", onclick: () => into(path) }, shape("files"), h("span", { class: "grow" }, h("b", {}, name)), [...changed].some((c) => c.startsWith(path)) && h("span", { class: "badge changed" }, "changed"), h("small", {}, n.toLocaleString("en")), shape("enter")); }),
        here.sort(by).map((p) => row(p, h("span", { class: "grow" }, h("b", {}, nameOf(p))), () => readFile({ path: p }), "leaf")),
        state.more && h("p", { class: "soft" }, "Only the first 20,000 files are listed."),
        !files.length && h("p", { class: "soft" }, "There are no files here."),
      ].flat().filter(Boolean));
    }
    /** A folder is a step of its own, so "back" leads out of it. */
    function into(path) {
      const before = { folder: state.folder, y: list.scrollTop };
      history.pushState({ depth: history.state?.depth ?? 0, code: levels.length + 1 }, "");
      levels.push({ el: h("span"), sheet: true, beside: true, gone: () => { state.folder = before.folder; draw(); list.scrollTop = before.y; } });
      state.folder = path;
      draw();
      list.scrollTop = 0;
    }
    const fetch = async () => {
      const key = JSON.stringify([mine.computer, mine.project, mine.place.id]);
      const old = trees.get(key);
      if (old) Object.assign(state, old);
      state.error = null;
      draw();
      if (old && Date.now() - old.at < MINUTE) return;
      try { const a = await ask("code_tree", { place: mine.place.id }); trees.clear(); trees.set(key, { files: a.files, more: a.more, at: Date.now() }); Object.assign(state, a); } catch (e) { if (state.files) return; state.error = older(e) ? olderText(mine.computer) : String(e); }
      draw();
    };
    put({ el: page("browse", h("header", {}, small("back", "Back", () => back()), h("div", { class: "find" }, shape("find"), box)), seg, list) });
    fetch();
    if (what === "text") box.focus();
  }

  /** Lines that were found, by file. What looks like the definition comes first. */
  function hitList({ hits, more }, word, defining = false) {
    if (!hits.length) return [h("p", { class: "soft" }, `"${word}" is nowhere in this project.`)];
    const made = /\s/.test(word) ? [] : hits.filter((x) => defines(x.text, word, x.path));
    const rest = defining && made.length ? [] : hits.filter((x) => !made.includes(x));
    const text = (line) => {
      const l = line.trim();
      const at = /\p{Lu}/u.test(word) ? l.indexOf(word) : l.toLowerCase().indexOf(word);
      if (at < 0) return l;
      const from = at > 60 ? at - 30 : 0;
      return [from ? "…" : "", l.slice(from, at), h("mark", {}, l.slice(at, at + word.length)), l.slice(at + word.length)];
    };
    const row = (x, name) => h("button", { type: "button", class: `hit-line ${name ? "named" : ""}`, onclick: () => readFile({ path: x.path, line: x.line, word }) }, h("small", {}, name ? `${nameOf(x.path)}, ${x.line}` : String(x.line)), h("code", {}, text(x.text)));
    const files = new Map();
    for (const x of rest) files.set(x.path, [...(files.get(x.path) ?? []), x]);
    return [
      made.length > 0 && [h("h2", {}, "Looks like the definition"), made.map((x) => row(x, true))],
      made.length > 0 && rest.length > 0 && h("h2", {}, `Used ${count(rest.length, "time")}${more ? " or more" : ""}`),
      [...files].map(([path, all]) => [h("h3", {}, nameOf(path), h("small", {}, path.slice(0, -nameOf(path).length - 1))), all.map((x) => row(x))]),
      more && h("p", { class: "soft" }, "There are more. These are the first 300."),
    ].flat(3).filter(Boolean);
  }
  function uses(word, defining = false, put = push) {
    const mine = now;
    const list = h("div", { class: "scroll list" }, waitingLines());
    const look = async () => {
      list.replaceChildren(waitingLines());
      try {
        const found = await ask("code_find", { place: mine.place.id, text: word, word: true });
        if (!list.isConnected) return;
        const made = defining ? found.hits.filter((x) => defines(x.text, word, x.path)) : [];
        if (made.length === 1) return readFile({ path: made[0].path, line: made[0].line, word }, swap);
        list.replaceChildren(...[defining && !made.length && found.hits.length > 0 && h("p", { class: "soft" }, "No line looks like its definition. It may come from a package. This is where it is used:"), ...hitList(found, word, defining)].filter(Boolean));
      } catch (e) { list.replaceChildren(h("p", {}, older(e) ? olderText(mine.computer) : String(e)), button("Try again", look)); }
    };
    put({ el: page("browse", h("header", {}, small("back", "Back", () => back()), h("b", {}, h("code", {}, word))), list) });
    look();
  }

  // ---- for app.js ----

  return {
    open: doing(open), came, card, sign, look,
    get isOpen() { return levels.length > 0; },
    /** Opens what was being read when Forge was closed, for half a day. `first` brings up the project below it. */
    goOn: (first) => {
      let at = null;
      try { at = JSON.parse(localStorage.getItem("code open")); } catch { /* broken */ }
      if (!at || Date.now() - at.at > 12 * 60 * MINUTE || !first(at.computer, at.project)) return;
      open(at.project, at.computer, at);
    },
  };
}
