# Testing a compiled row pattern

A pattern test describes what each principal does and what that principal
can observe. The Rust compiler checks the file and produces a test plan.
`cf test` runs the plan in its own process, without a server, socket,
browser, or JavaScript engine. The plan stays local. Only the pattern and
its imports enter the test space.

## Run a test

Build [cf](cf.md) and put it on your path. From the repository root
you can try the [tasting fixture](../../runtime/core/compiler/tests/fixtures/pattern-test/).

```sh
(cd runtime/core && cargo build --locked --bin cf)
export PATH="$PWD/runtime/core/target/debug:$PATH"
cd runtime/core/compiler/tests/fixtures/pattern-test
cf test main.test.ts
cf test --seed 42 --json --store-dir ./stores main.test.ts
```

Pass one or more files, for example `cf test add.test.ts vote.test.tsx`.
A directory selects `.test.ts` and `.test.tsx` files recursively in path
order, skipping symbolic links. A directory with no test files fails compilation.
The command compiles every file before it starts any test. A misspelled
verb or an event of the wrong type stops the run with a file, line, and
column. After compilation, a failure stops that test at its first failing
step. The remaining tests still run.

Use `cf test --root DIR PATH...` to allow imports across sibling
directories. For example, `cf test --root . suite/` selects tests under
`suite/` and lets them import a pattern from `../shared/` relative to
the test file. The root bounds each selected file and its local imports,
including the targets of symbolic links. Only reachable modules are loaded.

## Write a test

Put a `.test.ts` or `.test.tsx` file beside the pattern. Import the pattern
from a relative path and the test functions from
`@commonfabric/pattern-language/test`. Keep local imports under the test
directory or select a common root with `--root`. Export one constant per
test. Inside the callback, declare
principals and applied patterns with `const`, bind the pattern's inputs,
and return the steps in order.

Leave the test constant, test callback, principals, applied patterns and
callback parameters unannotated. The compiler infers their types from the
step and the pattern's exports. A pure callback can declare a result of
`string`, `number` or `boolean`. Both the returned expression and the use
of that result must match. Omit other result annotations.

In an event or expectation, you can write `as const` on a string, number
or boolean literal, or on an array or record made of those literals.
A minus sign may precede a number, as in `-1 as const`.
For example, `{ flavor: "fig" as const }` still has to match the verb's
event type. Leave reads and computed values unasserted. Other type
assertions are unsupported.

Save this example as `vote.test.ts` beside the tasting fixture's `main.tsx`.

```ts
// Shown at module scope.
import { button, field, test, wait } from "@commonfabric/pattern-language/test";
import Tasting from "./main.tsx";

export const vote = test("a writer votes for the first flavor", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const poll = Tasting({ title: "Donuts" });
  return [
    ada.fills(field("New flavor"), "plum"),
    ada.presses(button("Add flavor")),
    ben.lacks(button("Add flavor")),
    ben.sends(poll.vote, ({ read }) => ({ flavor: read(poll.flavors)[0] })),
    ben.sends(poll.vote, { flavor: "fig" }).refused("handler"),
    ada.sees(poll.tally, [{ name: "plum", votes: 1 }]),
    wait({ hours: 25 }),
    ben.sends(poll.close, {}).refused("policy"),
  ];
});
```

A test draws the view of the pattern, but not the patterns that the view applies
as elements, such as `<Card />`. It cannot press a control inside such a part.
`lacks`, a `count` of zero and an empty `all` fail if a part of the page can show
a control with this role and name, also if it does so only under a condition.
The message names the part. This covers names that are fixed in the source. If
the part computes the name, `lacks` passes. It also passes if the page selects
the part from a value, as in `<Shown />` with a stored pattern reference, because
the test does not look into such a part. A `count` above zero leaves out the
controls in parts. If a step does not find a control and no part has one with
this fixed name, the message lists all parts that can have it. Test the control
in a test of the part itself.

Each test has its own space and generated keys. Declare the founding
`t.owner(name)` first. Add principals with `t.writer(name)`, `t.reader(name)`,
`t.sender(name)`, or `t.stranger(name)`. A stranger has no membership.
The runner grants roles and signs reviewed actions with the test keys.
It uses the core's admission, handler, commit, and labeled read paths.

