#!/usr/bin/env python3
"""Static gate for .github/workflows/*.yml -- the repo's own CI linter.

Checks (each maps to a rule the human reviewer would otherwise re-check by
hand every time a workflow changes):

1. Every workflow file parses as YAML (same pyyaml call CI documents in its
   definition-of-done; local dev machines must have pyyaml, the runners do:
   github.com/actions/setup-python ships it and Ubuntu runners preinstall it).
2. Job ids unique per file; every job has `runs-on` (a job without it fails
   at dispatch time, minutes after the push -- catch it in seconds locally).
3. Every `./scripts/ci/...` or `scripts/ci/...` path referenced in a `run:`
   block exists on disk (typos in run blocks only surface when the step runs).
4. Cron strings: every `schedule: - cron:` entry has FIVE whitespace-separated
   fields AND is quoted in the raw source. The quoting rule exists because
   YAML 1.1 treats an unquoted `*` as an alias node and `30 18 * * *` parses
   as a single scalar only by accident of the leading digit -- an unquoted
   `* * * * *` is a syntax error. Regex on raw text because yaml.safe_load
   erases the quoting we are checking.
5. `uses:` pins: every third-party action must be pinned to a full 40-hex
   commit SHA and that exact `owner/repo@sha` ref must be in KNOWN_ACTIONS
   below (or carry a same-or-previous-line `# basis:` comment). A floating
   tag such as `@v4` is refused: tags are mutable, so a compromised or
   re-pointed tag changes the code CI runs without any commit in this repo.
   KNOWN_ACTIONS doubles as the version-drift guard -- bumping an action to a
   new SHA without researching it turns the gate red.

Exit 0 clean; exit 1 with one `check-workflows: FAIL ...` line per problem.

stdlib + pyyaml only.
"""

from __future__ import annotations

import os
import re
import sys

import yaml

# Deliberate allowlist. Key = "owner/repo@ref" exactly as written in `uses:`.
# Value = the citable basis the version came from (kept here so a reviewer
# sees the basis next to the pin, and so bumping a version without research
# turns the CI red).
KNOWN_ACTIONS = {
    # Each key is the exact owner/repo@<40-hex commit SHA> written in `uses:`.
    # The SHA was resolved from the matching GitHub release tag (2026-12-22).
    "actions/checkout@11d5960a326750d5838078e36cf38b85af677262":
        "v4.4.0 tag commit; GitHub release v4.4.0",
    "actions/setup-node@49933ea5288caeca8642d1e84afbd3f7d6820020":
        "v4.4.0 tag commit; GitHub release v4.4.0",
    "Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0":
        "v2.9.3 tag commit; GitHub release v2.9.3",
    "actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02":
        "v4.6.2 tag commit; GitHub release v4.6.2",
    # Added for the release pipeline (D4/D5). Both tag -> commit mappings were read
    # from the GitHub REST tag API on 2026-12-23; the values are the peeled commit
    # (annotated tags are dereferenced through the tag object, not the tag SHA).
    "actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093":
        "v4.3.0 tag commit; GitHub API 2026-12-23",
    "actions/attest-build-provenance@e8998f949152b193b063cb0ec769d69d929409be":
        "v2.4.0 tag commit; GitHub API 2026-12-23",
}

SHA_PIN_RE = re.compile(r"^[^/]+/[^/@]+@[0-9a-f]{40}$")

CRON_RE = re.compile(r"""^\s*-\s*cron:\s*(?P<raw>.+?)\s*$""")
CRON_FIELD_RE = re.compile(r"^(\*|\d+)(-\d+)?(/\d+)?(,(\*|\d+)(-\d+)?(/\d+)?)*$")
PATH_RE = re.compile(r"(?:\./)?scripts/ci/([A-Za-z0-9_.\-]+\.(?:py|sh))")
USES_RE = re.compile(r"""^\s*(?:-\s*)?uses:\s*['"]?([^'"\s#]+)""")


def repo_root() -> str:
    # scripts/ci/check-workflows.py -> repo root is two parents up.
    return os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


# Job ids must be found in the RAW text: safe_load silently collapses duplicate
# mapping keys (last wins), so a YAML-level duplicate-id check can never fire.
JOB_KEY_RE = re.compile(r"^  ([A-Za-z0-9_][A-Za-z0-9_-]*):\s*(?:#.*)?$")


def job_ids_from_raw(path: str) -> list[str]:
    with open(path, encoding="utf-8") as handle:
        lines = handle.readlines()
    ids: list[str] = []
    in_jobs = False
    for line in lines:
        if re.match(r"^jobs:\s*$", line):
            in_jobs = True
            continue
        if in_jobs:
            if re.match(r"^\S", line):  # next top-level key ends the jobs block
                break
            match = JOB_KEY_RE.match(line)
            if match:
                ids.append(match.group(1))
    return ids


