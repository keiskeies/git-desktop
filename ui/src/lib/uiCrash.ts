/**
 * uiCrash.ts — the UI's own crash channel (there was none, and the app went blind).
 *
 * The incident this file exists for: a `useSyncExternalStore` update loop threw
 * `Maximum update depth exceeded` during render, no error boundary in `ui/src` caught
 * it, no `window.onerror` listener had been installed, React 18 unmounted `#root` on
 * the uncaught render error, and the user was left staring at a blank WebView2 inside
 * intact window chrome. Every fact that would have named the loop — the message, the
 * component stack — died with the tree.
 *
 * The contract is deliberately small:
 * - **Normalize** anything that can fail — an `Error`, a rejection reason, a thrown
 *   string, a `window` `ErrorEvent` — into one string-typed {@link UiCrashReport}.
 *   A report is plain strings so it can cross the IPC boundary to the shell's log
 *   without any serializer on either side needing to understand an `Error`.
 * - **One sink, installed from outside.** {@link setUiCrashSink} is the seam the
 *   composition root wires to the Rust log (main.tsx). This module never imports
 *   `@tauri-apps/*`: it has to keep working under the Node test runner with no Tauri
 *   host, and a sink the test cannot swap is a sink nothing can test. With no sink
 *   installed a report goes to `console.error` — worse than the log file, never as
 *   bad as the silence this file replaced.
 * - **Never become the failure.** Reporting runs inside the worst code path the app
 *   has; every exit here is wrapped, and a throwing sink or a hostile `toString`
 *   degrades to `console.error`, never to a second crash.
 * - **Deduplicate with a cap**, because the class of bug that reaches this file is
 *   exactly the class that repeats (`Maximum update depth exceeded` fires every
 *   render tick, tens per second — the loop the report describes is the loop that
 *   produces the report).
 */

/**
 * Where the report came from. `render` is an error boundary; `error` and
 * `unhandledrejection` are the `window` listeners installed here; `effect` is the
 * escape hatch for a failure an effect can only report imperatively (a rejected
 * promise a component swallows on purpose is a decision, not a crash — `effect` is
 * for the ones that decided otherwise).
 */
export type UiCrashKind = 'render' | 'error' | 'unhandledrejection' | 'effect';

/** One crash, flattened to strings: safe to log, safe to copy, safe to IPC. */
export interface UiCrashReport {
  kind: UiCrashKind;
  /** The cause's own sentence, bounded by {@link CRASH_MESSAGE_MAX_CHARS}. */
  message: string;
  /** The cause's stack plus, for `render`, React's component stack. */
  stack: string;
  /** When the crash was seen, ISO-8601, so the log and the report agree on time. */
  at: string;
}

export type UiCrashSink = (report: UiCrashReport) => void;

/**
 * Identical reports are delivered at most this many times per session.
 *
 * Why 3: the first copy is the signal; the second proves it reproduced rather than
 * hiccuped; the third is the point where a human reading the log knows the app is
 * not recovering and every further copy is the loop talking to itself. It also
 * clears React's StrictMode double-render with one to spare: the boundary's report
 * and its dev-mode twin (2 copies) still get through, and only a real firehose is
 * cut. A firehose is the failure mode being budgeted — the incident error fires per
 * render tick, so an uncapped sink would write hundreds of copies per second to the
 * log file and the clipboard blob alike.
 */
export const DUPLICATE_REPORT_LIMIT = 3;

/**
 * How many distinct report signatures dedup remembers before it forgets them all.
 *
 * Why 200: each key is one bounded string (roughly message + stack, both already
 * capped below), so 200 keys is well under a megabyte — and 200 *distinct* crash
 * signatures in one desktop session is already a machine whose log nobody should be
 * paging through by signature. Past that the memory bound matters more than the
 * dedupe, and the cheap honest eviction is to forget everything at once: the worst
 * case afterwards is that an old crash gets its cap back, bounded again by
 * DUPLICATE_REPORT_LIMIT. LRU bookkeeping would be more machinery than a crash
 * reporter is worth.
 */
export const DEDUPE_KEY_LIMIT = 200;

