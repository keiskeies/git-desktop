#!/usr/bin/env bash
# Nightly bench driver: run the bench rows REPEATS times, convert each pass to
# trend JSONL. Splits the work so every intermediate artifact survives a
# mid-loop failure: pass k's raw log and JSONL are on disk when pass k+1 dies.
#
# REPEATS=5 basis: an odd count makes the per-row median across samples
# exactly defined (statistics.median of 5 = a real sample, not an average of
# two fictitious ones) and is the cheapest window that still exposes
# single-sample flakes. The inner best-of-3 is the bench's own BENCH_REPEATS
# (bench/src/main.rs:285) -- this loop does NOT replace it, each pass already
# reports best/median/worst of 3 internal passes; the timing declaration line
# is what bench-trend.py captures.
#
# No `set -e`: a budget breach exits 1 inside a pass and must not abort the
# loop -- nightly wants all samples even when one pass is red; the gate is
# summarise-trends.py's persistence rule (run separately by the workflow with
# prior nights' artifacts), not per-pass exit codes.
set -u

# Resolve helpers next to THIS script, not from CWD: local dry-runs call it
# from a scratch dir; CI calls it from the repo root and both must work.
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)

REPEATS=5
: "${OUT_DIR:=trend-out}"
: "${RUN_ID:=${GITHUB_RUN_ID:-local}}"
PY=python3
command -v "$PY" >/dev/null 2>&1 || PY=python   # runners: python3 (Ubuntu base image); dev boxes on Windows: python

mkdir -p "$OUT_DIR"
# Overridable for local dry-runs against a stub binary; CI uses the default.
: "${BENCH:=./target/release/bench}"
# Git-Bash-on-Windows builds land as bench.exe; plain `test -x` misses the
# suffix when the caller did not type it.
if [ ! -x "$BENCH" ] && [ -x "$BENCH.exe" ]; then BENCH="$BENCH.exe"; fi
if [ ! -x "$BENCH" ]; then
  echo "run-nightly-bench: FAIL $BENCH not built (cargo build --release -p git-desktop-bench first)" >&2
  exit 1
fi

JSONL="$OUT_DIR/trend-$RUN_ID.jsonl"
: > "$JSONL"

failures=0
pass=1
while [ "$pass" -le "$REPEATS" ]; do
  log="$OUT_DIR/bench-pass-$pass.log"
  {
    # Same rows, same sizes, same order as ci.yml's bench + memory-budgets
    # jobs: the nightly series must be comparable to the PR-gate numbers or
    # the trend tells two stories.
    "$BENCH" status 100000
    "$BENCH" log 1000000
    "$BENCH" open 100000
    "$BENCH" incremental 100000
    "$BENCH" diff 10000
    "$BENCH" switch 5
    "$BENCH" rss
    "$BENCH" suspend 5
  } > "$log" 2>&1
  rc=$?
  [ "$rc" -ne 0 ] && failures=$((failures + 1))
  # One trend run == one nightly run: all passes share --run-id so the
  # summariser groups the 5 repeats as 5 samples of a single run and gates on
  # the run's WORST sample. If each pass were its own trend run, three flaky
  # minutes inside one noisy night could satisfy the "persisted across 3
  # runs" rule -- the rule exists to span independent nights.
  "$PY" "$SCRIPT_DIR/bench-trend.py" "$log" --run-id "$RUN_ID" --out "$JSONL" \
    || { echo "run-nightly-bench: FAIL pass $pass could not be parsed" >&2; failures=$((failures + 1)); }
  echo "pass $pass: bench rc=$rc, log=$log"
  pass=$((pass + 1))
done

echo "run-nightly-bench: $failures problem(s) across $REPEATS passes (bench rc!=0 and/or parse failure); trend JSONL: $JSONL"
# The nightly VERDICT is summarise-trends.py run by the workflow AFTER merging
# the previous nights' artifacts (persist-across-runs rule). Deliberately not
# exec'd here: a current-night-only pass/fail would contradict that rule.
[ "$failures" -eq 0 ]
