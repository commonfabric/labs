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

The fix is to send the new value: `tick({ item, done: !item.done })`. The
authoring guide says that a press sends the values the page showed, and that a
counter should add to the stored value. It does not say what that means for a
checkbox, and its neighbors teach the flip by example.
