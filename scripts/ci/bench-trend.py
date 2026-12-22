#!/usr/bin/env python3
"""Parse bench stdout into JSONL trend records (one JSON object per line).

Schema (documented here and in nightly.yml; the summariser consumes exactly
these keys):
  run     string  GITHUB_RUN_ID (or --run-id / "local") -- the per-night key
  ts      string  UTC ISO-8601 capture time
  row     string  bench row token: status|log|open-warm|incremental|diff|switch|rss|suspend
  n       int     scenario size (files/commits/repos; rss has none -> 0)
  value   num|null  primary metric the budget is charged against
                  (ms rows: the row's ms; rss: bytes; suspend: per_repo bytes;
                  null for `unsupported` rows)
  unit    "ms" | "bytes" | null
  extra   object  the row's remaining fields (changes/page/hits/delta/subject)
  budget  num|null  bench's own budget constant for the row, duplicated here
                  with the bench/src/main.rs line it was read from in
                  BUDGETS below -- the row passes the gate, but a trend needs
                  the number next to the sample
  budget_unit  "ms" | "bytes" | null
  passes  null | {best, median, worst, count} from bench's
                  "# {tag} timing: best {}ms median {}ms worst {}ms (3 passes)"
                  declaration (main.rs best_of_repeats, ~line 301)

Rows and their shapes are exactly bench's usage header (main.rs 24-30) plus
the `rss child {bytes}` (main.rs:219), `rss unsupported 0` (main.rs:856),
`suspend {repos} {delta} {per_repo}` (main.rs:228) and
`suspend unsupported 0 0` (main.rs:1065) shapes. bench has no JSON flag
(read-only slice: report, do not add -- recorded in the CI slice report), so
parsing stdout is the only contract-stable capture path.

stdlib only; runs on ubuntu-22.04's /usr/bin/python3.
"""

from __future__ import annotations

import argparse
import datetime
import glob
import json
import os
import re
import sys

# row -> (unit, budget, budget_basis). Budgets are copied from bench's own
# constants so a trend report can flag proximity before bench itself exits 1;
# keep in sync with bench/src/main.rs (read-only file, values as of
# 2026-12-08): BUDGET_STATUS_MS:54=2000, BUDGET_LOG_PAGE_MS:66=100,
# BUDGET_OPEN_MS:72=300, BUDGET_INCREMENTAL_MS:73=300, BUDGET_DIFF_MS:75=100,
# BUDGET_SWITCH_MS:77=100 (per repo), BUDGET_IDLE_RSS_BYTES:84=150 MiB,
# BUDGET_SUSPEND_BYTES_PER_REPO:87=10 MiB.
BUDGETS = {
    "status": ("ms", 2000, "BUDGET_STATUS_MS main.rs:54"),
    "log": ("ms", 100, "BUDGET_LOG_PAGE_MS main.rs:66"),
    "open-warm": ("ms", 300, "BUDGET_OPEN_MS main.rs:72"),
    "incremental": ("ms", 300, "BUDGET_INCREMENTAL_MS main.rs:73"),
    "diff": ("ms", 100, "BUDGET_DIFF_MS main.rs:75"),
    "switch": ("ms", 100, "BUDGET_SWITCH_MS main.rs:77 (per repo)"),
    "rss": ("bytes", 150 * 1024 * 1024, "BUDGET_IDLE_RSS_BYTES main.rs:84"),
    "suspend": ("bytes", 10 * 1024 * 1024, "BUDGET_SUSPEND_BYTES_PER_REPO main.rs:87"),
}

TIMING_RE = re.compile(
    r"^# (\S+) timing: best (\d+)ms median (\d+)ms worst (\d+)ms \((\d+) passes\)$")


