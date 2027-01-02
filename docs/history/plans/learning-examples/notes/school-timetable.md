---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from writing the practice pattern school-timetable

### `InvalidBinding` for a `Verb` whose event leaves out an optional field

Kind: gap in the message and in the documentation. Severity: costs time. Checked: 3 of 3
small sources with `cf test`, and in the page itself.

```tsx
const open = handler<{ day: number; more?: string }, State>(({ day }, s) => {
  s.day = day;
});
const Card = pattern((p: PatternState<{ open: Verb<{ day: number }> }>) => ({
  [UI]: <button type="button" onClick={() => p.open({ day: 1 })}>Open</button>,
}));
// in the page
<Card open={open(s)} />;
```

`cf test` says
`The compiler produced a plan that it cannot check for entry#default (InvalidBinding)`, at
the place of the whole pattern of the page. TypeScript accepts the source. It compiles with
`open: Verb<{ day: number; more?: string }>`, so the type has to name every field of the
event, also the optional ones. REFUSALS.md has one cause for this message, a `cf-theme`
with a `theme` in a condition. In a page with a part that has fifteen inputs, nothing says
which part or which input is wrong. I found it by leaving out one input at a time.

### `InvalidBinding` for a `Verb` with a row, in a part that gets no such row

Kind: gap. Severity: costs time. Checked: 1 small source with `cf test`, and in the page
with three handlers.

```tsx
const sell = handler<{ box: Box }, State>(({ box }, s) => s.boxes.remove(box));
const Card = pattern((p: PatternState<{ sell: Verb<{ box: Box }> }>) => ({
  [UI]: <b>Box</b>,
}));
// in the page
<Card sell={sell(s)} />;
```

The message is the same. The source compiles if the part also has an input `box: Box`,
`box?: Box` or `boxes: Box[]`. So a part that only hands such a `Verb` on to another part
needs the row or the list too. I did not look for the cause in the compiler.

### `ambiguous row provider: things and things hold rows of the same type`

Kind: open question. Seen in the page with every one of about 25 variants, and not in the
five small sources that I tried. A part `Things` stood in two other parts, `Editor` and
`Settings`. With the first fault above in the page, and with one of the two parts taken out,
the message named `things.tsx` and not the fault. It advises an `interface` of its own for
one of the two lists, but there was only one list. Neither REFUSALS.md nor
docs/common has this message.

### A search through the days of a year reaches `value-bytes`

Kind: limit of a page. Checked: one page on a server, before and after.

The page looked for the next day with school, up to 100 days ahead, and filtered a list of
100 changes for each lesson of each day, three times for each view. With 100 days without
school the server refused the page with `value-bytes` (33554432). It opens since one loop
puts the free days into a `Set` first, and the search runs once. `cf test` passes for both
forms with a vacation of 30 days, so no test shows the difference.
