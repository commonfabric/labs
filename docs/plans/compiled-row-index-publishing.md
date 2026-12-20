# Publish compiled patterns from main

The compiled-row cutover retires the repository's automatic pattern-index
publisher. Merging a pattern to `main` does not update its indexed copy.
The repository variable `PATTERN_INDEX_SYNC` has no effect on the compiled-row
tree. A manual share does not cover subsequent changes.

## After cutover

- [ ] Confirm the index accepts the repository's brand and the compiled
      pattern's source, entry, lineage and dependency manifest. Agree on which
      categories are public before selecting entries. Exclude fixtures,
      private sources and `patterns-legacy/`.
- [ ] Build a publication manifest from a clean `main` revision without
      publishing credentials. Test a changed dependency, a moved entry that
      keeps its lineage, two entries with the same name and a removed entry.
      A removal needs an explicit index policy.
- [ ] Have a separate publisher verify the revision, manifest and brand
      before sending any source. Keep the publishing authority out of
      pattern execution and the agent's
      [knowledge provider](../specs/compiled-row-runtime/27-tool-providers.md#the-knowledge-provider).
- [ ] Reconcile the complete eligible tree on each run. Exercise a missed
      push, a duplicate delivery and a retry after partial failure. Verify
      that unchanged entries keep their revisions and a delayed run cannot
      replace a newer revision.
- [ ] Rehearse against a test index, compare the resulting entries with the
      manifest, then enable publication for the repository brand. Verify a
      published entry by fetching and compiling it from the index.
