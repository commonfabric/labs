# Wave 72c · Showcase

Base `27da7b20bb01`. **0 of 12 whole folders complete.** Battleship has one
playable variant and one independent multiplayer regression fixture. Its lobby
and room remain open. The other 11 folders have no retained implementation. Two
of 39 sibling TSX suites have native counterparts, with **3 cases passing and 0
failing**. The remaining 37 suites are blocked. No failed probes remain.

## Test map

Paths are relative to `patterns/showcase/`, with `.test.tsx` omitted. Numbers
count `assertion:` steps in the originals, including repeated checks. The two
retained files cover 30 of 432 such steps. All 402 remaining steps are required.
Guest JavaScript and separate `.test.ts` suites are outside these counts.

| Directory                   | Retained             | Blocked                                                                                                                                                                                                                                        |
| --------------------------- | -------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| battleship/pass-and-play    | main (28)            | —                                                                                                                                                                                                                                              |
| battleship/multiplayer      | cross-user-fleet (2) | lobby (29), multi-user (7), room-board (3), room-end (3), room (14)                                                                                                                                                                            |
| card-piles                  | —                    | main (38)                                                                                                                                                                                                                                      |
| dice                        | —                    | dice (7)                                                                                                                                                                                                                                       |
| inductor/lofi               | —                    | items-card (9), lofi-inductor-fake-pool (6), lofi-inductor-pool-multi-user (9), lofi-inductor-pool-offer (7), lofi-inductor-pool (11), lofi-inductor-rewrite (14), lofi-inductor-verbs (17), lofi-inductor (13), pool-card (6), rules-card (6) |
| inductor/pool               | —                    | inductor-pool-config (2), inductor-pool-multi-user (18), inductor-pool-replay (10), inductor-pool (12), pool-policy (3)                                                                                                                        |
| scrabble                    | —                    | multi-user (9), scrabble-moves (21), scrabble-view (8), scrabble (6)                                                                                                                                                                           |
| wordsearch                  | —                    | long-list (2), main (11), multi-user (4), play (30), wordsearch (10)                                                                                                                                                                           |
| iframe-firebreak-commons    | —                    | main (8)                                                                                                                                                                                                                                       |
| iframe-impossible-machine   | —                    | main (8)                                                                                                                                                                                                                                       |
| iframe-orbital-salvage-yard | —                    | main (8)                                                                                                                                                                                                                                       |
| iframe-ring-loops           | —                    | main (17)                                                                                                                                                                                                                                      |
| iframe-shared-tape-lab      | —                    | main (8)                                                                                                                                                                                                                                       |
| iframe-signal-atlas         | —                    | main (8)                                                                                                                                                                                                                                       |

### Battleship

[Pass and play](battleship/pass-and-play/main.tsx) shares a match on one device.
The fixed fleets follow the source coordinates. The two 10×10 shot matrices,
turn, viewer, winner and messages are named outputs. Only the match verbs change
state. Missing viewer and winner use `undefined` (LANG-96–98). During a handoff
the view removes both boards. Untried enemy squares look identical whether
occupied or empty.

[The play case](battleship/pass-and-play/main.test.tsx) follows the original
sequence. The native checks use the same labels, markers, styles and screen
conditions as the JSX, plus button presses and absence checks.

- Steps 1–5 cover initial state. Steps 6–8 reveal both grids and check ship,
  water and concealed enemy squares.
- Steps 9–12 fire at A10 and check the miss, message, turn and pass control.
  Steps 13–18 pass the device and check the second player's A1 hit and boards.
- Steps 19–20 check the empty handoff screen and damage on the next reveal.
  Steps 21–24 reach the final J10 hit through 35 legal shots, check the exact
  sinking and victory messages and repeat the checks after an ignored pass. The
  original seeds a near-win by replacing the game record.
- Steps 25–28 check reset and every entry of both shot matrices. The extra
  `guards` case covers invalid and repeated shots, action ordering, reset
  through the control and refusals for every reader write. Readers see the
  shared controls, including Ready and Reset. The installed policy refuses their
  actions. A stranger gets `not-found` for the view and Ready verb.

[The fleet fixture](battleship/multiplayer/fleet-fixture.ts) owns the two
optional fields. Each child reads the opposing field.
[The fleets case](battleship/multiplayer/cross-user-fleet.test.tsx) starts with
both absent. Bob reads Alice's two ships, Alice reads Bob's two ships, and Bob
reads Alice's again. Checks include both counts, IDs, names, nested coordinates
and all hit flags. This runs two native principals in one runner. The original
uses worker-isolated runtimes and writable cell references.

