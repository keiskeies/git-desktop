/**
 * Unit tests for the snapshot pull coordinator (DESIGN.md 4.10 「大对象（diff、
 * 文件内容）不随事件推：事件只带 oid / 路径，UI 按需拉取」 — the notice/pull split
 * introduced when the pushed `snapshot` event became a header-plus-counters frame).
 *
 * `lib/snapshotPull.ts` owns one decision — *when the shell asks the engine for a
 * change list* — and its module doc names the three failures the decision exists to
 * prevent. These tests are arranged around that list; each one fails on a plausible
 * future edit, named inline:
 *
 * 1. **The skip test** fails the day `note` compares against anything other than
 *    the painted watermark. A notice and the rows it describes share a generation,
 *    so re-fetching a covered notice would re-pull after every stage/undo command
 *    whose answer already carried the new list — the exact waste the watermark is.
 * 2. **The single-fetch test** fails if `apply` is ever handed something other than
 *    the fetched snapshot, or if one notice can produce more than one framed
 *    transfer (`api/dispatch fetchSnapshot` is a real round trip).
 * 3. **The burst test** fails if `mergePending` drops newest-wins (a queue that
 *    re-asks each superseded generation in turn, or a pending slot that keeps the
 *    first notice and then skips its follow-up against the stale number) — the
 *    follow-up existing *at all* is the pin that the merged slot holds the newest.
 * 4. **The in-flight test** fails if `request` ever starts a run while one is
 *    already running for that repository; that overlap is what makes "older reply
 *    overwrites newer rows" reachable, so the rig counts live fetches per repo and
 *    pins the maximum at one.
 * 5. **The wake tests** fail if `pull` grows a generation guard (a woken tab would
 *    keep showing rows the engine released when it suspended the session — 4.7
 *    挂起), or if a failed `pull` retried itself (spinning against a repository
 *    refusing the question) while a queued *notice* generation stops re-arming.
 * 6. **The merge-order test** fails the day the two questions are collapsed into one
 *    slot: whichever arrival order drops the wake, an activation that happens to land
 *    while a notice-driven fetch is running is answered by *that* fetch and then
 *    discharged — leaving a woken tab on rows the suspended session released, with no
 *    notice obliged to ask again. Both orders must owe exactly the same follow-up.
 * 7. **The failure test** fails if a rejected fetch applies a half answer, resets
 *    the watermark, or swallows the error (the default `report` is what keeps the
 *    store's console-only lane from exploding on a constructor call).
 * 8. **The monotonic test** fails if `remember` starts storing whatever the last
 *    caller passed: a reply the store rejected as stale would rewind the watermark
 *    and re-arm a pull for rows that are already on screen.
 * 9. **The forget tests** fail if a closed repository keeps any state: the engine
 *    derives a repository id from the canonical path, so reopening the same folder
 *    re-uses the id, and a leftover watermark would skip the first notice of the
 *    new session. They also pin the two drops — a queued follow-up must not fire
 *    for a dead session, and a cleared in-flight mark must not hold the *new*
 *    session's first question hostage behind a reply that can no longer be valid.
 *
 * No harness import: `snapshotPull.ts` imports only types, so — unlike the store
 * tests — there is no browser global to shim, matching the module's own promise
 * that it holds no state beyond its maps. The rig's fake `fetch` returns a gate the
 * test opens by hand, so every ordering assertion is driven by resolved promises,
 * never by wall-clock sleeps: the coordinator has no timers, so the tests have none
 * either. Generations are named constants, each derived from the one before it
 * where the arithmetic is the point.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import type { Snapshot } from '../../api/types';
import { SnapshotPullCoordinator } from '../snapshotPull';

const REPO_A = 'repo-a';
const REPO_B = 'repo-b';
const REPO_C = 'repo-c';

/** The `schemaVersion` the engine stamps today (same literal as the keycapture fixture). */
const WIRE_SCHEMA_VERSION = 1;

/**
 * A wire-shaped snapshot with only the two facts the coordinator reads: identity
 * and generation. `changes` stays empty because the coordinator never inspects
 * rows — asserting with them would test the store, not this module.
 */
