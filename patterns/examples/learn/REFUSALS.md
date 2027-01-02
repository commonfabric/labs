# What the compiler refuses, and what to write instead

Search this page for the text of a message. `bin/cf test DIRECTORY` prints the
message after the file, the line and the column. It stops at the first refusal,
so the next run can show another one. `deno check FILE` lists all errors of
TypeScript at once, such as missing imports, but it accepts many sources that
the compiler refuses.

Words in capitals, such as `NAME`, stand for the changing part of a message. The
compiler has its own words for types:

| In a message | In your source                                             |
| ------------ | ---------------------------------------------------------- |
| `Row`        | an `interface`, which is the type of a stored row          |
| `Record`     | an object literal, or a `type` with fields                 |
| `Collection` | a stored list of rows                                      |
| `Array`      | any other list                                             |
| `Enum`       | a choice between fixed texts, such as `"ring" \| "filled"` |
| `Template`   | a piece of a view, such as `<p>Hi</p>`                     |
| `Binding`    | `Math` and other names that the language provides          |

The sources below are fragments. Each one uses this state as `s`, unless it
declares its own. Elements belong in the `[UI]` of the pattern, and lines that
change `s` belong in a handler.

```text
interface Box { title: string }
interface Donut { name: string; cents: number; box?: Box; sold?: boolean }
interface State {
  boxes: Default<Box[], []>;
  donuts: Default<Donut[], []>;
  count: Default<number, 0>;
  open: Default<boolean, false>;
  text: Default<string, "">;
}
```

The number after "Example" is a directory beside this page.

## Names from outside a function

### ``cannot capture `NAME` here because it is not a scalar literal``

This message has four causes. Look at where `NAME` is declared.

**At the top of a file.** Only a plain number, a flag or a text in quotation
marks can be a constant there. An array, an object, a text in backticks, a
negative number, a sum such as `24 * 3600` and a namespace (`import * as look`)
are refused. An array with `as const` gives
`expected an array or a constant key`.

```text
// Refused
const FLAVORS = ["Plain", "Glazed"];
function flavor(n: number): string {
  return FLAVORS[n] ?? "";
}
<p>{flavor(s.count)}</p>

// Works
function flavor(n: number): string {
  const flavors = ["Plain", "Glazed"];
  return flavors[n] ?? "";
}
<p>{flavor(s.count)}</p>
```

The same holds for the theme of a page. Write the object in the attribute.
Example 01.

```text
// Refused
const TINT = { accentColor: { light: "#2a7fb8", dark: "#7cc4ee" } };
<cf-theme theme={TINT}>Hi</cf-theme>

// Works
<cf-theme theme={{ accentColor: { light: "#2a7fb8", dark: "#7cc4ee" } }}>
  Hi
</cf-theme>
```

