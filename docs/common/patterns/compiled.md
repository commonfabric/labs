# Write a compiled pattern

A bakery needs a shared count. A writer records a batch, a reader sees the
new total and an ordinary reader cannot add a batch. Start with that scenario
and a new directory under `patterns/examples/`. Choose the [category](../../../patterns/README.md)
for the finished pattern before importing other patterns.

## Write the entry

Put this in `main.tsx`. Keep small types with the entry. For types shared by
several modules, move them into `schemas.ts` and import them with `import type`.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

type State = { count: PerSpace<Default<number, 0>> };

const add = handler<void, State>((_, state) => {
  state.count = state.count + 1;
});

export default pattern((state: PatternState<State>) => ({
  count: state.count,
  add: add(state),
  [TITLE]: "Batches",
  [UI]: (
    <cf-theme>
      <p>Ready: {state.count}</p>
      <button type="button" onClick={add(state)}>Add batch</button>
    </cf-theme>
  ),
}));
```

Keep views and derived values pure. Read fields directly and derive lists
with `.toSorted(compare)`, `.toReversed()`, `.filter()`, `.map()` and `.slice()`.
Sorting stored rows requires a comparator.
`.sort()`, `.reverse()`, `.splice()` and `.push()` change their array. Use them
in a handler or in a function at module scope, on an array that this code made
itself
([Work with local arrays and records](#work-with-local-arrays-and-records)).
A handler changes a list of the state by its name: `s.rows.push(row)` adds a
row, and `s.tags = [...s.tags, tag]` replaces a list of plain values. A function
that adds rows is declared in the handler.

If a function that computes a displayed value throws, that value shows nothing
and the rest of the view stays. Use `isUnavailable` to show something in its
place, as in `{isUnavailable(total) ? "Check the amounts" : total}`. A control
that would send the failed value is refused, and a child that would receive it
is not shown. In a row of a list, such as `<li>{price(order)}</li>`, only that
row's value is missing. An object keeps its other properties when one of them
failed, and an array that holds a failed element, such as `orders.map(price)`,
is unavailable as a whole. A list whose filter, order or number of rows cannot
be computed shows "This list is not available." in its place, and nothing while
it waits for a value that still loads. The rest of the view stays. If the failure
depends on a value that the person may not see, the whole view is unavailable. A
list without rows shows nothing, so a reader can tell the two apart. Use
`isUnavailable` with the value that the filter needs to show your own text. A
statement that only checks something, such as `check(state.total)`, makes the
whole view unavailable. Inside the function of a row, such a statement makes only
that row's values unavailable.

A loop, search or lookup table above a list runs once for the list, however many
rows use its result, and not at all for a list without rows. Work that depends on
the row, such as a `.find()` that compares with the row, runs for each row. The
work above a list also runs for each row if the rows use more than about 60
filtered or sorted lists from above it, or if the pattern is so large that the
compiler stops looking for shared work. The compiler then gives a notice at the
list.

A function, a handler, a row's callback and a page each use at most 64 separate
values from outside them, such as state fields and parameters. The event of a
handler and the row of a callback each count as one of them. The compiler
refuses more at the line of that code. An object counts as one value. For a row,
the results of work above the list, and of its own work that is the same for
every row, do not count, however many there are.

To hide a child, use a conditional such as
`{state.ready ? <p>Ready</p> : null}`. The literal `null`, or `undefined`, can
go on either side. When that side is selected, the child and its controls are absent.

Make changes in synchronous handlers. Type handler and callback parameters
explicitly. Use string literal unions or tagged records for state variants.
Binding `add(state)` supplies the state. Returning that binding as `add` also
exposes a verb to clients. Omit the named export for a control that should
be reachable only through the UI.

**Send an entered value together with a value of the view.** Let the arrow of
the event take one parameter, and pass a field of it to the handler.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  round: Default<number, 1>;
  notes: Default<{ round: number; text: string }[], []>;
}

const add = handler<{ round: number; text: string }, State>((e, s) => {
  s.notes.push({ round: e.round, text: e.text.trim() });
});

export default pattern((s: PatternState<State>) => {
  const pin = add(s);
  return {
    [UI]: (
      <cf-message-input
        buttonText="Pin"
        oncf-send={(e) => pin({ round: s.round, text: e.message })}
      />
    ),
  };
});
```

- The parameter has the fields that a handler bound directly to this event can
  read, and needs no type. An `input`, a `textarea` and a `select` send
  `e.value` with `onInput` and `onChange`, and a checkbox and a radio button send
  `e.checked`. The text components send `e.value` when their text changes or is
  submitted. `cf-message-input` sends `e.message` with `oncf-send`, and
  `cf-file` sends `e.files` with `oncf-files`. The compiler lists the fields if
  you name another one.
- `cf-message-input` empties its field when it sends. If the message is refused,
  the field gets the text back. If the person has typed something else by then,
  the unsent text appears below the field with buttons that add or discard it.
  If the component has left the page by then, the text is lost, so keep the
  component mounted after a send.
  After a long time without a connection the text also comes back when the page
  cannot learn whether the message was stored. Sending it again can then store
  it twice.
- Pass each value unchanged. The compiler refuses `e.message.trim()` in the
  arrow, so compute with the value in the handler.
- `<cf-code-editor>` sends the selected text's place with
  `oncf-selection-change`, in `detail`: the offsets `from` and `to`, the
  `version` of the text they count in, and `hasUnconfirmedBefore`. An arrow can
  pass one of them, as in `(e) => end(s)({ to: e.detail.to })`. Bind a handler
  without an arrow, as in `oncf-selection-change={select(s)}`, if it takes
  `detail` with all four fields.
- An event that sends nothing, such as the submission of a form, takes an arrow
  without a parameter.

**Learn where the person pressed.** `onClick`, `onPointerDown`, `onPointerUp`
and `onPointerMove` on a native element send `e.fractionX` and `e.fractionY`:
the place inside the element that has the handler, from 0 at the left and top
edges to 1 at the right and bottom ones. They are right too when the person
presses a child of the element, and when the element is turned or scaled.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  pins: Default<{ x: number; y: number }[], []>;
}

const add = handler<{ x?: number; y?: number }, State>((e, s) => {
  s.pins.push({ x: e.x ?? 0.5, y: e.y ?? 0.5 });
});

export default pattern((s: PatternState<State>) => {
  const pin = add(s);
  return {
    [UI]: (
      <button
        aria-label="Map. Press where the pin belongs."
        onClick={(e) => pin({ x: e.fractionX, y: e.fractionY })}
      />
    ),
  };
});
```

- A press with the keyboard or by a screen reader has no place, and sends
  neither field. Take them in optional fields of the handler.
- Offer a second way to choose the place, such as two number fields or arrow
  buttons, to people who do not use a pointer.
- In a test, `ada.presses(button("Map"), { at: [0.25, 0.8] })` presses at a
  place. Without `at`, the press has none.

A handler refuses an action with a `throw` inside an `if`, as in
`if (loaves > s.left) throw new Error("Not enough loaves are left.")`. Nothing
that it wrote is kept. The page shows the message to the person who acted, if
that person may read the values that led to the `throw` and the page may show
them.

A press sends the values that the page showed to the person, also if an update
or an earlier press has changed them since. A handler that counts adds to the
stored value itself, as in `s.count += 1`, and does not take the sum from the
button. Two quick presses then count twice. The browser cancels a reviewed
press if the control, row or disclosure changes before activation. After
activation the server checks the signed evidence against the delivery.

To look up a row in a handler, compare its fields with `===` to values that you
have before the call, as in `state.rows.find((row) => row.flavor === flavor)`.
An index then answers the call, so the call reads only the rows it returns.
`filter` and `some` work the same way, and `&&` can combine several fields. Put
any other test into a second call, as in
`rows.filter((row) => row.flavor === flavor).find((row) => !row.sold)`. When a
call has to read every row, `cf check` and `cf save` list a notice with the rule
`LANG-126` that says why. The server loads a list whole before the lookup when
its rows hold a reference or when the same handler also reads the list in
another way. The index can handle records and arrays of plain values.

If a handler starts with a partial load and calls a verb on an instance in
another space, the server runs the handler again with all lists loaded. Even
a row the handler skips can affect which labels the call carries.

Declare an empty stored collection as `Default<Row[], []>`. An entry pattern or
the root passed to `createSpace` can start a shared collection with literals
such as
`Default<Row[], [{ flavor: "plum" }]>`. Use plain scalar fields without
policies, scope overrides or field defaults. Passing rows at creation replaces
the starting rows. Passing `[]` starts empty. In a handler, append an inline
object literal with `rows.push({ flavor: "pear" })` or remove a row with
`rows.remove(row)`. A handler can add to one list in several places, such as the
two branches of an `if`. Read any field you still need into a `const` before you
remove its row. A loop collects the rows to remove in an array and removes them
afterwards, unless each step removes only the row it visits. Never reassign the
collection field.

A handler can take a list from its state by name, as in
`({ flavor }, { rows }) => { rows.push({ flavor }); }`, or with
`const { rows } = s`. After `const rows = s.rows`, the constant holds the rows
that the list had then, and `push` on it is refused.

## Leave out arguments

A function can have optional last parameters and default values, and a call can
leave them out. A field that a handler takes from its event can have a default
too, and so can a field that a view's callback takes from a row.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Item {
  title: string;
  size?: number;
}
type State = { items: Default<Item[], []> };

function label(title: string, size?: number, unit = "kg"): string {
  return size === undefined ? title : `${title}, ${size} ${unit}`;
}

const add = handler<{ title: string; times?: number }, State>(
  ({ title, times = 1 }, state) => {
    for (let i = 0; i < times; i++) state.items.push({ title });
  },
);

export default pattern((state: PatternState<State>) => ({
  example: label("Flour"),
  add: add(state),
  [UI]: (
    <ul>
      {state.items.map((item) => <li>{label(item.title, item.size)}</li>)}
    </ul>
  ),
}));
```

A default stands for `undefined` and not for `null`. It can use the parameters
before it, as in `(width: number, height = width)`. A parameter without `?` and
without a default always needs an argument. A field of the state has its default
in the state type, as in `Default<number, 0>`. A default for a whole event or
for a whole value in a `toSorted` comparator is refused.

A record can leave out optional fields. For example,
`state.items.push({ title: "Flour" })` adds an item without a size. If a record has a field that the expected type
does not name, the compiler may say that it "also has the field". Add that field
to the type with a `?`, as in `size?: number`, or write a record with only the
fields of the type, as in `{ title: item.title }`.

## Write a loop

A handler or a function at module scope can use `for (const item of items)`,
`for (let i = 0; i < items.length; i++)`, `while` and `do ... while`. `break`
leaves the innermost loop, and `continue` starts its next pass. In a `switch`,
`break` leaves the `switch` and `continue` goes on with the loop around it.

In the body of a pattern, the only loop is `for (const x of list)`, which may
fill a `Map` or `Set` made in the body with `set`, `add` and `delete`. Its list
and conditions count as read by every export. Put a loop over private data in a
function at module scope if other exports must stay public. The body cannot
assign a variable, so a view that needs another loop, such as a counted `for`,
calls a function that has it.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type State = { words: Default<number, 0> };

function countWords(text: string): number {
  let words = 0;
  let inWord = false;
  for (let i = 0; i < text.length; i++) {
    if (text.slice(i, i + 1) === " ") {
      inWord = false;
      continue;
    }
    if (!inWord) words++;
    inWord = true;
  }
  return words;
}

const read = handler<{ lines: string[] }, State>(({ lines }, state) => {
  for (const line of lines) {
    if (line === "END") break;
    state.words += countWords(line);
  }
});

export default pattern((state: PatternState<State>) => ({
  words: state.words,
  read: read(state),
}));
```

A loop that does not end uses up the budget of its event. The event is refused
and changes nothing. In a function whose result a view uses, such a loop refuses
the query of that view with `Limit`.

A `for` loop can update two variables:
`for (let i = 0, j = items.length - 1; i < j; i++, j--)`.

An assignment is a statement and not a value. Write `i++` on a line of its own
instead of inside `items.at(i++)`. An arrow function can consist of one
assignment: `const open = handler<void, State>((_, s) => s.open = true)`. A
function that ends with an assignment, with a call that changes stored data, with
`set` of a `Map` or with `add` of a `Set` gives no value. To use the new value,
return it in a statement after the change. `delete` of a `Map` or a `Set` gives
its `boolean`, and `push` on a local array gives the new length.

A loop can go through a text by position, as above. `text.length`, `text[i]` and
`text.charCodeAt(i)` cost the same in a long text as in a short one, and
`text.indexOf("\n", start)` costs the distance to the next line. `result += part`
copies `result` each time. For a long result, `push` the parts to an array and
call `join("")` after the loop. An array holds at most 4,096 elements, and one
more ends the event. So push large parts and not single characters. Where a text
can have more lines than that, put several lines into one part.

Labels are not supported. To leave two loops at once, move the inner loops to a
function and leave them with `return`. In place of `for ... in`, write
`for (const key of Object.keys(record))`. The keys come in the order of their
names, as in `JSON.stringify`, and not in the order in which the record was
written. Declare variables with `const` or `let`, not `var`.

A `break`, `continue` or `return` that depends on a private value makes the
rest of the loop, its later passes and the statements after the loop depend on
that value too. A write there to a field with more readers is refused. A write
before the jump is refused as well, because all writes of an event are checked
together after its last statement.

## Create an instance in a handler

Call a pattern in a handler to create an instance of it, and keep the reference
in a row. The instance, its rows and the other changes of the event are saved
together. If the event is refused, none of them exist.

An event can create several instances, also in a loop. It must be an event that
someone sends: from a control on the page, or by calling the verb. When `once`
or the response to a web request runs the handler, the event is refused with
`unsupported`, and none of its changes are saved.

A handler can call a verb on the instance it just created. The verb sees the
new instance's inputs and first rows. If the call fails, the event saves
nothing, including the new instance. If a handler creates instances through a
`PatternRef` in several places, give the constant in each place its own name.

When you save a new version of a pattern, the instances that it has created take
the new version of their own pattern in the same step. A new field gets its
default in all of them. The save is refused when existing instances cannot take
the new version, for example because a field has another type, because a new field
has no default, or because a policy admits more readers. The message names the
created pattern, what is wrong and what you can do. No migration reaches a
created pattern. You have these ways:

- To store a field with another type, keep the old field and add one with
  another name.
- Give a new field or a new input a default.
- Undo the change.
- Give the pattern another name. When the compiler then asks whether the new
  pattern continues the old one, retire the old names. The existing instances
  keep their last version and their data, and the new pattern begins without
  instances. The same happens to the instances of a pattern that you remove from
  the source.

When several patterns in the source share a list, saving the installed pattern
adds every ordered index that any of those patterns needs on the list.

Several patterns can have lists whose rows are of one `interface`. If you retire
the names of one of these patterns, existing instances of the others can keep
their last version too, with their rows. The answer to the save then says so.

An instance that keeps an earlier version goes on working, and the pages that
refer to it still show it. If the server cannot load that version, only the place
of the instance is unavailable, and the rest of the page stays. If the page reads
an exported value of such an instance, ask `isUnavailable` first.

If you passed such an instance a list and later add a field there, a row that
the instance adds has the default of that field. It cannot add a row if the
field has no default, or one whose readers depend on the person. A save that
takes away or changes a field which the instance needs in that list is refused.

If an earlier version writes to a field that the table no longer has, the
page tells the person that the value was not kept, if they may read the value
and its row. It names the field if they may also fetch the pattern's source.

A created pattern without instances can change in any way.

A space that follows the releases of a pattern does not yet move created
instances when it installs a release. They keep their version until someone saves
the pattern in that space. If a release added a field to the created pattern or
changed the type of one, an event that creates an instance is refused there with
`unsupported`.
[What the owner can do](../../development/cf.md#when-a-release-changes-a-created-pattern)
depends on the change.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Review {
  text: string;
  stars: Default<number, 5>;
}
type BakeryState = { name: string; reviews: Default<Review[], []> };

export const Bakery = pattern((state: PatternState<BakeryState>) => ({
  name: state.name,
  total: state.reviews.length,
  [UI]: <h2>{state.name}</h2>,
}));

type BakeryRef = InstanceRef<{ name: string; total: number }>;
type State = { bakeries: Default<{ bakery: BakeryRef }[], []> };

const open = handler<{ name: string; review: string }, State>(
  ({ name, review }, state) => {
    const bakery: BakeryRef = Bakery({ name, reviews: [{ text: review }] });
    state.bakeries.push({ bakery });
  },
);

export default pattern((state: PatternState<State>) => ({
  open: open(state),
  [UI]: (
    <ul>
      {state.bakeries.map((row) => (
        <li>
          {row.bakery.name}: {row.bakery.total} reviews
        </li>
      ))}
    </ul>
  ),
}));
```

A function that you declare in the handler can create the instance too, and can
return the reference to it. There too, the new instance needs a constant with a
declared type, such as `bakery` above. A function outside the handler cannot
create an instance.

A list that you write out for a collection holds the first rows of the new
instance. They belong to it, and its own handlers change them. As with `push`,
you can leave out a column that has a default. The list can also come from a
`const` in the handler, a conditional or a `map`. To copy rows of your own, name
the columns, as in `state.drafts.map((draft) => ({ text: draft.text }))`.

