import { Channel, invoke } from '@tauri-apps/api/core';
import type {
  AmendOptionsDto,
  ApiError,
  AppDirDto,
  AppDirKind,
  BranchTreeDto,
  CommitAndPushResultDto,
  CommitDetailDto,
  CommitOptionsDto,
  CommitResultDto,
  DiffBaseline,
  DiffScenarioDto,
  DetachDto,
  CheckoutOutcomeDto,
  DiscoveryDto,
  EditFinalNewlineDto,
  EditTerminatorDto,
  EolProfileDto,
  FileDiffDto,
  GitCapabilitiesDto,
  GitProbeDto,
  IgnoredListDto,
  IgnoreResultDto,
  IgnoreTarget,
  ImageSide,
  JobTraceDto,
  LfsInstallPreviewDto,
  LfsPlanDecisionDto,
  LfsPlanDto,
  LfsRunReportDto,
  LfsScopeDto,
  LfsStatusDto,
  LogFilterDto,
  LogFrontierDto,
  LogPageDto,
  OkDto,
  OpenRepositoryResultDto,
  RecentMessagesDto,
  Recovery,
  RecoveryAction,
  RepoCommand,
  RepoCommandResult,
  RollbackResultDto,
  Settings,
  ShellEvent,
  Snapshot,
  ToolCandidateDto,
  ToolCheckDto,
  ToolKindDto,
  UpdateStatusDto,
  WorktreeFileReadDto,
  WorktreeFileSaveDto,
  ToolLaunchDto,
  WhitespaceStrategy,
} from './types';
import { unwrapAnswer } from './frames';
import { windowLabel } from '../lib/windowRole';

