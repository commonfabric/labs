# @commonfabric/static

`StaticCache` resolves assets against a caller-supplied base URL. It reads
`file:` URLs from disk and fetches other URLs over the network. The
`createTestStaticCache()` helper uses the bundled assets in Deno and the page
origin's `/static/` route in browser tests. Type assets live in `assets/types/`.

- `jsx.d.ts` links to
  [the pattern language DOM declarations](../pattern-language/src/dom.d.ts).
- `commonfabric-schema.d.ts` links to
  [the schema declarations](../api/schema.ts).
- The generators in `scripts/` build `commonfabric.d.ts` and `cfc.ts` from
  `base/api/`. Edit the sources when changing these declarations. From
  `base/static/`, run `deno task gen-commonfabric-types` and
  `deno task gen-cfc-types`. Verify with `deno task check-commonfabric-types`
  and `deno task check-cfc-types`.
- After replacing the vendored libraries, run `deno task strip-withheld-globals`
  and `deno task check-withheld-globals` to keep unavailable globals out of the
  pattern declarations.
- [The vendored type libraries](../../docs/development/DEPENDENCIES.md#the-vendored-type-libraries)
  covers `es2023.d.ts` and `dom.d.ts`.
