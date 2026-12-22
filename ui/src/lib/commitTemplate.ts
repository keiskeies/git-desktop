import type { CommitTemplate, CommitTemplateProblem, IdentitySource } from '../api/types';
import { CONFIG_SCOPE_LABEL } from './configScope';
import { formatBytes } from './format';

/**
 * The ✎ 提交模板 affordance (DESIGN.md 2.2) as the panel can act on it.
 *
 * Split out of the component because the mapping is the whole product decision and
 * needs to be testable without a render: one state inserts, one state is absent, and
 * every other state must stay refused with a sentence that names the reason (D32,
 * D52③). An inline ternary in JSX is where that rule quietly decays into
 * `disabled={!ready}` with no explanation.
 */
export type TemplateAffordance =
  | { kind: 'hidden' }
  | { kind: 'ready'; hint: string; text: string }
  | { kind: 'disabled'; hint: string };

/**
 * Why a problem needs its own sentence rather than one "cannot use template" line:
 * the fixes are different (restore the file / shrink it / convert it), and a refusal
 * that cannot be acted on reads as a bug in this app rather than a configuration
 * problem the user owns. Keyed off the wire tag so a new engine problem is a compile
 * error here, not a tooltip that renders a raw key.
 */
const PROBLEM_KEY: Record<CommitTemplateProblem['type'], string> = {
  unreadable: 'commit.templateUnreadable',
  too_large: 'commit.templateTooLarge',
  not_text: 'commit.templateNotText',
};

/** Same shape `useTranslation()` hands out, narrowed to what this module needs. */
export type Translate = (key: string, options?: Record<string, unknown>) => string;

/**
 * Decide the affordance from the engine's answer.
 *
 * `null` (nothing loaded yet, or the config read itself failed) hides the control.
 * That is deliberate and is *not* the D32 "disable, don't hide" case: here the app
 * does not know whether a template exists, so a pencil that promises nothing would
 * advertise a capability it cannot confirm. An answered `not_configured` hides for
 * the same reason — 2.13.1 forbids a control without effect.
 *
 * `ready` with empty `text` is refused rather than inserted: inserting nothing is a
 * click with no consequence, so the panel says the file is empty instead.
 */
export function templateAffordance(
  template: CommitTemplate | null,
  t: Translate,
  locale: string,
): TemplateAffordance {
  if (!template || template.type === 'not_configured') return { kind: 'hidden' };
  if (template.type === 'ready') {
    if (template.text.length === 0) {
      // The provenance clause is dropped here on purpose: the actionable fact is
      // that the file is empty, and `templateEmpty` already names the file.
      return { kind: 'disabled', hint: t('commit.templateEmpty', { path: template.path }) };
    }
    return { kind: 'ready', hint: templateHint(template.path, template.scope, t), text: template.text };
  }
  if (template.type === 'not_trusted') {
    return { kind: 'disabled', hint: t('commit.templateNotTrusted', { path: template.path }) };
  }
  const params: Record<string, unknown> = { path: template.path };
  if (template.problem.type === 'too_large') {
    // Both numbers, because "too big" is not a specification: the sentence has to
    // say what was found and what this app reads at most. `maxBytes` arrives on the
    // wire from the engine, so the copy can never promise a budget the engine does
    // not enforce.
    params.bytes = formatBytes(template.problem.bytes, locale);
    params.max = formatBytes(template.problem.maxBytes, locale);
  }
  return { kind: 'disabled', hint: t(PROBLEM_KEY[template.problem.type], params) };
}

/**
 * Provenance half of the tooltip: which config layer chose this file, when the
 * engine could attribute one. The layer is worth naming because the fix differs — a
 * `local` template is something the repository shipped, a `global` one is the user's
 * own machine. When the layer is unknown the sentence drops the clause rather than
 * inventing a layer, which is why the two forms are separate keys instead of an
 * optional interpolation a translator cannot control.
 */
function templateHint(path: string, scope: IdentitySource | undefined, t: Translate): string {
  if (!scope) return t('commit.templateSourceUnscoped', { path });
  return t('commit.templateSource', { path, scope: t(CONFIG_SCOPE_LABEL[scope]) });
}

/**
 * Splice `text` into a controlled textarea at the current selection.
 *
 * The caret has to be restored by the caller after React re-renders (a controlled
 * `value` reset moves it to the end), which is why the new position is returned
 * rather than applied here — this module has no DOM and stays testable.
 */
export function insertAtCaret(
  value: string,
  selectionStart: number,
  selectionEnd: number,
  text: string,
): { value: string; caret: number } {
  const start = clampOffset(selectionStart, value.length);
  const end = Math.max(start, clampOffset(selectionEnd, value.length));
  return {
    value: value.slice(0, start) + text + value.slice(end),
    caret: start + text.length,
  };
}

/**
 * A textarea reports `selectionStart === -1` when it has no selection (for example
 * while the field is not focused). Clamping turns that into "insert at the start",
 * which is the only answer that never slices with a negative index.
 */
function clampOffset(offset: number, length: number): number {
  if (!Number.isFinite(offset) || offset < 0) return 0;
  return Math.min(offset, length);
}
