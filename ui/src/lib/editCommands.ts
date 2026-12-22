/**
 * Edit actions behind the custom input context menu (DESIGN.md 2.12.1
 * 「输入框：使用自定义编辑菜单（Undo/Redo/Cut/Copy/Paste/Select All），按选区与
 * 剪贴板状态启停；密码框不提供 Copy」).
 *
 * Every claim in this file about what the engine does was measured in the same
 * Chromium family the app ships in (Chromium 158 / WebView2), on the exact cases
 * below; each measurement is cited where it is used, because this layer is a set
 * of enablement rules and a rule that drifts from the engine silently turns a
 * menu item into a no-op.
 *
 * The commands go through `document.execCommand` rather than a hand-written
 * implementation for one reason: it is the only route that participates in the
 * engine's *native* undo stack. A local undo stack would have to re-implement
 * typing coalescing, selection restoration and IME composition to be
 * indistinguishable from the stack the user's own Ctrl+Z drives — and while the
 * user has both, they disagree.
 */

export type EditCommand = 'undo' | 'redo' | 'cut' | 'copy' | 'paste' | 'selectAll';

export type EditableElement = HTMLInputElement | HTMLTextAreaElement;

/** Which of the six commands the target currently answers for. */
export type EditAvailability = Record<EditCommand, boolean>;

export interface EditTarget {
  element: EditableElement;
  /** `readonly` or `disabled`: nothing may be typed, so nothing is undoable *in this field*. */
  read_only: boolean;
  /** `type=password`: the engine refuses to put the value on the clipboard. */
  masked: boolean;
}

/**
 * The field an edit menu applies to, or `null` when the pointer was not over one.
 *
 * `contenteditable` is deliberately absent: this app has none (no rich text
 * surface exists), and pretending to support it would mean an untested branch.
 * When a rich editor is added, this is the single place to widen.
 */
export function editTargetOf(node: EventTarget | null): EditTarget | null {
  const element = node instanceof Element ? closestEditable(node) : null;
  if (!element) return null;
  return {
    element,
    read_only: element.readOnly || element.disabled,
    masked: element instanceof HTMLInputElement && element.type === 'password',
  };
}

function closestEditable(node: Element): EditableElement | null {
  const editable = node.closest('input, textarea');
  if (!(editable instanceof HTMLInputElement) && !(editable instanceof HTMLTextAreaElement)) return null;
  // A checkbox or a range slider has no text to select; the menu would be all
  // disabled rows, which reads as a bug rather than as a correct answer.
  if (editable instanceof HTMLInputElement && !isTextual(editable)) return null;
  return editable;
}

/**
 * The input types that carry editable text. Enumerated rather than "everything
 * except the known buttons" because unknown/`date`-style types are rendered by
 * the engine as native pickers whose value is not a selectable string.
 *
 * `number` is listed with the pickers rather than with the text types, on a
 * measurement: a native `type=number` exposes no text selection at all
 * (`selectionStart` is null, `selectionEnd` is null, and `setSelectionRange`
 * throws `InvalidStateError`), `insertText` reports success while leaving the
 * value untouched, and cut/copy report unavailable even with text highlighted.
 * An edit menu there would be a single enabled row — Select All — which reads as
 * a broken menu rather than as an answer. Skipping the field instead leaves the
 * engine's own menu path in charge, and the engine's native Ctrl+V keeps working
 * (measured: clipboard text `777` pasted into `12345` produced `77712345`).
 *
 * The cost of that choice is nil for the app as it stands: every numeric field is
 * an AntD `InputNumber`, which renders `type="text"` unless a caller passes
 * `type="number"` explicitly, and no caller does.
 */
const TEXTUAL_INPUT_TYPES: readonly string[] = ['text', 'search', 'url', 'tel', 'email', 'password'];

function isTextual(element: HTMLInputElement): boolean {
  // An unsupported `type` value is treated as `text` by the engine, which is
  // also the behaviour a mistyped attribute should get here: show the menu.
  const type = element.type || 'text';
  return TEXTUAL_INPUT_TYPES.includes(type) || !isKnownNonTextual(type);
}

/** Types the engine definitely renders as something other than a text field. */
const NON_TEXTUAL_INPUT_TYPES: readonly string[] = [
  'button',
  'checkbox',
  'color',
  'date',
  'datetime-local',
  'file',
  'hidden',
  'image',
  'month',
  'number',
  'radio',
  'range',
  'reset',
  'submit',
  'time',
  'week',
];

function isKnownNonTextual(type: string): boolean {
  return NON_TEXTUAL_INPUT_TYPES.includes(type);
}

function commandEnabled(command: EditCommand): boolean {
  try {
    return document.queryCommandEnabled(command);
  } catch {
    return false;
  }
}

