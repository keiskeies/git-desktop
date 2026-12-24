#!/usr/bin/env python3
"""Fixture/corpus integrity gate for git-desktop.

Why this gate exists: DESIGN.md 4.10's fixture matrix treats the EOL oracle and
the proptest seed files as durable evidence, but no Rust code loads them at
runtime (core/src/domain/eol.rs references eol_measured.txt only in doc
comments; the consumers are dev-side scripts). A deleted, truncated, or
line-ending-mangled fixture therefore breaks nothing that CI currently runs --
it silently destroys the measurement basis behind the EOL claims. This script
turns that silent failure into a loud one.

What it checks, in this order:
  1. Discovery: fixture-path string literals are found by grepping
     core/tests/**/*.rs and core/src/**/*.rs (the task's "grep the real
     references, don't hardcode" rule). Resolution is relative to the repo
     root and to core/ because eol.rs spells the path "tests/fixtures/..."
     while errorscan.rs spells ".tmp/errcap/...".
  2. Tracked references must exist, be non-empty, UTF-8, and LF-only.
     LF-only is only assertable on a Linux checkout: on Windows the default
     core.autocrlf=true rewrites LF to CRLF at checkout (docs.github.com
     "Configuring Git to handle line endings") and the repo has no
     .gitattributes, so the gate runs on ubuntu-22.04 only (see ci.yml
     fixture-gate job).
  3. Format validation per file kind:
     - eol_measured.txt: every data row has the measured 13-slot schema with
       hex in=/blob=/wt= values, and every row-count claim in eol.rs
       ("(3812 rows)", "3812 config x content rows") must equal reality --
       the docs' row count is the fixture's own checksum.
     - proptest-regressions files: proptest's persistence format -- '#'
       comment header plus seed lines 'cc <64 hex>' (docs.rs/proptest
       proptest::strategy::trait- ... persistence section; observed format in
       core/proptest-regressions/app/suspension.txt).
     - error corpora (corpus*.txt): first line 'git=... locale=...', then
       blocks '=== id=<id> rc=<int>' ... '=== end' with unique ids; block
       count must equal the 'all <N> blocks' claim in errorscan.rs.
  4. References under .tmp/ are classified UNTRACKED (.gitignore line
     '/.tmp'), so a missing file there is a WARN, never a CI failure. Present
     files there are still validated when this runs on a dev box.
  5. A reference that resolves to a DIRECTORY is never read as a file and never
     silently called absent: untracked => WARN (it cannot be gated on CI),
     tracked => FAIL, because a cited directory gates no evidence. The gate says
     which of present-directory / absent it found -- it used to call the present
     directory .tmp/errcap/ "absent here" (open() on a directory is an OSError,
     so read_bytes could not tell the two apart; round 122).

Exit code: 0 = all good; 1 = offenders listed on stdout, one per line.
Dependencies: stdlib only (runs on the runner's /usr/bin/python3; Ubuntu
22.04 jammy ships python3 3.10 per packages.ubuntu.com/jammy/python3).
"""

from __future__ import annotations

import os
import re
import sys

# Fixture paths appear in TWO spellings in the real sources: double-quoted
# string literals and `backtick` doc-comment paths (eol.rs:442/588/953 use
# backticks only -- string-literal-only discovery misses the flagship
# fixture, verified by running discovery against the real tree 2026-12-08).
REF_RE = re.compile(
    r"""["`]([A-Za-z0-9_./\-]*(?:fixtures|corpus|errcap|proptest-regressions)[A-Za-z0-9_./\-]*)["`]"""
)
UNTRACKED_PREFIXES = (".tmp/",)  # basis: .gitignore contains /.tmp

EOL_KEYS = ("ac=", "ce=", "text=", "eol=", "crlf=", "probe=", "id=", "sh=",
            "in=", "blob=", "wt=", "refuse=", "warn=")
