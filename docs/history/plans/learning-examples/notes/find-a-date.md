---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from writing the practice pattern find-a-date

### A part that gets a list keeps the page from showing a press at once

Kind: gap, also in the documentation. Severity: a press shows only after the answer of
the server. Checked: in Chrome, with the local server stopped by `kill -STOP` for 0.4
seconds after the press, once for each form.

This page shows the press while the server is stopped:

```tsx
interface Answer { day: number; by: Principal; can: string }
interface State { answers: Default<Answer[], []> }
const answer = handler<{ day: number; can: string }, State>(
  ({ day, can }, s, { issuer }) => {
    const mine = s.answers.find((a) => a.day === day && a.by === issuer);
    if (mine === undefined) s.answers.push({ day, by: issuer, can });
    else mine.can = can;
  },
);
export default pattern((s: PatternState<State>, { viewer }) => {
  const mine = s.answers.filter((a) => a.by === viewer);
  return {
    [UI]: (
      <div>
        {["yes", "no"].map((can) => (
          <button
            type="button"
            aria-label={can}
            aria-pressed={mine.find((a) => a.day === 1)?.can === can}
            onClick={() => answer(s)({ day: 1, can })}
          >
            {can}
          </button>
        ))}
      </div>
    ),
  };
});
```

| Change to the page                                                     | Shows the press before the answer |
| ---------------------------------------------------------------------- | --------------------------------- |
| none                                                                   | yes                               |
| the handler also compares with `utcDay`                                | yes                               |
| a part beside the buttons gets `answers={s.answers}` and counts them   | no                                |
| a part gets only the principals, `s.answers.filter(…).map((a) => a.by)` | no                                |
| no part, and the page shows the names of `s.people` with `nameOf`      | no                                |

The pages that `join.tsx` and `people.ts` are made for need one of the last three forms.
`cf save` gives no `CLIENT-50` notice for these buttons. The cause was not looked for.
On a local server the answer takes 50 to 80 ms, so this matters only for a distant one.

### The first entry moves the control that made it

Kind: trap in the design of a page. Severity: a second quick press can hit another
control. Checked: with two presses 60 ms apart, once.

The page was narrow while it had no evening, and wide with a list beside the calendar.
The first press on a day added the list, the calendar became narrower, and no button was
under the pointer any more. The same happens with a result that appears above the
control. `cf test` has no places and cannot show it. What works: show the example for an
empty page in the place that the list takes later, and put nothing above a control that
appears or grows with a press on it.

### `a style cannot hold the declaration` for a property that is allowed

Kind: documentation. `font-variant-numeric:lining-nums` is refused. REFUSALS.md has the
property in its list. It takes only `normal`, `tabular-nums` and `proportional-nums`
(`runtime/core/verify/src/css.rs`).

### What a test says about a reader and a disabled button

Kind: documentation. Two expectations were wrong in the first run of the tests:

- `reader.sends(…)` gives `refused("handler")` and not `refused("role")`, if the handler
  refuses the event for a reason of its own first.
- `lacks(button("No"))` fails for a disabled button. Write
  `sees(button("No").disabled, true)`.
