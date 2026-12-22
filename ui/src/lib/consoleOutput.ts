/**
 * Pure helpers behind the Git console's context menu (DESIGN.md 2.12.7
 * 「Git 控制台：Copy Command；Copy Output；Clear」). Lives outside the dialog so
 * the copy-assembly contract is unit-testable without React (console-menu.test.ts).
 */

import type { ConsoleResultDto } from '../api/types';

export type ConsoleTranslate = (key: string) => string;

/**
 * What "Copy Output" puts on the clipboard for one run. The pane shows stdout and
 * stderr as two separate blocks, so a copy meant for a bug report carries both,
 * stdout first, each section headed — the headings go through i18n so they cannot
 * become decorative prefixes the code owns. With one stream empty the heading is
 * dropped: the user can see which stream they just copied and a lone label adds
 * nothing. Stream text is never trimmed or re-wrapped.
 */
export function consoleOutputText(
  entry: Pick<ConsoleResultDto, 'stdout' | 'stderr'>,
  t: ConsoleTranslate,
): string {
  if (entry.stdout.length === 0) return entry.stderr;
  if (entry.stderr.length === 0) return entry.stdout;
  return `${t('console.outHeading')}\n${entry.stdout}\n${t('console.errHeading')}\n${entry.stderr}`;
}

/**
 * Whether Clear has anything to clear. The pane's content is the run history plus
 * the transient error line — never the typed command, which the user may be
 * mid-edit on and which Clear must leave alone.
 */
export function consoleHasContent(historyCount: number, errorShown: boolean): boolean {
  return historyCount > 0 || errorShown;
}
