import type { ApiError } from '../api/types';

/**
 * How a `tools.*` refusal should be rendered, decided from the key alone.
 *
 * The external-tool surface (2.14.4) reports failures as a one-line notice with
 * a short description under it and, when the notice is actionable from the
 * settings page, a button that opens it. Until the staging read grew its
 * refusals, every `tools.*` key the surface could print came from the gate or
 * the template resolver, so the notice hardcoded two assumptions: the
 * `context` is the *message key of the setting to fix*, and the way forward is
 * always 「打开工具设置」. Both are true for that family and false for the rest:
 *
 * * `tools.launch_failed` carries the command line that failed to spawn
 *   (`main.rs::spawn_tool`, `external_tools.rs::spawn`, 2.10.4) — data, and the
 *   user literally just confirmed that line, so re-deriving it as a translated
 *   setting name would drop the one fact they need.
 * * `tools.staged_not_file` / `tools.staged_oversized` carry the path, plus the
 *   size pair on the cap refusal, in the `path: measured / allowed unit` shape
 *   the other read gates use (`core/src/app/diff.rs::image_gate`). Nothing on
 *   the tools page fixes either one, and the size pair is meant to be read
 *   *inside* the sentence, because the sentence says 「超出本应用读取的大小」 and
 *   the numbers are the whole point.
 *
 * So the two properties are decided separately rather than conflated into
 * "is this a `tools.` key": which `context`s are message keys, and which
 * refusals are fixable on the tools page. Both sets are exhaustive lists with a
 * fallback, because a refusal added later on the Rust side must not silently
 * acquire a settings button or an interpolated placeholder it was not designed
 * for: an unknown key renders its own `context` verbatim (the engine's shape is
 * data unless this file says otherwise) and offers no button (an offer to fix
 * the wrong thing is worse than no offer).
 *
 * Kept out of the React hooks so the rule is testable without mounting a
 * component, and so `lib/externalRoles.tsx` and `lib/openEditor.tsx` — which
 * each own a notice because their call shapes and copy differ — cannot drift on
 * the one question they genuinely share.
 */

/**
 * Refusals whose `context` is the settings field to fix, i.e. every failure
 * raised before a command line exists: `core/src/domain/tools.rs::ToolLaunchError`
 * mapped through `launch_error` / `launch_error_for` (the kind-aware shell
 * wrapper, whose own `code` is `tools.launch`).
 */
const SETTING_KEY_CONTEXT: ReadonlySet<string> = new Set([
  'tools.not_configured',
  'tools.template_invalid',
  'tools.name_unsupported',
  'tools.role_missing',
]);

/**
 * Refusals the tools settings page can actually fix. Deliberately narrower than
 * {@link SETTING_KEY_CONTEXT} in one direction and wider in the other:
 * `tools.launch_failed` is not a broken-setting report yet is usually cured
 * there (the program in the confirmed line does not exist on this machine),
 * while a read refusal is neither.
 */
const FIXABLE_IN_SETTINGS: ReadonlySet<string> = new Set([...SETTING_KEY_CONTEXT, 'tools.launch_failed']);

/** What the notice should print, already separated from AntD's rendering. */
export interface ToolNotice {
  /** The body sentence: a translated setting name, or the engine's `context` verbatim. */
  description: string | undefined;
  /** Whether 「打开工具设置」 belongs on this notice. */
  offersSettings: boolean;
  /**
   * Interpolation values for the body sentence. Only the message itself takes
   * them: a refusal that reports numbers has them in its `{{context}}`, and no
   * description sentence interpolates anything.
   */
  messageParams: { context?: string } | undefined;
  /** Whether the notice is a warning (nothing is broken) rather than an error. */
  isWarning: boolean;
}

/**
 * Split one `tools.*` failure into its notice parts.
 *
 * @param translate resolves a message key to display copy
 * @param key the failure's `messageKey`
 * @param context the failure's `context`, or `null` when the engine sent none
 */
export function toolNotice(
  translate: (key: string, params?: { context?: string }) => string,
  key: string,
  context: string | null | undefined,
): ToolNotice {
  const isWarning = key === 'tools.not_configured';
  if (!key.startsWith('tools.')) {
    // Not the tool lane's own vocabulary: print the sentence with whatever the
    // engine reported beside it, and claim no fix. Interpolating is still the
    // data default — a key without a `{{context}}` ignores the value.
    return {
      description: undefined,
      offersSettings: false,
      messageParams: context ? { context } : undefined,
      isWarning,
    };
  }
  if (SETTING_KEY_CONTEXT.has(key)) {
    return {
      description: context ? translate(context) : undefined,
      offersSettings: true,
      // The setting-name family has no `{{context}}` in its copy; passing the
      // setting key as an interpolation value would be the same mistake inverted.
      messageParams: undefined,
      isWarning,
    };
  }
  return {
    description: context ?? undefined,
    offersSettings: FIXABLE_IN_SETTINGS.has(key),
    // Every data-bearing refusal either interpolates `{{context}}` (the size
    // pair) or has no placeholder at all (the command line), so filling it is
    // always correct and never renders a bare placeholder.
    messageParams: context !== undefined && context !== null ? { context } : undefined,
    isWarning,
  };
}

/** {@link toolNotice} for an `ApiError` already in hand. */
export function toolNoticeOf(
  translate: (key: string, params?: { context?: string }) => string,
  error: ApiError,
): ToolNotice {
  return toolNotice(translate, error.messageKey, error.context);
}