def parse_stream(lines, run_id, ts, source):
    """Yield (record, error) tuples -- errors are loud skips, never silent."""
    pending_timing = {}
    for number, raw in enumerate(lines, start=1):
        line = raw.rstrip("\n")
        timing = TIMING_RE.match(line)
        if timing:
            tag, best, median, worst, count = timing.groups()
            pending_timing[tag] = {
                "best": int(best), "median": int(median),
                "worst": int(worst), "count": int(count),
            }
            continue
        if not line or line.startswith("#"):
            continue  # declarations without a row shape (scope lines) are not metrics
        tokens = line.split()
        row = tokens[0]
        if row not in BUDGETS:
            # Not a row we gate. Unknown tokens are surfaced, not swallowed:
            # a renamed bench row must break the trend capture loudly.
            yield None, f"{source}:{number}: unknown row token {row!r}: {line!r}"
            continue
        unit, budget, _basis = BUDGETS[row]
        record = {
            "run": run_id, "ts": ts, "row": row, "n": 0, "value": None,
            "unit": unit, "extra": {}, "budget": budget, "budget_unit": unit,
            "passes": pending_timing.pop(row, None), "source": source,
        }
        try:
            # Arity guards mirror the row grammars exactly (main.rs:214/219/
            # 228): an extra token means the bench changed its output shape,
            # which must break the trend capture loudly, not be ignored.
            expected_len = {"rss": 3, "suspend": 4, "switch": 4}.get(row)
            if expected_len and len(tokens) != expected_len:
                raise ValueError(f"expected {expected_len} tokens, got {len(tokens)}")
            if row == "rss":
                # rss child <bytes> | rss unsupported 0
                record["extra"]["subject"] = tokens[1]
                if tokens[1] == "unsupported":
                    record["unit"] = None
                    record["budget"] = None
                    record["budget_unit"] = None
                else:
                    record["value"] = int(tokens[2])
            elif row == "suspend":
                # suspend <repos> <delta> <per_repo> | suspend unsupported 0 0
                if tokens[1] == "unsupported":
                    record["extra"]["subject"] = "unsupported"
                    record["unit"] = None
                    record["budget"] = None
                    record["budget_unit"] = None
                else:
                    record["n"] = int(tokens[1])
                    record["extra"]["delta"] = int(tokens[2])
                    record["value"] = int(tokens[3])
            elif row == "switch":
                # switch <repos> <ms> <hits> -- value is per-repo ms per main.rs:215
                record["n"], _ms, hits = (int(tokens[1]), int(tokens[2]), int(tokens[3]))
                record["value"], record["extra"]["hits"] = _ms, hits
            else:
                # <token> <size> <ms> [extra] ; open-warm has no extra field
                record["n"] = int(tokens[1])
                record["value"] = int(tokens[2])
                if len(tokens) > 3:
                    key = {"status": "changes", "log": "page",
                           "incremental": "changes", "diff": "changes"}[row]
                    record["extra"][key] = int(tokens[3])
                if len(tokens) > 4:
                    yield None, (f"{source}:{number}: unexpected extra token "
                                 f"in row {row!r}: {line!r}")
                    continue
        except (IndexError, ValueError) as exc:
            yield None, f"{source}:{number}: cannot parse row {line!r}: {exc}"
            continue
        yield record, None


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("inputs", nargs="+", help="bench stdout logs (globs allowed)")
    parser.add_argument("--run-id", default=os.environ.get("GITHUB_RUN_ID", "local"))
    parser.add_argument("--out", help="append JSONL here (also printed to stdout)")
    args = parser.parse_args(argv[1:])

    files: list[str] = []
    for pattern in args.inputs:
        matched = sorted(glob.glob(pattern))
        files.extend(matched if matched else [pattern])
    ts = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")

    out_handle = open(args.out, "a", encoding="utf-8") if args.out else None
    errors = 0
    emitted = 0
    try:
        for path in files:
            try:
                with open(path, encoding="utf-8", errors="replace") as handle:
                    lines = handle.readlines()
            except OSError as exc:
                print(f"bench-trend: cannot read {path}: {exc}", file=sys.stderr)
                errors += 1
                continue
            for record, error in parse_stream(lines, args.run_id, ts, path):
                if error:
                    print(f"bench-trend: {error}", file=sys.stderr)
                    errors += 1
                    continue
                line = json.dumps(record, sort_keys=True)
                print(line)
                if out_handle:
                    out_handle.write(line + "\n")
                emitted += 1
    finally:
        if out_handle:
            out_handle.close()
    print(f"bench-trend: {emitted} record(s), {errors} parse error(s)", file=sys.stderr)
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
