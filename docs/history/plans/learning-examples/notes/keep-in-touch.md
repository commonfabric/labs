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

### A text that is not sent yet goes to another row

Kind: surprise. Severity: wrong data. Checked: in a browser, once before the
repair and once after it.

```text
{friend !== undefined && <cf-message-input oncf-send={(e) => addLine(s)({ friend, line: e.message })} />}
```

The card shows one friend at a time. I typed a line for Emil, did not save it,
and pressed Mara. The card showed Mara, and the field still held the line for
Emil. "Save" stored it with Mara. The same happened with a name: while one person
typed a new name for Mara, another person removed Mara. The card then showed the
next friend, and the typed name was still in the field.

The element stays the same when another row is shown, and it keeps what a person
has typed. What helped: a list with one member, which gives each row an element
of its own.

```text
{board.filter((row) => row.friend === friend).map(({ friend }) => <section>…</section>)}
```

The line that was not saved is gone then. `cf test` has no step that reads the
text in a field, so no test shows either case.

### A native field does not say when a person begins to write

Kind: missing feature. Severity: costs time. Checked: `deno check` refuses
`onFocus` on a `textarea`.

A field that sends its whole text when the person leaves it removes what somebody
else has stored meanwhile. In a browser, the line of a second person was gone,
without a message. To notice this, a handler needs the text from the moment at
which the person began. `cf-textarea` has `oncf-focus` for it. Its `oncf-change`
also has `oldValue`, which is not that text: by the time of the event, it is the
new value already (read in the source of the component, not run).
