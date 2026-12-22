/**
 * Unit guards for the change tree's file-type taxonomy (`lib/fileKind.ts`).
 *
 * The risk in an extension table is not wrong answers, it is silent ones: a typo'd
 * key, an entry that can never match, or a rule whose comment promises more than
 * the code does. Every assertion below is therefore written against the *rule* the
 * module claims, and the tables are probed through public paths rather than read
 * directly — so deleting an entry fails a test instead of quietly degrading a row
 * to the generic icon.
 *
 * The image case is the one with a product consequence: it is the only family that
 * changes what clicking a row does (the image viewer opens instead of a text diff),
 * so it is pinned against the wire type the engine actually admits.
 *
 * Fixture spellings: `scripts/check-i18n.mjs` reads any bare dotted literal whose
 * first segment is a copy namespace (`config.toml`, `app.ini`) as a translation key.
 * `fileKindOf` only ever inspects a path's base name, so a fixture that needs such a
 * name carries a directory instead — the assertion is identical and the scanner stops
 * mistaking a file name for screen copy.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { ImageFormat } from '../../api/types';
import { fileKindOf, type FileKind } from '../fileKind';

test('the image family is exactly the format set the engine will preview', () => {
  // Derivation, not preference: `image` means "the diff viewer opens the side/wipe/
  // fade viewer for this row", so its membership must equal `ImageFormat`.
  // Adding a format to the engine without adding it here — or vice versa — makes
  // the icon lie about what clicking will do.
  const engineFormats: readonly ImageFormat[] = ['png', 'gif', 'jpeg', 'webp'];
  const pathsByFormat: Record<ImageFormat, string> = {
    png: 'assets/logo.png',
    gif: 'docs/loading.gif',
    jpeg: 'photos/IMG_0001.jpeg',
    webp: 'assets/hero.webp',
  };
  for (const format of engineFormats) {
    assert.equal(fileKindOf(pathsByFormat[format]), 'image', `${format} must be previewable`);
  }
  // `jpg` is the same format under its historical three-letter spelling, and the
  // extension lookup case-folds, so an author who typed `.JPG` still gets it.
  assert.equal(fileKindOf('photos/old.jpg'), 'image');
  assert.equal(fileKindOf('photos/OLD.JPG'), 'image');
  // A raster format the engine refuses is deliberately *not* image: an icon that
  // promises the viewer and delivers a refusal is the dishonest posture D52 forbids.
  for (const unsupported of ['assets/icon.svg', 'assets/icon.ico', 'raw/shot.tiff']) {
    assert.notEqual(fileKindOf(unsupported), 'image', `${unsupported} has no preview lane`);
  }
});

test('lockfiles win over the format their extension implies', () => {
  // Order-of-rules probe: `package-lock.json` is JSON and `pnpm-lock.yaml` is YAML,
  // so without the name table running first they would read as `data` — the one
  // family distinction that matters most in a change tree ("do not hand-edit this").
  for (const name of [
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
  ]) {
    assert.equal(fileKindOf(name), 'lock', name);
    assert.equal(fileKindOf(`sub/dir/${name}`), 'lock', `${name} under a directory`);
  }
  // A project's own lockfile is caught by extension, including one with a JSON base.
  assert.equal(fileKindOf('tool/generated.lock'), 'lock');
  assert.equal(fileKindOf('vendor/thing.lockfile'), 'lock');
});

test('name-only files keep their meaning without an extension', () => {
  assert.equal(fileKindOf('Dockerfile'), 'build');
  assert.equal(fileKindOf('infra/prod/Dockerfile'), 'build');
  assert.equal(fileKindOf('Containerfile'), 'build');
  assert.equal(fileKindOf('Makefile'), 'build');
  assert.equal(fileKindOf('src/native/CMakeLists.txt'), 'build', 'not prose despite the .txt');
  assert.equal(fileKindOf('Gemfile'), 'build');
  assert.equal(fileKindOf('LICENSE'), 'prose');
  assert.equal(fileKindOf('.gitignore'), 'settings');
  assert.equal(fileKindOf('.gitattributes'), 'settings');
  assert.equal(fileKindOf('.gitmodules'), 'settings');
});

test('git path case is honoured instead of guessed', () => {
  // Git paths are case-sensitive, so a lowercase `makefile` is a different file
  // from `Makefile` as far as the repository is concerned. The taxonomy matches
  // names exactly and lowercases *extensions* only — pinning both halves.
  assert.equal(fileKindOf('makefile'), 'generic');
  assert.equal(fileKindOf('readme'), 'generic');
  assert.equal(fileKindOf('dockerfile'), 'generic');
  // Extensions are case-insensitive because `MAIN.JS` and `main.js` are the same
  // language whichever way the author spelled the file.
  assert.equal(fileKindOf('src/MAIN.JS'), 'javascript');
  assert.equal(fileKindOf('src/Main.TsX'), 'javascript');
  assert.equal(fileKindOf('notes/READ.ME.MD'), 'prose');
});

test('tool configuration is recognised by its naming convention', () => {
  // The `.config.<ext>` convention is what real repositories use; asserting it
  // catches the regression where the rule only matched a bare `.config` suffix.
  for (const name of [
    'vite.config.ts',
    'vitest.config.ts',
    'webpack.config.js',
    'jest.config.js',
    'tailwind.config.cjs',
    'postcss.config.mjs',
    'eslint.config.js',
    'legacy.config',
  ]) {
    assert.equal(fileKindOf(name), 'settings', name);
  }
  // dotenv's environment suffix, and the extension-based config spellings.
  assert.equal(fileKindOf('.env'), 'settings');
  assert.equal(fileKindOf('.env.production'), 'settings');
  assert.equal(fileKindOf('cfg/app.ini'), 'settings');
  assert.equal(fileKindOf('cfg/settings.cfg'), 'settings');
  assert.equal(fileKindOf('cfg/net.properties'), 'settings');
  // The `data`/`settings` boundary is the extension's *reliability*, not its
  // "config-ish" flavour: `.ini` never holds a dataset, while `.json` and `.yaml`
  // are equally used for content — so a serialization format stays `data` (see the
  // module header's carrier 4). Pinning both halves stops a future "config cleanup"
  // from quietly promising configuration where the extension cannot know it.
  assert.equal(fileKindOf('cfg/app.json'), 'data');
  assert.equal(fileKindOf('cfg/app.yaml'), 'data');
  assert.equal(fileKindOf('cfg/app.toml'), 'data');
  // A file that merely *mentions* config mid-name is not configuration.
  assert.equal(fileKindOf('src/config/loader.ts'), 'javascript');
});

test('project machinery reads as build, data reads as data', () => {
  assert.equal(fileKindOf('App.csproj'), 'build');
  assert.equal(fileKindOf('Game.sln'), 'build');
  assert.equal(fileKindOf('app/build.gradle'), 'build');
  assert.equal(fileKindOf('pkg/BUILD.bazel'), 'build');
  assert.equal(fileKindOf('cfg/app.toml'), 'data');
  assert.equal(fileKindOf('ci/pipeline.yml'), 'data');
  assert.equal(fileKindOf('db/schema.sql'), 'data');
  assert.equal(fileKindOf('src/api/types.gen.json'), 'data');
});

test('every documented language family resolves through at least one real path', () => {
  // A `FileKind` no path can reach is a dead entry: it inflates the glyph map in
  // the component and never renders. This walks the union itself, so adding a kind
  // without adding a reachable spelling fails here rather than in review.
  const witnesses: Record<FileKind, string> = {
    javascript: 'ui/src/main.tsx',
    python: 'tools/train.py',
    java: 'server/src/Main.java',
    ruby: 'lib/tasks/deploy.rb',
    webmarkup: 'web/index.html',
    image: 'ui/public/mark.png',
    prose: 'docs/DESIGN.md',
    data: 'config/app.yaml',
    lock: 'Cargo.lock',
    build: 'deploy/Dockerfile',
    settings: '.editorconfig',
    code: 'core/src/app/session.rs',
    generic: 'notebook/untitled',
  };
  for (const [kind, path] of Object.entries(witnesses) as Array<[FileKind, string]>) {
    assert.equal(fileKindOf(path), kind, `${path} must be reachable as ${kind}`);
  }
});

test('an unknown name falls back to the icon this row had before', () => {
  // The fallback is a decision, not an absence: `FileUnknownOutlined` reads as a
  // problem with the file, whereas the plain page icon is exactly what every row
  // showed before any typing existed. An unfamiliar language must look ordinary.
  for (const path of ['main.ex', 'main.exs', 'main.swift', 'main.kt', 'main.zig', 'data.parquet', 'noextension', 'dir/']) {
    assert.equal(fileKindOf(path), 'generic', path);
  }
});
