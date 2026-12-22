/**
 * File-type taxonomy behind the change tree's row icon (DESIGN.md 2.1 line 72
 * 「文件行：类型图标 + 文件名 + 状态列」, restated in the 5.x wireframe at line 1314).
 * Pure and key-based — no React, no icon imports — so the classification is
 * unit-testable on its own (`fileKind.test.ts`) and the component owns only the
 * glyph pairing.
 *
 * ## Why these families and no others
 *
 * A type icon earns its place only by changing what the user does next; otherwise
 * it is decoration of the kind D7's 「实测核对」 rule exists to catch. Three carriers
 * qualify in a change tree:
 *
 * 1. **The diff viewer behaves differently** — `image` is exactly
 *    `ImageFormat` (the UI mirror of Rust `ImageFormatDto`: `png | gif | jpeg |
 *    webp`), the engine's own admitted preview set. An image row opens the
 *    side/wipe/fade viewer instead of a text diff, so this is the one type the
 *    user can act on before clicking.
 * 2. **The file is not meant to be read line-by-line** — `lock` (a package
 *    manager's own output) and `build`/`settings` (project machinery) explain a
 *    huge mechanical diff at a glance.
 * 3. **Which language this is**, for the languages that dominate real
 *    repositories: the set is GitHub's Octoverse projection of monthly
 *    contributors (TypeScript, Python, JavaScript, C#, Java, Shell, PHP, Go,
 *    HCL, C++) plus Rust, the report's fastest-growing mainstream language and
 *    the language of this application's own engine.
 * 4. **The text is machine-shaped** — `data` is a serialization or export format
 *    rather than authored logic, so the reader skims keys instead of tracing
 *    control flow. `data` deliberately excludes `settings`: an extension that is
 *    equally used for content (`json`, `yaml`, `toml`) cannot claim "this is
 *    configuration" on its own, and a wrong icon is worse than a neutral one.
 *
 * ## Why no colour
 *
 * 5.9 assigns hue to the *status* column (M/A/D/R/U/!), which is the tree's real
 *    information; every value on this row would compete with it. Languages whose
 *    glyph-less siblings could only be told apart by a brand colour therefore
 *    share one `code` glyph instead. Widening the taxonomy later is a change to
 *    the component's glyph map, not to these keys — which is why the keys name
 *    *families* rather than icons.
 *
 * ## The fallback is deliberately the old icon
 *
 * An unmapped extension keeps `FileOutlined` — what every row rendered before
 * this module existed. A new build must never make an unfamiliar language look
 * *broken* (`FileUnknownOutlined` reads as an error); it simply has nothing new
 * to say about it yet.
 */

/** Stable, serialisable family keys; see the module header for the boundaries. */
export type FileKind =
  | 'javascript'
  | 'python'
  | 'java'
  | 'ruby'
  | 'webmarkup'
  | 'image'
  | 'prose'
  | 'data'
  | 'lock'
  | 'build'
  | 'settings'
  | 'code'
  | 'generic';

/**
 * Name-exact matches, compared case-sensitively: git paths are case-sensitive, so
 * matching `makefile` as `Makefile` would claim a meaning the repository did not
 * write. These files carry no usable extension, so the name is their only signal.
 */
const KIND_BY_NAME: Readonly<Record<string, FileKind>> = {
  // Git's own per-repository metadata — the highest-value name match in a Git client.
  '.gitignore': 'settings',
  '.gitattributes': 'settings',
  '.gitmodules': 'settings',
  '.mailmap': 'settings',
  '.editorconfig': 'settings',
  // Build machinery that ships without an extension.
  Dockerfile: 'build',
  Containerfile: 'build',
  Makefile: 'build',
  GNUmakefile: 'build',
  'CMakeLists.txt': 'build',
  Rakefile: 'build',
  Gemfile: 'build',
  BUILD: 'build',
  'meson.build': 'build',
  Procfile: 'build',
  // Unextensional prose that every repository carries.
  LICENSE: 'prose',
  COPYING: 'prose',
  AUTHORS: 'prose',
  NOTICE: 'prose',
  README: 'prose',
};

/**
 * Extension table, keyed by lower-case extension without the dot. Per-language
 * sets are the extensions that language's own toolchain reads as source input —
 * not "everything a given editor will open" — which keeps each row honest.
 */
