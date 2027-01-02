---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from the coordination

### Existing patterns flip shared values in handlers

Kind: bug in patterns. Severity: costs time. Checked: read only for the patterns
named here; run with two browsers in an early version of `06-grocery-list`, which
had the same handler.

A handler that does `item.done = !item.done` depends on what the row holds when
the server runs it, not on what the person saw. When two people tick the same
row at once, the second press takes the tick away again. These do it on values
that look shared:

- `patterns/apps/project-list/main.tsx`, `toggle` by number and by row
- `patterns/apps/habit-tracker/main.tsx`, `completed`
- `patterns/product/primitives/check-list/main.tsx`, `done`
- `patterns/examples/counter/list.tsx`, `starred`
- `patterns/system/fabrichat/note.tsx` and `pieces.tsx`, `pinned`
- `patterns/showcase/line-4-is-bruno/handlers.ts`, `ended` and `taken`

The fix has two parts. The press sends the new value, `tick({ item, done:
!item.done })`, and the handler stores what it was sent, `item.done = done`. In
06 the field is called `got`. The authoring guide says that a press sends the
values the page showed, and that a counter should add to the stored value. It
does not say what that means for a checkbox, and its neighbors teach the flip
by example.

### Writing a date field's value back loses what a person types

Kind: bug, or documentation. Severity: blocks. Checked: run with real key events.

With `value={s.day}` and `onInput` storing each value, typing `10052026` over a
filled date field leaves it empty, at 20 ms and at 250 ms between keys. The browser
sends `""` while the day reads `0`, and the page writes that back. 11, 12, 17 and 20
had this fault, and no test could show it, because `fills` sends one complete text.
They now ignore `""`. Sending the value back as `undefined` instead of `""` worked
when typing slowly and not when typing fast. A time field was not affected.

With that, a field that somebody clears looks empty while the last day is still
stored. The renderer could leave a date field alone while it has the focus and is
incomplete (`validity.badInput`), and the guide should show the form that works.