HEX_FIELDS = ("in", "blob", "wt")
# Optional trailing " # shrinks to ..." annotation: real format observed in
# core/proptest-regressions/app/suspension.txt (line 7 carries one).
CC_LINE = re.compile(r"^cc [0-9a-f]{64}( #.*)?$")
PF_LINE = re.compile(r"^pf \d+( [0-9a-f]{2,})*( #.*)?$")
BLOCK_OPEN = re.compile(r"^=== id=(\S+) rc=(\d+)$")
BLOCK_CLOSE = "=== end"
# Trailing capture-script sentinel, present in both real corpora (verified
# 2026-12-08: corpus.txt:513, corpus5.txt:294) -- skipped, not rejected.
CAPTURE_DONE = "done"
CORPUS_HEADER = re.compile(r"^git=\S.* locale=\S+$")


def read_bytes(path: str) -> bytes | None:
    try:
        with open(path, "rb") as handle:
            return handle.read()
    except OSError:
        return None


def check_common(path: str, data: bytes, errors: list[str],
                 allow_cr: bool = False) -> list[str] | None:
    """Non-empty, UTF-8, no BOM, trailing newline. Returns lines or None.

    LF-only applies unless allow_cr: the error corpora captured raw git output
    on Windows and CRLF *inside captured payloads* is the measurement itself
    (errorscan parses those bytes); the EOL oracle must stay LF. Splitting is
    on \\n only -- splitlines() would cut payload lines at embedded CRs.
    """
    if not data:
        errors.append(f"FAIL {path}: empty file")
        return None
    if data.startswith(b"\xef\xbb\xbf"):
        errors.append(f"FAIL {path}: starts with a UTF-8 BOM")
    if b"\r" in data and not allow_cr:
        cr_at = data.index(b"\r")  # pre-computed: f-strings <3.12 reject backslashes in {}
        errors.append(
            f"FAIL {path}: contains CR bytes at offset {cr_at}; "
            "fixture must be LF-only (CRLF here means a checkout or edit "
            "rewrote the bytes the EOL oracle was measured against)")
        return None
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as exc:
        errors.append(f"FAIL {path}: not valid UTF-8 ({exc})")
        return None
    if not text.endswith("\n"):
        errors.append(f"FAIL {path}: missing trailing newline")
    return text.split("\n")


def validate_eol_fixture(root: str, path: str, lines: list[str]) -> list[str]:
    errors: list[str] = []
    data_rows = [ln for ln in lines if ln and not ln.startswith("#")]
    if not data_rows:
        errors.append(f"FAIL {path}: no data rows after the '#' header")
        return errors
    for number, line in enumerate(lines, start=1):
        if line.startswith("#") or not line:
            continue
        fields = line.split()
        if len(fields) != 13:
            errors.append(
                f"FAIL {path}: line {number} has {len(fields)} fields, "
                "expected the measured 13-slot schema "
                "ac= ce= text= eol= crlf= probe= id= sh= in= blob= wt= refuse= warn=")
            continue
        parsed = dict(f.split("=", 1) for f in fields if "=" in f)
        missing = [k for k in EOL_KEYS if k[:-1] not in parsed]
        if missing:
            errors.append(f"FAIL {path}: line {number} missing keys {missing}")
        for key in HEX_FIELDS:
            value = parsed.get(key, "")
            if not re.fullmatch(r"[0-9a-f]*", value) or len(value) % 2:
                errors.append(
                    f"FAIL {path}: line {number} field {key}= is not even-length "
                    f"lowercase hex: {value!r}")
    # The doc comments in eol.rs quote this fixture's row count; if they ever
    # disagree the evidence chain is broken in one of the two places -- both
    # are checked here rather than trusting either. Only claims on lines that
    # name eol_measured count: the same file quotes OTHER tables' sizes next
    # to their own names (eol.rs:26 "`.tmp/eol28/table.txt` (2072 rows)") and
    # quoting them against this fixture is a false FAIL -- verified against
    # the real doc comments 2026-12-08.
    eol_rs = os.path.join(root, "core", "src", "domain", "eol.rs")
    source = read_bytes(eol_rs)
    if source is not None:
        claims: set[str] = set()
        for doc_line in source.decode("utf-8", "replace").splitlines():
            if "eol_measured" not in doc_line:
                continue
            claims |= set(re.findall(r"\((\d+) rows\)", doc_line))
            claims |= set(re.findall(r"\((\d+) config . content rows", doc_line))
        for claim in sorted(claims):
            if int(claim) != len(data_rows):
                errors.append(
                    f"FAIL {eol_rs}: claims {claim} rows but {path} has "
                    f"{len(data_rows)} data rows")
    return errors