- `ben.sends(verb, event)` expects a commit. Append `.returns(undefined)`
  to check a unit result or `.refused("policy")` to require that refusal
  class. A handler that gives a new instance a value for a field that needs a
  press or names another writer is refused with `policy`, so
  `ben.sends(board.addCard, { title: "Ideas" }).refused("policy")` tests that.
  If a step fails for this reason, the report names the field and what the value
  lacks. The start values of `const card = Card({ title: "Ideas" })` in a test
  follow the same rule, because no handler runs there. Leave such a field out
  and let a step write it, with `ben.presses(button("Save"))` or
  `ben.reviews(...)` if it needs a press. A callback that destructures `read` can obtain a current value or
  row reference through the acting principal's exports. For an `InstanceRef`
  event field, pass a pattern applied in this test, as in
  `ben.sends(loom.addPanel, { label: "Ideas", piece: note })` with
  `const note = Note({ title: "Ideas" })`. The runner checks the provider's
  exports and the actor's read access for each instance, including those
  inside record and array literals.
  An event has the label that the server gives it. What a page sends with
  `fills` or `presses` names the person as its author and limits no reader, also
  where the page took the value from a private field. What `sends` calls names
  nobody, as a call from the command line. What an action shows for review keeps
  its labels. The `PerSession` fields that a handler reads differ from the server.
  There, a press sends the page's values of these fields along, and they name
  the person too. In a test, they keep the label that they were stored with.
- `ada.sees(view, expected)` checks the fields you state. A list compares
  every row in order. State `undefined` for an absent field and `null` for a
  field that holds `null`. Import `including` to require a subset in any order.
  Use a predicate such as `rows => rows.every(row => row.votes > 0)` for a
  condition. A query takes `ada.sees(query, expected).given(parameters)`.
- `fills`, `presses`, and `lacks` select controls by role and accessible name
  in the principal's rendered template. Use `field(name)`, `button(name)`, or
  `control(role, name)`. With several instances, pass the instance last, as in
  `button("Add flavor", poll)`. The runner evaluates bindings. Filling a
  `cf-input` or `cf-textarea` sends its `oncf-input` event and then its
  `onInput` event, if it binds both. Pressing an enabled paired control signs
  the event for its template, action, row and projected disclosures. Use
  `ada.reviews(button("Reserve"), "Reserve", "Bakery", ["Bakery"])` to assert
  the exact declaration before signing. A control bound to the same handler
  without an action and a direct `sends` supply no evidence. Layout, focus,
  and host element behavior are outside the test. After the last step, the
  runner renders the view of each instance that the test created, for each
  session that can read it. The test fails if a computed `style` holds a
  declaration that no style can hold. When a template maps an array field to
  controls, the runner reads the array for the acting principal at each step.
  Each occurrence keeps its own event arguments, even for repeated values. An
  empty array requires the same read access as a populated one. Controls in
  nested list projections need separate support.
- `wait(500)` advances the fixed clock by 500 milliseconds. A duration
  record can combine `ms`, `seconds`, `minutes`, `hours`, and `days`.
  Only a wait step advances time.
- `mock(sink, reply)` queues one reply for a request that the pattern sends
  to a sink, such as `mock("http", { ok: "# Index" })` or
  `mock("model", { error: "Timeout" })`. A request gets its reply at the next
  `wait`. Replies to one sink are given in the order you state them.

For the four-argument `reviews(button(...), ...)` assertion, import
`controlTest` from `@commonfabric/pattern-language/test` and use it to
declare the test. Reference
[rendered-controls.d.ts](../../runtime/core/compiler/rendered-controls.d.ts)
relative to your test file as in the
[Authorized Save test](../../patterns/examples/cfc-authorized-save/main.test.tsx).
This assertion selects a button on the singleton row. Use `presses` for
buttons in mapped rows. With `test`, `reviews` takes a verb and event
before the three contract arguments.

Set `aria-label` directly on `<input>`, `<textarea>`, `<cf-input>`,
`<cf-textarea>`, `<cf-principal-input>`, or `<cf-message-input>` for
`field(name)` and on `<select>` for `control("combobox", name)`. Without it,
the runner uses child text, so a wrapping `<label>` or `placeholder` alone
leaves an input's accessible name empty.

### Choose the view to observe

A selector searches one instance. It can find a control in a list row
rendered by that instance. It stops at an embedded pattern or guest frame.
To check a child on its own, pass its instance to the selector. To check
that the parent supplied the right inputs and displayed the child's result,
exercise the composed view in a browser.

