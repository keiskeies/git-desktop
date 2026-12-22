/**
 * Unit guards for the image diff viewer's decision layer (imagediff plan S3/S4).
 *
 * `lib/imageDiff.ts` is pure, so every assertion here is behavioural rather
 * than structural: the scope map is called with the same tab union the app
 * passes, the ObjectURL factory is injected so create/revoke counts are exact,
 * and the zoom bound is checked against the arithmetic it claims.
 *
 * The lifecycle tests are the point of the file. A leaked ObjectURL pins a
 * decoded image for the whole webview lifetime, and the leak is invisible in a
 * screenshot — so `create` count === `revoke` count is asserted on every exit
 * path (both sides, one side failing, dispose mid-flight, dispose after settle),
 * which is the one property the component's single-owner design promises.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { ImageFormat, ImagePairInfoDto } from '../../api/types';
import {
  IMAGE_MIME,
  ImagePairAbandoned,
  fetchImagePair,
  imageByteScope,
  isImagePairAbandoned,
  maxZoom,
  wipeAvailable,
} from '../imageDiff';

const pair = (base: [number, number], worktree: [number, number]): ImagePairInfoDto => ({
  base: { format: 'png', width: base[0], height: base[1], bytes: 29 },
  worktree: { format: 'png', width: worktree[0], height: worktree[1], bytes: 29 },
});

test('wipe needs both headers to declare the same grid', () => {
  // Same width but different height is still a refusal: wipe and fade overlay
  // pixel-for-pixel, so a one-row difference smears the whole image.
  assert.equal(wipeAvailable(pair([64, 32], [64, 32])), true);
  assert.equal(wipeAvailable(pair([64, 32], [64, 33])), false);
  assert.equal(wipeAvailable(pair([64, 32], [65, 32])), false);
  // Format differences are irrelevant to the gate (a PNG and a JPEG of the same
  // size overlay exactly as well) — asserted so the gate cannot grow a
  // same-format condition by accident.
  assert.equal(
    wipeAvailable({
      base: { format: 'png', width: 8, height: 8, bytes: 29 },
      worktree: { format: 'jpeg', width: 8, height: 8, bytes: 11 },
    }),
    true,
  );
});

test('byte scope names a revision only where one exists', () => {
  // The worktree tab is HEAD-vs-disk: both sides use the engine's default.
  assert.deepEqual(imageByteScope({ kind: 'worktree' }), { baseRev: null, worktreeRev: null });
  // The staged tab names the index. No revspec resolves to it, so a scope would
  // have to lie; `null` makes the viewer refuse instead of showing HEAD bytes
  // under the "Staged Changes" title.
  assert.equal(imageByteScope({ kind: 'staged' }), null);
  // Commit and stash tabs pin `<id>^`/`<id>` — the pair the engine's own
  // stash/commit diff uses.
  assert.deepEqual(imageByteScope({ kind: 'commit', commitId: 'abc' }), {
    baseRev: 'abc^',
    worktreeRev: 'abc',
  });
  assert.equal(imageByteScope({ kind: 'commit' }), null);
  assert.deepEqual(imageByteScope({ kind: 'stash', stashId: 'def' }), {
    baseRev: 'def^',
    worktreeRev: 'def',
  });
  // An untracked stash file lives in the entry's third parent, so `<oid>^` has
  // no such path: refuse rather than fetch the wrong content.
  assert.equal(imageByteScope({ kind: 'stash', stashId: 'def', untracked: true }), null);
  assert.equal(imageByteScope({ kind: 'stash' }), null);
});

test('a re-aimed worktree tab pins the bytes the engine reported', () => {
  // The reported base is the only fact about what the diff actually compared;
  // echoing the request would show HEAD's bytes under a header naming a tag.
  //
  // No base reported (a pre-baseline answer) or a HEAD base: the engine's
  // default IS HEAD-vs-disk, so both sides stay at their defaults...
  assert.deepEqual(imageByteScope({ kind: 'worktree' }, undefined), { baseRev: null, worktreeRev: null });
  assert.deepEqual(imageByteScope({ kind: 'worktree' }, null), { baseRev: null, worktreeRev: null });
  // ...and a HEAD base's resolvedOid must NOT leak into baseRev: `null` keeps
  // the engine's own default, which is the one reading still correct for an
  // unborn HEAD (where the engine reports no oid at all).
  assert.deepEqual(imageByteScope({ kind: 'worktree' }, { baseline: { type: 'head' }, resolvedOid: 'h'.repeat(40) }), {
    baseRev: null,
    worktreeRev: null,
  });
  // The index is not an object a revspec resolves to — the same refusal the
  // staged arm makes, so the viewer says "cannot address these bytes" instead
  // of showing HEAD's under an "Index" header.
  assert.equal(imageByteScope({ kind: 'worktree' }, { baseline: { type: 'index' } }), null);
  // A revspec base pins the RESOLVED OID, never the spec text: the spec is a
  // name that may resolve elsewhere, the oid is the object this diff used.
  assert.deepEqual(imageByteScope({ kind: 'worktree' }, { baseline: { type: 'revspec', spec: 'v1' }, resolvedOid: 'a'.repeat(40) }), {
    baseRev: 'a'.repeat(40),
    worktreeRev: null,
  });
  // Without a resolved oid there is no way to name the bytes on screen — a
  // re-sent spec could resolve to a different object by now.
  assert.equal(imageByteScope({ kind: 'worktree' }, { baseline: { type: 'revspec', spec: 'v1' } }), null);
});

test('the reported base re-aims only the worktree scope', () => {
  // Every other kind names its own revisions (or refuses) in its identity; a
  // base on the answer must not rewrite them — the engine diffed that commit
  // regardless of what the worktree header happens to say.
  const base = { baseline: { type: 'revspec', spec: 'v9' }, resolvedOid: 'f'.repeat(40) } as const;
  assert.deepEqual(imageByteScope({ kind: 'commit', commitId: 'abc' }, base), {
    baseRev: 'abc^',
    worktreeRev: 'abc',
  });
  assert.deepEqual(imageByteScope({ kind: 'stash', stashId: 'def' }, base), {
    baseRev: 'def^',
    worktreeRev: 'def',
  });
  assert.equal(imageByteScope({ kind: 'staged' }, base), null);
  assert.equal(imageByteScope({ kind: 'stash', stashId: 'def', untracked: true }, base), null);
});

test('zoom never exceeds one css pixel per source pixel', () => {
  // fit-to-width is 1.0 by definition, so the bound is the image width divided
  // by the measured pane; a pane narrower than the image allows zooming in to 1:1.
  assert.equal(maxZoom(800, 400), 2);
  assert.equal(maxZoom(400, 800), 1);
  // An unmeasured pane (ResizeObserver has not reported yet) collapses the range
  // instead of offering a bound derived from a guessed width.
  assert.equal(maxZoom(800, 0), 1);
  assert.equal(maxZoom(800, -1), 1);
});

test('every engine format maps to the mime its decoder expects', () => {
  // Totality is enforced by the `Record<ImageFormat, string>` type; this pins
  // the values, because a wrong type is what makes a browser sniff instead of
  // decode (and a webp-as-png Blob fails in a way that looks like a bad file).
  assert.deepEqual(IMAGE_MIME, {
    png: 'image/png',
    gif: 'image/gif',
    jpeg: 'image/jpeg',
    webp: 'image/webp',
  } satisfies Record<ImageFormat, string>);
});

/** ObjectURL factory that records every call, so the leak contract is countable. */
function recordingUrls() {
  const created: string[] = [];
  const revoked: string[] = [];
  const types: string[] = [];
  let next = 0;
  return {
    created,
    revoked,
    types,
    factory: {
      create: (blob: Blob) => {
        // The MIME the Blob carries is the only thing a decoder reads to pick a
        // codec, so recording it here prices `IMAGE_MIME` against the real calls
        // instead of against the map alone.
        types.push(blob.type);
        const url = `blob:test/${(next += 1)}`;
        created.push(url);
        return url;
      },
      revoke: (url: string) => void revoked.push(url),
    },
  };
}

