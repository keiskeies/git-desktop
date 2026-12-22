/**
 * Ambient typing for the lazily loaded JSON manifests.
 *
 * The app tsconfig deliberately has no `resolveJsonModule` (the note in
 * `lib/__tests__/thirdParty.test.ts` records the same observation from the test
 * side): a typed static JSON import would pull the ~478 KB artifacts into the type
 * graph and invite module-scope `import data from './x.json'` — the exact bundling
 * mistake the notices page must not make (the manifests have to stay out of the
 * main chunk, behind React.lazy + dynamic import).
 *
 * The wildcard declaration types every JSON import as `unknown`, which is also the
 * trust boundary `parseThirdPartyManifest` demands: nothing can consume a manifest
 * without passing through validation, and a generator shape-drift arrives as a
 * caught Error, not a type that lied.
 */
declare module '*.json' {
  const value: unknown;
  export default value;
}
