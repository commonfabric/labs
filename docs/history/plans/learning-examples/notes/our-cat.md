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
