// The looks of the first Forge app. Runs before the page is drawn, so it never flashes in other colours.
// lines: hairline, strong line, card edge, hover. text: normal, soft, faint. status: good, warning, bad.
const THEMES = {
  dark: { label: "Dark", family: 0, bg: "#0b0c0f", side: "#0f1014", s1: "#14161b", s2: "#1a1d24", s3: "#222630", thumb: "#2a2e38", nav: "#222630", ink: "255 255 255", lines: [0.06, 0.11, 0, 0.05], text: ["#edeef2", "#a1a6b3", "#8a90a0"], status: ["#3dd68c", "#f5b544", "#f2555a"], soft: "14%", code: "#08090c" },
  light: { label: "Light", family: 1, bg: "#f6f6f7", side: "#efeff1", s1: "#ffffff", s2: "#ffffff", s3: "#ecedf0", thumb: "#ffffff", nav: "#ffffff", ink: "16 24 40", lines: [0.08, 0.14, 0.08, 0.045], text: ["#16181d", "#535866", "#646978"], status: ["#0a7a4a", "#8a5a00", "#c42f36"], soft: "10%", code: "#f1f2f4" },
  midnight: { label: "Midnight", family: 0, bg: "#000000", side: "#050506", s1: "#0c0d10", s2: "#131519", s3: "#1c1f25", thumb: "#262a32", nav: "#1c1f25", ink: "255 255 255", lines: [0.07, 0.13, 0.05, 0.055], text: ["#edeef2", "#a1a6b3", "#868c9b"], status: ["#3dd68c", "#f5b544", "#f2555a"], soft: "16%", code: "#050507" },
  dim: { label: "Dim", family: 0, bg: "#1d1f24", side: "#1a1c20", s1: "#24272d", s2: "#2b2e35", s3: "#343840", thumb: "#3d424b", nav: "#343840", ink: "255 255 255", lines: [0.07, 0.12, 0, 0.05], text: ["#e4e6eb", "#b0b5c0", "#a0a6b2"], status: ["#4cd494", "#edb75a", "#f6878a"], soft: "16%", code: "#17191d" },
  sand: { label: "Sand", family: 1, bg: "#f4f0e8", side: "#ece6da", s1: "#fcfaf6", s2: "#fffdfa", s3: "#e7e0d2", thumb: "#fffdfa", nav: "#fcfaf6", ink: "60 42 12", lines: [0.1, 0.16, 0.08, 0.05], text: ["#24211c", "#574f44", "#685f52"], status: ["#2a7238", "#865600", "#b8352e"], soft: "12%", code: "#efe9de" },
  contrast: { label: "High contrast", family: 2, bg: "#000000", side: "#000000", s1: "#0b0b0c", s2: "#121214", s3: "#1e1e21", thumb: "#2c2c30", nav: "#1e1e21", ink: "255 255 255", lines: [0.28, 0.45, 0.28, 0.1], text: ["#ffffff", "#e2e2e6", "#c2c2c8"], status: ["#5beba4", "#ffcb57", "#ff7a7e"], soft: "22%", code: "#000000" },
};
// For each family of themes: accent, hover, accent as text, text on the accent.
const ACCENTS = {
  ember: { label: "Ember", of: [["#ff8a4c", "#ffa06b", "#ffb48a", "#1c0f07"], ["#f0682a", "#f57e45", "#b5470f", "#1c0f07"], ["#ffa066", "#ffb585", "#ffc29e", "#1c0f07"]] },
  ocean: { label: "Ocean", of: [["#5b9bff", "#7aaeff", "#9cc2ff", "#06142b"], ["#2563eb", "#1f5ad8", "#1f55cc", "#ffffff"], ["#7fb0ff", "#9cc2ff", "#b5d0ff", "#06142b"]] },
  lagoon: { label: "Lagoon", of: [["#2cc5d6", "#4dd3e2", "#7fe0ea", "#03181b"], ["#0b7a86", "#0a6f7a", "#096c77", "#ffffff"], ["#4adceb", "#7fe6f0", "#9aedf4", "#03181b"]] },
  orchid: { label: "Orchid", of: [["#e46bd0", "#ec88db", "#f2a6e5", "#25061f"], ["#b0369b", "#a0308d", "#a12f8e", "#ffffff"], ["#f08add", "#f5a7e8", "#f8bfee", "#25061f"]] },
  graphite: { label: "Graphite", of: [["#e4e6eb", "#ffffff", "#e4e6eb", "#111216"], ["#2a2d34", "#3a3e47", "#2a2d34", "#ffffff"], ["#ffffff", "#ffffff", "#ffffff", "#000000"]] },
};
// Code, for each family of themes: keywords, strings, numbers, types, functions, properties, comments, signs.
const CODE = [
  ["#c4a8ff", "#e9bf8b", "#ffa58c", "#7ed3df", "#8fbcff", "#cdd6e8", "#969dad", "#b3b9c6"],
  ["#6f2dbd", "#7d4300", "#9c340f", "#0a6370", "#1b4fc0", "#26344f", "#5a606e", "#4a505e"],
  ["#d9c4ff", "#ffd49c", "#ffbfa8", "#a0e9f2", "#b3d2ff", "#ffffff", "#bcc1cd", "#e2e2e6"],
];
const systemDark = matchMedia("(prefers-color-scheme: dark)");

/** The CSS variables of a look. */
function look(theme, accent) {
  const t = THEMES[theme] ?? THEMES[systemDark.matches ? "dark" : "light"];
  const [main, hover, text, on] = (ACCENTS[accent] ?? ACCENTS.ember).of[t.family];
  const code = Object.fromEntries(["key", "str", "num", "type", "fun", "prop", "note", "sign"].map((name, i) => [`--c-${name}`, CODE[t.family][i]]));
  const ink = (n) => `rgb(${t.ink} / ${t.lines[n]})`;
  return {
    "--bg": t.bg, "--side": t.side, "--s1": t.s1, "--s2": t.s2, "--s3": t.s3, "--thumb": t.thumb, "--nav": t.nav, "--code": t.code,
    "--line": ink(0), "--line-strong": ink(1), "--edge": ink(2), "--hover": ink(3),
    "--text": t.text[0], "--soft": t.text[1], "--faint": t.text[2], "--good": t.status[0], "--warn": t.status[1], "--bad": t.status[2], "--tint": t.soft,
    ...code, "--accent": main, "--accent-hover": hover, "--accent-text": text, "--on-accent": on, "color-scheme": t.family === 1 ? "light" : "dark",
  };
}

const chosen = () => ({ theme: localStorage.getItem("theme") ?? "system", accent: localStorage.getItem("accent") ?? "ember" });
function applyLook() {
  const { theme, accent } = chosen();
  const values = look(theme, accent);
  for (const [name, value] of Object.entries(values)) document.documentElement.style.setProperty(name, value);
  const light = values["color-scheme"] === "light";
  // The window's title bar, and the phone's status bar.
  window.__TAURI__?.window.getCurrentWindow().setTheme(theme === "system" ? null : light ? "light" : "dark").catch(() => {});
  window.ForgePhone?.lightBars(light);
}
systemDark.addEventListener("change", applyLook);
applyLook();
window.forgeLook = { THEMES, ACCENTS, look, chosen, choose: (what, value) => { localStorage.setItem(what, value); applyLook(); } };