To share a collection instead, pass it by name, as in
`Bakery({ name, reviews: state.reviews })`. Both instances then read the same
rows, also the ones that you add later. A handler of either instance can add,
change and remove a row. The rows stay with the instance that owns the
collection: its rules run for each change, and what it declares about writers
and readers holds for both. Neither pattern may give that collection a default,
and both declare it as a list of the same `interface`. The creating pattern can
have only one list of that `interface`. If the new instance adds a row and
leaves out a field that names its writer, needs a press or belongs to one
person, the row gets the default that the owner of the collection declares.

The server refuses these changes from the new instance. The first two get
`policy`, and the others `unsupported`:

- The collection names its writers, as in
  `WriteAuthorizedBy<Review[], typeof addReview>`. The server's log names the
  missing writer. Give the new instance a reference to the one that owns the
  collection, and call its verb.
- Only the owner may write the collection, as with `ownerPrincipal`, and somebody
  else presses. The owner is the person who created the instance that owns it.
- The change comes from a `once` rule or a member event, or is made on a branch.
- The change sets a `PerSession` field of a row.

A handler cannot create an instance with a collection that is `PerUser`, or that
is `Confidential` as a whole. The server refuses it with `policy`, because it
cannot store yet that only some people may know of the new instance. Use
`Confidential` for the fields of a row instead. If such a field names a role, as
`UserRole<"team">` does, give the new instance the same people for that role, or
some of them. If it names anybody else, it does not open, and the log of the
server says so.

You can add a field to that `interface` later if the field is optional or has a
default, unless the `interface` refers to itself. An instance that the save moves
to the new version sees the field. An instance that stays on an earlier version
does not. While such an instance shares the list, a save is refused if it removes
a field that the earlier version has or changes the field's type or scope, and
also if the scope of the list changes.

A view can also pass a collection to a child, as in
`<Reviews reviews={s.reviews} />`. Both then declare a list of the same
`interface`, and the child gives it no default. To share the rows, neither list
may be optional or allow `null`, and the list of the parent may not be a `Wish`.
If the patterns are in two files, export the `interface` from one and import it
in the other.

A child can read a field that only a handler of its page may write, such as
a title of type `WriteAuthorizedBy<string, typeof rename>`. To change it,
the child takes a verb that the page binds to `rename`. Its view can call
the verb with `onClick={() => s.rename({ text: "Pear" })}`. The compiler
reports a direct assignment by a handler of the child at the write.

A child can also take an object that the view writes, as in
`<Pair both={{ title: s.title, price: "x" }} />`. Declare its type as a `type`.
An input whose type is an `interface`, as in `item: Item`, refers to a stored
row if a page that uses the child has rows of that `interface`, in a list or as
an input of its own. Pass one of these rows then. Without such a page, the input
takes an object too. This holds for the whole program, so one page cannot pass a
row to a child and another page an object. The compiler refuses that. If nothing
in the program gives the child this input, the child stores a row of its own
there. For `Part.bind(…)`, the inputs that the contract names count as given.

A handler's state in a child holds stored fields of the page. To give such a
handler another value, leave the field out of the type of its state and send the
value with the event:

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

type Both = { title: string; price: string };
interface Part {
  both: Both;
  picks: PerSession<Default<number, 0>>;
}
const pick = handler<{ both: Both }, Pick<Part, "picks">>(({ both }, s) => {
  if (both.title) s.picks += 1;
});
const Pair = pattern((s: PatternState<Part>) => ({
  [UI]: (
    <button type="button" onClick={() => pick(s)({ both: s.both })}>
      {s.both.title}: {s.picks}
    </button>
  ),
}));

interface State {
  title: Default<string, "Pear">;
}
export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <main>
      <Pair both={{ title: s.title, price: "x" }} />
    </main>
  ),
}));
```

A new instance starts with public data only:

- When an argument or a row contains a private value, or when a private value
  decides whether the instance is created, the event is refused with `policy`.
- A collection takes no first rows when it has a policy, or when each person has
  their own rows in it, or when it is a list of statements. The same holds when
  one of its columns has a policy, a scope, a reference, a file or collaborative
  text. Leave the collection out, and add the rows through a verb of the new
  instance in the same event or a later one.
- The list for `UserRole<"owner">` can be empty. If the role is the only way
  to read a value, nobody can read it, even the person who made the instance.
  Another alternative in the same `AnyOf` can still grant access.
- A web address that a person typed opens as an outside link only from a field
  that their event wrote, or from a row that it added with `push`. An address in
  an argument or a first row does not open.
- A `PatternRef` takes no rows, because its caller does not know the columns of
  the pattern behind it.

An instance can store a `PatternRef` that another instance gave it, or one that
it binds itself, as in `state.offers.push({ kind: Card.bind({ team }) })`. It
can also pass a stored reference on through a verb. Two such references are
equal if they name the same pattern in the same version of the same source and
bind the same inputs to the same values with the same labels. A stored
reference does not need the instance that supplied it.

On a branch of a space, an event can store only references that the space already
had when the branch was made. It is refused with `unsupported` if it stores a new
one. Store the reference in the space itself, and then make the branch.

A handler creates an instance from a stored reference by calling it with the
inputs that its type names, as in `entry.kind({ note })`. They can be values,
instances, and verbs that are bound to one row. An instance with such a verb is
removed together with that row.

After an update of the source that has the pattern, a stored reference gives the
version that the space runs. If the updated source no longer has the pattern, if
a bound instance is removed, or if a bound instance no longer gives what the
pattern needs, a view paints nothing for the reference, and the server refuses
an event that creates an instance from it with `policy`. The same refusal
applies if the pattern now requires an input that nothing binds. The rest of the
view and the other rows stay as they are.

`cf test` shows the values of an instance that a handler created. It does not run
the events of that instance, so a test cannot call its verbs, and its `once` and
`agent` calls send nothing. Test the pattern on its own for those.

## Read another instance's rows

Use the same array type for an ordered view and a single array value.
For example, declare `InstanceRef<{ activity: { title: string }[] }>` and
read `state.board.activity.slice(0, 3)` for the first three titles. A direct
JSX map over `state.board.activity` follows the provider's row identities
when the provider exports keyed rows. The values can repeat. A readable
board with no activity returns an empty array. An optional field can be
absent. A list of keyed rows is unavailable when its provider is on another
server. Export a single array value for a reader there.

A page can store rows of the type that its cards return, as `Line` in
`InstanceRef<{ texts: Line[] }>` beside `lines: Line[]`. The page then reads the
fields of each returned line, whether the card returns its list whole, sorted,
filtered or cut. A handler of the page can change such a line if it is in a list
of the page, which the page gave to the card. It cannot change a line that only
the card stores. Call a verb of the card for that. A `map` can copy a line
field for field. If it changes a value or renames a field, the result cannot
stand for the stored line. The compiler refuses a mismatch it can see. A
mismatch found when the page reads the result makes that result unavailable.
Give changed records their own type, as in `{ texts: { text: string }[] }`.

Match record fields by name. A provider can export more fields than the reader
uses in a record, also inside a list, an optional value, a value that can be
`null` or the values of a map. It can add a field later without a change to its
readers. If the reader declares a field as `tag?: string` or
`tag: string | undefined`, the provider can also let its value be missing later.
If the provider removes or renames a required field the reader
declares, or changes its type, the value that contains it becomes
unavailable to the reader. The lock has an entry for the
exported value and none for the fields inside it, so `--rename` cannot name
such a field. `cf check` and `cf save` refuse such an update when a reader in
the same space was bound with `instantiate` or `cf bind`. They do not see a
reader in another space, or one whose reference a handler stored. Once the
field is gone, it is unavailable to that reader until the provider has it
again. What shows it stays empty, and the rest of the page stays, with the
other fields and queries of the provider and the provider's own view. A list
whose filter, order or number of rows needs the field shows "This list is not
available." Use `isUnavailable` to show something else in either place. A
handler that reads the field is refused, and the message names it. A query that
is gone acts in the same way. If the reader declares the field as optional and
the provider has none of that name, it reads `undefined` instead.
Tuples and the members of a tagged union are matched whole, so adding a field
to one member makes the value unavailable in the same way. A wish for a single record also
matches it whole, and a wish for a list matches its records by name. The records
of a wished list cannot have a field that requires integrity. Keep the order and
the tags of a union's members when you change it. A reader tells the members
apart by their order. No check finds a new tag, or a
swap of members whose fields have the same types. When a field of an exported
record cannot be computed, a reader on the same server still gets the other
fields. A reader on another server gets no part of the record.

To publish records from a stored collection, select their fields, for example
with `items: state.items.map(item => ({ title: item.title }))`. Do not publish
the collection itself with `items: state.items`: its rows are references and no
records, so neither a wish nor an `InstanceRef` for `{ title: string }[]`
matches it. The reader then shows nothing in its place, or what it gives for
`isUnavailable`. A wish has no provider in `cf test`, so a test cannot find
this. Recompile the provider to publish names and keyed result shapes.

A list, an argument or a result of a query in such an interface has one record
type. For notes with a text or an image, declare
`{ kind: "text" | "image"; body?: string; width?: number }[]`, or one list for
each type. The compiler refuses an interface whose list or query mixes record
types, also in an optional field, because no instance could supply it. A single
value can have several record types, and so can a list in a pattern's own state.

A direct prefix slice with a literal bound can run at the provider. A
simple string equality before the slice can run there too, preserving
the order of the two operations. This limits the data that crosses the
binding. The provider can still scan the source to evaluate the filter.
Use a query for a changing selection.

Any other read of the list, such as `.length`, a JSX map or a guard, transfers
the whole list. So does passing the instance to a child pattern whose view
reads the list. A whole list can hold 4,096 records. A longer one is
unavailable, while the provider's other members and a direct prefix slice
stay readable. Publish a count or a query from a provider whose collection
can grow past that.

The provider decides the order of its list, and a new version of the provider
can change that order. If you need a certain order, sort the list yourself.
Sorting transfers the whole list, also if you then take only the first rows.

Test a member with `isUnavailable` before you read it, to show something else
when the reader has no access to it or the provider fails. For example,
`isUnavailable(state.board.title) ? "No access" : state.board.title` keeps the
rest of the page. Without the test, the whole page is unavailable to a reader
who has no access. If the provider failed, only what shows the title is empty.
The same holds for the result of a query, and
`isUnavailable(state.board.detail(page))` tells when the provider failed to
supply it. A rule does not run on a value that is missing. In a mapped list of
instances, the test answers for each instance. The
[counter list example](../../../patterns/examples/counter/list.tsx) stores
references to counters in other spaces and shows which of them it cannot read.

The provider can be in a space on another server, whose value takes a moment to
arrive. `isSyncing(state.board.title)` is true while the value is loading and
while its server cannot be reached. `isUnavailable` is true then too, so test
`isSyncing` first, and show "Loading…" for a value that is on its way. Every
other reason, such as a reader without access, leaves `isSyncing` false.

A handler can read a member too, for example with
`state.total = state.board.count`. It reads with the access of the person who
sent the event and gets the value at that moment, so the stored copy does not
follow later changes. If the handler reads a member that this person cannot
read, the event is refused. Members that the handler does not read, because they
are in another branch or because it only stores or passes the reference, do not
matter. The same holds for the integrity that a member's type requires with
`RequiresIntegrity`.

A handler cannot read a member of a board on another server yet: the event is
refused as unavailable and changes nothing. When the board is in another space
on the same server, the handler can use the value, but the runtime cannot yet
store it in a field that everyone in the handler's own space can read, unless
everyone can read the board's space. The handler can pass the value back to a
verb of the board, as
[Call an instance in another space](#call-an-instance-in-another-space) says.

A handler can ask `isUnavailable` about a member first. In
`state.total = isUnavailable(state.board.count) ? 0 : state.board.count`, a
person without access stores `0`. If only some people may know the answer, for
example because the reference to the board is private, the handler can store what
depends on it only in a field for these people.

A handler that `once` calls runs as the creator of its instance and can read
members at any time. Any other handler cannot read members yet when it runs
without a live session of the person that it acts for. This is the case for the
answer of a connector, for `onInsert(members(), handler)`, and for a call of
`agent` or `once<PerUser<…>>` if the session of its person has ended.

A provider can itself read an instance, in its own space or in another one. Such
a chain can have 16 instances after the page. An instance beyond that, or one
that lies in a space the chain already left, is unavailable to its reader. For
example, when two pages in different spaces read each other, each page shows the
other's own fields, and what the other reads back from it is unavailable.

The root of a space and a page with a text editor cannot read an instance of
another pattern from their own source, such as one that their handler made. The
same holds for any instance of the space that a handler made of a pattern other
than the first one in its source, or that stays on an earlier version. Its members
are unavailable there, while an ordinary page shows them. Save such a pattern as a
lineage of its own to read it from a root.

## Choose with a switch

A `switch` can test the tag of a tagged union, a literal union, a string, a
number or a boolean. Cases without statements share those of the next case. A
case with statements ends with `break`, `continue`, `return` or `throw`, unless
it is the last.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type Size = "small" | "medium" | "large";
type State = { grams: Default<number, 0>; last: Default<string, ""> };

function gramsOf(size: Size): number {
  switch (size) {
    case "small":
      return 250;
    case "medium":
    case "large":
      return 500;
  }
}

const key = handler<{ key: string }, State>(({ key }, state) => {
  switch (key) {
    case "s":
      state.grams += gramsOf("small");
      break;
    case "l":
      state.grams += gramsOf("large");
      break;
    default:
      return;
  }
  state.last = key;
});

export default pattern((state: PatternState<State>) => ({
  grams: state.grams,
  last: state.last,
  key: key(state),
}));
```

The compiler reports a `switch` that leaves out a value of a union or a
boolean. Add the missing cases or a `default`. A `switch` on a string or a
number needs no `default`.

A function that declares a result needs a `return` only where its end can be
reached. It needs none after `while (true)` without a `break`, or after a
`switch` whose cases all return, if the `switch` has a `default` or names every
value. A handler can also return a value from a branch or a loop, or end without
one. What it wrote before the `return` is saved.

What a case reads decides what runs after it. If a case returns early because of
a private value, a later write to a field with more readers is refused.

## Show another instance's view

Write the reference itself in JSX to show the instance's own view there. This
board shows each card that a person added to it:

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type Entry = { card: InstanceRef<{ title: string }> };
type State = { cards: Default<Entry[], []> };

const add = handler<Entry, State>(({ card }, state) => {
  state.cards.push({ card });
});

export const Board = pattern((state: PatternState<State>) => ({
  add: add(state),
  [UI]: (
    <main>
      {state.cards.map((entry) => <section>{entry.card}</section>)}
    </main>
  ),
}));
```

A field that can be absent or `null`, such as `card?: InstanceRef<…>`, shows
nothing while it holds no instance. To show something else instead, write
`{state.card || <p>No card yet</p>}`. `??` works too for a field that is never
`null`. As everywhere in a pattern, it replaces only an absent value.

A page can show a list of an instance that can be absent, such as
`board?: InstanceRef<{ items: Item[] }>`. Write
`{state.board?.items.map(…)}` or `{state.board && state.board.items.map(…)}`.
Write `(state.board?.items ?? []).filter(…).map(…)` to filter or sort the list
first. For a field that can be `null`, and for an instance in a row of a list,
give the instance to a pattern of its own that shows the list.

The two sides of a condition in braces can show different kinds of values. One
can be an element and the other an instance, a text or a `map`, as in
`{state.open ? state.card : <p>Closed</p>}`. A `map` cannot stand before `||`,
because a list without rows is a value too: ask for the length, as in
`{state.rows.length > 0 ? state.rows.map(…) : <p>None</p>}`.
`{state.open && state.title}` shows nothing while `state.open` is false. The same
holds for what a `map` in braces returns for each entry.

Two results differ from React. A boolean shows as `true` or `false`, so write
`{state.open ? "yes" : "no"}`. `{state.count && state.title}` shows nothing for
a count of 0, where React shows the 0.

A list of texts, numbers or booleans in braces shows them one after the other,
with nothing between them. An entry that is absent or `null` adds nothing. A
row, a record, a `Map` or a `Set` cannot stand in braces, nor can a list of
instances that is no `map`. Write the field to show, or a `map` that says what
to show of each entry.

The instance can use any pattern that exports the declared fields. Its controls
work as on its own page, with limits on `PerSession` fields and shared editors
([when a page shows another instance](#choose-the-lifetime-and-the-readers)).

The page opens a card in this space or another space on this server when
it comes within one screen of the visible area or gets focus. Tab can open
a card further down. The next Tab goes into it. An open card stays open
until the page removes it. To keep the drawing within its section, give the
section the style `contain: paint`.

If opening a card needs the person's permission or the session has reached
its subscription limit, its place shows an "Open" link. If the server refuses
the card or it was removed, its place says so. Opening
a card on another server is not supported yet. The rest of the page works
and the board cannot tell what happened. A card with no view shows a link.
Two boards that show each other end with a link back to the first board.

A page can show up to 16 instances and sub-patterns inside each other. A
deeper one shows a link. The same limit applies to a value that one instance
reads from another, which reads it from a third, and so on. Past the limit,
the value is unavailable. See [Read another instance's rows](#read-another-instances-rows).

## Read another instance's query

Declare the part of the provider you use. For example, a board that takes
a page and returns a revision can have the type
`InstanceRef<{ detail: (page: { number: number; start: number }) => { revision: number } }>`.
In a derived value, use
`state.board.detail({ number: state.selected, start: 0 }).revision`.
The page is a single argument. Match its fields by name and type. The board
can return additional fields. Call a query from a view or derived value.
Use a verb to request a change.

Bind the board's instance address when you
[create or rebind the reader](../../development/cf.md). A reader follows
changes to both the page and the board. Each viewer reads with their own
access to the board. To display a fallback to viewers who cannot read it, check
`isRefused(myRole(state.board)) || myRole(state.board) === "sender"` before
reading from it. A viewer with no role cannot read the query, and the role is
then refused. A comparison with a refused value has no answer, so without
`isRefused` the page shows nothing at that place. In the `filter` of a list, a
comparison without an answer makes the whole view unavailable.

Prefer filtering at the provider. A leading equality on a stored field can
use an index built for that reader's snapshot. Building the index visits the
source rows. Different labels, a large key set or an unsupported predicate
can require a scan. When an instance is bound, the server writes a line that
starts with `Instance query binding` to its log for each query that can scan,
and says whether an index can serve it. The reply to `cf bind` does not
include that line.

## Read JSON text

Declare the type of the result. `JSON.parse` checks the text against it.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type Order = { id: string; loaves: number; note?: string };
type State = { loaves: Default<number, 0>; copy: Default<string, ""> };

const receive = handler<{ text: string }, State>(({ text }, state) => {
  const orders: Order[] = JSON.parse(text);
  for (const order of orders) state.loaves += order.loaves;
  state.copy = JSON.stringify(orders);
});

export default pattern((state: PatternState<State>) => ({
  loaves: state.loaves,
  copy: state.copy,
  receive: receive(state),
}));
```

