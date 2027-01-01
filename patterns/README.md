# Compiled-row patterns

Edit these sources for the runtime. The original patterns in `patterns-legacy/`
are read-only porting references. The language package keeps independent
compiler fixtures so its tests can exercise specific inputs, including sources
the native compiler rejects.

The categories in order are `system`, `product`, `apps`, `examples`, `showcase`
and `dev`. A pattern may import other patterns only from its own category or an
earlier one.

Fixture sources under `dev/` reproduce bugs or drive the runtime. Their opening
marker distinguishes them from examples to copy. Run
`deno task check-pattern-tiers` to verify the markers.

Merging a pattern to `main` does not publish it to the pattern index.
[Automatic publication](../docs/plans/compiled-row-index-publishing.md) is
planned after cutover.

Run `deno task check-row-patterns` from the repository root. The task checks
imports and category order. The Rust compiler checks types and flows, emits and
verifies the root and linked plans, and compiles the test scenarios. Editors use
the declarations in `base/pattern-language/`. See the
[rewrite skill](../skills/pattern-rewrite/SKILL.md) for what its tests have to
cover.

Each `main.ts` or `main.tsx` is an entry, as is any pattern source no other
pattern source imports. Rust checks imported modules with their entry. Files
ending in `.test.ts` or `.test.tsx` are native tests. Run
`bin/cf test patterns/` to compile and execute them. A directory with a
persistent `root.lock` holds one entry. The checker passes that lock to the
compiler in read-only mode.

Run `deno task check` to type-check browser code. This includes `guest.ts` or
`guest.tsx` beside a generated `guest.js`, browser modules and tests such as
`.mts` and `.cjs`, and declaration files. Run `deno task check-iframe-bundles`
to verify that each committed `guest.js` matches its source. Both Deno and Rust
check a `contract.ts` beside a guest bundle. For a new guest, run
`deno bundle --platform browser --minify guest.ts -o guest.js` in the guest's
directory, substituting `guest.tsx` if needed. The repository tasks discover
guests by looking for existing `guest.js` files. After editing the TypeScript
source, run `deno task bundle-iframe-guests` from the repository root to rebuild
stale bundles.

Start with the [guest counter](examples/guest-counter/) for a scalar input or
the [guest list](examples/guest-list/) for a collection. The list sends a row
handle back to select a counter in one tab or increment it for everyone. Run
`cf test patterns/examples/guest-list/` to check the exported native verbs and
tab-local selection; guest frame handle dispatch is exercised by the
`runtime/client` and server gesture delivery tests.

## Workload coverage

These sources establish compilation and verification. Full parity with the
originals remains open.

- [Lunch Poll](apps/lunch-poll/main.tsx) uses the context's UTC day. The
  original uses a local calendar day. See the
  [survey findings](../base/pattern-language/survey/lunch-poll/NEEDS.md).
- The [pattern index](apps/pattern-index/README.md) lists published patterns by
  their coordinates and signed release statements, for a reader that verifies
  them.
- Topics has independent [logic and search](apps/topics/main.ts) and
  [interactive board](apps/topics/ui.tsx) entries. The
  [Topics client](../tasks/topics/README.md) uses the interactive board.
- [FabriChat](system/fabrichat/main.tsx) includes message rows and attachment
  providers.
- [FabriFile](system/fabrifile/main.tsx) stores file references, previews
  images, audio, and video, and offers each file for download. Run its
  [native tests](system/fabrifile/main.test.ts) with
  `cf test patterns/system/fabrifile/main.test.ts`.
- [Home](system/home/main.tsx) presents the owner's directory.
  [Home protocols](system/home-protocols/main.tsx) is a separate locked plan for
  spaces and offers. Its
  [client contract](../base/pattern-language/home-protocols/README.md) describes
  admission and delivery requirements.

## Sharing a piece in FabriChat

A writer can open **Share a piece** in the sidebar, name a new shared note and
press Enter. To use an existing piece, save its reference in your Home. The
piece must export a text `title` and a `toggle` verb that takes no argument.
With `home` set to your Home root address, pass the piece's
[instance address](../docs/development/cf.md) to
`cf call "$home/savePiece" '{"item":"cf://localhost/did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL/~root"}'`.
Under **Pieces for sharing** in Home, choose the piece you want to offer or
forget a saved reference. Home selects the first saved piece by default. The
owner's private notes and tasks stay separate.

Open the room and press **Share** beside the chosen title. The room lists it
under **Shared pieces** and **Attach a piece**. Choose it in the composer and
send with or without a message. **Toggle pin** calls the piece as the member who
presses it. Sharing a reference grants no access to its space. Each member needs
permission to read the title and run the verb there. For a note created in the
room, the shared card records the number of completed pins and unpins after the
note saves each change.

Removing a piece from the room clears its reference from the shared list and
pending selections. Earlier messages show **Piece removed**. The provider and
each member's saved references in Home remain intact.