/**
 * Cap on the normalized `message`.
 *
 * Why 500: it mirrors the shell's own field budget — `LOG_FIELD_MAX_BYTES = 512` in
 * `src-tauri/src/logging.rs`, sized there as "a full English commit subject and its
 * branch name" — so the UI's cap and the log's cap are the same size of answer
 * rather than two numbers that drift. Chars are not bytes (a CJK message can still
 * be cut again on the Rust side), which is fine: the shell truncates last, and this
 * cap's job is that a 1 MB message never reaches the clipboard blob or the IPC hop.
 * Every real V8 message — including the incident's `Maximum update depth exceeded`
 * sentence — fits with room for the object a rejection reason stringified into.
 */
export const CRASH_MESSAGE_MAX_CHARS = 500;

/**
 * Cap on each stack part's frame count, applied before the character cap.
 *
 * Why 20: React itself burns roughly the first 8-12 frames of any render stack
 * (renderWithHooks, the beginWork walk, the commit phase) before the first frame
 * that names application code, so a cap under ~15 reliably keeps the noise and
 * drops the culprit. 20 keeps the frames *around* the culprit too — the component
 * that mounted the crashing child is half the diagnosis — while a bundled WebView2
 * stack deeper than that has stopped being a path and started being react-dom plus
 * the async scheduler plumbing underneath it. Per part, not over the concatenation:
 * the error's stack and React's component stack are both diagnosis, and one line
 * cap across the joined text would let a deep error stack evict the component stack
 * entirely — the exact half of the incident report that must survive.
 */
export const CRASH_STACK_MAX_LINES = 20;

/**
 * Cap on the joined stack's characters, applied after each part is line-capped.
 *
 * Why 8000: bundled frames run to roughly 100-150 characters each
 * (`at fn (http://localhost/assets/index-<hash>.js:1:41234)`), so one line-capped
 * part measures up to ~3 000 characters; there are two parts (the error stack and
 * React's component stack), and this cap has to sit *above* 2 × 3 000 or it would
 * silently re-evict the second part the per-part line cap just protected — the two
 * stack caps have to agree with each other, not make each other dead code. 8 000
 * is two full parts with slack. The number it really budgets is human: a pasted
 * stack trace is a support-reply blob, and nobody quotes eight thousand characters
 * of it either.
 */
export const CRASH_STACK_MAX_CHARS = 8000;

/** Marks a cut so a truncated report never reads as a complete one. */
const TRUNCATION_MARKER = ' […]';

let sink: UiCrashSink | null = null;
const seen = new Map<string, number>();

/**
 * Installs (or with `null` removes) the sink every report is delivered to.
 * main.tsx owns this call site — the Rust log wiring lives there, with the IPC —
 * and tests swap in a collector. Deliberately one slot, not a listener list: two
 * sinks means two failure modes, and "who owns the crash log" needs one answer.
 */
export function setUiCrashSink(next: UiCrashSink | null): void {
  sink = next;
}

/** `String(value)` without ever letting a hostile or broken `toString` throw. */
function safeString(value: unknown): string {
  if (typeof value === 'string') return value;
  try {
    return String(value);
  } catch {
    return '[unprintable]';
  }
}

function truncate(text: string, max: number): string {
  if (text.length <= max) return text;
  return text.slice(0, max - TRUNCATION_MARKER.length) + TRUNCATION_MARKER;
}

/** Line-cap one stack part (keeps the frames that name the app). */
function limitLines(part: string, max: number): string {
  const lines = part.split('\n');
  return lines.length <= max ? part : lines.slice(0, max).join('\n') + TRUNCATION_MARKER;
}

/**
 * Bound the two stack parts independently, then the whole joined stack by chars.
 * Per part, because the joined text has a tail: capping the concatenation would let
 * a deep error stack push React's component stack past the line budget and evict it.
 */
function boundStack(stack: string, componentStack?: string): string {
  const parts = [stack, componentStack]
    .filter((part): part is string => typeof part === 'string' && part.trim().length > 0)
    .map((part) => limitLines(part.trim(), CRASH_STACK_MAX_LINES));
  return truncate(parts.join('\n'), CRASH_STACK_MAX_CHARS);
}

