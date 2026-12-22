/**
 * File path to highlight.js language id (DESIGN.md D234).
 *
 * Every id returned here is one of the 194 grammars the lazy highlight.js
 * bundle registers (highlight.js v11 full build). A path with no confident
 * answer returns null and renders as plain text: a wrong grammar that recolors
 * punctuation is worse than no color, and a phantom id makes hljs throw.
 * Languages the bundle has no grammar for map to their closest readable
 * stand-in (toml/hcl/terraform to the INI grammar, pascal to Delphi, hlsl and
 * wgsl to GLSL) or to null when nothing is close (zig, solidity, gdscript).
 */

/** Lower-cased basename rules that win over any extension check. */
const BASENAME_LANGS: ReadonlyMap<string, string> = new Map([
  ['dockerfile', 'dockerfile'],
  ['containerfile', 'dockerfile'],
  ['makefile', 'makefile'],
  ['gnumakefile', 'makefile'],
  ['jenkinsfile', 'groovy'],
  ['cmakelists.txt', 'cmake'],
  ['cmakecache.txt', 'ini'],
  ['gradlew', 'bash'],
  ['gradlew.bat', 'dos'],
  // build.gradle / settings.gradle, with or without the .kts suffix, all map
  // through the extension table (.gradle / .kts); naming them per file would
  // multiply entries for one rule and trip the i18n key scanner's file heuristic.
  ['gemfile', 'ruby'],
  ['rakefile', 'ruby'],
  ['rackfile', 'ruby'],
  ['vagrantfile', 'ruby'],
  ['guardfile', 'ruby'],
  ['brewfile', 'ruby'],
  ['podfile', 'ruby'],
  ['.gitconfig', 'ini'],
  ['.gitignore', 'ini'],
  ['.gitattributes', 'ini'],
  ['.gitmodules', 'ini'],
  ['.editorconfig', 'ini'],
  ['.npmrc', 'ini'],
  ['.babelrc', 'json'],
  ['.firebaserc', 'json'],
  ['.inputrc', 'ini'],
  ['.htaccess', 'apache'],
  ['.envrc', 'bash'],
  ['.vimrc', 'vim'],
  ['.gvimrc', 'vim'],
  ['.bashrc', 'bash'],
  ['.bash_profile', 'bash'],
  ['.bash_aliases', 'bash'],
  ['.bash_logout', 'bash'],
  ['.profile', 'bash'],
  ['.zshrc', 'bash'],
  ['.zshenv', 'bash'],
  ['.zprofile', 'bash'],
  ['.zlogin', 'bash'],
  ['.zlogout', 'bash'],
]);

