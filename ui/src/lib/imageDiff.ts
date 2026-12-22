import type { DiffBaseDto, ImageFormat, ImagePairInfoDto, ImageSide } from '../api/types';

/**
 * One total map from the engine's format enum to the MIME type the Blob needs.
 * Totality is a `Record<ImageFormat, …>` type fact: a new engine format breaks
 * the type check here before a viewer can ever hand a `type: undefined` Blob
 * to a decoder that would then guess (or refuse) for it.
 */
export const IMAGE_MIME: Record<ImageFormat, string> = {
  png: 'image/png',
  gif: 'image/gif',
  jpeg: 'image/jpeg',
  webp: 'image/webp',
};

/**
 * S4 gate: wipe/fade only when BOTH sides' headers declare the same pixel
 * grid. Header numbers — never `naturalWidth` — because they are the same
 * numbers the engine used to admit the pair, so "pixel x lines up with pixel x"
 * is decided by one authority (imagediff plan §4, 2026-12-09 定稿 note).
 */
export function wipeAvailable(pair: ImagePairInfoDto): boolean {
  return pair.base.width === pair.worktree.width && pair.base.height === pair.worktree.height;
}

/**
 * The revisions each byte fetch must pin, per diff-tab kind. `null` rev = the
 * engine's own default for that side (HEAD for base, on-disk file for
 * worktree). A `null` *scope* means the tab's content is not addressable by a
 * revision at all: `staged` names the index — no revspec resolves to it — and
 * an untracked stash file lives in the entry's third parent, so its `^` has no
 * such path. Falling back to HEAD-vs-disk for those would render one scope's
 * bytes under another scope's title, the exact error the tab union in
 * store/diffStore.ts was split to prevent, so the viewer says so instead.
 *
 * Only the worktree scope consults `base`: a commit or stash tab already names
 * its two revisions in its own identity, and `staged` refuses unconditionally.
 */
export interface ImageByteScope {
  baseRev: string | null;
  worktreeRev: string | null;
}

export function imageByteScope(
  tab: {
    kind: 'worktree' | 'staged' | 'commit' | 'stash';
    commitId?: string;
    stashId?: string;
    untracked?: boolean;
  },
  base?: DiffBaseDto | null,
): ImageByteScope | null {
  switch (tab.kind) {
    case 'worktree':
      // No base reported, or a HEAD baseline: the engine's default IS
      // HEAD-vs-disk, so both sides stay at their defaults. A HEAD baseline's
      // `resolvedOid` must NOT become `baseRev` — `null` keeps the engine's own
      // default, which stays correct for an unborn HEAD (engine reports None).
      if (!base || base.baseline.type === 'head') return { baseRev: null, worktreeRev: null };
      // The index is not an object a revspec resolves to — exactly the `staged`
      // arm's refusal: show the "cannot address these bytes" message rather
      // than HEAD's bytes under a header naming the index.
      if (base.baseline.type === 'index') return null;
      // The oid the engine reported, never the user's spec text: the spec is a
      // name that may resolve elsewhere (or be ambiguous), the oid is the
      // object this diff actually used. Without one there is no way to name the
      // bytes on screen, so refuse.
      return base.resolvedOid ? { baseRev: base.resolvedOid, worktreeRev: null } : null;
    case 'staged':
      return null;
    case 'commit':
      return tab.commitId ? { baseRev: `${tab.commitId}^`, worktreeRev: tab.commitId } : null;
    case 'stash':
      if (!tab.stashId || tab.untracked) return null;
      return { baseRev: `${tab.stashId}^`, worktreeRev: tab.stashId };
  }
}

/**
 * Zoom bound in fit-width multiples: the display never exceeds one CSS pixel
 * per source pixel, because past that the webview only interpolates — there is
 * no information to reveal. `imageWidth` is the header claim (same authority
 * as the caption), and an unmeasured pane (0) collapses the range to 1× so the
 * control cannot offer a bound before layout says otherwise.
 */
export function maxZoom(imageWidth: number, paneWidth: number): number {
  if (paneWidth <= 0) return 1;
  return Math.max(1, imageWidth / paneWidth);
}

