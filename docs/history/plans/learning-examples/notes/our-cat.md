---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from writing the practice pattern our-cat

### A function cannot return a `Map`

Kind: gap in the documentation. Severity: small. Checked: run once, and read.

```text
function latest(visits: readonly Visit[]): Map<string, Visit> {
  const found = new Map<string, Visit>();
  for (const visit of visits) found.set(visit.vaccine, visit);
  return found;
}
```

The message is `Map and Set must stay in the function`, from
`runtime/core/compiler/src/types/bodies.rs:591`. `REFUSALS.md` does not have it.
23 makes its maps in the body of the pattern, which works. A function that answers
the question for one row works too, as `isDue` in `our-cat/vet.ts` does.

### A test without an owner

Kind: gap in the documentation. Severity: small. Checked: run once.

A test that declares only `t.writer("Ben")` is refused with `apply a pattern and
declare an owner`. The message is clear. `REFUSALS.md` does not have it.

### A "Remove" button that opens beside "More"

Kind: a form that works, for the example that 36 gives. Checked: run in Chrome, two
presses 90 and 300 ms apart.

In 36 a `<details>` with "More" holds the button "Remove" below its summary. The
rows here are one line high. After a removal, the row below the next one moved its
"More" under the pointer, and the second press of a double click opened it. The
next double click on a "Remove" then removed two rows, because the row that moved
up was open too.

With `display:flex;flex-direction:row-reverse` on the `<details>`, the button opens
to the left of "More", and the row keeps almost the same height. After a removal,
the text of the next row is under the pointer. Two rows that a person has both
opened are still removed by one double click on the first.

### Only one row at a time shows "Remove"

Kind: a form that works, found by a second tester. Checked: run in Chrome in all five
lists of the page, two presses 40 to 300 ms apart.

Two rows that were both opened with "More" went with one double click. Now the page
keeps the chosen row of each list in a `PerSession` field, as 18 does, and only that row
has the button. `cf test` can show this, unlike a `<details>` that is open. These
shorter forms do not work:

- `<details name="more">`, with which a browser keeps one open at a time, is refused with
  `invalid attribute name`. `key` is refused too.
- One `PerSession` field for rows of several types is refused with `give each record a
  distinct literal tag`.
- A part that keeps the field itself (`opened: PerSession<Line | undefined>` in its input,
  which the page does not pass) passes `cf test`. In the browser, after an upgrade of an
  installed page, "This page does not exist, or you cannot open it." stood in its place for
  one writer, and the server wrote `Execution refused phase=part step=mount … error=Missing`.
  The owner and another writer still saw the part. `REFUSALS.md` has this message for a part
  with a draft. I did not try it in a new space.

With presses 40 and 120 ms apart, the second one can still name the row that is just going.
It removes nothing, and the page says "What this action needs does not exist, or you cannot
open it."
