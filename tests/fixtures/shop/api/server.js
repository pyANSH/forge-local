const http = require("http");
const fs = require("fs");
const { Pool } = require("pg");
const Redis = require("ioredis");
const db = new Pool({ connectionString: process.env.DATABASE_URL });
const redis = new Redis(process.env.REDIS_URL);
console.log("starting with key", process.env.API_KEY);
http
  .createServer(async (request, response) => {
    response.setHeader("access-control-allow-origin", "*");
    if (request.url === "/crash") throw new Error("crashed on purpose");
    const items = (await db.query("select count(*)::int as n from items")).rows[0].n;
    const visits = await redis.incr("visits");
    let file = null;
    try { file = fs.readFileSync(".env", "utf8"); } catch {}
    response.end(JSON.stringify({ tenant: process.env.TENANT, items, visits, file, names: Object.keys(process.env), uid: process.getuid() }));
  })
  .listen(process.env.PORT || 18080, "127.0.0.1");
