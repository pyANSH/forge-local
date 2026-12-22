const { Client } = require("pg");
(async () => {
  const db = new Client({ connectionString: process.env.DATABASE_URL });
  await db.connect();
  await db.query("create table if not exists items (name text primary key)");
  await db.end();
})();