/** Pulls message + stack out of anything, Error-shaped or not, without ever throwing. */
function describe(cause: unknown): { message: string; stack: string } {
  if (cause instanceof Error) {
    return { message: safeString(cause.message), stack: typeof cause.stack === 'string' ? cause.stack : '' };
  }
  if (cause !== null && typeof cause === 'object') {
    // Rejection reasons and DOM event payloads are structurally error-shaped far
    // more often than they are Errors; a `message`/`stack` duck-type is worth
    // honouring before flattening the payload to a string.
    try {
      const duck = cause as { message?: unknown; stack?: unknown };
      if (typeof duck.message === 'string') {
        return { message: duck.message, stack: typeof duck.stack === 'string' ? duck.stack : '' };
      }
    } catch {
      /* a throwing `message` getter is just a hostile toString wearing a nicer hat */
    }
  }
  return { message: safeString(cause), stack: '' };
}

/**
 * The single entry point: normalize, dedupe, deliver. Never throws — the outer
 * `try` is the whole error-reporting safety story, and it is broad on purpose:
 * at this point in the stack there is nothing above willing to handle a failure.
 *
 * Returns the normalized report even when dedup suppressed the delivery: a person
 * staring at the crash screen is owed the copy-diagnostics text whether or not the
 * sink has already seen this crash three times. `null` only if normalization itself
 * threw, which is the same impossible case the swallow covers.
 */
export function reportUiCrash(kind: UiCrashKind, cause: unknown, componentStack?: string): UiCrashReport | null {
  try {
    const described = describe(cause);
    const report: UiCrashReport = {
      kind,
      message: truncate(described.message, CRASH_MESSAGE_MAX_CHARS),
      // Two parts in, one bounded string out: `boundStack` line-caps each part
      // independently for exactly this call — the error's stack and React's
      // component stack must not compete for the same line budget.
      stack: boundStack(described.stack, componentStack),
      at: new Date().toISOString(),
    };
    // `at` is excluded from the key: the same crash seen twice at different times
    // is the duplicate the cap exists to count.
    const key = `${kind}\u0000${report.message}\u0000${report.stack}`;
    if (seen.size >= DEDUPE_KEY_LIMIT) seen.clear();
    const count = (seen.get(key) ?? 0) + 1;
    seen.set(key, count);
    if (count > DUPLICATE_REPORT_LIMIT) return report;
    deliver(report);
    return report;
  } catch {
    /* a crash report that crashes is the one outcome nothing forgives */
    return null;
  }
}

function deliver(report: UiCrashReport): void {
  const target = sink;
  if (target) {
    try {
      target(report);
      return;
    } catch {
      /* the sink failed; the console fallback below still speaks */
    }
  }
  try {
    console.error('[ui-crash]', report.kind, report.at, report.message, report.stack);
  } catch {
    /* no console either — dropping the report beats spreading the crash */
  }
}

/**
 * Attaches `error` and `unhandledrejection` listeners on `window`, so the failures
 * with no boundary above them — a listener that throws, a promise nobody awaited —
 * still reach the sink instead of the void. Returns the uninstaller (tests tear it
 * down; the app keeps it for the process's life).
 *
 * The `typeof window` guard is the house non-DOM style (`contrast.ts`, the
 * component tests' Node runs): the module must import cleanly where no window
 * exists, and installing nothing is the only correct action there.
 */
export function installGlobalErrorReporting(): () => void {
  if (typeof window === 'undefined') return () => undefined;
  const onError = (event: Event): void => {
    const detail = event as Event & { message?: string; error?: unknown };
    // Prefer the thrown object; the plain `message` field is all an
    // `ErrorEvent` synthesized by dispatchEvent carries, and it still names the bug.
    reportUiCrash('error', detail.error ?? detail.message ?? `window error: ${event.type}`);
  };
  const onRejection = (event: Event): void => {
    const detail = event as Event & { reason?: unknown };
    reportUiCrash('unhandledrejection', detail.reason);
  };
  window.addEventListener('error', onError);
  window.addEventListener('unhandledrejection', onRejection);
  return () => {
    window.removeEventListener('error', onError);
    window.removeEventListener('unhandledrejection', onRejection);
  };
}
