import { Fragment, useMemo } from 'react';
import type { HighlightLevel } from '../../api/types';
import { highlightPair, type HighlightSegment } from '../../lib/diffLayout';
import { mergeTokenRuns, type SyntaxTokenSpan } from '../../lib/syntaxHighlight';

function revealWhitespace(text: string): string {
  return text.replace(/ /g, '·').replace(/\t/g, '→   ');
}

export interface LineContentProps {
  text: string;
  /** Paired line on the other side, when a word-level comparison is possible. */
  other?: string | null;
  level: HighlightLevel;
  showWhitespace: boolean;
  changed: boolean;
  side: 'left' | 'right';
  /**
   * This line's syntax runs, offsets in the ORIGINAL text (lib/
   * syntaxHighlight.ts, DESIGN.md D234). The merge happens before
   * revealWhitespace so offsets stay true; the word-diff partition keeps
   * deciding which characters exist, syntax only decorates them. Absent or
   * empty renders exactly as it did without the feature.
   */
  syntax?: SyntaxTokenSpan[] | null;
}

export function LineContent({ text, other, level, showWhitespace, changed, side, syntax }: LineContentProps) {
  const segments = useMemo<HighlightSegment[]>(() => {
    if (!changed || level === 'none' || level === 'lines' || other === undefined || other === null) {
      return [{ text, changed: false }];
    }
    return highlightPair(text, other, level)[side];
  }, [text, other, level, changed, side]);

  // Syntax is decoration over the same partition: word marks win the
  // nesting (a colored run sits INSIDE the <mark>). Level 'none' only turns
  // off the word/line change decoration — syntax has its own switch in
  // DiffSettings, and the per-repository override that set the old level to
  // none must not silently dim the colors that switch turned on.
  const decorated = (syntax?.length ?? 0) > 0;
  // Always RenderRun[]: mergeTokenRuns passes segments through untouched when
  // there are no tokens, so the undecorated runs keep the old shape too.
  const runs = useMemo(
    () => mergeTokenRuns(segments, decorated ? syntax ?? null : null),
    [decorated, segments, syntax],
  );

  const display = (value: string) => (showWhitespace ? revealWhitespace(value) : value);

  if (!decorated) {
    if (!changed || level === 'none') {
      return <>{display(text)}</>;
    }

    if (level === 'lines') {
      return <span className="ag-line-highlight">{display(text)}</span>;
    }

    return (
      <>
        {segments.map((segment, index) =>
          segment.changed ? (
            <mark key={index} className="ag-word-mark">
              {display(segment.text)}
            </mark>
          ) : (
            <Fragment key={index}>{display(segment.text)}</Fragment>
          ),
        )}
      </>
    );
  }

  const body = runs.map((run, index) => {
    // cls is a fixed ag-syn-* name from the engine's own map, never text:
    // passing it as a variable keeps check-styles.mjs honest about the set.
    const content =
      run.cls === null ? (
        display(run.text)
      ) : (
        <span className={run.cls}>{display(run.text)}</span>
      );
    return run.changed ? (
      <mark key={index} className="ag-word-mark">
        {content}
      </mark>
    ) : (
      <Fragment key={index}>{content}</Fragment>
    );
  });

  if (level === 'lines' && changed) {
    return <span className="ag-line-highlight">{body}</span>;
  }
  return <>{body}</>;
}
