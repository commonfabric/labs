# Wave 70c · Apps batch A

At `dd40a1f5d8`, **0 of 15 whole apps pass, 15 are blocked**. The independent
[Calendar event editor](calendar/event-detail.tsx) passes all three native cases
in [its sibling test](calendar/event-detail.test.tsx). It covers one of 32
original test files and 11 of 400 original assertion steps. The other 31 files
and 389 steps remain open. Counts include repeated `{ assertion: … }` steps and
exclude actions, presses, and renders. No test is dropped.

The
[readiness rules](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md#rewritten-patterns)
require both verb sends and rendered gestures. The
[language contract](../../docs/specs/compiled-row-runtime/02-pattern-language.md#the-language-survey)
requires access and visibility parity. An earlier successful send cannot replace
a failed press. All failing probes were removed.

## How to reproduce the shared failures

Locations below refer to reduced, independent inputs to the Wave 69b prebuilt
`cf-row test --json main.test.tsx` at seed 0. Exit 2 means compilation stopped
before the test ran. Exit 1 means the plan compiled and a test step failed.
These probes isolate mandatory operations. They are not complete test ports.
Original test names below omit the `.test.tsx` suffix. Numbers in parentheses
count original assertion steps.

### Controls in lists

Eight probes failed with exit 1 and the exact message
`nested view needs a separate projection`. Each test first added a row and
checked the projected text. The failing step was `owner.presses(button(...))`.
The [runner](../../runtime/core/workloads/src/pattern_test/controls.rs#L59)
walks the entire active template before matching controls. A separate press of a
top-level `+ Label` beside an empty list failed the same way. See LANG-53,
LANG-56, LANG-93, LIFE-40 and LIFE-81.

| App            | Button in probe                | Location in main.test.tsx |
| -------------- | ------------------------------ | ------------------------- |
| activity-log   | `bob`                          | 7:80                      |
| bookmarks      | `Remove https://gamma.example` | 7:114                     |
| budget-tracker | `Remove Tea`                   | 7:86                      |
| calendar       | `Remove Standup`               | 7:88                      |
| contacts       | `Delete Ada`                   | 7:79                      |
| cozy-poll      | `Remove Pho`                   | 7:80                      |
| habit-tracker  | `Delete Read`                  | 7:81                      |
| project-list   | `Remove Second`                | 7:86                      |

The following pair reproduces the Project List failure. The other probes vary
the row field and action. The list is populated through a handler, so the test
reaches the control without supplying a row reference at setup.

`main.tsx`

```tsx
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Row {
  title: string;
}
type State = { items: Default<Row[], []> };
const add = handler<{ title: string }, State>((e, s) => {
  s.items.push({ title: e.title });
});
const remove = handler<{ item: Row }, State>(({ item }, s) => {
  s.items.remove(item);
});

export default pattern((s: PatternState<State>) => {
  const drop = remove(s);
  return {
    add: add(s),
    labels: s.items.map((r) => r.title),
    [UI]: (
      <section>
        {s.items.map((item) => (
          <button
            type="button"
            onClick={() => drop({ item })}
          >
            Remove {item.title}
          </button>
        ))}
      </section>
    ),
  };
});
```

`main.test.tsx`

```ts
import { button, test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";

export const removal = test("removes the addressed project", (t) => {
  const owner = t.owner("Ada");
  const app = App({});
  return [
    owner.sends(app.add, { title: "Second" }),
    owner.sees(app.labels, ["Second"]),
    owner.presses(button("Remove Second")),
    owner.sees(app.labels, []),
  ];
});
```

### Handler randomness and dates

- **Randomness.** Activity Log, Cozy Poll, Project List and Reward Spinner each
  failed on `s.roll = ctx.random()` in a handler with
  `main.tsx:7:12 [PLAN-4] call a resolved helper` (exit 2). LANG-33 requires
  runtime-supplied, replayable draws. The first three use randomness for IDs.
  Reward Spinner needs it for both prize selection and the reel.
- **Dates.** Each date expression listed below failed with
  `main.tsx:7:10 [Unresolved type] unsupported constructor Date` (exit 2) for a
  numeric `s.ms`. These diagnostics concern specific methods. UTC ISO conversion
  is a separate operation. LANG-47, the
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
agent filter needs the list control above. The last 20 events use
`new Date(s.ms).toLocaleString()`. Logging a referenced piece with
`s.mentioned.push(e.pieceRef)` after checking for absence also fails with
`main.tsx:1:1 [PLAN-61] append a row literal` (LANG-10, LANG-37). Copying the
piece would break its identity. The favorite, wish, two distinct events, mention
chip, filter and clear sequence remains open.

### Bookmarks

[bookmarks](../../patterns/apps/bookmarks/bookmarks.test.tsx) (9).
`<cf-link-preview url={b.url} />` gives
`main.tsx:9:36 [Type error] unregistered component` (LANG-52, LANG-55). The test
counts those previews and checks their URLs after blank and trimmed adds and
each search. It also removes a filtered card by identity, which requires list
activation.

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
  LANG-37, LANG-41 and LANG-62 require retaining an editable instance.
- With membership supplied as input instead, the original notes update
  `owner.sends(cal.events[0].setNotes, {notes:"Discuss Q2 roadmap"})` gives
  `calendar.test.tsx:7:17 [LIFE-78] expected an instance export` (LANG-111,
  LIFE-79). Sending to an independent editor does not test this path.
- Grouping needs the dated headers, shading and middle-row removal. The UTC
  weekday probe uses
  `new Date(s.ms).toLocaleDateString("en-US", {timeZone:"UTC",weekday:"short",month:"short",day:"numeric"})`.
  Even with equivalent UTC formatting the member and list failures remain.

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
`main.test.tsx:7:22 [LIFE-78] expected an instance export`. The original checks
the rendered phone binding itself. Reading only the exported contact would miss
a broken binding (LIFE-79, LIFE-81, LIFE-83).

### Cozy Poll

[guest-view](../../patterns/apps/cozy-poll/guest-view.test.tsx) (7),
[host-controls](../../patterns/apps/cozy-poll/host-controls.test.tsx) (9),
[main](../../patterns/apps/cozy-poll/main.test.tsx) (14),
[multi-user](../../patterns/apps/cozy-poll/multi-user.test.tsx) (10),
[view](../../patterns/apps/cozy-poll/view.test.tsx) (11). The vote and remove
controls require list traversal. Reading `button("Okay with it").style` gives
`main.test.tsx:7:22 [LIFE-78] expected an instance export`. LIFE-81 explicitly
excludes styles. The test distinguishes Pho's dimmed chips from Ramen's
unchanged chips. Preserve the profile picker, first joiner's host role, per-user
membership, guest control absence, host checks in handlers, joined-only
takeover, confirmations and vote visibility across users (LANG-12, LANG-30,
LANG-113–115, LIFE-41).

### Habit Tracker

[habit-tracker](../../patterns/apps/habit-tracker/habit-tracker.test.tsx) (36).
Deleting and toggling inside a card require list activation. The test also
checks colors in the seven-day strip and that an existing log reference survives
a toggle and drives removal (LANG-36–37, LIFE-81). A module helper counting
consecutive completions with a local counter and a bounded 365-day loop over UTC
dates gives `main.tsx:17:16 [Type error] write in a derived value` when called
from the output, including with readonly logs (LANG-45–46, LANG-116). The loop
allows an incomplete today and stops at the first earlier gap.

### Project List

[main](../../patterns/apps/project-list/main.test.tsx) (12). Both the row
removal and top-level add failed in list probes. See also the handler randomness
failure. Preserve the out-of-range no-op and a reference stashed before toggling
that still matches, reads the update and locates the row for removal (LANG-10,
LANG-36–37). Reading the first item again after toggling cannot prove that
property.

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

The native editor suite contains 25 `sees` steps plus a policy refusal. The row
check covers 11 entries across the checkout, including this editor. The initial
`CARGO_TARGET_DIR` invocation started compiling Rust in the shared target and
was stopped. For verification a temporary command adapter accepted only the
checker's exact `cargo run` prefix and forwarded all compiler arguments to the
supplied `debug/commonfabric-compiler`. The task still checks types, imports,
plans, manifests and existing locks. The adapter is removed after each run. The
test runner is the supplied `debug/cf-row` invoked directly.
