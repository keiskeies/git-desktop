#!/usr/bin/env python3
"""Summarise nightly bench trend JSONL into a table + regression flags.

Input: JSONL records as written by scripts/ci/bench-trend.py (schema
documented there). All files given are merged, grouped by their `run` id, and
runs are ordered oldest-first by their `ts`.

Output: a human table on stdout, one block per run (newest last):

  run <id>  <ts>
  row          n        value      budget   ratio   flag
  status   100000      1234 ms      2000    0.62   -
  ...

Regression flags per (run,row) using that run's WORST timing pass where the
bench emitted a `# timing` declaration, else the row value:
  BREACH   ratio > 1.0            -- over bench's own budget
  NEARMISS ratio > NEARMISS_RATIO  -- within the noise margin of the budget
  SPIKE    ratio of this run's worst vs the median worst of the previous
           BASELINE_WINDOW runs > SPIKE_RATIO, and this run is not already
           BREACH -- the shared-runner-noise discriminator below uses it.

Nightly exit policy (the anti-noise rule; this is the "breach must persist"
requirement from DESIGN 4.10's quality bar):
  exit 1  iff some (row) is flagged BREACH or NEARMISS in each of the last
          BREACH_RUNS_REQUIRED consecutive runs INCLUDING the newest one.
  exit 0  otherwise, but single-run breaches are printed under a loud
          "transient" heading. Basis for requiring persistence: scheduled
          runs land on shared GitHub-hosted runners whose CPU share is
          oversold (see the bench job comment in ci.yml); one red sample is
          indistinguishable from steal noise, three consecutive red nights
          are not. Three nights is also the shortest window that survives a
          single noisy night while surfacing a real regression within 72h --
          a deliberate sensitivity/latency trade, not a tuned constant.
  A run with zero records (build died before bench ran) is reported and makes
  the newest-run check exit 1 -- missing data must not read as green.

stdlib only.
"""

from __future__ import annotations

import argparse
import glob
import json
import os
import statistics
import sys

# 1.25: a timing flagged when its worst pass exceeds 125% of budget while the
# gated best pass may still pass (bench gates best-of-3, main.rs BENCH_REPEATS).
# Basis for the margin: GitHub shared runners oversell CPU (ci.yml bench-job
# comment "CPU share is oversold"); 25% is the conventional noise allowance
# used by perf-dashboards of this shape -- and per DESIGN D37-4 no measured
# headroom figure exists yet, so this is declared as a starting margin to be
# repriced once three nights of real samples exist, not as measurement.
NEARMISS_RATIO = 1.25
# 5 prior runs for the spike baseline: at one run/night that is one week of
# history, the shortest window that spans a weekday/weekend mix.
BASELINE_WINDOW = 5
# 2.0x: double the recent median worst. Below 2x the shared-runner variance
# observed in coarse CI timing data is routinely larger than real regressions
# of the same size; above 2x even the noisiest shared runner stays quiet on
# unchanged code. Same repricing note as NEARMISS_RATIO.
SPIKE_RATIO = 2.0
# 3 consecutive runs -- see exit-policy comment above.
BREACH_RUNS_REQUIRED = 3


def load(paths):
    records = []
    bad = 0
    for pattern in paths:
        if os.path.isdir(pattern):
            # download-artifact unpacks one directory per run; accept the
            # directory itself and find the JSONL under it.
            matched = sorted(glob.glob(os.path.join(pattern, "**", "*.jsonl"), recursive=True))
        else:
            matched = sorted(glob.glob(pattern)) or [pattern]
        for path in matched:
            try:
                handle = open(path, encoding="utf-8")
            except OSError as exc:
                print(f"summarise: cannot read {path}: {exc}", file=sys.stderr)
                bad += 1
                continue
            with handle:
                for number, line in enumerate(handle, start=1):
                    line = line.strip()
                    if not line:
                        continue
                    try:
                        record = json.loads(line)
                        for key in ("run", "ts", "row", "unit", "budget_unit"):
                            if key not in record:
                                raise KeyError(key)
                    except (ValueError, KeyError) as exc:
                        print(f"summarise: {path}:{number}: bad record ({exc})",
                              file=sys.stderr)
                        bad += 1
                        continue
                    records.append(record)
    return records, bad