/** Extension (no dot, lower-cased) to grammar id. */
const EXTENSION_LANGS: ReadonlyMap<string, string> = new Map([
  ['js', 'javascript'], ['mjs', 'javascript'], ['cjs', 'javascript'], ['jsx', 'javascript'],
  ['ts', 'typescript'], ['tsx', 'typescript'], ['mts', 'typescript'], ['cts', 'typescript'],
  ['json', 'json'], ['jsonc', 'json'], ['json5', 'json'],
  ['css', 'css'], ['scss', 'scss'], ['sass', 'scss'], ['less', 'less'], ['styl', 'stylus'],
  ['html', 'xml'], ['htm', 'xml'], ['xhtml', 'xml'], ['vue', 'xml'], ['svelte', 'xml'],
  ['xml', 'xml'], ['svg', 'xml'], ['xsd', 'xml'], ['xsl', 'xml'], ['xslt', 'xml'], ['plist', 'xml'],
  ['rss', 'xml'], ['atom', 'xml'],
  ['md', 'markdown'], ['markdown', 'markdown'], ['mdx', 'markdown'],
  ['handlebars', 'handlebars'], ['hbs', 'handlebars'], ['mustache', 'handlebars'],
  ['haml', 'haml'], ['twig', 'twig'], ['erb', 'erb'],
  ['yaml', 'yaml'], ['yml', 'yaml'],
  ['toml', 'ini'], ['ini', 'ini'], ['cfg', 'ini'], ['conf', 'ini'], ['properties', 'properties'],
  ['desktop', 'freedesktop'], ['reg', 'ini'], ['service', 'ini'], ['socket', 'ini'], ['timer', 'ini'],
  ['tf', 'ini'], ['tfvars', 'ini'], ['hcl', 'ini'], ['nomad', 'ini'],
  ['graphql', 'graphql'], ['gql', 'graphql'], ['prisma', 'graphql'], ['proto', 'protobuf'],
  ['sh', 'bash'], ['bash', 'bash'], ['zsh', 'bash'], ['ksh', 'bash'], ['ebuild', 'bash'], ['eclass', 'bash'],
  ['ps1', 'powershell'], ['psm1', 'powershell'], ['psd1', 'powershell'], ['pwsh', 'powershell'],
  ['bat', 'dos'], ['cmd', 'dos'],
  ['awk', 'awk'], ['tcl', 'tcl'], ['tk', 'tcl'], ['vim', 'vim'],
  ['ahk', 'autohotkey'], ['au3', 'autoit'], ['applescript', 'applescript'],
  ['py', 'python'], ['pyw', 'python'], ['pyi', 'python'], ['bzl', 'python'],
  ['rb', 'ruby'], ['rake', 'ruby'], ['gemspec', 'ruby'],
  ['go', 'go'],
  ['rs', 'rust'],
  ['java', 'java'], ['kt', 'kotlin'], ['kts', 'kotlin'], ['swift', 'swift'],
  ['c', 'c'], ['h', 'c'],
  ['cc', 'cpp'], ['cpp', 'cpp'], ['cxx', 'cpp'], ['hpp', 'cpp'], ['hh', 'cpp'], ['hxx', 'cpp'], ['inl', 'cpp'], ['ipp', 'cpp'],
  ['cs', 'csharp'],
  ['m', 'objectivec'], ['mm', 'objectivec'],
  ['php', 'php'], ['phtml', 'php'],
  ['pl', 'perl'], ['pm', 'perl'],
  ['lua', 'lua'], ['r', 'r'], ['jl', 'julia'], ['dart', 'dart'],
  ['scala', 'scala'], ['sbt', 'scala'],
  ['clj', 'clojure'], ['cljs', 'clojure'], ['cljc', 'clojure'], ['edn', 'clojure'],
  ['lisp', 'lisp'], ['lsp', 'lisp'], ['el', 'lisp'], ['scm', 'scheme'], ['ss', 'scheme'],
  ['hs', 'haskell'], ['lhs', 'haskell'],
  ['ml', 'ocaml'], ['mli', 'ocaml'], ['fs', 'fsharp'], ['fsi', 'fsharp'], ['fsx', 'fsharp'],
  ['vb', 'vbnet'], ['vbs', 'vbscript'],
  ['sql', 'sql'], ['psql', 'sql'], ['pgsql', 'sql'],
  ['ex', 'elixir'], ['exs', 'elixir'], ['erl', 'erlang'], ['hrl', 'erlang'],
  ['nim', 'nim'], ['nix', 'nix'], ['cr', 'crystal'], ['d', 'd'],
  ['pas', 'delphi'], ['inc', 'delphi'], ['dpr', 'delphi'], ['dpk', 'delphi'], ['pp', 'puppet'],
  ['lsl', 'lsl'],
  ['glsl', 'glsl'], ['vert', 'glsl'], ['frag', 'glsl'], ['geom', 'glsl'], ['comp', 'glsl'], ['hlsl', 'glsl'], ['wgsl', 'glsl'],
  ['wat', 'wasm'],
  ['tex', 'latex'], ['sty', 'latex'], ['cls', 'latex'],
  ['diff', 'diff'], ['patch', 'diff'],
  ['groovy', 'groovy'], ['gradle', 'gradle'], ['cmake', 'cmake'], ['make', 'makefile'], ['mk', 'makefile'],
  ['f', 'fortran'], ['for', 'fortran'], ['f90', 'fortran'], ['f95', 'fortran'], ['f03', 'fortran'], ['f08', 'fortran'],
  ['ada', 'ada'], ['adb', 'ada'], ['ads', 'ada'],
  ['v', 'verilog'], ['sv', 'verilog'], ['svh', 'verilog'], ['vhdl', 'vhdl'], ['vhd', 'vhdl'],
  ['asm', 'x86asm'], ['nasm', 'x86asm'], ['s', 'x86asm'],
  ['gcode', 'gcode'], ['pde', 'processing'], ['sci', 'scilab'], ['ma', 'mathematica'], ['wl', 'mathematica'],
  ['gml', 'gml'], ['ebnf', 'ebnf'], ['bnf', 'bnf'], ['xq', 'xquery'],
]);

/** Shebang interpreter (env unwrapped, lower-cased) to grammar id. */
const SHEBANG_LANGS: ReadonlyMap<string, string> = new Map([
  ['python', 'python'], ['python3', 'python'], ['python2', 'python'],
  ['node', 'javascript'], ['deno', 'javascript'], ['bun', 'javascript'],
  ['bash', 'bash'], ['sh', 'bash'], ['zsh', 'bash'], ['ksh', 'bash'], ['dash', 'bash'],
  ['pwsh', 'powershell'], ['powershell', 'powershell'],
  ['ruby', 'ruby'], ['perl', 'perl'], ['php', 'php'], ['lua', 'lua'],
  ['awk', 'awk'], ['gawk', 'awk'], ['mawk', 'awk'], ['tclsh', 'tcl'], ['wish', 'tcl'],
]);

/** Last path segment, lower-cased; accepts both separators. */
function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return (parts[parts.length - 1] ?? '').toLowerCase();
}

/** The interpreter a shebang names, with env and flags unwrapped. */
function shebangLanguage(firstLine: string): string | null {
  const words = firstLine
    .slice(2)
    .trim()
    .split(/\s+/)
    .filter((word) => word.length > 0 && !word.startsWith('-') && !word.includes('='));
  let exe = (words[0] ?? '').split(/[\\/]/).pop()!.toLowerCase();
  if (exe === 'env') exe = (words[1] ?? '').split(/[\\/]/).pop()!.toLowerCase();
  return SHEBANG_LANGS.get(exe) ?? null;
}

/**
 * Grammar id for a changed file, or null to render it as plain text.
 * Priority: minified bail-out, .env family, exact basename, extension, shebang.
 */
export function detectLanguage(path: string, firstLine?: string): string | null {
  const name = baseName(path);
  if (!name) return null;
  // A bundle is machine output; coloring one giant line is noise, not signal.
  if (name.endsWith('.min.js') || name.endsWith('.min.css')) return null;
  if (name.startsWith('.env')) return 'properties';
  const exact = BASENAME_LANGS.get(name);
  if (exact) return exact;
  const dot = name.lastIndexOf('.');
  if (dot > 0) {
    const byExt = EXTENSION_LANGS.get(name.slice(dot + 1));
    if (byExt) return byExt;
  }
  if (firstLine && firstLine.startsWith('#!')) return shebangLanguage(firstLine);
  return null;
}
