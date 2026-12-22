// Stands between a public link and its app, and asks every visitor for the passcode. After that it passes everything on
// as it came, so any web app can be behind it without knowing. share.rs runs it as `node -e <this file> <gate.html>` in
// the project's network.
const http = require("node:http");
const https = require("node:https");
const tls = require("node:tls");
const { randomBytes, timingSafeEqual } = require("node:crypto");
const { pipeline } = require("node:stream");

// CALLED_FROM: the link of a page that calls this app, when this one is its API. See `handle`.
const { PASSCODE, APP_PORT, SECONDS, CALLED_FROM } = process.env;
const PAGE = process.argv.at(-1);
const COOKIE = "__Host-forge";
// Whoever tries six digits this often finds the passcode of one link in ten thousand.
const TRIES = 100;
const MAX_HEADERS = 128 * 1024;
const END = Date.now() + SECONDS * 1000;
// These are about one connection or about this gate, so they end here.
const OWN = new Set(["connection", "expect", "keep-alive", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade", "x-forge-passcode"]);
const SAID = {
  wrong: "That passcode isn't right. Check it and try again.",
  short: "The passcode has six digits.",
  over: "Too many wrong passcodes were typed. Ask for a new link.",
  // The visit comes from this very page, so the passcode was right a moment ago.
  cookies: "This browser didn't keep the passcode. Allow cookies here, or open the link in its own tab.",
};

// Some apps listen on only one of the two, and not every container knows both as localhost.
const HERE = [{ address: "127.0.0.1", family: 4 }, { address: "::1", family: 6 }];
const lookup = (_, options, done) => (options.all ? done(null, HERE) : done(null, HERE[0].address, 4));
const app = { host: "localhost", port: Number(APP_PORT), lookup, autoSelectFamily: true, rejectUnauthorized: false };
const key = randomBytes(32).toString("hex"); // what a browser keeps after the right passcode
let wrong = 0;
let secure = false; // whether the app speaks https on its port

const same = (a, b) => a.length === b.length && timingSafeEqual(Buffer.from(a), Buffer.from(b));
const digits = (typed) => typed.replace(/\D/g, "");
/** Every wrong passcode counts, whoever typed it. */
function right(typed) {
  if (digits(typed).length !== 6 || wrong >= TRIES) return false;
  if (same(digits(typed), PASSCODE)) return true;
  wrong += 1;
  return false;
}

const isOwn = (cookie) => cookie.trim().startsWith(`${COOKIE}=`);
const knows = (req) =>
  (req.headers.cookie ?? "").split(";").some((c) => isOwn(c) && same(c.trim().slice(COOKIE.length + 1), key)) || right(req.headers["x-forge-passcode"] ?? "");
// None and Partitioned: the link also works inside a page of another site.
const cookie = () => `${COOKIE}=${key}; Path=/; Max-Age=${Math.ceil((END - Date.now()) / 1000)}; Secure; HttpOnly; SameSite=None; Partitioned`;

function valid(name, value) {
  try {
    http.validateHeaderName(name);
    http.validateHeaderValue(name, value);
    return true;
  } catch {
    return false;
  }
}

/** The headers of a request or an answer for the other side: order, spelling and repeated ones stay. */
function onward({ headers, rawHeaders }) {
  const out = [];
  for (let i = 0; i < rawHeaders.length; i += 2) {
    const [name, low] = [rawHeaders[i], rawHeaders[i].toLowerCase()];
    const value = low === "cookie" ? rawHeaders[i + 1].split(";").filter((c) => !isOwn(c)).join(";").trim() : rawHeaders[i + 1];
    if (OWN.has(low) || (low === "content-length" && headers["transfer-encoding"]) || (low === "cookie" && !value) || !valid(name, value)) continue;
    out.push(name, value);
  }
  return out;
}

/** A connection of its own for every request: one that is used again may just be closing. */
const toApp = (req, more) =>
  (secure ? https : http).request({ ...app, method: req.method, path: req.url, headers: [...onward(req), ...more], agent: false, insecureHTTPParser: true, maxHeaderSize: MAX_HEADERS });

function text(res, status, words) {
  res.writeHead(status, { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" }).end(`${words}\n`);
}

function pass(req, res, more = []) {
  const up = toApp(req, req.headers["transfer-encoding"] ? ["Transfer-Encoding", "chunked"] : []);
  up.on("response", (answer) => {
    // Cloudflare must keep no copy, which would open without the passcode. It takes this header out again.
    res.writeHead(answer.statusCode, [...onward(answer), "Cloudflare-CDN-Cache-Control", "no-store", ...more]);
    res.flushHeaders();
    pipeline(answer, res, () => {});
  });
  up.on("error", (error) => {
    if (res.headersSent || res.destroyed) return;
    const down = () => text(res, 502, "The app isn't answering right now. Try again in a moment.");
    // An app that speaks only https hangs up on http. Then it is asked again the right way.
    if (secure || !["GET", "HEAD"].includes(req.method) || !/^(ECONNRESET|HPE_)/.test(error.code)) return down();
    const probe = tls.connect(app, () => {
      probe.destroy();
      secure = true;
      pass(req, res, more);
    });
    probe.on("error", down).setTimeout(5000, () => probe.destroy(new Error("no answer")));
  });
  res.on("close", () => up.destroy());
  req.pipe(up);
}

/** What was typed into the page's form, which is sent to the address the visitor wanted. */
async function typed(req) {
  if (req.method !== "POST" || !/^application\/x-www-form-urlencoded/i.test(req.headers["content-type"]) || req.headers["content-length"] > 1000) return null;
  let body = "";
  for await (const part of req) if (body.length < 1000) body += part;
  return new URLSearchParams(body).get("forge-passcode");
}

/** A person gets the page, a program a line of text. */
function ask(req, res, words) {
  if (!req.headers.accept?.includes("text/html")) return text(res, 401, "This link needs its passcode. Open it in a browser, or send the passcode in the header X-Forge-Passcode.");
  const page = wrong >= TRIES ? PAGE.replace(/<form.*<\/form>/s, "") : PAGE;
  res.writeHead(401, {
    "Content-Type": "text/html; charset=utf-8",
    "Cache-Control": "no-store",
    // Without form-action: Chrome would hold it against an app that sends its visitors on to a sign-in elsewhere.
    "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'",
    "X-Robots-Tag": "noindex",
  }).end(page.replace("<!--said-->", wrong >= TRIES ? SAID.over : words));
}

async function handle(req, res) {
  if (knows(req)) return pass(req, res);
  if (CALLED_FROM) {
    // Calls from the shared page can't carry a passcode: it is another site. So only a person who opens this link
    // in a browser is asked, and not one who comes from that page.
    const visit = req.headers["sec-fetch-mode"] ? req.headers["sec-fetch-mode"] === "navigate" : req.headers.accept?.includes("text/html");
    if (!visit) return pass(req, res);
    if (req.headers.referer?.startsWith(`${CALLED_FROM}/`)) return pass(req, res, ["Set-Cookie", cookie()]);
  }
  const code = await typed(req);
  if (code !== null && right(code)) {
    // Back to the address the visitor wanted, but never to another site, which "//name" would be.
    const to = /^\/(?![/\\])[\x21-\x7e]*$/.test(req.url) ? req.url : "/";
    return res.writeHead(303, { Location: to, "Set-Cookie": cookie(), "Cache-Control": "no-store" }).end();
  }
  const words = code !== null ? (digits(code).length === 6 ? SAID.wrong : SAID.short) : req.headers["sec-fetch-site"] === "same-origin" ? SAID.cookies : "";
  ask(req, res, words);
}

const lines = (status, headers) => {
  let out = `HTTP/1.1 ${status} ${http.STATUS_CODES[status] ?? ""}\r\n`;
  for (let i = 0; i < headers.length; i += 2) out += `${headers[i]}: ${headers[i + 1]}\r\n`;
  return Buffer.from(`${out}\r\n`, "latin1");
};

/** WebSockets. From here on Node leaves the connection alone, so it must never carry another request after this one. */
function upgrade(req, socket, head) {
  const refuse = (status) => socket.end(lines(status, ["Connection", "close", "Content-Length", "0"]));
  socket.on("error", () => socket.destroy());
  if (!knows(req) && !CALLED_FROM) return refuse(401);
  const up = toApp(req, ["Connection", "Upgrade", "Upgrade", req.headers.upgrade]);
  up.on("upgrade", (answer, other, rest) => {
    other.on("error", () => other.destroy());
    other.on("close", () => socket.destroy());
    socket.on("close", () => other.destroy());
    socket.write(lines(101, answer.rawHeaders));
    socket.write(rest);
    other.write(head);
    other.pipe(socket).pipe(other);
  });
  up.on("response", (answer) => {
    socket.write(lines(answer.statusCode, [...onward(answer), "Connection", "close"]));
    pipeline(answer, socket, () => {});
  });
  up.on("error", () => refuse(502));
  up.end();
}

// Uploads may take as long as they like. The tunnel keeps its connections for 90 seconds, so it is the one to close them.
const server = http.createServer({ maxHeaderSize: MAX_HEADERS, requestTimeout: 0, keepAliveTimeout: 120_000 }, (req, res) => {
  handle(req, res).catch((error) => {
    console.error(error);
    res.destroy();
  });
});
server.on("upgrade", upgrade);
server.listen(0, "127.0.0.1", () => console.log(`ready on ${server.address().port}`));

// One broken visit must not end the gate for everyone.
process.on("uncaughtException", (error) => console.error(error));
// The link ends on time even when nothing else is left to close it.
setInterval(() => Date.now() >= END && process.exit(), 1000);
