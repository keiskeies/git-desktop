/**
 * Pure helpers behind the task center's row context menu (DESIGN.md 2.12.7
 * 「任务中心项：Cancel；Copy Command；Copy Output；Open Log」). Lives outside the
 * component for the same reason `lib/consoleOutput.ts` does: the assembly rules
 * below are the part a user's bug report depends on, and they must be testable
 * without a DOM.
 *
 * ## Why the row can answer at all
 *
 * `JobDto` carries neither a command nor an output, and it must not start. The
 * engine already retains a per-spawn transcript for every job
 * (`domain/trace.rs`, surfaced as `JobTraceDto`), and it masks credentials *on
 * the way in* — before the record exists — so every field of that transcript is
 * safe to forward verbatim, including to the clipboard. Assembling the row's
 * copy from those fields adds no new retention, no new wire field, and no second
 * masking path to forget.
 *
 * ## Why the row and the trace dialog can disagree, legitimately
 *
 * The dialog copies one spawn (the row the reader is pointing at). The task
 * center row *is* the job, which may be several spawns, so its answer is the
 * whole retained transcript. For the common one-command job the two surfaces
 * return byte-identical text; the multi-command case is where the formats
 * diverge, and that divergence is the point of this file.
 */

import type { JobTraceDto, JobTraceLineDto } from '../api/types';

/** i18next's own signature, narrowed: the helpers need interpolation but never
 *  a returnObjects/array answer. */
export type JobTraceTranslate = (key: string, options?: Record<string, string>) => string;

/**
 * The one sentence that names which job-state a copy refusal came from, or
 * `null` when there is something to copy.
 *
 * The four keys are the dialog's existing short forms, deliberately not new
 * copy: `unknownJob`, `traceAvailable: false` and "recorded but nothing in it"
 * are three different engine facts with three different remedies (types.ts
 * `JobTraceDto` doc), and writing one sentence that covers all three would be
 * the collapse DESIGN.md forbids on the dialog. A menu must not be allowed to
 * flatten what a dialog was required to keep apart.
 */
export function jobTraceMissingKey(trace: JobTraceDto): string | null {
  if (trace.unknownJob) return 'console.traceUnknown';
  if (!trace.traceAvailable) return 'console.traceUnavailable';
  if (trace.lines.length === 0) return 'console.traceEmpty';
  return null;
}

/**
 * 「复制命令」 for a whole job: every retained command line, one per line, in the
 * engine's order.
 *
 * `commandLine` and never `args`: the engine ships both shapes precisely so
 * quoting stays single-sourced (core/src/api/trace.rs module doc), and re-joining
 * `args` here would put a second quoter in the product. No numbering and no
 * heading — each git command line is self-describing, so a label would be
 * decoration the code owns.
 *
 * No separator other than the newline, and no trimming or re-wrapping: a paste
 * meant for a bug report must contain what ran and nothing else.
 */
export function jobCommandText(lines: readonly JobTraceLineDto[]): string {
  return lines.map((line) => line.commandLine).join('\n');
}

/**
 * 「复制输出」 for a whole job.
 *
 * One command produced output ⇒ that output verbatim, no heading. That is the
 * common case (most jobs are one spawn) and it is also exactly what the trace
 * dialog's per-row copy yields, so the two surfaces cannot give a user two
 * different answers to the same question about the same job.
 *
 * Several produced output ⇒ each one under a heading naming the command it came
 * from. The heading exists only to discriminate, so it carries the command
 * rather than an index: the transcript a row can reach may be the newest
 * *suffix* of a longer job (`linesRetentionCapped` / `linesTruncated`), and a
 * number copied into a paste would claim "command 3 of this job" when it is only
 * "command 3 of what was kept". The row numbering that *may* quote an index is
 * the dialog's, which reads `commandsTotal` for that purpose.
 *
 * A command that produced nothing gets no empty section, by the same rule
 * `consoleOutputText` applies to an empty stream: a blank under a heading
 * discriminates nothing and reads as a truncated paste. The record still shows
 * that command in the dialog, where the absence is rendered as a state rather
 * than as whitespace.
 *
 * Truncated output is passed through as-is: the engine's marker sentence is
 * already inside `output` (types.ts `JobTraceLineDto` doc), so adding a UI-side
 * warning would state one fact twice in two wordings.
 *
 * Blocks are joined with a blank line, matching the stdout/stderr join in
 * `consoleOutputText`: engine output conventionally ends in a newline, but a
 * block that does not must still separate from the next heading, and one join
 * rule shared with the console means one paste shape across the app.
 */
export function jobOutputText(lines: readonly JobTraceLineDto[], t: JobTraceTranslate): string {
  const withOutput = lines.filter((line) => line.output.length > 0);
  if (withOutput.length <= 1) {
    return withOutput[0]?.output ?? '';
  }
  return withOutput
    .map((line) => `${t('console.jobSection', { command: line.commandLine })}\n${line.output}`)
    .join('\n');
}

/**
 * Whether the output copy would be empty *for a job that did record commands* —
 * the one refusal `jobTraceMissingKey` cannot see, because "a record exists and
 * every command in it was silent" is a different fact from "no record".
 */
export function jobOutputEmptyKey(lines: readonly JobTraceLineDto[]): string | null {
  if (lines.length === 0) return null;
  return lines.every((line) => line.output.length === 0) ? 'console.outputEmpty' : null;
}
