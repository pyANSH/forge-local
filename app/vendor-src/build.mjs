// Makes app/ui/vendor/codemirror.js again: npm ci && npm run build
import { build } from "esbuild";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";

const out = new URL("../ui/vendor/", import.meta.url);
const made = await build({
  entryPoints: ["entry.js"], absWorkingDir: import.meta.dirname, bundle: true, minify: true, format: "esm", target: ["chrome100", "safari15"],
  legalComments: "none", metafile: true, write: false, banner: { js: "// CodeMirror and Lezer, MIT. Made by app/vendor-src/build.mjs, the licences are in LICENSES.txt." },
});
writeFileSync(new URL("codemirror.js", out), made.outputFiles[0].contents);

// Only of the packages whose code is really in it.
const inside = Object.entries(Object.values(made.metafile.outputs)[0].inputs).filter(([, i]) => i.bytesInOutput).map(([path]) => /node_modules\/((?:@[^/]+\/)?[^/]+)/.exec(path)?.[1]);
const notes = [...new Set(inside)].filter(Boolean).sort().map((name) => {
  const folder = new URL(`node_modules/${name}/`, import.meta.url);
  const { version, license } = JSON.parse(readFileSync(new URL("package.json", folder)));
  const file = readdirSync(folder).find((f) => /^licen[cs]e/i.test(f));
  return { title: `${name} ${version}`, text: file ? readFileSync(new URL(file, folder), "utf8").trim() : license };
});
const same = Map.groupBy(notes, (n) => n.text);
writeFileSync(new URL("LICENSES.txt", out), [...same].map(([text, all]) => `${all.map((n) => n.title).join("\n")}\n\n${text}\n`).join("\n----------------------------------------\n\n"));
console.log(`${Math.round(made.outputFiles[0].contents.length / 1024)} KB, ${notes.length} packages`);
