const { Client } = require("pg");
(async () => {
  const db = new Client({ connectionString: process.env.DATABASE_URL });
  await db.connect();
  await db.query("insert into items values ('apple'), ('pear') on conflict do nothing");
  await db.end();
  console.log("seeded");
})();
