# Topics on Compiled Row Runtime v2

The [fidelity board](main.tsx) uses the native Rust compiler. Its selected
topic, search, drafts and reading position stay private to the session. The
window size belongs to the viewer. Filings, edits, thread entries, links and
references live on the board.

## What Wave 26 unlocked

The comparison starts at `crr2/exp-fidelity-topics` (`aef2e4cf14`). The host
under test is `bb60b79231`. The [board](screenshots/board.png),
[detail](screenshots/detail.png) and [narrow detail](screenshots/narrow.png)
show synthetic data in Chrome.

| Surface           | Before Wave 26                                                      | Native fidelity board                                                                                                                                                                        |
| ----------------- | ------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Body and thread   | Pre-wrapped text. Markdown delivery failed under private selection. | `cf-markdown` renders both. Chrome checks bold text, a list item and emphasis in the actual DOM.                                                                                             |
| Resources         | Selectable URL text                                                 | HTTP(S) anchors use the label or URL, `target="_blank"` and `rel="noopener noreferrer"`. A real click opened a new tab with no opener. Playwright fulfilled the destination locally.         |
| Editors           | Default height                                                      | `cf-textarea rows={3}` for both editors. Both inner HTML textareas have three rows. The raw JSX tag still has a compiler gap below.                                                          |
| Presentation      | Host fonts, clipped previews and separate border properties         | Iowan Old Style, Palatino, Georgia and serif fallback, themed paper and ink, border shorthands, wrapping, shadows, pointer cursors, ellipsis, a calculated height and dynamic active states. |
| Time and excerpts | Manual integer division and digit lookup                            | [UTC captions](time.ts) use `Math.floor`, `String` and `padStart` inside `time` elements. Excerpts bound the input before trimming and replacing the first newline.                          |
| Root selection    | A smaller list view ID could win at startup.                        | Server bootstrap and browser manifest select `entry#Topics.[UI]` (137457645). Both viewers also opened the board in a 13-list probe with list 11 at 117736926.                               |
| Compilation       | Native browser adapter required a workaround for E0464.             | Stock `--compiler=rust` builds all three authoring modules. The board produces one executable and no linked child plans.                                                                     |
| Chrome            | Two viewers on a plain-text board                                   | Two viewers exercise the rich board and a separate imported board.                                                                                                                           |
| Snapshot          | No full import demonstrated on this entry                           | 4,222 filings, 13,161 comments, 3,861 links and 2,075 references committed through this plan's verbs.                                                                                        |

## Evidence

The native CLI and browser build produce the same 54,930-byte executable with
SHA-256 `9f046058cdfc8e2c37f4eeb09362b69dbb2dd6a1b38f956dcc931de2d7841d32`. The
browser adapter installs the executable with the native verifier. Reply numbers
advance once per posting, including retracted replies. Selecting a continuation
stores the number and section in the reader's private session. The board uses a
counter so posting does not scan all replies.

[exercise.ts](exercise.ts) runs headless Google Chrome 159.0.8154.58 with two
development principals. It checks seeded drafts, discard and save, title and
body edits, posting and removal, link creation and removal, backlinks in both
directions, ordering, body search, no matches and 50 → 51 → 50 cards while the
other viewer stays at 50. Pattern client and scroll widths match at 820 and 374
pixels. The date check samples every day in a 146,097-day Gregorian cycle in
Deno. Chrome checks the compiled caption on a live timestamp.

[test/snapshot.ts](test/snapshot.ts) takes the build directory and checks the
server's plan hash and root view. The repository's survey importer selects
`survey/topics/ui.tsx` internally. This driver targets the fidelity board with
the row protocol, using native lock IDs and the committed allocations for
references. The importer opens the empty board once so each batch updates the
search indexes within the store's write budget. It rejects missing numbers,
private topics, invalid links, blank replies and invalid edges. It checks every
receipt and allocation count. The December 9 public snapshot has SHA-256
`0a15000fdc9926f8547a98ea1037cdf7b1ffae83e75e0b1df16789db5421de70`.

After restarting on the imported store, two Chrome viewers opened 50 cards each.
One expanded to 100, followed #3 → #389 → #3 and opened a thread. The other
searched for `sqlite`, then opened #3788, reached the end of its third body
section and paged through a long reply. Both the fresh and imported scenarios
finished with zero console errors, page errors, action refusals or unexpected
socket closures. The browser checks sample the imported content. The allocation
checks cover all four collections.

The import preserves display names and retraction flags. The development
principal and server clock supply new audits, so activity order reflects the
replay. The [board verbs](board.ts) accept batches for filing, posting,
attaching and connecting. The UI sends single-entry batches and uses numbered
references for the title picker. Comment edits and removals have their own
writer stamps. This changes the experimental verb API and assumes a fresh store.

## Remaining limits and reproductions

