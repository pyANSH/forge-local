// The whole interface. It holds no rules of its own: what is allowed is decided by the engine it asks.
import { codePages } from "./code.js";

const tauri = window.__TAURI__;
const side = document.querySelector("#side");
const main = document.querySelector("#main");

const at = { phone: false, computer: null, page: "home", project: null, tab: "overview", env: null, pick: null, part: null, errors: false };
let computers = { own: "This computer", computers: [] };
let overview = null;
let jobs = {}; // what a project is doing now, by "computer/project"

// ---- small helpers ----

function h(tag, props, ...inside) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props ?? {})) {
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (v === true) e.setAttribute(k, "");
    else if (v !== false && v != null) e.setAttribute(k, v);
  }
  e.append(...inside.flat(Infinity).filter((x) => x != null && x !== false));
  return e;
}
const SHAPES = {
  grid: '<rect x="1.5" y="1.5" width="5.4" height="5.4" rx="1.4"/><rect x="9.1" y="1.5" width="5.4" height="5.4" rx="1.4"/><rect x="1.5" y="9.1" width="5.4" height="5.4" rx="1.4"/><rect x="9.1" y="9.1" width="5.4" height="5.4" rx="1.4"/>',
  devices: '<path d="M8 12H2.8A1.3 1.3 0 0 1 1.5 10.700V4A1.300 1.300 0 0 1 2.800 2.700h9.400A1.300 1.300 0 0 1 13.500 4v1M5 14.200h3"/><rect x="10" y="7" width="4.700" height="7.500" rx="1.200"/>',
  gear: '<circle cx="8" cy="8" r="4.600"/><circle cx="8" cy="8" r="1.700"/><path d="M8 1v2.400M8 12.600V15M1 8h2.400M12.600 8H15M3.050 3.050l1.700 1.700M11.250 11.250l1.700 1.700M3.050 12.950l1.700-1.700M11.250 4.750l1.700-1.700"/>',
  open: '<path d="M6.500 3.300H3.200A1.200 1.200 0 0 0 2 4.500v8.300A1.200 1.200 0 0 0 3.200 14h8.300a1.200 1.200 0 0 0 1.200-1.200V9.500M14 2 7.700 8.300M9.500 2H14v4.500"/>',
  restart: '<path d="M10.200 2.700a5.700 5.700 0 1 1-5.600.500M7 2l3.200.700L9.400 6"/>',
  stop: '<rect x="3.700" y="3.700" width="8.600" height="8.600" rx="1.600"/>',
  play: '<path d="M4.500 3v10l8.300-5z"/>',
  plus: '<path d="M8 2.500v11M2.500 8h11"/>',
  search: '<circle cx="7" cy="7" r="4.700"/><path d="m10.500 10.500 4 4"/>',
  share: '<circle cx="8" cy="8" r="6.500"/><path d="M1.500 8h13M8 1.500c-4 4-4 9 0 13M8 1.500c4 4 4 9 0 13"/>',
};
/** A drawing from this file, never from anything the engine answered. */
function drawing(inside, props) {
  const e = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  for (const [k, v] of Object.entries({ viewBox: "0 0 16 16", "aria-hidden": "true", ...props })) e.setAttribute(k, v);
  e.innerHTML = inside;
  return e;
}
const shape = (name) => drawing(SHAPES[name], { class: "i" });
const mark = () => drawing('<defs><radialGradient id="ember" cx=".38" cy=".33" r=".75"><stop stop-color="#ffb877"/><stop offset="1" stop-color="#e8562c"/></radialGradient></defs><circle cx="8" cy="8" r="7.500" fill="url(#ember)"/><path fill="#fff" d="m8 3.500.8 4 2 .5-2 .5-.8 4-.8-4-2-.5 2-.5z"/>', {});
const button = (text, act, kind = "", drawn = null) => h("button", { class: `b ${kind}`, type: "button", onclick: act, "data-focus": `b ${text}` }, drawn && shape(drawn), text);
const badge = (text, kind = "") => h("span", { class: `badge ${kind}` }, text);
const pressed = (choices, now, act, label) => h("div", { class: "seg", role: "group", "aria-label": label }, choices.map(([value, text, count]) => h("button", { type: "button", "aria-pressed": String(value === now), "data-focus": `seg ${label} ${value}`, onclick: () => act(value) }, text, count != null && h("small", {}, String(count)))));
const icon = (state) => h("i", { class: `dot ${state}`, "aria-hidden": "true" });

function toast(text) {
  const t = document.querySelector("#toast");
  t.textContent = text;
  t.classList.add("show");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => t.classList.remove("show"), Math.max(3000, text.length * 60));
}

const ask = (op, args = {}, computer = at.computer) => tauri.core.invoke("forge", { computer, op, args });
const own = (op, args) => ask(op, args, null);
const quietly = (work) => async (...a) => { try { return await work(...a); } catch (e) { toast(String(e)); } };
const openPage = quietly((url) => tauri.core.invoke("open_page", { url }));
const copy = quietly(async (text) => { await navigator.clipboard.writeText(text); toast("Copied"); });

/** Runs a longer request and shows its progress. Resolves with its result. */
async function work(project, op, args = {}, computer = at.computer) {
  const key = `${computer}/${project}`;
  const job = (jobs[key] = { op, lines: [], error: null });
  draw();
  try {
    const { job: id } = await ask(op, { project, ...args }, computer);
    for (let misses = 0; ; ) {
      await new Promise((r) => setTimeout(r, 600));
      let now;
      try { now = await ask("job", { id }, computer); misses = 0; } catch (e) { if (++misses > 20) throw e; continue; }
      if (now.lines.length !== job.lines.length || now.lines.at(-1) !== job.lines.at(-1)) { job.lines = now.lines; draw(); }
      if (now.error) throw now.error;
      if ("result" in now) { delete jobs[key]; drawn = ""; await refresh(); return now.result; }
    }
  } catch (e) {
    job.error = String(e);
    drawn = "";
    await refresh();
    throw e;
  }
}
const busy = () => { const j = jobs[`${at.computer}/${at.project}`]; return j && !j.error ? j : null; };

