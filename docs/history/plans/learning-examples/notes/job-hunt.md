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
run with real keys in Chrome on a busy computer, in every pattern with such a field.

While somebody types, a date field sends an event for each part of the date. It
sends `""` while the day or the month reads 0, and the years 0002, 0020 and 0202
before 2027. If the handler ignores such an event, the field shows something else
than the value that the page has for it. The page then writes its value back into
the field, often one or two keys late. What was typed of the year or of the day is
lost, and the next key begins it again: the year ends as 0027, or "01" becomes 12.
The month and the day are stored, with the old year. A value that only the tab has
comes back in the same way.

The smallest form that fails:

```text
const setDay = handler<{ value: string }, State>(({ value }, s) => {
  if (value === "" || value < "1000") return;
  s.day = value;
});
<input type="date" value={s.day} onChange={setDay(s)} />
```

The form that works. A press opens the field and keeps the day for it, and `value`
then stays the same while somebody types:

```text
shownDay: PerSession<Default<string, "">>;

const open = handler<void, State>((_, s) => {
  s.isOpen = true;
  s.shownDay = s.day;
});
<button type="button" onClick={open(s)}>Change</button>
{s.isOpen && <input type="date" value={s.shownDay} onChange={setDay(s)} />}
```

Every other press that changes the day has to close the field or to set `shownDay`.
Otherwise the field goes on showing what was typed.

Forms that do not work:

- Storing `""` too. The page writes the empty text back and empties the field. Next
  vaccination in our-cat lost 18 of 30 dates so, when a date was there before.
- Keeping only the early years in the tab, and ignoring `""`: 8 of 84 wrong.
- Keeping the first day in the handler that stores (`if (s.shownDay === undefined)
  s.shownDay = s.day`). The right day is stored, but in the first edit after the
  page opens, the field can end with a day from the middle of the typing: 6 of 24
  in lent-things. It has to be kept before the first key. `onFocus` would be the
  place, and the compiler refuses it on an `input`.

For a form with a button that saves, a shorter form is nearly as good: the tab
keeps everything except `""`, also the early years, and the button refuses such a
year. The day can still be wrong, but the field shows exactly what the tab
has, and the button refuses it: 6 of 384 dates in the patterns below, and 0 of 84
in a small pattern.

In the table, each field got dates with 60, 120 and 200 ms between the keys, half of
them with the page slowed four times. Job-hunt was measured earlier, with other
numbers, and 24 dates of lent-things right after the page opened. Most dates change
the year. "Wrong" is a wrong
stored day, or a lost one. "Differs" is a field that shows something else than what
is stored. All fields had a day before. With an empty field, 4 of 4 were right in
11, 20 (both), moon-calendar, our-cat (next vaccination) and choir.

| Pattern | Field | Wrong before | Differs before | Wrong after | Differs after |
| --- | --- | --- | --- | --- | --- |
| 09 | Last watered | 1 of 30 | 3 | 0 of 30 | 0 |
| 17 | Day of the page | 4 of 30 | 4 | 1 of 30, refused | 0 |
| car-care | Last done on | 5 of 30 | 4 | 0 of 60 | 0 |
| job-hunt | Applied, due | 10 of 48 | not counted | 0 of 64 | 0 |
| keep-in-touch | Day of the last call | 0 of 30 | 0 | 0 of 30 | 0 |
| lent-things | Day when it left | 3 of 30 | 5 | 0 of 54 | 0 |
| meter-readings | Read on | 8 of 30 | 9 | 2 of 30, refused | 0 |
| meter-readings | A bill began on | 3 of 30 | 4 | 0 of 30 | 0 |
| our-cat | Next vaccination | 18 of 30 | 0 | 0 of 30 | 0 |
| our-cat | Day of the weight | 1 of 30, refused | 0 | not changed | |
| our-cat | Day of the visit | 0 of 30 | 0 | not changed | |
| 11 | Day of birth | 0 of 30 | 0 | not changed | |
| 12 | Morning | 1 of 30, refused | 0 | not changed | |
| 12 | Asleep at, awake at (time) | 0 of 60 | 0 | not changed | |
| 20 | Departs, arrives (date and time) | 0 of 60 | 0 | not changed | |
| choir | Day, and time | 0 of 60 | 0 | not changed | |
| job-hunt | Time of the interview | 0 of 30 | 0 | not changed | |
| moon-calendar | Day of the night | 0 of 30 | 0 | not changed | |
| savings-goal | Day | 1 of 30, refused | 0 | not changed | |
| school-timetable | Lesson 1 begins, ends (time) | 0 of 60 | 0 | not changed | |

"Refused" is a year such as 0027, which the field shows and which the button does
not save. keep-in-touch had the form that fails, so it was changed although no date
went wrong. A time has no year, and no time went wrong in any form.

If a list is sorted by the date, its row moves while somebody types. In job-hunt, a
row that moved behind the last one that the page shows went away in the middle of
the date, three times of three. So the tab keeps the place of the open row too. In
car-care the row moved in 25 of 30 dates. It stayed on the page, and every day was
right.
