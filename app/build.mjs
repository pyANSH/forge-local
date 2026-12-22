// Builds the installers for this computer's system: node app/build.mjs [--target <target>] --formats nsis|dmg|deb,appimage
// The command line program goes beside the window, so one installation has both.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const app = dirname(fileURLToPath(import.meta.url));
const root = dirname(app);
const option = (name) => (process.argv.includes(name) ? process.argv[process.argv.indexOf(name) + 1] : undefined);
const run = (program, args) => execFileSync(program, args, { cwd: root, stdio: "inherit", shell: process.platform === "win32" });
const host = /host: (\S+)/.exec(execFileSync("rustc", ["-vV"], { encoding: "utf8" }))[1];
const target = option("--target") ?? host;
const universal = target === "universal-apple-darwin";
const parts = universal ? ["aarch64-apple-darwin", "x86_64-apple-darwin"] : [target];
const folder = process.env.CARGO_TARGET_DIR ?? join(root, "target");
const built = join(folder, target, "release");

for (const part of parts) {
  run("cargo", ["build", "--release", "--locked", "-p", "forge", "-p", "forge-app", "--bins", "--target", part]);
}
if (universal) {
  mkdirSync(built, { recursive: true });
  for (const name of ["forge", "forge-app"]) run("lipo", ["-create", "-output", join(built, name), ...parts.map((p) => join(folder, p, "release", name))]);
}

const icon = (name) => join(app, "icons", name);
const config = {
  name: "forge",
  productName: "Forge",
  version: /^version = "(.*)"/m.exec(readFileSync(join(root, "Cargo.toml"), "utf8"))[1],
  identifier: "app.forge.desktop",
  publisher: "forge",
  description: "Run any project in any environment",
  category: "DeveloperTool",
  targetTriple: target,
  binariesDir: built,
  outDir: join(built, "bundle"),
  binaries: [{ path: "forge-app", main: true }, { path: "forge" }],
  icons: ["32x32.png", "128x128.png", "128x128@2x.png", "icon.icns", "icon.ico"].map(icon),
  nsis: { installMode: "currentUser", installerIcon: icon("icon.ico"), preinstallSection: readFileSync(join(app, "windows/extra.nsh"), "utf8") },
  // Opened while the window starts, so nothing else would ask for them.
  deb: { depends: ["libc6", "libegl1", "libgl1", "libxkbcommon0", "libxkbcommon-x11-0", "xdg-utils"] },
  macos: { minimumSystemVersion: "11.0" },
};
const file = join(built, "packager.json");
rmSync(config.outDir, { recursive: true, force: true });
writeFileSync(file, JSON.stringify(config, null, 2));
run("npx", ["--yes", "@crabnebula/packager@0.11", "--config", file, "--formats", option("--formats")]);
// The packager names the installer after the program in it. People look for "Forge".
for (const name of readdirSync(config.outDir)) {
  const better = name.replace(/^forge(-app)?_/i, "Forge_");
  if (better !== name) renameSync(join(config.outDir, name), join(config.outDir, better));
}
