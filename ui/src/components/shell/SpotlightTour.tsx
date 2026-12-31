import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Button } from 'antd';
import { useTranslation } from 'react-i18next';
import { useTourStore } from '../../store/tourStore';
import { CARD_GAP, placeCard, visibleSteps, TOUR_STEPS, type Box, type PlacedCard, type TourStep } from '../../lib/tourSteps';

/**
 * The guided tour (DESIGN.md 2.13.5 「界面导览」). One component, mounted on both
 * surfaces by App.tsx, rendering nothing until the store opens it.
 *
 * A spotlight, not a modal chain. The interface underneath stays exactly as the
 * user left it, and the scrim is cut out around the target so what the step is
 * talking about stays undimmed: 2.13.5 「指向真实界面，不画示意图」. The four
 * rectangles that do the dimming are translucent and frosted, which is what makes
 * the window read as *waiting* rather than as broken (5.9 透明度行) — a flat dim
 * alone is indistinguishable from a rendering fault at a glance.
 *
 * Everything measurable is measured. The anchor is asked where it is after each
 * paint and the card's position is arithmetic in `lib/tourSteps.ts`; no number in
 * this file claims to know where a panel sits. That is why a splitter drag, a
 * collapsed commit panel, or a window resize needs no cooperation from those
 * components — the tour re-reads the truth instead of being told.
 */

/**
 * Halo drawn outside the anchor. `--ag-tour-ring` is its width; reading it here
 * rather than repeating the literal is what keeps the card's gap (which is
 * geometry) honest with the ring (which is paint).
 */
function ringWidth(): number {
  const raw = getComputedStyle(document.documentElement).getPropertyValue('--ag-tour-ring');
  const px = Number.parseFloat(raw);
  return Number.isFinite(px) ? px : 4;
}

/** The four dimmed rectangles around a hole, in viewport coordinates. */
function veilRects(hole: Box, viewport: { width: number; height: number }): Box[] {
  const out: Box[] = [];
  if (hole.y > 0) out.push({ x: 0, y: 0, width: viewport.width, height: hole.y });
  const below = hole.y + hole.height;
  if (below < viewport.height) {
    out.push({ x: 0, y: below, width: viewport.width, height: viewport.height - below });
  }
  if (hole.x > 0) {
    out.push({ x: 0, y: hole.y, width: hole.x, height: hole.height });
  }
  const right = hole.x + hole.width;
  if (right < viewport.width) {
    out.push({ x: right, y: hole.y, width: viewport.width - right, height: hole.height });
  }
  return out;
}