- **Native textarea.** Replace the body editor's `<cf-textarea` with
  `<textarea`, leaving `rows={3}` first. Run the CLI below. Rust reports
  `[Type error] invalid attribute rows` in the opening tag.
  `runtime/core/compiler/src/types/jsx.rs` lists native control attributes. The
  component's table includes `rows`.
- **CSS delivery.** In `activeStyle`, return
  `"cursor:pointer;border:0;font-family:inherit;background-color:var(--edge)"`
  for an active button. Rebuild and open viewer 0. The projection fails at
  `check_sinks`. The dynamic style grammar in
  `runtime/core/exec/src/cfc/sinks.rs` is narrower than the static row renderer.
  A separate variant declaring the palette on the root and replacing descendant
  color literals with inherited `var(--…)` failed with `First screen refused`.
  The board uses same-element tokens and dynamic weight and decoration.
- **Markdown and size.** Image syntax containing `![` displays as source so it
  cannot request an image. The renderer supports a Markdown subset. The source
  editor is a textarea. The wire limit is 32,768 UTF-16 units per text field.
  Delivering all of topic #3788's body and joined comment continuations in
  single fields produced `phase=delivery step=refresh … error=HostError`. Search
  for its title and open it to exercise the bounded reader. Oversized bodies are
  read-only in sections. Reply continuations display as plain text.
- **Interrupted search indexing.** An existing store with an incomplete search
  index can fail on reopen. On a disposable copy, importing without first
  opening the empty board and interrupting the first full rebuild between the
  two indexes leaves one published site and one partial site. Reopening then
  closes the first subscription and a second bootstrap returns 404. The server
  calls `prepare_text_site` in `runtime/core/server/src/exec_core/text.rs`.
  Clearing the partial index in one transaction can exceed the store's 512-frame
  WAL budget. Use a fresh build directory for the snapshot exercise.
- **Batch sizes.** On this snapshot, using 32 references per event with
  duplicate checks failed at offset 416. With the current URL validation, 32
  links per event failed at offset 128. The test uses four for both. A server
  `busy` receipt schedules the same event after the requested delay. A refusal
  fails the import.
- **Production scope.** Topics are rows with in-place navigation. Independent
  pieces, stable piece URLs, profile resolution, migration, rich editing and
  inline mention pills remain open. A signature is a display name only. The
  picker takes ten suggestions before excluding self. Detail projections cap
  incoming references at 200 and each other list at 4,096. The comment edit verb
  has no UI. No concurrent-write or performance guarantee follows from these
  checks.
- **Separate baseline failure.** Run
  `deno test --frozen -A --shuffle=20261212 base/pattern-language/test/table-parity.test.ts`.
  At line 184, T-LANG-20 expects nine missing Rust registrations and finds zero,
  including on an untouched archive of `bb60b79231`. The default package test
  skips that native case.

## Reproduce

Use a disposable checkout for the browser build. Its Wasm stage writes under
`runtime/core/target/browser`. From the root with these files present, choose a
fresh output directory and a free loopback port (the builder defaults to 8090).

```sh
P=base/pattern-language/fidelity/topics
T=$(mktemp -d)
deno check --frozen "$P"/*.ts* "$P"/test/snapshot.ts
(cd runtime/core && cargo build --locked --offline --bin commonfabric-compiler &&
  cargo build --locked --release -p commonfabric-core-server)
runtime/core/target/debug/commonfabric-compiler --compile "$P/main.tsx" --out-dir "$T/cli"
deno run -A runtime/row-client/scripts/build-browser.ts "$P/main.tsx" "$T" --compiler=rust
cmp "$T/cli/root.plan" "$T/instance.plan"
deno run -A runtime/row-client/demo/serve.ts "$T/server.json"
```

In another terminal at the repository root run
`deno run -A base/pattern-language/fidelity/topics/exercise.ts http://127.0.0.1:8090`.
An optional second argument names an existing screenshot directory. Stop the
shell and build a fresh directory for the snapshot. The importer provisions the
signed directory and stops the native server after seeding it.

```sh
T=$(mktemp -d)
snapshot="$HOME/cf-snapshots/topics-board-snapshot.json"
deno run -A runtime/row-client/scripts/build-browser.ts "$P/main.tsx" "$T" --compiler=rust
ROW_FIXTURE_RELEASE=1 deno run -A "$P/test/snapshot.ts" "$T" "$snapshot"
ROW_FIXTURE_RELEASE=1 deno run -A runtime/row-client/demo/serve.ts "$T/server.json"
```

In the second terminal, run the snapshot checks or the self-contained Chrome
regression for expanding a reply across two continuation sections.

```sh
P=base/pattern-language/fidelity/topics
snapshot="$HOME/cf-snapshots/topics-board-snapshot.json"
deno run -A "$P/exercise.ts" http://127.0.0.1:8090 --snapshot "$snapshot"
deno test -A --frozen "$P/test/continuation.browser.test.ts"
```

Keep the snapshot and database outside the repository. Stop the shell and remove
the disposable directory after verification.
