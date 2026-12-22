// The passcode gate in front of different kinds of apps: node --test tests/gate.mjs
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { randomBytes, createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import https from "node:https";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";

const read = (name) => readFileSync(new URL(`../src/${name}`, import.meta.url), "utf8");
const [GATE, PAGE] = [read("gate.js"), read("gate.html")];
const CODE = "048213";
const HTML = { accept: "text/html,*/*" };
const undo = [];
after(() => undo.forEach((f) => f()));

const listen = (server, host = "127.0.0.1") => new Promise((done) => server.listen(0, host, () => { undo.push(() => { server.closeAllConnections?.(); server.close(); }); done(server.address().port); }));

async function gate(port, more = {}) {
  const child = spawn(process.execPath, ["-e", GATE, PAGE], { env: { PATH: process.env.PATH, PASSCODE: CODE, APP_PORT: String(port), SECONDS: "60", CALLED_FROM: "", ...more } });
  undo.push(() => child.kill());
  let said = "";
  child.stderr.on("data", (d) => { said += d; });
  const at = await new Promise((done, failed) => {
    child.stdout.on("data", (d) => done(Number(/ready on (\d+)/.exec(d)?.[1])));
    child.on("exit", () => failed(new Error(said)));
  });
  return { at, child, said: () => said };
}

/** One request, raw enough to see every header. */
function ask(at, path = "/", { method = "GET", headers = {}, body } = {}) {
  return new Promise((done, failed) => {
    const req = http.request({ host: "127.0.0.1", port: at, path, method, headers, agent: false, maxHeaderSize: 200_000 }, async (res) => {
      const parts = [];
      try { for await (const p of res) parts.push(p); } catch (e) { return failed(e); }
      done({ status: res.statusCode, headers: res.headers, raw: res.rawHeaders, body: Buffer.concat(parts) });
    });
    req.on("error", failed);
    req.end(body);
  });
}
const form = (code) => ({ method: "POST", headers: { ...HTML, "content-type": "application/x-www-form-urlencoded" }, body: `forge-passcode=${encodeURIComponent(code)}` });
async function enter(at, path = "/") {
  const r = await ask(at, path, form(CODE));
  assert.equal(r.status, 303);
  return { r, cookie: r.headers["set-cookie"][0].split(";")[0] };
}

/** Says what it got. */
let hits = 0;
const echo = http.createServer(async (q, r) => {
  hits += 1;
  const parts = [];
  for await (const p of q) parts.push(p);
  const body = Buffer.concat(parts);
  r.setHeader("Set-Cookie", ["a=1; Path=/", "b=2"]);
  r.setHeader("X-Long", "x".repeat(20_000));
  r.end(JSON.stringify({ method: q.method, url: q.url, headers: q.headers, size: body.length, hash: createHash("sha256").update(body).digest("hex") }));
});

const echoes = await listen(echo);

test("nothing of the app is seen before the passcode", async () => {
  const { at } = await gate(echoes);
  const before = hits;
  const page = await ask(at, "/secret?x=1", { headers: HTML });
  assert.equal(page.status, 401);
  assert.match(page.body.toString(), /Enter the passcode/);
  assert.equal(page.headers["cache-control"], "no-store");
  for (const method of ["GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "HEAD"]) assert.equal((await ask(at, "/api", { method })).status, 401, method);
  for (const headers of [{ cookie: "__Host-forge=" }, { cookie: `__Host-forge=${"0".repeat(64)}` }, { cookie: `__Host-forge=${CODE}` }, { "x-forge-passcode": "111111" }, { "x-forge-passcode": "" }]) assert.equal((await ask(at, "/", { headers })).status, 401);
  assert.equal(hits, before);
});

test("the right passcode opens the page the visitor wanted", async () => {
  const { at } = await gate(echoes);
  assert.match((await ask(at, "/", form("111111"))).body.toString(), /isn't right/);
  assert.match((await ask(at, "/", form("12"))).body.toString(), /six digits/);
  const { r, cookie } = await enter(at, "/deep/page?x=1&y=2");
  assert.equal(r.headers.location, "/deep/page?x=1&y=2");
  assert.match(r.headers["set-cookie"][0], /Secure; HttpOnly/);
  assert.equal((await ask(at, "/", { ...form("048 213") })).status, 303);
  for (const path of ["//evil.example/x", "/\\evil.example"]) assert.equal((await ask(at, path, form(CODE))).headers.location, "/");
  const got = JSON.parse((await ask(at, "/a%20b?q=%2F", { headers: { cookie: `mine=1; ${cookie}; other=2` } })).body);
  assert.equal(got.url, "/a%20b?q=%2F");
  assert.equal(got.headers.cookie, "mine=1; other=2");
  const program = JSON.parse((await ask(at, "/", { headers: { "x-forge-passcode": CODE } })).body);
  assert.equal(program.headers["x-forge-passcode"], undefined);
});

test("a hundred wrong tries lock it, and visitors who are in stay in", async () => {
  const { at } = await gate(echoes);
  const { cookie } = await enter(at);
  for (let i = 0; i < 100; i++) await ask(at, "/", i % 2 ? form("999999") : { headers: { "x-forge-passcode": "999999" } });
  const page = await ask(at, "/", form(CODE));
  assert.equal(page.status, 401);
  assert.match(page.body.toString(), /Ask for a new link/);
  assert.doesNotMatch(page.body.toString(), /<form/);
  assert.equal((await ask(at, "/", { headers: { "x-forge-passcode": CODE } })).status, 401);
  assert.equal((await ask(at, "/", { headers: { cookie } })).status, 200);
});

test("uploads, long headers, repeated cookies and every method arrive whole", async () => {
  const { at } = await gate(echoes);
  const { cookie } = await enter(at);
  const body = randomBytes(12_000_000);
  const hash = createHash("sha256").update(body).digest("hex");
  for (const headers of [{ "content-length": body.length }, { "transfer-encoding": "chunked" }]) {
    const r = await ask(at, "/up", { method: "POST", headers: { cookie, ...headers }, body });
    assert.equal(JSON.parse(r.body).hash, hash);
    assert.deepEqual(r.headers["set-cookie"], ["a=1; Path=/", "b=2"]);
    assert.equal(r.headers["x-long"].length, 20_000);
  }
  for (const method of ["PUT", "PATCH", "DELETE", "OPTIONS"]) assert.equal(JSON.parse((await ask(at, "/", { method, headers: { cookie } })).body).method, method);
  assert.equal((await ask(at, "/", { method: "HEAD", headers: { cookie } })).body.length, 0);
  // A form of the app itself, even one that looks like the gate's.
  const own = await ask(at, "/login", { ...form("111111"), headers: { ...form("1").headers, cookie } });
  assert.equal(JSON.parse(own.body).size, "forge-passcode=111111".length);
});

test("streams arrive piece by piece, and end when the visitor leaves", async () => {
  let left;
  const gone = new Promise((done) => { left = done; });
  const app = http.createServer((q, r) => { r.writeHead(200, { "content-type": "text/event-stream" }); r.write("data: 1\n\n"); q.on("close", left); });
  const { at } = await gate(await listen(app));
  const { cookie } = await enter(at);
  await new Promise((done, failed) => {
    const req = http.get({ host: "127.0.0.1", port: at, headers: { cookie } }, (res) => res.once("data", (d) => { assert.equal(d.toString(), "data: 1\n\n"); req.destroy(); done(); }));
    req.on("error", failed);
  });
  await gone;
});

/** Raw bytes to and from the gate. */
const raw = (at, text, enough) => new Promise((done, failed) => {
  const s = net.connect(at, "127.0.0.1", () => s.write(text));
  let got = "";
  s.on("data", (d) => { got += d.toString("latin1"); if (enough(got, s)) { s.destroy(); done(got); } });
  s.on("close", () => done(got));
  s.on("error", failed);
  undo.push(() => s.destroy());
});
const upgrade = (more = "") => `GET /ws HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: abc\r\n${more}\r\n`;

test("WebSockets need the passcode too, and then flow both ways", async () => {
  let opened = 0;
  const app = http.createServer((q, r) => r.end("no"));
  app.on("upgrade", (q, s) => {
    if (q.url !== "/ws") return s.end("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
    opened += 1;
    s.write("HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: yes\r\n\r\nhello");
    s.on("data", (d) => s.write(`echo ${d}`));
    s.on("error", () => {});
  });
  const { at } = await gate(await listen(app));
  assert.match(await raw(at, upgrade(), () => false), /^HTTP\/1.1 401/);
  assert.equal(opened, 0);
  const { cookie } = await enter(at);
  let sent = false;
  const got = await raw(at, upgrade(`Cookie: ${cookie}\r\n`), (g, s) => { if (g.includes("hello") && !sent) { sent = true; s.write("ping"); } return g.includes("echo ping"); });
  assert.match(got, /^HTTP\/1.1 101[\s\S]*Sec-WebSocket-Accept: yes[\s\S]*helloecho ping$/);
  assert.match(await raw(at, upgrade(`Cookie: ${cookie}\r\n`).replace("/ws", "/no"), () => false), /^HTTP\/1.1 404/);
});

test("two requests in one can't slip past", async () => {
  const { at } = await gate(echoes);
  const before = hits;
  const got = await raw(at, `POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /inside HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n`, () => false);
  assert.doesNotMatch(got, /HTTP\/1.1 200/);
  await raw(at, "GET /a HTTP/1.1\r\nHost: x\r\n\r\nGET /b HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n", () => false);
  assert.equal(hits, before);
});

test("old, IPv6-only and stopped apps", async () => {
  const old = net.createServer((s) => { s.on("error", () => {}); s.once("data", () => s.end("HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\nold app")); });
  let g = await gate(await listen(old));
  let cookie = (await enter(g.at)).cookie;
  assert.equal((await ask(g.at, "/", { headers: { cookie } })).body.toString(), "old app");
  const six = http.createServer((q, r) => r.end("six"));
  const port = await listen(six, "::1").catch(() => null);
  if (port) {
    g = await gate(port);
    cookie = (await enter(g.at)).cookie;
    assert.equal((await ask(g.at, "/", { headers: { cookie } })).body.toString(), "six");
  }
  const free = await listen(net.createServer());
  undo.at(-1)();
  g = await gate(free);
  cookie = (await enter(g.at)).cookie;
  assert.equal((await ask(g.at, "/", { headers: { cookie } })).status, 502);
});

test("an app that speaks only https", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "gate-"));
  undo.push(() => rmSync(dir, { recursive: true }));
  const made = spawnSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "k", "-out", "c", "-days", "1", "-subj", "/CN=localhost"], { cwd: dir });
  if (made.status !== 0) return t.skip("no openssl");
  const app = https.createServer({ key: readFileSync(join(dir, "k")), cert: readFileSync(join(dir, "c")) }, (q, r) => r.end("sealed"));
  const { at } = await gate(await listen(app));
  const { cookie } = await enter(at);
  for (const method of ["GET", "POST"]) assert.equal((await ask(at, "/", { method, headers: { cookie } })).body.toString(), "sealed", method);
});