def validate_proptest_file(path: str, lines: list[str]) -> list[str]:
    errors: list[str] = []
    seeds = [ln for ln in lines if CC_LINE.match(ln) or PF_LINE.match(ln)]
    if not seeds:
        errors.append(f"FAIL {path}: no 'cc <64-hex>' / 'pf' seed lines")
    for number, line in enumerate(lines, start=1):
        if not line or line.startswith("#") or CC_LINE.match(line) or PF_LINE.match(line):
            continue
        errors.append(f"FAIL {path}: line {number} is neither a comment nor a seed: {line!r}")
    return errors


def validate_corpus(path: str, lines: list[str]) -> list[str | int]:
    errors: list[str] = []
    body = [ln for ln in lines if ln != ""]
    if not body or not CORPUS_HEADER.match(body[0]):
        errors.append(
            f"FAIL {path}: first line must be 'git=<version> locale=<loc>', "
            f"got {body[0] if body else '<empty>'!r}")
        return [errors, 0]
    blocks = 0
    ids: set[str] = set()
    inside = False
    seen_header = False
    for number, line in enumerate(body, start=1):
        if not seen_header:
            if CORPUS_HEADER.match(line):
                seen_header = True
            else:
                errors.append(
                    f"FAIL {path}: first line must be 'git=<version> locale=<loc>', "
                    f"got {line!r}")
                return [errors, 0]
            continue
        opening = BLOCK_OPEN.match(line)
        if opening:
            if inside:
                errors.append(f"FAIL {path}: line {number}: block opened inside an open block")
            if opening.group(1) in ids:
                errors.append(f"FAIL {path}: line {number}: duplicate block id {opening.group(1)}")
            ids.add(opening.group(1))
            inside = True
            continue
        if line == BLOCK_CLOSE:
            if not inside:
                errors.append(f"FAIL {path}: line {number}: '=== end' without an open block")
            else:
                blocks += 1
            # Empty payloads are LEGITIMATE here: many captured invocations
            # genuinely print nothing (verified 2026-12-08: merge_conflict,
            # lfs_add, the rebase_*_ok blocks etc. in corpus.txt), so the
            # gate must not invent a non-empty rule the data violates.
            inside = False
            continue
        if line == CAPTURE_DONE and not inside:
            continue  # session sentinel, tolerated mid-file (concatenated runs)
        if inside:
            pass
        elif CORPUS_HEADER.match(line):
            continue  # a concatenated capture session re-declares its header
                      # (corpus.txt line 174, verified 2026-12-08)
        else:
            errors.append(f"FAIL {path}: line {number}: text outside any block: {line!r}")
    if inside:
        errors.append(f"FAIL {path}: file ends with an unclosed block")
    return [errors, blocks]