Declare only the fields that you use. An object can hold others, which are not
kept. If a declared field has another type, or a field without `?` is missing,
the event is refused and changes nothing. The message names the place, for
example `JSON.parse at [2].loaves: expected a number, found a string`. In a
view, such a result is unavailable, and the other values stay.

You can `push` to the array that `JSON.parse` returns. To add to an array inside
the result, make a new one: `const items = [...page.items, item]`.

If a service sends `null` for a field, declare `note: string | null`. If it can
also leave the field out, declare `note?: string | null`. A `null` in a field
declared `note?: string` does not match.

An array or object with more than 4,096 entries is refused, and so is a text of
more than 1,048,576 UTF-16 code units, the unit that `length` counts. The work
of an event is limited too. Reading 1,000 records with twenty fields each takes
about two thirds of it, and a field that you do not declare counts as well. Ask
a service for small pages, or for only the fields that you use, if it can send
more.

One item that does not match refuses the whole text. To keep the others, declare
the items as `unknown` and check each one with `decode`. Nothing else can be
done with an `unknown` value, except to write it with `JSON.stringify` or, if it
can be absent, to compare it with `undefined`:

```tsx
// Shown as a compiled pattern.
import {
  decode,
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type Order = { id: string; loaves: number };
type State = { loaves: Default<number, 0>; problems: Default<string, ""> };

const receive = handler<{ text: string }, State>(({ text }, state) => {
  const page: { items: unknown[]; next?: string } = JSON.parse(text);
  for (const item of page.items) {
    const order = decode<Order>(item);
    if (order.status === "fulfilled") state.loaves += order.value.loaves;
    else state.problems += order.reason + "\n";
  }
});

export default pattern((state: PatternState<State>) => ({
  loaves: state.loaves,
  problems: state.problems,
  receive: receive(state),
}));
```

One event can check and store about 2,900 items with 3 short fields each, or
about 700 with 20. Text outside ASCII costs more. Of items in Japanese, about
half as many fit. If a service can send more, ask it for smaller pages and send
one event for each.

Parse text in the handler that receives it, and store the result. The sender
then learns at once that the text does not match, and a view reads the stored
value instead of parsing the text again.

## Read and compute with dates

Use the standard `Temporal` types. `Temporal.Instant` is a point in time,
`Temporal.PlainDate` a day without a time or a zone, `Temporal.PlainDateTime` a
day and a time without a zone, and `Temporal.ZonedDateTime` an instant with the
time zone in which to read it.
Declare a field with one of them, and compute with `add`, `until` and the other
methods. `decode` reads a text that may not be a date, such as the `Date` header
of a mail:

```tsx
// Shown as a compiled pattern.
import {
  decode,
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Mail {
  subject: string;
  sent: Temporal.Instant;
}

type State = {
  zone: Default<string, "Europe/Zurich">;
  mails: Default<Mail[], []>;
  problem: Default<string, "">;
};

const receive = handler<{ subject: string; date: string }, State>(
  ({ subject, date }, s) => {
    const sent = decode<Temporal.Instant>(date);
    if (sent.status === "fulfilled") {
      s.mails.push({ subject, sent: sent.value });
    } else {
      s.problem = sent.reason;
    }
  },
);

export default pattern((s: PatternState<State>) => ({
  receive: receive(s),
  problem: s.problem,
  mails: s.mails
    .toSorted((a, b) => Temporal.Instant.compare(b.sent, a.sent))
    .slice(0, 50)
    .map((mail) => {
      const local = mail.sent.toZonedDateTimeISO(s.zone);
      return {
        subject: mail.subject,
        day: local.toPlainDate().toString(),
        answerBy: local.toPlainDate().add({ days: 3 }).toString(),
      };
    }),
}));
```

`decode<Temporal.Instant>` reads ISO 8601 with an offset, such as
`2026-12-23T10:00:00+01:00`, and the dates of mail, such as
`Wed, 23 Dec 2026 10:00:00 +0100 (CET)`. It reads no other form. A mail that
names its zone by letters other than `GMT`, `UT` and the North American ones is
read as UTC, as RFC 5322 suggests, because such letters are ambiguous. An
unreadable text gives a `reason` that does not repeat it. `from`, for example
`Temporal.PlainDate.from("2026-12-23")`, refuses the event instead, so use it for
texts that you wrote yourself.

