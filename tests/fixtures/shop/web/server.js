require("http").createServer((q, r) => r.end(JSON.stringify({ api: process.env.API_URL, host: q.headers.host, names: Object.keys(process.env) }))).listen(process.env.PORT || 13000);
