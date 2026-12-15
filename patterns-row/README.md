# Compiled-row patterns

Edit these sources for the compiled-row runtime. The original patterns in
`patterns/` still serve the current runtime. The language package keeps
independent compiler fixtures so its tests can exercise specific inputs,
including sources the native compiler rejects.

Run `deno task check-row-patterns` from the repository root. It uses the
workspace's TypeScript dependencies, the authoring package's JSX declarations
and the Rust toolchain pinned in `runtime/core/`. The workspace type check also
covers this directory. See the
[rewrite skill](../skills/pattern-rewrite/SKILL.md) for the parity requirements.

Each `main.ts` or `main.tsx` is an entry, as is any source no other module
imports. The native compiler checks imported modules with their entry. Test
files ending in `.test.ts` or `.test.tsx` receive the TypeScript check only. A
directory with a persistent `root.lock` holds one entry. The checker passes that
lock to the compiler in read-only mode.

## Workload coverage

These sources establish compilation and verification. Full parity with the
originals remains open.

- [Lunch Poll](apps/lunch-poll/main.tsx) uses the context's UTC day. The
  original uses a local calendar day. See the
  [survey findings](../base/pattern-language/survey/lunch-poll/NEEDS.md).
- Topics has independent [logic and search](apps/topics/main.ts) and
  [interactive board](apps/topics/ui.tsx) entries.
- [FabriChat](system/fabrichat/main.tsx) includes message rows and attachment
  providers. See the
  [delivery limits](../base/pattern-language/fidelity/fabrichat/GAPS.md).
- [FabriFile](system/fabrifile/main.tsx) stores file references, previews
  images, audio, and video, and offers each file for download. Run its
  [native tests](system/fabrifile/main.test.ts) with
  `cf-row test patterns-row/system/fabrifile/main.test.ts`.
- [Home](system/home/main.tsx) presents the owner's directory.
  [Home protocols](system/home-protocols/main.tsx) is a separate locked plan for
  spaces and offers. Its
  [client contract](../base/pattern-language/fidelity/home-protocols/README.md)
  describes admission and delivery requirements.
