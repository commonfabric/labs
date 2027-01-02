---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from writing the practice pattern job-hunt

### A list that a condition chooses can be mapped, and not cut

Kind: gap in the documentation. Severity: costs time. Checked: run.

```text
const rows = s.open ? cheap : dear;
{rows.slice(0, 2).map((donut) => <p>{donut.name}</p>)}
```

This gives `expected a list pipeline`. `rows.map(…)` without the `slice` works.
So does a cut before the choice:

```text
const rows = s.open ? cheap.slice(0, 2) : dear.slice(0, 2);
{rows.map((donut) => <p>{donut.name}</p>)}
```

REFUSALS.md explains this message only for a list in a field.

### A field cannot be read by a name that a union holds

Kind: gap in the documentation. Severity: small. Checked: run.

```text
type Size = { small: number; large: number };
function get(size: Size, key: "small" | "large"): number {
  return size[key];
}
```

The message is `Enum is not assignable to Number`. TypeScript accepts the source.
A `switch` over the key works. REFUSALS.md does not have the message.

### Starting rows with days that do not get old

Kind: idea for the material. Checked: in a test that waits for a year, and in a
browser.

A starting row can hold only fixed values, so "interview tomorrow" is over on the
next day. In job-hunt, a day is a number. For a row with `example: true`, today
is always day 100, and a row says day 101 for tomorrow. The same functions then
serve examples and real rows, and the buttons work on the examples too. 12 and 13
draw a separate example instead.

### A date field lost digits while its row moved in the list

Kind: bug, probably finding 15. Checked: seen once, and not in 52 further tries.

The list is sorted by the date, and the field is in the row. After `01042027` was
typed over 01/15/2027, 80 ms between keys, the row moved and the field showed the
year 0027. The stored day was January 4, 2027, which was right.