For a live presence test, have each publisher open the view that reads the
room. In the [status example](../../patterns/examples/presence-status/main.test.tsx),
pressing Available both opens Ada's view and sets her status. A direct
`sends` alone does not open the view. If a test uses the exported verb,
also have the publisher observe a control in that view. Then have another
session check the visible entries and what remains when one session clears
its status.

### Test events that a rule sends

`cf test` runs the `once` and `agent` calls of a pattern. A test sends what
a person sends and checks what follows. It does not send the event of a
`once` call itself.

In this pattern, each order is packed by a `once` call and then described by
an agent run:

```ts
// Shown at module scope.
import {
  agent,
  type Default,
  handler,
  once,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type State = {
  orders: Default<{ flavor: string }[], []>;
  packed: Default<{ flavor: string }[], []>;
};

const order = handler<{ flavor: string }, State>(({ flavor }, state) => {
  state.orders.push({ flavor });
});
const pack = handler<{ flavor: string }, State>(({ flavor }, state) => {
  state.packed.push({ flavor });
});

export default pattern((state: PatternState<State>) => {
  const packOrder = pack(state);
  return {
    order: order(state),
    packOrder,
    packed: state.packed,
    sent: state.orders.map((item) => once(packOrder, { flavor: item.flavor })),
    cards: state.packed.map((item) =>
      agent<{ text: string }>({ prompt: ["Describe", item.flavor] })
    ),
  };
});
```

Its test sends one event and supplies the agent's answer:

```text
mock("harness", { ok: '{"text":"Sweet and dark"}' }),
ada.sends(shop.order, { flavor: "plum" }),
ada.sees(shop.packed, [{ flavor: "plum" }]),
ada.sees(shop.cards, [{ pending: true }]),
wait(1),
ada.sees(shop.cards, [{ pending: false, result: { text: "Sweet and dark" } }]),
```

- A `once` call runs right after the commit that gives its event a value, and
  before the next step. It runs as the creator of the instance, who is the
  first owner that the test names. A call in the user scope runs as each person
  for themselves: after a step of that person, or when that person first reads
  its value or a view that shows it. A step of another person does not start
  it, and no call runs as a person who may not write.
- An `agent` call stays pending until a `wait`. The reply is the result as
  JSON, under the sink name `harness`. With no reply queued, the call stays
  pending, as it does in a space that no harness serves. Runs that one step
  starts for the rows of a list get their replies in row order. There is one run
  for a call, for the person whose step started it, and any person in the test
  who may write can start it. What the step of somebody else makes due starts
  after the next step of a person who may write. With `agent<PerUser<Result>>`
  each of them has a run. A test cannot show the label that a run's own reading
  would add to its result, or that a deployment refuses to send a labeled prompt
  to its harness.
- A refused event reads as `error` in the call's value and is not sent again.
  If the refusal depends on something that a person may not read, that person
  may not read the error either. If a later step of the test fails, its
  report names the refusal.
- A call sends at most 64 events in a second, counted separately for each
  label that its events have. The others are sent when a `wait` reaches the
  next second. A call that keeps causing itself stops after 32 events with the
  error `budget`.
- A step fails if its handler commits but a call that follows cannot be
  evaluated, for example because it reads too many rows, or if the handler of
  a call's event stops with a fault. It also fails if the calls send more than
  a fixed number of events within the step.

## Reproduce a failure

The command prints the seed and a pass or failure for each test. Change
`votes: 1` to `votes: 2` in the example and run `cf test vote.test.ts`.
The report includes the step's source and location, the received rows,
and the differing field.

```text
[0].votes: stated 2, read 1
```

A failed predicate shows its source and input. A failed send reports the
outcome, including the refusal class or the cause of a fault.

- `--seed N` accepts an unsigned 64-bit integer and defaults to `0`.
  Repeating the same test file with the same seed reproduces the keys and
  batch log. Keep the test order fixed because each test's index contributes
  to its seed.
- `--store-dir DIR` keeps each test's SQLite store in its own subdirectory
  and prints the path to `space.sqlite`. Open that path in the inspector.
  Keep adjacent files together. By default the runner removes its temporary
  store when the test finishes.
- `--json` prints one report with `seed`, `kind`, `tests`, and `diagnostics`.
  Each test includes `name`, `passed`, `store`, and `failure`. A failure
  includes `file`, `line`, `column`, `step`, and `detail`.

The command exits with `0` when all tests pass, `1` on test failure, or
`2` for a compile or usage error. Argument errors go to stderr.
