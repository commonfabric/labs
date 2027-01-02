---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from family-tree and word-of-the-day (practice, level 4)

### `includes` on an array costs about 100 steps for each element, and `has` on a `Set` almost nothing

Kind: documentation, surprise. Severity: costs time. Checked: run.

`family-tree` offers everybody who can have a role, as
`people.filter((one) => !not.includes(one.id))`, where `not` is an array of
numbers that a function made. Its page failed with `query refused: Limit`
between 50 and 60 people. The largest number of calls in one event, before it
stops with `Limit`:

```text
length of the list      list.includes(-1)    set.has(-1)
                 10                   879         14,843
                100                    98         14,062
                400                    23         13,281
```

The `Set` is filled in the same event. Its numbers are close to what an empty loop
allows. JavaScript programmers expect `includes` on 100 numbers to cost nothing.
With a `Map`, a `Set` and a loop in the body of the pattern that fills the `Set`,
the page works with 250 people. These are limits of `cf test`. A server gives a view 16
times as much fuel (`size-21-40.md`). "Work with local arrays and records" in
`compiled.md` should have this table, next to the one that `b19-20.md` asks for.

Confirmed by a second run. With 100 numbers, 90 calls of `includes`
passed and 110 did not, and 13,500 calls of `has` passed and 16,000 did not.

### `Math` has no `sin`, `cos` or `PI`, and the message does not say what to do

Kind: documentation. Severity: costs time. Checked: run.

A drawing in a circle, such as a dial or a fan of ancestors, starts with
`Math.sin`. The compiler says `unsupported member PI for Binding` and then
`unsupported member sin for Binding`. LANG's table of the standard library
excludes these functions, because their last digit can differ. `compiled.md` has
neither the limit nor a way around it. What works without any trigonometry: lay a
shape out above the middle and turn it, with `transform="rotate(54 180 180)"` in a
drawing and with `transform-origin` and `rotate(54deg)` on an element.
`transform-origin` takes more than 100%, so a name can turn around a point far
below it. `fan.ts` shows both. "Vector graphics" is the place for this.

Confirmed by a second run.

### `work budget exhausted` at 1:1

Kind: documentation, and a message. Severity: costs time. Checked: run, not reduced.

```text
main.tsx:1:1 work budget exhausted
```

The view of `family-tree` mapped `[2, 3, …, 15]` to a condition with two different
buttons, each with its own handler, and read an array of rows at a computed place
in about ten expressions. A fixed list seems to be written out once for each
element. The view compiled with one button and one handler, and with the
computations in functions. A smaller source with two such buttons for 14 elements
compiled, so the rest of the view counts too. The message names neither the limit
nor the expression that used most of it, and no document explains it.

### Small limits of functions that work on local data

Kind: documentation. Severity: small. Checked: run.

- A callback of `map` cannot leave with `if (…) return …;` before its end: "use a
  conditional expression or a final callback return".
- A function cannot return a `Map` or a `Set`: "Map and Set must stay in the
  function". It can take one as a parameter, but not as a `ReadonlyMap`.
- `new Map(people.map((one) => [one.id, one]))` gives "write a string enum or tagged
  record union". With `new Map<number, Person>(…)` it compiles. So does a loop with
  `set`.
- `if (child?.parentA === id) child.parentA = 0` gave "field is not writable" in
  this pattern. A second run could not repeat it: four small handlers with this line
  compiled, for a row from `find`, in a loop and from the event.

The first three are confirmed by a second run.