/**
 * Enablement, per the target's live state.
 *
 * `queryCommandEnabled` is the whole of the selection logic, which is the point of
 * asking it instead of re-deriving it (measured on Chromium 158):
 * - empty input: undo/redo/cut/copy disabled, selectAll enabled;
 * - with a selection: cut/copy enabled;
 * - `readonly`: cut disabled, copy and selectAll enabled;
 * - `type=password`: **cut and copy always false** — the engine refuses to put a
 *   masked value on the clipboard even with text highlighted, which is exactly
 *   「密码框不提供 Copy」, so the rule is inherited instead of duplicated and cannot
 *   drift from the engine's own security decision.
 *
 * Cut and copy deliberately have *no* app-side selection test. An earlier version
 * conjuncted `selectionStart !== selectionEnd` into both, and that is wrong in the
 * one place it matters: `type=email` reports `selectionStart === null` by spec, so
 * the conjunction killed Copy in a field where the engine had just answered
 * correctly. Measured after a real Ctrl+A inside an email input: `selectionStart`
 * stays null while `queryCommandEnabled('copy')` flips to true and `execCommand`
 * copies — so the engine tracks a selection this API cannot see. Any selection
 * check written here can only be less right than the one already being asked.
 *
 * One correction the engine does not make for us: Undo/Redo report the *document*
 * undo stack, not this field's. Measured with two persistent fields — type into a
 * text input, then focus a readonly one — the readonly field answers `undo: true`,
 * and issuing it there rewrote the *other* field's value. Undoing into a field the
 * user was never allowed to type in is a bug whatever it fixes, so a readonly
 * target reports neither.
 *
 * Paste can never be issued from script in this engine (measured:
 * `queryCommandSupported('paste') === false`, and `navigator.clipboard.readText()`
 * resolves only behind a web permission prompt — state `prompt`, and the call
 * blocks until the user answers). `pasteAvailable` decides this separately; see
 * {@link probePaste} for why the answer has to be captured up front.
 */
export function editAvailability(target: EditTarget, pasteAvailable: boolean): EditAvailability {
  const editable = !target.read_only;

  return {
    undo: editable && commandEnabled('undo'),
    redo: editable && commandEnabled('redo'),
    cut: editable && commandEnabled('cut'),
    copy: commandEnabled('copy'),
    paste: editable && pasteAvailable,
    selectAll: commandEnabled('selectAll'),
  };
}

/**
 * Reads the clipboard for Paste. Injected because the only route that works in the
 * shipped engine is the shell's own (see {@link probePaste}): under Tauri a native
 * command reads the system clipboard with no web permission, while the browser
 * default is gated behind a prompt.
 */
export interface ClipboardBridge {
  /** True when the read goes through the desktop shell rather than the web platform. */
  native: boolean;
  /** Whether the clipboard currently offers plain text, for menu enablement. */
  hasText(): Promise<boolean>;
  /** The clipboard text, or null when it cannot be read. */
  read(): Promise<string | null>;
}

/**
 * Why Paste is unavailable, so the menu can say so instead of just being grey
 * (2.12.1 无障碍: 屏幕阅读器可读禁用原因). `empty` and `blocked` read differently to
 * a user — one is "go copy something", the other is "this app cannot see your
 * clipboard" — and only the second is a problem with the app.
 */
export type PasteProbe = { enabled: true } | { enabled: false; reason: 'empty' | 'blocked' };

/**
 * Whether the Paste row is live, decided *before* the menu opens.
 *
 * Opening a context menu must never be the thing that asks the user for permission:
 * measured on Chromium 158, `permissions.query({name:'clipboard-read'})` reports
 * `prompt` and `navigator.clipboard.readText()` then blocks until the prompt is
 * answered — the menu would appear behind a modal, and a declined prompt would
 * leave Paste dead for the rest of the session with no way back. So the web path
 * consults the permission state and acts only on `'granted'`; `'prompt'` and
 * `'denied'` are treated as unavailable by design, not as errors to retry.
 *
 * A probe that cannot get an answer reports `blocked` rather than guessing: a dead
 * row with the right reason beats a live row that silently does nothing.
 */
export async function probePaste(bridge: ClipboardBridge): Promise<PasteProbe> {
  if (!bridge.native) {
    let state: PermissionState | 'unknown' = 'unknown';
    try {
      const status = await navigator.permissions.query({ name: 'clipboard-read' as PermissionName });
      state = status.state;
    } catch {
      // No Permissions API to trust (an engine without the query, or a context where
      // permissions are opaque): the web read would raise a prompt, which is the one
      // thing this function exists to avoid.
      return { enabled: false, reason: 'blocked' };
    }
    if (state !== 'granted') return { enabled: false, reason: 'blocked' };
  }
  try {
    return (await bridge.hasText()) ? { enabled: true } : { enabled: false, reason: 'empty' };
  } catch {
    return { enabled: false, reason: 'blocked' };
  }
}

/**
 * Runs one edit command against the field.
 *
 * The field is re-focused and its selection re-applied first. The menu takes
 * focus when it opens (it has to, for keyboard navigation), and while the
 * selection *range* survives a blur — measured — the selection is no longer
 * *active*, so a copy issued from the menu would have nothing to take.
 */
export function runEditCommand(target: EditTarget, command: EditCommand): boolean {
  const element = target.element;
  const start = element.selectionStart;
  const end = element.selectionEnd;
  element.focus({ preventScroll: true });
  if (start !== null && end !== null) element.setSelectionRange(start, end);

  if (command === 'paste') return false; // Issued by the caller through the clipboard reader.

  try {
    // `insertText`-style history: `undo` and `redo` dispatch an `input` event with
    // `inputType` `historyUndo` / `historyRedo` (measured). React's onChange is
    // driven by `input`, so a controlled value follows the undo — which is what
    // makes the native stack usable here at all.
    return document.execCommand(command);
  } catch {
    return false;
  }
}

/**
 * Inserts clipboard text as a single user edit.
 *
 * `insertText` rather than assigning `.value`: the typed characters land in the
 * native undo stack as one entry and the caret ends up after the pasted text, so
 * one Undo removes exactly the paste.
 */
export function insertClipboardText(target: EditTarget, text: string): boolean {
  const element = target.element;
  element.focus({ preventScroll: true });
  try {
    return document.execCommand('insertText', false, text);
  } catch {
    return false;
  }
}
