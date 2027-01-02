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