const KIND_BY_EXTENSION: Readonly<Record<string, FileKind>> = {
  // JavaScript family: TypeScript is a superset, and the icon set ships one glyph
  // for both, so they are one family rather than a decorative split. `mts`/`cts`
  // are Node's explicit-ESM/CommonJS TypeScript extensions.
  js: 'javascript',
  jsx: 'javascript',
  mjs: 'javascript',
  cjs: 'javascript',
  ts: 'javascript',
  tsx: 'javascript',
  mts: 'javascript',
  cts: 'javascript',
  py: 'python',
  pyi: 'python',
  pyw: 'python',
  java: 'java',
  rb: 'ruby',
  // Rendered document and stylesheet sources — read as "output", not as logic.
  html: 'webmarkup',
  htm: 'webmarkup',
  css: 'webmarkup',
  scss: 'webmarkup',
  sass: 'webmarkup',
  less: 'webmarkup',
  // Verbatim `ImageFormatDto`: the four formats the engine will preview. `jpg` is
  // the same format under its historical three-letter spelling.
  png: 'image',
  gif: 'image',
  jpg: 'image',
  jpeg: 'image',
  webp: 'image',
  md: 'prose',
  markdown: 'prose',
  mdx: 'prose',
  rst: 'prose',
  adoc: 'prose',
  asciidoc: 'prose',
  txt: 'prose',
  // Machine-readable payloads: a general-purpose serialization or export format,
  // used just as often for content as for configuration. That double life is why
  // they are *not* `settings` — the extension alone cannot claim "this is
  // configuration", so the icon stays neutral and honest.
  json: 'data',
  jsonc: 'data',
  json5: 'data',
  ndjson: 'data',
  yaml: 'data',
  yml: 'data',
  toml: 'data',
  xml: 'data',
  csv: 'data',
  tsv: 'data',
  sql: 'data',
  // Tool configuration: formats whose only purpose is to configure a program, so
  // the extension *can* carry the meaning (`ini` never holds a dataset).
  ini: 'settings',
  properties: 'settings',
  cfg: 'settings',
  conf: 'settings',
  // Glyph-less members of the coverage set above (Octoverse top-10 + Rust).
  cs: 'code',
  csx: 'code',
  go: 'code',
  php: 'code',
  rs: 'code',
  sh: 'code',
  bash: 'code',
  zsh: 'code',
  fish: 'code',
  ps1: 'code',
  psm1: 'code',
  psd1: 'code',
  hcl: 'code',
  tf: 'code',
  tfvars: 'code',
  c: 'code',
  h: 'code',
  cc: 'code',
  cpp: 'code',
  cxx: 'code',
  hpp: 'code',
  hh: 'code',
  hxx: 'code',
};

/**
 * Extensions that always mean "generated by a tool, do not hand-edit", whatever
 * the base name is — the exact-name table below covers the conventional ones,
 * this catches a project's own `*.lock`.
 */
const LOCK_EXTENSIONS: readonly string[] = ['lock', 'lockfile'];

/**
 * Lockfiles by exact name: every entry is the file a specific package manager
 * writes and owns (npm, pnpm, Yarn, Bun, Cargo, Bundler, Poetry, uv, Composer,
 * Elixir, Go). Listed rather than inferred because their extensions differ —
 * `package-lock.json` is JSON, `yarn.lock` is not.
 */
const LOCK_NAMES: readonly string[] = [
  'package-lock.json',
  'npm-shrinkwrap.json',
  'pnpm-lock.yaml',
  'bun.lockb',
  'yarn.lock',
  'Cargo.lock',
  'Gemfile.lock',
  'poetry.lock',
  'uv.lock',
  'composer.lock',
  'mix.lock',
  'go.sum',
];

/** Build/project-file extensions that are unambiguous regardless of base name. */
const BUILD_EXTENSIONS: readonly string[] = [
  'csproj',
  'fsproj',
  'vbproj',
  'vcxproj',
  'sln',
  'gradle',
  'bazel',
  'cmake',
];

/**
 * Suffix rules for the families whose members are named by pattern rather than by
 * one canonical name. Order matters: the first match wins, so a `.lock` check runs
 * before the extension table would read `Cargo.lock` as `data`.
 */
function kindByNameSuffix(name: string): FileKind | null {
  // dotenv's convention: `.env` plus an optional `.<environment>` suffix.
  if (name === '.env' || name.startsWith('.env.')) return 'settings';
  // Tool configuration: `<tool>.config.<ext>` is the convention every bundler and
  // test runner settled on (vite.config.ts, webpack.config.js, jest.config.js),
  // and a bare trailing `.config` is the same signal without a loader extension.
  if (name.includes('.config.') || name.endsWith('.config')) return 'settings';
  if (BUILD_EXTENSIONS.includes(extensionOf(name))) return 'build';
  if (name.endsWith('.lockfile')) return 'lock';
  return null;
}

/** Lower-case extension of a base name, or `''` when the name has none. */
function extensionOf(name: string): string {
  const dot = name.lastIndexOf('.');
  // `dot <= 0` covers both "no dot" and "dot at index 0" (`.gitignore`, where the
  // whole name is the identity and there is no extension to report).
  if (dot <= 0 || dot === name.length - 1) return '';
  return name.slice(dot + 1).toLowerCase();
}

/**
 * The family for one repository path. Takes the repo-relative path so callers pass
 * what they already have (`ChangeTreeNode.path`) and the base-name rule stays
 * internal. Forward slashes are the only separator git reports (the engine
 * normalises Windows separators on read), so a single `lastIndexOf('/')` is exact.
 */
export function fileKindOf(path: string): FileKind {
  const slash = path.lastIndexOf('/');
  const name = slash < 0 ? path : path.slice(slash + 1);
  if (name.length === 0) return 'generic';
  if (LOCK_NAMES.includes(name)) return 'lock';
  const exact = KIND_BY_NAME[name];
  if (exact) return exact;
  const bySuffix = kindByNameSuffix(name);
  if (bySuffix) return bySuffix;
  const extension = extensionOf(name);
  if (extension.length === 0) return 'generic';
  if (LOCK_EXTENSIONS.includes(extension)) return 'lock';
  return KIND_BY_EXTENSION[extension] ?? 'generic';
}