/** Text with its web addresses turned into links. */
function linked(text) {
  return text.split(/(https?:\/\/[^\s"'<>]+)/).map((part, i) => i % 2 ? h("a", { href: "#", onclick: (e) => { e.preventDefault(); openPage(part); } }, part) : part);
}

/** Asks in a dialog. `fields`: [name, label, kind or options, first value]. Resolves with the answers, or null. */
function dialog(title, { text = [], fields = [], yes = "OK", wide = false, only = false } = {}) {
  return new Promise((done) => {
    const inputs = {};
    const rows = fields.map(([name, label, kind = "text", value = ""]) => {
      if (Array.isArray(kind)) {
        inputs[name] = h("select", {}, kind.map(([v, t]) => h("option", { value: v, selected: v === value }, t)));
      } else if (kind === "check") {
        inputs[name] = h("input", { type: "checkbox" });
        inputs[name].checked = Boolean(value);
        return h("label", { class: "check" }, inputs[name], h("span", {}, label));
      } else {
        inputs[name] = h(kind === "long" ? "textarea" : "input", { type: kind === "long" ? null : kind, autocomplete: "off", autocapitalize: "off", spellcheck: "false", class: kind === "long" ? "mono" : null });
        inputs[name].value = value;
      }
      return h("label", {}, h("span", {}, label), inputs[name]);
    });
    const d = h("dialog", { class: wide ? "wide" : null, "aria-label": title });
    const end = (answer) => { d.close(); d.remove(); done(answer); };
    const form = h("form", { onsubmit: (e) => { e.preventDefault(); end(Object.fromEntries(Object.entries(inputs).map(([k, i]) => [k, i.type === "checkbox" ? i.checked : i.value]))); } },
      h("h2", {}, title), [text].flat().filter(Boolean).map((t) => (typeof t === "string" ? h("p", { class: "soft" }, t) : t)), rows,
      h("div", { class: "buttons" }, !only && button("Cancel", () => end(null)), h("button", { class: "b main" }, yes)));
    d.addEventListener("cancel", (e) => { e.preventDefault(); end(null); });
    d.append(form);
    document.body.append(d);
    d.showModal();
    sheet?.front();
  });
}

/** For what can't be undone, and for protected environments: a person types the name. */
async function typed(name, title, text, yes) {
  const a = await dialog(title, { text, fields: [["name", `Type ${name} to confirm`]], yes });
  if (!a) return null;
  if (a.name.trim() !== name) { toast("The name doesn't match, so nothing was done."); return null; }
  return { confirm: name };
}

// ---- questions: what a command on the computer on screen waits for ----

let questions = []; // the oldest first. An older Forge asks at its terminal.
const answered = new Set(); // by their numbers
let sheet = null; // the one on screen: { id, close, front }

/** Over every page and every dialog; a dialog that was being filled in is still there afterwards. */
function showQuestion() {
  const open = questions.filter((q) => !answered.has(q.id));
  // The one that is being read stays, whatever else comes.
  const q = open.find((x) => x.id === sheet?.id) ?? open[0];
  if (q?.id === sheet?.id) return;
  sheet?.close();
  sheet = null;
  if (!q) return;
  const from = at.computer;
  const word = q.typed && h("input", { autocomplete: "off", autocapitalize: "off", spellcheck: "false", oninput: () => ready() });
  // Never the default: no key presses it, and a tap that was meant for the page before comes too early.
  const allow = h("button", { class: `b ${q.danger ? "danger" : "main"}`, type: "button", disabled: true, onkeydown: noKeys, onkeyup: noKeys, onclick: () => answer(q, true, from, word?.value.trim()) }, "Allow");
  let early = true;
  const ready = () => { allow.disabled = early || (word && word.value.trim() !== q.typed); };
  setTimeout(() => { early = false; ready(); }, 1000);
  const name = computers.computers.find((c) => c.key === from)?.name ?? "this computer";
  const d = h("dialog", { class: "ask", "aria-label": q.title, oncancel: (e) => e.preventDefault(), onclose: () => { if (d.open) return; d.remove(); if (sheet?.id === q.id) sheet = null; } },
    // It has the focus first, so no keyboard comes up and nothing is chosen.
    h("h2", { tabindex: "-1", autofocus: true }, q.title),
    h("div", { class: "text" }, said(q.text), h("p", { class: "soft small" }, `Asked by a command in a terminal on ${name}. It may be you or a coding agent:`), h("pre", {}, q.by)),
    word && h("label", {}, h("span", {}, `Type ${q.typed} to confirm`), word),
    h("div", { class: "buttons" }, open.length > 1 && h("span", { class: "soft small grow" }, `${open.length - 1} more after this`), h("button", { class: "b", type: "button", onclick: () => answer(q, false, from) }, "Deny"), allow));
  sheet = { id: q.id, close: () => d.close(), front: () => { d.close(); d.showModal(); } };
  document.body.append(d);
  d.showModal();
}
const noKeys = (e) => { if (e.key === "Enter" || e.key === " ") e.preventDefault(); };

/** Forge's own sentences as they are, and what they quote, which is four spaces in, as code. Nothing in it is a link. */
function said(text) {
  const parts = [];
  for (const line of text.split("\n")) {
    const code = line.startsWith("    ");
    if (parts.at(-1)?.code !== code) parts.push({ code, lines: [] });
    parts.at(-1).lines.push(code ? line.slice(4) : line);
  }
  return parts.map(({ code, lines }) => h(code ? "pre" : "p", {}, lines.join("\n")));
}

async function answer(q, yes, computer, typed) {
  answered.add(q.id);
  showQuestion();
  try {
    await ask("approve", { id: q.id, yes, ...(yes && q.typed ? { typed } : {}) }, computer);
    toast(yes ? "Allowed" : "Denied");
  } catch (e) {
    toast(String(e));
    // It comes back with the next look, if it still waits there.
    questions = questions.filter((x) => x.id !== q.id);
    answered.delete(q.id);
  }
  lookForQuestions();
}
async function lookForQuestions() {
  const { computer } = at;
  const found = await ask("approvals").catch(() => null);
  if (!found || computer !== at.computer) return;
  questions = found;
  showQuestion();
}

// ---- moving around ----

// Reading code has pages of its own, above these.
const code = codePages({ h, drawing, toast, copy, ask, computer: (key) => computers.computers.find((c) => c.key === key)?.name ?? "this computer", redraw: () => { draw(); refresh(); } });

let depth = 0; // pages opened since the first one, so "back" leads there
function go(page, more = {}) {
  Object.assign(at, { page, env: null, tab: "overview", pick: null, part: null, errors: false }, more);
  detail = null;
  logText = null;
  draw();
  if (page === "project") code.look([at.project], at.computer);
  refresh();
  main.scrollTop = 0;
}
// The phone's back button closes a page before it closes Forge.
addEventListener("popstate", (e) => {
  if (code.came(e.state)) return;
  depth = e.state?.depth ?? 0;
  if (depth && at.page === "project") { at.env = null; draw(); } else go("home", { project: null });
});
const deeper = () => history.pushState({ depth: ++depth }, "");
function visit(page, more) {
  if (page === "home") return depth ? history.go(-depth) : go("home", { project: null });
  if (!depth) deeper();
  go(page, more);
}

let detail = null; // the open project: { info, status }
let bypass = null; // bypass mode of the computer on screen: { on, until }. An older Forge knows none.
let activity = null; // what it let through, in the settings
const NEWEST = 100; // of these are shown here
let trouble = null;
let logText = null;

async function refresh() {
  const { computer, project, page } = at;
  try {
    if (at.phone && !computer) { overview = null; draw(); return; }
    const [all, by, act] = await Promise.all([ask("overview"), ask("bypass").catch(() => null), page === "settings" ? ask("activity", { limit: NEWEST + 1 }).catch(() => null) : null]);
    let next = null;
    if (page === "project" && all.projects.some((p) => p.project === project)) {
      // What the parts take, and whether heavy work is limited now. An older Forge knows neither.
      const maybe = (op) => ask(op, { project }).catch(() => null);
      const [info, status, usage, limits] = await Promise.all([ask("project", { project }), ask("status", { project }), at.tab === "overview" ? maybe("usage") : null, maybe("limits")]);
      next = { info, status, usage: status.environment !== "not running" ? usage : null, limits };
      if (at.tab === "logs") await readLog(status);
    }
    if (computer !== at.computer || project !== at.project || page !== at.page) return;
    trouble = null;
    questions = all.approvals ?? [];
    showQuestion();
    const same = drawn === JSON.stringify([all, next, logText, by, act]);
    overview = all;
    detail = next;
    bypass = by;
    activity = act;
    if (!same) draw();
    code.look(page === "project" ? [project] : page === "home" ? all.projects.map((p) => p.project) : [], computer);
  } catch (e) {
    if (computer !== at.computer) return;
    if (trouble !== String(e)) { trouble = String(e); draw(); }
  }
}
let drawn = ""; // what the page on screen shows
let refreshing = false;
setInterval(async () => {
  if (document.hidden || refreshing) return;
  refreshing = true;
  // The page behind a dialog or behind code stays as it is, but a question still comes up.
  await (document.querySelector("dialog:not(.ask)") || code.isOpen ? lookForQuestions() : refresh());
  refreshing = false;
}, 3000);
document.addEventListener("visibilitychange", () => document.hidden || refresh());

async function reloadComputers() {
  computers = await own("computers");
  if (at.phone && !computers.computers.some((c) => c.key === at.computer)) at.computer = computers.computers[0]?.key ?? null;
}

// ---- drawing ----

function draw() {
  // Don't pull a field away from someone who is typing in it.
  if (main.contains(document.activeElement) && ["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement.tagName)) return;
  drawn = JSON.stringify([overview, detail, logText, bypass, activity]);
  const open = new Set([...main.querySelectorAll("details[open]")].map((d) => d.dataset.name));
  const focus = document.activeElement?.dataset?.focus;
  drawSide();
  const page = { home: homePage, project: projectPage, devices: devicesPage, settings: settingsPage }[at.page]();
  const old = main.querySelector(".log");
  const place = old && old.scrollTop + old.clientHeight < old.scrollHeight - 8 ? old.scrollTop : null;
  main.replaceChildren(...[bypassBanner(), page].flat(Infinity).filter(Boolean));
  const log = main.querySelector(".log");
  if (log) log.scrollTop = place ?? log.scrollHeight; // stays at the newest line, unless someone scrolled up to read
  main.querySelectorAll("details").forEach((d) => { if (open.has(d.dataset.name)) d.open = true; });
  if (focus) document.querySelector(`[data-focus="${CSS.escape(focus)}"]`)?.focus();
}

const chooseComputer = (more) => {
  const choices = [...(at.phone ? [] : [["", computers.own]]), ...computers.computers.map((c) => [c.key, c.name])];
  return choices.length > 1 && h("select", { ...more, "aria-label": "Computer", onchange: (e) => { at.computer = e.target.value || null; overview = null; trouble = null; e.target.blur(); visit("home"); } },
    choices.map(([key, name]) => h("option", { value: key, selected: key === (at.computer ?? "") }, name)));
};
const stateOf = (p) => (!p.running ? "" : p.running.up < p.running.all ? "wrong" : "on");

function drawSide() {
  const item = (text, page, drawing, more) => h("button", { class: "item", type: "button", "aria-current": at.page === page || (page === "home" && at.page === "project" && !running.some((p) => p.project === at.project)) ? "page" : null, "data-focus": `side ${text}`, onclick: () => visit(page) }, shape(drawing), h("span", {}, text), more);
  const running = overview?.projects.filter((p) => p.running) ?? [];
  const where = at.computer ? computers.computers.find((c) => c.key === at.computer)?.name : null;
  side.replaceChildren(...[
    h("div", { class: "brand wide-only" }, mark(), "Forge"),
    chooseComputer({ class: "wide-only" }),
    item("Projects", "home", "grid", running.length > 0 && h("span", { class: "count", "aria-label": `${running.length} running` }, String(running.length))),
    item("Devices", "devices", "devices"),
    item("Settings", "settings", "gear"),
    running.length > 0 && h("div", { class: "label wide-only" }, "Running"),
    ...running.map((p) => h("button", { class: "item project wide-only", type: "button", "aria-current": at.page === "project" && at.project === p.project ? "page" : null, "data-focus": `running ${p.project}`, onclick: () => visit("project", { project: p.project }) }, icon(stateOf(p)), h("span", {}, p.project))),
    h("div", { class: "foot wide-only" }, icon(trouble ? "wrong" : overview ? "on" : "wait"), h("span", {}, trouble ? "Can't be reached" : where ? `Running on ${where}` : "Running on this computer")),
  ].filter(Boolean));
}

const list = { show: "all", find: "" };
function homePage() {
  const title = (sub, ...more) => h("div", { class: "top" }, h("div", {}, h("h1", {}, "Projects"), sub && h("div", { class: "state" }, sub)), more);
  const pick = chooseComputer({ class: "narrow", style: "margin-bottom:16px" });
  if (trouble) return [title(), pick, h("div", { class: "card problem" }, h("h2", {}, "Can't show the projects"), h("p", {}, trouble), button("Try again", refresh, "", "restart"))];
  if (at.phone && !at.computer) return [title(), h("div", { class: "card" }, h("h2", {}, "Pair with your computer"), h("p", { class: "soft" }, "On the computer, open Forge, then Devices, then \"Pair a device\". Both need to be on your Tailscale network or your home Wi-Fi."), h("div", { class: "buttons" }, button("Scan the code", scan, "main"), button("Paste it instead", pasteCode)))];
  if (!overview) return [title("Looking…"), pick];
  const problems = overview.problems.map((p) => h("div", { class: "card problem" }, p));
  const all = overview.projects;
  if (!all.length) {
    return [title(), pick, ...problems, h("div", { class: "card" }, h("h2", {}, "Add your first project"), h("p", { class: "soft" }, "Choose its folder. Forge finds the apps in it, and runs the databases they need in Docker."), button("Choose a folder", addProject, "main", "plus")), older.length > 0 && olderCard()];
  }
  const running = all.filter((p) => p.running);
  const shown = all.filter((p) => (list.show === "all" || p.running) && p.project.toLowerCase().includes(list.find.toLowerCase())).sort((a, b) => Boolean(b.running) - Boolean(a.running));
  return [
    title(`${all.length} ${all.length === 1 ? "project" : "projects"} · ${running.length} running`,
      running.length > 1 && button("Stop all", quietly(async () => { await Promise.all(running.map((p) => work(p.project, "stop"))); })), button("Clean up", () => clean(null)), button("Add project", addProject, "main", "plus")),
    pick, ...problems,
    older.length > 0 && olderCard(),
    all.length > 5 && h("div", { class: "top" }, h("div", {}, pressed([["all", "All", all.length], ["running", "Running", running.length]], list.show, (v) => { list.show = v; draw(); }, "Show")),
      h("div", { class: "find" }, shape("search"), h("input", { type: "search", placeholder: "Search", "aria-label": "Search projects", value: list.find, "data-focus": "find", oninput: (e) => { list.find = e.target.value; const end = list.find.length; e.target.blur(); draw(); const box = main.querySelector(".find input"); box.focus(); box.setSelectionRange(end, end); } }))),
    h("div", { class: "projects" }, shown.map((p) => {
      const next = p.last_env ?? (p.envs.length === 1 ? p.envs[0].env : null);
      const state = stateOf(p);
      const doing = jobs[`${at.computer}/${p.project}`];
      const safe = !p.envs.find((e) => e.env === p.running?.env)?.protected;
      return h("div", { class: `row ${state}` },
        h("button", { class: "open", type: "button", "data-focus": `project ${p.project}`, onclick: () => visit("project", { project: p.project }) }, icon(doing && !doing.error ? "wait" : state), h("span", { class: "name" }, p.project), p.running && badge(p.running.env, safe ? "on" : "wrong"), h("span", { class: "state" }, short(p.folder))),
        h("div", { class: "apps" }, p.apps.map((a) => h("span", {}, icon(p.running ? (a.up ? "on" : "wrong") : ""), a.app))),
        h("div", { class: "buttons" }, code.sign(p.project, at.computer), doing && !doing.error ? button("Working…", () => visit("project", { project: p.project }))
          : state === "wrong" ? [button("See why", () => visit("project", { project: p.project }), "bad"), button("Stop", quietly(() => work(p.project, "stop")))]
          : p.running ? [button("Open", quietly(async () => { const a = frontOf((await ask("status", { project: p.project })).apps); if (a) await openApp(p.project, a); else visit("project", { project: p.project }); }), "", "open"), button("Stop", quietly(() => work(p.project, "stop")))]
          : next ? button(`Start ${next}`, () => start(p.project, next, p.envs.find((e) => e.env === next)?.protected), "", "play") : button("Choose environment", () => visit("project", { project: p.project }))));
    }), !shown.length && h("p", { class: "soft" }, "No project matches.")),
  ];
}
/** A folder without the part everyone's folders start with. */
const short = (folder) => folder.replace(/^\\\\wsl(?:\.localhost|\$)\\[^\\]+/i, "").replaceAll("\\", "/").replace(/^(\/home\/[^/]+|\/Users\/[^/]+|[A-Z]:\/Users\/[^/]+)/, "~");
/** The app a person wants to see: the website, not the API behind it. */
const frontOf = (apps) => { const open = apps.filter((a) => a.address); return open.find((a) => /web|front|site|client|ui|app/i.test(a.app) && !/api|server|back/i.test(a.app)) ?? open[0]; };

let older = [];
const olderCard = () => h("div", { class: "card" }, h("h2", {}, `An older Forge is inside ${older[0]}`), h("p", { class: "soft" }, "Move its projects, variables and data here, so this computer has one Forge. \"forge\" in its terminal will then be this one."),
  button("Move them here", quietly(async () => { const moved = await own("move_from_wsl", { distribution: older[0] }); older = []; toast(`Moved ${moved.join(", ")}`); await refresh(); }), "main"));

const start = (project, env, isProtected, more = {}) => press(project, "start", env, isProtected, more);
/** What of a press may push, undo, delete or deploy, by the project on screen: [name, what it runs]. */
function riskyOf(project, op, env, more) {
  const { info, status } = detail ?? {};
  if (!info || info.project !== project) return [];
  // As the start itself does it: what runs in that environment already joins in, and a restart keeps to it.
  const joined = status.environment === env ? status.apps.map((a) => a.app) : [];
  const keeps = joined.length && (op === "init" || more.restart);
  const steps = (only = []) => (info.init ?? []).filter((s) => s.risky && (op === "init" || s.due) && (joined.includes(s.app) || only.includes(s.app) || (!only.length && !keeps))).map((s) => [s.name, `${s.command} in ${s.app}`]);
  if (op === "start" || op === "init") return steps(more.only);
  if (op !== "press") return [];
  if (more.name) {
    const b = info.buttons?.find((x) => x.name === more.name);
    return b ? [...(b.risky ? [[b.name, b.command ? `${b.command} in ${b.app}` : `starts ${b.start.join(", ")}`]] : []), ...(b.command ? [] : steps(b.start))] : [];
  }
  const s = info.apps.find((a) => a.app === more.app)?.scripts?.find((x) => x.name === more.script);
  return s ? [...(s.risky || s.careful ? [[s.name, `${s.text} in ${more.app}`]] : []), ...(s.serves ? steps([more.app]) : [])] : [];
}

/** Does something in an environment with one press, after the typed name when it is protected. What may push, undo,
 * delete or deploy is said first, and runs only after a yes. */
async function press(project, op, env, isProtected, more = {}) {
  const risky = riskyOf(project, op, env, more);
  if (risky.length) {
    const yes = await dialog(risky.length === 1 ? `Run ${risky[0][0]}?` : "Run these?", { text: ["It may push, undo, delete or deploy, so Forge asks every time.", h("pre", {}, risky.map(([n, c]) => `${n}: ${c}`).join("\n"))], yes: "Run it" });
    if (!yes) return;
    more = { ...more, confirm_risky: true };
  }
  let confirm = {};
  if (isProtected) {
    confirm = await typed(env, `${env} is protected`, "It is connected to something that matters. Forge starts it only when a person says so.", "Start");
    if (!confirm) return;
  }
  if (at.project !== project) visit("project", { project });
  at.tab = "overview";
  // A failure stays on the project's page.
  const said = await work(project, op, { env, ...confirm, ...more }).catch(() => null);
  // Only a command that ran once answers with its output.
  if (typeof said === "string") dialog("Done", { text: h("pre", {}, linked(said.trim() || "No output")), only: true, wide: true });
}

/** Everything that takes one press: what an agent or a person set up, then the scripts as they are. */
function buttonsCard(info, env, can) {
  if (!info.buttons) return null; // a computer with an older Forge
  const name = info.project;
  const go = (more) => press(name, "press", env.env, env.protected, more);
  const does = (b) => (b.command ? `${b.command} in ${b.app}` : `Starts ${b.start.map((a) => (b.commands?.[a] ? `${a} with ${b.commands[a]}` : a)).join(", ")}`);
  return h("div", { class: "card" }, h("h2", {}, "Buttons"), h("p", { class: "soft small" }, "Start a server, a group or a command with one press."),
    info.buttons.map((b) => h("div", { class: "row" }, h("div", { class: "grow" }, h("div", { class: "name" }, b.name, marks(b)), h("div", { class: "state" }, [b.about, does(b)].filter(Boolean).join(" · "))),
      button("Edit", () => editButton(info, b, true), "ghost"), can && env && b.heavy && button(b.command ? "Run limited" : "Start limited", () => go({ name: b.name, limited: true }), "ghost"), can && env && button(b.command ? "Run" : "Start", () => go({ name: b.name }), "main", "play"))),
    !info.buttons.length && h("p", { class: "soft" }, "None yet. An agent can read the project and make the ones you need, or make one yourself."),
    h("div", { class: "buttons", style: "margin-top:10px" }, button("Let an agent set them up", () => toAgent(name, env?.env, null), info.buttons.length ? "" : "main"),
      button("New start button", () => editButton(info, { start: info.apps.map((a) => a.app) }), "ghost", "plus"), button("New command button", () => editButton(info, { app: info.apps[0]?.app, command: " " }), "ghost", "plus")),
    info.apps.filter((a) => a.scripts?.length).map((a) => [h("div", { class: "soft small", style: "margin-top:12px" }, `Scripts of ${a.app}`), h("ul", { class: "names mono" }, a.scripts.map((s) => h("li", {}, h("button", { type: "button", title: s.text, disabled: !can || !env, "data-focus": `script ${a.app} ${s.name}`, onclick: () => go({ app: a.app, script: s.name }) }, s.name))))]),
    !env && h("p", { class: "soft small" }, "Create an environment first, below."));
}

/** Small marks on a button or a step: who made it, and what it does to the computer and beyond. */
const marks = (x) => [x.agent && badge("Made for you"), x.heavy && badge("Heavy"), x.risky && badge("Risky", "wrong")];
const HEAVY = "Heavy: it works the computer hard, like a build. Limited while the computer saves power or a game runs";
const RISKY = "Risky: it may push, undo, delete or deploy. You say yes every time, and agents can't run it";

async function editButton(info, b, old) {
  const project = info.project;
  const runs = b.command != null;
  const text = runs ? (b.agent ? "An agent wrote this command, so it runs without your secrets. When you save it here it becomes yours and gets them." : "It runs once and ends, with the code and variables of the app.") : "These apps start together. What runs already keeps running.";
  const gone = () => { document.querySelector("dialog:not(.ask)").dispatchEvent(new Event("cancel")); quietly(async () => { await ask("button_remove", { project, name: b.name }); toast("Deleted"); await refresh(); })(); };
  const a = await dialog(old ? `Edit ${b.name}` : "New button", { text: [text, old && h("p", {}, button("Delete this button", gone, "bad"))], yes: "Save", fields: [
    ["name", "Name", "text", b.name], ["about", "What it does (optional)", "text", b.about],
    ...(runs ? [["app", "In", info.apps.map((x) => [x.app, x.app]), b.app], ["command", "Command, for example npm run build", "text", b.command.trim()]]
      : info.apps.flatMap((x) => [[`start ${x.app}`, `Start ${x.app}`, "check", b.start.includes(x.app)], [`with ${x.app}`, `Command for ${x.app}, when it isn't ${x.run}`, "text", b.commands?.[x.app]]])),
    ["heavy", HEAVY, "check", b.heavy], ["risky", RISKY, "check", b.risky],
  ] });
  if (!a) return;
  const start = info.apps.map((x) => x.app).filter((x) => a[`start ${x}`]);
  const made = { ...(runs ? { about: a.about.trim(), app: a.app, command: a.command.trim() } : { about: a.about.trim(), start, commands: Object.fromEntries(start.map((x) => [x, a[`with ${x}`].trim()]).filter(([, c]) => c)) }), heavy: a.heavy, risky: a.risky };
  await quietly(async () => { await ask("button_set", { project, name: a.name.trim(), button: made, instead_of: old ? b.name : null }); toast("Saved"); await refresh(); })();
}

/** Hands an error, or the setting up of the buttons, to an agent on the computer. */
const toAgent = quietly(async (project, env, error) => {
  toast("Looking for your agents…");
  const found = await ask("agents", { project });
  const words = { claude: "Claude Code, in a terminal on the computer", t3: "T3 Code, in a new thread" };
  const a = await dialog(error ? "Let an agent fix it" : "Let an agent set up the buttons", {
    text: error ? "It gets the error and this project's folder, never your values, and works with Forge until it runs." : "It reads the project, then makes buttons for its servers, groups and commands, and tries them.",
    fields: [["with", "With", [...found.map((f) => [f, words[f] ?? f]), ["copy", "Another agent: copy what to ask"]]], ["note", "Anything it should know (optional)"]], yes: "Go" });
  if (!a) return;
  const answer = await ask("agent", { project, env, error, with: a.with, note: a.note });
  if (answer.text) await copy(answer.text); else toast(answer.said);
});

const TABS = [["overview", "Overview"], ["logs", "Logs"], ["environments", "Environments"], ["sharing", "Sharing"], ["about", "About"]];
function projectPage() {
  const name = at.project;
  if (trouble) return homePage();
  const crumb = h("button", { class: "crumb", type: "button", onclick: () => visit("home") }, "‹ Projects");
  const tabs = h("div", { class: "tabs" }, TABS.map(([tab, text]) => h("button", { type: "button", "aria-current": at.tab === tab ? "page" : null, "data-focus": `tab ${tab}`, onclick: () => { at.env = null; at.tab = tab; draw(); if (tab === "logs") refresh(); } }, text)));
  if (!detail) {
    // The code can be read before the rest is known. It stands where it will stand then, so nothing jumps under a thumb.
    const p = overview?.projects.find((x) => x.project === name);
    const env = p?.last_env ?? p?.envs[0]?.env;
    const wait = (p?.running || env) && button(p.running ? "Open" : `Start ${env}`, () => {});
    if (wait) wait.disabled = true;
    return [crumb, h("div", { class: "top" }, h("div", {}, h("h1", {}, name, p && !p.running && badge("Stopped")), h("div", { class: "state" }, p ? [p.running?.env, short(p.folder)].filter(Boolean).join(" · ") : "Looking…")), wait), tabs, at.tab === "overview" && code.card(name, at.computer), h("p", { class: "soft" }, "Looking…")];
  }
  const { info, status } = detail;
  const running = status.environment !== "not running" ? status.environment : null;
  const doing = busy();
  const failed = jobs[`${at.computer}/${name}`]?.error;
  const known = (env) => info.envs.find((e) => e.env === env);
  const last = overview?.projects.find((p) => p.project === name)?.last_env;
  const pick = known(at.pick) ?? known(running) ?? known(last) ?? info.envs[0];
  const front = running && frontOf(status.apps);
  const broken = running && status.apps.some((a) => a.problem);
  const begin = (env, more) => start(name, env, known(env)?.protected, more);
  // Heavy work is held small now; what runs as usual stays so.
  const l = detail.limits;
  const why = l && (l.power_saver && l.limits.power_saver ? "power saver is on" : l.gaming === true && l.limits.gaming ? "Orbit gaming mode is on" : null);
  const pages = { overview: overviewTab, logs: logsTab, environments: () => (at.env ? envPage() : environmentsTab(info, running, begin)), sharing: sharingTab, about: aboutTab };
  return [
    crumb,
    h("div", { class: "top" }, h("div", {}, h("h1", {}, name, doing ? badge("Working", "warn") : running ? badge(broken ? "Has a problem" : "Running", broken ? "wrong" : "on") : badge("Stopped"), why && badge(`Limited: ${why}`, "warn")), h("div", { class: "state" }, [running, short(info.folder)].filter(Boolean).join(" · "))),
      !doing && front && button("Open", () => openApp(name, front), "main", "open"),
      !doing && running && button("Restart", () => begin(running, { restart: true }), "", "restart"),
      !doing && running && button("Stop", quietly(() => work(name, "stop")), "", "stop"),
      !doing && !running && pick && button(`Start ${pick.env}`, () => begin(pick.env), "main", "play")),
    doing && h("div", { class: "card", role: "status" }, h("h2", {}, `${{ start: "Starting", stop: "Stopping", seed: "Filling the database", press: "Running", init: "Setting up", share: "Sharing", login: "Signing in", save: "Saving", restore: "Going back" }[doing.op] ?? "Working"}…`), h("pre", {}, doing.lines.length ? doing.lines.flatMap((l) => [...linked(l), "\n"]) : "One moment"), doing.op === "press" && button("Stop this", quietly(async () => { await ask("press_stop", { project: name }); toast("Stopping it"); }), "", "stop")),
    failed && h("div", { class: "card problem", role: "alert" }, h("h2", {}, "That didn't work"), h("pre", {}, linked(failed)), h("div", { class: "buttons" }, button("Let an agent fix it", () => toAgent(name, running ?? pick?.env, failed), "main"), button("Close", () => { delete jobs[`${at.computer}/${name}`]; draw(); }))),
    tabs,
    ...[pages[at.tab](info, status, running, pick, begin)].flat(),
  ];
}

function overviewTab(info, status, running, pick, begin) {
  const name = info.project;
  const used = (app) => {
    const u = detail.usage?.find((x) => x.role === "app" && x.part === app);
    return u && `${Math.round(u.cpu)}% CPU · ${u.memory.split(" / ")[0].replace(/([\d.]+)\s*([A-Za-z])/, "$1 $2")}`;
  };
  const see = (part) => { at.tab = "logs"; at.part = part; logText = null; draw(); refresh(); };
  // A group runs without the others.
  const apps = [...status.apps, ...info.apps.filter((a) => !status.apps.some((s) => s.app === a.app)).map((a) => ({ app: a.app, state: "stopped" }))];
  const env = info.envs.find((e) => e.env === running) ?? pick;
  const can = !busy();
  return [
    code.card(name, at.computer),
    h("div", { class: "card" }, h("h2", {}, "Apps"), apps.map((a) => h("div", { class: "row" }, icon(a.state === "stopped" ? "" : a.state === "running" ? "on" : a.state === "starting" ? "wait" : "wrong"),
      h("div", { class: "grow" }, h("div", { class: "name" }, a.app, a.state !== "stopped" && badge(a.state, a.problem ? "wrong" : a.state === "running" ? "on" : "warn"), a.state !== "stopped" && used(a.app) && badge(used(a.app)), a.limited && badge("Limited", "warn")), h("div", { class: "state" }, [a.address && !at.computer && a.address.replace("http://", ""), ((x) => (a.state !== "stopped" && x?.now) || x?.run)(info.apps.find((x) => x.app === a.app)), a.limited && `limited: ${a.limited}`].filter(Boolean).join(" · ")), a.problem && [h("pre", {}, a.problem), button("Let an agent fix it", () => toAgent(name, running, `${a.app} stopped with an error:\n${a.problem}`), "main")]),
      a.address && button("Open", () => openApp(name, a), "", "open"), a.state !== "stopped" && button("Logs", () => see(a.app)), a.state === "stopped" && can && env && button("Start", () => press(name, "start", env.env, env.protected, { only: [a.app] }), "", "play")))),
    buttonsCard(info, env, can),
    running && status.services.length > 0 && h("div", { class: "card" }, h("h2", {}, "Databases and services"), status.services.map((s) => { const [service, rest] = s.split(/: (.*)/); return h("div", { class: "row" }, icon(/stopped/.test(rest) ? "wrong" : "on"), h("div", { class: "grow" }, h("div", { class: "name" }, service), h("div", { class: "state" }, rest)), !/tunnel/.test(rest) && button("Logs", () => see(service))); })),
    h("div", { class: "card" }, h("h2", {}, "Environment"),
      h("p", { class: "soft small" }, pick ? "Which set of variables the project runs with." : "An environment is a set of variables with a name you choose. One without variables runs everything on this computer."),
      info.envs.length > 0 && h("div", { style: "margin-bottom:12px" }, pressed(info.envs.map((e) => [e.env, e.env]), pick.env, (v) => { at.pick = v; draw(); }, "Environment")),
      pick && h("p", { class: "small soft" }, pick.protected && [badge("Protected", "wrong"), " "], summary(pick)),
      h("div", { class: "buttons" }, pick && running && pick.env !== running && button(`Switch to ${pick.env}`, () => { at.pick = null; begin(pick.env); }, "main"),
        pick && button("Variables", () => edit(pick.env)), button("New environment", newEnv, pick ? "ghost" : "main", "plus"))),
    ...(status.notes ?? []).map((n) => h("p", { class: "soft small" }, n)),
  ];
}
const edit = (env) => { deeper(); at.tab = "environments"; at.env = env; draw(); main.scrollTop = 0; };

function environmentsTab(info, running, begin) {
  return h("div", { class: "card" }, h("h2", {}, "Environments"), h("p", { class: "soft small" }, "A set of variables with a name you choose. One without variables runs everything on this computer."),
    info.envs.map((e) => h("div", { class: "row" }, icon(e.env === running ? "on" : ""),
      h("div", { class: "grow" }, h("div", { class: "name" }, e.env, e.env === running && badge("Running", "on"), e.protected && badge("Protected", "wrong")), h("div", { class: "state" }, `${e.variables.length} ${e.variables.length === 1 ? "variable" : "variables"} · ${summary(e)}`)),
      button("Edit", () => edit(e.env)), e.env !== running && button(running ? "Switch" : "Start", () => { at.tab = "overview"; begin(e.env); }))),
    h("div", { style: "margin-top:12px" }, button("New environment", newEnv, "main", "plus")));
}

const partOf = (status) => { const all = [...status.apps.map((a) => a.app), ...status.services.filter((s) => !/tunnel/.test(s)).map((s) => s.split(": ")[0])]; return { all, now: all.includes(at.part) ? at.part : all[0] }; };
async function readLog(status) {
  const { now } = partOf(status);
  const errors = at.errors;
  const text = status.environment === "not running" || !now ? null : (await ask("logs", { project: at.project, part: now, errors })).trim() || "Nothing yet";
  if (at.tab === "logs" && partOf(status).now === now && at.errors === errors) logText = text;
}
function logsTab(info, status, running) {
  if (!running) return h("div", { class: "card" }, h("p", { class: "soft", style: "margin:0" }, "Start the project to see its logs."));
  const { all, now } = partOf(status);
  const change = (more) => { Object.assign(at, more); logText = null; draw(); refresh(); };
  return [
    h("div", { class: "buttons" }, pressed(all.map((p) => [p, p]), now, (part) => change({ part }), "Part"), pressed([[false, "Everything"], [true, "Only errors"]], at.errors, (errors) => change({ errors }), "Lines"), button("Copy", () => copy(logText ?? ""), "ghost")),
    h("pre", { class: "log", tabindex: "0" }, logText ?? "Looking…"),
  ];
}

function sharingTab(info, status, running) {
  const name = info.project;
  if (!running) return h("div", { class: "card" }, h("p", { class: "soft", style: "margin:0" }, "Start the project to share it."));
  const shared = status.shared ?? [];
  return [
    shared.length > 0 && h("div", { class: "card" }, h("h2", {}, "Open links"), shared.map((s) => h("div", { class: "row" }, icon("on"), h("div", { class: "grow" }, linked(s)), button("Copy", () => copy(/https?:\/\/\S+/.exec(s)?.[0] ?? s)))), h("div", { style: "margin-top:12px" }, button("Stop sharing", quietly(() => work(name, "unshare")), "bad"))),
    h("div", { class: "card" }, h("h2", {}, "Share an app"), h("p", { class: "soft small" }, "With every device in your own Tailscale network, paired or not, or with others through a link that asks for a passcode and ends on its own."),
      status.apps.filter((a) => a.address).map((a) => h("div", { class: "row" }, icon(a.state === "running" ? "on" : "wrong"), h("div", { class: "grow name" }, a.app), button("Share", () => share(name, a.app, status.apps), "", "share")))),
  ];
}

function aboutTab(info) {
  const name = info.project;
  return [
    h("div", { class: "card" }, h("h2", {}, "Folder"), h("p", { class: "mono", style: "margin:8px 0 14px;overflow-wrap:anywhere" }, info.folder),
      info.apps.map((a) => h("div", { class: "row" }, h("div", { class: "grow" }, h("div", { class: "name" }, a.app), h("div", { class: "state" }, h("code", {}, a.run), a.needs.length ? ` · needs ${a.needs.join(", ")}` : "")))),
      h("div", { style: "margin-top:12px" }, button("Look for apps again", quietly(async () => { await work(name, "add", { path: info.folder, name, apps: info.apps.map((a) => a.app) }); toast("Up to date"); }), "", "restart"))),
    info.init && h("div", { class: "card" }, h("h2", {}, "After a fresh clone"), h("p", { class: "soft small" }, "Steps that run by themselves before a start, when what they make is missing. Packages are installed anyway."),
      info.init.map((s) => h("div", { class: "row" }, h("div", { class: "grow" }, h("div", { class: "name" }, s.name, marks({ heavy: s.heavy, risky: s.risky })), h("div", { class: "state" }, h("code", {}, s.command), ` in ${s.app}`)), badge(s.due ? "Runs at the next start" : "Done", s.due ? "warn" : "on"))),
      h("div", { class: "buttons", style: "margin-top:10px" }, button("Let an agent work it out", () => toAgent(name, info.envs.find((e) => !e.protected)?.env, null)))),
    info.init && !busy() && h("div", { class: "card" }, h("div", { class: "row", style: "padding:0" }, h("div", { class: "grow" }, h("div", { class: "name" }, "Free disk space"), h("div", { class: "state" }, "Deletes packages, build output and caches. The next start brings them back.")), button("Clean up", () => clean(name)))),
    h("div", { class: "card" }, h("div", { class: "row", style: "padding:0" }, h("div", { class: "grow" }, h("div", { class: "name" }, "Remove from Forge"), h("div", { class: "state" }, "Forge forgets the project and its variables. The folder and its code stay where they are.")),
      button("Remove", quietly(async () => { const c = await typed(name, `Remove ${name}`, `Forge forgets the project and deletes the variables saved for all of its environments. Its folder and local data stay.${(info.vaulted ?? []).length ? ` These .env files are only in Forge and are deleted with it: ${info.vaulted.map((v) => v.path).join(", ")}. To keep them, put them back first.` : ""}`, "Remove"); if (c) { await ask("remove", { project: name, ...c }); visit("home"); } }), "bad"))),
  ];
}
const summary = (e) => {
  const remote = e.services.filter((s) => s.place === "remote").map((s) => s.service);
  return remote.length ? `real ${remote.join(", ")}` : "everything local";
};

function envPage() {
  const { info, status } = detail;
  const project = info.project;
  const e = info.envs.find((x) => x.env === at.env);
  if (!e) return null;
  const live = status.environment === e.env;
  const change = quietly(async (op, args = {}, done = live ? "Saved. Restart to use it." : "Saved") => { await ask(op, { project, env: e.env, ...args }); toast(done); await refresh(); });
  const appChoices = [["*", "Every app"], ...info.apps.map((a) => [a.app, a.app])];
  const groups = appChoices.map(([app, label]) => [app, label, e.variables.filter((v) => v.app === app)]).filter((g) => g[2].length);
  return [
    h("button", { class: "crumb", type: "button", onclick: () => history.back() }, `‹ Environments / ${e.env}`),
    h("div", { class: "card" }, h("h2", {}, "Variables"),
      groups.length ? groups.map(([app, label, list]) => [h("div", { class: "soft small" }, label), h("ul", { class: "names mono" }, list.map((v) => h("li", {}, h("button", { type: "button", onclick: () => setVariable(change, app, v.name, appChoices) }, v.name))))]) : h("p", { class: "soft" }, "None yet. The apps use their example values and local services."),
      h("p", { class: "soft small" }, "Values are sealed. Forge never shows them again, also not here."),
      h("div", { class: "buttons" }, button("Add one", () => setVariable(change, "*", null, appChoices), "main", "plus"))),
    h("div", { class: "card" }, h("h2", {}, "Files and the vault"), h("p", { class: "soft small" }, "A .env file in, the values out as one, or the project's own .env files sealed and out of its folder."),
      (info.vaulted ?? []).length > 0 && h("p", { class: "soft small" }, `In the vault: ${info.vaulted.map((v) => v.env ? `${v.path} (${v.env})` : v.path).join(", ")}`),
      h("div", { class: "buttons" }, button("Import", () => importText(project, e, appChoices)), button("Export", () => exportValues(project, e, appChoices)),
        button("Move .env files into the vault", () => moveFiles(project)), (info.vaulted ?? []).length > 0 && button("Put files back", () => putBack(project)))),
    e.services.length > 0 && h("div", { class: "card" }, h("h2", {}, "Services"), h("p", { class: "soft small" }, "Automatic: local, unless the variables lead somewhere else."),
      e.services.map((s) => h("div", { class: "row" }, h("div", { class: "grow" }, s.service, h("div", { class: "state" }, s.place === "remote" ? "remote" : "local")),
        h("select", { "aria-label": `Where ${s.service} runs`, onchange: (x) => { const place = x.target.value; x.target.blur(); change("env_service", { service: s.service, place }); } }, [["auto", "Automatic"], ["local", "Always local"], ["remote", "Always remote"]].map(([v, t]) => h("option", { value: v, selected: v === (s.chosen ? s.place : "auto") }, t)))))),
    h("div", { class: "card" }, h("h2", {}, "Local data"),
      live && button(e.seed ? "Fill it again" : "Fill the database", () => seed(project, e, info)), " ",
      button("Save a restore point", quietly(async () => { const a = await dialog("Save a restore point", { text: live ? "The project stops while its data is copied." : "", fields: [["name", "Name, for example before-import"]], yes: "Save" }); if (a) { await work(project, "save", { env: e.env, name: a.name.trim() }); toast("Saved"); } })),
      e.seed && h("p", { class: "soft small", style: "margin-top:10px" }, "Fills it with ", h("code", {}, e.seed.command), ` in ${e.seed.app}`),
      e.points.map((p) => h("div", { class: "row" }, h("div", { class: "grow" }, p), button("Go back to it", quietly(async () => { const c = await typed(e.env, `Go back to ${p}`, `The current local data of ${e.env} is replaced. The project stops.`, "Replace"); if (c) { await work(project, "restore", { env: e.env, name: p, ...c }); toast("Restored"); } }))))),
    h("div", { class: "card" }, h("details", { "data-name": "aws" }, h("summary", {}, "Real AWS account"),
      h("p", { class: "soft" }, e.aws ? `Uses the AWS profile ${e.aws} (${e.region ?? "us-east-1"})${e.tunnels.length ? `, with tunnels ${e.tunnels.join(", ")}` : ""}.` : "Off. Only needed when the apps talk to a real AWS account."),
      h("div", { class: "buttons" }, button("Change", async () => { const a = await dialog("Real AWS account", { text: "A profile of the AWS command line on that computer. Leave it empty to use none.", fields: [["profile", "Profile", "text", e.aws ?? ""], ["region", "Region", "text", e.region ?? "us-east-1"]], yes: "Save" }); if (a) change("env_aws", a); }),
        e.aws && button("Sign in", quietly(async () => { await work(project, "login", { env: e.env }); toast("Signed in"); })))),
      h("details", { "data-name": "more" }, h("summary", {}, "Name, protection, delete"),
        h("label", { class: "check" }, h("input", { type: "checkbox", checked: e.protected, onchange: async (x) => { const on = x.target.checked; x.target.blur(); const c = on ? {} : await typed(e.env, `Unprotect ${e.env}`, "It will start and share without asking.", "Unprotect"); if (c) await change("env_protect", { on, ...c }, "Saved"); draw(); } }), h("span", {}, "Protected: only a person can start it, and it is never shared")),
        h("div", { class: "buttons" }, button("Rename", async () => { const a = await dialog("Rename", { fields: [["to", "New name", "text", e.env]], yes: "Rename" }); if (a) { const to = a.to.trim(); await quietly(async () => { await ask("env_rename", { project, env: e.env, to }); at.env = to; await refresh(); })(); } }),
          button("Delete", quietly(async () => { const c = await typed(e.env, `Delete ${e.env}`, "Its variables, local data and restore points are deleted for good.", "Delete"); if (c) { await ask("env_remove", { project, env: e.env, ...c }); history.back(); await refresh(); } }), "bad")))),
  ];
}

/** Asks which saved values that differ are replaced: a box for each, or all at once. `items`: [id, words]. Resolves with the ids, or null. */
async function whichToReplace(text, items, yes) {
  const all = (on) => () => document.querySelectorAll("dialog[open] label.check input").forEach((i) => { i.checked = on; });
  const a = await dialog("Replace saved values?", { text: [text, h("div", { class: "buttons" }, button("Replace all", all(true)), button("Keep all", all(false)))], fields: items.map(([id, words]) => [`r:${id}`, `Replace ${words}`, "check"]), yes });
  return a && items.map(([id]) => id).filter((id) => a[`r:${id}`]);
}

/** A pasted .env file, and then the values that differ from those saved. */
const importText = quietly(async (project, e, appChoices) => {
  const a = await dialog("Import a .env file", { text: "Values that are saved already with another value are asked about first.", fields: [["app", "For", appChoices], ["text", "Content", "long"]], yes: "Next" });
  if (!a) return;
  const args = { project, env: e.env, ...a };
  const look = await ask("env_import_look", args);
  let replace = "none";
  if (look.conflicts.length) {
    replace = await whichToReplace(`${look.new.length} new. These have another value in ${e.env} already. The ticked ones are replaced, the others keep the value Forge has.`, look.conflicts.map((n) => [n, n]), "Save");
    if (!replace) return;
  }
  toast(await ask("env_import", { ...args, replace }));
  await refresh();
});

/** The values as .env text, shown and copied on this phone. */
const exportValues = quietly(async (project, e, appChoices) => {
  const a = await dialog(`Export ${e.env}`, { text: "As .env text, with every value as it is.", fields: [["app", "For", appChoices]], yes: "Next" });
  if (!a) return;
  const c = e.protected ? await typed(e.env, `${e.env} is protected`, "Its values need your confirmation.", "Export") : {};
  if (!c) return;
  const made = await ask("env_export", { project, env: e.env, ...a, ...c });
  await copy(made.text);
  dialog(`${made.count} values of ${e.env}`, { text: ["It holds the real values: keep it out of git and chats.", h("pre", {}, made.text), h("div", { class: "buttons" }, button("Copy", () => copy(made.text)))], only: true, wide: true, yes: "Close" });
});

/** Moves the project's .env files into the vault: first the files, then what differs. */
const moveFiles = quietly(async (project) => {
  const look = await ask("env_vault_look", { project });
  if (!look.files.length) { toast(`There are no .env files in the folder of ${project}`); return; }
  const title = "Move .env files into the vault";
  const list = h("pre", {}, look.files.map((f) => `${f.path}  →  ${f.env}${f.new_env ? " (new)" : ""}, ${f.apps.includes("*") ? "every app" : f.apps.join(", ")}${f.before ? ", in place of the one moved before, which is then gone" : ""}`).join("\n"));
  if (look.tracked.length) {
    const are = look.tracked.length === 1 ? "is" : "are";
    dialog(title, { text: [`${look.tracked.join(", ")} ${are} in git, so the values are in its history anyway, and moving them wouldn't take them out of there. Take them out of git first (git rm --cached ${look.tracked.join(" ")}), and change the values that matter.`, list], only: true, wide: true, yes: "Close" });
    return;
  }
  const differ = look.conflicts.length;
  if (!(await dialog(title, { text: [`Their values are sealed into these environments: ${look.new} new, ${look.same} the same already${differ ? `, ${differ} with another value` : ""}. Each file is kept as it was, sealed, and then deleted from the folder.`, list], yes: differ ? "Next" : "Move", wide: true }))) return;
  let replace = "none";
  if (differ) {
    replace = await whichToReplace("These have another value in Forge already. The ticked ones are replaced, the others keep the value Forge has. Then the files are moved.", look.conflicts.map((c) => [c.id, `${c.name} in ${c.env}${c.app === "*" ? "" : `, ${c.app}`}`]), "Move");
    if (!replace) return;
  }
  const said = await ask("env_vault", { project, replace });
  await refresh();
  dialog("In the vault", { text: ["\"Put files back\" writes them into the folder again, as they were.", h("pre", {}, said.join("\n"))], only: true, wide: true });
});

/** Writes the files that were moved into the vault back into the folder. */
const putBack = quietly(async (project) => {
  const stored = await ask("env_revert_look", { project });
  const there = stored.some((f) => f.there && !f.same);
  const a = await dialog("Put files back", {
    text: ["Written into the folder again and taken out of the vault. The values stay in Forge.", h("pre", {}, stored.map((f) => `${f.path}${f.there && !f.same ? "  (a file with other content is there now)" : ""}`).join("\n"))],
    fields: [["current", "With the values Forge has now. The files as they were are then deleted for good", "check"], ...(there ? [["force", "Replace the files that are there now", "check"]] : [])],
    yes: "Put back",
  });
  if (!a) return;
  // The values come out, so a protected environment needs its name; with several of them, the project's.
  const guarded = [...new Set(stored.filter((f) => f.protected).map((f) => f.env))];
  const c = guarded.length ? await typed(guarded.length > 1 ? project : guarded[0], `${guarded.join(" and ")} ${guarded.length > 1 ? "are" : "is"} protected`, "Its values need your confirmation.", "Put back") : {};
  if (!c) return;
  toast((await ask("env_revert", { project, current: a.current, force: Boolean(a.force), ...c })).join(". "));
  await refresh();
});

async function setVariable(change, app, name, apps) {
  const a = await dialog(name ? `Replace ${name}` : "Add a variable", { fields: [...(name ? [] : [["name", "Name"], ["app", "For", apps, app]]), ["value", "Value", "password"]], text: name ? h("p", {}, button("Delete this variable", () => { document.querySelector("dialog:not(.ask)").dispatchEvent(new Event("cancel")); change("env_unset", { app, name }, "Deleted"); }, "bad")) : [], yes: "Save" });
  if (a) change("env_set", { app: a.app ?? app, name: (a.name ?? name).trim(), value: a.value });
}

async function newEnv() {
  const a = await dialog("New environment", { fields: [["env", "Name, for example demo or client-a"], ["text", "Its .env file (optional)", "long"]], yes: "Create" });
  if (!a) return;
  await quietly(async () => {
    const env = a.env.trim();
    await ask("env_add", { project: at.project, env });
    if (a.text.trim()) toast(await ask("env_import", { project: at.project, env, text: a.text }));
    await refresh();
  })();
}

const seed = quietly(async (project, e, info) => {
  const a = await dialog("Fill the local database", { text: "Runs once now, and is remembered. It never runs on a remote database.", fields: [["app", "In", info.apps.map((x) => [x.app, x.app]), e.seed?.app ?? info.apps[0]?.app], ["command", "Command", "text", e.seed?.command ?? "npm run seed"]], yes: "Run" });
  if (!a) return;
  const confirm = e.protected ? await typed(e.env, `${e.env} is protected`, "Running a command there needs your confirmation.", "Run") : {};
  if (!confirm) return;
  const said = await work(project, "seed", { ...a, ...confirm });
  dialog("Done", { text: h("pre", {}, said || "No output"), only: true, wide: true });
});

const openApp = quietly(async (project, a) => {
  window.ForgePhone?.stayConnected();
  await openPage(at.computer ? (await ask("open", { project, app: a.app })).address : a.address);
});

const share = quietly(async (project, app, apps) => {
  const others = apps.map((a) => a.app).filter((a) => a !== app);
  const a = await dialog(`Share ${app}`, { fields: [
    ["how", "With", [["tailscale", "All devices in my Tailscale network"], ["public", "Anyone with the link and passcode (Cloudflare)"]]],
    ["minutes", "A public link ends after", [["60", "1 hour"], ["240", "4 hours"], ["1440", "1 day"]]],
    ...others.map((o) => [`with ${o}`, `It needs ${o} too`, "check", true]),
  ], yes: "Share" });
  if (!a) return;
  const links = await work(project, "share", { app, public: a.how === "public", minutes: Number(a.minutes), with: others.filter((o) => a[`with ${o}`]) });
  dialog("Shared", { only: true, yes: "Close", text: links.map((l) => h("div", { class: "row" }, h("div", { class: "grow" }, l.app, h("div", { class: "small" }, linked(l.link))), button("Copy", () => copy(l.link)))) });
});

const addProject = quietly(async () => {
  let path = "";
  for (;;) {
    const at_ = await ask("folders", { path });
    const next = await new Promise((done) => {
      const pick = (p) => { document.querySelector("dialog:not(.ask)")?.remove(); done({ go: p }); };
      const name = (f) => (path ? f.split(/[/\\]/).filter(Boolean).pop() : f);
      dialog(path ? "Choose the project's folder" : "Where is the project?", { wide: true, yes: path ? "Use this folder" : "Go there", fields: [["path", "Folder, or a git address to clone", "text", at_.path]], text: h("div", { style: "max-height:44vh;overflow:auto" },
        path && h("div", { class: "row" }, button("Up", () => pick(at_.parent ?? ""))), at_.folders.map((f) => h("div", { class: "row" }, h("button", { class: "b link", type: "button", onclick: () => pick(f) }, name(f))))) }).then((a) => done(a ? { use: a.path.trim() } : null));
    });
    if (!next) return;
    if ("go" in next) { path = next.go; continue; }
    if ((next.use !== at_.path || !path) && !/^(https?:|ssh:|git@)/.test(next.use)) { path = next.use; continue; }
    path = next.use;
    return add(/^(https?:|ssh:|git@)/.test(path) ? { address: path } : { path });
  }
});

/** A longer request that belongs to no project's page. */
const aside = async (op, args) => { try { return await work("", op, args); } finally { delete jobs[`${at.computer}/`]; } };

/** Looks which projects are in a folder, or clones an address first, and adds the chosen ones. */
async function add(what) {
  toast(what.address ? "Cloning…" : "Looking for apps…");
  let look;
  try { look = await aside("look_in", what); } catch (e) {
    // A Forge from before this one is on that computer.
    if (!what.path || !/unknown request/.test(e)) throw e;
    look = { found: [{ name: "", path: what.path, apps: [], env_files: [] }], old: true };
  }
  let found = look.found.filter((f) => !f.known);
  if (!found.length && look.found.length === 1) return visit("project", { project: look.found[0].known });
  if (!found.length) throw look.found.length ? "All projects in there are in Forge already." : `No app was found in ${short(look.path)}. An agent can describe it in a forge.toml file.`;
  const files = found.flatMap((f) => f.env_files.map((e) => (found.length > 1 ? `${f.name}/${e}` : e)));
  let env_files = false;
  if (found.length > 1 || files.length) {
    const a = await dialog(found.length > 1 ? `${found.length} projects are in there` : `Add ${found[0].name}`, { yes: "Add", text: found.length > 1 ? "Choose the ones you want in Forge. Nothing is started." : `Apps: ${found[0].apps.join(", ")}`,
      fields: [...(found.length > 1 ? found.map((f) => [f.path, `${f.name} (${f.apps.join(", ")})`, "check"]) : []),
        ...(files.length ? [["env files", `Take over the variables in ${files.slice(0, 4).join(", ")}${files.length > 4 ? ` and ${files.length - 4} more` : ""}`, "check", true]] : [])] });
    if (!a) return;
    if (found.length > 1) found = found.filter((f) => a[f.path]);
    env_files = Boolean(a["env files"]);
  }
  let last = null;
  for (const f of found) {
    const put = (apps) => aside(look.old ? "add" : "import", { path: f.path, apps, ...(look.old ? {} : { env_files }) });
    try { last = await put(); } catch (e) {
      const many = /apps found: (.*?)\. Choose/.exec(String(e));
      if (!many) { if (found.length === 1) throw e; toast(`${f.name}: ${e}`); continue; }
      const names = many[1].split(", ");
      const a = await dialog(f.name ? `Which apps of ${f.name}?` : "Which apps?", { text: "There are many in this folder. Choose the ones you want to run.", fields: names.map((n) => [n, n, "check"]), yes: "Add" });
      if (a && names.some((n) => a[n])) last = await put(names.filter((n) => a[n]));
    }
  }
  if (last && found.length === 1) visit("project", { project: last.project });
}

/** Shows what can be made again and deletes what the user chooses. `of`: one project, or everything. */
const clean = quietly(async (of) => {
  const size = (bytes) => (bytes >= 1048576000 ? `${(bytes / 1073741824).toFixed(1)} GB` : `${Math.round(bytes / 1048576)} MB`);
  const total = (items) => items.reduce((sum, i) => sum + i.bytes, 0);
  toast("Measuring…");
  const items = await aside("clean_look", { of });
  if (!items.length) return toast("There is nothing to clean up");
  const lines = new Map();
  for (const i of items) {
    const words = !of && i.usual ? i.project || "Packages of former projects" : `${!of && i.project ? `${i.project}: ` : ""}${i.name} (${i.about})`;
    lines.set(words, [...(lines.get(words) ?? []), i]);
  }
  const rows = [...lines].sort(([, a], [, b]) => b[0].usual - a[0].usual || total(b) - total(a));
  const a = await dialog(`${size(total(items.filter((i) => i.usual)))} can be freed`, { wide: true, yes: "Delete", text: "Packages, build output and caches. They come back at the next start. Code, .env files and the databases of your projects stay.",
    fields: rows.map(([words, all], n) => [String(n), `${size(total(all))}  ${words}`, "check", all[0].usual]) });
  const chosen = a ? rows.filter((_, n) => a[n]).flatMap(([, all]) => all) : [];
  if (!chosen.length) return;
  const sure = chosen.every((i) => i.usual) ? {} : await typed("delete", "Some of it can't be made again", "Files with keys or databases, or the data of former projects, are among what you chose.", "Delete for good");
  if (!sure) return;
  const end = await aside("clean", { of, ids: chosen.map((i) => i.id), ...sure });
  toast([`${end.freed} freed`, ...end.kept].join(". "));
});

// ---- bypass mode: of the computer on screen ----

const clock = (at) => new Date(at * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const LIFTS = ["For that time, agents may:", "• run risky commands, buttons and set-up steps (push, undo, delete, deploy)", "• press in environments connected to real services", "• run commands they wrote with the environment's variables, when they ask to run them"];
const NEVER = ["It never lifts:", "• protected environments: their name is still typed by a person", "• migrations and seeds: still only on local databases", "• public links: still closed to real data", "• secret values: agents still see variable names only"];

const setBypass = quietly(async (minutes) => {
  bypass = await ask("bypass_set", { minutes });
  toast(bypass.on ? `Bypass mode is on until ${clock(bypass.until)}` : "Bypass mode is off");
  draw();
  refresh();
});
const turnOnBypass = quietly(async () => {
  const a = await dialog("Turn on bypass mode?", { wide: true, yes: "Turn on",
    text: [h("p", { class: "soft" }, LIFTS.flatMap((l, i) => [i ? h("br") : null, l])), h("p", { class: "soft" }, NEVER.flatMap((l, i) => [i ? h("br") : null, l])), "A command that has the variables can print them, so turn it on for agents you trust with them. Everything it lets through is listed under Activity."],
    fields: [["minutes", "For how long", [["60", "1 hour"], ["240", "4 hours"], ["1440", "24 hours"]], "60"]] });
  if (a) await setBypass(Number(a.minutes));
});

/** Across every page while bypass mode is on. */
const bypassBanner = () => bypass?.on && bypass.until && h("div", { class: "card banner", role: "status" },
  h("div", { class: "row" }, h("div", { class: "grow" }, h("b", {}, `Bypass mode for agents, until ${clock(bypass.until)}`)), button("End now", () => setBypass(null))));

function bypassCard() {
  if (!bypass) return null;
  const all = activity ?? [];
  return [h("div", { class: "card" }, h("h2", {}, "Agents: bypass mode"),
      h("p", { class: "soft" }, bypass.on ? `On until ${clock(bypass.until)}. Agents may do what otherwise waits for you; it ends by itself.` : "For a while you choose, agents may do what otherwise waits for you to press it."),
      h("p", { class: "soft" }, "When a command there needs you, it asks here and in the Forge window."),
      h("div", { class: "buttons" }, bypass.on ? button("End now", () => setBypass(null), "bad") : button("Turn on", turnOnBypass))),
    h("div", { class: "card" }, h("h2", {}, "Activity"), h("p", { class: "soft" }, "What agents did in bypass mode, and when it was turned on or off."),
      all.length ? all.slice(0, NEWEST).map((a) => h("div", { class: "row" }, h("div", { class: "grow" }, a.what, h("div", { class: "state" }, [clock(a.at), a.project].filter(Boolean).join(" · "))))) : h("p", { class: "soft" }, "Nothing yet."),
      all.length > NEWEST && h("p", { class: "soft" }, `Only the newest ${NEWEST} are here. The Forge window shows them all.`))];
}

// ---- devices and settings: always about this device itself ----

let devices = null;
function devicesPage() {
  const top = h("div", { class: "top" }, h("h1", {}, "Devices"));
  const controlled = h("div", { class: "card" }, h("h2", {}, at.phone ? "Computers this phone controls" : "Other computers you control from here"),
    computers.computers.map((c) => h("div", { class: "row" }, h("div", { class: "grow" }, c.name), button("Forget", quietly(async () => { await own("forget", { key: c.key }); if (at.computer === c.key) { at.computer = null; overview = null; } await reloadComputers(); draw(); })))),
    h("div", { class: "buttons", style: "margin-top:10px" }, at.phone && button("Scan a code", scan, "main"), button(at.phone ? "Paste a code" : "Add a computer", pasteCode)));
  if (at.phone) return [top, controlled];
  if (!devices) { loadDevices(); return [top, controlled]; }
  const d = devices;
  const set = quietly(async (op, on) => { try { await own(op, { on }); } finally { await loadDevices(); } });
  const toggle = (label, on, act, off) => h("label", { class: "check" }, h("input", { type: "checkbox", checked: on, disabled: off, onchange: (e) => { e.target.blur(); act(e.target.checked); } }), h("span", {}, label));
  return [top,
    h("div", { class: "card" }, h("h2", {}, "Let my devices control this computer"),
      h("p", { class: "soft" }, "Phones and other computers that you pair can start, stop and open your projects. They connect directly and encrypted, on Tailscale or your home Wi-Fi, never over the internet at large."),
      toggle("On", d.on, (on) => set("device_access", on)),
      d.on && toggle(`The network I'm on now is my home network${d.router ? ` (router ${d.router})` : ""}`, d.home === true, (on) => set("home", on), d.home == null),
      d.on && h("p", { class: "soft small" }, d.addresses.length ? `Reachable at ${d.addresses.join(" and ")}` : "This computer is on no network now."),
      d.on && button("Pair a device", offer, "main")),
    d.devices.length > 0 && h("div", { class: "card" }, h("h2", {}, "Paired devices"), d.devices.map((x) => h("div", { class: "row" }, h("div", { class: "grow" }, x.name, h("div", { class: "state" }, `last seen ${new Date(x.seen * 1000).toLocaleString()}`)), button("Remove", quietly(async () => { await own("remove_device", { key: x.key }); await loadDevices(); }), "bad")))),
    controlled];
}
const loadDevices = quietly(async () => { devices = await own("devices"); if (at.page === "devices") draw(); });

const offer = quietly(async () => {
  const { text, rows } = await own("offer");
  const n = rows.length;
  const path = rows.flatMap((r, y) => [...r].map((c, x) => (c === "1" ? `M${x + 3} ${y + 3}h1v1h-1z` : ""))).join("");
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", `0 0 ${n + 6} ${n + 6}`);
  svg.setAttribute("class", "qr");
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", "Pairing code");
  const p = document.createElementNS("http://www.w3.org/2000/svg", "path");
  p.setAttribute("d", path);
  p.setAttribute("fill", "#000");
  p.setAttribute("shape-rendering", "crispEdges");
  svg.append(p);
  await dialog("Pair a device", { only: true, yes: "Done", text: ["In Forge on the phone, choose \"Scan the code\". It works once, for ten minutes. Whoever has it can control this computer.", svg, h("p", {}, button("Copy the code for another computer", () => copy(text)))] });
  await loadDevices();
});

const ownName = () => (/; ([^;)]+?)(?: Build\/[^)]*)?(?:; wv)?\) /.exec(navigator.userAgent)?.[1] ?? (/iPhone|iPad/.exec(navigator.userAgent)?.[0] || "Phone")).slice(0, 40);
const pairWith = async (code) => {
  const key = await own("pair", { code, ...(at.phone ? { name: ownName() } : {}) });
  await reloadComputers();
  Object.assign(at, { computer: key });
  overview = null;
  trouble = null;
  toast("Paired");
  go("home", { project: null });
};
const scan = quietly(async () => {
  const scanner = tauri.barcodeScanner;
  let allowed = await scanner.checkPermissions();
  if (allowed !== "granted") allowed = await scanner.requestPermissions();
  if (allowed !== "granted") throw "Forge needs the camera to scan the code. You can also paste it.";
  const { content } = await scanner.scan({ windowed: false, formats: [scanner.Format.QRCode] });
  await pairWith(content);
});
const pasteCode = quietly(async () => {
  const a = await dialog("Add a computer", { text: "On that computer: Forge, Devices, \"Pair a device\", then copy the code.", fields: [["code", "Code"]], yes: "Pair" });
  if (a) await pairWith(a.code);
});

function lookCard() {
  const { THEMES, ACCENTS, look, chosen, choose } = window.forgeLook;
  const now = chosen();
  const set = (what, value) => { choose(what, value); draw(); };
  const css = (values) => Object.entries(values).map(([k, v]) => `${k}:${v}`).join(";");
  return h("div", { class: "card" }, h("h2", {}, "Look"),
    h("div", { class: "looks", role: "group", "aria-label": "Theme" }, [["system", { label: "System" }], ...Object.entries(THEMES)].map(([key, t]) => h("button", { type: "button", "aria-pressed": String(key === now.theme), "data-focus": `look ${key}`, onclick: () => set("theme", key) },
      h("div", { class: "mini", style: `--picked:var(--accent);${css(look(key, now.accent))}` }, h("i"), h("span", {}, h("b"), h("u"), h("u"))), t.label))),
    h("div", { class: "accents", role: "group", "aria-label": "Accent color" }, "Accent color", Object.entries(ACCENTS).map(([key, a]) => h("button", { type: "button", title: a.label, "aria-label": a.label, "aria-pressed": String(key === now.accent), "data-focus": `accent ${key}`, style: `background:${look(now.theme, key)["--accent"]}`, onclick: () => set("accent", key) })), h("span", { class: "soft" }, ACCENTS[now.accent]?.label)));
}

let settings = null;
function settingsPage() {
  const top = [h("div", { class: "top" }, h("h1", {}, "Settings")), lookCard(), bypassCard()];
  if (at.phone) return top;
  if (!settings) { quietly(async () => { settings = await own("settings"); if (at.page === "settings") draw(); })(); return top; }
  const s = settings;
  const place = quietly(async (value) => {
    await own("run_in", { place: value });
    if (value.startsWith("wsl:")) await own("connect_wsl", { distribution: value.slice(4) });
    settings = null;
    toast("Saved. It counts for projects you add from now on.");
    draw();
  });
  const choices = [["", "Where their files are (WSL and Windows both)"], ...s.distributions.map((d) => [`wsl:${d}`, `Always in WSL: ${d}`]), ["windows", "Always in Windows (needs Docker Desktop)"]];
  return [...top,
    s.windows && h("div", { class: "card" }, h("h2", {}, "Where projects run"), h("p", { class: "soft" }, "Forge is installed once, here on Windows. It uses the Docker of the place you choose."),
      h("select", { "aria-label": "Where projects run", onchange: (e) => { e.target.blur(); place(e.target.value); } }, choices.map(([v, t]) => h("option", { value: v, selected: v === s.run_in }, t)))),
    s.windows && s.distributions.length > 0 && h("div", { class: "card" }, h("h2", {}, "In a WSL terminal"), h("p", { class: "soft" }, "Makes the command \"forge\" there, also for coding agents, this same Forge."),
      h("div", { class: "buttons" }, s.distributions.map((d) => button(`Set up ${d}`, quietly(async () => { await own("connect_wsl", { distribution: d }); toast(`"forge" in ${d} is this Forge now`); }))))),
    h("div", { class: "card" }, h("h2", {}, "Coding agents"), h("p", { class: "soft" }, "They can start projects and read logs, but see variable names only."), h("pre", {}, "claude mcp add forge -- forge mcp")),
    h("p", { class: "soft small" }, `Forge ${overview?.version ?? ""}. Values are sealed with a key in the ${s.key_place}.`)];
}

// ---- begin ----

at.phone = (await own("device")).phone;
await quietly(reloadComputers)();
draw();
refresh();
code.goOn((computer, project) => {
  if (computer !== at.computer) { if (!computers.computers.some((c) => c.key === computer)) return false; at.computer = computer; }
  visit("project", { project });
  return true;
});
if (!at.phone) own("older").then((found) => { older = found; if (found.length) draw(); }).catch(() => {});