const bytes = (fill: number) => new Uint8Array([fill]).buffer;
const bothFormats: Record<'base' | 'worktree', ImageFormat> = { base: 'png', worktree: 'jpeg' };

test('a completed pair mints exactly two urls and revokes both on dispose', async () => {
  const urls = recordingUrls();
  const session = fetchImagePair({
    fetchSide: async (side) => bytes(side === 'base' ? 1 : 2),
    formats: bothFormats,
    urls: urls.factory,
  });
  const outcome = await session.promise;
  assert.equal(urls.created.length, 2);
  assert.deepEqual(urls.types, [IMAGE_MIME.png, IMAGE_MIME.jpeg]);
  assert.deepEqual(Object.values(outcome).sort(), urls.created.slice().sort());
  session.dispose();
  assert.equal(urls.revoked.length, 2);
  assert.deepEqual(urls.revoked.slice().sort(), urls.created.slice().sort());
});

test('dispose before the fetch resolves mints nothing and strands the promise', async () => {
  const urls = recordingUrls();
  let release: (value: ArrayBuffer) => void = () => undefined;
  const session = fetchImagePair({
    fetchSide: () => new Promise<ArrayBuffer>((resolve) => (release = resolve)),
    formats: bothFormats,
    urls: urls.factory,
  });
  // Attach the handler before disposing, exactly as the component does (its
  // `then(onFulfilled, onRejected)` is registered synchronously, and only then is
  // `dispose` handed back as the effect cleanup). Asserting the rejection only
  // after the fact would leave the strand unobserved for a tick — a state the app
  // cannot reach, and one Node correctly fails the run for.
  const settled = session.promise.then(
    () => 'resolved' as const,
    (error: unknown) => ({ rejected: error }),
  );
  session.dispose();
  // The late response arrives after the owner is gone: it must not mint, because
  // nothing would ever revoke what it made.
  release(bytes(1));
  const outcome = await settled;
  assert.ok(typeof outcome !== 'string' && isImagePairAbandoned(outcome.rejected));
  assert.ok(
    new ImagePairAbandoned() instanceof Error,
    'strand must be an Error for the caller\'s instanceof check',
  );
  assert.deepEqual(urls.created, []);
  assert.deepEqual(urls.revoked, []);
});

