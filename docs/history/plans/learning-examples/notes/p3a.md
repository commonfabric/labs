---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from savings-goal and moon-calendar

### Typing a day such as 05 into a date field empties the whole field

Kind: surprise, and documentation. Severity: costs time. Checked: run.

```text
const chooseDay = handler<{ value: string }, State>((e, s) => { s.day = e.value; });
…
const day = s.day ?? dateOf(utcDay).toString();
<input type="date" value={day} onInput={chooseDay(s)} />
```

The field shows 01/02/2027, and a person types 10012026 for October 1, 2026.
After the first 0 of the day there is no valid date, so the browser sends the
value `""`. The handler stores it, the page writes it back into the field, and
the month and the year are gone too:

```text
typed 1, 0     month 10, day 2, year 2027
typed 0        month 0,  day 0, year 0
typed 1…2026   month 0,  day 12, year 26
```

The speed does not matter. With `if (e.value !== "") s.day = e.value;` typing
works. Then a field that somebody clears with the date picker looks empty while
the last day is still stored. This adds to "A date field sends dates with years
such as 0202 while a person types" in `b08-10.md`. 12 has the same fault in "Morning
of"; I typed into it and did not change it. A test cannot show it, because
`fills` sends one complete text.

### A drawing cannot have a dashed line

Kind: missing feature. Severity: small. Checked: run.

`<path d="M0 0H9" stroke="currentColor" stroke-dasharray="2 8" />` gives
`invalid attribute stroke-dasharray`, although `dom.d.ts` declares it. "Vector
graphics" in `compiled.md` has no list of the attributes. savings-goal draws a
forecast as dots: a path of lines with the length 0, such as `M5 5h0`, and
`stroke-linecap="round"`.

Confirmed by a second run.

### Two kinds of a union cannot be tested with `||` to read a field of both

Kind: missing feature. Severity: small. Checked: run.

```text
type Forecast = { kind: "reached"; day: number } | { kind: "expected"; day: number } | { kind: "too early" };
{(result.kind === "expected" || result.kind === "reached") && <p>{result.day}</p>}
```

```text
main.tsx:236:35 unknown field day
```

TypeScript accepts it. One test for each kind works, as in
`a === "x" ? r.day : a === "y" ? r.day : undefined`.

### A list whose rows may lack a reference gets a message about unions

Kind: documentation. Severity: small. Checked: run.

Example rows and stored rows were to share one list:

```text
const shown = isExample
  ? example.map(({ cents }) => ({ payment: undefined, cents }))
  : s.payments.map((payment) => ({ payment, cents: payment.cents }));
```

```text
main.tsx:193:17 write a string enum or tagged record union
```

The message does not say that the two sides have different types, or that
`undefined` and a row cannot meet in one field. savings-goal shows the example
in the chart and in a sentence, and lists only stored rows.

### Helpers take plain records only if their type is a `type`

Kind: documentation. Severity: costs time. Checked: run.

A module had `interface Step { day: number; cents: number }` and a function
`forecast(steps: Step[], …)`. A call with
`s.payments.map((p) => ({ day: …, cents: p.cents }))` was refused with
`Array is not assignable to Array`, and a record for an
`interface Frame` with `Record is not assignable to Row`. With `type` in place of
`interface` both compile. This is the rule of "A record in the state must have a
`type` and not an `interface`" in `b11-13.md`, for the arguments of functions.

More exactly, from another run: an `interface` also takes a record literal or a
`map` that is written inside the call. It refuses the same value from a `const`.

### A computed list in the body costs a view far more than the same work in its rows

Kind: surprise, documentation. Severity: costs time. Checked: run.

This adds numbers to "A time in a zone is expensive, and a derived list is
calculated again" in `b19-20.md`. moon-calendar computes about 10,000 units of
work for each night that it lists. With this form, 20 nights had room to spare
and 40 gave `projection refused: Limit`:

```text
const nights = s.nights.map((night) => describe(night, today)).toSorted((a, b) => a.day - b.day);
… {nights.map((row) => <p>{row.name} {row.moon}</p>)}
```

With this one, 90 nights left as much room as 20:

```text
const nights = s.nights.toSorted((a, b) => a.date < b.date ? -1 : a.date > b.date ? 1 : 0);
… {nights.map((night) => { const row = describe(night, today); return <p>{row.name} {row.moon}</p>; })}
```

The same happened with a fixed list of twelve months whose rows held computed
texts: eight months worked, and nine did not, although one month took only 50,000
of the 1,048,576 units. I did not find out which step repeats the work. These are limits of `cf test`,
and a server gives a view 16 times as much fuel (`size-21-40.md`). The guide
should say: sort by stored fields, and compute in the row. The
message names neither the limit nor the expression.

Costs, measured in a loop in a handler: 400 for a function with five
multiplications, a `Math.round` and a `Math.abs`, 440 for a template text with
four numbers, 3,500 for a sum of eight such functions.