def ratio_of(record):
    """worst-pass ratio when a timing decl exists, else the row value ratio.

    rss rows have no timing declaration (single sample) and suspend neither;
    their value ratio is all there is, and that is honest because the bench
    row itself is a single reading there.
    """
    if record["unit"] is None:
        return None  # unsupported platform row: unmeasurable, never a ratio
    budget = record.get("budget")
    passes = record.get("passes")
    value = passes["worst"] if passes else record.get("value")
    if value is None or not budget:
        return None
    return value / budget


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("inputs", nargs="+", help="trend JSONL files or dirs (globs allowed)")
    parser.add_argument("--current-run",
                        help="run id of THIS nightly (the one gated); defaults to the "
                             "newest ts -- pass $GITHUB_RUN_ID in CI so the gate cannot "
                             "be fooled by a clock-skewed historical artifact")
    args = parser.parse_args(argv[1:])

    records, bad = load(args.inputs)
    runs: dict[str, dict] = {}
    for record in records:
        entry = runs.setdefault(record["run"], {"ts": record["ts"], "rows": {}})
        entry["ts"] = min(entry["ts"], record["ts"])
        # Two rows for the same key in one run: keep the worse (max ratio) --
        # averaging samples of the same night would hide a spike.
        entry["rows"].setdefault(record["row"], []).append(record)
    ordered = sorted(runs.items(), key=lambda kv: kv[1]["ts"])

    if not ordered:
        print("summarise: NO trend records found -- refusing to certify an empty "
              "nightly run as green")
        return 1

    flags: dict[str, dict[str, str]] = {}
    worst_ratio: dict[str, dict[str, float]] = {}
    for index, (run_id, entry) in enumerate(ordered):
        flags[run_id] = {}
        worst_ratio[run_id] = {}
        for row, samples in sorted(entry["rows"].items()):
            ratios = [r for r in (ratio_of(s) for s in samples) if r is not None]
            if not ratios:
                subjects = {s.get("extra", {}).get("subject", "?") for s in samples}
                flags[run_id][row] = "UNMEASURABLE"
                print(f"note: run {run_id} row {row}: unmeasurable rows {sorted(subjects)}")
                continue
            ratio = max(ratios)
            worst_ratio[run_id][row] = ratio
            if ratio > 1.0:
                flag = "BREACH"
            elif ratio > NEARMISS_RATIO:
                flag = "NEARMISS"
            else:
                history = [worst_ratio[prev].get(row)
                           for prev, _ in ordered[max(0, index - BASELINE_WINDOW):index]]
                history = [h for h in history if h is not None]
                if len(history) >= 2 and ratio > SPIKE_RATIO * statistics.median(history):
                    flag = "SPIKE"
                else:
                    flag = "-"
            flags[run_id][row] = flag

    # ---- human table ----
    for run_id, entry in ordered:
        print(f"\nrun {run_id}  {entry['ts']}")
        print(f"{'row':<12}{'value':>14}  {'budget':>12}  {'ratio':>6}  flag")
        for row, samples in sorted(entry["rows"].items()):
            flag = flags[run_id][row]
            unit = samples[0]["unit"] or "-"
            budget = samples[0].get("budget")
            passes = max((s for s in samples
                          if s.get("passes")), key=lambda s: s["passes"]["worst"], default=None)
            if passes:
                shown = f"{passes['passes']['worst']} worst"
            else:
                value = max((s["value"] for s in samples if s["value"] is not None), default=None)
                shown = "-" if value is None else str(value)
            ratio = worst_ratio[run_id].get(row)
            print(f"{row:<12}{shown:>10} {unit:<4}{('' if budget is None else format(budget, '')):>13}"
                  f"  {('-' if ratio is None else f'{ratio:.2f}'):>6}  {flag}")

    if args.current_run:
        if args.current_run not in flags:
            print(f"summarise: NO records for current run {args.current_run!r} -- "
                  "refusing to certify a nightly whose own bench produced no rows")
            return 1
        newest_id = args.current_run
    else:
        newest_id, _ = ordered[-1]
    newest_flags = flags[newest_id]
    failing = {r for r, f in newest_flags.items() if f in ("BREACH", "NEARMISS")}
    transient = sorted(
        {r for rid in flags for r, f in flags[rid].items()
         if f in ("BREACH", "NEARMISS")} - failing)
    if transient:
        print(f"\ntransient (older runs, not persisted to the newest): {', '.join(transient)}")
    spikes = sorted(r for r, f in newest_flags.items() if f == "SPIKE")
    if spikes:
        print(f"spikes vs the last {BASELINE_WINDOW} runs (watch, not gating): "
              f"{', '.join(spikes)}")

    if not failing:
        print(f"\nverdict: newest run {newest_id} has no BREACH/NEARMISS row -> nightly green")
        return 0 if not bad else 1

    # Persist check: the failing row set must cover the N runs ending at the
    # current one (ts order), not the literal tail of the list -- a historical
    # artifact with a newer ts must not displace the current run from its own
    # window. A row is "failing in run X" under the same BREACH/NEARMISS
    # definition.
    current_index = next(i for i, (rid, _) in enumerate(ordered) if rid == newest_id)
    window = [rid for rid, _ in ordered[max(0, current_index - BREACH_RUNS_REQUIRED + 1):current_index + 1]]
    if len(window) < BREACH_RUNS_REQUIRED:
        print(f"\nverdict: BREACH/NEARMISS in {sorted(failing)} on {newest_id}, but only "
              f"{len(window)} run(s) of history (< {BREACH_RUNS_REQUIRED}) -- "
              "not enough nights to call it persistent; nightly stays green and "
              "says so loudly above.")
        return 0 if not bad else 1
    persisted = set(failing)  # copy: `&=` below would otherwise mutate `failing`
    for rid in window:
        persisted &= {r for r, f in flags[rid].items() if f in ("BREACH", "NEARMISS")}
    if persisted:
        print(f"\nverdict: BREACH/NEARMISS for {sorted(persisted)} persisted across "
              f"{BREACH_RUNS_REQUIRED} consecutive runs ({', '.join(window)}) -> nightly FAILS")
        return 1
    print(f"\nverdict: {sorted(failing)} failed the newest run only; not persistent across "
          f"{BREACH_RUNS_REQUIRED} runs -> treated as shared-runner noise, nightly green")
    return 0 if not bad else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