test("an API shared along with a page answers its calls, and asks people", async () => {
  const from = "https://page.trycloudflare.com";
  const { at } = await gate(echoes, { CALLED_FROM: from });
  assert.equal((await ask(at, "/items", { headers: { origin: from, "sec-fetch-mode": "cors" } })).status, 200);
  assert.equal((await ask(at, "/items", { method: "OPTIONS", headers: { origin: from } })).status, 200);
  assert.equal((await ask(at, "/", { headers: HTML })).status, 401);
  assert.equal((await ask(at, "/", { headers: { ...HTML, "sec-fetch-mode": "navigate" } })).status, 401);
  assert.equal((await ask(at, "/", { headers: { ...HTML, referer: "https://page.trycloudflare.com.evil.example/" } })).status, 401);
  const came = await ask(at, "/oauth", { headers: { ...HTML, "sec-fetch-mode": "navigate", referer: `${from}/` } });
  assert.equal(came.status, 200);
  assert.ok(came.headers["set-cookie"].some((c) => c.startsWith("__Host-forge=")));
  assert.equal(came.headers["set-cookie"].length, 3);
});

test("it ends on time and says nothing secret", async () => {
  const { child, said } = await gate(echoes, { SECONDS: "1" });
  await new Promise((done) => child.on("exit", done));
  assert.equal(said(), "");
});
