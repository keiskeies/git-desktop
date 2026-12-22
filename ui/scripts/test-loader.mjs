/**
 * Test-only module hooks loader: lets `node --test` import the project's `.ts`
 * sources by compiling each on the fly with the esbuild already installed for
 * vite (scripts/check-i18n.mjs uses the same transform, so the two harnesses
 * agree on what the sources mean). No new dependency.
 */
import { registerHooks } from 'node:module';
import { transformSync } from 'esbuild';
import { readFileSync, existsSync, statSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';

const TS_EXTENSIONS = ['.ts', '.tsx', '.mjs', '/index.ts'];

registerHooks({
  resolve(specifier, context, nextResolve) {
    // A `?query` suffix is a module-registry cache buster: `import('../store/x?fresh=1')`
    // must produce a distinct URL or re-importing a store would return the
    // instance created at first import, hiding import-time behavior.
    const [bare, query] = specifier.split('?');
    if (bare.startsWith('.') && path.extname(bare) === '') {
      const parent = context.parentURL ? path.dirname(fileURLToPath(context.parentURL)) : process.cwd();
      for (const ext of TS_EXTENSIONS) {
        const candidate = path.resolve(parent, bare + ext);
        if (existsSync(candidate) && statSync(candidate).isFile()) {
          return {
            url: pathToFileURL(candidate).href + (query ? `?${query}` : ''),
            format: 'module',
            shortCircuit: true,
          };
        }
      }
    }
    /* antd's ES build imports its own modules without an extension
       (`import genFontSizes from './genFontSizes'`), which vite resolves but Node's
       ESM resolver rejects — and Node also has no directory-index resolution. Both
       retries below apply to *relative* specifiers only (the project's own
       extensionless imports were handled above, and bare/`node:` specifiers must
       reach the normal resolver untouched), and every failure falls back to the
       plain resolution so a genuinely missing file still reports its real error.
       This is what lets a test import the same token bridge the app bundles instead
       of a copy of it. */
    if (/^\.{1,2}\//.test(specifier) || specifier.startsWith('/')) {
      for (const suffix of ['.js', '/index.js']) {
        try {
          return nextResolve(specifier + suffix, context);
        } catch {
          /* try the next shape */
        }
      }
    }
    /* Dependency packages hit the same rule from the other side: a *bare*
       package path without an extension (`rc-pagination/es/locale/de_DE`, imported
       by antd/es/locale/de_DE.js) resolves fine for vite but not for Node, whose
       ESM resolver needs the extension these packages omit. The plain resolution
       runs FIRST — packages with an exports map must keep its answer — and the
       suffix retries only run when it failed, so a genuinely missing file still
       reports its original error. */
    if (!specifier.startsWith('node:') && !/^\.\.?\//.test(specifier) && !specifier.startsWith('/') && !path.extname(specifier)) {
      try {
        return nextResolve(specifier, context);
      } catch (original) {
        for (const suffix of ['.js', '/index.js']) {
          try {
            return nextResolve(specifier + suffix, context);
          } catch {
            /* try the next shape */
          }
        }
        throw original;
      }
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    if (url.startsWith('file:') && /\.tsx?(?=($|\?))/.test(url)) {
      const parsed = new URL(url);
      parsed.search = '';
      parsed.hash = '';
      const file = fileURLToPath(parsed.href);
      const { code } = transformSync(readFileSync(file, 'utf8'), {
        /* JSX needs the `tsx` loader; `ts` rejects `<` as a type assertion and
           every component source under test would fail to compile. */
        loader: file.endsWith('.tsx') ? 'tsx' : 'ts',
        /* The automatic runtime, because that is what `tsconfig.app.json`'s `"jsx":
           "react-jsx"` compiles to for the real bundle. Without this, esbuild falls
           back to the classic `React.createElement` runtime, and a source file that
           only imports the *types* it needs (`import type { ReactElement }`) has no
           `React` binding at runtime — so any test that renders, or even merely calls
           a function that builds, an element dies with `React is not defined`. That
           is why `lib/pullReport.tsx`'s `pullMessageApi` had no test: the one thing it
           does, assemble a node, was uncallable under the old configuration. */
        jsx: 'automatic',
        format: 'esm',
        sourcefile: file,
        /* `import.meta.env.DEV` (CommandPalette's dev-only row, DESIGN.md 2.9) is
           a vite build-time substitution; under Node the whole `import.meta.env`
           object simply does not exist, so the reference would throw the moment
           the component mounts. Evaluating it to the production value `false`
           keeps the test build identical to `vite build` — the guard reads the
           same constant the shipped app ships. No other `import.meta.env` key
           appears under `src/` (checked), so nothing else needs a define. */
        define: { 'import.meta.env.DEV': 'false' },
      });
      return { format: 'module', source: code, shortCircuit: true };
    }
    /* Stylesheets are a bundler concern: `App`'s dialog tree imports two .css
       files (FailureDialog, CompareDialog), which vite inlines but Node cannot
       even parse as a module. An empty module is the honest answer for a test —
       no behaviour lives in a stylesheet, and the component mount under test
       asserts DOM structure and behaviour, never painted styles. */
    if (url.startsWith('file:') && /\.css(?=($|\?))/.test(url)) {
      return { format: 'module', source: 'export default {}', shortCircuit: true };
    }
    return nextLoad(url, context);
  },
});
