# What the compiler refuses, and what to write instead

Read the first table before you write, and search this page for the text of a
message after that. `bin/cf test DIRECTORY` prints the message after the file,
the line and the column. It stops at the first refusal, so the next run can show
another one. `deno check FILE` lists all errors of TypeScript at once, such as
missing imports, but it accepts many sources that the compiler refuses.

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

The number after "Example" is a directory beside this page, and a name is a
pattern in [practice](practice).

## What refuses most first patterns

| You write                                                       | Do this                                                                                                |
| --------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| a list of rows inside another list                              | See [A list inside a list](#a-list-inside-a-list). Plan for this before you write the page.            |
| `align-content`, `list-style`, `font` or `outline` in a style   | Look at [what a style can hold](#a-style-cannot-hold-the-declaration-namevalue).                       |
| `min`, `checked`, `key` or `autoFocus` on a native element      | See [`invalid attribute NAME`](#invalid-attribute-name).                                               |
| an array, an object or a text in backticks at the top of a file | Put it into a function. See [Names from outside a function](#names-from-outside-a-function).           |
| much content in each entry of a long list that you wrote out    | Store the entries as starting rows. See [`work budget exhausted`](#work-budget-exhausted).             |
| an `interface` for something that you compute                   | Use `type`. An `interface` is a stored row. See [Storing data](#storing-data).                         |
| a date, a list or a person in a starting row                    | See [Starting rows](#starting-rows).                                                                   |
| `s.count < 3 && add(s)({ by: 1 })` in an event                  | Put the condition into the handler. See [Handlers and events](#handlers-and-events).                   |
| a type imported from a file that imports from this one          | The message is `cyclic import`. Put shared types into a file that imports nothing.                     |
| `rows.find(…)` or `text.includes(…)` in `sees`                  | See [`unsupported or ill-typed pure test expression`](#unsupported-or-ill-typed-pure-test-expression). |

## Lists in the view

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

Four forms work. If the groups are fixed, store them as starting rows. Make one
list for each group above the view, and choose among the lists by a field of the
group. A test can press the buttons of the inner rows. Example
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

If people can add groups, use a pattern for each group, and pass it the whole
list. Example [moving-boxes](practice/moving-boxes/main.tsx).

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

If names are enough, make one text with `join`. If a group has at most a few
rows, write out their places:
`[0, 1, 2].map((place) => {
  const donut = …filter(…).at(place); … })`.

```text
// Works
{s.boxes.map((box) => (
  <p>
    {box.title}: {s.donuts.filter((donut) => donut.box === box)
      .map((donut) => donut.name).join(", ")}
  </p>
))}
```

### `unsupported list source`

Also `expected collection`, for the result of `split`. Only a list of the state,
also after `filter`, `toSorted` and `slice`, and an array literal can become
elements. A list that a function returns cannot. Show it as one text, or write
out the places if there is a largest number of entries. Or let a handler store
rows, as 19 does.

```text
// Refused
function words(text: string): string[] {
  return text.split(" ");
}
<ul>{words(s.text).map((word) => <li>{word}</li>)}</ul>

// Works
<p style="white-space:pre-line">{s.text.split(" ").join("\n")}</p>

// Works
const words = s.text.split(" ");
<ul>
  {[0, 1, 2].map((place) => {
    const word = words[place];
    return word !== undefined && <li>{word}</li>;
  })}
</ul>
```

### `expected a list pipeline`

The list is a field of a row, or of the answer of a model. Show it as one text,
or give it to a pattern of its own. The message also comes for a list that is
cut after a choice, `(s.open ? a : b).slice(0, 3).map(…)`. Cut both lists before
the choice.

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

### `work budget exhausted`

This is a limit on the work of the compiler, and not on the page. The place is
always 1:1, and the file in the message is not the cause: it is the file that
the compiler was reading when the work ran out, often one that you only import.

Look for a list that is written out in the source. The compiler repeats the
content of its callback for each entry, and a literal list in a literal list
multiplies. It compiles the content once for a list of stored rows. So if the
entries are fixed groups or days with buttons, store them as starting rows, as
in [A list inside a list](#a-list-inside-a-list). Otherwise move what you
compute for each entry into a function, or the content into a pattern that you
use as an element. A test cannot press a button in such a pattern.

```text
// Works, and is refused with the content of nameAt in place of its call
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

### `write a string enum or tagged record union`

Two sides of a condition have types that do not fit together. In a view this is
often a list of examples beside the list of stored rows. Show them in two
places. The message also comes for `&&` in an event, which is under
[Handlers and events](#handlers-and-events), and for a `new Map(…)` without its
types that holds rows.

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

### Other messages about lists

| Message                                                                                                                                                                     | Refused                                                                                                    | Write                                                                                  |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| `A keyed JSX list needs row identity`                                                                                                                                       | `[1, 2, 3].filter((n) => n <= s.count).map(…)`                                                             | `[1, 2, 3].map((n) => n <= s.count && <i>{n}</i>)`. This also draws stars. Example 31. |
| `a keyed JSX list has no index`                                                                                                                                             | `s.donuts.map((donut, index) => …)`                                                                        | `s.donuts.indexOf(donut) + 1`. Example 27.                                             |
| `unsupported statement, use const, if, a call or a state assignment`, `use a conditional expression or a final callback return`, or `` Unsupported value type `Template` `` | `if (donut.sold) return null;` in the callback of a `map`                                                  | One `return` at the end: `return donut.sold !== true && <p>{donut.name}</p>;`          |
| `` Unsupported value type `Template` ``                                                                                                                                     | a callback that returns another `map`                                                                      | Put an element around the inner `map`.                                                 |
| `duplicate mounted child position`, or `missing child application site`                                                                                                     | a pattern as an element in a list that a condition chooses, `(s.open ? a : b).map((donut) => <Label … />)` | Write the elements in place, and compute their texts in functions.                     |

## Styles and attributes

### `` a style cannot hold the declaration `NAME:VALUE` ``

These are refused. Most of them have another form that works:

| Refused                                                                                 | Write                                                                                                                     |
| --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| `align-content`, `place-content`, `place-self`                                          | `align-items` and `justify-content`, or `align-items:start` in a grid                                                     |
| `list-style:none`                                                                       | `<li style="display:block">`                                                                                              |
| `font:inherit`                                                                          | `font-family:inherit;font-size:inherit`                                                                                   |
| `outline`, `appearance`, `resize`, `accent-color`, `pointer-events`, `touch-action`     | nothing                                                                                                                   |
| `border-top-width:6px`, `border-bottom-color:red`                                       | `border-top:6px solid`, `border-bottom:1px solid red`                                                                     |
| `margin-inline`, `padding-inline`, `padding-block`, `flex-flow`, `columns`, `order`     | the single properties, such as `margin-left` and `flex-wrap`                                                              |
| `grid-auto-flow`, `grid-auto-rows`, `grid-area`, `grid-template-areas`                  | `grid-template-columns`, `grid-column` and `grid-row`                                                                     |
| `float`, `position:fixed`, `text-wrap`, `text-shadow`, `filter`, `animation`            | `flex`, `position:sticky`, or nothing                                                                                     |
| `background:var(--cf-theme-color-surface)`, `background:none`, `background-image`       | `background-color:var(--cf-theme-color-surface)`. `background` takes only a hex color, `white`, `black` or `transparent`. |
| `border-collapse`, `border-spacing`, `table-layout`                                     | a grid of `div`s                                                                                                          |
| `fill`, `stroke`                                                                        | the attributes `fill` and `stroke` of the shape                                                                           |
| `minmax(min(100%, 19rem), 1fr)`, `max()`, `clamp()`, `color-mix()`, `url()`, a gradient | `flex:1 1 19rem;min-width:0` in a wrapping flex. `calc()`, `rgb()` and `hsl()` work.                                      |
| `var(--name, 1rem)`                                                                     | `var(--name)`                                                                                                             |
| `font-variant-numeric:lining-nums`                                                      | `normal`, `tabular-nums` or `proportional-nums`                                                                           |

A style can hold these properties, and variables of your own, such as
`--gap:1rem`. `z-index` goes from -1000 to 1000. The list is in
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

### `invalid attribute style`

The value is a condition between two texts. Put the condition into a text in
backticks, or into a function that returns `string`. Example 07.

```text
// Refused
<p style={s.open ? "color:green" : "color:red"}>Donuts</p>

// Works
<p style={`color:${s.open ? "green" : "red"}`}>Donuts</p>

// Works
function look(open: boolean): string {
  return open ? "color:green" : "color:red";
}
<p style={look(s.open)}>Donuts</p>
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

So these are refused on native elements:

- on every element: `key`, `hidden`, `tabIndex`, `draggable`, `inert`, `data-`
  attributes other than those for a reviewed press, `onKeyDown`, `onBlur`,
  `onFocus`, `onDoubleClick`
- on fields: `htmlFor`, `checked`, `selected`, `multiple`, `min`, `max`, `step`,
  `maxLength`, `inputMode`, `spellCheck`, `required`, `readOnly`, `pattern`,
  `autoComplete`, `autoFocus`, `cols`
- elsewhere: `target`, `rel` and `download` on `a`, `name` and `open` on
  `details`, `colSpan` and `scope` in a table
- in a drawing: `stroke-dasharray`, `stroke-miterlimit`, `pathLength` and
  `style`, and with the messages `A drawing has no attribute NAME` and
  `A drawing handles no events` also `id`, `class` and every event. Put these on
  an element around the `svg`, and write dashes as pieces of the `d` of a
  `path`.

A `cf-input` takes `min`, `max`, `step`, `maxlength`, `inputmode` and
`spellcheck`, in small letters. All but `spellcheck` are texts. A native
checkbox cannot show its state. Example 06.

```text
// Works
<cf-input
  type="range"
  aria-label="Donuts"
  min="1"
  max="12"
  value={s.text}
/>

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
there is a picture. Example 21. `aria-pressed` on a `cf-` component takes a flag
and not a text, or the message is `Enum is not assignable to Bool`. Example 02.

### `unregistered component`

The element does not exist for a pattern, such as `figure`, `dialog`, `dl` or
`text` in a drawing. Use a `div` with a `role`. These exist. The list is at the
end of `runtime/core/compiler/src/table.rs`, and the `cf-` components are above
it.

```text
article aside blockquote div h1 h2 h3 h4 h5 h6 li nav ol p section span ul
button form textarea img audio video input label a main header footer strong
em b i code pre small br hr table thead tbody tr td th select option details
summary time progress svg path circle rect line g ellipse polyline polygon
```

## Names from outside a function

### ``cannot capture `NAME` here because it is not a scalar literal``

This message has four causes. Its place is where `NAME` is used. Look at where
`NAME` is declared.

**At the top of a file,** also of a file that you import from. Only a plain
number, a flag or a text in quotation marks can be a constant there. An array,
an object, a text in backticks, a negative number, a sum such as `24 * 3600` and
a namespace (`import * as look`) are refused. An array with `as const` gives
`expected an array or a constant key`. Write the theme of a page in the
attribute, `<cf-theme theme={{ … }}>`. Example 01.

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

**The entry of a list around this list.** See
[A list inside a list](#a-list-inside-a-list).

**An output of another pattern.** See
[Reading an output of a part](#reading-an-output-of-a-part).

**The state, in a comparator.** A comparator reads only its two arguments.
Choose between two sorted lists. Example 08.

```text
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

If the type has to stay an `interface`, a `map` in a constant needs the type on
its callback: `s.donuts.map((donut): Price => ({ cents: donut.cents }))`.

A function that reads stored rows takes the interface of that list, or a `type`
with the fields that it needs. A second interface with the same fields is
refused.

```text
// Works
type Price = { cents: number };
function sum(prices: readonly Price[]): number {
  return prices.reduce((all, price) => all + price.cents, 0);
}
<p>{sum(s.donuts)}</p>
```

A function that changes the state takes `PatternState<State>`.

```text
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

### `give each record a distinct literal tag`

A field holds rows of several types. Use one field for each type.

```text
// Refused
interface State {
  boxes: Default<Box[], []>;
  donuts: Default<Donut[], []>;
  picked?: PerSession<Box | Donut>;
}
<p>{s.picked === undefined ? "Nothing" : "Something"}</p>

// Works
interface State {
  boxes: Default<Box[], []>;
  donuts: Default<Donut[], []>;
  pickedBox?: PerSession<Box>;
  pickedDonut?: PerSession<Donut>;
}
<p>{s.pickedBox === undefined ? "Nothing" : s.pickedBox.title}</p>
```

### Other messages about stored data

| Message                                                         | Cause, and what to write                                                                                                                                                                                                                                                       |
| --------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `` write a literal default or `[]` ``                           | A record cannot have a `Default`. Write `size?: Size`, and read `s.size ?? { wide: 2 }`.                                                                                                                                                                                       |
| `An array of Enum is not assignable to a mutable array of Enum` | A handler cannot assign a list of a union, not even an empty one, and the repairs in the message do not help. Store `string[]`, or rows with one field.                                                                                                                        |
| `write one value`                                               | The compiler takes `push`, `remove` and `moveAfter`, and not `moveBefore`, `insertBefore` or `insertAfter`.                                                                                                                                                                    |
| `use named fields`                                              | `push` takes no spread. Write out the fields: `s.donuts.push({ name: old.name, cents: 0 })`.                                                                                                                                                                                   |
| `Incompatible upgrade`, from `cf save`                          | A field got another type. One more text in a union counts too, also for a field of the tab with a default. Use `string` for a field whose values may grow, or add a field with a new name. A required field can become optional, except a `Text`, and not the other way round. |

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

A starting row cannot hold "tomorrow". Store a number of days, and count it from
today. Example [keep-in-touch](practice/keep-in-touch/main.tsx).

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

| In parentheses         | Cause, and what to do                                                                                                                                                |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `InvalidBinding`       | A part gets a handler, and the type in its `Verb` leaves out a field of the event. Name every field, also the optional ones: `Verb<{ day: number; note?: string }>`. |
| `InvalidBinding`       | A part has a `Verb` that names a row, `Verb<{ box: Box }>`, and no input with such a row. Give it `box: Box` or `boxes: Box[]` too.                                  |
| `InvalidBinding`       | A `cf-theme` with a `theme` stands inside a condition. Put the condition inside the `cf-theme`.                                                                      |
| `InvalidInputKind`     | A pattern with starting rows calls `once` or `agent`. Start with an empty list. Example 34.                                                                          |
| `UndeclaredQueryInput` | A request uses the answer of another request. Store the first answer with `once`, and build the second request from the stored value.                                |
| `InvalidEventBinding`  | A button for a reviewed press stands inside a condition. See [People and privacy](#people-and-privacy).                                                              |

### `declares starting rows, which only an entry pattern or the root of a new space can do`

Nothing can be imported from a file whose pattern has starting rows, not even a
type. The one exception is a pattern that is used only in `createSpace(Room)`.
Move the state, its rows and the handlers to a file without a pattern. Both
patterns can then use them. Examples 06 and 40.

## Handlers and events

### `call a bound handler in the event`

Also `write a string enum or tagged record union`, for `&&`. The arrow of an
event is one call of one handler. Put the condition into the handler, or around
the control. To choose between two handlers, put the condition outside of the
arrows.

```text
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
const add = handler<{ by: number }, State>(({ by }, s) => {
  s.count += by;
});
const empty = handler<void, State>((_, s) => {
  s.count = 0;
});
<button
  type="button"
  onClick={s.count < 3 ? () => add(s)({ by: 1 }) : empty(s)}
>
  Add
</button>
```

### `the event sends no value`

A `cf-input` and a `cf-textarea` have their own events. `oncf-input` runs while
somebody types, and `oncf-change` when they are done. A native `input` has
`onInput` and `onChange`. Example 16. `the event sends no target` has a related
cause: the value is in the event itself. Write `e.value`, and not
`e.target.value`.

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

```text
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

### Other messages about handlers

| Message                                         | What to write                                                                                                                                    |
| ----------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `throw an Error with a literal message`         | One fixed text in quotation marks. A text in backticks with a value and a constant are refused. Show the number on the page instead. Example 05. |
| `refused handler (fault: NAME)`                 | A computation failed, such as `BigInt("12a")`. Check the text first. A person reads "The pattern could not finish this action."                  |
| `use a record literal for the event`            | Write the fields in the call, `save(s)({ text: "Plain" })`, and not a constant that holds them.                                                  |
| `A function outside a handler cannot add a row` | Declare the function inside the handler, as an arrow function in a `const`.                                                                      |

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

### `A view or derived value cannot call a function that writes state`

The function may not write any state. This also comes if it changes a field of a
record that it made itself. Put a new record in its place.

```text
// Refused
if (last !== undefined) last.end = letter.length;

// Works
if (last !== undefined) marks[marks.length - 1] = { end: letter.length };
```

### `unknown field NAME`

If the name is right, the value is a union that the compiler has not narrowed.
It does not follow `||` between two cases of a union. Compare with the one case
that has the field.

```text
// Refused
if (typed.kind === "bad" || typed.cents === 0) return;
s.count = typed.cents;

// Works
if (typed.kind !== "price" || typed.cents === 0) return;
s.count = typed.cents;
```

### Other messages about functions

| Message                                              | Cause, and what to write                                                                                                                                                                                                            |
| ---------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `invalid scalar conversion`                          | `String(…)` and `Number(…)` take one kind of value. Decide about the absent one first: `cents === undefined ? "" : String(cents)`, or `Number(parts[0] ?? "")`.                                                                     |
| `Map and Set must stay in the function`              | A function cannot return a `Map`. Make it in the body of the pattern, or write a function that answers the question for one row. Example 23.                                                                                        |
| `Enum is not assignable to Number`, for `sizes[key]` | A field cannot be read by a name that a union holds. Use `key === "small" ? sizes.small : sizes.large`, or a `switch`.                                                                                                              |
| `cyclic import`                                      | Two files import from each other. An `import type` counts too, which `deno check` accepts. Put shared types into a file that imports nothing. A type with `typeof save`, for a reviewed press, belongs in the file of that handler. |
| `call a resolved helper`                             | The line computes something and does not use it. Store the result or return it.                                                                                                                                                     |
| `write Map<K,V> or Set<T> type arguments`            | Name the types, `new Map<string, number>(…)`.                                                                                                                                                                                       |
| `expected an array`, for a loop through a `Set`      | `for (const name of [...names])`                                                                                                                                                                                                    |
| `unsupported type NAME; write a concrete type`       | Import the type.                                                                                                                                                                                                                    |
| `` outside bundle `../NAME` ``                       | A file outside the directory of the pattern. Copy it beside the pattern, or name a directory around both with `--root DIR`.                                                                                                         |

## Dates

A handler reads `context.time`, in seconds, or `context.utcDay`. A view gets
`utcDay` as its second argument. Both are in UTC, so in the evening in America
the day is already tomorrow's. Example 09 has the function that turns `utcDay`
into a date. Example [medicines](practice/medicines/main.tsx) has the day where
the person lives.

| Message                                                 | What to write                                                                                                                                             |
| ------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `String is not assignable to PlainDate`                 | A date field sends a text: `if (value !== "") s.day = Temporal.PlainDate.from(value);`. The empty text is no date and would refuse the event. Example 09. |
| `` `===` cannot use two values of Temporal.PlainDate `` | `day.equals(other)`, or `Temporal.PlainDate.compare(day, other) < 0` for before. Example 11.                                                              |
| ``Temporal has no `Now` in a pattern``                  | `context.time` or `context.utcDay`                                                                                                                        |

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

### `unresolved value declaration` and `export the entry pattern as default`

A handler cannot call a pattern that has no name, as in
`export default pattern(…)`. Write `export const Label = pattern(…)` and import
it with `import { Label }`. Write one file for each pattern. A file with two
needs a default, `export default Label;`, and a test can then import only that
one. For the other, the test says `unknown pattern or test function`.
Example 26.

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

### `declare a request in the pattern body or in a map over stored rows`

A pattern can return a list with one request for each row,
`replies: s.talks.map((talk) => { … generateText(…) … })`. Then no constant that
is computed may stand above the `return`, not even one that the callback does
not use, such as `myRole()` or a filtered list. A bound handler may. If the page
needs such constants, send one request in the body, for a row that a handler has
chosen. Examples [reading-digest](practice/reading-digest/main.tsx) and
[interview-practice](practice/interview-practice/main.tsx).

```text
// Works
interface Talk { sent: string }
interface State { talks: Default<Talk[], []>; asked?: Talk }
const long = s.talks.filter((talk) => talk.sent.length > 80);
const reply = generateText({ prompt: s.asked?.sent });
<p>{long.length}: {reply.result ?? "No answer yet"}</p>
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

// Works
ada.sees(app.donuts, []),
ada.sees(app.donuts, (rows) => rows.every((row) => row.cents > 0)),
ada.sees(app.donuts, (rows) => rows.length === 0 || rows[0].name === "Plain"),
```

The same message comes for three more things that a test cannot do:

| In the test                                                    | What to do                                                                                                               |
| -------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `Card({ name: app.name })`, an export as an input              | Write the value: `Card({ name: "Plain" })`. An input that is an `InstanceRef` takes the instance, `Card({ shop: app })`. |
| `(rows) => rows[0].card.open`, a field of an instance in a row | Read the instance itself, `ada.sees(card.open, true)`, or export `s.rows.map((row) => row.card.open)`.                   |
| `(people) => people[0] === ada`, a person in an export         | Export the name, or compare the `length` of the list.                                                                    |

### `control not found`

The message lists the controls that the test sees. `button("…")` needs the whole
name, which is the `aria-label` if there is one. Other causes:

| Control                  | What the test needs                                                                                                                                 |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cf-checkbox`            | `role="checkbox"` and `onClick`. Without the role it is not found, and with `oncf-change` alone the message is `no activation binding`. Example 06. |
| a `form`                 | `role="form"` and `aria-label`, and then `control("form", "NAME")`. Example 11.                                                                     |
| `<button type="submit">` | `ada.presses(control("form", "NAME"))`. A press on the button runs only its `onClick`, and gives `no activation binding` without one.               |
| a control in a part      | Send the event to the handler that the page exports. `cf test` does not draw parts.                                                                 |

### Other messages in a test

| Message                                                    | Cause, and what to write                                                                                                                                                |
| ---------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `expected a control and an unambiguous instance`           | The test has two instances. Name the one that you mean, last in `button`, `field` or `control`: `button("Buy", shop)`.                                                  |
| `expected an exported test constant`, or `expected a call` | A test file holds only tests, and a test only people, patterns and its list of steps. Repeat a text in place of a constant or a helper.                                 |
| `apply a pattern and declare an owner`                     | Each test needs `const ada = t.owner("Ada");`, also if only others act.                                                                                                 |
| `declare principals and applied patterns with const`       | One `const` for each person and each pattern, and no `let`.                                                                                                             |
| `invalid test step or outcome`                             | `fills` takes no `.refused("handler")`. Export the handler, and send the event with `sends`.                                                                            |
| `refused handler`, where you expect `role`                 | The handler runs before the role is checked. If it throws for a reader, the class is `handler`. The numbers in `Handler([78, 111, …])` are the letters of your message. |
| `unexpected or ambiguous control`, from `lacks`            | A disabled button is still there. Write `ada.sees(button("More").disabled, true)`.                                                                                      |
| `` missing field `NAME` ``                                 | A row in a test needs every field, also one with a `Default`.                                                                                                           |
| `unsupported non-row handler effect`                       | The handler calls another instance, and `cf test` does not run that. Test the other instance with `sends`, and the call in a browser.                                   |
| `refused unavailable`, for a handler with `createSpace`    | `cf test` cannot create a space. Try it on a server.                                                                                                                    |

`deno check` reports `.refused` after `presses` as an error of the types.
`cf test` accepts it.

### A part that takes a `Verb`

A test cannot give a part its `Verb`, so it cannot press a button of this part.
An export, `buy: app.buy`, gives
`unsupported or ill-typed pure test expression`. Without it, the message is
`` missing field `buy` ``. A fixture that shows the part does not help, because
`cf test` does not draw parts. A list of parts in an export gives
`pass an input or a constant to a value library`.

So let the page export the handler, `buy: buy(s)`, and test it there with
`ada.sends(shop.buy, { by: 2 })`. Look at the button in a browser. If a test has
to press the button, keep the button in the page. A part without a `Verb` can
have a test of its own: `Card({ donuts: [{ name: "Plain" }] })` gives it rows,
and the test can press the buttons that run the handlers of the part.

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

### A mocked request stays without an answer

The result is still `undefined` after `wait`, and the test says `received null`.
The pattern sends a request, to a service or to a model, only after a step has
read something of it. Read the result or `pending` once before the `wait`. For a
model the name is `"model"`. Example 33.

```text
return [
  mock("weather", { ok: '{"degrees":21}' }),
  ada.sees(app.degrees, undefined),
  wait(1),
  ada.sees(app.degrees, 21),
];
```

## People and privacy

These messages name no place, except the last one. Most are refusals of the
server, which `cf test` repeats. The sources share these types:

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

### `projection refused: label` and `query refused: label`

The view shows a field or a list that this person may not read. For a list, put
a condition around it, as in `{s.team.includes(viewer) && …}`. For a single
value a condition is not enough, which only a server shows. See
[the table below](#accepted-by-the-compiler-and-wrong-in-the-browser).

It also comes for a person who joins a group of readers later, if a handler read
the private list before it added a row, as in
`if (s.gifts.length < 9) s.gifts.push({ … })`. The new row then gets only the
readers of that moment. Add the row without reading the list, and let the page
sort out entries that are there twice.

### `display refused: unavailable`

A row or a view reads a private value, and a `cf-` component in it has a
computed property, such as `aria-label`. What is computed beside a private value
counts as private too. Show the private value in a part of its own. Example 21.
`cf test` also accepts a native `<button>` there.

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

### `refused label`

The handler stores something that depends on a private value in a field with
more readers, here the public field `open` after it has read a note. One press
can send two events: `onClick` of the submit button, and `onSubmit` of its form.
A person reads "The label on this data does not allow this action."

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

### `refused evidence`

A `TrustedActionWrite` field is written without the press that it names, as by
`sends` in a test or by `cf call`. A test presses with `ada.reviews(…)`. Example
37.

### `refused invalid`

The event leaves out an optional field that is `Confidential`, as in
`text?: Confidential<string, Me>`. Make the field required, and send `""`.

### `(InvalidEventBinding)`

A button for a reviewed press stands inside a condition, and a part of its three
names stands on an element around the condition. Put all three on the button.
Example 37.

```text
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

`discloses` and the text of the button each compute the value. Compute it once
in a constant, `const words = price(s.cents);`, and use that constant in both:
`discloses={[words]}` and `Buy for {words}`. Example 37.

### `` a list with listWithSkip needs `AllowListingSkip<T>` ``

A private row refers to a row of another list. Store the text that you need in
the private row. Example 36.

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

## Accepted by the compiler, and wrong in the browser

`cf test` passes for these, except where the table says that it can show the
fault. The last column names the file in
`docs/history/plans/learning-examples/notes/` that describes the case. Each of
them was seen in a second run.

| What you see                                                                                             | Cause, and what to write                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | Notes                                 |
| -------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| "This page does not exist, or you cannot open it.", for everybody except the person who may read a field | The view shows a `Confidential` field of its own instance, also behind a condition. Put the value into an instance of its own, and show it in a part with `isUnavailable`. Example 24.                                                                                                                                                                                                                                                                                                                                                | `p8.md`                               |
| The same message in place of a `cf-progress` or another `cf-` component                                  | One of its properties, such as `value` or `aria-label`, comes from an instance in another space, even if this person may read it. Show the value as text or in a native element. Example 30 draws the bar with two `div`.                                                                                                                                                                                                                                                                                                             | `b28-30.md`                           |
| The same message in place of a form                                                                      | The form is a part that gets a list of the page and keeps a `PerSession` draft, and the browser draws the part. Keep the form in the page. Practice pattern [reading-digest](practice/reading-digest/main.tsx).                                                                                                                                                                                                                                                                                                                       | `p7.md`                               |
| A press on a button changes nothing, and no message appears                                              | A part binds a handler to its own state and gives it to a part inside it. Bind the handler in the page, and hand it through. Example 40.                                                                                                                                                                                                                                                                                                                                                                                              | `b40.md`                              |
| "This action does not accept what the page sent."                                                        | A part calls a handler of an instance that it got as an input. Call it in a handler of the page, and give that handler to the part.                                                                                                                                                                                                                                                                                                                                                                                                   | `b28-30.md`                           |
| The same message, and a text that somebody typed is not stored                                           | The handler reads a `PerSession<Confidential<…>>` field. The browser does not always send such a value with the press. Declare the field as `PerUser`. Practice pattern [choir](practice/choir/choir.ts).                                                                                                                                                                                                                                                                                                                             | `choir.md`                            |
| "What this action needs does not exist, or you cannot open it."                                          | The page shows a stored value and also a value computed from `present(…)`, such as its length. Show live entries only with `present(…).map(…)`. Example 25.                                                                                                                                                                                                                                                                                                                                                                           | `b23-25.md`                           |
| Two entries are stored as one, or an entry lacks its last letter                                         | Somebody typed quickly. A handler that stores and also empties the field joins entries, and a button that sends the text of the page loses letters. Let the handler read the stored `PerSession` fields, and empty them in a second handler on `onSubmit`, which changes only the tab and checks the same conditions, or the text is lost after a refusal. Keep the submit button on the page. Example 04, and [lent-things](practice/lent-things/main.tsx) for several fields. For one text, `cf-message-input` is enough, as in 06. | `f1.md`, `vp5.md`                     |
| The second press of a double click removes the next row, or presses another button                       | After the first press, something else is under the pointer. Show "Remove" only for a selected row (18), take such buttons away after one press (15), or give opposite buttons places of their own (04). A page that gets shorter moves other buttons under the pointer too, so put "Done" above the fields that it closes.                                                                                                                                                                                                            | `f3.md`, `f4.md`, `keep-in-touch.md`  |
| A `cf-button` with `type="submit"` does nothing in a `form`                                              | The component does not know the native form. Use `<button type="submit">`, or give the `cf-button` an `onClick`. Examples 11 and 04. A test that presses the button shows it.                                                                                                                                                                                                                                                                                                                                                         | `b02-04.md`                           |
| A `select` is empty, although its value is set                                                           | Its options come from a `map`. Write out the options. Example 19.                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | `b19-20.md`                           |
| A field shows a value that is not stored                                                                 | The handler refused it with `throw`, and the field keeps what somebody typed. Show the stored value beside the field.                                                                                                                                                                                                                                                                                                                                                                                                                 | `p2.md`                               |
| A screen reader says an old name of a button, or none                                                    | The text of a `cf-button` is computed. Set `aria-label` to the same text. Example 15.                                                                                                                                                                                                                                                                                                                                                                                                                                                 | `b11-13.md`, `b14-15.md`, `b38-39.md` |
| The error `Decode` from `fetchJson`, for an answer that looks right                                      | The service sends a field that your type does not declare. Use `fetchText` and `JSON.parse`, which leave it out. Example 31. A test with a mocked answer shows it.                                                                                                                                                                                                                                                                                                                                                                    | `b31-33.md`                           |
| `data-pending-text` shows nothing while the server works                                                 | The button is inside a `cf-theme`. Do not rely on it there.                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | `b23-25.md`                           |
| The text in `cf-code-editor` cannot be read in dark mode                                                 | The editor is white and takes the color of its text from the page. Put it into a `cf-theme` with `colorScheme: "light"`, and set the color there. Example 17.                                                                                                                                                                                                                                                                                                                                                                         | `b16-18.md`                           |
| The console warns about "Pattern rendering issues"                                                       | The `d` of a `path` is an empty text. Use `M0 0` for a path that draws nothing.                                                                                                                                                                                                                                                                                                                                                                                                                                                       | `p1.md`                               |
| A text that is not sent yet is stored with another row                                                   | One field serves the row that is chosen, and stays when somebody chooses another row or removes this one. Give each row a field of its own: `s.rows.filter((one) => one === row).map((one) => <field/>)`. `[row.id].map(…)` does not help, and a stored draft needs this too. Example 10.                                                                                                                                                                                                                                             | `keep-in-touch.md`                    |
| A stored draft is saved with another row, or is gone after "Next"                                        | The `PerSession` draft does not know its row. Store the row beside it, and use the draft only for that row (38, 39). If somebody else can change the row that the page shows, also give each row a field of its own that sends its row, as in the line above. Otherwise the next key stores the whole text with the new row. Practice pattern [quiz-night](practice/quiz-night/main.tsx). A test shows only the first part.                                                                                                           | `keep-in-touch.md`                    |
| What somebody types is replaced while they type                                                          | `value` is the stored text, and another person has changed it. Copy the text into a `PerSession` field when the form opens. Practice pattern [house-rules](practice/house-rules/main.tsx).                                                                                                                                                                                                                                                                                                                                            | `keep-in-touch.md`                    |
| A date field stores another day than somebody typed, or begins the year again                            | `value` is the stored day, and the page writes it back in the middle of the typing. Copy the day into a `PerSession` field with the press that opens the date field, and show the copy. In the handler, leave out the empty text and years before 1000, such as 0202. Practice pattern [lent-things](practice/lent-things/main.tsx).                                                                                                                                                                                                  | `job-hunt.md`                         |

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