declare global {
  interface Window {
    /** Injected by the Tauri webview bootstrap. */
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauri(): boolean {
  return typeof window !== 'undefined' && Boolean(window.__TAURI_INTERNALS__);
}

/**
 * Normalises anything rejected by `invoke` into an {@link ApiError}.
 *
 * `remote` is carried through when present. It is the one field a call site cannot
 * reconstruct: a repository commonly has several https remotes, and a login dialog that
 * has to guess which one failed can save a working credential to the wrong host — which
 * looks like a broken credential rather than a wrong target (DESIGN.md 2.10.4).
 *
 * `recovery` is carried through for the same reason: it is the engine's verdict on whether
 * the failure can be fixed at all, and it is derived from stderr the UI never sees. A
 * transport that dropped it would leave every error surface to re-guess that verdict from
 * `code`, which is how a second, drifting copy of the classification table gets born.
 */
export function toApiError(error: unknown): ApiError {
  if (typeof error === 'object' && error !== null) {
    const candidate = error as ApiError & { message?: unknown };
    if (typeof candidate.code === 'string' && typeof candidate.messageKey === 'string') {
      const recovery = recoveryOf(candidate.recovery);
      return {
        code: candidate.code,
        messageKey: candidate.messageKey,
        ...(typeof candidate.context === 'string' ? { context: candidate.context } : {}),
        ...(typeof candidate.remote === 'string' ? { remote: candidate.remote } : {}),
        ...(recovery ? { recovery } : {}),
      };
    }
    if (typeof candidate.message === 'string') {
      return { code: 'E_UNKNOWN', messageKey: candidate.message };
    }
  }
  return { code: 'E_UNKNOWN', messageKey: String(error) };
}

/**
 * Narrows a payload's `recovery` to {@link Recovery}, or `undefined`.
 *
 * The two scalar fields are re-checked rather than cast because they drive a button
 * label (a translation key) and a confirm gate: a half-written payload must degrade to
 * "no recovery offered" — the same state as an unrecognised failure — rather than
 * render an untranslated key or skip a confirmation.
 *
 * The `action.type` tag is deliberately *not* validated against a list here. The
 * vocabulary is the engine's and the union in `types.ts` mirrors it, so the one place
 * that must decide what is implementable is the dialog's exhaustive `switch` over
 * {@link RecoveryAction}: it fails to compile when the engine grows an arm, whereas a
 * duplicated tag list here would silently drop the new arm into the generic toast.
 */
function recoveryOf(value: unknown): Recovery | undefined {
  if (typeof value !== 'object' || value === null) return undefined;
  const raw = value as Record<string, unknown>;
  if (typeof raw.actionKey !== 'string' || typeof raw.destructive !== 'boolean') return undefined;
  const action = raw.action;
  if (typeof action !== 'object' || action === null) return undefined;
  if (typeof (action as Record<string, unknown>).type !== 'string') return undefined;
  return { actionKey: raw.actionKey, destructive: raw.destructive, action: action as RecoveryAction };
}

type Listener = (event: ShellEvent) => void;

/**
 * Owns the `Channel<ShellEvent>` handed to repo_log / repo_commit / etc. Each
 * repo activation gets a fresh channel and epoch: events from a previous repo
 * (or an older generation) are dropped instead of patching the wrong state.
 */
class ShellEventHub {
  private listeners = new Set<Listener>();
  private channel: Channel<ShellEvent> | null = null;
  private epoch = 0;
  private lastGeneration = -1;
  private activeRepoId: string | null = null;

  bindRepo(repoId: string | null): Channel<ShellEvent> {
    this.epoch += 1;
    this.lastGeneration = -1;
    this.activeRepoId = repoId;
    const epoch = this.epoch;
    const channel = new Channel<ShellEvent>();
    channel.onmessage = (event) => this.dispatch(event, epoch);
    this.channel = channel;
    // Register the window's single event sink; replacing on every rebind keeps
    // delivery exactly once after tab switches.
    void call('repo_subscribe', { channel }).catch(() => undefined);
    return channel;
  }

  currentChannel(): Channel<ShellEvent> {
    return this.channel ?? this.bindRepo(null);
  }

  subscribe(listener: Listener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private dispatch(event: ShellEvent, epoch: number): void {
    if (epoch !== this.epoch) return;
    // Job events carry `repoId: null` for repository-less work (clone); those
    // must reach the task center instead of being filtered by the active tab.
    //
    // Tab lifecycle events are exempt for the opposite reason: their whole point is
    // to report what happened to a tab the user is *not* looking at. Parking the
    // repository being left, or an LRU eviction the engine decided on its own, is
    // announced for a background tab, and a filter keyed on the active tab would
    // drop exactly those. The tab strip reads the badge from this event, so dropping
    // it would leave a live watcher drawn as parked (DESIGN.md 4.7 / 5.6).
    const repoId = event.repoId ?? null;
    const tabScoped = event.type === 'tabChanged';
    if (!tabScoped && repoId !== null && this.activeRepoId !== null && repoId !== this.activeRepoId) {
      return;
    }
    // Generation ordering belongs to the one content arm. A watch notice describes the
    // *watcher*, not the repository's content, and carries no generation; letting it
    // through the same comparison would either drop it as undefined-or-older or let it
    // advance a watermark it has nothing to do with — either way the change-list events
    // would start being discarded by a badge.
    if (event.type === 'snapshot') {
      if (event.generation < this.lastGeneration) return;
      this.lastGeneration = Math.max(this.lastGeneration, event.generation);
    }
    for (const listener of this.listeners) listener(event);
  }
}

export const shellEvents = new ShellEventHub();

/**
 * The longest request id this minter may produce (DESIGN.md 4.12.4 「统一信封
 * `{ requestId, command }」). Mirrors `ids::REQUEST_ID_MAX_BYTES` — same sum, same
 * derivations:
 *
 * * **8** — the longest window label the shell can mint: `cmdline::DETACH_WINDOW_PREFIX`
 *   (`"main-d"`, 6) plus the widest index in `cmdline::MAX_EXTRA_WINDOWS` = 10, i.e.
 *   2 digits → `main-d10`. `window-role.test.ts` pins the label spellings against
 *   `cmdline.rs`, and the Rust side pins the 8 against the same constants.
 * * **1** — the separator joining label and counter.
 * * **16** — the counter is a JavaScript number, so the last value that is still an
 *   exact integer is `Number.MAX_SAFE_INTEGER` = 9_007_199_254_740_991, whose decimal
 *   form is 16 digits; beyond it the counter has stopped counting, so a 17th digit
 *   cannot come from a correct minter and must not be admitted.
 */
const REQUEST_ID_MAX_BYTES = 8 + 1 + 16;

/**
 * Whether `id` could have come out of {@link nextRequestId} — the TypeScript mirror
 * of `ids::is_well_formed_request_id`, rule for rule: same bound, alphabet
 * `[a-zA-Z0-9_-]`, and the text after the **last** dash must be a non-empty run of
 * ASCII digits behind a non-empty label.
 *
 * Byte length vs UTF-16 length: every character the alphabet admits is one byte in
 * UTF-8 and one code unit in UTF-16, so the two measures agree on any value the
 * alphabet rule does not already reject; a multi-byte character can only make the
 * TS length *smaller* than Rust's byte length, and it is the alphabet rule that
 * rejects such values in both languages. No value can pass one mirror and fail the
 * other. `__tests__/requestId.test.ts` runs the Rust module's table through here.
 *
 * This is the same trust predicate the shell applies (`request.rs::from_command`),
 * used here only to decide what is safe to *show* the user as a 「诊断编号」 — a
 * value that did not come from our minter could not be grepped to anything.
 */
export function isWellFormedRequestId(id: string): boolean {
  if (id.length === 0 || id.length > REQUEST_ID_MAX_BYTES) return false;
  if (!/^[a-zA-Z0-9_-]+$/.test(id)) return false;
  const separator = id.lastIndexOf('-');
  if (separator === 0) return false;
  if (separator === -1) return false;
  return /^[0-9]+$/.test(id.slice(separator + 1));
}

/**
 * Per-window counter, the second half of every minted id (DESIGN.md 4.12.4).
 *
 * Module state is per-webview state — each window is its own JavaScript realm
 * (DESIGN.md 4.7 「每窗口 = 独立 webview」), so "per window" costs no key and no
 * coordination. Cross-window uniqueness comes from the label prefix instead, which
 * is why two windows may both be at counter 1 and still mint different ids.
 *
 * Not reset-safe by design: after a window reload the ids restart at 1. Log lines
 * are timestamped, a support report quotes one id from one failure, and a persisted
 * counter would buy nothing that the reload does not already erase.
 */
let requestIdCounter = 0;

/**
 * Mint the id for one request: `<window label>-<counter>`.
 *
 * The counter is clamped at `Number.MAX_SAFE_INTEGER` rather than wrapping: past it
 * a JS number stops incrementing exactly (the 16-digit bound above), so the clamp is
 * where monotonic *within this window's lifetime* becomes "the last value repeats"
 * after roughly 9e15 dispatches — at a sustained 100 000/s that is ~2856 years of
 * one window never closing, and a repeated id there beats an id the validator
 * rejects.
 *
 * The label is whatever `windowLabel()` reports; for every label the shell mints
 * (`main`, `main-<n>`, `main-d<n>`, all ≤ 8 of the alphabet) the id satisfies
 * {@link isWellFormedRequestId} by construction — `window-role.test.ts` pins those
 * spellings against `cmdline.rs`, so the shell cannot grow a label this minter would
 * mis-mint without a test failing first. A label from some other host (a test seam,
 * a devtools override) could produce an id the shell's own vetting downgrades to
 * "no id" (`request.rs`) — degraded, not dangerous, by the same argument the shell
 * documents for its trust predicate.
 *
 * Deliberate exemption: the frame-pull lane (`repo_frame_chunk`,
 * `repo_frame_release`) never calls this. It does not go through {@link call} —
 * `frames.ts` invokes directly to keep raw-arraybuffer payloads out of JSON — and
 * the shell declares no `request_id` parameter for those two commands, because an
 * over-cap answer is fetched by the frame machinery *on behalf of* the request that
 * already carries this id in its dispatch log line. `frames.ts` must also never
 * import `lib/windowRole.ts`: that module imports `isTauri` from here, and this
 * module imports `unwrapAnswer` from frames, so such an import would complete an
 * initialisation cycle.
 */
function nextRequestId(): string {
  requestIdCounter += 1;
  return `${windowLabel()}-${Math.min(requestIdCounter, Number.MAX_SAFE_INTEGER)}`;
}

/**
 * The minted id of a failed request, or `undefined`.
 *
 * {@link call} hangs the id it minted on every rejection, so this reads it back for
 * the failure dialog (DESIGN.md 4.12.4 「用户可在失败对话框里看到一个诊断编号」). It
 * re-checks with {@link isWellFormedRequestId} rather than trusting its own carrier:
 * the value is displayed verbatim and quoted to support, and a dialog that shows a
 * number nobody can grep has burned the one affordance the field exists for.
 */
export function failureRequestId(error: unknown): string | undefined {
  if (typeof error !== 'object' || error === null) return undefined;
  const candidate = (error as { requestId?: unknown }).requestId;
  return typeof candidate === 'string' && isWellFormedRequestId(candidate) ? candidate : undefined;
}

/**
 * Re-throw payload: the original rejection wearing the minted id.
 *
 * `Object.create` with an own `requestId` rather than a spread copy — the engine
 * payload's fields (`code`, `messageKey`, `context`, `remote`, `recovery`) stay
 * reachable through the prototype chain exactly as `toApiError` reads them, so the
 * carrier is invisible to every existing catch site, while `failureRequestId` finds
 * its own field as an own property. A spread would have to *enumerate* the original,
 * and an `Error` instance's `message` is not enumerable — a copy would silently
 * turn every non-engine rejection into `[object object]`-grade noise.
 *
 * Primitives are re-thrown unchanged: wrapping a string rejection in an object to
 * carry the id would change what `toApiError`'s `String(error)` fallback prints,
 * trading the message (the whole payload on that path) for the id. The shell always
 * rejects with the serialized `ApiError` object, so the un-instrumented case is
 * exactly the case that never reaches the failure dialog anyway.
 */
function withRequestId(rejection: unknown, requestId: string): unknown {
  if (typeof rejection !== 'object' || rejection === null) return rejection;
  return Object.create(rejection, {
    requestId: { value: requestId, enumerable: true, configurable: true, writable: true },
  });
}

/**
 * Every reply to a framed lane passes through the frame unwrapper
 * (`src/api/frames.ts`, DESIGN.md 4.10 「单条消息上限 1MB，超出分块」).
 *
 * One place rather than a wrapper at each call site: an over-cap answer must not be reachable by
 * a component at all, because a handoff object shaped like `{ __frame: … }` would otherwise type
 * as the declared DTO (the generator cannot see a host-side envelope) and surface as an empty
 * pane instead of the retry the copy table offers. Non-handoff replies are returned as the same
 * reference, so this is invisible to identity-sensitive stores.
 *
 * This is also the single funnel for the request-id envelope (DESIGN.md 4.12.4): every
 * app command goes through here, so exactly one line attaches the id, and no command
 * list to forget exists. The arg key is camelCase (`requestId`, not `request_id`)
 * because the Tauri macro rewrites every Rust parameter name to lowerCamelCase when it
 * builds the command's argument keys (`tauri-macros` `wrapper.rs`, default
 * `ArgumentCase::Camel`); the shell's `RequestId::from_command` then reads the value
 * back at that same key. The spread order lets no caller shadow the minted id — no
 * command *takes* a `requestId` parameter from UI code, and making that structurally
 * true is cheaper than documenting it per call site. On rejection the id rides back
 * through {@link withRequestId} so the failure dialog can show it.
 */
function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const requestId = nextRequestId();
  return invoke<unknown>(command, { ...args, requestId })
    .then(unwrapAnswer)
    .catch((rejection: unknown) => {
      throw withRequestId(rejection, requestId);
    }) as Promise<T>;
}

/**
 * Issue one of the two batch job cancels without making the caller wait for it
 * (DESIGN.md 4.2 「切换分支时能取消正在跑的 status」 / 4.10 「切换分支、关闭标签时批量
 * 取消」).
 *
 * Not awaited on purpose, and the reason is the executor split rather than taste: both
 * cancels run on the read executor while the checkout or close they precede runs on the
 * two-thread mutation executor (`blocking.rs`), so the flip lands on the running engine
 * while that command is still queued. Awaiting it here instead would serialize the pair
 * and the operation would still get its turn after the work it was meant to interrupt.
 *
 * Failure is logged, never surfaced: a branch switch or a close must not fail because
 * the cancellation it requested went wrong (2.13.1 「no control without effect」 - an
 * error toast would claim a decision the user never made and refuse an action they
 * already took). A cancel that *succeeds* needs no line either, because every flipped
 * job reports itself through its own `jobProgress` event.
 */
function fireJobsCancel(
  kind: 'jobsCancelRepo' | 'jobsCancelRepoReads',
  repoId: string,
): void {
  const command: RepoCommand = { type: kind, repoId };
  call<RepoCommandResult[typeof kind]>('repo_dispatch', { command }).catch((error: unknown) => {
    console.warn('[jobs] batch cancel rejected', kind, repoId, toApiError(error).messageKey);
  });
}

export const api = {
  repoOpen: (path: string): Promise<OpenRepositoryResultDto> => call('repo_open', { path }),
  repoClose: (repoId: string): Promise<null> => call('repo_close', { repoId }),
  repoRefresh: (repoId: string): Promise<Snapshot> => call('repo_refresh', { repoId }),
  /**
   * One page of the Log walk. `starts` are the walk's ROOTS — the tips selected in
   * `Branch ⌄` — sent on every request, page 1 to seed the walk and continuation
   * pages to name which walk they continue (the engine keys its cross-page dedup
   * ledger on the tip set plus the filter, DESIGN.md D96). An empty `starts` is
   * HEAD. They are reachability, never a filter: the branch axis lives here because
   * selecting branches changes which commits are reachable, which is the one thing
   * `LogFilterDto` is defined not to do (DESIGN.md D94 ②).
   */
  repoLog: (args: {
    repoId: string;
    frontier: LogFrontierDto[];
    starts: string[];
    limit: number;
    filter: LogFilterDto;
    channel?: Channel<ShellEvent>;
  }): Promise<LogPageDto> =>
    call('repo_log', {
      repoId: args.repoId,
      frontier: args.frontier,
      starts: args.starts,
      limit: args.limit,
      filter: args.filter,
      channel: args.channel ?? shellEvents.currentChannel(),
    }),
  repoLogDetail: (repoId: string, id: string): Promise<CommitDetailDto> => call('repo_log_detail', { repoId, id }),
  repoBranchTree: (repoId: string): Promise<BranchTreeDto> => call('repo_branch_tree', { repoId }),
  /**
   * Single-file diff for one path. `base` is mandatory rather than defaulted:
   * the header always states a comparison baseline (DESIGN.md 2.3 「右侧
   * `Current version` 决定对比基」), so every caller has one in hand, and a
   * second "absent means HEAD" spelling would be one more place for the label
   * and the content to disagree. The answer reports the baseline it actually
   * used in `FileDiffDto.base` — a fact, not an echo of this argument.
   */
  repoDiff: (
    repoId: string,
    path: string,
    base: DiffBaseline,
    strategy?: WhitespaceStrategy,
    context?: number,
  ): Promise<FileDiffDto> =>
    call('repo_diff', {
      repoId,
      path,
      base,
      strategy: strategy ?? null,
      context: context ?? null,
    }),
  repoCommitDiff: (
    repoId: string,
    id: string,
    path: string,
    strategy?: WhitespaceStrategy,
    context?: number,
  ): Promise<FileDiffDto> =>
    call('repo_commit_diff', { repoId, id, path, strategy: strategy ?? null, context: context ?? null }),
  /**
   * Raw bytes of one side of an image pair (imagediff plan §1). The Rust
   * command answers with `tauri::ipc::Response`, which the v2 bridge delivers
   * as an ArrayBuffer — no base64 hop; callers gate on `isTauri()`. `rev`
   * selects the side's content (see lib/imageDiff.ts `imageByteScope`);
   * `null` lets the engine use its own default for that side.
   */
  repoImageBytes: (repoId: string, path: string, side: ImageSide, rev?: string | null): Promise<ArrayBuffer> =>
    call('repo_image_bytes', { repoId, path, side, rev: rev ?? null }),
  repoStage: (repoId: string, paths: string[], stage: boolean): Promise<Snapshot> =>
    call('repo_stage', { repoId, paths, stage }),
  repoIgnore: (repoId: string, paths: string[], target: IgnoreTarget): Promise<IgnoreResultDto> =>
    call('repo_ignore', { repoId, paths, target }),
  /** Ignored paths of the worktree (DESIGN.md 2.11.1 "Show Ignored Files"). */
  repoListIgnored: (repoId: string): Promise<IgnoredListDto> => call('repo_list_ignored', { repoId }),
  /**
   * Read one working-tree file for the inline editor (DESIGN.md 2.3 row ⑨
   * 「✎ 编辑」). The answer is a tagged union rather than a
   * plain record: a file the editor *cannot* open — binary, not UTF-8, over the
   * inline budget, CR-only breaks, not a regular file — arrives as
   * `WorktreeFileReadDto.Refuse` with the engine's reason, so the panel can name the
   * limit it hit and fall back to the external editor instead of showing an empty
   * text area for a file it never read. `path` is echoed back in the engine's
   * canonical spelling; saves pass that echo, same rule as the ignore address above.
   */
  repoReadFile: (repoId: string, path: string): Promise<WorktreeFileReadDto> =>
    call('repo_read_file', { repoId, path }),
  /**
   * Replace one working-tree file from the inline editor (DESIGN.md 2.3). The extra
   * arguments are the read answer's *facts and choices* rather than a patch: a
   * whole-file replace is what lets an unchanged save write the file back unchanged,
   * and it is the shape that makes `token` mean "the bytes you were shown".
   * `terminator` / `finalNewline` are the two things a text area structurally cannot
   * carry (line breaks get normalized on assignment), `bom` is a read fact submitted
   * back rather than a user choice, and `eol` is only consulted when a `preserve`
   * policy has to invent a break for text that carries none.
   */
  repoSaveFile: (
    repoId: string,
    path: string,
    body: {
      text: string;
      terminator: EditTerminatorDto;
      finalNewline: EditFinalNewlineDto;
      bom: boolean;
      eol: EolProfileDto;
      token: string | null;
    },
  ): Promise<WorktreeFileSaveDto> =>
    call('repo_save_file', { repoId, path, ...body }),
  repoDeleteUntracked: (repoId: string, paths: string[]): Promise<null> =>
    call('repo_delete_untracked', { repoId, paths }),
  repoReveal: (repoId: string, path: string): Promise<string> => call('repo_reveal', { repoId, path }),
  /** Full command line for the configured editor, without running it (2.14.4). */
  toolPreview: (repoId: string, path: string, line?: number): Promise<ToolLaunchDto> =>
    call('tool_preview', { repoId, path, line: line ?? null }),
  /** Start the configured editor on a repository file (2.14.4). */
  repoOpenExternal: (repoId: string, path: string, line?: number): Promise<ToolLaunchDto> =>
    call('repo_open_external', { repoId, path, line: line ?? null }),
  /** Installed external tools the settings page can offer (2.14.4). */
  toolsDetect: (): Promise<ToolCandidateDto[]> => call('tools_detect', {}),
  /** Validates a template and returns the exact command line it produces (2.14.4). */
  toolsCheck: (template: string): Promise<ToolCheckDto> => call('tools_check', { template }),
  /** Full diff/merge command line for a scenario, without running it (2.14.4). */
  toolDiffPreview: (repoId: string, scenario: DiffScenarioDto): Promise<ToolLaunchDto> =>
    call('tool_diff_preview', { repoId, scenario }),
  /** Start the configured diff/merge tool on a scenario (2.14.4). */
  toolDiffOpen: (repoId: string, scenario: DiffScenarioDto): Promise<ToolLaunchDto> =>
    call('tool_diff_open', { repoId, scenario }),
  /** Full merge command line for a conflicted file, without running it (2.10.2). */
  toolMergePreview: (repoId: string, path: string): Promise<ToolLaunchDto> =>
    call('tool_merge_preview', { repoId, path }),
  /** Start the configured merge tool on a conflicted file (2.10.2). */
  toolMergeOpen: (repoId: string, path: string): Promise<ToolLaunchDto> =>
    call('tool_merge_open', { repoId, path }),
  /** Validates a diff/merge template of one kind against sample role files (2.14.4). */
  toolCheckKind: (template: string, kind: ToolKindDto): Promise<ToolCheckDto> =>
    call('tool_check_kind', { template, kind }),
  repoRollback: (repoId: string, paths: string[], deleteAdded: boolean): Promise<RollbackResultDto> =>
    call('repo_rollback', { repoId, paths, deleteAdded }),
  repoCommit: (args: {
    repoId: string;
    message: string;
    paths: string[];
    amend: boolean;
    amendOptions?: AmendOptionsDto;
    options?: CommitOptionsDto;
    channel?: Channel<ShellEvent>;
  }): Promise<CommitResultDto> =>
    call('repo_commit', {
      repoId: args.repoId,
      message: args.message,
      paths: args.paths,
      amend: args.amend,
      amendOptions: args.amendOptions ?? null,
      options: args.options ?? null,
      channel: args.channel ?? shellEvents.currentChannel(),
    }),
  repoCommitAndPush: (args: {
    repoId: string;
    message: string;
    paths: string[];
    amend: boolean;
    amendOptions?: AmendOptionsDto;
    options?: CommitOptionsDto;
    channel?: Channel<ShellEvent>;
  }): Promise<CommitAndPushResultDto> =>
    call('repo_commit_and_push', {
      repoId: args.repoId,
      message: args.message,
      paths: args.paths,
      amend: args.amend,
      amendOptions: args.amendOptions ?? null,
      options: args.options ?? null,
      channel: args.channel ?? shellEvents.currentChannel(),
    }),
  repoRecentMessages: (repoId: string, limit: number): Promise<RecentMessagesDto> =>
    call('repo_recent_messages', { repoId, limit }),
  /**
   * Checkout with the 2.10.4 pre-check: refuses instead of overwriting local
   * work. Stashing, unstaging and discarding are separate commands so each
   * escape stays explicit at every call site — and so the destructive one is
   * never reachable by an option flag on the safe one.
   */
  repoCheckoutBranchSmart: (repoId: string, name: string): Promise<CheckoutOutcomeDto> =>
    call('repo_checkout_branch_smart', { repoId, name }),
  /** Park the blocking changes in a stash entry, switch, then restore them. */
  repoCheckoutBranchStash: (repoId: string, name: string): Promise<CheckoutOutcomeDto> =>
    call('repo_checkout_branch_stash', { repoId, name }),
  /**
   * Move the staged removals the refusal names back into the working state, then
   * switch (2.10.4 「已暂存的删除」). Only the index moves, so this is the one exit
   * for that reason; the stash verb is refused there because popping can drop the
   * removal (measured `.tmp/checkoutprobe-1213/matrix32.log` FF1/FF2).
   */
  repoCheckoutBranchUnstage: (repoId: string, name: string): Promise<CheckoutOutcomeDto> =>
    call('repo_checkout_branch_unstage', { repoId, name }),
  /** Switch after throwing the blocking changes away (irreversible). */
  repoCheckoutBranchDiscard: (repoId: string, name: string): Promise<CheckoutOutcomeDto> =>
    call('repo_checkout_branch_discard', { repoId, name }),
  /**
   * Single typed dispatch entry point (DESIGN.md 4.12.4). `command` is the
   * serde-tagged `RepoCommand` union; the result is narrowed per command type.
   */
  dispatch: <C extends RepoCommand>(command: C): Promise<RepoCommandResult[C['type']]> =>
    call<RepoCommandResult[C['type']]>('repo_dispatch', { command }),
  // --- Git LFS (D88) -------------------------------------------------------
  // No new Tauri commands: every LFS call is a `RepoCommand` through
  // `repo_dispatch`, exactly how the submodule and worktree lanes travel. The
  // named entries exist so the store never hand-builds a tagged union at each
  // call site — the plan/run pair in particular must pass the engine's own
  // `LfsPlanDto` object through untouched (see each doc).
  /**
   * Read lane: gate, per-path kinds, engine truncation flag. Read-only and not
   * trust-gated engine-side, so it is safe to call for an untrusted repository
   * — the blocked-gate sentence is the whole answer there.
   */
  lfsStatus: (repoId: string): Promise<LfsStatusDto> =>
    api.dispatch({ type: 'lfsStatus', repoId }),
  /**
   * What `git lfs install --local` would meet, or `null` when there is nothing
   * to do. `null` is a value with UI meaning: the install action is HIDDEN, not
   * disabled — DESIGN 2.9.3 refuses a button for an action that cannot happen.
   */
  lfsInstallPreview: (repoId: string): Promise<LfsInstallPreviewDto | null> =>
    api.dispatch({ type: 'lfsInstallPreview', repoId }),
  /**
   * Run the install. Trust-gated engine-side. `force` replaces hooks git-lfs
   * does not own and reaches the engine only when the caller's preview had
   * `forceAvailable` — the gate lives with the evidence, not in the panel.
   */
  lfsInstall: (repoId: string, force: boolean): Promise<LfsInstallPreviewDto | null> =>
    api.dispatch({ type: 'lfsInstall', repoId, force }),
  /**
   * Decide a download without materialising content. The returned decision's
   * `plan` is what {@link api.lfsRun} must receive; never re-derive one.
   */
  lfsPlanFetch: (repoId: string, scope: LfsScopeDto): Promise<LfsPlanDecisionDto> =>
    api.dispatch({ type: 'lfsPlanFetch', repoId, scope }),
  /**
   * Decide a download PLUS the working-tree checkout. A separate verb because
   * the second half overwrites files — the confirm dialog is a different
   * sentence and `lfsRun` answers with a fresh snapshot only for this verb.
   */
  lfsPlanPull: (repoId: string, scope: LfsScopeDto): Promise<LfsPlanDecisionDto> =>
    api.dispatch({ type: 'lfsPlanPull', repoId, scope }),
  /**
   * Decide an upload. `remote` omitted (or null) means "resolve like the Push
   * button" — the engine-side default, so the panel does not guess remotes.
   */
  lfsPlanPush: (
    repoId: string,
    scope: LfsScopeDto,
    remote?: string | null,
  ): Promise<LfsPlanDecisionDto> =>
    api.dispatch({ type: 'lfsPlanPush', repoId, scope, remote: remote ?? null }),
  /**
   * Execute a confirmed plan as a cancellable job (`job.lfs_fetch|lfs_pull|lfs_push`).
   * `dryRun` previews without transferring; `plan` must be the exact object from
   * the decision. A non-dry pull resolves with a fresh `snapshot` to adopt via
   * `appStore.applySnapshot` before rendering change rows.
   */
  lfsRun: (repoId: string, plan: LfsPlanDto, dryRun: boolean): Promise<LfsRunReportDto> =>
    api.dispatch({ type: 'lfsRun', repoId, plan, dryRun }),
  // --- Job trace (DESIGN.md 4.12.8 / D90) -----------------------------------
  /**
   * One job's recorded shell calls, keyed by job id rather than repository (the
   * trace is per-operation — see the `jobTrace` arm doc in api/types.ts).
   * Read-only, answered from memory: a job that aged out resolves with
   * `unknownJob: true`, it does not reject, so callers render three distinct
   * short-list states rather than catching one error.
   */
  jobTrace: (id: number): Promise<JobTraceDto> => api.dispatch({ type: 'jobTrace', id }),
  /**
   * Cancel every cancellable job of one repository — the close half of DESIGN.md 4.10
   * 「切换分支、关闭标签时批量取消」.
   * Call this immediately *before* {@link api.repoClose}: closing the tab means the user
   * disowned everything running on that repository, and the engine's own backstop inside
   * `close` only catches what a second window starts in the gap between the two invokes.
   */
  cancelRepoJobs: (repoId: string): void => fireJobsCancel('jobsCancelRepo', repoId),
  /**
   * Cancel the read-shaped jobs of one repository before a checkout (DESIGN.md 4.2
   * 「切换分支时能取消正在跑的 status」). Narrower than {@link api.cancelRepoJobs} by
   * engine-side policy, not by UI choice: a branch switch may only interrupt work whose
   * interruption is idempotent, so a running push or pull is left alone.
   */
  cancelRepoReads: (repoId: string): void => fireJobsCancel('jobsCancelRepoReads', repoId),
  /** Probe the git executable the engine actually resolved (4.10). */
  gitProbe: (): Promise<GitProbeDto> => call('git_probe'),
  gitCapabilities: (): Promise<GitCapabilitiesDto> => call('git_capabilities'),
  settingsLoad: (): Promise<Settings> => call('settings_load'),
  /**
   * Re-read the live settings document *and* push it onto the engine, returning what
   * is now in force. Unlike `settingsLoad`, a missing document is a failure: the only
   * caller is the banner that says a document was refused, and answering it with
   * defaults would clear the banner while the engine stayed on defaults.
   */
  settingsReload: (): Promise<Settings> => call('settings_reload'),
  settingsSave: (settings: Settings): Promise<OkDto> => call('settings_save', { settings }),
  /** Writes the settings document the dialog is showing to a chosen path. */
  settingsExport: (settings: Settings, path: string): Promise<OkDto> =>
    call('settings_export', { settings, path }),
  /** Reads a settings file without applying it: Save is what persists. */
  settingsImport: (path: string): Promise<Settings> => call('settings_import', { path }),
  /** The folders the application writes into (2.13.1 隐私 "日志仅本地"). */
  settingsAppDirs: (): Promise<AppDirDto[]> => call('settings_app_dirs'),
  /** Reveals one of those folders; the backend resolves the path from the kind. */
  settingsOpenDir: (kind: AppDirKind): Promise<string> => call('settings_open_dir', { kind }),
  /**
   * Reveals the diagnostic log: the newest log file when one exists, the log
   * folder when nothing has been written yet (2.12.7 「Open Log」/「Open Log
   * File」). One command behind all three entry points, because "which file is
   * the log" is a fact owned by the writer (`src-tauri/src/logging.rs`), not a
   * choice each panel may make. Returns the path that was opened, so a caller
   * that shows a hint can show the truth.
   */
  settingsOpenLog: (): Promise<string> => call('settings_open_log'),
  /**
   * Record one webview-side failure in the diagnostic log (DESIGN.md 4.12.8).
   * Outside the specta registry like `remoteOpenWeb`: the payload is three plain
   * strings the engine forwards without reading fields, so generating a mirror DTO
   * would imply a wire contract the Rust half deliberately does not have — see
   * `src-tauri/src/uierror.rs`. The answer carries nothing either, which is why no
   * caller awaits it: the code reporting a crash has nothing to do with a success
   * flag, and a rejected report promise would itself be an unhandled rejection
   * inside the crash handler. The shell refuses unsupported `kind` values and
   * thins bursts on its side; this call stays fire-and-forget so the reporting
   * path cannot fail.
   */
  uiError: (kind: string, message: string, stack: string): void => {
    void call('ui_error', { kind, message, stack }).catch(() => undefined);
  },
  /**
   * Hand one *planned* URL to the OS default browser (DESIGN.md 2.12.6 Remote
   * node 「Open in Browser」). Outside the specta registry like
   * `repoImageBytes` (`src-tauri/src/remoteopen.rs` adds no DTO to register);
   * the engine re-validates the URL and answers with the URL it opened. Callers
   * pass only what `lib/remoteWeb.ts` planned — an unplanned URL is refused
   * engine-side with the same refusal copy.
   */
  remoteOpenWeb: (url: string): Promise<string> => call('remote_open_web', { url }),
  /**
   * "What is this path" for the open flow (2.13.4): repository at/above the
   * path, folder of candidate repositories, or a typed failure. Negative
   * outcomes are values (`{ type: 'failure' }`), never rejections — see
   * `src-tauri/src/discover.rs` for the contract. Desktop-only by nature (the
   * web platform cannot read the filesystem); callers gate on `isTauri()`.
   */
  repoDiscover: (path: string): Promise<DiscoveryDto> => call('repo_discover', { path }),
  /**
   * Does the system clipboard currently offer plain text? Answers the Paste row's
   * enablement (2.12.1). This is the only clipboard query that runs without an
   * explicit click, and it goes native on purpose: the web platform's equivalent
   * needs a permission the app deliberately does not ask for (see `clipboardBridge`).
   */
  clipboardProbeText: (): Promise<boolean> => call('clipboard_probe_text'),
  /** Clipboard text, read on the user's explicit Paste click. */
  clipboardReadText: (): Promise<string> => call('clipboard_read_text'),
  /**
   * Collects the repository path this window was launched with (2.13.4), once:
   * the shell parks a cold-start request because no listener exists yet when argv
   * is read. `null` when the window was not launched from a path. The window
   * argument is injected by Tauri, so the caller sends nothing.
   */
  cliTakeOpenPath: (): Promise<string | null> => call('cli_take_open_path'),
  /** Collects the clone URL this window was launched with (2.13.4), once. */
  cliTakeCloneUrl: (): Promise<string | null> => call('cli_take_clone_url'),
  /**
   * Reads the Diff pane this window was *detached* as (DESIGN.md 缺口二
   * 「在独立窗口中打开」). Like the two pulls above the shell parked it because no
   * listener exists when the window is built; unlike them there is no push
   * counterpart, because the sender already displays that pane and a second copy of
   * the event would duplicate a tab the user can see — and it is a *peek*, not a
   * take: the request is this window's whole content, so it is still there after a
   * reload (`launch.rs`'s `PendingLaunches::peek_detach`).
   */
  cliPeekDetach: (): Promise<DetachDto | null> => call('cli_peek_detach'),
  /**
   * Reveals an absolute path in the OS file manager without a repository session
   * (2.12.2 「最近仓库」 context menu). Desktop-only like every shell surface;
   * callers gate on `isTauri()`.
   */
  pathReveal: (path: string): Promise<string> => call('path_reveal', { path }),
  /**
   * Opens another application window (2.12.2 「Open in New Window」 / 「New
   * Window」). With `path`, the new window opens that repository exactly like
   * `git-desktop --new-window <path>`; without it, the window restores its session.
   * Resolves with the new window's label; rejects with `error.window_limit` /
   * `error.window_open_failed` copies the engine already ships.
   */
  windowNew: (path?: string): Promise<string> => call('window_new', { path: path ?? null }),
  /**
   * Detach one Diff pane into a window of its own (DESIGN.md 缺口二 「在独立窗口
   * 中打开」, D75 缺口二 对盘更正). The payload names both halves the new webview
   * needs — which repository to host and which pane to show — because the pane is
   * not restorable from a session: the detached window owns no persisted tab state.
   * Same failures as {@link windowNew}, returned rather than downgraded: the click
   * asked for a second window, so opening the pane *here* would silently double it.
   */
  tabDetach: (detach: DetachDto): Promise<string> => call('tab_detach', { detach }),
  /**
   * Self-update surface (DESIGN.md 4.11). Every one of these answers with the whole
   * {@link UpdateStatusDto} rather than a narrower payload: the panel is one
   * projection of one question, and a status object plus a separate progress object
   * can disagree about which version they describe. Desktop-only like every shell
   * surface; callers gate on `isTauri()`.
   */
  updateStatus: (): Promise<UpdateStatusDto> => call('update_status'),
  /**
   * Ask the endpoint once. `manual` is the 「检查更新」 button as opposed to the
   * startup check: a press bypasses the throttle, and the shell refuses nothing else
   * differently. An up-to-date app is a resolved promise with `offered: false`, not a
   * rejection — the most common outcome must not render as a failure.
   */
  updateCheck: (manual?: boolean): Promise<UpdateStatusDto> =>
    call('update_check', { manual: manual ? true : null }),
  /**
   * Fetch and verify the announced build without applying it. The bytes are parked,
   * so the user can be asked before anything is written; progress arrives on the
   * `update-progress` event, not through this promise.
   */
  updateDownload: (): Promise<UpdateStatusDto> => call('update_download'),
  /**
   * Hand the parked bytes to the installer. `relaunch` asks the *installer* to reopen
   * the app; it is not a promise that this process survives — on Windows the plugin
   * exits either way, so the caller must render the install as terminal rather than
   * wait to see what happens.
   */
  updateInstall: (version: string, relaunch?: boolean): Promise<OkDto> =>
    call('update_install', { version, relaunch: relaunch === undefined ? null : relaunch }),
  /**
   * 「跳过此版本」, and the way back out of it. Sends the exact version declined
   * rather than a flag, so a newer release is offered again and a security patch on
   * the dismissed line is not hidden. Resolves with the recomputed status: the shell
   * re-derives the offer, so no network call is needed to see the effect.
   */
  updateDismiss: (version?: string | null): Promise<UpdateStatusDto> =>
    call('update_dismiss', { version: version ?? null }),
};

/**
 * Shared unwrap for the dialog plugin: it answers with a string, an array (it
 * is asked for `multiple: false`, but the return type allows both) or null.
 */
function firstSelection(selected: string | string[] | null): string | null {
  if (typeof selected === 'string') return selected;
  if (Array.isArray(selected)) return selected[0] ?? null;
  return null;
}

/**
 * Native folder picker. `title` is passed in already translated: the shell
 * renders it verbatim into the OS dialog, so it must not be a hard-coded
 * literal here. Returns null outside Tauri or when cancelled.
 */
export async function pickDirectory(title: string): Promise<string | null> {
  if (!isTauri()) return null;
  try {
    const dialog = await import('@tauri-apps/plugin-dialog');
    return firstSelection(await dialog.open({ directory: true, multiple: false, title }));
  } catch {
    return null;
  }
}

export interface FilePickOptions {
  /** Translated dialog title (rendered verbatim by the OS). */
  title: string;
  /** Translated label of the extension group. */
  filterName: string;
  /** Extensions without a leading dot; empty means no filter is offered. */
  extensions: string[];
}

/** Native single-file picker; returns null outside Tauri or when cancelled. */
export async function pickFile(options: FilePickOptions): Promise<string | null> {
  if (!isTauri()) return null;
  try {
    const dialog = await import('@tauri-apps/plugin-dialog');
    const selected = await dialog.open({
      directory: false,
      multiple: false,
      title: options.title,
      filters: options.extensions.length > 0
        ? [{ name: options.filterName, extensions: options.extensions }]
        : undefined,
    });
    return firstSelection(selected);
  } catch {
    return null;
  }
}


export interface FileSaveOptions extends FilePickOptions {
  /** Suggested file name including its extension. */
  defaultName: string;
}

/**
 * Native save dialog. Like `pickFile`, the title and the filter label arrive
 * already translated so no OS dialog ever shows a hard-coded literal.
 * Returns null outside Tauri or when cancelled.
 */
export async function pickSaveFile(options: FileSaveOptions): Promise<string | null> {
  if (!isTauri()) return null;
  try {
    const dialog = await import('@tauri-apps/plugin-dialog');
    const selected = await dialog.save({
      title: options.title,
      defaultPath: options.defaultName,
      filters: options.extensions.length > 0
        ? [{ name: options.filterName, extensions: options.extensions }]
        : undefined,
    });
    return firstSelection(selected);
  } catch {
    return null;
  }
}