const snapshotAt = (repoId: string, generation: number): Snapshot => ({
  schemaVersion: WIRE_SCHEMA_VERSION,
  repoId,
  repoRoot: `/repos/${repoId}`,
  detached: false,
  generation,
  status: { added: 0, modified: 0, deleted: 0, renamed: 0, untracked: 0, conflicted: 0, total: 0 },
  changes: [],
  moduleRoots: [],
  shallow: false,
});

/** A hand-openable promise — the only scheduling primitive these tests use. */
interface Gate {
  readonly promise: Promise<Snapshot>;
  resolve(snapshot: Snapshot): void;
  reject(error: unknown): void;
}

function gate(): Gate {
  // The Promise executor runs synchronously, so the definite assignments below
  // are really there by the time `gate()` returns.
  let resolve!: (snapshot: Snapshot) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<Snapshot>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

interface Rig {
  readonly coord: SnapshotPullCoordinator;
  /** Every `fetch` call in order; the gate is the caller's handle on its answer. */
  readonly started: { repoId: string; gate: Gate }[];
  readonly applied: Snapshot[];
  readonly reported: { repoId: string; error: unknown }[];
  /** Highest number of simultaneously-unsettled fetches ever seen, per repository. */
  readonly maxLive: Map<string, number>;
  gatesFor(repoId: string): Gate[];
}

/**
 * Fetch/apply/report triple, hand-rolled like every other test here (no mocking
 * library). The live counter is decremented from the gate's own settle handlers —
 * attached before the coordinator awaits the promise — so it measures "a fetch the
 * engine has not answered yet", which is exactly the window two overlapping pulls
 * would need in order to land out of order.
 */
function makeRig(): Rig {
  const started: { repoId: string; gate: Gate }[] = [];
  const applied: Snapshot[] = [];
  const reported: { repoId: string; error: unknown }[] = [];
  const live = new Map<string, number>();
  const maxLive = new Map<string, number>();
  const fetch = (repoId: string): Promise<Snapshot> => {
    const entry = gate();
    started.push({ repoId, gate: entry });
    const now = (live.get(repoId) ?? 0) + 1;
    live.set(repoId, now);
    maxLive.set(repoId, Math.max(maxLive.get(repoId) ?? 0, now));
    const retire = () => live.set(repoId, (live.get(repoId) ?? 1) - 1);
    entry.promise.then(retire, retire);
    return entry.promise;
  };
  const coord = new SnapshotPullCoordinator(
    fetch,
    (snapshot) => applied.push(snapshot),
    (repoId, error) => reported.push({ repoId, error }),
  );
  return {
    coord,
    started,
    applied,
    reported,
    maxLive,
    gatesFor: (repoId) => started.filter((entry) => entry.repoId === repoId).map((entry) => entry.gate),
  };
}

/**
 * Drain the coordinator's microtask chain after opening a gate: one hop wakes the
 * `await this.fetch(...)` continuation, the next carries the re-entrant follow-up
 * `run` it may start in the same turn, and the last is slack for the chain's tail.
 * A fixed bound, not a wait — nothing here races a timer.
 */
const SETTLE_TICKS = 3;
async function settle(): Promise<void> {
  for (let hop = 0; hop < SETTLE_TICKS; hop += 1) await Promise.resolve();
}

/* ---------------------------------------------------------------------------
 * 1–2. What a notice is allowed to ask for.
 * ------------------------------------------------------------------------- */

test('note: a notice at or below the painted generation fetches zero times', async () => {
  // A stage/undo command answer goes through `applySnapshot` → `remember`, so the
  // notice the same change set pushes afterwards describes rows already on screen.
  // Re-fetching it would double every command with a framed round trip.
  const rig = makeRig();
  const G_ON_SCREEN = 9;
  rig.coord.remember(REPO_A, G_ON_SCREEN);

  rig.coord.note(REPO_A, G_ON_SCREEN); // same generation — the exact skip case
  rig.coord.note(REPO_A, G_ON_SCREEN - 1); // and one below it
  assert.equal(rig.started.length, 0, 'a covered notice may not open a fetch');
  assert.equal(rig.coord.isBusy(REPO_A), false);
  assert.equal(rig.coord.paintedGeneration(REPO_A), G_ON_SCREEN);
});

test('note: a newer notice fetches exactly once and apply receives the fetched snapshot', async () => {
  const rig = makeRig();
  const G_BEFORE = 3;
  const G_NOTICE = G_BEFORE + 1;
  rig.coord.remember(REPO_A, G_BEFORE);

  rig.coord.note(REPO_A, G_NOTICE);
  assert.equal(rig.started.length, 1, 'one notice, one fetch');
  assert.equal(rig.started[0].repoId, REPO_A, 'the fetch is asked for this repository');

  const fetched = snapshotAt(REPO_A, G_NOTICE);
  rig.started[0].gate.resolve(fetched);
  await settle();
  assert.equal(rig.applied.length, 1);
  // The applier gets the fetched snapshot itself, not a re-read or a rebuild — the
  // store's generation guard is the only authority on whether the rows land.
  assert.equal(rig.applied[0], fetched);
  assert.equal(rig.coord.paintedGeneration(REPO_A), G_NOTICE);
  assert.equal(rig.started.length, 1, 'the fetch that painted this generation must not re-ask it');
  assert.equal(rig.coord.isBusy(REPO_A), false);
});

/* ---------------------------------------------------------------------------
 * 3–4. Bursts and ordering: one fetch at a time, newest question only.
 * ------------------------------------------------------------------------- */

test('a notice burst during one fetch coalesces into one follow-up covering the newest generation', async () => {
  // One IDE save-all, three notices before the watcher debounce settles. The fetch
  // answers at G_ANSWERED (the engine caught up mid-round-trip but not all the way),
  // so a follow-up is owed — and only one, for the NEWEST queued generation.
  const rig = makeRig();
  const G_OLDEST = 10;
  const G_ANSWERED = G_OLDEST + 1;
  const G_LATEST = G_ANSWERED + 1;

  rig.coord.note(REPO_A, G_OLDEST); // opens fetch #1
  rig.coord.note(REPO_A, G_ANSWERED); // both land while fetch #1 is in flight…
  rig.coord.note(REPO_A, G_LATEST); // …and merge into the pending slot
  assert.equal(rig.started.length, 1, 'a notice during a fetch must not open a second one');
  assert.equal(rig.coord.isBusy(REPO_A), true);

  rig.started[0].gate.resolve(snapshotAt(REPO_A, G_ANSWERED));
  await settle();
  // The follow-up existing at all is the proof the pending slot kept G_LATEST: had
  // the merge kept G_ANSWERED, the `next <= painted` guard would have swallowed it
  // (11 <= 11) and the newest notice would never be answered. And it is exactly one:
  // a per-notice queue would keep asking G_OLDEST and G_ANSWERED in turn.
  assert.equal(rig.started.length, 2, 'one coalesced follow-up, nothing more');
  rig.gatesFor(REPO_A)[1].resolve(snapshotAt(REPO_A, G_LATEST));
  await settle();
  assert.equal(rig.coord.paintedGeneration(REPO_A), G_LATEST);
  assert.equal(rig.applied.length, 2, 'the burst ends painted at the newest generation');
  rig.coord.note(REPO_A, G_LATEST);
  assert.equal(rig.started.length, 2, 'and the newest notice is now covered');
});

test('a repository never has two fetches in flight — the out-of-order overwrite race is unreachable', async () => {
  // Notices plus a failure-driven retry across two repositories: fetches of
  // *different* repos may overlap; of the *same* repo, never — that overlap is the
  // only way an older reply could land after a newer one.
  const rig = makeRig();
  const G_A1 = 10;
  const G_A2 = G_A1 + 1;
  const G_B1 = 10; // per-repository counters, so equal numbers are fine

  rig.coord.note(REPO_A, G_A1); // fetch #A running
  rig.coord.note(REPO_A, G_A2); // queued behind it, must not open a second one
  rig.coord.note(REPO_B, G_B1); // the other repo may run concurrently
  assert.equal(rig.started.length, 2);
  assert.equal(rig.maxLive.get(REPO_A), 1);
  assert.equal(rig.maxLive.get(REPO_B), 1);

  rig.gatesFor(REPO_B)[0].resolve(snapshotAt(REPO_B, G_B1));
  rig.gatesFor(REPO_A)[0].reject(new Error('watcher restart mid-flight'));
  await settle();
  // A rejects, but G_A2 was queued as a generation, so exactly one retry runs —
  // and still one at a time.
  assert.equal(rig.gatesFor(REPO_A).length, 2);
  rig.gatesFor(REPO_A)[1].resolve(snapshotAt(REPO_A, G_A2));
  await settle();

  assert.equal(rig.maxLive.get(REPO_A), 1, 'REPO_A never had two live fetches');
  assert.equal(rig.maxLive.get(REPO_B), 1, 'REPO_B never had two live fetches');
  assert.equal(rig.coord.isBusy(REPO_A), false);
  assert.equal(rig.coord.isBusy(REPO_B), false);
});

/* ---------------------------------------------------------------------------
 * 5–7. The wake case, the order its question arrives in, and the failure paths.
 * ------------------------------------------------------------------------- */

test('pull: the wake case fetches painted rows; a failed pull is discharged, a queued notice is re-armed', async () => {
  const rig = makeRig();
  const G_PAINTED = 20;
  rig.coord.remember(REPO_A, G_PAINTED);

  // Returning to a parked tab: the watermark says "covered", yet the engine may have
  // released these rows when it suspended the session (4.7 挂起 releases the status
  // engine), and no notice is coming. A guard here — the obvious "optimisation" —
  // is what would leave the woken tab showing rows that no longer exist.
  rig.coord.note(REPO_A, G_PAINTED);
  assert.equal(rig.started.length, 0, 'a covered notice still fetches nothing');
  rig.coord.pull(REPO_A);
  assert.equal(rig.started.length, 1, 'pull ignores the watermark');

  // A failing wake is one-shot: the wake was this run's own question, and a run does
  // not re-issue the question it just failed to answer — that would spin against a
  // repository refusing it (the queued-generation case below is the contrast).
  // The rejection is the wire shape (`api/commands.call` rejects with the engine's
  // `ApiError`, and a wake on a tab closed between activation and reply is exactly
  // `repo.not_found`) rather than a bare `Error`, because the store's report lane
  // reads `toApiError(error).messageKey` off it.
  rig.started[0].gate.reject({ code: 'repo.not_found', messageKey: 'error.repo_not_found' });
  await settle();
  assert.equal(rig.started.length, 1, 'the coordinator must not retry its own pull');
  assert.equal(rig.reported.length, 1);
  assert.equal(rig.coord.isBusy(REPO_A), false, 'a discharged pull leaves nothing pending');
  // But the next activation is a fresh question, not a permanently disarmed lane.
  rig.coord.pull(REPO_A);
  assert.equal(rig.started.length, 2);
  rig.gatesFor(REPO_A)[1].resolve(snapshotAt(REPO_A, G_PAINTED));
  await settle();

  // The contrast: a *notice* generation queued behind a fetch survives that fetch's
  // failure re-armed — the notice is the engine asserting newer rows exist, and
  // until they are painted the question is still open.
  const G_QUEUED = 21;
  rig.coord.note(REPO_B, G_QUEUED); // opens REPO_B fetch #1
  rig.coord.note(REPO_B, G_QUEUED + 1); // queued behind it
  rig.gatesFor(REPO_B)[0].reject(new Error('status scan failed'));
  await settle();
  assert.equal(rig.gatesFor(REPO_B).length, 2, 'the queued generation re-arms after failure');
  rig.gatesFor(REPO_B)[1].reject(new Error('status scan failed again'));
  await settle();
  assert.equal(rig.gatesFor(REPO_B).length, 2, 'but the queue is consumed, not re-armed by its own failure');
  assert.equal(rig.coord.isBusy(REPO_B), false);
});

test('an activation landing during a notice-driven fetch is answered together with that notice, in either order', async () => {
  // The two questions arrive from different callers in the same window: the watcher
  // pushed a notice while a fetch was already running, and the user clicked back into
  // the tab before that fetch came home. Collapsing them into one pending slot loses
  // one of them — and losing the wake is silent, because no later notice is obliged to
  // ask it, while losing the generation leaves the counters the notice already painted
  // describing rows nobody ever fetched.
  //
  // `owes` is the whole point of each row, and the three rows pin it from different
  // sides: the first two differ only in arrival order (an order-dependent answer is
  // the bug), the third queues a generation the in-flight fetch *does* answer, so only
  // the wake can owe the follow-up — drop the wake branch and that row goes stale.
  const G_IN_FLIGHT = 30;
  const G_BEHIND = G_IN_FLIGHT + 1;
  const cases = [
    { name: 'wake queued behind a newer notice', repoId: REPO_A, noticeFirst: true, noticeAt: G_BEHIND },
    { name: 'notice queued behind a wake', repoId: REPO_B, noticeFirst: false, noticeAt: G_BEHIND },
    {
      name: 'wake with a notice the running fetch already answers',
      repoId: REPO_C,
      noticeFirst: true,
      noticeAt: G_IN_FLIGHT,
    },
  ];
  for (let index = 0; index < cases.length; index += 1) {
    const { name, repoId, noticeFirst, noticeAt } = cases[index];
    const rig = makeRig();

    rig.coord.note(repoId, G_IN_FLIGHT); // opens fetch #1
    if (noticeFirst) {
      rig.coord.note(repoId, noticeAt);
      rig.coord.pull(repoId);
    } else {
      rig.coord.pull(repoId);
      rig.coord.note(repoId, noticeAt);
    }
    assert.equal(rig.started.length, 1, `${name}: still one fetch at a time`);

    // The engine answers fetch #1 at the generation it was opened for: that answer was
    // read before the wake existed, so it cannot be what satisfies the wake — a
    // follow-up is owed in every row, the third one by the wake alone.
    rig.gatesFor(repoId)[0].resolve(snapshotAt(repoId, G_IN_FLIGHT));
    await settle();
    assert.equal(rig.gatesFor(repoId).length, 2, `${name}: the merge owes exactly one follow-up`);
    assert.equal(rig.maxLive.get(repoId), 1, `${name}: never two live fetches`);

    rig.gatesFor(repoId)[1].resolve(snapshotAt(repoId, noticeAt));
    await settle();
    const applied = rig.applied.filter((snapshot) => snapshot.repoId === repoId);
    assert.equal(applied.length, 2, `${name}: both answers reach the applier`);
    assert.ok(
      applied[applied.length - 1].generation >= noticeAt,
      `${name}: ends at or past the newest notice`,
    );
    assert.ok(rig.coord.paintedGeneration(repoId) >= noticeAt);
    assert.equal(rig.coord.isBusy(repoId), false, `${name}: the merge is discharged, not re-armed`);
    rig.coord.note(repoId, noticeAt);
    assert.equal(rig.gatesFor(repoId).length, 2, `${name}: the notice is now covered`);
  }
});

test('a rejected fetch reports, applies nothing, and leaves the watermark for the next notice', async () => {
  const rig = makeRig();
  const G_ON_SCREEN = 40;
  const G_NEXT = G_ON_SCREEN + 1;
  const G_AFTER = G_NEXT + 1;
  rig.coord.remember(REPO_A, G_ON_SCREEN);
  const FAILURE = { code: 'E_STATUS_FAILED' };

  rig.coord.note(REPO_A, G_NEXT);
  rig.started[0].gate.reject(FAILURE);
  await settle();
  // The rows on screen stay as they are: a background pull must not rewrite a
  // workspace into an error pane (5.10 不重复打扰已经恢复的错误).
  assert.equal(rig.applied.length, 0);
  assert.equal(rig.reported.length, 1);
  assert.equal(rig.reported[0].repoId, REPO_A);
  assert.equal(rig.reported[0].error, FAILURE, 'the error reaches report untouched');
  // Neither reset nor moved: the failure paints nothing, so the watermark is a lie
  // in neither direction — and the next higher notice must therefore still fetch.
  assert.equal(rig.coord.paintedGeneration(REPO_A), G_ON_SCREEN);
  rig.coord.note(REPO_A, G_AFTER);
  assert.equal(rig.started.length, 2, 'the failed generation stays unfetched, the next one fetches');
  rig.gatesFor(REPO_A)[1].resolve(snapshotAt(REPO_A, G_AFTER));
  await settle();
  assert.equal(rig.coord.paintedGeneration(REPO_A), G_AFTER);

  // The third constructor argument has a default for a reason: a coordinator built
  // without a report must swallow a rejection, not throw it out of the microtask
  // queue as an unhandled error.
  const silentApplies: Snapshot[] = [];
  new SnapshotPullCoordinator(
    () => Promise.reject(FAILURE),
    (snapshot) => silentApplies.push(snapshot),
  );
  await settle();
  assert.equal(silentApplies.length, 0);
});

/* ---------------------------------------------------------------------------
 * 8–9. The watermark itself, and its expiry.
 * ------------------------------------------------------------------------- */

test('remember is monotonic: a stale reply cannot rewind the watermark and re-arm a pull', async () => {
  const rig = makeRig();
  const G_FIRST_PAINT = 1; // the first snapshot after open
  const G_AHEAD = 50;
  const G_STALE = G_AHEAD - 1; // a late answer the store already refused as stale

  rig.coord.remember(REPO_A, G_FIRST_PAINT);
  assert.equal(rig.coord.paintedGeneration(REPO_A), G_FIRST_PAINT, 'the first remember sets even a low value');
  rig.coord.remember(REPO_A, G_AHEAD);
  rig.coord.remember(REPO_A, G_STALE); // rewinding this would re-arm a pull for visible rows
  assert.equal(rig.coord.paintedGeneration(REPO_A), G_AHEAD);

  rig.coord.note(REPO_A, G_STALE);
  rig.coord.note(REPO_A, G_AHEAD);
  assert.equal(rig.started.length, 0, 'neither a lower nor the equal generation re-fetches after the rewind attempt');
});

test('forget returns a repository id to a fresh -1 and drops pending and in-flight state', async () => {
  const rig = makeRig();

  // Why ids get reused: the engine derives the repository id from the canonical
  // path (`RepoId::new(display_path(canonical))` in the open lane), so closing a
  // tab and reopening the same folder lands on the SAME id. A watermark left from
  // the old session would tell the new one its first notice is already painted.
  const G_OLD_SESSION = 60;
  rig.coord.remember(REPO_A, G_OLD_SESSION);
  rig.coord.forget(REPO_A);
  assert.equal(rig.coord.paintedGeneration(REPO_A), -1, 'the documented fresh value');
  rig.coord.note(REPO_A, G_OLD_SESSION);
  assert.equal(rig.started.length, 1, 'the same generation that was skipped before is fetched after a reopen');

  // A queued follow-up is dropped: fetch #1 answers below the queued generation,
  // which would normally owe a second run — but the repository it was queued for
  // has no tab any more, so the answer must not chase it.
  const G_IN_FLIGHT = 70;
  const G_QUEUED = G_IN_FLIGHT + 1;
  rig.coord.note(REPO_B, G_IN_FLIGHT);
  rig.coord.note(REPO_B, G_QUEUED);
  rig.coord.forget(REPO_B);
  rig.gatesFor(REPO_B)[0].resolve(snapshotAt(REPO_B, G_IN_FLIGHT));
  await settle();
  assert.equal(rig.gatesFor(REPO_B).length, 1, 'the queued generation died with the tab');
  assert.equal(rig.coord.isBusy(REPO_B), false);

  // The in-flight mark is dropped too: the new session on a reused id must be able
  // to ask its first question immediately, not queue behind a reply that can no
  // longer be valid. The two answers DO overlap — deliberately, and the applied
  // log shows the older one arriving last and still being handed to the applier:
  // this module keeps exactly one guard (the store's generation check), never two.
  const G_DEAD_SESSION = 80;
  const G_FRESH_SESSION = G_DEAD_SESSION + 1;
  rig.coord.note(REPO_C, G_DEAD_SESSION); // the doomed session's fetch…
  rig.coord.forget(REPO_C); // …closed while still unanswered
  rig.coord.note(REPO_C, G_FRESH_SESSION); // the reopened id asks right away
  assert.equal(rig.gatesFor(REPO_C).length, 2, 'a dead reply cannot hold the new session hostage');
  rig.gatesFor(REPO_C)[1].resolve(snapshotAt(REPO_C, G_FRESH_SESSION));
  rig.gatesFor(REPO_C)[0].resolve(snapshotAt(REPO_C, G_DEAD_SESSION)); // lands last, out of order
  await settle();
  assert.deepEqual(
    rig.applied.filter((snapshot) => snapshot.repoId === REPO_C).map((snapshot) => snapshot.generation),
    [G_FRESH_SESSION, G_DEAD_SESSION],
    'the coordinator applies what arrives and lets the store drop the stale one',
  );
});
