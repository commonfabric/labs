# Home fidelity on Compiled Row Runtime v2

[Home](main.tsx) runs in Chrome from five native Rust plans. The root imports
[InboxNotice, NoteCard, TaskCard and SpaceDetails](cards.tsx). The
[model](model.ts) checks the authenticated issuer on every action. The
[fixture](test/fixture.json) supplies synthetic rows in one development space.

## Wave 26 fidelity delta

The baseline is the Home experiment at `0de0b3b98e`. The right column describes
this pattern on the Wave 26 runtime at `bb60b79231`.

| Surface                | Before Wave 26                                                                                      | With Wave 26                                                                                                                                                                                                                                                   |
| ---------------------- | --------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Native build           | Verified at the CLI. The browser builder rejected links and a manual install hit lineage conflicts. | `--compiler=rust` builds and installs Home and all four children. All five executable files match the native CLI byte for byte.                                                                                                                                |
| Chrome                 | Only the TypeScript bundle reached all seven tabs.                                                  | The native build opens Spaces, Favorites, Profile, Self, Agent runs, Chats and Social spaces. All four linked views render.                                                                                                                                    |
| Visitor                | Populated private lists caused HTTP 500.                                                            | Both signers receive HTTP 200. The visitor sees only “Home unavailable” in Home, including on a fresh visit after edits.                                                                                                                                       |
| Catalog                | Kind filtering worked. Text edits disconnected the session.                                         | Search trims and folds case. Chrome checks title, DID, host, no matches, clearing, kind and membership filters, archive and restore.                                                                                                                           |
| Spaces                 | Title edits disconnected. Complete, New note, label submission and the default URL failed.          | Open and close a space, complete and reopen a task, create a note and a task, add a label with Enter, remove the label and edit the URL.                                                                                                                       |
| Favorites and profiles | Pin and Set default failed.                                                                         | Add, tag, reorder and remove favorites. Retire, restore, select and create profiles.                                                                                                                                                                           |
| Self, runs and chats   | Partial local views.                                                                                | Chrome checks journal append, a run status and a saved room.                                                                                                                                                                                                   |
| Presentation           | Restricted literal styles and plain previews.                                                       | [Spaces](test/spaces.png) and [Social spaces](test/catalog.png) show the live Chrome main element. Dynamic tab colors, wrapping navigation, system fonts, theme variables, borders, shadows, pointer cursors, SVG, cards, badges, avatars and Markdown render. |

## Why the owner and visitor both work

- The native manifest selects `entry#Home.[UI]` (view `2915667419`). The browser
  installs the linked files with the root in the same lineage.
- The public owner field selects the branch. The host supplies one private
  `directory` header, including for an otherwise empty Home. Its mapped view
  puts collection counts and searches behind the owner branch. A root query that
  computes these aggregates can be refused before the visitor message renders.
  Keep the header and the data rows private. The fixture loader uses
  `singleton: false` to install labeled collection occurrences.
- The default profile and app URL are private per-user preferences. Tabs,
  filters and drafts are private per-session fields. Each editor writes one
  field. Enter adds a local label from the current draft. Durable buttons invoke
  exported verbs so the browser sends their writes to the server.
- Rich static declarations and SVG geometry use literal attributes. The dynamic
  tab style switches between two strings accepted by the execution and rendering
  checks. Passing a shared string containing `cursor` and `border` as a dynamic
  style caused a `check_sinks` refusal when opening Pieces. The dynamic style
  grammar remains narrower than the static one.

## Verification

The [native verifier](test/verify.rs) checks independent compilation,
`--check-lock` replay, four leaf hashes and `verify_plan_with_imports` for Home.
The root hash is
`c82eeea7024983c97f3d48549b736d0048719d5fa7c274df45ceffbc45ae352b`. All 51 flow
decisions defer to execution.

The [Chrome test](test/browser.ts) uses the stock row shell, Wasm client and
native fixture server. Chrome 159.0.8154.58 committed 47 gestures. Two owner and
two visitor sessions stayed connected, with zero console or page errors. The
returning owner saw the saved URL and new note with empty session drafts. The
test checks visitor controls and scans first and live deliveries for selected
private strings. These checks cover this fixture. They do not prove general
noninterference. The catalog also fits a 390 px viewport. A separate run with
just the owner and directory header showed all six empty-list messages.

Run from the repository root with Deno, the pinned Rust toolchain, cached
crates, the Wasm target and Chrome. The browser build uses a disposable copy of
the committed runtime because its Wasm build writes under `runtime/core`. The
pattern entry and fixture come from the working tree.

```sh
(
  set -eu
  h=base/pattern-language/fidelity/home
  out=$(mktemp -d)
  trap 'rm -rf "$out"' EXIT
  export CARGO_TARGET_DIR="$out/target"
  deno check --frozen "$h"/*.ts* "$h/test/browser.ts"
  bash "$h/test/verify.sh"
  mkdir "$out/tree"
  git archive HEAD | tar -xf - -C "$out/tree"
  deno run --frozen -A "$out/tree/runtime/row-client/scripts/build-browser.ts" \
    "$PWD/$h/main.tsx" "$out/site" --compiler=rust \
    --bootstrap "$PWD/$h/test/fixture.json"
  deno run --frozen -A "$h/test/browser.ts" "$out/site"
  deno fmt --check "$h"
  deno lint "$h"
)
```

## Remaining boundaries

- **Open embedded pieces.** A separate Rust probe passed a note exposing `title`
  and `summary` to an adapter accepting `InstanceRef<Piece>` and rendering
  `{item}`. It compiled and built, but the server refused the first subscription
  at `phase=projection step=read_view`. Home uses the two statically linked
  piece previews. No arbitrary instance mount is claimed.
- **Host authority.** A local label cannot provision a space. DIDs and receipts
  are fixture data. Cross-space grants, trusted inbox replacement, verified
  deletion, identity discovery and migration require host integration. The inbox
  warning is informational.
- **Production services.** Favorites have one local tag. Profiles are local
  names. The journal stores text and time. Runs and chats are indexes without a
  runner, transcript transport or the production Home manager contracts.