test('dispose after settle revokes what was minted and strands nothing silently', async () => {
  const urls = recordingUrls();
  const session = fetchImagePair({
    fetchSide: async () => bytes(1),
    formats: bothFormats,
    urls: urls.factory,
  });
  await session.promise;
  session.dispose();
  assert.equal(urls.revoked.length, urls.created.length);
  // A settled promise still rejects-through-dispose is impossible; the caller's
  // fetch-sequence token is what keeps it unpainted, so dispose must not throw.
  session.dispose();
  assert.equal(urls.revoked.length, urls.created.length, 'dispose must be idempotent');
});

test('a failing side mints nothing and surfaces the engine error unchanged', async () => {
  const urls = recordingUrls();
  const engineError = { code: 'image.too_many_pixels', messageKey: 'image.too_many_pixels' };
  const session = fetchImagePair({
    fetchSide: (side) => (side === 'base' ? Promise.reject(engineError) : Promise.resolve(bytes(1))),
    formats: bothFormats,
    urls: urls.factory,
  });
  // Rejection identity matters: the viewer reads `messageKey`/`context` off it to
  // pick the sentence and print the engine's measurement.
  await assert.rejects(session.promise, (error: unknown) => error === engineError);
  assert.deepEqual(urls.created, []);
});

test('a non-error rejection is wrapped so the UI never sees a bare value', async () => {
  const urls = recordingUrls();
  const session = fetchImagePair({
    fetchSide: () => Promise.reject('disk on fire'),
    formats: bothFormats,
    urls: urls.factory,
  });
  await assert.rejects(session.promise, (error: unknown) => error instanceof Error);
  assert.deepEqual(urls.created, []);
});

test('a superseded session cannot mint after its replacement painted', async () => {
  // The component's real sequence: switch tabs, cleanup disposes the old session
  // while its fetch is still in flight. Both sessions share one factory, so the
  // count is the leak test.
  const urls = recordingUrls();
  const stale = fetchImagePair({
    fetchSide: () => new Promise<ArrayBuffer>((resolve) => setTimeout(() => resolve(bytes(1)), 5)),
    formats: bothFormats,
    urls: urls.factory,
  });
  // Mirror the component: its `.catch` is attached before cleanup can run, so the
  // strand `dispose` produces is always observed. Omitting it here would test a
  // state the app cannot reach — and Node would fail the run on the stray rejection.
  const stranded = stale.promise.catch((error: unknown) => error);
  stale.dispose();
  const fresh = fetchImagePair({
    fetchSide: async () => bytes(2),
    formats: bothFormats,
    urls: urls.factory,
  });
  await fresh.promise;
  fresh.dispose();
  assert.ok(isImagePairAbandoned(await stranded), 'the superseded session strands its caller');
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.equal(urls.created.length, 2, 'the stale session must not mint a third url');
  assert.equal(urls.revoked.length, 2);
});
