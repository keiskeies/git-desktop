# Supply-chain gates (P1-2)

Three Node scripts (builtins only, no dependencies) plus a dated advisory baseline.
They run locally and in the `supply-chain` job of `.github/workflows/ci.yml`.

| File | Purpose |
| --- | --- |
| `check-lock-sources.mjs` | Every `ui/package-lock.json` resolved URL must be `https://registry.npmjs.org/...` with a sha integrity hash; both `.npmrc` files must pin the official registry; `Cargo.lock` may only reference crates.io sources with a checksum. No network. |
| `audit.mjs` | Runs `cargo audit --json` and `npm audit --json` (or reads saved JSON with `--cargo-audit-json` / `--npm-audit-json`), then fails on any reported vulnerability that is missing from `audit-baseline.json`, expired, or has a mismatched package. Cargo audit warnings (unmaintained / unsound / yanked) are printed but do not fail. |
| `sbom.mjs` | Emits a CycloneDX 1.5 SBOM (877 components: 642 Cargo + 235 npm; 878 dependency entries) with no timestamp; `serialNumber` is derived from the content, so re-running gives a byte-identical file. `--out <path>` is required. The SBOM is uploaded as a CI artifact, not committed. |
| `audit-baseline.json` | The accepted-advisory list. Every entry has `owner`, `reason`, `expires` (inclusive `YYYY-MM-DD`). Adding a dependency without clearing its advisory turns the gate red. |

## Commands

```
node scripts/supply-chain/check-lock-sources.mjs [--self-test]
node scripts/supply-chain/audit.mjs [--cargo-audit-json <file>] [--npm-audit-json <file>] [--baseline <file>] [--today YYYY-MM-DD] [--self-test]
node scripts/supply-chain/sbom.mjs --out target/supply-chain/sbom.cdx.json [--cargo-lock <path>] [--npm-lock <path>] [--self-test]
```

`audit.mjs` invokes `cargo audit` (0.23.0 in CI) from the repo root and `npm audit` inside `ui/`.
`cargo-audit` needs its advisory database; cargo-audit 0.23 clones it to `~/.cargo/advisory-db` on first run.

## Updating the baseline

1. Run `node scripts/supply-chain/audit.mjs` and read the reported advisory id, package and version.
2. Fix the dependency (preferred), or add an entry to `audit-baseline.json` with a named owner, a concrete reason, and an expiry date no more than one quarter out.
3. Expired entries fail the gate; stale entries (advisory no longer reported) are only noted, so delete them when the dependency is upgraded.
4. npm GHSA ids are matched case-insensitively (the npm audit URL uses upper case).

## Notes

- `ui/package-lock.json` was rewritten from 235 `registry.npmmirror.com` URLs to `registry.npmjs.org` in P1-2; `.npmrc` (root) and `ui/.npmrc` pin the official registry with `replace-registry-host=always`.
- The version pins in `.github/workflows/*.yml` are full 40-hex commit SHAs and are allowlisted in `scripts/ci/check-workflows.py` (`KNOWN_ACTIONS`). A floating `@v4` tag fails that gate.
- `platform-smoke` in `ci.yml` only proves Windows ARM64 (`aarch64-pc-windows-msvc`) and macOS universal (`universal-apple-darwin`) build; it does not bundle, sign, or publish. Shipping artifacts belong to `release.yml`.
