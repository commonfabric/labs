# One way to render Markdown

The `<cf-markdown>` component renders a Lit template in
`runtime/ui/src/v2/components/cf-markdown/markdown-template.ts`. A Markdown
renderer in the harness console should share its character reference decoder
and URL policy. Check each token type, including raw HTML, before enabling
rendering in `runtime/harness-console/`.

## Stages

1. **One character reference decoder.** The `ui` renderer resolves references
   with `decodeHTMLStrict` from `entities`. Its token walk
   then needs no DOM, and can be tested under Deno. The two decoders differ on
   one input: the HTML parser the `ui` renderer uses also resolves a reference
   with no semicolon, such as `&amp` or `&#38`, and the strict decoder leaves it
   as written. CommonMark resolves only a reference that ends in its semicolon,
   so `<cf-markdown>` showing `&amp` as written is the intended result of this
   stage.
2. **One URL policy.** `safe-url.ts` moves to a module that both `ui` and
   `harness-console` may import under the pace layers in `AGENTS.md`. Decide
   whether the console requires a narrower set of schemes.
3. **One Lit token walk.** The walk the two Lit renderers share — paragraphs,
   emphasis, code spans, lists, tables, block quotes, rules, and raw HTML
   dropped — lives once, in the same module as the URL policy, and takes
   from its caller each rendering where the two differ: runs of text, code,
   headings, links, images and checkboxes.

## Open question

The walk the two Lit renderers share is small next to what each does
differently, so the parameters stage 3 needs may cost more code than they
save. Stages 1 and 2 are worth doing on their own; stage 3 is to be judged
once they have landed, by whether the shared walk is smaller than the two it
replaces.