export function SpotlightTour() {
  const { t } = useTranslation();
  const active = useTourStore((state) => state.active);
  const index = useTourStore((state) => state.index);
  const next = useTourStore((state) => state.next);
  const back = useTourStore((state) => state.back);
  const dismiss = useTourStore((state) => state.dismiss);
  const finish = useTourStore((state) => state.finish);

  const cardRef = useRef<HTMLDivElement | null>(null);
  const [hole, setHole] = useState<Box | null>(null);
  const [placed, setPlaced] = useState<PlacedCard | null>(null);
  const [steps, setSteps] = useState<TourStep[]>([]);

  /*
   * The live list, re-resolved whenever the set of surviving anchors changes —
   * 2.13.5 「缺位的步骤跳过而不是指着空气」. Not once per open: the tour starts on the
   * welcome card, and its own copy tells the user the rest of the tour is inside the
   * repository, which is only
   * true if opening a repository mid-tour reveals the steps the welcome screen never
   * had. Keying the re-resolution on the *set* of present anchors is what keeps
   * this quiet: an ordinary repaint, a splitter drag, or a panel resizing changes no
   * anchor's existence, so the dots cannot renumber under the user's eyes. The
   * detached Diff pane is the other case this exists for — it mounts no commit panel
   * and no status bar, and there the list is short by design. The log filter and
   * commit-list steps exist only on the Log tab (D246): switch tabs and the set of
   * anchors changes, so the live list follows it.
   */
  useEffect(() => {
    if (!active) return;
    let key = '';
    let raf = 0;
    const watch = () => {
      const flags = TOUR_STEPS.map((s) => document.querySelector(s.anchor) !== null);
      const next = flags.join(',');
      if (next !== key) {
        key = next;
        setSteps(visibleSteps((selector) => document.querySelector(selector) !== null));
      }
      raf = requestAnimationFrame(watch);
    };
    watch();
    return () => cancelAnimationFrame(raf);
  }, [active]);

  const clamped = Math.min(index, Math.max(0, steps.length - 1));
  const step = steps[clamped];

  const measure = useCallback(() => {
    if (!step) return;
    const el = document.querySelector(step.anchor);
    if (!el) {
      setHole(null);
      return;
    }
    const r = el.getBoundingClientRect();
    const box = { x: r.x, y: r.y, width: r.width, height: r.height };
    setHole(box);
    const card = cardRef.current;
    if (!card || card.offsetWidth === 0) return;
    const ring = ringWidth();
    setPlaced(
      placeCard(box, { width: card.offsetWidth, height: card.offsetHeight },
        { width: window.innerWidth, height: window.innerHeight }, step.side, ring),
    );
  }, [step]);

  /*
   * Re-measured every frame while the tour is open. A rAF loop rather than
   * resize/scroll listeners because this window's layout moves for reasons no
   * listener owns: a splitter drag, a panel collapsing, a diff finishing and
   * filling its pane. Two `getBoundingClientRect` calls per frame, and when nothing
   * moved the key is identical so no state is written — cheaper than the
   * coordination an event-per-cause design would cost across four components.
   */
  useLayoutEffect(() => {
    if (!active || !step) return;
    let raf = 0;
    let key = '';
    const tick = () => {
      const el = document.querySelector(step.anchor);
      const card = cardRef.current;
      const next = el
        ? (() => {
            const r = el.getBoundingClientRect();
            return [r.x, r.y, r.width, r.height, card?.offsetWidth, card?.offsetHeight,
              window.innerWidth, window.innerHeight].join(',');
          })()
        : 'absent';
      if (next !== key) {
        key = next;
        measure();
      }
      raf = requestAnimationFrame(tick);
    };
    measure();
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [active, step, measure]);

  useEffect(() => {
    if (!active) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        // Close, not finish (2.13.5 「关闭不是承诺」): Escape means "not now", so
        // the position is kept and the settings entry resumes here, not at step one.
        event.stopPropagation();
        dismiss();
        return;
      }
      if (event.key !== 'Tab') return;
      /* Focus stays inside the card. The veil swallows clicks below it, so a Tab
       * that walked out would land on a control the user cannot see through. */
      const card = cardRef.current;
      if (!card) return;
      const items = card.querySelectorAll<HTMLElement>('button:not([disabled])');
      if (items.length === 0) return;
      const first = items[0];
      const last = items[items.length - 1];
      const at = document.activeElement;
      if (event.shiftKey && (at === first || at === card)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && at === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [active, dismiss]);

  /* Focus the card on open, so Escape and Tab work before any click. */
  useEffect(() => {
    if (active && step) cardRef.current?.focus();
  }, [active, step]);

  if (!active || !step) return null;

  const viewport = { width: window.innerWidth, height: window.innerHeight };
  const ring = ringWidth();
  const lastStep = clamped >= steps.length - 1;
  const placement = placed?.placement ?? 'center';
  const cardStyle: React.CSSProperties = placed
    ? { left: placed.x, top: placed.y }
    /* Unmeasured on the first frame: drawn off the top-left rather than hidden
       with `visibility`, so the measurement above can read a real width. */
    : { left: -9999, top: -9999 };
  const ringStyle: React.CSSProperties = hole
    ? {
        left: hole.x - ring,
        top: hole.y - ring,
        width: hole.width + ring * 2,
        height: hole.height + ring * 2,
      }
    : { display: 'none' };
  const gapStyle = { ['--ag-tour-gap']: `${(hole ? ring : 0) + CARD_GAP}px` } as React.CSSProperties;

  return createPortal(
    <div className="ag-tour-root" data-placement={placement}>
      {(hole ? veilRects(hole, viewport) : [{ ...viewport, x: 0, y: 0 }]).map((rect, at) => (
        <div
          aria-hidden="true"
          className="ag-tour-veil"
          key={at}
          onClick={dismiss}
          style={{ left: rect.x, top: rect.y, width: rect.width, height: rect.height }}
        />
      ))}
      <div aria-hidden="true" className="ag-tour-ring" style={ringStyle} />
      <div
        aria-label={t(step.titleKey)}
        aria-modal="true"
        className="ag-tour-card"
        data-placement={placement}
        ref={cardRef}
        role="dialog"
        style={cardStyle}
        tabIndex={-1}
      >
        <span aria-hidden="true" className="ag-tour-arrow" style={gapStyle} />
        <div className="ag-tour-step">{t('tour.step', { current: clamped + 1, total: steps.length })}</div>
        <h2 className="ag-tour-title">{t(step.titleKey)}</h2>
        <p className="ag-tour-body">{t(step.bodyKey)}</p>
        {step.pointKeys.length > 0 ? (
          <ul className="ag-tour-points">
            {step.pointKeys.map((key) => (
              <li key={key}>{t(key)}</li>
            ))}
          </ul>
        ) : null}
        <div className="ag-tour-dots" aria-hidden="true">
          {steps.map((entry, at) => (
            <span className={at === clamped ? 'ag-tour-dot is-current' : 'ag-tour-dot'} key={entry.id} />
          ))}
        </div>
        <div className="ag-tour-actions">
          <Button onClick={dismiss} size="small" type="text">
            {t('tour.skip')}
          </Button>
          <div className="ag-tour-nav">
            <Button disabled={clamped === 0} onClick={back} size="small">
              {t('tour.back')}
            </Button>
            <Button onClick={lastStep ? finish : next} size="small" type="primary">
              {lastStep ? t('tour.done') : t('tour.next')}
            </Button>
          </div>
        </div>
      </div>
    </div>,
    document.body,
  );
}

