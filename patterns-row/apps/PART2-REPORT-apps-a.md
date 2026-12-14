# Apps batch A · Wave 71c

**One of eight interactive apps passes. Seven remain blocked.**
[Project List](project-list/main.tsx) passes three native cases. The independent
[Calendar editor](calendar/event-detail.tsx) passes three more. Calendar's main
entry remains blocked.

Across the full batch, **1 of 15 whole apps passes and 14 remain blocked**.
[Project List](project-list/PARITY.md) covers 12 original assertion steps and
[Event Detail](calendar/PARITY.md) covers 11. Together these cover 2 of 32
original test files and 23 of 400 assertion steps. The other 30 files and 377
steps remain open. Counts include repeated `{ assertion: … }` steps and exclude
actions, presses and renders. No original test is dropped.

## Interactive apps

All eight reduced tests pass at seed 0 with the supplied `cf-row test` on base
`7ce9ba6705`. Each adds a row through a verb, checks the projected text, presses
the named button and checks the resulting selection or removal. The
[runner](../../runtime/core/workloads/src/pattern_test/controls.rs) traverses
the mapped rows (LANG-53, LANG-56, LANG-93, LIFE-81). The table counts original
files and assertion steps covered by retained tests only.

| App                               | Passing control probe          | Files |  Steps | Whole app or remaining blocker       |
| --------------------------------- | ------------------------------ | ----: | -----: | ------------------------------------ |
| [Activity Log](#activity-log)     | `bob`                          |   0/1 |    0/7 | PLAN-61 · mentioned piece reference  |
| [Bookmarks](#bookmarks)           | `Remove https://gamma.example` |   0/1 |    0/9 | LANG-55 · unregistered link preview  |
| [Budget Tracker](#budget-tracker) | `Remove Tea`                   |   0/3 |   0/28 | PLAN-50 · confidential notes         |
| [Calendar](#calendar)             | `Remove Standup`               |   1/2 |  11/40 | PLAN-61 · event instance creation    |
| [Contacts](#contacts)             | `Delete Ada`                   |   0/2 |   0/23 | LANG-10 · contact reference at setup |
| [Cozy Poll](#cozy-poll)           | `Remove Pho`                   |   0/5 |   0/51 | LIFE-78 · rendered vote chip styles  |
| [Habit Tracker](#habit-tracker)   | `Delete Read`                  |   0/1 |   0/36 | LANG-116 · streak helper             |
| [Project List](#project-list)     | `Remove Second`                |   1/1 |  12/12 | Pass                                 |
| Total                             | 8/8                            |  2/16 | 23/206 | 1/8                                  |

The
[readiness rules](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md#rewritten-patterns)
require verb sends and rendered gestures. The
[language contract](../../docs/specs/compiled-row-runtime/02-pattern-language.md#the-language-survey)
requires access and visibility parity. The seven other apps in the full batch
retain their Wave 70c findings. Locations refer to isolated probes run with
`cf-row test --json main.test.tsx`. Exit 2 means compilation stopped and exit 1
means setup or execution failed. All temporary probes are removed. Original test
names omit the `.test.tsx` suffix. Numbers in parentheses count original
assertion steps.

## Shared requirements

### Handler randomness and dates

- **Randomness.** Activity Log, Cozy Poll and Reward Spinner each failed on
  `s.roll = ctx.random()` in a handler with
  `main.tsx:7:12 [PLAN-4] call a resolved helper` (exit 2). LANG-33 requires
  runtime-supplied, replayable draws. The first two use randomness for IDs.
  Reward Spinner needs it for both prize selection and the reel.
- **Dates.** The date probes give
  `[Unresolved type] unsupported constructor Date` (exit 2) for a numeric
  `s.ms`. These diagnostics concern specific methods. UTC ISO conversion is a
  separate operation. LANG-47, the
  [Dates row](../../docs/specs/compiled-row-runtime/02-pattern-language.md#the-standard-library)
  and
  [VIEW-33](../../docs/specs/compiled-row-runtime/07-queries-views-and-rules.md)
  distinguish UTC from a viewer's day and locale. No UTC substitution was made.

### External effects

`fetchJson` and `generateObject` are absent from the native authoring exports.
Each import below failed at `main.tsx:1:1` with exit 2. The original fixture
exports also fail independently on a minimal working pattern.
`export const fetchMocks = []` gives
`main.test.tsx:3:27 [LIFE-78] expected a call`. For `llmMocks` it is
`main.test.tsx:3:25 [LIFE-78] expected a call`. The
[test API](../../base/pattern-language/src/test.ts) has no response-fixture step
(LIFE-83). LANG-65–66 and
[EFFECT-19–21](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md)
require the actual request and result path.

## App findings

### Activity Log

[activity-log](../../patterns/apps/activity-log/activity-log.test.tsx) (7). The
last 20 events use `new Date(s.ms).toLocaleString()`, which gives
`main.tsx:6:10 [Unresolved type] unsupported constructor Date` (LANG-47,
VIEW-33). Logging a referenced piece with `s.mentioned.push(e.pieceRef)` after
checking for absence also fails with
`main.tsx:1:1 [PLAN-61] append a row literal` (LANG-10, LANG-37). Copying the
piece would break its identity. The favorite, wish, two distinct events, mention
chip, filter and clear sequence remains open.

### Bookmarks

[bookmarks](../../patterns/apps/bookmarks/bookmarks.test.tsx) (9).
`<cf-link-preview url={item.url} />` gives
`main.tsx:19:12 [Type error] unregistered component` (LANG-52, LANG-55). The
test counts those previews and checks their URLs after blank and trimmed adds
and each search. The removal must address the filtered card by identity.

### Budget Tracker

[confidential](../../patterns/apps/budget-tracker/confidential.test.tsx) (3),
[expense-form](../../patterns/apps/budget-tracker/expense-form.test.tsx) (19),
[main](../../patterns/apps/budget-tracker/main.test.tsx) (6). The original
`description: Confidential<string, readonly ["expense-note"]>` gives
`main.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#default.expenses.description`.
LANG-23 requires a structured atom and LANG-27 requires exact resolution. An
equivalent policy is needed before this can ship. The other expense fields must
still aggregate independently. The form needs held budget references, draft
validation and row removal. The dashboard checks both totals and status
backgrounds, which LIFE-81 excludes from observation.

### Calendar

[calendar](../../patterns/apps/calendar/calendar.test.tsx) (29) is blocked.
[event-detail](../../patterns/apps/calendar/event-detail.test.tsx) (11) passes
independently. See the [parity map](calendar/PARITY.md).

- Creating a member with
  `s.events.push(EventDetail({title,date:e.date,time:e.time}))` on
  `Members<EventPiece>` gives `main.tsx:1:1 [PLAN-61] append a row literal`.
  Binding the editor to a local variable before pushing it gives
  `main.tsx:1:1 [PLAN-61] apply the pattern in a derived value`. Using
  `Default<EventPiece[], []>` gives
  `main.tsx:10:17 [Type error] InstanceRef is not assignable to Row`. LANG-37,
  LANG-41 and LANG-62 require retaining an editable instance.
- With membership supplied as input instead, the original notes update
  `owner.sends(app.events[0].setNotes, {notes:"Discuss Q2 roadmap"})` gives
  `main.test.tsx:7:13 [LIFE-78] expected an instance export` (LANG-111,
  LIFE-79). Sending to an independent editor does not test this path.
- Grouping needs the dated headers, shading and middle-row removal. The UTC
  weekday probe uses
  `new Date(s.ms).toLocaleDateString("en-US", {timeZone:"UTC",weekday:"short",month:"short",day:"numeric"})`.
  Even with equivalent UTC formatting the member creation and verb failures
  remain.

### Cheeseboard

[cheeseboard](../../patterns/apps/cheeseboard/cheeseboard.test.tsx) (3).
`[Unresolved type] no authoring export fetchJson` blocks the web-read POST. The
canned CRLF page must pass through the request, parser and view to produce
exactly three dated pizzas, omitting salads, empty descriptions and invalid
dates. See external effects and LANG-21.

### Codenames Helper

[codenames-helper](../../patterns/apps/codenames-helper/codenames-helper.test.tsx)
(40). `[Unresolved type] no authoring export generateObject` blocks photo
interpretation and team-specific clues. The board checks, failed readings,
target filtering, reveal and undo, and filesystem projection belong to the same
test. Model data needs the integrity and decoding rules of EFFECT-40–41.

### Contacts

[contact-book](../../patterns/apps/contacts/contact-book.test.tsx) (18) and
[contact-detail](../../patterns/apps/contacts/contact-detail.test.tsx) (5). The
book needs both relationship pickers, self-link refusal and card deletion after
search. The editor needs a live contact reference (LANG-10, LANG-36). Supplying
the original contact as an interface row at creation failed at
`main.test.tsx:1:1 setup` with exit 1.

```text
invalid value {"company":"Widgets Inc","createdAt":0.0,"email":"conrad@testmail.io","name":"Conrad Common","notes":"Met at the widget fair","phone":"555-0100","tags":[]} for TypeId(6)
```

The separate `owner.sees(field("Phone").value, "555-0100")` probe gives
`main.test.tsx:7:12 [LIFE-78] expected an instance export`. The original checks
the rendered phone binding itself. Reading only the exported contact would miss
a broken binding (LIFE-79, LIFE-81, LIFE-83).

### Cozy Poll

[guest-view](../../patterns/apps/cozy-poll/guest-view.test.tsx) (7),
[host-controls](../../patterns/apps/cozy-poll/host-controls.test.tsx) (9),
[main](../../patterns/apps/cozy-poll/main.test.tsx) (14),
[multi-user](../../patterns/apps/cozy-poll/multi-user.test.tsx) (10),
[view](../../patterns/apps/cozy-poll/view.test.tsx) (11). The expression
`owner.sees(button("Love it").style,"opacity: 0.4;")` gives
`main.test.tsx:9:16 [LIFE-78] expected an instance export`. LIFE-81 explicitly
excludes styles. The original test distinguishes Pho's dimmed chips from Ramen's
unchanged chips. Preserve the profile picker, first joiner's host role, per-user
membership, guest control absence, host checks in handlers, joined-only
takeover, confirmations and vote visibility across users (LANG-12, LANG-30,
LANG-113–115, LIFE-41). Reading `s.profile[UI]` from a
`Wish<{name:string},"home","profile">` gives
`main.tsx:6:31 [Type error] Binding is not assignable to Number`. A wished name
alone cannot provide the original create and pick controls.

### Habit Tracker

[habit-tracker](../../patterns/apps/habit-tracker/habit-tracker.test.tsx) (36).
Reading `control("cell","14").style.backgroundColor` gives
`main.test.tsx:9:16 [LIFE-78] expected an instance export`. The authoring type
also gives `TS2339 [ERROR]: Property 'style' does not exist on type 'Control'.`
The test checks colors in the seven-day strip and that an existing log reference
survives a toggle and drives removal (LANG-36–37, LIFE-81). A module helper
counting consecutive completions with a local counter and a bounded 365-day loop
over UTC dates gives `main.tsx:15:16 [Type error] write in a derived value` when
called from the output, including with readonly logs (LANG-45–46, LANG-116). The
loop allows an incomplete today and stops at the first earlier gap.

### Project List

[main](../../patterns/apps/project-list/main.test.tsx) (12) passes through the
[holder](project-list/holder.test.tsx) and
[checklist](project-list/main.test.tsx) cases. The
[parity map](project-list/PARITY.md) covers all 12 steps. A reference saved
before either toggle still matches the row, reads its current completion and
removes that row. All three add buttons and removal through a mapped control
pass. Runtime row identity replaces the random text key (LANG-3, LANG-10,
LANG-36–37, LANG-93).

### Reward Spinner

[reward-spinner](../../patterns/apps/reward-spinner/reward-spinner.test.tsx)
(18). The seeded draw fails even without the weight calculation.
`new Date(s.ms).getHours()` is needed for local history. The reel and spin lock
are session-specific while history is shared. A fresh session must spin
immediately on the same history. Preserve the weighted boundary rolls, future
timestamps, rendered payout classes and landing prize (LANG-12, LANG-33,
VIEW-33, LIFE-81).

### Shopping List

[shopping-list](../../patterns/apps/shopping-list/shopping-list.test.tsx) (28),
[shopping-list-aisles](../../patterns/apps/shopping-list/shopping-list-aisles.test.tsx)
(5),
[shopping-list-store](../../patterns/apps/shopping-list/shopping-list-store.test.tsx)
(2),
[shopping-list-view](../../patterns/apps/shopping-list/shopping-list-view.test.tsx)
(3). `[Unresolved type] no authoring export generateObject` blocks aisle
classification. The tests inject model failures for the Other fallback, correct
Tea using a connected layout, check held references, add and remove through the
view and open a fresh My Store without changing the list. A fixed aisle would
omit the failure and recovery path (EFFECT-20, EFFECT-41).

### Star Chart

[star-chart](../../patterns/apps/star-chart/star-chart.test.tsx) (25) and
[star-chart-clock](../../patterns/apps/star-chart/star-chart-clock.test.tsx)
(3). `new Date(s.ms).getFullYear()` is part of determining the viewer's local
day from the five-minute clock. The test requires that day before and after
pinning a different date. The local day also drives streaks, forgiveness,
correction buttons and milestone history (LANG-47, VIEW-33, LIFE-42).

### Weekly Calendar

[event](../../patterns/apps/weekly-calendar/event.test.tsx) (21),
[weekly-calendar](../../patterns/apps/weekly-calendar/weekly-calendar.test.tsx)
(4),
[create](../../patterns/apps/weekly-calendar/weekly-calendar.create.test.tsx)
(7), [drop](../../patterns/apps/weekly-calendar/weekly-calendar.drop.test.tsx)
(8), [edit](../../patterns/apps/weekly-calendar/weekly-calendar.edit.test.tsx)
(5),
[navigate](../../patterns/apps/weekly-calendar/weekly-calendar.navigate.test.tsx)
(11).

- The week boundary uses
  `new Date(s.ms).toLocaleDateString("en-CA", {timeZone:"America/Los_Angeles"})`.
  Preserve the Pacific date, registry updates, prompt state, day and week
  navigation and event geometry.
- A `cf-drop-zone` with `oncf-drop` compiled. Activating it through
  `owner.presses(control("region", "Tuesday"))` gave
  `main.test.tsx:7:11 no activation binding` (exit 1). Moving and resizing
  require source, pointer, rectangle and drag type. A missing pointer and the
  following click have independent expectations.
- A native title input gives
  `main.tsx:9:50 [Type error] invalid attribute onKeyDown`. The original
  component's key binding compiled, but `owner.fills(field("Title"), "Standup")`
  gave `main.test.tsx:7:11 control not found; received []`. LIFE-81 and LIFE-83
  have no key, blur or drop step. Text entry alone cannot check Enter versus
  other keys or blur (LANG-56).

### Work Snapshot

[main](../../patterns/apps/work-snapshot/main.test.tsx) (11). Returning
`{workstreamCount:e.snapshot.workstreams.length,generatedAt:e.snapshot.generatedAt}`
from the publish handler gives
`main.tsx:8:3 [Type error] Record is not assignable to Unit`. The committed
result is part of the contract (CALL-5, CALL-11, PLAN-51). An independent
malformed-input probe fails before a refusal can be checked with
`main.test.tsx:7:58 [LIFE-78] expected Array(Record({"id": String})), received Literal("none")`.
The original requires exactly 15 runtime errors, preservation of pins and
renames across replacement and orphaning, and unsafe legacy links rendered as
plain text (LANG-40, LIFE-79, LIFE-83).

## Verification scope

All six cases in the three retained test files pass with the prebuilt
`debug/cf-row` at seeds 0 and 42. The 13 entries in
`deno task check-row-patterns` include the calendar editor, the checklist and
its reference holder. A temporary adapter forwards the task's exact `cargo run`
compiler invocation to the prebuilt
`$CARGO_TARGET_DIR/debug/commonfabric-compiler` with all compiler arguments
intact. The task checks types, imports, plans, manifests and existing locks
without rebuilding Rust.