**The entry of a list around this list.** See
[A list inside a list](#a-list-inside-a-list).

**An output of another pattern.** See
[Reading an output of a part](#reading-an-output-of-a-part).

**The state, in a comparator.** A comparator reads only its two arguments.
Choose between two sorted lists. Example 08.

```text
// Refused
{s.donuts
  .toSorted((a, b) => s.open ? a.cents - b.cents : b.cents - a.cents)
  .map((donut) => <p>{donut.name}</p>)}

// Works
const sorted = s.open
  ? s.donuts.toSorted((a, b) => a.cents - b.cents)
  : s.donuts.toSorted((a, b) => b.cents - a.cents);
{sorted.map((donut) => <p>{donut.name}</p>)}
```

## Storing data

### `this type names a stored row, which only a collection creates`

An `interface` is the type of a stored row. Use `type` for a record that is not
a row of a list. Example 13.

```text
// Refused
interface Sale { name: string }
interface State { donuts: Default<Donut[], []>; last?: Sale }
s.last = { name: "Plain" };

// Works
type Sale = { name: string };
interface State { donuts: Default<Donut[], []>; last?: Sale }
s.last = { name: "Plain" };
```

### `Record is not assignable to Row`

Also `Array is not assignable to Array` and
`Collection is not assignable to Array`. The cause is the same: a function, an
event or a list names an `interface`, and gets something that is not a row of
it. Only a literal or a `map` that is written inside the call fits an
`interface`. Use `type` for what you compute. Example 30.

```text
// Refused
interface Price { cents: number }
function double(price: Price): number {
  return price.cents * 2;
}
const price = { cents: s.count };
<p>{double(price)}</p>

// Works
type Price = { cents: number };
function double(price: Price): number {
  return price.cents * 2;
}
const price = { cents: s.count };
<p>{double(price)}</p>
```

A `map` in a constant needs the result type on its callback, if the function
takes an `interface`.

```text
// Refused
interface Point { x: number; y: number }
function width(points: readonly Point[]): number {
  return points.reduce((most, point) => Math.max(most, point.x), 0);
}
const points = s.donuts.map((donut) => ({ x: donut.cents, y: 1 }));
<p>{width(points)}</p>

// Works
interface Point { x: number; y: number }
function width(points: readonly Point[]): number {
  return points.reduce((most, point) => Math.max(most, point.x), 0);
}
const points = s.donuts.map((donut): Point => ({ x: donut.cents, y: 1 }));
<p>{width(points)}</p>
```

A function that reads stored rows takes the interface of that list, or a `type`
with the fields that it needs. A second interface with the same fields is
refused.

```text
// Refused
interface Price { cents: number }
function sum(prices: readonly Price[]): number {
  return prices.reduce((all, price) => all + price.cents, 0);
}
<p>{sum(s.donuts)}</p>

// Works
type Price = { cents: number };
function sum(prices: readonly Price[]): number {
  return prices.reduce((all, price) => all + price.cents, 0);
}
<p>{sum(s.donuts)}</p>
```

A function that changes the state takes `PatternState<State>`.

```text
// Refused
function close(state: State) {
  state.open = false;
}
close(s);

// Works
function close(state: PatternState<State>) {
  state.open = false;
}
close(s);
```

### `String is not assignable to Enum`

A `select` sends any text. A comparison does not turn that text into your union,
as it does in TypeScript. Return the literal from a function.

```text
// Refused
type Kind = "ring" | "filled";
interface State { kind: Default<Kind, "ring"> }
const choose = handler<{ value: string }, State>(({ value }, s) => {
  if (value === "ring" || value === "filled") s.kind = value;
});

// Works
type Kind = "ring" | "filled";
interface State { kind: Default<Kind, "ring"> }
function asKind(text: string): Kind {
  return text === "filled" ? "filled" : "ring";
}
const choose = handler<{ value: string }, State>(({ value }, s) => {
  s.kind = asKind(value);
});
```

### `An array of Enum is not assignable to a mutable array of Enum`

A handler cannot assign a list of a union, not even an empty one. Neither of the
two repairs that the message names helps. Store texts, or rows with one field.

```text
// Refused
type Kind = "ring" | "filled";
interface State { kinds: Default<Kind[], []> }
const clear = handler<void, State>((_, s) => {
  s.kinds = [];
});

// Works
type Kind = "ring" | "filled";
interface State { kinds: Default<string[], []> }
const add = handler<{ kind: Kind }, State>(({ kind }, s) => {
  s.kinds = [...s.kinds, kind];
});
```

### `write one value`

`moveBefore`, `insertBefore` and `insertAfter` are declared for a stored list,
and the compiler takes none of them. It takes `push`, `remove` and `moveAfter`.

```text
// Refused
const [first, second] = [s.donuts[0], s.donuts[1]];
if (first === undefined || second === undefined) return;
s.donuts.moveBefore(second, first);

// Works
const [first, second] = [s.donuts[0], s.donuts[1]];
if (first === undefined || second === undefined) return;
s.donuts.moveAfter(first, second);
```

### `A record cannot be changed`

In a handler that changes a stored row, this means that two lists of the state
have the same interface. Give the second list an interface of its own that
refers to the row, or put a field on the row.

```text
// Refused
interface State {
  donuts: Default<Donut[], []>;
  mine: PerUser<Default<Donut[], []>>;
}
const sell = handler<{ donut: Donut }, State>(({ donut }) => {
  donut.sold = true;
});

// Works
interface Pick { donut: Donut }
interface State {
  donuts: Default<Donut[], []>;
  mine: PerUser<Default<Pick[], []>>;
}
const sell = handler<{ donut: Donut }, State>(({ donut }) => {
  donut.sold = true;
});
```

## Starting rows

A list can start with rows, as in
`Default<Donut[], [{ name: "Plain"; cents: 150 }]>`. This table says what a row
of such a list can have.

| In the interface of the row                                   | With starting rows                                                             |
| ------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| a text, a number, a flag, a union of texts                    | yes                                                                            |
| an optional date, `day?: Temporal.PlainDate`                  | yes, but no starting row can set it                                            |
| a negative number in a starting row                           | no                                                                             |
| a list, also an optional one                                  | no                                                                             |
| a record or a union of records                                | no                                                                             |
| a reference to another row, also optional                     | no                                                                             |
| `Principal`, `InstanceRef` or `BlobRef`, also optional        | no                                                                             |
| `string[]` with entries, as in `Default<string[], ["plain"]>` | no, the message is `write a tuple of literal records for a collection default` |
| a field with a `Default`                                      | no, use an optional field                                                      |

### `starting rows require a per-space collection of plain scalar fields`

Also `collection defaults require literal fields`,
`missing collection default field NAME` and `write a scalar type`. The table
above has the cause. Most of these messages do not name the field. An optional
field counts, even if no starting row sets it. Keep what does not fit in a
second list that refers to the row. Example 27.

```text
// Refused
interface Treat { name: string; baker?: Principal }
interface State { treats: Default<Treat[], [{ name: "Plain" }]> }
<p>{s.treats.length}</p>

// Works
interface Treat { name: string }
interface Baked { treat: Treat; baker: Principal }
interface State {
  treats: Default<Treat[], [{ name: "Plain" }]>;
  baked: Default<Baked[], []>;
}
<p>{s.treats.length}</p>
```

### `The compiler produced a plan that it cannot check`

The name in parentheses at the end of the message says more than its place,
which is the whole pattern.

| In parentheses         | Cause, and what to do                                                                                                                 |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| `InvalidInputKind`     | A pattern with starting rows calls `once` or `agent`. Start with an empty list. Example 34.                                           |
| `UndeclaredQueryInput` | A request uses the answer of another request. Store the first answer with `once`, and build the second request from the stored value. |
| `InvalidBinding`       | A `cf-theme` with a `theme` stands inside a condition. Put the condition inside the `cf-theme`.                                       |
| `InvalidEventBinding`  | A button for a reviewed press stands inside a condition. See [People and privacy](#people-and-privacy).                               |

```text
// Refused
<div>
  {s.open && <cf-theme theme={{ fontFamily: "serif" }}>Hi</cf-theme>}
</div>

// Works
<cf-theme theme={{ fontFamily: "serif" }}>{s.open && <p>Hi</p>}</cf-theme>
```

### `declares starting rows, which only the entry pattern can do`

Nothing can be imported from a file whose pattern has starting rows, not even a
type. Move the state, its rows and the handlers to a file without a pattern.
Both patterns can then use them. Examples 06 and 40.

## Lists in the view

### `unsupported list source`

Also `expected collection`, for the result of `split`. Only some lists can
become elements:

- a list of the state, also after `filter`, `toSorted` and `slice`, and also
  through a constant in the body of the pattern
- an array literal, written in the view or in the body of the pattern

A list that a function returns cannot.

```text
// Refused
function words(text: string): string[] {
  return text.split(" ");
}
<ul>{words(s.text).map((word) => <li>{word}</li>)}</ul>
```

Choose one of these. Example 19 stores rows.

```text
// Works: one text with line breaks
<p style="white-space:pre-line">{s.text.split(" ").join("\n")}</p>

// Works: a literal list of places, if there is a largest number of entries
const words = s.text.split(" ");
<ul>
  {[0, 1, 2].map((place) => {
    const word = words[place];
    return word !== undefined && <li>{word}</li>;
  })}
</ul>

// Works: rows that a handler stores
interface Word { word: string }
interface State { text: Default<string, "">; words: Default<Word[], []> }
const read = handler<void, State>((_, s) => {
  for (const old of s.words) s.words.remove(old);
  for (const word of s.text.split(" ")) s.words.push({ word });
});
<ul>{s.words.map((row) => <li>{row.word}</li>)}</ul>
```

### `expected a list pipeline`

The list is a field of something else: of a row, or of the answer of a model. It
can be shown as one text. A list of texts in a row can also go to a pattern of
its own.

```text
// Refused
interface Treat { name: string; tags: string[] }
interface State { treats: Default<Treat[], []> }
{s.treats.map((treat) => (
  <div>{treat.tags.map((tag) => <i>{tag}</i>)}</div>
))}

// Works
interface Treat { name: string; tags: string[] }
interface State { treats: Default<Treat[], []> }
{s.treats.map((treat) => <div>{treat.tags.join(", ")}</div>)}

// Works
interface Treat { name: string; tags: string[] }
interface State { treats: Default<Treat[], []> }
const Tags = pattern((p: PatternState<{ tags: string[] }>) => ({
  [UI]: <div>{p.tags.map((tag) => <i>{tag}</i>)}</div>,
}));
{s.treats.map((treat) => <Tags tags={treat.tags} />)}
```

### `A keyed JSX list needs row identity`

An array literal cannot be filtered or sorted in a view. Put the condition
inside the `map`. This also draws a number of equal things, such as stars.
Example 31.

```text
// Refused
{[1, 2, 3, 4, 5].filter((n) => n <= s.count).map((n) => <i>{n}</i>)}

// Works
{[1, 2, 3, 4, 5].map((n) => n <= s.count && <i>{n}</i>)}
```

### `a keyed JSX list has no index`

Ask the list for the place of the row. Example 27.

```text
// Refused
{s.donuts.map((donut, index) => <p>{index + 1} {donut.name}</p>)}

// Works
{s.donuts.map((donut) => <p>{s.donuts.indexOf(donut) + 1} {donut.name}</p>)}
```

### `unsupported statement, use const, if, a call or a state assignment`

Also `` Unsupported value type `Template` ``. The callback of a `map` in a view
has one `return`, at its end. Return a condition. In a function outside of the
view, the same mistake gives
`use a conditional expression or a final callback return`.

```text
// Refused
{s.donuts.map((donut) => {
  if (donut.sold) return null;
  return <p>{donut.name}</p>;
})}

// Works
{s.donuts.map((donut) => donut.sold !== true && <p>{donut.name}</p>)}
```

### `write a string enum or tagged record union`

Two sides of a condition have types that do not fit together. In a view this is
often a list of examples beside the list of stored rows. Show them in two
places. Two other causes are a condition around the call in an event, which is
under [Handlers and events](#handlers-and-events), and `new Map(…)` without its
types, which is under [Other messages](#other-messages).

```text
// Refused
const shown = s.donuts.length === 0
  ? [{ donut: undefined, cents: 150 }]
  : s.donuts.map((donut) => ({ donut, cents: donut.cents }));
<p>{shown.length}</p>

// Works
<div>
  {s.donuts.length === 0 && <p>For example, a plain one for 150</p>}
  {s.donuts.map((donut) => <p>{donut.name}: {donut.cents}</p>)}
</div>
```

### `work budget exhausted`

This is a limit on the work of the compiler, and not on the page. The place is
always 1:1, and the file in the message is not the cause: it is the file that
the compiler was reading when the work ran out, often one that you only import.

Look for a list that is written out in the source. The compiler repeats the
content of its callback for each entry, and a literal list in a literal list
multiplies. It compiles the content once for a list of stored rows. So if the
entries are fixed groups with buttons, store the groups as starting rows, as in
[A list inside a list](#a-list-inside-a-list). Otherwise move the content into a
function, or into a pattern that you use as an element. A test cannot press a
button in such a pattern.

```text
// Refused
{[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20].map(
  (day) => (
    <p>
      {[0, 1, 2, 3, 4, 5].map((place) => (
        <i>{s.donuts.filter((d) => d.cents > day).at(place)?.name ?? ""}</i>
      ))}
    </p>
  ),
)}

// Works
function nameAt(rows: readonly Donut[], day: number, place: number): string {
  return rows.filter((d) => d.cents > day).at(place)?.name ?? "";
}
{[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20].map(
  (day) => (
    <p>
      {[0, 1, 2, 3, 4, 5].map((place) => <i>{nameAt(s.donuts, day, place)}</i>)}
    </p>
  ),
)}
```

### A list inside a list

A list of rows inside another list cannot use the entry of the outer list: not
in `filter`, not in its elements, and not in an event there. The message is
``cannot capture `NAME` here because it is not a scalar literal``, and a `const`
with the outer value does not help. A list that is written out in the source can
use the outer entry. So can one value, such as the result of `find` or `length`.

```text
// Refused
{s.boxes.map((box) => (
  <section>
    <h2>{box.title}</h2>
    {s.donuts.filter((donut) => donut.box === box).map((donut) => (
      <p>{donut.name}</p>
    ))}
  </section>
))}
```

Five forms work. If the groups are fixed, store them as starting rows. Make one
list for each group above the view, and choose among the lists by a field of the
group. A test can press the buttons of the inner rows. Practice pattern
[day-plan](practice/day-plan/main.tsx).

```text
// Works
interface Tray { name: string }
interface State {
  trays: Default<Tray[], [{ name: "Left" }, { name: "Sold" }]>;
  donuts: Default<Donut[], []>;
}
const sell = handler<{ donut: Donut }, State>(({ donut }) => {
  donut.sold = true;
});
const sold = s.donuts.filter((donut) => donut.sold === true);
const left = s.donuts.filter((donut) => donut.sold !== true);
{s.trays.map((tray) => (
  <section>
    <h2>{tray.name}</h2>
    {(tray.name === "Sold" ? sold : left).map((donut) => (
      <button type="button" onClick={() => sell(s)({ donut })}>
        Sell {donut.name}
      </button>
    ))}
  </section>
))}
```

The same choice works in a list that is written out, `["Left", "Sold"].map(…)`.
Use that only for a few groups with little in them, because the compiler repeats
the content for each group.

If people can add groups, use a pattern for each group, and pass it the whole
list. Practice pattern [moving-boxes](practice/moving-boxes/main.tsx).

```text
// Works
interface BoxInput { box: Box; donuts: Donut[] }
const BoxCard = pattern((p: PatternState<BoxInput>) => ({
  [UI]: (
    <section>
      <h2>{p.box.title}</h2>
      {p.donuts.filter((donut) => donut.box === p.box).map((donut) => (
        <p>{donut.name}</p>
      ))}
    </section>
  ),
}));
{s.boxes.map((box) => <BoxCard box={box} donuts={s.donuts} />)}
```

If names are enough, make one text. If a group has at most a few rows, write out
their places.

```text
// Works
{s.boxes.map((box) => (
  <p>
    {box.title}: {s.donuts.filter((donut) => donut.box === box)
      .map((donut) => donut.name).join(", ")}
  </p>
))}

// Works
{s.boxes.map((box) => (
  <section>
    <h2>{box.title}</h2>
    {[0, 1, 2].map((place) => {
      const donut = s.donuts.filter((donut) => donut.box === box).at(place);
      return donut !== undefined && <p>{donut.name}</p>;
    })}
  </section>
))}
```

### `duplicate mounted child position`

Also `missing child application site`. A pattern stands as an element in a list
that a condition chooses, `(tray === "Sold" ? sold : left).map(…)`. The first
message comes inside a list that is written out, the second one elsewhere. Write
the elements in place, and compute their texts in functions.

```text
// Refused
const Label = pattern((p: PatternState<{ name: string }>) => ({
  [UI]: <b>{p.name}</b>,
}));
const sold = s.donuts.filter((donut) => donut.sold === true);
const left = s.donuts.filter((donut) => donut.sold !== true);
{["Left", "Sold"].map((tray) => (
  <section>
    {(tray === "Sold" ? sold : left).map((donut) => <Label name={donut.name} />)}
  </section>
))}

// Works
const sold = s.donuts.filter((donut) => donut.sold === true);
const left = s.donuts.filter((donut) => donut.sold !== true);
{["Left", "Sold"].map((tray) => (
  <section>
    {(tray === "Sold" ? sold : left).map((donut) => <b>{donut.name}</b>)}
  </section>
))}
```

## Styles and attributes

### `` a style cannot hold the declaration `NAME:VALUE` ``

A style can hold these properties. The list is in
`runtime/core/verify/src/css.rs`.

```text
align-items align-self aspect-ratio background background-color border
border-bottom border-color border-left border-radius border-right border-style
border-top border-width bottom box-shadow box-sizing color column-gap contain
cursor display flex flex-basis flex-direction flex-grow flex-shrink flex-wrap
font-family font-size font-style font-variant-numeric font-weight gap
grid-column grid-row grid-template-columns grid-template-rows height inset
justify-content justify-items justify-self left letter-spacing line-height
margin margin-bottom margin-left margin-right margin-top max-height max-width
min-height min-width object-fit opacity overflow overflow-wrap overflow-x
overflow-y padding padding-bottom padding-left padding-right padding-top
place-items position right row-gap text-align text-decoration text-overflow
text-transform top transform transform-origin transition user-select
vertical-align visibility white-space width word-break z-index
```

It can also set variables of your own, such as `--gap:1rem`. Some values are
limited:

- `background` takes only a hex color, `white`, `black` or `transparent`. Use
  `background-color` for a variable.
- There is no `url()`, no gradient, and no `min()`, `max()`, `clamp()` or
  `color-mix()`. `calc()`, `rgb()` and `hsl()` work.
- `var(--name)` takes no second value.
- `position` is `static`, `relative`, `absolute` or `sticky`.
- `z-index` goes from -1000 to 1000.

| Refused                                    | Works                                            |
| ------------------------------------------ | ------------------------------------------------ |
| `list-style:none`                          | `<li style="display:block">`                     |
| `font:inherit`                             | `font-family:inherit;font-size:inherit`          |
| `border-top-width:6px`                     | `border-top:6px solid`                           |
| `background:var(--cf-theme-color-surface)` | `background-color:var(--cf-theme-color-surface)` |
| `minmax(min(100%, 19rem), 1fr)`            | `flex:1 1 19rem;min-width:0` in a wrapping flex  |

```text
// Refused
<ul style="list-style:none"><li>Plain</li></ul>

// Works
<ul style="padding:0"><li style="display:block">Plain</li></ul>

// Works
<div style="display:flex;flex-wrap:wrap;gap:1rem">
  <p style="flex:1 1 19rem;min-width:0">Plain</p>
</div>
```

### `invalid attribute style`

The value is a condition between two texts. Put the condition into a function
that returns `string`, or into a text in backticks. Example 07.

```text
// Refused
<p style={s.open ? "color:green" : "color:red"}>Donuts</p>

// Works
function look(open: boolean): string {
  return open ? "color:green" : "color:red";
}
<p style={look(s.open)}>Donuts</p>

// Works
<p style={`color:${s.open ? "green" : "red"}`}>Donuts</p>
```

### `invalid attribute NAME`

The editor offers more attributes than the compiler takes. These work. The lists
are in `runtime/core/compiler/src/types/jsx.rs` for all elements and in
`table.rs` beside it for each `cf-` component.

| Element                                           | Attributes                                                                                                                                                |
| ------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| every element except drawings                     | `id`, `class`, `className`, `title`, `role`, `slot`, `style`, `aria-label`, `aria-pressed`, `onClick`, `onInput`, `onChange`, `onSubmit`, `onPointerMove` |
| elements without a hyphen, except drawings        | also `lang`, `dir`, the other `aria-` attributes, `onPointerDown`, `onPointerUp`                                                                          |
| `input`, `button`, `textarea`, `select`, `option` | also `type`, `name`, `value`, `placeholder`, `disabled`                                                                                                   |
| `textarea`                                        | also `rows`                                                                                                                                               |
| `a`                                               | also `href`                                                                                                                                               |
| `img`                                             | also `src` with a stored file, and `alt`                                                                                                                  |
| `audio`, `video`                                  | also `src` with a stored file, and `controls`                                                                                                             |
| `time`                                            | also `dateTime`                                                                                                                                           |
| `progress`                                        | also `value`, `max`                                                                                                                                       |
| `svg` and the shapes in it                        | `role`, `aria-label`, `aria-hidden`, and the attributes of the shape, such as `d`, `points`, `fill`, `stroke` and `transform`                             |

So `key`, `htmlFor`, `hidden`, `target`, `tabIndex`, `checked`, `selected`,
`min`, `max`, `step`, `maxLength`, `inputMode`, `spellCheck`, `onKeyDown` and
`onBlur` are refused on native elements. A `cf-input` takes `min`, `max`,
`step`, `maxlength`, `inputmode` and `spellcheck`, in small letters. All but
`spellcheck` are texts.

```text
// Refused
<input type="range" aria-label="Donuts" min="1" max="12" value={s.text} />

// Works
<cf-input
  type="range"
  aria-label="Donuts"
  min="1"
  max="12"
  value={s.text}
/>
```

A native checkbox cannot show its state. Example 06.

```text
// Refused
<input type="checkbox" aria-label="Open" checked={s.open} />

// Works
const setOpen = handler<{ open: boolean }, State>(({ open }, s) => {
  s.open = open;
});
<cf-checkbox
  role="checkbox"
  checked={s.open}
  onClick={() => setOpen(s)({ open: !s.open })}
>
  Open
</cf-checkbox>
```

`cf-select` is refused in every form, with `invalid attribute value`, `$value`
or `items`. Use a native `select`. `cf-avatar` takes no `src`. Show an `img` if
there is a picture. Example 21.

### `Enum is not assignable to Bool`

`aria-pressed` on a `cf-` component takes a flag and not a text. Example 02.

```text
// Refused
<cf-button aria-pressed={s.open ? "true" : "false"}>Open</cf-button>

// Works
<cf-button aria-pressed={s.open}>Open</cf-button>
```

### `unregistered component`

The element does not exist for a pattern. These do. The list is at the end of
`runtime/core/compiler/src/table.rs`, and the `cf-` components are above it.

```text
article aside blockquote div h1 h2 h3 h4 h5 h6 li nav ol p section span ul
button form textarea img audio video input label a main header footer strong
em b i code pre small br hr table thead tbody tr td th select option details
summary time progress svg path circle rect line g ellipse polyline polygon
```

```text
// Refused
<figure>Plain</figure>

// Works
<div role="figure" aria-label="Plain">Plain</div>
```

## Handlers and events

### `call a bound handler in the event`

Also `write a string enum or tagged record union`, for `&&`. The arrow of an
event is one call of one handler. Put the condition into the handler, or around
the control. To choose between two handlers, put the condition outside of the
arrow.

```text
// Refused
const add = handler<{ by: number }, State>(({ by }, s) => {
  s.count += by;
});
<button type="button" onClick={() => s.count < 3 && add(s)({ by: 1 })}>
  Add
</button>

// Refused
const add = handler<{ by: number }, State>(({ by }, s) => {
  s.count += by;
});
<button
  type="button"
  onClick={() => {
    if (s.count < 3) add(s)({ by: 1 });
  }}
>
  Add
</button>

// Works
const add = handler<{ by: number }, State>(({ by }, s) => {
  if (s.count < 3) s.count += by;
});
<button
  type="button"
  disabled={s.count >= 3}
  onClick={() => add(s)({ by: 1 })}
>
  Add
</button>

// Works
const open = handler<void, State>((_, s) => {
  s.open = true;
});
const close = handler<void, State>((_, s) => {
  s.open = false;
});
<button type="button" onClick={s.open ? close(s) : open(s)}>Door</button>
```

### `throw an Error with a literal message`

The message of a refusal is one fixed text in quotation marks. A text in
backticks with a value and a constant are refused. Show the number on the page
instead. Example 05.

```text
// Refused
if (s.count > 2) throw new Error(`Only ${s.count} are left.`);

// Works
if (s.count > 2) throw new Error("Not enough donuts are left.");
```

### `the event sends no value`

A `cf-input` and a `cf-textarea` have their own events. `oncf-input` runs while
somebody types, and `oncf-change` when they are done. A native `input` has
`onInput` and `onChange`. Example 16.

```text
// Refused
const type = handler<{ value: string }, State>(({ value }, s) => {
  s.text = value;
});
<cf-input aria-label="Name" value={s.text} onInput={type(s)} />

// Works
const type = handler<{ value: string }, State>(({ value }, s) => {
  s.text = value;
});
<cf-input aria-label="Name" value={s.text} oncf-input={type(s)} />
```

`the event sends no target` has a related cause: the value is in the event
itself. Write `e.value`, and not `e.target.value`.

```text
// Refused
const type = handler<{ value: string }, State>(({ value }, s) => {
  s.text = value;
});
<input
  aria-label="Name"
  value={s.text}
  onInput={(e) => type(s)({ value: e.target.value })}
/>

// Works
const type = handler<{ value: string }, State>(({ value }, s) => {
  s.text = value;
});
<input
  aria-label="Name"
  value={s.text}
  onInput={(e) => type(s)({ value: e.value })}
/>
```

### `bind the declared handler to the pattern state`

A handler is bound to the state, and the row comes with the event. Example 06.

```text
// Refused
const sell = handler<void, { donut: Donut }>((_, s) => {
  s.donut.sold = true;
});
{s.donuts.map((donut) => (
  <button type="button" onClick={sell({ donut })}>Sell</button>
))}

// Works
const sell = handler<{ donut: Donut }, State>(({ donut }) => {
  donut.sold = true;
});
{s.donuts.map((donut) => (
  <button type="button" onClick={() => sell(s)({ donut })}>Sell</button>
))}
```

## Functions

### `return JSX for UI`

A function cannot return an element, and a constant cannot hold one as a part of
a view. Make a pattern and use it as an element. Example 26.

```text
// Refused
function label(name: string) {
  return <b>{name}</b>;
}
<p>{label(s.text)}</p>

// Works
const Label = pattern((p: PatternState<{ name: string }>) => ({
  [UI]: <b>{p.name}</b>,
}));
<p><Label name={s.text} /></p>
```

### `narrow the receiver before reading this field`

This comes for a value that can be absent, and also for a method after `?.`,
where TypeScript is content. Use `??` before the method, or test a constant.

```text
// Refused
type Order = { names: string[] };
interface State { order?: Order }
<p>{s.order?.names.join(", ") ?? "Nothing"}</p>

// Works
type Order = { names: string[] };
interface State { order?: Order }
<p>{(s.order?.names ?? []).join(", ")}</p>

// Works
type Order = { names: string[] };
interface State { order?: Order }
const order = s.order;
<p>{order === undefined ? "Nothing" : order.names.join(", ")}</p>
```

### `unsupported member NAME for TYPE`

Also `unresolved name NAME` and `expected an iterable`. The language has a part
of the library of JavaScript. The methods that exist are in
`runtime/core/compiler/src/table.rs`.

| Missing                      | Write                                                            |
| ---------------------------- | ---------------------------------------------------------------- |
| `a.localeCompare(b)`         | `a < b ? -1 : a > b ? 1 : 0`                                     |
| `Math.random()`              | `context.random()`, the third argument of a handler. Example 05. |
| `Math.PI`, `Math.sin`        | turn a shape with `transform="rotate(54 50 50)"`                 |
| `n.toLocaleString()`, `Intl` | a function of your own. Example 15 has one for money.            |
| `parseFloat`, `parseInt`     | `Number.parseFloat`, `Number.parseInt`                           |
| `Array.from({ length: n })`  | a `for` loop with `push`                                         |
| `encodeURIComponent(text)`   | `new TextEncoder().encode(text).toHex().replace(/(..)/g, "%$1")` |
| `new Date()`                 | `Temporal`. See [Dates](#dates).                                 |

```text
// Refused
<p>{s.donuts.toSorted((a, b) => a.name.localeCompare(b.name)).length}</p>

// Works
<p>
  {s.donuts.toSorted((a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : 0)
    .length}
</p>

// Works
function encoded(text: string): string {
  return new TextEncoder().encode(text).toHex().replace(/(..)/g, "%$1");
}
<p>{encoded(s.text)}</p>
```

### `A view or derived value cannot call a function that writes state`

The function may not write any state. This also comes if it changes a field of a
record that it made itself. Put a new record in its place.

```text
// Refused
function spans(text: string): number {
  const marks: { end: number }[] = [];
  for (const letter of text) {
    const last = marks.at(-1);
    if (last !== undefined) last.end = letter.length;
    else marks.push({ end: 0 });
  }
  return marks.length;
}
<p>{spans(s.text)}</p>

// Works
function spans(text: string): number {
  const marks: { end: number }[] = [];
  for (const letter of text) {
    const last = marks.at(-1);
    if (last !== undefined) marks[marks.length - 1] = { end: letter.length };
    else marks.push({ end: 0 });
  }
  return marks.length;
}
<p>{spans(s.text)}</p>
```

### `unknown field NAME`

If the name is right, the value is a union that the compiler has not narrowed.
It does not follow `||` between two cases of a union. Compare with the one case
that has the field.

```text
// Refused
type Typed =
  | { kind: "price"; cents: number }
  | { kind: "bad" }
  | { kind: "no" };
function read(text: string): Typed {
  if (text === "") return { kind: "no" };
  const cents = Number.parseInt(text, 10);
  return Number.isNaN(cents) ? { kind: "bad" } : { kind: "price", cents };
}
const typed = read(s.text);
if (typed.kind === "no") return;
if (typed.kind === "bad" || typed.cents === 0) return;
s.count = typed.cents;

// Works
type Typed =
  | { kind: "price"; cents: number }
  | { kind: "bad" }
  | { kind: "no" };
function read(text: string): Typed {
  if (text === "") return { kind: "no" };
  const cents = Number.parseInt(text, 10);
  return Number.isNaN(cents) ? { kind: "bad" } : { kind: "price", cents };
}
const typed = read(s.text);
if (typed.kind !== "price" || typed.cents === 0) return;
s.count = typed.cents;
```

### `invalid scalar conversion`

`String(…)` takes one kind of value. Decide about the absent number first.

```text
// Refused
interface State { cents?: number }
<input aria-label="Price" value={String(s.cents ?? "")} />

// Works
interface State { cents?: number }
const cents = s.cents;
<input aria-label="Price" value={cents === undefined ? "" : String(cents)} />
```

## Dates

A handler reads `context.time`, in seconds, or `context.utcDay`. A view gets
`utcDay` as its second argument. Both are in UTC, so in the evening in America
the day is already tomorrow's. Example 09 has the function that turns `utcDay`
into a date. Compare dates with `equals` and `Temporal.PlainDate.compare`.
Example 11.

### `String is not assignable to PlainDate`

A date field sends a text. Turn it into a date in the handler. Leave out the
empty text, which is not a date and would refuse the event. Example 09.

```text
// Refused
interface State { day?: Temporal.PlainDate }
const choose = handler<{ value: string }, State>(({ value }, s) => {
  s.day = value;
});

// Works
interface State { day?: Temporal.PlainDate }
const choose = handler<{ value: string }, State>(({ value }, s) => {
  if (value !== "") s.day = Temporal.PlainDate.from(value);
});
```

## Patterns used inside a pattern

In this section a _part_ is a pattern that a page uses as an element.

### `indistinguishable applications, use separate declarations`

The same part stands twice in a view, or in two `map`s of the same list. Map
over a list, or make two constants. Two `map`s of different lists can show the
same part.

```text
// Refused
const Label = pattern((p: PatternState<{ name: string }>) => ({
  [UI]: <b>{p.name}</b>,
}));
<p><Label name="Plain" /><Label name="Glazed" /></p>

// Works
const Label = pattern((p: PatternState<{ name: string }>) => ({
  [UI]: <b>{p.name}</b>,
}));
<p>{["Plain", "Glazed"].map((name) => <Label name={name} />)}</p>

// Works
const Label = pattern((p: PatternState<{ name: string }>) => ({
  [UI]: <b>{p.name}</b>,
}));
const first = Label({ name: "Plain" });
const second = Label({ name: "Glazed" });
<p>{first[UI]}{second[UI]}</p>
```

### `unresolved value declaration`

A handler cannot call a pattern that has no name, as in
`export default pattern(…)`. Write `export const Label = pattern(…)` and import
it with `import { Label }`. A file with two patterns and a test needs a default
too, or the message is `export the entry pattern as default`. Add
`export default Label;`. Example 26.

### `a view passes a stored collection here`

A part takes a list of records only from a list of the state. Give it the stored
rows, and let it filter and compute. The part needs no default for that list.

```text
// Refused
const Names = pattern((p: PatternState<{ rows: { name: string }[] }>) => ({
  [UI]: <div>{p.rows.map((row) => <p>{row.name}</p>)}</div>,
}));
<Names rows={s.donuts.map((donut) => ({ name: donut.name }))} />

// Works
const Names = pattern((p: PatternState<{ rows: Donut[] }>) => ({
  [UI]: <div>{p.rows.map((row) => <p>{row.name}</p>)}</div>,
}));
<Names rows={s.donuts} />
```

### `unresolved event handler`

Also `unexpected call`. The input for a handler is optional. Make it required,
and add a flag if the part sometimes has no button. Example 26.

```text
// Refused
const Buy = pattern((p: PatternState<{ buy?: Verb<void> }>) => ({
  [UI]: <button type="button" onClick={p.buy}>Buy</button>,
}));
<Buy />

// Works
const buy = handler<void, State>((_, s) => {
  s.count += 1;
});
const Buy = pattern((p: PatternState<{ buy: Verb<void>; can: boolean }>) => ({
  [UI]: <p>{p.can && <button type="button" onClick={p.buy}>Buy</button>}</p>,
}));
<Buy buy={buy(s)} can={s.open} />
```

### `handler and pattern disagree about policies or scope for NAME`

You import something, perhaps only a type, from a file that also has a handler
for another state. The compiler compares the two states, even if you do not use
the handler. While the pattern is only an element of a page, this can compile,
and the message comes when a test makes an instance of it. Keep types and
functions in one file, and the handlers that use them in another.

### Reading an output of a part

A page cannot read an output of a part that has a view. The message is
``cannot capture `NAME` here because it is not a scalar literal`` or
`` Unsupported value type `Template` ``. Let both call the same function.
Example 26.

```text
// Refused
const Tag = pattern((p: PatternState<{ cents: number }>) => ({
  price: `${p.cents} cents`,
  [UI]: <b>{p.cents}</b>,
}));
const tag = Tag({ cents: s.count });
<p>{tag.price}{tag[UI]}</p>

// Works
function price(cents: number): string {
  return `${cents} cents`;
}
const Tag = pattern((p: PatternState<{ cents: number }>) => ({
  [UI]: <b>{price(p.cents)}</b>,
}));
<p>{price(s.count)}<Tag cents={s.count} /></p>
```

## Tests

### `unsupported or ill-typed pure test expression`

The callback of `sees` can compare, calculate, read a field, read a row by its
place, and use `length`, `map`, `filter`, `some` and `every`. It cannot use
`?.`, `at`, `find`, `includes` or another method. State the whole value, or
export the answer from the pattern.

```text
// Refused
ada.sees(app.donuts, (rows) => rows[0]?.name === "Plain"),

// Refused
ada.sees(app.text, (text) => text.includes("Plain")),

// Works
ada.sees(app.donuts, []),
ada.sees(app.donuts, (rows) => rows.every((row) => row.cents > 0)),
ada.sees(app.donuts, (rows) => rows.length === 0 || rows[0].name === "Plain"),
```

The same message comes for two more things that a test cannot do:

| In the test                                                    | What to do                                                                                                               |
| -------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `Card({ name: app.name })`, an export as an input              | Write the value: `Card({ name: "Plain" })`. An input that is an `InstanceRef` takes the instance, `Card({ shop: app })`. |
| `(rows) => rows[0].card.open`, a field of an instance in a row | Read the instance itself, `ada.sees(card.open, true)`, or export `s.rows.map((row) => row.card.open)`.                   |

### `unsupported non-row handler effect`

The handler calls another instance, and `cf test` does not run that. Test the
other instance with `sends`, and the call in a browser.

### A part that takes a `Verb`

A test cannot give a part its `Verb`, so it cannot press a button of this part.
An export, `buy: app.buy`, gives
`unsupported or ill-typed pure test expression`. Without it, the message is
`` missing field `buy` ``. A fixture that shows the part does not help, because
`cf test` does not draw parts. A list of parts in an export gives
`pass an input or a constant to a value library`.

Test the handler through the page, which exports it, and look at the button in a
browser:

```text
// Works: files
// card.tsx
interface CardInput { name: string; buy: Verb<{ by: number }> }
export const Card = pattern((p: PatternState<CardInput>) => ({
  [UI]: (
    <button type="button" onClick={() => p.buy({ by: 2 })}>Buy {p.name}</button>
  ),
}));
// main.tsx
import { Card } from "./card.tsx";
interface State { count: Default<number, 0> }
const buy = handler<{ by: number }, State>(({ by }, s) => {
  s.count += by;
});
export default pattern((s: PatternState<State>) => ({
  count: s.count,
  buy: buy(s),
  [UI]: <main><Card name="Plain" buy={buy(s)} /></main>,
}));
// main.test.tsx
import Shop from "./main.tsx";
export const buys = test("buys two", (t) => {
  const ada = t.owner("Ada");
  const shop = Shop({});
  return [ada.sends(shop.buy, { by: 2 }), ada.sees(shop.count, 2)];
});
```

If a test has to press the button, keep the button in the page. A part without a
`Verb` can have a test of its own: `Card({ donuts: [{ name: "Plain" }] })` gives
it rows, and the test can press the buttons that run the handlers of the part.

### `module syntax limit exceeded (2049 markers, maximum 2048)`

The test has too many rows written out. Each row of two fields counts three
markers, and each further field one more. So a test can give a page about 600
rows of two fields, `Shop({ donuts: [{ name: "Plain", cents: 150 }, …] })`, also
if the page has starting rows. A person in a row is `ada`.

For more rows, and for rows with a date or a reference to another row, write a
fixture: a pattern with the same state and a handler that makes the rows. The
state and the handlers are in a file without a pattern, which can declare
starting rows. Examples 23 and 38.

```text
// Works: files
// actions.ts
export interface Donut { name: string; cents: number }
export interface State {
  donuts: Default<Donut[], [{ name: "Plain"; cents: 150 }]>;
}
export const add = handler<{ name: string }, State>(({ name }, s) => {
  if (s.donuts.length >= 2000) throw new Error("The list is full.");
  s.donuts.push({ name, cents: 150 });
});
// full.fixture.tsx
import { add, type State } from "./actions.ts";
const fill = handler<{ count: number }, State>(({ count }, s) => {
  for (let i = 0; i < count; i++) s.donuts.push({ name: "Glazed", cents: 180 });
});
export const Full = pattern((s: PatternState<State>) => ({
  count: s.donuts.length,
  add: add(s),
  fill: fill(s),
  [UI]: <ul>{s.donuts.map((donut) => <li>{donut.name}</li>)}</ul>,
}));
// main.test.tsx
import { Full } from "./full.fixture.tsx";
export const full = test("takes 2,000 donuts", (t) => {
  const ada = t.owner("Ada");
  const shop = Full({});
  return [
    ada.sends(shop.fill, { count: 999 }),
    ada.sends(shop.fill, { count: 1000 }),
    ada.sees(shop.count, 2000),
    ada.sends(shop.add, { name: "Plain" }).refused("handler"),
  ];
});
```

This tests the handler. The view of the page is not in the fixture. To test that
the view stays under its limit, give the rows to the page itself, or copy its
list into the fixture. Then look at the page in a step after the rows are there,
such as `ada.lacks(button("nothing"))`. Without such a step the test passes,
even if the page is over the limit.

### `expected an exported test constant`

Also `expected a call`. A test file holds only tests, and a test holds only
people, patterns and its list of steps. A constant for a text, a helper function
and a function that returns steps are refused. Repeat the text.

### `control not found`

The message lists the controls that the test sees. Causes that the list does not
explain:

| Control                  | What the test needs                                                                                                                                 |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cf-checkbox`            | `role="checkbox"` and `onClick`. Without the role it is not found, and with `oncf-change` alone the message is `no activation binding`. Example 06. |
| a `form`                 | `role="form"` and `aria-label`, and then `control("form", "NAME")`. Example 11.                                                                     |
| `<button type="submit">` | `ada.presses(control("form", "NAME"))`. A press on the button gives `no activation binding`.                                                        |
| a control in a part      | send the event to the handler that the page exports. `cf test` does not draw parts.                                                                 |

### `expected a control and an unambiguous instance`

The test has two instances. Name the one that you mean, last in `button`,
`field` or `control`.

```text
// Refused
const shop = Shop({});
const other = Shop({});
return [ada.presses(button("Buy"))];

// Works
const shop = Shop({});
const other = Shop({});
return [ada.presses(button("Buy", shop))];
```

### `invalid test step or outcome`

`fills` has no `.refused("handler")`. Export the handler from the pattern, and
send the event with `sends`, which has it.

### A mocked request stays without an answer

The result is still `undefined` after `wait`, and the test says `received null`.
The pattern sends a request, to a service or to a model, only after a step has
read something of it. Read the result or `pending` once before the `wait`.

```text
return [
  mock("weather", { ok: '{"degrees":21}' }),
  ada.sees(app.degrees, undefined),
  wait(1),
  ada.sees(app.degrees, 21),
];
```

For a model the name is `"model"`. Example 33.

## People and privacy

### `(InvalidEventBinding)`

A button for a reviewed press stands inside a condition, and a part of its three
names stands on an element around the condition. Put all three on the button.
Example 37.

```text
// Refused
interface State {
  open: Default<boolean, true>;
  sold: TrustedActionWrite<Default<number, 0>, typeof buy, "Buy", "Shop">;
}
const buy = handler<void, State>((_, s) => {
  s.sold += 1;
});
<main data-ui-pattern="Shop" data-ui-event-integrity="Shop">
  {s.open && (
    <button type="button" data-ui-action="Buy" onClick={buy(s)}>Buy</button>
  )}
</main>

// Works
interface State {
  open: Default<boolean, true>;
  sold: TrustedActionWrite<Default<number, 0>, typeof buy, "Buy", "Shop">;
}
const buy = handler<void, State>((_, s) => {
  s.sold += 1;
});
<main>
  {s.open && (
    <button
      type="button"
      data-ui-pattern="Shop"
      data-ui-event-integrity="Shop"
      data-ui-action="Buy"
      onClick={buy(s)}
    >
      Buy
    </button>
  )}
</main>
```

### `a disclosed value must fill a hole in the same template`

The place is 1:1. `discloses` and the text of the button each compute the value.
Compute it once in a constant, and use that constant in both. Example 37.

```text
// Refused
interface State {
  cents: Default<number, 150>;
  sold: TrustedActionWrite<Default<number, 0>, typeof buy, "Buy", "Shop">;
}
function price(cents: number): string {
  return `${cents} cents`;
}
const buy = handler<void, State>((_, s) => {
  s.sold += 1;
});
<button
  type="button"
  data-ui-pattern="Shop"
  data-ui-event-integrity="Shop"
  data-ui-action="Buy"
  discloses={[price(s.cents)]}
  onClick={buy(s)}
>
  Buy for {price(s.cents)}
</button>

// Works
interface State {
  cents: Default<number, 150>;
  sold: TrustedActionWrite<Default<number, 0>, typeof buy, "Buy", "Shop">;
}
function price(cents: number): string {
  return `${cents} cents`;
}
const buy = handler<void, State>((_, s) => {
  s.sold += 1;
});
const words = price(s.cents);
<button
  type="button"
  data-ui-pattern="Shop"
  data-ui-event-integrity="Shop"
  data-ui-action="Buy"
  discloses={[words]}
  onClick={buy(s)}
>
  Buy for {words}
</button>
```

### `` a list with listWithSkip needs `AllowListingSkip<T>` ``

A private row refers to a row of another list. Store the text that you need in
the private row. Example 36.

### `refused policy` and `projection refused: Refused` in a test

These are refusals of the server, which `cf test` repeats.

- `refused policy` for an event: the handler stores something that depends on a
  private value in a field with more readers, such as a public flag beside a
  private text. Write the two fields in two events, as below. Or it writes a
  `TrustedActionWrite` field without a press.
- `projection refused: Refused` for a page: the view shows a field or a list
  that this person may not read. For a list, put a condition around it, as in
  `{s.team.includes(viewer) && …}`. For a single value a condition is not
  enough, which only a server shows. See the next section.

The next three messages name no place. Their sources share these types:

```text
type Me = readonly [{
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
}];
interface Donut { name: string; cents: number }
interface Note { name: string; text: string }
interface State {
  donuts: Default<Donut[], [{ name: "Plain"; cents: 150 }]>;
  count: Default<number, 0>;
  open: Default<boolean, false>;
  draft: PerUser<Confidential<Default<string, "">, Me>>;
  notes: PerUser<Confidential<Default<Note[], []>, Me>>;
}
```

### `display refused: Refused`

A row or a view reads a private value, and a `cf-` component in it has a
computed property, such as `aria-label`. What is computed beside a private value
counts as private too. Show the private value in a part of its own. Example 21.

```text
// Refused
{s.donuts.map((donut) => (
  <div>
    <p>{s.notes.find((note) => note.name === donut.name)?.text ?? ""}</p>
    <cf-button aria-label={`Buy ${donut.name}`} onClick={buy(s)}>Buy</cf-button>
  </div>
))}

// Works
interface NoteInput { donut: Donut; notes: Note[] }
const MyNote = pattern((p: PatternState<NoteInput>) => ({
  [UI]: (
    <p>{p.notes.find((note) => note.name === p.donut.name)?.text ?? ""}</p>
  ),
}));
{s.donuts.map((donut) => (
  <div>
    <MyNote donut={donut} notes={s.notes} />
    <cf-button aria-label={`Buy ${donut.name}`} onClick={buy(s)}>Buy</cf-button>
  </div>
))}
```

### `refused policy` for one press that reads a private value

The handler reads a note and also stores the public field `open`. One press can
send two events: `onClick` of the submit button, and `onSubmit` of its form.

```text
// Refused
const edit = handler<{ donut: Donut }, State>(({ donut }, s) => {
  s.draft = s.notes.find((note) => note.name === donut.name)?.text ?? "";
  s.open = true;
});

// Works
const load = handler<{ donut: Donut }, State>(({ donut }, s) => {
  s.draft = s.notes.find((note) => note.name === donut.name)?.text ?? "";
});
const show = handler<void, State>((_, s) => {
  s.open = true;
});
{s.donuts.map((donut) => (
  <form role="form" aria-label={donut.name} onSubmit={show(s)}>
    <button type="submit" onClick={() => load(s)({ donut })}>Edit</button>
  </form>
))}
```

### `refused invalid`

The event leaves out an optional field that is `Confidential`. Make the field
required, and send `""`.

```text
// Refused
const save = handler<{ name: string; text?: Confidential<string, Me> }, State>(
  ({ name, text }, s) => {
    s.notes.push({ name, text: text ?? "" });
  },
);

// Works
const save = handler<{ name: string; text: Confidential<string, Me> }, State>(
  ({ name, text }, s) => {
    s.notes.push({ name, text });
  },
);
```

### No message: somebody removes the entry of another person

Anybody who may write can send an event with any rows in it, and not only what
your buttons send. A handler that takes several optional rows and checks the
writer of the first one removes the second one without a check. Write one
handler for each kind of entry. `myRole()` is refused in a handler, so owners
get a handler of their own. Example 36.

```text
// Wrong
const remove = handler<{ meal?: Meal; visit?: Visit }, State>(
  ({ meal, visit }, s, { issuer }) => {
    const by = meal?.by ?? visit?.by;
    if (by !== issuer) throw new Error("Somebody else wrote this.");
    if (meal !== undefined) s.meals.remove(meal);
    if (visit !== undefined) s.visits.remove(visit);
  },
);

// Works, and the same two for a visit
const removeMeal = handler<{ meal: Meal }, State>(({ meal }, s, { issuer }) => {
  if (meal.by !== issuer) throw new Error("Somebody else wrote this.");
  s.meals.remove(meal);
});
const removeAnyMeal = handler<RequiresOwner<{ meal: Meal }>, State>(
  ({ meal }, s) => {
    s.meals.remove(meal);
  },
);
```

Test it with the event that no button sends. `read` gives the rows:

```text
ben.sends(page.removeMeal, ({ read }) => ({ meal: read(page.meals)[0] }))
  .refused("handler"),
```

## Other messages

| Message                                                 | What to write                                                                                                                        |
| ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| `` outside bundle `../NAME` ``                          | A file outside the directory of the pattern. Copy it beside the pattern, or name a directory around both with `--root DIR`.          |
| `use named fields`                                      | `push` takes no spread. Write out the fields: `s.donuts.push({ name: old.name, cents: 0 })`.                                         |
| `use a record literal for the event`                    | Write the fields in the call, `save(s)({ text: "Plain" })`, and not a constant that holds them.                                      |
| `A function outside a handler cannot add a row`         | Declare the function inside the handler, as an arrow function in a `const`.                                                          |
| `call a resolved helper`                                | The line computes something and does not use it. Store the result or return it.                                                      |
| `write Map<K,V> or Set<T> type arguments`               | Name the types, `new Map<string, number>(…)`. If the entries hold rows, the message is `write a string enum or tagged record union`. |
| `expected an array`, for a loop through a `Set`         | `for (const name of [...names])`                                                                                                     |
| `unsupported type NAME; write a concrete type`          | Import the type.                                                                                                                     |
| `` A drawing has no attribute `NAME` ``                 | Put the `style`, `id` or `class` on an element around the `svg`.                                                                     |
| `` `===` cannot use two values of Temporal.PlainDate `` | `day.equals(other)`, or `Temporal.PlainDate.compare(day, other) < 0` for before.                                                     |
| ``Temporal has no `Now` in a pattern``                  | `context.time` or `context.utcDay`. See [Dates](#dates).                                                                             |
| `` missing field `NAME` ``, in a test                   | A row in a test needs every field, also one with a `Default`.                                                                        |

## Accepted by the compiler, and wrong in the browser

`cf test` passes for these, except where the table says that it can show the
fault. The last column names the file in
`docs/history/plans/learning-examples/notes/` that describes the case. Each of
them was seen in a second run.

| What you see                                                                                             | Cause, and what to write                                                                                                                                                                                                                                                                                                                                                                                                                                          | Notes                                 |
| -------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| "This page does not exist, or you cannot open it.", for everybody except the person who may read a field | The view shows a `Confidential` field of its own instance, also behind a condition. Put the value into an instance of its own, and show it in a part with `isUnavailable`. Example 24.                                                                                                                                                                                                                                                                            | `p8.md`                               |
| The same message in place of a `cf-progress` or another `cf-` component                                  | One of its properties, such as `value` or `aria-label`, comes from an instance in another space, even if this person may read it. Show the value as text or in a native element. Example 30 draws the bar with two `div`.                                                                                                                                                                                                                                         | `b28-30.md`                           |
| The same message in place of a form                                                                      | The form is a part that gets a list of the page and keeps a `PerSession` draft, and the browser draws the part. Keep the form in the page. Practice pattern [reading-digest](practice/reading-digest/main.tsx).                                                                                                                                                                                                                                                   | `p7.md`                               |
| A press on a button changes nothing, and no message appears                                              | A part binds a handler to its own state and gives it to a part inside it. Bind the handler in the page, and hand it through. Example 40.                                                                                                                                                                                                                                                                                                                          | `b40.md`                              |
| "This action does not accept what the page sent."                                                        | A part calls a handler of an instance that it got as an input. Call it in a handler of the page, and give that handler to the part.                                                                                                                                                                                                                                                                                                                               | `b28-30.md`                           |
| The same message, and a text that somebody typed is not stored                                           | The handler reads a `PerSession<Confidential<…>>` field. The browser does not always send such a value with the press. Declare the field as `PerUser`. Practice pattern [choir](practice/choir/choir.ts).                                                                                                                                                                                                                                                         | `choir.md`                            |
| "What this action needs does not exist, or you cannot open it."                                          | The page shows a stored value and also a value computed from `present(…)`, such as its length. Show live entries only with `present(…).map(…)`. Example 25.                                                                                                                                                                                                                                                                                                       | `b23-25.md`                           |
| Two entries are stored as one, or an entry lacks its last letter                                         | Somebody typed quickly. A handler that stores and also empties the field joins entries, and a button that sends the text of the page loses letters. Let the handler read the stored `PerSession` fields, and empty them in a second handler on `onSubmit`, which changes only the tab. Keep the submit button on the page. Example 04, and [lent-things](practice/lent-things/main.tsx) for several fields. For one text, `cf-message-input` is enough, as in 06. | `f1.md`, `vp5.md`                     |
| The second press of a double click removes the next row, or presses another button                       | After the first press, something else is under the pointer. Show "Remove" only for a selected row (18), take such buttons away after one press (15), or give opposite buttons places of their own (04).                                                                                                                                                                                                                                                           | `f3.md`, `f4.md`                      |
| A `cf-button` with `type="submit"` does nothing in a `form`                                              | The component does not know the native form. Use `<button type="submit">`, or give the `cf-button` an `onClick`. Examples 11 and 04. A test that presses the button shows it.                                                                                                                                                                                                                                                                                     | `b02-04.md`                           |
| A `select` is empty, although its value is set                                                           | Its options come from a `map`. Write out the options. Example 19.                                                                                                                                                                                                                                                                                                                                                                                                 | `b19-20.md`                           |
| A date field stores the year 0202                                                                        | The field sends an event for each digit of the year. Leave out years before 1000. Example 09.                                                                                                                                                                                                                                                                                                                                                                     | `b08-10.md`                           |
| A field shows a value that is not stored                                                                 | The handler refused it with `throw`, and the field keeps what somebody typed. Show the stored value beside the field.                                                                                                                                                                                                                                                                                                                                             | `p2.md`                               |
| A screen reader says an old name of a button, or none                                                    | The text of a `cf-button` is computed. Set `aria-label` to the same text. Example 15.                                                                                                                                                                                                                                                                                                                                                                             | `b11-13.md`, `b14-15.md`, `b38-39.md` |
| The error `Decode` from `fetchJson`, for an answer that looks right                                      | The service sends a field that your type does not declare. Use `fetchText` and `JSON.parse`, which leave it out. Example 31. A test with a mocked answer shows it.                                                                                                                                                                                                                                                                                                | `b31-33.md`                           |
| `data-pending-text` shows nothing while the server works                                                 | The button is inside a `cf-theme`. Do not rely on it there.                                                                                                                                                                                                                                                                                                                                                                                                       | `b23-25.md`                           |
| The text in `cf-code-editor` cannot be read in dark mode                                                 | The editor is white and takes the color of its text from the page. Put it into a `cf-theme` with `colorScheme: "light"`, and set the color there. Example 17.                                                                                                                                                                                                                                                                                                     | `b16-18.md`                           |
| The console warns about "Pattern rendering issues"                                                       | The `d` of a `path` is an empty text. Use `M0 0` for a path that draws nothing.                                                                                                                                                                                                                                                                                                                                                                                   | `p1.md`                               |

### `projection refused: Limit` and `query refused: Limit`

A page has a fixed amount of work and memory. `cf test` allows a sixteenth of
the work that a server allows, so a page that a test refuses can still open. On
a server the message is
`The server could not load this view, because it reached
the limit`, with `fuel`
for work and `value-bytes` for memory. If stored rows are the cause, nobody can
open the page any more, not even to remove a row.

So fill a copy of your pattern with as many rows as somebody has after two
years, and open it in a browser. A test shows the limit of `cf test` only if a
step after the last row looks at the page. 23 and 38 stop at a number of rows,
and `full.fixture.tsx` tests that.

Let a page do its work only for what it shows. The numbers are the rows that one
small page held in `cf test`.

- **Do not search through a list for each row of another list.** With
  `s.others.filter((o) => o.row === row).length` in each row, the page held 121
  rows. With one loop that fills a `Map` before the view, it held 1,250. See 18
  and 23.
- **Compute texts and dates in the row that shows them.** With a computed list
  of records in the body of the pattern, the page held 61 rows. With the same
  functions called in the JSX of the row, it held 185. See 11.
- **Show a long list in parts, and cut it before you compute or sort.** With
  `s.rows.slice(-50).map(…)` the page opened with 10,000 rows, the most that was
  tried. See 12 and 33.
- **A `filter` after the `slice` still costs work for each row that is left.**
  One page with three lists was over the limit with
  `s.weights.slice(-60).filter((w) => w.at >= start)`. It opened with the last
  26 rows, and also with all 60 and a loop that skips the old ones:
  `if (w.at < start) continue;`.
- **Take a short part of a long text before you search it**, as in
  `text.slice(0, 200).match(…)`. A search costs as much as the whole text is
  long. See 16.

To find the expensive list, work in the copy: fill one list at a time, and then
take out one computed part after another until the page opens. Press a few
buttons after the last row, since a page can also reach the limit later.
