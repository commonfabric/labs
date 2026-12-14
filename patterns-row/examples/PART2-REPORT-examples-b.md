# Wave 72b · Examples 37–71

**Six of 35 examples pass as a whole.** Two of the 29 blocked directories have
independently passing parts. The remaining 27 have no retained entry. The base
is `e15325864a` on `compiled-row/v2`.

The [source set](../../patterns/examples/) has 41 sibling TSX test files with
360 assertion steps. Six files with 39 steps have counterparts, including 16
steps for the reading editor. The remaining 35 files and 321 steps are open.
These counts include repeated assertion steps and exclude setup, actions and
settles. Four directories have no original TSX tests. One of these, Multi-option
Selection, has new tests. The separate TypeScript suggestion helper suite
contributes six additional original cases.

Eight retained test files contain **23 passing native cases**. The JSX property
assertions for three examples also run in the
[plain evaluator](#rendered-properties). A native case alone cannot inspect
these properties. No browser, server delivery or external service was tested.

## Test map

The directory numbers follow the sorted source directory names. Each link in the
last column leads to the mapping from the original tests. A part does not count
as a whole example under
[LIFE-39–44](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md#rewritten-patterns).

| #  | Directory              | Native cases | TSX steps covered | Coverage                                                                                   |
| -- | ---------------------- | -----------: | ----------------: | ------------------------------------------------------------------------------------------ |
| 38 | image                  |            2 |               2/2 | [Caption, fallback, source and alternative text](image/PARITY.md)                          |
| 46 | multi-option-selection |            3 |              None | [Six pickers, synchronized choices and private searches](multi-option-selection/PARITY.md) |
| 49 | output_schema          |            2 |               2/2 | [Explicit output, numbered button and increment](output_schema/PARITY.md)                  |
| 50 | pattern-index          |            1 |               4/4 | [External edit, rendered value and typing](pattern-index/PARITY.md)                        |
| 57 | reading-list           |            4 |             16/55 | [Reading Item Detail only](reading-list/PARITY.md)                                         |
| 60 | scoped-user-directory  |            2 |               7/7 | [Shared rows, per-user selection, rename and refusals](scoped-user-directory/PARITY.md)    |
| 64 | suggestable            |            7 |              0/54 | [Independent prompt and budget helpers only](suggestable/PARITY.md)                        |
| 67 | text-swapper           |            2 |               8/8 | [Swap, edit, concurrent changes, save and cancel](text-swapper/PARITY.md)                  |

The index and counter use native controls. Multi-option Selection uses native
menus, an inline search, radio choices and tabs. Text Swapper uses a conditional
dialog with a session-local draft and a closed state. The original modal holds
unscoped local values. Session scope keeps another writer's edit from replacing
the draft. Focus handling and component-specific keyboard behavior are
unverified. The directory stores a per-user reference to the most recently
joined shared row. It checks identity even for equal names, and tests refusal
for a reader and a stranger. The editor maps absence to `undefined` and clears a
rating with an omitted event field (LANG-96–98).

## Blockers

All diagnostics below come from isolated tests using the supplied binary at
seed 0. Positions refer to the removed reproductions. Each named test is
relative to the source directory and omits the `.test.tsx` suffix. Numbers in
parentheses count open assertion steps. A missing authoring export reports
`1:1 [Unresolved type] no authoring export NAME` in the source module. A
component or attribute error is a compiler `Type error`. Setup and activation
failures occur after compilation. The IDs identify the relevant
[language rules](../../docs/specs/compiled-row-runtime/02-pattern-language.md),
[test contract](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md#rewritten-patterns)
and
[effect requirements](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md).
No behavior or test is approved for removal.

### Attachments, effects and generated code

- **37 iframe-verb-list** · main (9). `dataFile("./guest.html")` and the guest
  script need bundled files. The imports give `no authoring export dataFile` and
  `no authoring export FS`. Keep the guest's read-only items, writable checks
  and output, verb-only additions, deduplication, all three refusal messages and
  one-line Markdown. The verb also returns the item and whether it was added.
  The guest unit and integration tests remain open. LANG-40, LANG-108, CALL-5,
  LIFE-79.
- **51 phonetic-speller** · phonetic-speller (3).
  `no authoring export dataFile`. LANG-108 excludes JSON imports. The point of
  the test is that `./data/phonetic-alphabet.json` travels through the build.
  Inlining the alphabet would lose that check for Fabric, SOS! and all 26 words.
- **42 llm** · llm (7), **52 profile-aware-writer** · profile-aware-writer (5),
  **55 queue-test** · queue-test (4). Each reports
  `no authoring export generateText`. On an otherwise valid pattern,
  `export const llmMocks = []` gives `3:25 [LIFE-78] expected a call`. LIFE-83
  supplies no model fixtures. Keep the answer then failure, trimmed topic and
  editable learned summary, and five requests on the same queue with concurrency
  two, four answers and one waiting card, respectively. LANG-65–66,
  EFFECT-19–21.
- **64 suggestable** · budget-planner (9), checklist (7), question (10) require
  `generateObject`. Diagram (7), summary (7) and svg-diagram (7) require
  `generateText`. Both give `no authoring export generateObject` or
  `no authoring export generateText`. The initial no-topic cases must suppress a
  real request and preserve the totals and answer interaction. The two candidate
  lists are covered below. LANG-65–66, EFFECT-19–21.
- **65 suggestion-test** · suggestion-test (3). The same model and fixture
  failures block the seven embedded examples. `<cf-message-beads />` gives
  `3:69 unregistered component`. The two free-form requests, failed model calls
  and resulting layout must remain observable. LANG-52, LANG-55, EFFECT-37–42,
  LIFE-83.
- **71 write-and-run** · write-and-run (6). `no authoring export generateText`,
  `no authoring export compileAndRun` and the same fixture failure. The fenced
  source must compile, the open control must work, then the second generation
  must show the actual compile error. LANG-65–66, LANG-70, EFFECT-19–21,
  LIFE-81.

### References and sub-patterns

- **39 indexed-topics** · main (19). `no authoring export indexedCollections`.
  With `topics: Members<{title:string}>`,
  `s.topics.push(Topic({title:e.title}))` gives
  `1:1 [PLAN-61] append a row literal`. Preserve the `WriteAuthorizedBy` guard
  for additions, ordered query limit, opaque selection, live backlinks and
  rename through a reference. LANG-10, LANG-27, LANG-37, LANG-62, LANG-88.
- **40 instantiate-pattern** · instantiate-pattern (7).
  `Math.round(ctx.random()*10)` gives `3:62 [PLAN-4] call a resolved helper`.
  The import of `navigateTo` gives `no authoring export navigateTo`. Passing
  only the standalone counter would drop Add, creation and navigation. LANG-33,
  LANG-41, LANG-88, LIFE-43.
- **47 nested-counter** · nested-counter (5). With
  `const first = Counter({value:s.value})` and
  `<div>{first[UI]}<Counter value={s.value}/></div>`, the parent compiles and
  reads 2 and its ordinal. The original first click,
  `owner.presses(button("inc to 3"))`, fails at `12:134` with
  `control not found; received []`. The single counter passes. The
  [selector](../../runtime/core/workloads/src/pattern_test/controls.rs) skips
  application and member views. Two identical JSX sites also give
  `[PLAN-12] indistinguishable applications, use separate declarations`. Keep
  both children bound to one field. LANG-54, LANG-59, T-LANG-12, LIFE-40,
  LIFE-81.
- **48 nested-mentionables** · no sibling. A returned array containing
  `{name:"A",[UI]:<div>A</div>}` gives
  `1:1 [PLAN-14] unsupported value type View`. Returning a leaf instance in an
  array gives `1:1 [PLAN-14] expected a declared record interface`.
  `JSON.stringify(s.nodes,undefined,2)` gives `4:95 extra argument`. Keep the
  views on every descendant and the indented debug display. LANG-52, LANG-62,
  LANG-64, T-LANG-3.
- **57 reading-list** · reading-list (39). With a member collection,
  `s.items.push(ReadingItemDetail({...}))` gives
  `1:1 [PLAN-61] append a row literal`. Creating a local first gives
  `[PLAN-61] apply the pattern in a derived value`. Editing and removing by
  identity, mentions, filters and navigation need the actual child instances.
  LANG-37, LANG-41, LANG-59, LANG-62, LANG-88.
- **68 todo-list** · todo-list (31). Mapped controls, summary, toggle and
  removal work in isolation. Returning the active item pieces as `mentionable`
  gives `1:1 [PLAN-14] expected a declared record interface`. A declared card
  contract gives `1:1 [PLAN-61] read a named scalar field` on
  `s.items.filter(i=>!i.done).map(item=>TodoItemPiece({item}))`. Embedding JSX
  in each record yields `[PLAN-14] unsupported value type View`. Passing the
  removal verb in child JSX gives
  `[PLAN-61] pass a field for child handler state`. A title and summary alone
  would lose the live editable mention. LANG-52–54, LANG-59, LANG-111–112,
  LIFE-81.

### Scoped data, wishes and live identity

- **53 profile-group-chat** · main (8), **54 profile-roster-live-demo** ·
  profile-roster-live-demo (6), **62 shared-profile-roster** · main (6). Given
  `profile?: Wish<Profile,"home","profile">`,
  `<cf-profile-badge $profile={s.profile} />` gives
  `6:48 invalid attribute $profile`. The plain binding gives
  `invalid attribute profile`. Independent probes give
  `4:47 invalid attribute variant`, `4:47 invalid attribute noNavigate` and
  `4:40 invalid attribute bytes` on the fallback avatar. Keep the live profile,
  same-name participants with different references, repeat joins and the
  disabled send path without a profile. Snapshot text alone loses identity,
  navigation and profile updates. LANG-10, LANG-52, LANG-109, LANG-113–115.
- **59 scoped-group-chat** · rooms, submit-on-enter and writable-inputs (4
  each). Both variants need unselected Garden and Library rooms. A seed of
  `{rooms:[{name:"Garden",messages:[]},{name:"Library",messages:[]}]}` on
  `PerSpace<Default<Room[],[]>>` fails setup with
  `invalid value {"messages":[],"name":"Garden"} for TypeId(4)`. Even with just
  a draft, `owner.presses(field("Message"))` gives `7:9 no activation binding`
  on `oncf-submit`. `owner.fills(field("Message"),"Hello")` on `oncf-input`
  leaves the initial value at `7:47`, `value: stated "Hello", read "Hi"`. A Send
  button works separately. Keep immediate writes, Enter, bubble alignment,
  private session selection, per-user name and draft, shared rooms and
  first-room fallback. The separate `schema.test.ts` checks the Cell CLI's
  scoped schema. LANG-10–12, LANG-56–57, LIFE-78–81.
- **61 shared-profile-demo** · main (4). With
  `profile?: Wish<InstanceRef<Profile>,"home","profile">`, guarded access to
  `initialNameApplied` and embedding the instance give
  `1:1 [PLAN-61] project the member from its instance input`. A required
  instance fails setup with `instantiate: Refused(Invalid)` without a profile.
  Keep the created name, fallback and live profile view. LANG-84, LANG-113–115.
- **64 suggestable** · people-list (3) and event-list (4). Binding a contact to
  `Wish<Person[],"space","person">` or the home equivalent, or a Standup event
  to `Wish<Event[],"space","event">`, gives `1:1 setup InvalidInput` even with
  `isReady` around the mapped view. The sources need candidates from both spaces
  with empty-space behavior, ordered contacts and event notes. LANG-53,
  LANG-113–115, LIFE-78.
- **66 summary-index-tester** · summary-index-tester (7). With
  `piece:InstanceRef<{name:string;summary:string}>` in each entry, a Groceries
  record in place of that reference gives
  `4:149 [LIFE-78] unsupported or ill-typed pure test expression`. Even an empty
  collection binding gives `invalid value [] for TypeId(4)`. Passing a string to
  the link gives `3:83 invalid attribute $cell`. Keep the linked pieces,
  case-insensitive name and summary filter, counts and absent-index behavior.
  LANG-10, LANG-62, LANG-113–115.
- **70 wish-note-example** · no sibling. The space wish needs the note's content
  and the actual mounted instance. An unbound
  `Wish<InstanceRef<{content:string}>,"space","note">` gives
  `instantiate: Refused(Invalid)`. A literal note gives
  `4:90 [LIFE-78] unsupported or ill-typed pure test expression`. A linked
  provider and consumer compile but activating the parent field gives
  `4:138 projection refused: Missing`. A plain record can supply text but cannot
  mount the member's view. LANG-84, LANG-113–115, LIFE-81.

### Components, gestures and clocks

- **41 link-preview** · link-preview (3). `<cf-link-preview url={s.url} />`
  gives `3:69 unregistered component`. Preserve the chosen URL on the rich
  preview as well as its name and default. LANG-52, LANG-55, LANG-109.
- **43 map-demo** · map-demo (24). `<cf-map />` gives
  `4:9 unregistered component`. The map's click, drag, marker selection, center
  and bounds, area colors, route toggle and deletion are part of the test.
  LANG-52, LANG-55–56, LIFE-81.
- **44 math-note** · main (2). With a `Default<Text,"">` body and
  `<cf-code-editor $value={s.content} language="text/markdown" .../>`, separate
  probes at `3:129` give `invalid attribute mode`, `invalid attribute math`,
  `invalid attribute collaborative` and `invalid attribute tabIndent`. The test
  requires collaborative Markdown prose and TeX. LANG-52, LANG-109.
- **45 mobile-app-demo** · mobile-app-demo (11). `cf-toast`, `cf-tab-bar`,
  `cf-modal` and `cf-chip` each give `4:9 unregistered component`. A native
  replacement needs a four-second toast dismissal. The view context gives
  `5:8 unknown field time` and `5:8 unknown field timeBucket`. Reading a button
  color via `owner.sees(button("Review").color,"primary")` gives
  `6:22 [LIFE-78] expected an instance export`. Keep all four destinations and
  the creation sheet. LANG-47, LANG-52, LANG-55, LIFE-81.
- **56 reactive-now** · reactive-now (7). `ctx.timeBucket(1000)` and `ctx.time`
  give `3:11 unknown field timeBucket` and `unknown field time`.
  `new Date(s.ms).getSeconds()` gives
  `3:11 [Unresolved type] unsupported constructor Date`. A handler clock cannot
  provide both a durable first-load stamp and a live one-second clock for
  elapsed time. LANG-47, VIEW-33, T-VIEW-20.
- **58 router** · router (8).
  `4:12 [Unresolved type] unresolved name decodeURIComponent`,
  `4:9 [Unresolved type] unsupported constructor URLSearchParams` and
  `4:9 unregistered component` for `cf-router`. Dynamic keys in `{[k]:"value"}`
  give `2:38 [Unresolved type] write a constant property name`. The open map
  type gives
  `2:41 [Unresolved type] unsupported type Record; write a concrete type`. Keep
  arbitrary route parameters, encoded queries, bare keys, ignored empty keys and
  unmatched routes. LANG-6, LANG-55, T-LANG-3.
- **63 simple-list** · simple-list (31). Passing row and key payload in an
  `oncf-keydown` arrow gives `[PLAN-61] use a parameterless event arrow`. A
  direct binding compiles, but
  `owner.presses(field("Beta"),{key:"]",metaKey:true})` gives
  `7:2 [LIFE-78] expected 1 arguments` and one argument gives
  `no activation binding`. A direct indentation send would skip the modifier,
  unrelated-key and missing-detail checks on the rendered row. LANG-56, LIFE-40,
  LIFE-81, LIFE-83.
- **69 ui-variants** · no sibling. `no authoring export CHIP_UI` and
  `no authoring export TILE_UI`. Choosing a variant on `cf-render` needs a
  provider for the distinct chip, tile and full views, with the host's fallback
  for missing variants. LANG-52, LANG-64.

## Verification

The supplied prebuilt `cf-row test` passes all eight files at seeds 0 and 42.
The prebuilt compiler verifies 21 entries and 34 plans in
`deno task check-row-patterns`. The task calls `cargo run`. A temporary launcher
in the owned tree checks its exact compiler invocation and forwards all compiler
arguments to `$CARGO_TARGET_DIR/debug/commonfabric-compiler`. The target
directory is `/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target`.
No Rust build is needed. Host boundary checks cover 552 files in 14 trees.
Pattern tier checks cover 471 sources with 61 markers.

The suggestion helper uses verb inputs to preserve omitted details and topics.
Supplying the three optional fields as query parameters instead produced
`query refused: InvalidInput` for the missing topic. The reading editor's
literal union at creation gave `invalid value "book" for TypeId(3)`, and omitted
optional scalars gave `instantiate: Refused(Invalid)`. The editor checks type
and status against the listed choices, accepts numeric lists to seed the
optional values and returns scalars. Sending an explicit `rating: undefined`
gave `invalid value null for TypeId(0)`, so the clear event omits the field.

Direct property reads such as `owner.sees(app[UI],{})` and
`owner.sees(field("Pattern index URL").value,...)` both give
`4:107 [LIFE-78] expected an instance export`. Run the supplemental checks below
with the native cases to cover every original observation.

## Rendered properties

Run
`deno test -A --frozen --doc --shuffle=$(deno task -q test-seed) patterns-row/examples/PART2-REPORT-examples-b.md`
from the repository root. The native runner checks the state and control
bindings. The
[plain evaluator](../../base/pattern-compiler/test/harness/plain-module.ts) also
checks the JSX properties that LIFE-81 selectors cannot read. These checks use
the authored sources and cover the image, the pattern index field, and the
editor's draft, heading and closing behavior.

```js
import { assertEquals } from "@std/assert";

import { createPatternProgram } from "../../base/pattern-compiler/src/lower/source.ts";
import {
  fixtureView,
  runPlainProbe,
} from "../../base/pattern-compiler/test/harness/plain-module.ts";

function view(directory, state) {
  const entry = "/patterns-row/examples/" + directory + "/main.tsx";
  const files = { [entry]: Deno.readTextFileSync("." + entry) };
  return runPlainProbe(createPatternProgram(files, entry), entry, {
    name: "default",
    observe(module) {
      return fixtureView(module.default(state));
    },
  });
}

const url = "https://example.com/harbor.jpg";
for (const caption of ["Harbor at dawn", ""]) {
  const [picture, text] = view("image", { url, caption }).props.children;
  assertEquals(picture.tag, "img");
  assertEquals(picture.props.src, url);
  assertEquals(picture.props.alt, caption || "Image");
  if (caption) {
    assertEquals(text.tag, "div");
    assertEquals(text.props.children, caption);
  } else {
    assertEquals(text.tag, "fragment");
    assertEquals(text.props.children, undefined);
  }
}

const index = { url: "/api/patterns/index.md" };
function input() {
  const field = view("pattern-index", index).props.children[1];
  assertEquals(field.tag, "input");
  return field.props;
}
assertEquals(input().value, "/api/patterns/index.md");
input().onChange({ value: "https://example.test/patterns/index.md" });
assertEquals(input().value, "https://example.test/patterns/index.md");

const state = {
  leftText: "Hello",
  rightText: "World",
  editingSide: "closed",
  editValue: "",
};
const buttons = () => view("text-swapper", state).props.children;
function closed() {
  assertEquals(buttons()[3], false);
  assertEquals(state.editValue, "");
}
closed();
buttons()[1].props.onClick();
for (
  const [side, title, initial, key, save] of [
    [0, "Edit Left Text", "World", "leftText", true],
    [2, "Edit Right Text", "Hello", "rightText", true],
    [2, "Edit Right Text", "Hello", "rightText", false],
  ]
) {
  buttons()[side].props.onClick();
  const dialog = buttons()[3].props.children[1];
  assertEquals(dialog.props.role, "dialog");
  const [heading, label, actions] = dialog.props.children;
  assertEquals(heading.props.children, title);
  assertEquals(label.props.children[1].props.value, initial);
  state[key] = "Changed";
  const action = actions.props.children[save ? 1 : 0];
  assertEquals(action.props.children, save ? "Save" : "Cancel");
  action.props.onClick();
  assertEquals(state[key], save ? initial : "Changed");
  closed();
}
```