**Wave 71b.** Omitting both optional fields initially gave
`probe.test.tsx:1:1 setup` with `instantiate: Refused(Invalid)`. Explicit
`undefined` gave `InvalidInput`. The shared prebuild changed during the run.
Omission now passes on both the reduced probe and the retained test. The fixture
needs no placeholder fleets.

## Blockers

Locations below refer to temporary sibling probes run with `cf-row test --json`
at seed 0. Compile errors exited 2. Setup errors exited 1. The IDs identify the
required behavior in the
[language](../../docs/specs/compiled-row-runtime/02-pattern-language.md) and
[lifecycle](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md)
specifications. These are the first failures encountered, not an exhaustive list
of requirements for each port.

### Random draws across all six native folders

LANG-33 and T-LANG-3 require a replayable handler draw. For
`handler<{}, State>((_, s, ctx) => { s.value = ctx.random(); })`, with
`value: Default<number, 1>`, Dice and both Inductor branches gave
`probe.tsx:4:13 [PLAN-4] call a resolved helper`. The Battleship multiplayer
orientation expression `ctx.random() < 0.5 ? 1 : 2` gave the same diagnostic.
With `Math.floor(ctx.random() * n)` and literal bounds 6 (Dice, plus one), 52
(Card Piles), 100 (Scrabble) and 0x100000000 (Wordsearch), each gave
`probe.tsx:4:24 [PLAN-4] call a resolved helper`. These probes still fail on the
updated prebuild. Fixed rolls, deals, placements and secrets would change the
behavior.

### Battleship multiplayer

The lobby needs random fleets, profile-based joining, per-user slots and shared
match state. The room must enforce turn ownership, conceal opposing ships and
remove both boards for a viewer without a slot. A parent binding
`Room({ turn: s.turn, seat: s.seat })` with a per-user seat, a shared turn and a
child fire verb failed in three forms (LANG-12–13, LANG-16, LANG-59, LANG-85).
In order, these used a scoped child input, a writable turn and plain inputs with
the bound child verb returned by the parent.

```text
probe.tsx:1:1 [PLAN-61] use an unscoped library input
probe.tsx:10:27 [Type error] Number is not assignable to FieldRef
probe.tsx:1:1 [PLAN-14] unsupported value type Verb(Record({}))
```

Direct native setup of `Writable<Player | undefined>` with a player literal gave
`probe.test.tsx:6:23 [LIFE-78] unsupported or ill-typed pure test expression`.
Passing `undefined` gave
`probe.test.tsx:6:23 [LIFE-78] expected Opaque, received Undefined`. The tests
need live shared references and isolated viewer identity (LIFE-78, LIFE-80).
Letting a caller choose a seat in a shot would bypass that boundary.

### Dice and Card Piles

Dice also gave `probe.tsx:5:14 [PLAN-35] use a constant scalar capture` at
`Number.isFinite(n)` after `Math.floor(e.sides ?? 6)`. Keep integer bounds, d6
fallback, event and button d20 rolls, the nested surprise and the empty then
populated report.

Card Piles needs a full shuffled deal, ordered moves, redeal, totals, empty
prompts and suit colors. A nonempty
`Default<Card[], [{suit:"hearts";rank:"A"}]>`, two empty collections moving the
same card by removal and insertion, and a single collection with a pile field
and `oncf-drop={move(s)}` for a card payload gave these results respectively
(LANG-10–11, LANG-14, LANG-37, LANG-56, LANG-93, LIFE-81). The drag source alone
compiled.

```text
probe.tsx:3:20 [Type error] write a literal default or `[]`
probe.tsx:1:1 [PLAN-50] ambiguous collection for a row type
probe.tsx:1:1 [PLAN-7] invalid executable: Invalid(InvalidEventBinding)
```

### Inductor

Lo-fi needs model generation and response fixtures for scoring, rewrites and
publication (LANG-65–66, EFFECT-19–21, LIFE-83). The following came from
importing the generator, a `Record<string, string>` field, card inputs such as
`publish: Verb<{}>` and the pool's
`releaseThresholdConsensus = exchangeRule(...)` respectively (LANG-111–112 for
verb inputs).

```text
probe.tsx:1:1 [Unresolved type] no authoring export generateObject
probe.tsx:2:48 [Unresolved type] unsupported type Record; write a concrete type
probe.tsx:1:1 [PLAN-14] unsupported value type Verb(Record({}))
probe.tsx:2:42 [Unresolved type] expected a value export
```