- There is no `Temporal.Now`. A handler gets the time of its event as
  `context.time`, in seconds since 1970. `Temporal.Instant` and `Date` take
  milliseconds: `Temporal.Instant.fromEpochMilliseconds(context.time * 1000)` or
  `new Date(context.time * 1000)`. A view gets the start of the current period,
  also in seconds: [Show what depends on the time of
  day](#show-what-depends-on-the-time-of-day).
- `pattern((s, { utcDay }) => ...)` gives a view the present day in UTC, in days
  since 1970. `new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay })` is its
  date.
- Compare with `equals` or `Temporal.Instant.compare(a, b)`. `===`, `<` and
  `if (date)` are compile errors. Test a date that can be absent with
  `date !== undefined`.
- Write `date.toString()`, or a text of its parts, to show a date in a view.
- Instants keep milliseconds.
- One event can read the dates of about 100 mails, and has little budget left
  after that. Send a longer page in several events.
- A time zone that the runtime does not know fails: the view above would be
  unavailable. A handler that stores the name of a zone from outside can call
  `toZonedDateTimeISO` with it first, which refuses the event.
- A caller outside a pattern, such as the command line, sends and gets an instant
  as its milliseconds since 1970, a plain date as its days since 1970, and a
  zoned date and time as `{ instant, zone }`.
- Instants, plain dates, and plain dates with a time are stored as numbers that
  count different things. When a new version of a pattern changes a field from
  one of these types to another, the stored numbers stay and mean another date,
  and nothing reports it. Add a new field instead.

LANG-165 lists the members that a pattern has.

## Convert bytes and text

Services often send bytes as base64 text. Convert it to a `Uint8Array`, and
convert that to text if it holds text.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type State = { note: Default<string, "">; size: Default<number, 0> };

const receive = handler<{ body: string }, State>(({ body }, state) => {
  const bytes = Uint8Array.fromBase64(body, { alphabet: "base64url" });
  state.note = new TextDecoder().decode(bytes);
  state.size = bytes.length;
});

export default pattern((state: PatternState<State>) => ({
  note: state.note,
  size: state.size,
  receive: receive(state),
}));
```

`Uint8Array.fromHex`, `bytes.toBase64()`, `bytes.toHex()` and
`new TextEncoder().encode(text)` are the other conversions. Write the options in
the call, as constants. `TextDecoder` reads UTF-8 only.

`sha256(bytes)` gives the SHA-256 hash of a `Uint8Array` as another
`Uint8Array`. Import it from `@commonfabric/pattern-language`. For the hash of a
text as hexadecimal, write `sha256(new TextEncoder().encode(text)).toHex()`.

Text that is not base64 or not hexadecimal refuses the event, as text that is
not JSON does. `TextDecoder` replaces bytes that are not UTF-8 with `\uFFFD`,
and refuses the event instead with `{ fatal: true }`.

One text holds at most 1,048,576 UTF-16 code units, which its `length` counts.
That is 786,432 bytes as base64 and 524,288 as hexadecimal. A field can store a `Uint8Array`, and everyone who reads
the field receives all of its bytes. For a file that a person picks, use
`BlobRef`.

A handler can decode the longest text that an event carries. It can do less with
the bytes afterwards: reading them as text and storing that text, as above, fits
for roughly 400,000 characters of base64, and `sha256` for roughly 490,000
bytes. For more, send several events.

To compare two `Uint8Array` values or put one into `JSON.stringify`, convert
them with `toHex()` or `toBase64()` first.

## Convert HTML to Markdown

A web page or a mail message often arrives as HTML. `htmlToMarkdown` gives its
visible content as Markdown, which is shorter to store, search and send to a
model:

```tsx
import {
  type Default,
  handler,
  htmlToMarkdown,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Page {
  address: string;
  text: string;
}

type State = { pages: Default<Page[], []> };

const save = handler<{ address: string; html: string }, State>(
  ({ address, html }, s) => {
    s.pages.push({ address, text: htmlToMarkdown(html) });
  },
);

export default pattern((s: PatternState<State>) => ({
  pages: s.pages,
  save: save(s),
}));
```

The result holds the whole visible page, with its menus and footers. Choose the
part you need afterwards, for example from the first heading on. Convert the
text in the handler that receives it and store the result. The browser does not
have the function, so a view cannot call it, and the result appears when the
server has run the handler. The compiler refuses such a handler if it writes
`PerSession` state: clear a draft in another handler. One handler run
can store about 450,000 bytes of Markdown, which is far more than an ordinary
page has. LANG-144 lists what is kept.

## Read a mail message

`parseMail` splits a message into its headers, addresses, text, HTML and
attachments. Mail services give the whole message as base64:

```tsx
// Shown as a compiled pattern.
import {
  decode,
  type Default,
  handler,
  htmlToMarkdown,
  parseMail,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Letter {
  from: string;
  subject: string;
  text: string;
  sent?: Temporal.Instant;
}

type State = { letters: Default<Letter[], []> };

const receive = handler<{ raw: string }, State>(({ raw }, s) => {
  const mail = parseMail(Uint8Array.fromBase64(raw, { alphabet: "base64url" }));
  const sent = decode<Temporal.Instant>(mail.date ?? "");
  s.letters.push({
    from: mail.from[0]?.address ?? "",
    subject: mail.subject ?? "",
    text: mail.html ? htmlToMarkdown(mail.html) : mail.text ?? "",
    sent: sent.status === "fulfilled" ? sent.value : undefined,
  });
});

export default pattern((s: PatternState<State>) => ({
  letters: s.letters,
  receive: receive(s),
}));
```

Call it in a handler and store what the view shows. The browser does not have
the function, so the result appears when the server has run the handler.

Many messages have their text only as HTML. `mail.text` can then be missing, or
hold no more than the footer of a mailing list.

A malformed message does not refuse the event. `mail.problems` lists what could
not be read. Send one message per event as bytes. If the handler decodes the
message from base64, allow about 500,000 bytes for a message with a file or
300,000 bytes for one whose text you store. The exact limit depends on the
message and the other work the handler does. Ask the mail service for large
files on their own.

The sender decides what a message says. `from` does not prove who wrote it, and
a file name can hold a path.

LANG-148 lists the fields and limits.

## Work with local arrays and records

A function and a handler can change an array that they made. An array from the
state or from an event stays as it is, so copy it first:

```tsx
import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface State {
  next: Default<string, "">;
  waiting: Default<string[], []>;
  totals: Default<string[], []>;
}

const load = handler<{ lines: string[] }, State>(({ lines }, state) => {
  const queue = lines.slice();
  queue.sort();
  const next = queue.shift();
  if (next !== undefined) state.next = next;
  state.waiting = queue;

  const groups = new Map<string, string[]>();
  for (const line of lines) {
    const [name = "none", ...items] = line.split(",");
    const group = groups.get(name) ?? [];
    group.push(...items);
    groups.set(name, group);
  }
  state.totals = [...groups].map(([name, items]) => `${name}: ${items.length}`);
});

export default pattern((state: PatternState<State>) => ({
  next: state.next,
  waiting: state.waiting,
  totals: state.totals,
  load: load(state),
}));
```

`list[i]` can be `undefined`, and the compiler asks for a check, as in
`const row = list[i]; if (row !== undefined) …` or `list[i] ?? other`. An editor
does not ask for it. `list[i]!` is refused, because nothing checks it.

As in JavaScript, two names can hold the same array, and a change through one
shows in the other. A function can change an array that its caller made and
passed. A `Map`, a record and an array hold an array without a copy, so a loop
can sort entries into groups. Appending to a group takes constant time on
average. When the array runs out of room, growing it costs as much as copying
its entries. `[...list]` and `list.slice()` make a copy. An assignment to the
state stores what the array holds at that moment.

An array holds at most 4,096 elements, and so does a group. One more ends the
event with the limit `elements`, and the event stores nothing. If a group can
grow larger, as the mails of one sender can, insert each entry as a row and form
the groups in the view, with `mails.filter((mail) => mail.sender === sender)`.

`pop` takes one element and leaves the rest where it is. `shift` moves the rest
by one place, which costs a sixty-fourth of its length: taking all of 4,096
entries, the most that an array holds, costs about 14% of the fuel of a handler.

A local record is not changed. Write a new one, as in `{ ...record, count: 2 }`,
and leave a field out with `const { count, ...others } = record`. For the state
and for a stored row, `Object.assign(row, { title, done: true })` writes several
fields at once.

## Take a text apart

`match` gives the first match of a regular expression without the flag `g`, or
`null`. Read its groups by number or by name:

```tsx
import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface State {
  year: Default<string, "">;
  zone: Default<string, "">;
  tags: Default<string[], []>;
}

const read = handler<{ text: string }, State>(({ text }, state) => {
  const date = text.match(/^(\d{4})-\d\d-\d\d(?<zone>Z|[+-]\d+)?/);
  if (date) {
    state.year = date[1];
    state.zone = date.groups?.zone ?? "unknown";
  }
  state.tags = [...text.matchAll(/#(\w+)/g)].map((tag) => tag[1]);
});

export default pattern((state: PatternState<State>) => ({
  year: state.year,
  zone: state.zone,
  tags: state.tags,
  read: read(state),
}));
```

`date[1]` is a `string`, because every match has that group. A match can leave
out the group `zone`, so its type is `string | undefined`. Write the number of
a group as a constant.

A regular expression can search a long text. Its cost grows with the length of
the text, also for an expression such as `/(a|ab)*c/`, for which other engines
need a time that grows much faster. A handler can search about 100,000
characters once, or a shorter text more often. In a longer text the event ends
with the limit `fuel` and stores nothing: [Read a long text in several
events](#read-a-long-text-in-several-events). `matchAll`, `match` with the flag
`g` and `split` give at most 4,096 matches or parts, and a text with more ends
the event.

`??` keeps `null`. For the array of all matched texts write
`text.match(/a/g) || []`. After `?.` use `??`, as in
`text.match(/a(b)/)?.[1] ?? ""`.

`text[i]` is `undefined` if the text ends before, so its type is
`string | undefined`. `text.charAt(i)` gives `""` there.

`Math.exp`, `Math.log`, `Math.pow` and `Math.hypot` give the same digits on every
device. The last digit can differ from the one that a browser gives.

The [standard library table](../../specs/compiled-row-runtime/02-pattern-language.md#the-standard-library)
lists the methods of texts, numbers, arrays and records, and which of them the
compiler still refuses.

## Read a response and its headers

In a pattern's body, a GET request with `fetch` gives the status, the text and
the headers of the response. A handler sends its request and gets no answer.
List the headers that you read in the request. For example, a service that sends
a long list in pages names the next page in `Link`:

```tsx
// Shown as a compiled pattern.
import {
  fetch,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = { path: string };

export default pattern((s: PatternState<State>) => {
  const page = fetch({
    url: s.path,
    responseHeaders: ["Link", "Retry-After"],
    freshness_interval_ms: 60_000,
  });
  const response = page.result;
  return {
    [UI]: (
      <div>
        {page.pending && <p>Loading</p>}
        {page.error && <p>The request failed: {page.error}</p>}
        {response && (response.ok ? <pre>{response.text}</pre> : (
          <p>
            The service answered {response.status}. Try again in{" "}
            {response.headers.get("Retry-After") ?? "some"} seconds.
          </p>
        ))}
        {response?.headers.get("Link") && <p>There are more pages.</p>}
      </div>
    ),
  };
});
```

`headers.get` takes a name from `responseHeaders`, written the same way, and
gives `undefined` if the response has no such header. The service has to allow
each header. If it does not, `error` is `Destination`, nothing is sent, and the
server logs which service refused the request. Cookies and authentication
headers never reach a pattern.

A request goes to a _service_ that the operator of the server
[configured](../../development/cf.md#configure-services) under a name. Web
requests use the name `http`, and model calls use the name `model`. Choose
another one with `sink`, as in `fetch({ sink: "maps", url: "/tiles/7" })`. The
same name works in every space of the server. If the server has no service with
this name, nothing is sent and `error` is set.

A request of a page is sent for the person who opened the page, and one of a
handler for the person of the event. It may contain what this person may read,
such as their private note, and only the people who may read the whole request
read its answer. This holds for a service that keeps its requests to itself,
such as most models. A service whose answers or requests everybody can read,
such as a public web API, takes only values without declared readers, and only
from a space that everybody may read.

Each server offers its own models, and it chooses one for a call that names
none. State `model` only if the pattern needs that model.

`error` is one of these names:

| `error` | What happened |
| --- | --- |
| `MissingService` | The server has no service with this name. If the operator adds it before the time of the request is over, the request is sent |
| `Destination` | The service cannot do what the call asks for. It does not offer the model, the method or the response header, the model does not accept the `schema` of a `generateObject`, or a filter for content stopped the answer. The server's log names the reason. Also a second attempt at a request that `Unsupported` would now refuse |
| `Denied` | The person may not read a value in the request, or everybody can read what this service receives and a value has declared readers |
| `Unsupported` | Everybody can read what this service receives, and not everybody may read the space. Or the request uses a `PerSession` value |
| `Canceled` | Before the request of a handler was sent, its person lost the right to write in the space, or the server lost the service |
| `Budget` | The person has used the requests that this call or this service allows them in a second. A page sends the request later. An event from a press is refused, and an event of `once` is tried again later. If the space has used its paid requests of the day, a sentence follows the name. It states the number and when more are possible |
| `Unsent` | The rule could not store the request. A request of 1,000,000 bytes or more uses more than the rule’s fuel and always gets this error if no answer is stored. The server remembers up to 256 other failures per instance for one hour. Beyond that limit, a request can stay pending. The page tries again when its inputs change |
| `Expired` | The server did not send the request in time |
| `Timeout` | The service did not answer in time |
| `Closed`, `Connector` | The service could not be reached, or it failed |
| `Decode` | The answer is too long, or it does not have the form that the call asks for. A text that ends at your own `maxTokens` is an answer |
| `Unknown` | The server stopped before the answer arrived and cannot ask this service again. Or the server received an answer but failed twice while it tried to store it |

Not every model can answer a `generateObject`. For example, on December 24,
2026, one gateway accepted the schema for `gpt-5.6-luna` and `gemini-3.5-flash`,
refused it for `claude-sonnet-5` (`Destination`), and returned plain text from
`claude-opus-5` (`Decode`).

A response is stored and used again, whatever its status is. This page asks
again after a minute because it sets `freshness_interval_ms`.

Use `fetchText` or `fetchJson` if you need only the body. They give an error for
a status outside 200 to 299.

## Tell `null` from a missing value

A field that is left out and a field that holds `null` are different values.
`note?: string` can be left out, `note: string | null` can hold `null`, and
`note?: string | null` allows both. Compare with `=== undefined` and
`=== null` to tell them apart.

`??` replaces only a missing value. It keeps a `null`, which differs from
JavaScript:

```ts
// Shown as a compiled pattern.
export const shown = (note: string | null): string =>
  note === null ? "none" : note;
```

With `note ?? "none"`, the result can be `null`, so the compiler refuses it
where a `string` is needed. Your editor shows the type `string` there, because
it uses the rules of TypeScript. `note || "none"` replaces `null` and the empty
string.

`row?.note` reads nothing from a missing row or from `null` and gives
`undefined`. If you have to tell a missing row from a missing note, check the
row first.

Stored fields, events and outputs can hold `null` too. A `filter`, a `find`, a
`Set` of the values of a field and a `===` on a stored field keep a missing
value, `null` and a value apart. A view shows nothing for `null` and for a
missing value. To sort by such a field, choose a value for `null` first.

An update of an installed pattern can make a required stored field optional,
except for a `Text` that people edit together. Stored rows keep their values,
including defaults supplied to older rows. If the update removes a `PerUser`
default, a person without a stored value now reads `undefined`.

The update cannot make an optional field required, add `null` to the type of a
stored field or remove it, or add a field to a record that a field holds. Add a
new optional field instead. An iframe guest cannot receive or send `null` yet.

## Choose the lifetime and the readers

| Scope | Use it for |
|---|---|
| `PerSpace<T>` | A count shared by the space. This is the default scope. |
| `PerUser<T>` | Personal settings or notes that follow a person across tabs and sessions. |
| `PerSession<T>` | A draft or selection local to one tab. It lasts until the page closes or reloads, also when the connection is lost or the pattern is updated. If the new version removes the field or its scope, or its type does not take the value, the value is gone. After a lost connection or an update, a confidential value or a selected row can start with its default again, and so can what the server computes from a value in an embedded pattern. |
| `Presence<T>` | A transient publication such as a cursor. Read live entries with `present(field)` and clear your own by assigning `undefined`. |

An action of another pattern in the same space runs in the tab that calls it. If
a button calls `s.board.finish()` and `finish` changes a `PerSession` field or
list of the board, the board has the new value in that tab, and every other tab
keeps its own. This also holds for several calls in one handler and for a call
that `finish` makes itself. If the board is in another space, or the call has no
tab, such as one from a rule or from `cf call`, `finish` reads the defaults of
the board's `PerSession` values, and what it writes to them is lost. The handler
that makes the call still uses its own `PerSession` values.

`PerUser` and `PerSession` do not make a value private. A value keeps the
readers that it has. If a handler copies text that every member of the space may
read into a `PerUser` draft, another handler can write the draft back for the
members without a release. Text that only some members may read keeps that limit
in the draft too. To keep a value from others, declare its readers with
`Confidential`.

A `PerUser` field that a person has not written yet reads as its default, and
reading it stores nothing. So people can open a page that they have not used
before, also after others have stored values. An optional wish for something in
the home of a person without a home reads as `undefined`. While the server
cannot open the home, `isSyncing` is true for the wish. An expression that reads
the wish shows nothing until then, and the rest of the page stays. A page with a
list that is filtered by the wish shows nothing at all until then. An event
whose handler reads the wish waits.

A handler can read fields of instances that the tab keeps in `PerSession`
values. One press resolves up to 64 instances named only by the tab. Reading
a field of another such instance beyond this limit fails.

A handler can read a `PerSession` list and store what it finds there, as in
`s.count = s.lines.filter((line) => line.done).length`. The press takes the rows
of the list to the server, with the fields that the handler reads. A long list
or long texts can therefore make a press too large. It then changes nothing, and
the person sees `budget`. A press is also refused if the handler reads a list
with a value that not everybody may read, or stores a reference to a row of the
list. Store the texts and numbers of the row instead. If a handler reads a
stored value as well, as in `s.count = s.count + 1`, the page can lose what the
handler changes in the list. Change the list in a handler that reads no stored
value.

A view shows such a list with `map`, `filter` and `length`, as it shows a stored
one. Only the browser holds the rows of the tab. An expression that also needs
stored values the browser lacks, such as
`s.lines.length + s.topics.length` or
`s.lines.map((line) => s.topics.find((topic) => topic.title === line.text))`,
finds the list of the tab empty. For example, `s.count + s.lines.length`
includes the lines only if the browser has the stored field `count`. Write two
expressions, as in
`{s.lines.length} lines and {s.topics.length} topics`, or copy the stored texts
into the row when a handler adds it. The list is empty too in a row that a view
draws for a stored one, and in an embedded pattern that gets it as an input. An
embedded pattern can show a `PerSession` list of its own. In a view that also
reads stored rows, a list with one row that cannot be computed shows no rows,
and `isUnavailable` does not report it. The compiler has a notice (CLIENT-142)
for a list drawn from both kinds of rows and for a list that an embedded pattern
gets as an input, and not for the other cases. For all of them, keep the list in
a `PerUser` field.

A field of a list row can have its own scope, as in
`items: Default<{ name: string; mine: PerUser<Default<string, "">> }[], []>`. A
handler can give it a value in `push` or assign it later. The value then belongs
to the person whom the handler runs for, or to their session if the field is
`PerSession`. A person or a session without a value of its own reads the
default. An optional field, as in `mine?: PerUser<string>`, needs none and then
reads as `undefined`. So does one that a handler sets back to `undefined`. With
a required field that has no `Default`, a person without a value sees the rest of
the row and nothing in the place of the field. An event that needs the value
fails. `cf check` lists a notice with the rule `DATA-23` for such a field,
except in a wished list, whose provider stores the rows. A row, a record, a
date and a file cannot be a default, so make a field of such a type optional.
In a pattern test, a second session of the same person reads
that person's `PerUser` value and has its own `PerSession` value.

A value that a handler read from `Confidential` data makes the whole new row
confidential, because the row then shows something about that value. So `push`
cannot add such a row to a public list. Assign the value in another handler, in
a later event. A field whose type is `Confidential` hides its own value, but not
that the row exists.

The same holds if the handler calls a verb of another instance in the same
space, and a `Confidential` value decides what that verb does, for example
whether it throws an error. If the call fails, the event stores nothing, so a
change to a public field would show that the call did not fail. The event
therefore stores nothing for any value. If the call fails, the event is refused
for the reason of the call. If the call does not fail, it is refused with
`policy`. Somebody who may not read the value is not told the reason. Make the
public change in another event, or store it where only the readers of the value
can read it.
`PerUser` and `PerSession` alone do not limit the readers of a value. To clear a
draft in the same event, declare it with readers, as in
`PerSession<Confidential<Default<string, "">, Private>>`, where `Private` is
`readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]`.
If one of these handlers also calls an instance in another space, that call
carries the limits of everything that decided any of them, including a value
that only another handler read. A verb there cannot change a public field with
it. In a space that not everybody can read, the call is also limited to the
members of the space if any of these handlers reads stored data.
If `once` sends the event, its answer and its error are for those who can read
everything that decided one of the handlers. An output that uses them shows
nothing to everybody else.

An output can show a `Confidential` value and needs no declaration for this. It
keeps the readers of the value, and nobody else gets it. If the type of the
output declares readers with `Confidential`, the compiler refuses a value that
some of them may not read.

An optional wish reads as `undefined` if the home or the space offers nothing
under that name. A required wish refuses the whole page then. In a view or
query, an optional wish also reads as `undefined` if the offer lacks the
integrity the wish requires. If the offer has another type or this person may
not read it, either wish is unavailable. An expression that uses it then shows
nothing, and the rest of the page stays. That also holds for a comparison with
`undefined`. To show something else, ask `isUnavailable` first. To offer to
make a missing profile, check for `undefined` on a wish with no integrity
requirement. If the `filter` of a list uses the wish and
no callback of that list asks `isUnavailable`, the page shows "This list is not
available." instead. Ask in the callback, as in
`filter((row) => !isUnavailable(s.profile) && …)`, or show the list only where
`isUnavailable` is false:

```tsx
// Shown at module scope.
import {
  isUnavailable,
  pattern,
  type PatternState,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

interface State {
  profile?: Wish<{ name: string }, "home", "profile">;
}
export const Greeting = pattern((s: PatternState<State>) => ({
  [UI]: (
    <p>
      {isUnavailable(s.profile)
        ? "Your profile cannot be shown here."
        : s.profile === undefined
        ? "You have no profile yet."
        : `Hello ${s.profile.name}`}
    </p>
  ),
}));
```

Home also offers the owner's registered resources instance. A consumer can
declare `resources?: Wish<InstanceRef<Resources>, "home", "resources">` where
`Resources` names the fields it reads from the interface in
`patterns/system/home/cards.tsx`. The owner calls `setResources({ provider })`
on Home to register the instance and `setResources({})` to clear it. Each viewer
gets the offer from their own Home across spaces. The wish is absent when the
viewer has no registration.

In a handler, an optional wish also reads as `undefined` if the caller may not
read the offer. For example, an agent that may use only this space cannot read
the person's home. So `undefined` in a handler does not prove that the person has
no profile. A handler is refused with a message that names the wish if it uses a
required wish without a value, or if the offer has another type. A handler that
does not use the wish runs, even if its state type lists it. If something that
only some people may read decided that the caller gets no offer, the handler
can store that it found none only where every reader may also read what
decided it. The same limits apply to the answer a rule gets from
`isUnavailable`. A handler that uses an offer below the required integrity
is refused even if the wish is optional.

**Submit a guarded draft.** A baker edits a public notice in
`draft: PerSession<string | undefined>`. If the edit handler checks the
issuer against shared state, the server can confirm an edit while a later
handler still reads an earlier draft. Pass the displayed text to the Post
button's handler.

In the view, define `const text = s.draft ?? ""` and `const send = post(s)`.
Use `<cf-input aria-label="Notice" value={text} oncf-input={edit(s)} />`
and put `onClick={() => send({ text })}` on the Post button.

Both handlers check `context.issuer` against the designated baker before
writing. Keep any role requirements on both.

- `edit` takes `{ detail: { value: string } }` and writes
  `s.draft = event.detail.value`.
- `post` takes `{ text: string }`. Trim `event.text`, reject a blank notice,
  then save the notice and clear the draft in the same handler.

Use this technique for text the user intends and is allowed to publish.
Passing an argument grants no permission to disclose confidential text.

**Keep a private field in its editor.** A `cf-input` or `cf-textarea` shows a
`Private` value only if it is a `PerUser` or `PerSession` text field, and the
control's one edit handler writes that field and nothing else. The compiler
refuses a control that would stay blank. Derive the other values in the view.
For example, a search box writes `s.query`, and the view passes `s.query` to
`searchText`.

When an edit must also change state that the view cannot derive, bind a second
handler to `onInput`. It runs after the edit handler, receives no text, and
leaves the private value in its editor. Every edit then sends two events. For
example, the Topics board forgets which list the viewer chose when they edit
the search text.

**Model requests.** `generateText` and `generateObject` use a rule whose
response persists. Neither the request nor the condition that triggers it
can read `PerSession` state. For example, a bakery can ask about its shared
menu while each tab keeps separate notes. Leave the notes out of the request.
If the question or answer needs to stay in one tab, these calls do not
support that. Moving the question to `PerUser` makes it follow the person
across tabs. Scope alone does not set confidentiality.

A request can read what another instance exports, as in
`generateText({ prompt: s.menu.title })`. That instance can be in another space.
If that space is on another server, this is not supported yet, and the request
stays pending. The values keep their labels. A value from another space is also
labeled with the people who may read that space, unless everyone may. If a label
does not let the service have the value, nothing is sent, and the `error` of the
request is `Denied`. A viewer who may not read the value causes no request, and
the view that shows the answer is unavailable to them. The compiler does not
support `isUnavailable` inside a request yet.

**Model requests for each row.** Call `generateText` or `generateObject` in a
`map` over stored rows to ask one question for each row. To keep the answers,
pass each one to `once`. The answers are then stored even when nobody has the
pattern open:

```tsx
// Shown as a compiled pattern.
import {
  generateText,
  handler,
  once,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Review {
  text: string;
  topic?: string;
}
interface State {
  reviews: Review[];
}

const setTopic = handler<{ review: Review; topic: string }, State>(
  ({ review, topic }) => {
    review.topic = topic;
  },
);

export default pattern((s: PatternState<State>) => {
  const save = setTopic(s);
  return {
    save,
    waiting: s.reviews.map((review) => {
      const answer = generateText({
        system: "Name the topic of this review in one word.",
        prompt: review.text,
      });
      const event = answer.result !== undefined
        ? { review, topic: answer.result }
        : undefined;
      return once(save, event, review.text).pending;
    }),
    [UI]: (
      <ul>
        {s.reviews.map((review) => <li>{review.topic ?? "Waiting"}</li>)}
      </ul>
    ),
  };
});
```

- Adding a review sends one request. Rows with equal prompts, and equal keys if
  you pass one, share one request and its answer if the same people can read
  them.
- Editing the text sends a new request. The third argument of `once` lets the
  new answer replace the stored topic. Without it, only the first answer is
  stored. An answer to the old text that arrives later is not stored.
- A failed request is sent again only when the text or its `key` changes, when
  the time in `freshness_interval_ms` has passed if you set it, or after the
  server has removed the stored answer. Store `answer.error` in the same way to
  show it. The error is `Timeout` if the service did not answer in time. It is
  `Expired` if the server did not send the request in time, for example because
  many others waited in front of it, or if an update of the pattern replaced the
  request before its answer was stored.
- To ask again with the same text, pass a `key` and change it:
  `generateText({ prompt: review.text, key: { of: review, attempt:
  review.attempt } })`, where the handler of a "Try again" button adds one to
  `review.attempt`. Only that review asks again. Without the row in the key, two
  reviews with the same text and the same attempt share one answer. Always use a
  value that the key did not have before: with an earlier key, the call shows
  the answer that was stored for it and asks nobody. Pass the attempt also in the
  third argument of `once`, as `` `${review.attempt} ${review.text}` ``, so that
  the new answer is stored. The key can be a text, a number, a boolean, a
  person, a row or a record of these. If the value can be missing, write what to
  use then, as in `review.attempt ?? 0`. The model does not get the key.
- Each call site sends at most 64 requests per second for one person, or
  `maxRequests` if you set it. The rest follow in the next seconds. The server
  can also have a limit for all requests of a person to a service. Visitors who
  are not in the member list of the space share one limit. Nothing limits the
  number of requests per day, so importing 5,000 reviews sends 5,000 requests.
- Keep such a list to about 100 rows for now. The server goes through the whole
  list again for each answer that it stores. Storing 100 answers took 3 seconds
  of processor time, 250 took 12, and 1,000 took 105. Other events of the space
  run in between. One more review in a list of 1,000 took 0.4 seconds.
- Write the instruction in `system` and pass the stored text as `prompt`. The
  rows of a long list share the work of one evaluation ("Send an event for each
  row" below). With 1,000 reviews, a review of up to about 7,800 characters is
  sent, and with 5,000 reviews one of up to about 1,400. A text that you build,
  as in `` `Name the topic: ${review.text}` ``, costs four times as much. A
  review that is too long sends nothing, and the server's log names the call.
- Write the `map` directly over the stored list, or over its `filter`,
  `toSorted` or `slice`. In a list that the pattern returns, as `waiting`
  above, the callback cannot use a constant that is computed before the `map`.
  Write that expression in the request.
- In a test, each `mock("model", { ok: "price" })` supplies one reply. The rows
  get the replies in the order of the list.
- A pattern used as an element, such as `<Card text={review.text} />`, cannot
  make a request. Make the request in the outer pattern and pass the answer to
  the element.

**Prefer row references over synthetic IDs.** Every stored row already has a
runtime identity, even when two rows have identical fields. Skip `nextId`,
`.length + 1` and generated string keys. Reserve explicit IDs for values people
read and type, such as an invoice number or a tool code.
A bare row type resolves to a reference only when it identifies one collection
unambiguously, so use distinct interfaces for separate collections.

- **Selection and handlers.** Declare `selected: PerSession<Row | undefined>`
  and compare `row === s.selected`. Sorting or filtering the view preserves the
  selection. Pass `{ row }` directly to a handler taking `{ row: Row }`. Use
  `s.rows.find((r) => r === row)` to look up the current row or
  `s.rows.remove(row)` to remove it.
- **Foreign keys.** Store the parent row on each child. With
  `interface Note { lesson: Lesson; body: string }`, append
  `s.notes.push({ lesson, body })` and read
  `s.notes.filter((n) => n.lesson === lesson)`. The same comparison works for
  `PerUser` and `Confidential` collections. On readable `PerSpace` lists, the server
  can use a lookup for comparisons with `===` on text, principals, references
  and flags, including conditions joined with `&&` or `||`. It tests every
  row if it cannot prove that skipping rows preserves the result, labels and
  fuel. A filter followed by `.length`, and calls to `.find` or `.some` on the
  list itself, still test the whole list.
  [Budget Tracker](../../../patterns/apps/budget-tracker/confidential.tsx) links
  each user's notes to shared expenses and marks the description confidential.
- **Removed rows.** A stored reference stays when its row is removed. Make the
  field optional if people can remove the row, as in `lesson?: Lesson`. It is
  then `undefined`, so `note.lesson?.title ?? "No lesson"` works in a view and in
  a handler that runs on the server. Through a required field, a view shows
  nothing in that one place. If the `filter` or the sort of a list reads through
  it, the whole list is unavailable. In a view or a handler,
  `isUnavailable(note.lesson.title)` is `true`. A handler that needs the title
  is refused. It can still compare the reference, replace it, or remove the row
  that holds it.
  - The optional field is `undefined` only for people who can know that the row
    was there. If a role or the signed-in person decides who sees the rows of
    that list, a shared reference stays, and reading through it shows nothing.
  - In a view that the browser evaluates, the fallback needs a session with
    [`removed-rows`](../../specs/compiled-row-runtime/17-connection-and-compatibility.md).
    A browser without that feature, or a session routed through another server,
    still shows the reference as present.
  - When a handler copies a reference between `PerSession` fields in the
    browser, the server learns of that copy from the next event that carries
    it. Until then the tab can still show the reference as present.

Omit `Default` inside `Presence<T>` when publishing should require an explicit
action. With `Default`, the session automatically publishes the default value
when it first reads the room
([LANG-131](../../specs/compiled-row-runtime/02-pattern-language.md#declarations-by-type)).
The [live status example](../../../patterns/examples/presence-status/main.tsx)
shows one entry per session, including separate tabs of the same principal.
In `cf test`, publishing renews the session's one-hour presence lease.
Use `wait({ hours: 1 })` to expire idle entries.

**Browser limitation for live joins.**
[LANG-132](../../specs/compiled-row-runtime/02-pattern-language.md#declarations-by-type)
calls for the browser to join live entries with stored rows.
[CLIENT-97](../../specs/compiled-row-runtime/09-client-and-rendering.md#presence)
requires stored rows and writes to survive a presence relay failure. A
different problem arises when the browser receives a valid live entry
but only a checked projection of the stored data. The projection for an
empty room cannot tell the browser how to combine that entry with the
missing inputs. The browser currently refuses a session-local pointer
update in this case. A remote pointer or one published alongside a
stored write can make the view unavailable until the pointer clears.

Keep the live list independent of the stored data to avoid this limitation.
For example, render pins in one list and map `present(s.pointer)` to a
separate overlay of coordinates. Test with a second tab while a pointer
is visible and again after it leaves.

**Shared editors in a shown instance.**
A page can show another instance whose view has a
[shared editor](../../specs/compiled-row-runtime/02-pattern-language.md#views),
`<cf-code-editor $value={note.body} />`. When the server offers
`editor-occurrence`, a person can edit text in the shown instance's own view,
including its conditions and lists. The instance saves the text. Without that
offer, the shown editor is read-only. Open the instance's own page if its
main template has an editor for the field.

A part such as `<Note />` can keep its own shared text. The server follows
the path from the open page to the editor before it sends the text or accepts
an edit. Two places that apply `Note` each have their own text.

One session can have 1,024 editors open in each space. An editor past that
number shows the text that was there when it opened, does not show later
changes, is read-only, and says why. For a page that shows more notes than that,
show the text of each note as plain text and link to the note's own page.

**Browser limitation for tab fields in a shown instance.**
Where a page shows an instance from a stored reference, a handler of the
instance that only writes `PerSession` fields does nothing. If a person types a
draft there, the text does not appear, and the instance's other handlers do not
save it. Keep the draft in a `PerUser` field if other pages show the instance.
A handler that also writes a stored field works, and the page shows what it
leaves in a `PerSession` field.

**Stored fields in a part.**
A part such as `<Rating recipe={recipe} />` can keep a number of stars of
its own. Give the field a default, for example `PerUser<Default<number, 0>>`.
The first write stores it. Each place that applies the part has its own
value. In a list of stored recipes the rating stays with its recipe through
a `map`, a change of order or a filter that hides it. If the recipe chooses
which pattern to show, each pattern keeps a separate rating. Switching
back brings back the rating for that pattern. Removing the recipe removes
all of its ratings. Use `PerSpace` for one value that everyone who can read
it shares.
`PerUser` gives each person a separate value. Declare who may read the
value if it must stay private.

A part can keep a `PerSession` field with a default. When the browser draws
the part, it keeps the value in the tab. When the server draws a pattern
chosen by a value and binds its state, it keeps the tab fields on that
connection. This works for parts beside the chosen pattern and inside it
too. It also works on an instance other than the root of a space whose page
shows the result of `generateText`, where the server draws the parts as well.
Reloading the page starts those counters or drafts at their defaults.

If the server needs to draw the parts, pass each `PerUser` input without
a default from the page. Leaving one unbound keeps the parts in the
browser, even when a pattern chosen by a value keeps its own state.

Where the browser draws the parts and one of them keeps a tab field, a part
that gets a list from the page is missing. In that case keep the field in the
page, pass the part the value, and pass a handler of the page as a `Verb` for
its control.

If the page omits a required input that has no default, the place of the part
shows "This page does not exist, or you cannot open it." The rest of the page works.
A part that fails for another reason shows the same text. Where the browser
draws the parts, they share the limits of the page. Reaching one of these
limits ends the page.

A page or a part can pass an instance that only computes values to one
part. For example, given `const greeting = Greeting({ name: s.name })`,
`<Shown greeting={greeting} />` can show `s.greeting.result`. The input
of `Shown` declares `InstanceRef<{ result: string; [UI]?: JSX.Element }>`
because `Greeting` has no view. The result follows changes to the name.

A page can pass a stored field to a part, as in
`<Rating stars={state.stars} />`. When the server draws the part, its handler
can read and write that field. Declare the same scope on both sides. A change
to a `PerSpace` field appears for everyone who can read it. A change to a
`PerUser` field updates the row for the person who pressed the control. The
field's label and write rules still apply.

If a part keeps a `PerSession` field, keep the writer of the stored field in
the page and pass the handler as a `Verb`. The compiler gives a notice
(`DATA-36`) for a handler that needs storage the part cannot use, including a
list the part would store itself. A page can also show an
[instance](#show-another-instances-view) of the pattern, which stores its own
fields.

**Browser limitation for wishes in a part.**
A part that a page applies can declare a
[wish](../../specs/compiled-row-runtime/02-pattern-language.md#composition)
itself. The server resolves it and composes the page. A wish does not make the
server compose a page that has, at any depth, a part with a field of its own.
This applies to an unbound `PerSession` field or an unbound `PerUser` field
without a default. Unless something else on the page needs the server to
compose it, the browser does. The browser cannot resolve a wish, so each wish that a part of
this page declares is unavailable: `isUnavailable` returns `true` for it, and
any other expression that uses it shows nothing. The rest of the page is shown.
A part with an unbound `PerUser` or shared field that has no default shows
"This page does not exist, or you cannot open it."
If the browser composes a page that also has a text editor, the place of an
optional instance from a stored reference stays empty. Where the server composes
the page, a text editor makes no difference.

Declare the wish on the page and pass its value to the part to avoid this
limitation.

In a long list, also pass a plain value such as the viewer's name to the part of
each row. If the part declares the wish itself, the server composes the part of
every row. The first view is then larger, and the server composes every row
again after each change to the list, although it sends a browser only the parts
that changed. For a value that is an instance, such as the viewer's profile, the
server does this in both cases.

Scope decides which state is selected. A confidentiality label limits who can
read a value and follows it into derived results. Put the scope wrapper
outside `Confidential` and `Default` innermost. For a private note use
`PerUser<Confidential<Default<string, "">, Private>>` where `Private` is
`readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]`.
Protect the collection itself if even the existence of an entry is private.
A label on a field alone can leave the count visible.

Use `PerUser<Confidential<Default<Text, "">, Private>>` for a private text.
A shared field has one value for everybody. Under the proposed rules in
[specs#173](https://github.com/commonfabric/specs/pull/173), a shared field
whose only reader is `CurrentPrincipal` would be readable by its last writer.
Shared `Text` would keep the first writer's restriction because it keeps
the history of edits. Keep private drafts in separate user partitions.

For text that someone else supplied, give the field a caveat clause.
Use a type such as
`type Risk = { type: "https://commonfabric.org/cfc/atom/Caveat"; kind: "prompt-injection-risk-unscreened"; source: "cfrow1:2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a" }`.
Use the public reference of the source entry for `source`. It is a
literal in the published pattern and travels with the value. Keep private
row identifiers, messages and addresses out of it. The compiler expands
standard prompt names to concept URIs. A different kind needs a full URI.

Put the acting person's `User` clause and `Risk` in separate positions of
the same tuple for a personal field. Use
`PerSpace<Confidential<AuthoredForCurrentUser<WriteAuthorizedBy<string, typeof publish>>, readonly [Risk]>>`
for text supplied for the room. The latter accepts a person or a delegate.
A reader can still require direct authorship. A caveat follows a computed
title, and an agent quotes the title even when it works for the writer.
A caveat releases no private data. A copy into a room still needs the
release of each private clause.

For an audience supplied as a principal or roster input named `participants`,
use `Confidential<string, readonly [UserRole<"participants">]>`.
Each listed principal can satisfy that clause. Everyone must be able to read who
is listed, but it does not matter who chose the names. Use `AnyOf` for
alternatives across several inputs. To change the audience, update the input
binding for `participants: Principal[]`. Restrict who can edit that field.
A list inside an unrelated row cannot supply this binding. To manage access to
a whole room, use a separate space and change its membership.

If the role is the only way to read a field, an empty list means nobody can
read it yet. The rest of the instance works as usual. A person with permission
to write the field can still write it. People who join later can read earlier
values unless those values have restrictions of their own.

A person who loses the role can no longer read a field that names the role
alone. That does not hold for every value. A value can keep the people whom a
role had when the value was written. That happens to an event argument that
declares readers itself, to what a handler copies or computes from a protected
field, and to a row that a new instance gets if one clause names both the role
and `CurrentPrincipal`. Such a value does not open to somebody who comes into the
list later. If its field also names `CurrentPrincipal` in the same clause, as in
"the person who writes it or a baker", **somebody who has left the list still
reads it**. This is a known fault, SIDE-323.

To end somebody's access, store the value in a field whose readers are the role
alone, `Confidential<string, readonly [UserRole<"participants">]>`, or use a
separate space and take the person out of it. Neither takes back what they have
already received. An event argument that only the people of a role may read is
refused if its sender is not one of them.

An instance that names a role needs a value for that input when it is made. Pass
an empty list, also if the input has a default.

Test removal from the audience as well as admission. A view filter alone
cannot enforce confidentiality.

When a handler changes the stored `participants` list, open pages gain or
lose the protected values. The event runs with the people on the list before
the change. The new list applies to the next event. If the stored list becomes
private, nobody has the role (SIDE-271). When an instance borrows a collection
from another instance of the same pattern, fixed reader lists must match at
creation. A role that a handler can edit contains the people who have it in
both instances. A branch shows its rows to the current members of the role in
the live space.

Use an ordinary `handler<Event, State>` for filters, selections and shared
edits. A reader can run it, read a stored list, change the tab's `PerSession`
values and write their own `PerUser` values. In each instance, a person below
`writer` has 1 MiB of personal storage. Personal rows, saved rule results and
`PerUser` fields on shared rows count toward that limit. A reader's act starts
no paid request. Test the control with a second person and a second tab.

By default, writing shared state or creating an instance needs a writer. If a reader
presses "Save" and the handler attempts a shared write, the whole event is
refused, even if the new value equals the old one. A path that makes no such
write can succeed. A called instance checks the person's role in its own space,
so a reader can add to a [board in another space](#call-an-instance-in-another-space)
where they are a writer.

`RequiresOwner<Event>` reserves the whole handler for owners. Use it for
actions such as locking a board. `AdmitsSender<Event>` allows all four roles to
make the handler's writes, subject to deployment settings and policy. Use it
for a guest book or a poll where readers may add shared rows. A sender needs
an exported verb and cannot open a page.

To choose which controls to show, get `viewer` from the pattern body's second
argument with `(state: PatternState<State>, { viewer })`. Import `myRole` from
`@commonfabric/pattern-language` and read the viewer's role in the current space
with `const role = myRole()`. Show ordinary editing controls when
`role === "owner" || role === "writer"`. Use `role === "owner"` only for
controls bound to `RequiresOwner` handlers.

`members()` lists the entries in the space and their roles. A person's entry
has a `subject` and a group's entry has a `group` string. Only an entry where
both are `undefined` names everyone. The entries have a fixed order that
means nothing to a person, with the entry for everyone last. Sort them before
you show them, for example by role and then by the name that your own rows hold.
The [Loom](../../../patterns/system/loom/main.tsx) does this for its roster.

## Show what depends on the time of day

A page gets the time from the second argument of the pattern body. This page
lists the slots that start after the current quarter of an hour began:

```tsx
// Shown as a compiled pattern.
import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

type Slot = { label: string; start: number };

export default pattern((s: PatternState<{ slots: Slot[] }>, { time }) => {
  const now = time({ minutes: 15 });
  return {
    [UI]: (
      <ul>
        {s.slots.filter((slot) => slot.start > now).map((slot) => (
          <li>{slot.label}</li>
        ))}
      </ul>
    ),
  };
});
```

`time` returns the start of the current period in seconds since 1970. That is
the unit of `time` in a handler, so a handler can store a time that the page
compares. State the period as `{ minutes: n }` or `{ hours: n }`, with a literal
that divides a day evenly. One minute is the shortest. For the date alone, use
`utcDay`. For the hour that a clock shows in a time zone, use
`Temporal.Instant.fromEpochMilliseconds(now * 1000).toZonedDateTimeISO(zone).hour`.

The result can be almost one period old. The page above shows a slot at 10:05
until 10:15, and a time that a handler has just stored can be later than `now`.
Periods are counted from midnight UTC.

At the end of each period, every open page that reads it is evaluated again,
even if nobody writes. A request to a model whose prompt contains the time is
then sent again. Choose the longest period that is good enough. The end of a
period does not send an event of `once`: an event that depends on the time goes
out with the next change in the space. In `cf test`, `wait(900000)` moves the
clock on by 15 minutes.

## Show each reader the rows they may read

Members of a space can share one list in which some rows are for some of
them only. Suppose customers of a bakery leave reviews, and each review is
for its author and the baker. A list reads every row of its collection, so
one review that a customer may not read refuses that customer the whole
page. Two declarations let a list leave such rows out. The stored collection
permits it with `AllowListingSkip`, and a list on the page asks for it with
`listWithSkip`.

```tsx
// Shown as a compiled pattern.
import {
  type AllowListingSkip,
  type AnyOf,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  listWithSkip,
  pattern,
  type PatternState,
  type Principal,
  UI,
  type UserRole,
} from "@commonfabric/pattern-language";

type Readers = readonly [
  AnyOf<
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: CurrentPrincipal;
      },
      UserRole<"baker">,
    ]
  >,
];

interface Review {
  text: string;
}

interface State {
  baker: Principal;
  reviews: AllowListingSkip<Confidential<Default<Review[], []>, Readers>>;
}

const add = handler<{ text: Confidential<string, Readers> }, State>(
  ({ text }, s) => {
    s.reviews.push({ text });
  },
);

export default pattern((s: PatternState<State>) => ({
  add: add(s),
  [UI]: (
    <ul>
      {listWithSkip(s.reviews).map((review) => <li>{review.text}</li>)}
    </ul>
  ),
}));
```

The [bakery reviews example](../../../patterns/examples/bakery-reviews/main.tsx)
adds a form and a total for the baker. Its test checks the page of two
customers and of the baker.

- **Label the values where they enter.** Keep the label on the event's field
  as well as the declaration on the collection. Give the draft its own label
  and check the page of a second member in the test.
- **Check who else reads a review.** Under the proposed rule in
  [specs#173](https://github.com/commonfabric/specs/pull/173), the row would
  keep the author and the people in the baker role when the review is added.
  A new baker would have no access to earlier reviews through that clause.
- **Each row keeps its label.** The list as a whole has the labels of the rows
  it shows, and of no others. A reader is not told that rows are missing, so
  choose a heading such as "Your reviews" over "All reviews".
- **Counts and totals need every row.** `s.reviews.length` and a sum with
  `reduce` are refused to a reader who may not read all the rows, even when
  the collection has the permission. This also holds inside the list's own
  callback. A smaller number would look like the real one. Compute them only
  for somebody who may read every row, as in
  `{viewer === s.baker && <p>{s.reviews.length}</p>}`.
- **Whole rows are left out, not single fields.** When a reader may read a row
  but not one of the fields that the list shows, the page is refused.
- **Filter, sort and shorten afterwards.** `listWithSkip(s.reviews).slice(-20)`
  shows the last twenty reviews that the reader may read.
  `listWithSkip(s.reviews.slice(-20))` needs every review to find the last
  twenty, so one withheld review refuses it.
- **Write it in the list on the page.** Call `listWithSkip` in the expression
  that is mapped to elements. A constant or an export cannot hold its result.
  Keep the list in the pattern that owns the collection. A pattern that is
  mounted in another one cannot leave out rows yet.
- **Permit it on the collections that the callback reads.** A callback that
  looks up a name in `s.people`, or reads `review.by.name` from a reference,
  needs `AllowListingSkip` on `people` too. A lookup still needs every row of
  `people`.
- **Prefer a personal partition when nobody else reads the rows.** `PerUser`
  needs neither declaration.

## Search text

`searchText` finds the rows whose text holds the words of a query, best match
first. Suppose a bakery has orders for several shops, and a clerk searches the
open orders of one shop by customer and note.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  searchText,
  UI,
} from "@commonfabric/pattern-language";

interface Order {
  customer: string;
  note: string;
  shop: string;
  done: boolean;
}

interface State {
  orders: Default<Order[], []>;
  shop: PerSession<Default<string, "Harbor">>;
  query: PerSession<Default<string, "">>;
}

const add = handler<Order, State>((order, s) => {
  s.orders.push(order);
});
const setQuery = handler<{ detail: { value: string } }, State>((event, s) => {
  s.query = event.detail.value;
});

export default pattern((s: PatternState<State>) => {
  const open = s.orders.filter((o) => !o.done && o.shop === s.shop)
    .map((o) => ({ customer: o.customer, text: `${o.customer} ${o.note}` }));
  const hits = searchText(open, s.query, { fields: (o) => [o.text] });
  return {
    add: add(s),
    [UI]: (
      <main>
        <cf-input
          aria-label="Search orders"
          value={s.query}
          oncf-input={setQuery(s)}
        />
        <ul>{hits.slice(0, 20).map((hit) => <li>{hit.row.customer}</li>)}</ul>
      </main>
    ),
  };
});
```

The server keeps an index of the words for each `searchText` call, so a search
reads only the rows that hold them. This works for a stored collection and for
any chain of `filter` and `map` over one, under these conditions:

- **The callbacks read only the row they are given.** They do not follow a
  reference or read another collection.
- **Other values are compared with `===`.** In a `filter`, a term such as
  `o.shop === s.shop` or `o.baker === viewer` compares a value of the row with
  an input of the pattern or with the viewer. Join such terms with `&&`.
- **There are at most 32 steps.** Each `map` and each term of a `filter` is a
  step.

A search is refused when a callback or a searched field reads a value that the
viewer may not read. A `filter` runs for every row, so this includes rows that
it leaves out. What follows the `filter` runs only for the rows that it keeps.
The terms of a `filter` run from left to right, so begin with the one that
leaves out the rows with such values.

Any other search reads its whole input each time, and is refused when the input
has more than 4,096 rows. The compiler then gives a notice that names the
reason. Often a comparison can be stored with the row. For example,
`o.total > s.limit` cannot use the index, and `o.large === s.large` can when the
handler writes `large`.

## Send an event for each row

`once(verb, event)` inside a `map` calls a verb once for each row of a stored
list. The change of the row causes the call, so nobody has to have the page
open:

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  once,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Order {
  cake: string;
  ready: boolean;
}

interface State {
  greeting: Default<string, "Good news">;
  orders: Default<Order[], []>;
  notices: Default<{ text: string }[], []>;
}

const notify = handler<{ text: string }, State>(({ text }, s) => {
  s.notices.push({ text });
});

export default pattern((s: PatternState<State>) => {
  const send = notify(s);
  return {
    send,
    notices: s.notices,
    waiting: s.orders.map((order) =>
      once(
        send,
        order.ready
          ? { text: `${s.greeting}: your ${order.cake} is ready.` }
          : undefined,
      ).pending
    ),
  };
});
```

The pattern has to return the verb that `once` calls, as `send` above.

A page can show the `pending`, `result` and `error` of a call, and it changes
when the call finishes. A third argument is a key, as in
`once(send, event, order.cake)`: the call sends its event once more for each new
key.

On some pages a press has no immediate result. It takes effect on the page when
the server has answered. These are pages that show a call of `once` or `agent`
with a key, because only the server can find the state for the current key, and
pages that show a call whose result is a reference. The same holds for a page
that embeds an instance whose page or returned values read a call, and for one
that lists instances with `Members` when a pattern in the space that fits the
list reads a call.

Anybody who may change the row can make the call due, also a person who may only
send events to the space. The call always runs as the creator of the instance.
It reads what the creator may read, and its result has the readers of what it
read. It is not a gesture of the creator, so it cannot call a verb that needs
one.

An `agent` call works for the person whose change made it due, with that
person's access. A reader's change starts no request. The call gets the error
`budget`, and the reader's own change stays saved. If the person may only send
events, the call waits for the next change by a writer and runs for that
writer.

On a server, the space puts an `agent` request in its outbox. The person's
harness claims it there and sends progress and an answer. If no harness
answers within a day, the pattern gets an `error` that explains why the
request ended. In `cf test`, a mock answers it.

Write `once<PerUser<Result>>(send, event)` for a call that each person makes
for themselves. The call runs as that person when their own change commits
and `event` has a value for them. For example, a reader can select an item
and have the call save a note in their own `PerUser` list. Each write needs
the role for its scope or the role the handler declares. An ordinary handler
needs a writer to change the shared list.

Opening a page can also send the call if the person may write to the space
and the page reads the call. Opening it as a reader leaves the call pending.
A page sends the calls of its own pattern. For an embedded instance, open
that instance's own page or change something in it.

A call that runs as the creator stays pending if the creator belongs to the
space and can read the instance but lacks the role for a write. A grant of
a higher role makes the server try again. For example, a creator promoted
from sender to reader can save a personal copy. A shared edit by an ordinary
handler waits until the creator becomes a writer.

If the creator loses membership or access to the instance, the next person
who can read the instance and makes a change can see a due call fail with
`creator-lost-access`. That key keeps the error. Other keys can run once
the creator has access again.

The events that calls send can make other calls due, and an agent can change
data that starts the next agent. A chain of calls ends after 32 steps. The next
call is not sent, and its `error` says that the count starts again when a person
acts. Show `error` where the person sees the call, so that they learn why the
work stopped. An agent that adds many rows is one step in the chain of each row.
A run and its children keep the count when they act and when the run returns
its result. A model or service response starts a new count.

An order can be private to some members, so that the creator may not read it.
Write the callback so that this does not stop the other rows:

- **Read only the row and single values.** The callback above reads its order,
  and `s.greeting`, which is one stored value. Each row is then evaluated on
  its own. An order that the creator may not read, or whose text cannot be
  computed, sends no event, and every other order does. Once the order can be
  read and its text computed, the next change in the space sends the event.
- **Read another list in a way that is the same for every row.** A row that the
  order refers to, such as `order.customer.name`, is fine. So is
  `s.orders.length` or a text such as `s.cakes.map((c) => c.name).join()`. The
  server computes it once, before the rows. Every event depends on it: if the
  creator may not read one of the cakes, or the text cannot be computed, no order
  sends its event, and each event has the readers of all cakes. A change to
  `s.cakes` evaluates all orders again.
- **Do not search a list for each row.** The row's index, the array argument of
  the callback, or a search that depends on the row, such as
  `s.cakes.filter((c) => c.order === order)`, joins all rows. One row that the
  creator may not read then stops every event, and each event has the readers of
  the whole list. Store a reference to the other row instead.
- **Map the stored list itself, or a `filter` of it.** A sort, a `slice` or a
  `flatMap` before the call also joins all rows.
- **Compute texts inside the callback.** In a list that the pattern returns, as
  `waiting` above, a constant that is computed before the `map` and used in the
  callback joins all rows too. A list on the page does not have this limit.
- **Expect a long list to take several turns.** Each order may do as much work as
  a call without a list. If all orders together need more than eight such calls,
  the server does the rest in later turns, and other events of the space run in
  between. A change to one order evaluates only that order. A change to
  `s.greeting` evaluates all of them. An order that needs more work than one call
  may do sends nothing, and the server's log names the call.

One change can make the calls of many orders due. The server sends up to 64 of
them right after a person's change and the others in groups, so that people can
use the space in between. After a change in another space, it sends all of them
in groups. An order whose event is `undefined` again when its turn comes sends
nothing, so let the condition last as long as the calls need.

One change can make the calls of many orders due. The server sends up to 64 of
them right after a person's change and the others in groups, so that people can
use the space in between. After a change in another space, it sends all of them
in groups. An order whose event is `undefined` again when its turn comes sends
nothing, so let the condition last as long as the calls need.

## Read a long text in several events

One event has a fixed amount of work, its fuel, and stores nothing if it needs
more. To read a text that is longer than one event can search, store the text
and how far it is read. `once` then sends an event for each part:

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  once,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  text: Default<string, "">;
  imports: Default<number, 0>;
  from: Default<number, 0>;
  links: Default<{ url: string }[], []>;
}

/**
 * The least and the most UTF-16 code units of a part. The longest text that a
 * field can hold has 27 parts of the least size.
 */
const LEAST = 40_000;
const MOST = 50_000;

const load = handler<{ text: string }, State>(({ text }, s) => {
  s.text = text;
  s.imports += 1;
  s.from = 0;
});

const readPart = handler<{ from: number }, State>(({ from }, s) => {
  // Everyone who may write can call a verb, so it checks what it is sent.
  if (from !== s.from) return;
  let part = s.text.slice(from, from + MOST);
  if (from + part.length < s.text.length) {
    // A part must not cut a link, so end it after the last space or line end.
    const words = part.slice(LEAST).match(/^[\s\S]*\s/);
    if (words === null) throw new Error("A word is too long for one part");
    part = part.slice(0, LEAST + words[0].length);
  }
  for (const link of part.matchAll(/https?:\/\/\S+/g)) {
    s.links.push({ url: link[0] });
  }
  s.from = from + part.length;
});

export default pattern((s: PatternState<State>) => {
  const next = readPart(s);
  const size = s.text.length;
  const reading = once(
    next,
    s.from < size ? { from: s.from } : undefined,
    { imports: s.imports, from: s.from },
  );
  return {
    load: load(s),
    next,
    [UI]: (
      <section>
        <p>
          {reading.error !== undefined
            ? `The import stopped: ${reading.error}`
            : s.from < size
            ? `Read ${s.from} of ${size} characters`
            : "Everything is read"}
        </p>
        <ul>{s.links.map((link) => <li>{link.url}</li>)}</ul>
      </section>
    ),
  };
});
```

- **The key names the import and the part.** The third argument of `once` is the
  key, and one event is sent for each key. With the position alone, a second
  text would never be read, because an event for position 0 was sent before.
- **At most 32 events may follow one another** after one change. The next one is
  refused, `reading.error` is `budget`, and what the others stored stays. It is
  not tried again, so the page would say "Read 640000 of 900000 characters" for
  ever if it did not show the error. Choose the least size of a part so that
  the longest text needs fewer than 32. A text has at most 1,048,576 UTF-16 code
  units, the unit that `length` counts: an emoji counts as two or more.
- **A part ends after a space or a line end.** Otherwise it could cut a link,
  and half of the link would be stored. Where the last 10,000 characters of a
  part have neither, the handler throws, and `reading.error` is `handler`.
- **Each event is stored on its own.** Readers see the parts arrive, and a
  failure in a later part does not take back an earlier one. A second text that
  arrives during the reading replaces the first, and the links that were found
  stay.

An answer from outside starts the count again. So a pattern can read any number
of pages, each of which names the next one:

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  fetchJson,
  handler,
  once,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Page {
  subjects: string[];
  next?: number;
}

interface State {
  imports: Default<number, 0>;
  page: Default<number, 0>;
  mails: Default<{ subject: string }[], []>;
}

const start = handler<void, State>((_, s) => {
  s.imports += 1;
  s.page = 1;
});

const save = handler<{ at: number; page: Page }, State>(({ at, page }, s) => {
  if (at !== s.page) return;
  for (const subject of page.subjects) s.mails.push({ subject });
  s.page = page.next ?? 0;
});

export default pattern((s: PatternState<State>) => {
  const next = save(s);
  const answer = fetchJson<Page>({
    url: s.page > 0 ? `/mails?import=${s.imports}&page=${s.page}` : undefined,
  });
  const saving = once(
    next,
    answer.result !== undefined
      ? { at: s.page, page: answer.result }
      : undefined,
    { imports: s.imports, page: s.page },
  );
  return {
    start: start(s),
    next,
    page: s.page,
    count: s.mails.length,
    problem: answer.error ?? saving.error ?? "",
  };
});
```

Each `once` sends at most 64 events in a second. If more pages arrive, the rest
goes on by itself in the next seconds. After a page that failed, `answer.error`
stays until the request is sent again: when it changes, when the time in
`freshness_interval_ms` has passed if you set it, or after the server has removed
the stored answer. If a page names itself or an earlier one as the next, the
import ends there, because `once` sends one event for each key.

## Name requests, searches and pattern references

A pattern can have several requests, such as `once`, `agent` or `fetchJson`. An
update recognizes each one by the constants, properties, attributes and mapped
lists around it, and by the operation and the handler that it calls. It
recognizes a pattern reference in the same way, by the name that you apply, such
as `room.editor`. The same holds for a call of `searchText`, `nearest` or
`requireIntegrity`, and for an instance that a handler makes through a
reference. The name of such an instance also has the field that the handler sets
or the list that it adds to. Adding, removing or moving one of these leaves the
others with their stored state. After a new name for one, the save asks whether
it is still the same one.

An update recognizes a `fetch` in a handler by its method, the function that it
is in, and its address as you wrote it. After you change one of them, the save
asks whether it is still the same call. A change elsewhere, such as in the body
of a function that gives the address or in a field of a record, can change the
address without that question. A handler that has a second call with the same
method and address needs a function for it, such as
`const again = () => { fetch({...}); };`, which you call as `again()`.

Give each request a constant that holds nothing else, such as
`const summary = agent(...)`. A constant that takes fields out of a request,
such as `const { result, pending } = agent(...)`, is named by all of its fields,
so the save also asks after you add one. Two calls with the same name cannot be
told apart, and the compiler asks for a constant for each. To show a pattern
reference twice in one view, give the reference two constants, such as
`const First = s.editor` and `const Second = s.editor`, and write
`<First/><Second/>`.

## Review a saved copy

Decide who can read the draft, the saved copy and the result. For example,
two bakers might review a catering order while one keeps editing. Save the
date and item list together. Show the saved fields beside the review button
and read those same fields in its handler. Editing the draft then leaves
the decision unchanged.

Pair the write policy with its control. A field declared as
`TrustedActionWrite<T, typeof commit, "Reserve", "Bakery">` requires
`commit` and the named gesture. Deleting a row writes all its fields.
If the row has this field, deleting it also needs `commit` and the
Reserve press. Declare `data-ui-pattern="Bakery"`
and `data-ui-event-integrity="Bakery"` on the control or a parent in the
same template. Put `data-ui-action="Reserve"` and `onClick={commit(state)}`
on the button. Use `discloses={[state.savedDate, state.savedItems]}` when
the date and item list are the two strings under review. Show each disclosed
value in the same template.

To create a private space in a handler, call `createSpace(Room)` with a
named pattern that needs no arguments. The result is an `InstanceRef` to
the root. You can store it in a row and call its verbs in the same handler.
For example, `const room = createSpace(Room)` can be followed by
`room.invite({ name: "Ben" })` if the room exports that verb. The call
waits for the root. The caller owns the space. Recording an invitation
does not itself give Ben access.

To show a membership change, put `<cf-access value={act}/>` inside the
button and list the same value in `discloses={[act]}`. For example, use
`const act = { act: "invite", subject: guest, role: "writer", space: room } as const`
where `guest` is a principal and `room` is the space's public DID. The host supplies
the names the viewer knows. A name in the button's own text cannot name the
person or the space in this display.

An `Access` value describes one change. Use `give` or `invite` with a
`subject` and a `role` of `reader`, `writer`, or `owner`. Use `take` with
a `subject`, `delete` with the number of `members`, or `link` with a `role`,
a positive `limit` on uses and an expiration time `until` in Unix milliseconds.
Every act names its `space`. Each act in the press has its own display.

For a one-press change in this space, use `space: "here"`. For example, show
`{ act: "give", subject: guest, role: "writer", space: "here" } as const`
on the button and call `space().give(guest, "writer")` in its handler.
This grants access immediately. The `invite` act describes an invitation
that the person can accept later. It cannot authorize an immediate grant.
Use `space().take(guest)` to remove the person's entry. Either call can
name the literal `"everyone"` instead of a principal. Its role can be
`reader` or `writer`. Use `space().delete()` with a
display that gives the current number of entries. The owner must press a
control that shows the exact change. The membership change and any roster
writes in the handler commit together. A different role or person in the
handler prevents both writes.

A person with a personal membership entry can call `space().leave()` without a
reviewed control. The call removes only that entry. Access through
`"everyone"` continues. The last owner cannot leave.

In a list, the event can also send other fields of the item that the control is
in. An example is `onClick={() => reserve({ price: slot.price })}` on a control
that discloses `slot.name`. If the price is another one when the event arrives,
the press is refused, and the person is told that the page changed. A handler
reads its state when the event arrives, so it can find a newer value there. Send
in the event what the person decided on. If the exact value matters to them,
disclose it too. A press right after typing waits in the page, and only what the
control discloses is fixed at that moment.

`TrustedActionUiContract<T, "Reserve", "Bakery">` requires the gesture
independently of any restriction on which handler writes the field.

A handler can add a row and leave out a field that needs a press or names its
writer. The row then starts with the default that you declare for the field.
Nobody wrote that default, so it does not count as pressed or written by the
named writer. The same holds for a field that belongs to one person: somebody
else can add the row, and only that person can fill the field later. A handler that gives the field a value, in the new row or later, has to
meet every restriction that the field declares.

For a conditional event binding, put the three attributes on the control
itself and show the disclosed values inside it. Each branch has its own
template. Bind reviewed clicks to the control itself. A click on a `<label>`
can also activate its associated control, so the verifier rejects reviewed
clicks on labels.

Patterns choose their own names. A trusted click or keyboard
activation signs the matching control directly. A control without
`data-ui-action` supplies no gesture proof, even when it forwards a key
press. See [reviewed pattern actions](../../development/cf.md#reviewed-pattern-actions).

A press counts only if the person could see the text of the control and every
value in `discloses`. The page ignores a press on something covered,
transparent or cut off, or on text less than 8 pixels high, and says so. If the
control is scrolled out of view, the page scrolls to it and asks for another
press. A disclosed value outside of the control may be scrolled away. A change
of a disclosed value cancels a press that has begun, and a new press counts at
once. Do not disclose a value that changes all the time, and do not place a
sticky header or a badge over a disclosed value. Text that is not disclosed,
such as a count of votes, can change at any time.

A disclosed value that ends in an ellipsis is cut off, so no press on its
control counts. `cf-chip` shortens a label over 200 pixels, `cf-list-item`
shortens a label that does not fit, and so does `cf-text` with `truncate`. Let
the text of a disclosed value wrap, or show it in full beside the control.

Check the audience separately. The
[Staged Publish example](../../../patterns/examples/cfc-staged-publish/main.tsx)
uses public fields at every stage. Its `RequiresIntegrity` fields check for
evidence of the preceding step. `discloses` binds the gesture to the values
shown to the reviewer. Neither authorizes new readers.

If only the bakers may read the saved copy, keep that restriction on the
reviewed copy too. With `UserRole<"bakers">` as the sole reader clause,
the compiled language has no rule that releases the copy to everyone on
a signed click. A [module policy](../../../runtime/core/compiler/README.md#module-exchange-declarations)
can satisfy its own clause. It cannot remove the bakers' clause.
Making the draft public and hiding it in the view leaves it unprotected.

A pattern in a view can require integrity too. If its input has the type
`RequiresIntegrity<string, Reviewed>` and gets a text without the claim, nothing
is shown at its position. A list of texts counts as one value, so
`RequiresIntegrity<string, Reviewed>[]` requires the claim of the whole list, as
`RequiresIntegrity<string[], Reviewed>` does. A stored list can have the claim.
A list that the view makes does not have it, even if each text in it does. Where
the input requires an author, the compiler refuses such a list. Show one pattern
for each text instead: `{texts.map((text) => <Quote text={text} />)}`. Each one
then decides about its own text. A slice of a text has no author, so nothing
is shown for it. On a single text, `trim`, `trimStart` and `trimEnd` keep its
author and the mark that a person entered it. Mapping `trim` over a list
does not give the resulting list an author.

For a list of stored rows, require the claim on a field of the `interface`, as
in `interface Item { text: RequiresIntegrity<string, Reviewed> }`. If a text in
one row does not have the claim, a view that shows these texts is refused as a
whole, also with `listWithSkip`.

The compiler [checks handler flows](../../specs/compiled-row-runtime/03-compiler-and-plan.md#static-flow-checking)
by default. If the compiler can establish that a write fails on every path
to it, it reports a `D18` error. A refusal on some paths can produce a
notice. If a decision depends on a roster, the pattern can compile
without a notice and the write can still be refused. Test the signed action,
an unsigned call and what a reader outside the roster can see after each.

## Let a button start an agent

`agent(...)` asks the person's own agent for a run. The run can read and answer.
It can change something only if the person told it to. A press tells it so where
the field that the press writes is declared with `CommandByAction`. The handler
stores the text of the control there, and the request passes this text on:

```tsx
// Shown as a compiled pattern.
import {
  agent,
  type CommandByAction,
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  order: CommandByAction<Default<string, "">, typeof place, "Order", "Bakery">;
  presses: Default<number, 0>;
  baked: Default<string, "">;
}

const place = handler<void, State>((_, state) => {
  state.order = "Order bread";
  state.presses = state.presses + 1;
});

const bake = handler<{ loaf: string }, State>(({ loaf }, state) => {
  state.baked = loaf;
});

export default pattern((state: PatternState<State>) => {
  const run = agent<{ answer: string }>(
    state.order === "" ? undefined : {
      prompt: ["Use the tools of this bakery.", state.order],
      key: state.presses,
    },
  );
  return {
    bake: bake(state),
    baked: state.baked,
    [UI]: (
      <main data-ui-pattern="Bakery" data-ui-event-integrity="Bakery">
        <button data-ui-action="Order" onClick={place(state)}>
          Order bread
        </button>
        <p>{run.pending ? "Working" : run.error ?? state.baked}</p>
        <p>{run.stopClass ?? ""}</p>
      </main>
    ),
  };
});
```

When a run fails, use `run.stopClass` to decide what to offer. For a model
service failure (`gateway`), offer to try again. For a limit (`limit`), ask the
person whether to continue. The other classes are `canceled`, `configuration`
(including an unknown profile), `refused` and `other`. The class and the
message in `run.error` have the same readers as the result. Both are absent
while the request waits and when it succeeds.

`CommandByAction` takes the same arguments as
[`TrustedActionWrite`](#review-a-saved-copy) and protects the field in the same
way. With `TrustedActionWrite` the run also starts, and it has no command. On a
list, `CommandByAction` holds for each text field of the rows that the handler
adds.

The command is one of these texts:

- all that the control shows, here "Order bread". A computed value belongs to it
  if the control lists it in `discloses`: a button `Order {state.count} loaves`
  gives the command `` `Order ${state.count} loaves` ``, and not "Order" or
  "loaves" alone. Beside a value that it does not list, or a component such as
  `cf-chip`, its words are no command, and `cf check` says so;
- the name of its action, here "Order", if the control has no words of its own,
  for example only a picture or only `{state.label}`;
- a text that the page shows and the control lists in `discloses`;
- a text that the person typed into the control.

The handler of the press may `trim()` the text. After that it can go through
lists, conditions and handlers that `once` calls, and stays a command as long as
nothing changes it. A handler that the person starts with another button writes
a copy that is no command. The field has to be a text or a list whose rows have
a text field. A record or a list of texts that one field stores has one label
for everything in it, so the compiler refuses `CommandByAction` there. Pass the
text as a part of its own: `` `Please: ${state.order}` `` is a new text and no
command. The other parts of the prompt are background for the run.

A command does not last. It holds for the run that the press starts, also where
the press first starts a `once` call and that call starts the run. A run that
something else starts later gets the same text as background: the next day's
run, a run after another button, after a `send` to another instance, after the
answer of an agent, a `fetch` or a dialog, or because somebody opens the page.
Such a run can still read and answer. A press counts for one run, and only for a
run of the person who pressed. In another person's run the text is quoted. The
counter in `key` starts a new run for each press, also if the text is the same.

A rule in another space can receive the command when the press starts its
run. If the rule reads the text because of a later event of its own, the text
is background.

If a control shows another person's words, the press turns them into the command
of the person who pressed. Show the whole text beside the button. The browser
checks that the button is visible and uncovered. The server checks the
template. Check in the handler who may do something, also if the page shows the
button only to some people.

## Call an instance in another space

A view can show a board from another space and call its verbs. Declare the
board as an `InstanceRef` with the exports and verbs you use, and call a verb
as in one space:

```tsx
// Shown as a compiled pattern.
import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

type Board = InstanceRef<{ total: number; add: Verb<{ by: number }> }>;
type State = { board?: Board };

const addTwo = handler<void, State>((_, { board }) => {
  if (board === undefined) throw new Error("Choose a board first.");
  board.add({ by: 2 });
});

export default pattern((s: PatternState<State>) => {
  const { board } = s;
  return {
    [UI]: (
      <div>
        <button type="button" onClick={addTwo(s)}>Add two</button>
        {board !== undefined && (
          <button type="button" onClick={() => board.add({ by: 1 })}>
            Add one
          </button>
        )}
      </div>
    ),
  };
});
```

The person who presses needs their own access to the board. A reader of
your view's space can call the board from an ordinary handler. Writes in the
view still need their own permissions. The board's space checks access as for a
call made there. If it refuses, the person sees the kind of refusal. The text of an error
thrown by the board stays in its space, so check what you can in your own view.

You can pass an `InstanceRef` or a `Vector<"numbers">` to a verb, also
inside a record or an array. For example, `board.pin({ page, point })`
can save a page and its coordinates. The reference names the same page
when the board passes it back. Anyone opening it still needs access to
that page. You cannot pass a row or field reference to a verb in another
space.

The board's writes also carry the limits of what decided the call. For
example, a handler can check a private draft before it calls a second
handler that sends the board a page. The board's writes must respect the
draft's readers even if the second handler never reads the draft.

Data keeps its label when a call takes it to the board. If the handler uses
data saved beside your view, in the argument or in a condition, that data goes
to the board with the label of your view's space. A field of the board admits
it if everybody can read your view's space, or if the field declares
confidentiality for people who can read it. Any other field refuses it, and the
person sees `policy`. What the person typed, constants, and the board's own
exports do not add this label. An export of another board does, because which
boards your view names is data of its space.

The server receives the value of a press, but not which button sent it. If one
button passes saved data to `board.add`, the values of every button in the view
that calls `board.add` get the label. Pass saved data and other values to
different verbs, or through different handlers of the view.

A handler can write to its own space and call several boards. The writes
commit first. Calls to the same space run in order, even if one fails.
A refusal by a called space leaves the local writes in place. The tab waits
for all direct answers. It applies changes to `PerSession` state, such as
clearing a draft, only if every direct call succeeds.

A rule can call a board while nobody has a page open. A space-wide rule
uses the current access of the person who created its instance. A branch
sends calls only when it merges, within the limits of the merging session.
A pending call keeps its recorded limits across a server restart. A grant to
read for another person lasts only while the original session is open.
[XSPACE-67 to XSPACE-70](../../specs/compiled-row-runtime/12-across-spaces-and-servers.md#writes-across-spaces)
say how labels cross and which calls the runtime does not support yet, such as
calls to a space on another server.

## Act on a row that was just created

A handler can create a row and select it, as in
`s.lines.push({ text }); s.selected = s.lines.at(-1);`. A person can then press
a second button that changes the selected row before the server has answered the
first press. The server applies the second press to the row that the same `push`
created on the same path through the handler. If the first press took another
path, for example because another person changed what the handler checks, the
second press changes nothing. The page asks the person to check it and try
again. The same happens for a row that the handler created in a loop. Such a
row can be used as soon as the server has answered.

## Two presses before the first answer

A handler can change a field of the tab, for example by emptying the text that
it saves. If a second press passes that field as an argument or sends the text
that the field shows, the page waits for the first answer. It then checks the
arguments and the displayed text that could have changed. If any changed, it
sends nothing. A second press on "File" therefore files nothing if the first
one saved the text and cleared the field. If the first press is refused, the
page also drops a press that waited for it and only repeats it.

If the handler reads the field itself, the press waits only when the browser
cannot tell what the earlier handler did to the field. The handler gets the
value at the time of the press, with any changes from the earlier answer.
Later typing does not change that value. Reviewed controls follow the
separate rule for a trusted press (CLIENT-65).

To make a repeated press harmless, empty the field in the handler that saves its
value. A press with a text that the person typed in between goes out at once, and
so does a press that uses no field that the earlier one can change, such as "+1"
on a stored number.

A press that calls another pattern of the same space, such as
`s.board.finish()`, goes out at once. If an earlier press can still change a
`PerSession` value that `finish` reads, the server gives `finish` the value that
the earlier press left. If the server no longer has that value, the page waits
for the earlier answer and sends the press again. If the person has reloaded the
page or closed the view by then, the value is gone and the press changes
nothing. A press that calls another pattern runs even if the earlier one is
refused.

It waits in the page if an earlier press can change a `PerSession` list of the
board that the tab has changed itself. Later presses on the page then wait
behind it. Typing goes on.

Otherwise the rule covers one page and one instance. A program that calls the
verb twice runs it twice. If the page of a parent passes its own field to a part, a press in
the part does not wait for a press in the parent.

## Show a pending action

A press can change an item and its counts together before the server
answers. The page needs the rows that the handler reads and those that
the affected views need. With those rows, a handler can check
`items.includes(item)`, change a field, add a row or remove one. The page
uses the same filter and order as it does for confirmed rows. A refusal
undoes the prediction. Trusted displays and evidence of who authored a
new value wait for confirmation. So does a link to a row that the press adds or
to an address that the person just typed. Until then the page shows its
children.

A field with `Confidential` limits who may read it, and one with
`MaxConfidentiality` limits how confidential the values written to it may be. A
write to either shows at once if the new value keeps to that limit. If it does
not, the page shows nothing and the server decides about the write. A write
waits for the server if the field records who wrote it or for whom
(`AuthoredByCurrentUser`, `AuthoredForCurrentUser`), limits which handlers may
write it (`WriteAuthorizedBy`) or asks for other evidence about its value
(`RequiresIntegrity`), also beside one of these limits.

A handler can use `ctx.time` (whole seconds) or `Date.now()` (those seconds
times 1,000). The page uses the time of the press on its clock. The server
uses its own clock, so the confirmed time may move a row in a sorted list.
A handler that uses `ctx.random()` waits for the server.

A handler can read a wish or a field of another instance. The press shows at once
if the page has the value. The page has what a wish of the handler finds, and the
fields of other instances that it shows. Otherwise, and if the person may not read
the value, the press waits for the server.

Counting a list, finding an item by a field and removing completed items can
show at once when the page holds the complete list. For a list that each person
has (`PerUser`), these are the items of this person. A complete empty list
counts as zero. With only a finished view, even an empty one, the page waits for
the server. It also waits for writes to shared rows that depend on a list of
this tab.

`cf check` and `cf save` give a `CLIENT-50` notice for a binding that cannot
run on the page. A binding that can run may still wait for a missing row, list
or value of another instance. The notice is for information. It remains when the control shows a
pending action.

A pressed control that still waits for the server's answer after 150 ms, and
whose result the page does not show yet, pulses slowly between 90 and 70 percent
of its opacity, and the browser marks it `aria-busy`. With the reduced motion
preference it fades to 70 percent and stays there. A checkbox, a select, a chip,
a file picker, a submitting field and a row with `onClick` get this sign too. A
control that a trusted surface confirms gets it after the confirmation. Typing
does not, and neither does a set of tabs or a map. The control can still be
used, and the sign ends when the server has accepted or refused every press of
the control, or when the view is gone. While the connection is lost, the sign of
a press stays. Only a press on a reviewed control that still waited in the page
is refused then, with a message, and its sign ends. A control that sets
`aria-busy` in the view keeps its own value and gets no sign. The sign also ends
when the page shows the pending text of the press, as the rest of this section
describes, and does not come back if that text goes away before the answer.

A browser may have enough information to show a proposed value even when a
handler reads rows outside the window. Give a button or a submitting
`cf-textarea` a nonempty `data-pending-group` and a `data-pending-text` string
computed in the view. Give one `span` the same group as its
`data-pending-output`. Use an empty element or a single text value. Keep the
output and controls in ordinary layout elements in the same pattern instance.
A `cf-screen` can contain the layout, and a layout element can have
`role="group"`. Keep the output outside other components, links, controls,
and trusted surfaces.

For a choice among buttons with `aria-pressed`, each button can also supply
`data-pending-pressed` for a click on itself and `data-pending-rest` for a
click on another control in the group. Both values are strings, `"true"` or
`"false"`. Omit an attribute to keep that state unchanged.

After any required confirmation, the browser temporarily shows the supplied
plain text and marks the output `aria-busy`. The preview can appear while
the worker processes the gesture. The handler still decides the write.
The browser removes the preview if the worker returns no event, the action
settles, or the session disconnects. Unmounting the view clears the preview
even if the worker has yet to reply. If events overlap on one output, the
browser shows confirmed values until the outstanding actions settle. Use a
stable group name and keep any display that requires a confirmed result
separate.

In a list, put the literal `data-pending-scope="item"` on the output and
each control to reuse a group name in every item. Only controls and outputs
in the same innermost list item can then match. Matching stops at a pattern
slot, so a nested pattern cannot use the list item that contains it. Without
this attribute, group names must be unique across the pattern instance.

## Show a destination

- An `a` with `href={row}` or an instance reference asks the host to show that
  target. An outside link takes a string with scheme `http`, `https`, `mailto`
  or `tel`. A string containing a Fabric address cannot stand in for a
  reference. An absent or withheld destination leaves the children visible. A
  `mailto` or `tel` address opens for everyone who sees the link. So does a
  literal in the pattern, unless data that not everyone may read decides that it
  is drawn, as in a row of a list whose type names its readers. A URL that a
  person typed opens for each person whom its limits name, except in the
  arguments and first rows of a [new
  instance](#create-an-instance-in-a-handler). It counts as typed if a handler
  takes it from the event of a text control, as with `e.value`, and the text
  keeps its entry mark on the way to the link. A check, a loop or a helper
  that passes the text through keeps its mark. A choice between two typed
  URLs keeps the chosen text's mark and adds the limits of what decided the
  choice. `trim`, `trimStart` and `trimEnd` may remove whitespace and keep the
  mark. A helper that slices the text or builds a new URL loses it. A draft
  that waits in `PerSession` state until a button stores it does not count.
  Let the control's own event, such as `oncf-submit`, store the address.
  The control's event still counts when the pattern also exports the handler.
  An address that another program passes through the exported verb does not
  count. Any other URL is composed by code, and its link does not open. That
  includes a slice, a template, a literal that code chooses, and one that comes
  from another server.
- To request navigation to a new row's address, end the handler with
  `return open(row)`. The result is `Opened<T>`. Only a confirmed gesture in
  the originating mounted view requests navigation. Other callers receive
  the reference. A handler can also return `open` from a branch or a loop. If
  it ends without `open`, nothing is opened, and the result is `undefined`. The
  type is then `Opened<T | undefined>`. All rows that it opens are in one list.
- The shell displays an owned row through its instance's `[UI]`. It does
  not assign the row to a selection field. To show details in the current
  view, store the reference in a `PerSession` field with `s.selected = row`
  and render the selected row there. Returning `open(row)` can replace the
  document and lose that selection. If the task requires both navigation and details,
  check what the person sees after the destination mounts.
- To let a person copy a link to what they have open, share a `PerSession`
  field with the page's URL. Put
  `<cf-url-param name="recipe" value={s.open} oncf-change={openLinked(s)} />`
  directly inside the outermost element of the entry's `[UI]`, as its last
  child. Computing a private value can label everything the view computes
  after it, and a button there could then no longer write a public field. Opening
  `#recipe=plum` calls the handler once, unless `value` is already `plum`.
  The link's text stays in the URL until `value` changes, even where the
  handler refuses it. From then on the URL follows `value`, and an empty
  `value` removes the parameter. The handler takes
  `{ detail: { value: string } }`, checks the text and writes only
  `PerSession` fields. Bind one handler, not a conditional. The value can be private to the viewer.
  It stays in the browser, but its history keeps the URL and a copied URL
  shares it, so choose fields a person expects to find in a link. The
  control does nothing in a sub-pattern, a list item, a conditional or an
  embedded instance.
  [Topics](../../../patterns/apps/topics/ui.tsx) links to the open topic
  this way.
- Return a string or `undefined` as `[TITLE]` next to `[UI]`. An embedding
  application receives titles and navigation requests and controls its page.
- Take colors, radii, fonts and spacing for a native element from the theme,
  such as `style="color: var(--cf-theme-color-text)"`. An inline `style` accepts
  the variables `cf-theme` publishes, without a fallback, and custom properties
  set inline on the element or around it in the same view. One refused
  declaration removes the whole attribute. See
  [theme variables in inline styles](style.md#theme-variables-in-inline-styles)
  for the limits and where a refusal is reported.
- Wrap controls in `cf-theme` for a shared theme. A `cf-map` accepts a
  `center` with `lat` and `lng`, a numeric `zoom` and `markers` with
  `position`. Bind `oncf-marker-click` to a handler taking `{ index: number }`.

## Move a row by dragging it

A `cf-drag-source` identifies the row with `$cell` and names the kind of drag
with `type`. A `cf-drop-zone` accepts that kind with `accept`. Its `oncf-drop`
sends the row that the person dropped as `e.sourceCell`, and the place inside
the zone as `e.fractionX` and `e.fractionY`, as a press does:

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Card {
  title: string;
  x: Default<number, 0>;
}

interface State {
  cards: Default<Card[], []>;
}

const place = handler<{ card: Card; x?: number }, State>(({ card, x }) => {
  card.x = x ?? 0.5;
});

export default pattern((s: PatternState<State>) => {
  const put = place(s);
  return {
    [UI]: (
      <main>
        {s.cards.map((card) => (
          <section>
            <cf-drag-source $cell={card} type="card">{card.title}</cf-drag-source>
            <button type="button" onClick={() => put({ card, x: 0 })}>
              Move {card.title} to the start
            </button>
          </section>
        ))}
        <cf-drop-zone
          accept="card"
          oncf-drop={(e) => put({ card: e.sourceCell, x: e.fractionX })}
        >
          <p>Drop a card here</p>
        </cf-drop-zone>
      </main>
    ),
  };
});
```

- The handler's field says which rows it takes. A handler that is bound without
  an arrow takes the row in a field named `sourceCell`, or in
  `detail.sourceCell`.
- The person can drop a row that this page shows, in any part of it. A drop of
  any other row, or of a row of another type, is refused.
- The row keeps its label. A drop of a private row does not release it.
- Check permission to move that row to the destination inside the handler, even
  when the source is disabled in the view.
- On a touch screen the person holds the row for a moment and then drags it. A
  finger that moves at once scrolls the page.
- Offer a second way, such as the button above, to people who do not use a
  pointer.

The [board example](../../../base/pattern-language/survey/mixed-board/main.tsx)
uses `board-card` for both `type` and `accept`.

## Describe a view to a screen reader

A native element takes `lang`, `dir` and the ARIA attributes, with a literal or
a computed value. State the language of text that is not in the language of the
page around it, so that a screen reader pronounces it correctly:

```tsx
<section lang="pl" aria-label="Pralnia">
  <h1>Dzień dobry</h1>
  <span aria-hidden="true">🧺</span>
</section>;
```

Of these, a component such as `cf-text` takes only `role`, `aria-label` and
`aria-pressed`. Put `lang` on a native element around it.

The compiler refuses `aria-hidden` on an element that can take focus, such as a
button. Do not put such an element inside a hidden one either: a person could
reach it with the keyboard and hear nothing. `cf test` finds no control there.

An attribute that refers to another element, such as `aria-describedby`, takes
the `id` of that element. An `id` is shared by the whole page, so two instances
of a pattern that write the same `id` refer to the first one. Prefer
`aria-label` in a pattern that is shown more than once.

`aria-activedescendant`, `aria-flowto`, `aria-modal` and `aria-owns` are refused,
because they change how a screen reader presents elements outside the view.
`aria-dropeffect` and `aria-grabbed` are deprecated and refused too.

In `cf test`, a control's name comes from its `aria-label`, or else from the
text inside it and the `aria-label` of each `svg` inside it. The labels of other
elements inside it and `aria-labelledby` are not read.

## Vector graphics

Draw icons, illustrations and charts with inline `svg`, `g`, `path`, `circle`,
`ellipse`, `rect`, `line`, `polyline` and `polygon` elements. For example, a dot
can be drawn with
`<svg viewBox="0 0 12 12" width="12" height="12"><circle cx="6" cy="6" r="5" fill="currentColor" /></svg>`.

Each attribute takes a literal or a value from the view, and shapes can be
repeated or shown under a condition:

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

interface Line {
  name: string;
  path: string;
  color: string;
}

type State = {
  width: PerSpace<Default<number, 800>>;
  chosen: PerSession<Default<string, "">>;
  lines: PerSpace<Default<Line[], []>>;
};

export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <svg
      viewBox={`0 0 ${s.width} 620`}
      role="img"
      aria-label={`Map of ${s.lines.length} lines`}
    >
      {s.lines.map((line) => (
        <path
          d={line.path}
          fill="none"
          stroke={line.color}
          strokeWidth={line.name === s.chosen ? 6 : 3}
        />
      ))}
      {s.chosen !== "" && <circle cx={s.width / 2} cy="9" r="9" />}
    </svg>
  ),
}));
```

- A coordinate or a size is a number, as in `cx={6}`, or a text, as in
  `width="50%"`. `opacity`, `fill-opacity` and `stroke-opacity` are from 0 to 1.
- `fill` and `stroke` take a color name or a color such as `#27476b`.
- `transform` takes up to eight of `translate(x y)`, `scale(x y)` and
  `rotate(degrees x y)`, with numbers that have no unit, as in
  `` <g transform={`translate(${x} ${y}) rotate(-45)`}> ``. The second number of
  `translate` and `scale` and the center of `rotate` can be left out. To animate
  a turn, put the drawing in an element with a
  [`transform` style](style.md#turn-move-and-scale).
- The compiler refuses a literal that the attribute does not accept. If a
  computed value is not accepted, the browser leaves out that one attribute and
  names it in the console.
- A drawing holds only shapes. Put text, controls and child patterns beside the
  `svg`, and handlers on an element around it. Put a clickable icon inside a
  native button with an accessible name.
- Omit `xmlns`. The renderer supplies the namespace.

Give a drawing that carries information a name, as in
`<svg role="img" aria-label="Full moon" viewBox="0 0 12 12">`. Put
`aria-hidden="true"` on one that repeats the text beside it. `role` takes a
literal.

## Guest frames

Use a guest only for the part of a view that requires a capability the native
view lacks. For example, keep the grid, tempo and mute controls of a sequencer
native and let the guest generate the sound and draw the playhead. A drawing
alone can use [inline SVG](#vector-graphics).

Declare a sandboxed view with
`guest<Contract>({ document: "./index.html", script: "./guest.js" })`. Keep
state, ordinary controls and links in the native pattern. In the
[guest counter](../../../patterns/examples/guest-counter/main.tsx), the contract
defines `inputs` and `verbs`. Pass inputs as props and bind each verb as
`on<VerbName>`, such as `onIncrement`. Only declared contract props reach the
guest. The host accepts `title`, `aria-label` and `aria-describedby` on the
frame element. Put other HTML attributes such as `style` on a native wrapper.
When embedding a guest frame alongside native controls, place it directly inside
a wrapper element with a concrete `height` (such as `px`, `rem`, `dvh`, or a
length `calc(...)` — not `auto` or `%`) or a positive `aspect-ratio` (such as
`<div style="height: 96px"><Timer ... /></div>`,
`<div style="height: 560px"><Chart ... /></div>`, or
`<div style="width: 100%; aspect-ratio: 16 / 9"><Stage ... /></div>`) so
compact bars and tall canvases each take their intended height.

The host embeds `script` inside a classic inline `<script>` tag, not an ES
module. Author the guest in `guest.ts` using `connect<Contract>().then(...)` or
an async IIFE (no top-level `export` or top-level `await`), then bundle it into
`guest.js` before compiling:

```sh
deno bundle --platform browser --minify guest.ts -o guest.js
```

Pass `--format iife` when bundling a guest source that has module exports,
because the default ESM output keeps `export` statements that the compiler
rejects. The compiler rejects a guest `script` containing unbundled
`import`/`export` statements, top-level `await`, TypeScript syntax, or unsafe
inline-script markers (`<!--` or NUL bytes).

To let a guest act on a stored row, use the row type on both sides of the
contract. The [guest list](../../../patterns/examples/guest-list/) declares
`inputs: { items: Item[] }` and `verbs: { bump: { item: Item } }`. Bind
`items={s.items}` and `onBump={bump(s)}`. No `id: string` field is needed.

A row handle must be a required, direct field of the verb's event record,
such as `{ item: Item }`, matching exactly one projected collection input in
that frame. Optional handles, arrays of handles, nested handles, row-valued
presence and multiple matching collections are unsupported.

In the guest, `connect<Contract>().then((conn) => ...)` gives you readable rows
in `conn.inputs.items` and types the verb's `item` argument as an opaque
`GuestRowHandle`. Pass the original row object to `conn.rowId(row)`. A copy of
its fields has no handle. Send `conn.verbs.bump({ item: conn.rowId(row) })` to
give the native handler the row reference. The handle is valid only in that
frame while the row is in the visible window.

## Test the two access levels

Put this in `main.test.tsx`. Declare the owner first. The writer activates
the rendered button and the reader tries the exported verb. The last step
checks that the refused attempt leaves the count alone.

```tsx
// Shown at module scope.
import { button, test } from "@commonfabric/pattern-language/test";
import Batches from "./main.tsx";

export const shares = test("shares a count", (t) => {
  const owner = t.owner("Lee");
  const writer = t.writer("Sam");
  const reader = t.reader("Kim");
  const app = Batches({});
  return [
    owner.sees(app.count, 0),
    writer.presses(button("Add batch")),
    reader.sees(app.count, 1),
    reader.sends(app.add, undefined).refused("role"),
    reader.sees(app.count, 1),
  ];
});
```

In `cf test`, set `aria-label` directly on `<input>`, `<textarea>`,
`<cf-input>`, `<cf-textarea>`, `<cf-principal-input>`, or `<cf-message-input>`
for `field(name)` and on `<select>` for `control("combobox", name)`. Without
it, the runner uses child text, so a wrapping `<label>` or `placeholder` alone
leaves an input's accessible name empty.

Run `cf test .` in the directory. Directory discovery selects `.test.tsx` and
`.test.ts`. If you name a file `test.tsx`, run `cf test test.tsx` explicitly.
[Pattern tests](../../development/pattern-tests.md) run locally. From the
repository root run `deno task check-row-patterns` to verify entries and
locks. Check browser behavior separately, including reload and a second viewer.

## Install and upgrade

Use [cf](../../development/cf.md) from the checkout. Start a local development
deployment with `bin/cf dev` at the repository root. For a separate deployment
run `cf init DIR --creator-key FILE` once and `cf serve DIR` with embedded
assets or `--assets` pointing to a built asset directory. Select the matching
`CF_SERVER` and `CF_KEY_FILE`. From the pattern directory, with `jq` installed,
run the following against a deployment where the key may create spaces.

```sh
space=$(cf create | jq -er .address)
cf check "$space" main.tsx --first
lineage=$(cf save "$space" main.tsx --lock root.lock | jq -er .lineage)
app=$(cf instantiate "$space" "$lineage" | jq -er .instance)
cf read "$app/count"
```

Keep `root.lock` with the entry. The save also writes `root.lock.revisions`,
which lets the next save from this directory refuse to overwrite someone
else's. Leave that file out of version control. An upgrade moves the installed
instances together. The save names any created patterns whose instances keep
an earlier version. Preview it with `cf check "$space" main.tsx --lock root.lock --update-lock`.
Use the sections and names in the diagnostic. Pass `--rename SECTION:OLD=NEW`
to preserve an ID or `--retire SECTION:NAME` to reserve it permanently.
Repeat the same flags with `cf save` after reviewing the changes. Only a
successful save updates the lock. See [Spaces and source](../../development/cf.md#spaces-and-source)
for revision guards and examples.

You can change what the source asks of the instances that its rows refer to, as
the `Shown` in `InstanceRef<Shown>`. If a stored instance does not give a
required field, the field is unavailable to the source. An absent optional
field reads as `undefined`. See
[Read another instance's rows](#read-another-instances-rows). An instance
bound to an input must give every required field, or the save is refused.
