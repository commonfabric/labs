---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from the practice patterns potluck and tool-library

### `cf test` presses a button that is disabled

Kind: bug. Severity: costs time. Checked: run.

```text
<button type="button" disabled={s.n > 0} onClick={add(s)}>More</button>
…
return [ada.presses(button("More")), ada.presses(button("More")), ada.sees(p.n, 2)];
```

This test passes. In a browser the second press is not possible. In the same
way, `ada.lacks(button("More"))` fails for the disabled button with "unexpected or
ambiguous control; received [button "More"]", and the message does not say that it
is disabled. So a test can prove that somebody can do what no page lets them do.
`pattern-tests.md` says "Pressing an enabled paired control", and nothing about a
disabled one. In `potluck` a plate that is taken is a disabled button with another
name, and the test uses the name.

Confirmed by a second run.

### A starting row cannot have an optional `Principal`, and an optional date works

Kind: documentation. Severity: costs time. Checked: run.

```text
interface Tool { name: string; owner?: Principal }
interface State { tools: Default<Tool[], [{ name: "Spade" }]> }
```

```text
starting rows require a per-space collection of plain scalar fields without policies
```

No starting row gives an owner. With `owner?: Temporal.PlainDate` the same source
compiles, as in 09. The message names neither the field nor its type. So "this
row may later belong to somebody" needs a second list, with one row for each
owner. `tool-library` has `owners` for that, as 23 has `payments`.

Confirmed by a second run.

### The page went blank once with "Row client delivery backlog exceeded"

Kind: bug. Severity: blocks until a reload. Checked: seen once, not reproduced.

In `potluck` the host added a dish with a `cf-message-input` and a second later
pressed a button that removes another one. Both changes were stored. The page then
showed only this message. Eight more runs of the same two steps, after a reload
and with other people's rows on the page, worked. The Mac had a load of about 70.
`v19-20.md` has the same message after 2,000 events at once. Here two events were
enough, so the limit of 256 deliveries in `row-client-host.ts` was probably
reached because the worker of the page was late (read only).

It did not come back in the check of these two patterns, with three people and about
forty presses, some of them two or three at once.