Pool requirements include LANG-23–31 and LABEL-46–47. Keep
`AuthoredByCurrentUser`, `WriteAuthorizedBy` for verified `submitContribution`
and confidentiality of the event and stored contribution through nested rules
and seal. Only `releaseConsensus` may release via `TransformedBy` and its input
witness. Preserve pseudonyms, secret jitter, a sealed floor of five, resistance
to later threshold changes, replay and fake-pool checks, publication and
withdrawal. No unprotected substitute was retained.

### Scrabble

The dictionary call `dataFile("words.txt")` gave
`probe.tsx:1:1 [Unresolved type] no authoring export dataFile` (LANG-6,
LANG-108). Keep the full dictionary and shuffled bag, profile joins and
duplicate guards, shared board and bag, per-user rack, placements and name,
session messages, drag delivery, move conflicts, word validation and bonuses
(LANG-12–13, LANG-34, LANG-56, LANG-78).

### Wordsearch

The original generator's `Math.imul(s.seed ^ (s.seed >>> 15), s.seed | 1)` gave
`probe.tsx:4:9 [Unresolved type] unsupported member imul for Binding`. LANG-6
and LANG-67 need a ruling on this operation. Preserve the seeded arrangement,
reshuffle, long-list fixture, PDF and answer overlays.

For Play, mapping nested placements to JSX gave
`probe.tsx:1:1 [PLAN-61] expected a list pipeline`. Initializing
`Default<Tile[], []>` with the first tile gave `probe.test.tsx:1:1 setup` and
`invalid value {"index":0.0,"letter":"A"} for TypeId(3)`. A temporary publisher
loaded the real seed-1 puzzle. Alice found apple (61 to 29), Bob started at zero
and found kiwi (27 to 24), and Alice's finds stayed separate. Anchors and
feedback were per session.

The dynamic out-of-bounds error gave
`play.tsx:66:67 [PLAN-61] throw an Error with a literal message`. A literal and
`.refused("handler")` passed but did not verify the required
`WordSearchPlay: no cell 64 in a 8×8 grid` diagnostic. The publisher also
changed the input contract. Both experiments were removed (LANG-40, LANG-53,
LIFE-79, LIFE-83).

### All six iframe folders

Each reduced `cf-iframe` used literal source and script, read-only input, shared
state and per-user output (per-session for Signal Atlas). Ring Loops also bound
jam presence and Signal Atlas included a personal database slot. All six
rejected `$context={{ input: s.input, state: s.state, output: s.output }}` with
their respective extra bindings. The next probes renamed the attribute, omitted
it, and tried importing the guest assets.

```text
probe.tsx:6:5 [Type error] invalid attribute $context
probe.tsx:6:5 [Type error] invalid attribute context
probe.tsx:6:5 [Type error] invalid attribute resourceKinds
probe.tsx:1:1 [Unresolved type] no authoring export dataFile
```

A bare Firebreak frame compiled. The guests require actual context binding,
resource kinds, integrity, network isolation, read-only input, scoped writes and
testable guest properties (LANG-52, LANG-55, LANG-109, CLIENT-74–78,
T-CLIENT-16, LIFE-81, LIFE-83). Signal Atlas also gave
`probe.tsx:1:1 [Unresolved type] no authoring export sqliteDatabase` for its
per-user personal atlas. Ring Loops returning `{ tempoBpm: s.tempo }` from a
verb gave `probe.tsx:5:3 [Type error] Record is not assignable to Unit`
(LANG-42, LIFE-79). Keep result checks, bounded authors, shared tempo, private
volume, note replacement, deletion and clearing. Use absence for deleted entries
and optional selections (LANG-96–98).

## Verification scope

The supplied debug binaries ran the native tests and checked plans. To avoid a
Rust build, a temporary local launcher forwarded only the row task's exact
`cargo run --quiet --locked -p commonfabric-core-compiler --bin commonfabric-compiler --`
invocation to the prebuilt compiler with the original arguments. The launcher
was removed. The check verified 16 entries and 30 plans, including both showcase
entries and their three plans.

A separate plain JavaScript probe played through the view buttons to victory and
Play Again, checking screen changes, board sizes, markers and colors. Browser
delivery and worker-isolated parity remain unverified (LIFE-39–44, T-LIFE-9,
T-LANG-16).