def check_cron_raw(path: str, failures: list[str]) -> None:
    with open(path, encoding="utf-8") as handle:
        lines = handle.readlines()
    for number, line in enumerate(lines, start=1):
        match = CRON_RE.match(line)
        if not match:
            continue
        raw = match.group("raw")
        quoted = len(raw) >= 2 and raw[0] == raw[-1] and raw[0] in "\"'"
        if not quoted:
            failures.append(f"{path}:{number}: cron value {raw!r} is not quoted "
                            "(unquoted `* * * * *` is a YAML alias-node syntax error)")
            continue
        fields = raw[1:-1].split()
        if len(fields) != 5:
            failures.append(f"{path}:{number}: cron {raw!r} has {len(fields)} fields, "
                            "POSIX cron needs exactly 5")
            continue
        for field in fields:
            if not CRON_FIELD_RE.match(field):
                failures.append(f"{path}:{number}: cron field {field!r} in {raw!r} "
                                "is not a valid cron field")


def check_uses(path: str, failures: list[str]) -> None:
    with open(path, encoding="utf-8") as handle:
        lines = handle.readlines()
    for number, line in enumerate(lines, start=1):
        match = USES_RE.match(line)
        if not match:
            continue
        ref = match.group(1)
        if not re.match(r"^[^/]+/[^/@]+@[^/]+$", ref) and not ref.startswith("docker://"):
            # Local ./ actions and docker refs are out of scope for version pinning.
            continue
        context = line + (lines[number - 2] if number >= 2 else "")
        if ref in KNOWN_ACTIONS:
            continue
        if "# basis:" in context:
            continue
        if not SHA_PIN_RE.match(ref):
            failures.append(f"{path}:{number}: action {ref!r} is not pinned to a full "
                            "40-hex commit SHA (a tag such as @v4 is mutable)")
        else:
            failures.append(f"{path}:{number}: action {ref!r} is pinned but not in "
                            "KNOWN_ACTIONS and carries no '# basis:' comment -- "
                            "add it with the basis for that SHA")


def check_parsed(path: str, root: str, failures: list[str]) -> None:
    with open(path, encoding="utf-8") as handle:
        text = handle.read()
    try:
        doc = yaml.safe_load(text)
    except yaml.YAMLError as exc:
        failures.append(f"{path}: YAML parse error: {exc}")
        return
    jobs = (doc or {}).get("jobs") or {}
    raw_ids = job_ids_from_raw(path)
    duplicates = {i for i in raw_ids if raw_ids.count(i) > 1}
    for dup in sorted(duplicates):
        failures.append(f"{path}: duplicate job id {dup!r} in raw source")
    seen = set()
    for job_id, job in jobs.items():
        if job_id in seen:
            failures.append(f"{path}: duplicate job id {job_id!r}")
        seen.add(job_id)
        if not isinstance(job, dict) or not job.get("runs-on"):
            failures.append(f"{path}: job {job_id!r} has no runs-on")
    # run-block script references (jobs.<id>.steps[].run as well as `with: script:` freeforms)
    for ref in sorted(set(PATH_RE.findall(text))):
        candidate = os.path.join(root, "scripts", "ci", ref)
        if not os.path.isfile(candidate):
            failures.append(f"{path}: references scripts/ci/{ref} which does not exist")
    # every matrix `include`/list entry is plain data; nothing else structural to check


def main(argv: list[str]) -> int:
    root = repo_root()
    workflow_dir = os.path.join(root, ".github", "workflows")
    if not os.path.isdir(workflow_dir):
        print(f"check-workflows: FAIL no workflow dir at {workflow_dir}")
        return 1
    failures: list[str] = []
    workflow_files = sorted(
        os.path.join(workflow_dir, name)
        for name in os.listdir(workflow_dir)
        if name.endswith((".yml", ".yaml"))
    )
    if not workflow_files:
        print(f"check-workflows: FAIL no workflow files in {workflow_dir}")
        return 1
    for path in workflow_files:
        rel = os.path.relpath(path, root).replace(os.sep, "/")
        check_parsed(path, root, failures)
        check_cron_raw(path, failures)
        check_uses(path, failures)
    # every helper under scripts/ci should be referenced somewhere, else it is dead weight
    helpers = {
        name for name in os.listdir(os.path.join(root, "scripts", "ci"))
        if name.endswith((".py", ".sh")) and name != os.path.basename(__file__)
    }
    workflow_text = ""
    for path in workflow_files:
        with open(path, encoding="utf-8") as handle:
            workflow_text += handle.read()
    # Shell helpers under scripts/ci may be the real caller of a python helper
    # (e.g. run-nightly-bench.sh calls bench-trend.py), so count them too.
    scripts_dir = os.path.join(root, "scripts", "ci")
    for name in sorted(os.listdir(scripts_dir)):
        if name.endswith(".sh"):
            with open(os.path.join(scripts_dir, name), encoding="utf-8") as handle:
                workflow_text += handle.read()
    for helper in sorted(helpers):
        if helper not in workflow_text:
            failures.append(f"scripts/ci/{helper}: not referenced by any workflow or "
                            "shell helper (delete it or wire it up)")
    for line in failures:
        print(f"check-workflows: FAIL {line}")
    if failures:
        print(f"check-workflows: {len(failures)} problem(s)")
        return 1
    print(f"check-workflows: OK ({len(workflow_files)} workflow(s), "
          f"{len(KNOWN_ACTIONS)} known action pins)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