def main(argv: list[str]) -> int:
    root = argv[1] if len(argv) > 1 else "."
    errors: list[str] = []
    warnings: list[str] = []
    checked: list[str] = []

    # 1. discovery: every fixture-path literal in the Rust sources.
    references: set[str] = set()
    scan_roots = [os.path.join(root, "core", "tests"), os.path.join(root, "core", "src")]
    for scan in scan_roots:
        for dirpath, _dirs, files in os.walk(scan):
            for name in files:
                if not name.endswith(".rs"):
                    continue
                source = read_bytes(os.path.join(dirpath, name))
                if source is None:
                    continue
                for match in REF_RE.findall(source.decode("utf-8", "replace")):
                    references.add(match)

    # proptest-regressions paths are a convention, not a string literal, so
    # the glob is the second discovery source.
    regress = os.path.join(root, "core", "proptest-regressions")
    for dirpath, _dirs, files in os.walk(regress):
        for name in files:
            if name.endswith(".txt"):
                references.add(os.path.relpath(os.path.join(dirpath, name), root).replace("\\", "/"))

    corpus_blocks = 0
    corpus_files = 0
    for ref in sorted(references):
        candidates = [os.path.normpath(os.path.join(root, ref)),
                      os.path.normpath(os.path.join(root, "core", ref))]
        untracked = ref.startswith(UNTRACKED_PREFIXES)
        path = next((c for c in candidates if os.path.isfile(c)), candidates[0])
        directory = next((c for c in candidates if os.path.isdir(c)), None)
        data = read_bytes(path)
        if data is None:
            # A directory is not a missing file, and read_bytes cannot tell them
            # apart: open() on a directory raises IsADirectoryError, which is an
            # OSError, so folding it in here once made this gate tell the reader
            # the PRESENT directory .tmp/errcap/ "is absent here", and told them
            # the same lie in the other direction for a tracked directory
            # reference ("no file at" a path that exists). Ask isdir() before
            # speaking -- measured both cases round 122.
            #
            # What each case then deserves, with nothing loosened from either:
            # a directory is a location and never evidence, so it is never
            # counted or validated as a file; an untracked reference cannot be
            # gated on CI (WARN, as before); a tracked one is still a hard FAIL,
            # because "this cited path holds no file" is the defect the gate
            # exists for -- only the reason it reports is corrected, from
            # "absent" to "is a directory", so the reader fixes the citation
            # instead of hunting for a file that is already there.
            if directory is not None and untracked:
                warnings.append(
                    f"WARN {ref}: referenced by core sources and present here as a "
                    f"directory at {directory}, but it lives under .tmp/ (untracked "
                    "per .gitignore), so CI cannot gate it; a directory holds no "
                    "evidence of its own to validate -- cite each file inside it that "
                    "carries measurements to gate those")
            elif directory is not None:
                errors.append(
                    f"FAIL {ref}: referenced by core sources but resolves to the "
                    f"directory {directory}, not to a fixture file -- cite the file "
                    "that holds the evidence (a directory is validated by none of "
                    "this gate's checks)")
            elif untracked:
                warnings.append(
                    f"WARN {ref}: referenced by core sources but lives under .tmp/ "
                    "(untracked per .gitignore) and is absent here -- CI cannot gate "
                    "it; move it under a tracked fixtures dir to gate it")
            else:
                errors.append(f"FAIL {ref}: referenced by core sources but no file at {path}")
            continue
        lines = check_common(path, data, errors, allow_cr="corpus" in os.path.basename(path))
        if lines is None:
            continue
        if "eol_measured" in os.path.basename(path):
            errors.extend(validate_eol_fixture(root, path, lines))
        elif "proptest-regressions" in path.replace("\\", "/"):
            errors.extend(validate_proptest_file(path, lines))
        elif "corpus" in os.path.basename(path):
            block_errors, blocks = validate_corpus(path, lines)
            errors.extend(block_errors)
            corpus_blocks += blocks
            corpus_files += 1
        checked.append(path)

    # Cross-check the block total against errorscan.rs's "all N blocks" claim
    # whenever the corpora are present (they are untracked, so this only bites
    # on dev boxes where they exist -- that is the intent).
    errorscan = read_bytes(os.path.join(root, "core", "src", "domain", "errorscan.rs"))
    if errorscan is not None and corpus_files:
        claim = re.findall(r"all (\d+) blocks", errorscan.decode("utf-8", "replace"))
        for value in claim:
            if int(value) != corpus_blocks:
                errors.append(
                    f"FAIL core/src/domain/errorscan.rs: claims all {value} blocks "
                    f"but the present corpora hold {corpus_blocks}")

    for warning in warnings:
        print(warning)
    for error in errors:
        print(error)
    if errors:
        print(f"fixture gate: {len(errors)} problem(s) in {len(checked)} checked file(s)")
        return 1
    print(f"fixture gate OK: {len(checked)} file(s) checked, "
          f"{corpus_blocks} corpus block(s), {len(warnings)} warning(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
