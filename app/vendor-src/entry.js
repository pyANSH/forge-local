// What Forge uses of CodeMirror and Lezer, and the languages it can colour. Made into app/ui/vendor/codemirror.js.
import { StreamLanguage } from "@codemirror/language";
import { cpp } from "@codemirror/lang-cpp";
import { css } from "@codemirror/lang-css";
import { go } from "@codemirror/lang-go";
import { html } from "@codemirror/lang-html";
import { java } from "@codemirror/lang-java";
import { javascript } from "@codemirror/lang-javascript";
import { json } from "@codemirror/lang-json";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { php } from "@codemirror/lang-php";
import { python } from "@codemirror/lang-python";
import { rust } from "@codemirror/lang-rust";
import { sass } from "@codemirror/lang-sass";
import { PostgreSQL } from "@codemirror/lang-sql";
import { vue } from "@codemirror/lang-vue";
import { yaml } from "@codemirror/lang-yaml";
import { svelte } from "@replit/codemirror-lang-svelte";
import { csharp, dart, kotlin, scala } from "@codemirror/legacy-modes/mode/clike";
import { dockerFile } from "@codemirror/legacy-modes/mode/dockerfile";
import { lua } from "@codemirror/legacy-modes/mode/lua";
import { ruby } from "@codemirror/legacy-modes/mode/ruby";
import { shell } from "@codemirror/legacy-modes/mode/shell";
import { swift } from "@codemirror/legacy-modes/mode/swift";
import { toml } from "@codemirror/legacy-modes/mode/toml";

export { EditorState, StateEffect, StateField } from "@codemirror/state";
export { Decoration, EditorView, ViewPlugin, WidgetType } from "@codemirror/view";
export { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
export { highlightTree, tagHighlighter, tags } from "@lezer/highlight";
export { diff, presentableDiff } from "@codemirror/merge";

const mode = (m) => () => StreamLanguage.define(m);
const ts = () => javascript({ typescript: true });
const tsx = () => javascript({ typescript: true, jsx: true });
const jsx = () => javascript({ jsx: true });
const small = { javascript: jsx, js: jsx, jsx, typescript: ts, ts, tsx, json, css, html, python, py: python, rust, rs: rust, go, sh: mode(shell), bash: mode(shell), shell: mode(shell), yaml, toml: mode(toml), sql: () => PostgreSQL };
// Code inside Markdown is coloured too.
const md = () => markdown({ base: markdownLanguage, codeLanguages: (name) => { const l = small[name.toLowerCase()]?.(); return l ? (l.language ?? l) : null; } });

const ENDINGS = {
  ts, mts: ts, cts: ts, tsx, js: jsx, mjs: jsx, cjs: jsx, jsx,
  html, htm: html, xhtml: html, xml: html, svg: html, plist: html, vue, svelte, astro: html,
  css, scss: sass, sass: () => sass({ indented: true }), less: css,
  json, jsonc: jsx, json5: jsx, webmanifest: json, map: json, ipynb: json,
  py: python, pyi: python, rs: rust, go, java, kt: mode(kotlin), kts: mode(kotlin), gradle: mode(kotlin), scala: mode(scala), dart: mode(dart), cs: mode(csharp), swift: mode(swift),
  c: cpp, h: cpp, cc: cpp, cpp, cxx: cpp, hpp: cpp, hh: cpp, ino: cpp, m: cpp, mm: cpp,
  php, rb: mode(ruby), rake: mode(ruby), gemspec: mode(ruby), lua: mode(lua),
  sql: () => PostgreSQL, prisma: ts, graphql: ts, proto: ts,
  yml: yaml, yaml, toml: mode(toml), md, mdx: md, markdown: md,
  sh: mode(shell), bash: mode(shell), zsh: mode(shell), env: mode(shell), dockerfile: mode(dockerFile),
};
const NAMES = { dockerfile: mode(dockerFile), containerfile: mode(dockerFile), gemfile: mode(ruby), rakefile: mode(ruby), "cargo.lock": mode(toml), "uv.lock": mode(toml), "poetry.lock": mode(toml), "tsconfig.json": jsx, makefile: mode(shell), ".gitignore": mode(shell), ".bashrc": mode(shell), ".zshrc": mode(shell) };

/** The language of a file by its name, as an extension for a state. None for what isn't known. */
export function languageOf(path) {
  const name = path.split("/").pop().toLowerCase();
  const known = NAMES[name] ?? (name.startsWith("dockerfile") ? NAMES.dockerfile : ENDINGS[name.split(".").pop()]);
  return known ? known() : [];
}
