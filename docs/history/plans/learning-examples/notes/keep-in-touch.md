---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from keep-in-touch

### One more value in a union refuses the update of a field of the tab

Kind: surprise. Severity: costs time. Checked: twice with `cf save`, in the
pattern and in the source below.

```text
type Panel = "closed" | "open";
interface State { panel: PerSession<Default<Panel, "closed">> }
```

After `"gone"` is added to `Panel`, `cf save --update-lock` answers "Incompatible
upgrade. The installed source is unchanged." with
`IncompatibleTypeWithoutMigration(Field(RelationId(…), FieldId(…)))`. Another
change of the same file is accepted. The field lasts only as long as the tab, has
a default, and every stored value is still one of the union. The message gives
two numbers and not the name of the field, and its place is always 1:1. I did not
look for the cause in the source, and did not try a migration. `cf test` does not
show the refusal, because it knows no earlier version.

### A page that gets shorter puts another button under a double click

Kind: surprise. Severity: wrong data. Checked: in a browser at 320 and 390 px,
with two presses 90 and 250 ms apart.

On a phone, the fields of a row stood at the end of the page, with "Done" below
them. The first press closes the fields, and the page becomes shorter than the
place to which the person has scrolled. The browser then moves the content down,
and the second press hit "We talked", a button that had been far above (2 of 2 at
390 px). It stored a call that never happened. "Yes, remove" at the same
place pressed "We talked" on the card of the next friend (3 of 4 on the two phone
widths). At 1280 px, where the page did not scroll, neither happened.

This is another way into finding 4, "The second press of a double click reaches
another control". There, a list moves up. Here, the whole page moves down, so a
control can be hit that is nowhere near.

What helped:

- "Done" stands above what it closes. Then the second press hits something
  that is higher on the page, here the drawing.
- After a removal, the page shows no card until somebody presses a friend.

No test shows this, because `cf test` has no places on a page.

### An example with a day gets old

Kind: documentation gap. Severity: small.

A starting row cannot hold "twelve days ago". `lent-things` and `car-care` write
fixed days, so a year later everything in them is late. 12 and 13 draw an example
that nobody can press. What works: a number in the starting row (`ago: 12`), and a
function that takes it off today as long as the row has no day of its own. The
first press then stores a real day. The examples stay the same whenever somebody
opens a new page, and all buttons work on them.
