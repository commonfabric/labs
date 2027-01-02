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

### A date field can store a wrong day, and how a pattern prevents it

Kind: bug, more about finding 15, and a form that works. Severity: medium. Checked:
run with real keys in Chrome on a busy computer.

A date field sends an event for each part of the date, and each of them is a good
day. If the handler stores them and the field shows the stored day, two things go
wrong:

- The page writes the day back while the person types the year. The field begins
  the year again and ends as 0027, which the handler ignores. The month and the day
  are new, and the year is the old one. With a change of the year, 6 of 38 dates
  were stored wrong, and 4 of 10 in a second run at 80 ms between keys. With the
  same year, the stored day was right and the field showed 0027.
- If the list is sorted by this date, the row moves, and the field takes the next
  digit for the day. `01032027` was stored as January 31 once. A row that moved
  behind the last one that the page shows went away in the middle of the date, three
  times of three.

`meter-readings.md` found no way to prevent the first one in a pattern. This one
works: when the row is opened, a value of the tab keeps its days and its place. The
fields and the sorting use these until the row is closed.

```text
before: PerSession<Before | undefined>;   // set by the handler that opens the row
<input type="date" value={dayText(one, s.before, "due", today)} onChange={…} />
```

The page then writes nothing into the field while somebody types. 64 of 64 dates
were right, 16 of them with the page slowed four times. A day that the handler
refuses stays in the field beside the message, and is gone when the row is opened
again.
