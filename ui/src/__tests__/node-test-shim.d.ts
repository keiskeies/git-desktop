// Type-only shim for the unit-test harness. The project deliberately has no
// @types/node (ui/package.json adds no dependency for tests either), so the
// `node:test` / `node:assert/strict` specifiers that `npm test` runs natively
// have no type declarations for the tsc gate. The modules exist at runtime in
// Node itself; this file only teaches tsc their minimal shape.

declare module 'node:test' {
  interface TestApi {
    (name: string, fn: () => void | Promise<void>): Promise<void>;
  }
  const test: TestApi;
  export default test;
}

declare module 'node:assert/strict' {
  interface StrictAssert {
    equal(actual: unknown, expected: unknown, message?: string): void;
    notEqual(actual: unknown, expected: unknown, message?: string): void;
    deepEqual(actual: unknown, expected: unknown, message?: string): void;
    ok(value: unknown, message?: string): asserts value;
    match(value: string, regexp: RegExp, message?: string): void;
    /**
     * The negative half of `match`, which the real module has. Source-text guards need
     * it: `worktreeDirty.test.ts` pins that a row with no scan answer never defaults to
     * `clean`, and that is only falsifiable by asserting the bad spelling is absent.
     */
    doesNotMatch(value: string, regexp: RegExp, message?: string): void;
    rejects(promise: Promise<unknown>, error?: (error: unknown) => boolean, message?: string): Promise<void>;
    /**
     * `never` rather than `void`, which is what makes the guard form
     * `if (x === null) assert.fail('…')` narrow `x` for the lines that follow. Tests
     * use it where a plain `notEqual(x, null)` would leave the next assertion reading
     * a value tsc still believes may be null.
     */
    fail(message?: string): never;
  }
  const assert: StrictAssert;
  export default assert;
}

// The test files import the plain-JS harness (src/__tests__/harness.mjs) for
// the DOM shims. There is no .d.mjs for it and none is wanted — Node resolves
// the module at runtime; this shorthand declaration only keeps `tsc -b` from
// reporting the (correctly resolved-at-runtime) .mjs specifier as missing.
declare module '*.mjs';

// Contract guards: some tests read a Rust or engine source file and assert the
// TypeScript side still agrees with it (the same idea as scripts/check-bindings.mjs,
// one assertion at a time). Those guards need real file access, so Node's own
// modules appear in test sources. Declared here for the same reason as above:
// the shape exists at runtime in Node, and adding @types/node to a browser
// package to satisfy a handful of tests would type-check the whole UI against
// globals that do not exist in the product.
declare module 'node:fs' {
  /** What `readdirSync(…, { withFileTypes: true })` yields; only the two members tests read. */
  interface Dirent {
    readonly name: string;
    isFile(): boolean;
  }
  interface FsModule {
    readFileSync(path: string, encoding: 'utf8'): string;
    /**
     * The directory walk the paint inventories need (`contrast-tokens.test.ts` enumerates
     * `src/styles/*.css` so a banner added in a NEW stylesheet is measured the day it
     * lands — a hard-coded file list would silently exempt it).
     */
    readdirSync(path: string, options: { withFileTypes: true }): Dirent[];
  }
  const fs: FsModule;
  export default fs;
}

declare module 'node:path' {
  interface PathModule {
    resolve(...parts: string[]): string;
    join(...parts: string[]): string;
  }
  const path: PathModule;
  export default path;
}

// `import.meta.dirname` (Node 20.11+) is how a test finds its own location and
// walks up to the repository root. Vite declares `import.meta.env`/`glob` for
// application code and knows nothing about it; this merges the one property the
// guards use. It is absent from a browser bundle, which is exactly why only test
// files may use it.
interface ImportMeta {
  readonly dirname: string;
}