/** Rejection handed to a session whose result is no longer wanted (unmount/supersede). */
export class ImagePairAbandoned extends Error {
  constructor() {
    super('image pair abandoned');
    this.name = 'ImagePairAbandoned';
  }
}

export function isImagePairAbandoned(error: unknown): boolean {
  return error instanceof ImagePairAbandoned;
}

export interface ImageObjectUrlFactory {
  create(blob: Blob): string;
  revoke(url: string): void;
}

/** The real ObjectURL API, injectable so tests can count every create/revoke. */
export const defaultUrlFactory: ImageObjectUrlFactory = {
  create: (blob) => URL.createObjectURL(blob),
  revoke: (url) => URL.revokeObjectURL(url),
};

export interface ImagePairOutcome {
  base: string;
  worktree: string;
}

export interface ImagePairControls {
  promise: Promise<ImagePairOutcome>;
  /**
   * End the session: revokes every URL this session ever minted (zero, one or
   * two) and strands the promise with {@link ImagePairAbandoned} so a late
   * response cannot paint through its caller. Idempotent, safe after settle.
   *
   * Because the strand is a *rejection*, whoever drops a session must still have
   * a rejection handler attached — the component's `.catch` is attached before
   * it returns this as its cleanup, so the strand is always observed and never
   * surfaces as an unhandled rejection.
   */
  dispose(): void;
}

/**
 * One pair fetch with ONE owner of the two ObjectURLs: every URL is minted
 * here and revoked here — by `dispose`, or by nothing else. `dispose` is
 * synchronous, so it runs either before the resolve continuation (which then
 * mints nothing) or after it (which then minted exactly what `revokeAll`
 * holds), so create count === revoke count on every exit path by
 * construction, not by caller discipline.
 */
export function fetchImagePair(input: {
  fetchSide: (side: ImageSide) => Promise<ArrayBuffer>;
  formats: Record<ImageSide, ImageFormat>;
  urls?: ImageObjectUrlFactory;
}): ImagePairControls {
  const urls = input.urls ?? defaultUrlFactory;
  const created: string[] = [];
  let disposed = false;
  // Both settle paths run outside the executor, so both functions are
  // captured there (the executor's parameters are not in scope in `.then`).
  let settle: (outcome: ImagePairOutcome) => void = () => undefined;
  let strand: (error: unknown) => void = () => undefined;
  const promise = new Promise<ImagePairOutcome>((resolve, reject) => {
    settle = resolve;
    strand = reject;
  });
  void Promise.all([input.fetchSide('base'), input.fetchSide('worktree')]).then(
    ([baseBytes, worktreeBytes]) => {
      // `dispose` is synchronous, so it either ran before this continuation
      // (nothing may be minted any more) or after both URLs exist (revokeAll
      // gets them). No interleaving can leave a minted URL unrevoked.
      if (disposed) return;
      const mint = (bytes: ArrayBuffer, format: ImageFormat): string => {
        const url = urls.create(new Blob([bytes], { type: IMAGE_MIME[format] }));
        created.push(url);
        return url;
      };
      const base = mint(baseBytes, input.formats.base);
      const worktree = mint(worktreeBytes, input.formats.worktree);
      settle({ base, worktree });
    },
    (error: unknown) => {
      if (disposed) return;
      // Objects pass through **untouched**. The reject value here is the engine's
      // `ApiError` shape (`code` / `messageKey` / `context`), which is what picks
      // the sentence and prints the measurement under it; wrapping it in an Error
      // would leave `toApiError` — the single unknown→ApiError mapper at the call
      // site — nothing to read, collapsing all five refusal arms into one
      // `E_UNKNOWN`. Only primitives are wrapped, and only so the rejection is
      // diagnosable in devtools rather than a bare value.
      strand(typeof error === 'object' && error !== null ? error : new Error(String(error)));
    },
  );
  function revokeAll(): void {
    while (created.length > 0) urls.revoke(created.pop() as string);
  }
  return {
    promise,
    dispose() {
      disposed = true;
      revokeAll();
      strand(new ImagePairAbandoned());
    },
  };
}
