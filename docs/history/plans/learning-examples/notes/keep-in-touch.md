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

## A typed text and the row that it is for

This was looked for in all patterns of `patterns/examples/learn` on 2027-01-02,
first by reading and then in a browser with real keys. Left out, because others
had them open: job-hunt, interview-practice and wish-list.

### For FINDINGS.md: a field keeps its text when the page shows another row

Kind: surprise. Severity: wrong data. Checked: in a browser, in 10,
school-timetable, family-tree and keep-in-touch, before and after each repair.

Smallest source. Type a text, do not send it, and press the button of another
row:

```text
const row = s.open ?? s.rows.at(0);
<cf-message-input oncf-send={(e) => add(s)({ row, text: e.message })} />
```

The text is still in the field, and "Send" stores it with the other row. The
same happens without a press of one's own: if another person removes the row, the
page falls back to the first one. In example 10, the name that Ada typed for
"Rowing" went to "Squat" when Ben removed "Rowing".

A native `<input onChange>` stores the text correctly when the person presses
another row, because the field sends its text before the press. It has the fault
only when somebody else removes the row.

What gives each row a field of its own, each tested in one small pattern:

| Source                                                            | After a change of the row                        |
| ----------------------------------------------------------------- | ------------------------------------------------ |
| `[s.n].map((n) => <field/>)`, also with a text or an object       | The same field, and the text stays. Wrong.       |
| `s.rows.filter((one) => one === row).map((one) => <field/>)`      | A new, empty field.                              |
| `s.rows.map((one) => one.id === id && <field/>)`                  | A new, empty field.                              |
| `[0, 1, 2].map((n) => n === s.n && <field/>)`, a fixed list       | A new, empty field.                              |
| `s.n === 0 ? <field/> : <field/>`                                 | A new, empty field.                              |
| `s.rows.map((one) => <div style={shownIf(one === row)}><field/></div>)` | Each row keeps its text, also while it is hidden. |

`shownIf()` is a function that returns `"display:block"` or `"display:none"`.
Written directly in `style`, the condition is refused with "invalid attribute
style". The compiler refuses to filter a fixed list (PLAN-61).

`cf test` cannot show this fault, because it has no step that reads what somebody
typed in such a field.

### For FINDINGS.md: a stored draft does not know its row

Kind: surprise. Severity: wrong data, or a lost text. Checked: in a browser and
with `cf test`, in 38, 39 and quiz-night.

Smallest source:

```text
note: PerSession<Default<string, "">>;
const save = handler<{ row: Row }, State>(({ row }, s) => { s.log.push({ row, note: s.note }); });
```

In 38, a note on one piece was saved with the next piece that was chosen. In
quiz-night, a number for one question was in the field of the next question,
because the others had gone on. In 39, "Next" emptied the draft, so a story was
lost without a message.

What helped has two parts. Store the row with the draft, and use the draft only
for that row. And give each row a field of its own, which names its row:

```text
note: PerSession<Default<string, "">>;
noteFor: PerSession<Row | undefined>;
const type = handler<{ row: Row; value: string }, State>(({ row, value }, s) => { s.note = value; s.noteFor = row; });
const note = s.noteFor === row ? s.note : "";

{s.rows.filter((one) => one === row).map((one) => (
  <cf-input value={note} oncf-input={(e) => type(s)({ row: one, value: e.value })} />
))}
```

The first part alone is not enough if somebody else can change the row that the
page shows. The field then stays, with its text and with the cursor in it, and
the next key stores the whole text for the new row. This was seen in
interview-practice, and in quiz-night with the first part alone. In quiz-night,
the field goes away between two questions, so it took a page that stood still
for six seconds while both changes arrived, as on a slow phone. Ben had typed
"123" for the first question, then typed "45", and the page said "You say 12,345
bones". With both parts, the same steps left the field empty. `cf test` shows
only the first part.

38 and 39 have the first part alone. Nobody else can change which piece or
moment a tab shows. If somebody removes the moment in 39, the field goes away,
also while a person types without a pause, and the next moment had an empty
field. The unsaved story is then gone with its moment.

The draft then waits for its row. There is only one, so a text for a second row
takes its place. 38 and 39 say on the page that the first one is not saved yet.
A test can show this: fill the field, choose another row, and read its `value`.

### For FINDINGS.md: new words of somebody else replace what a person types

Kind: surprise. Severity: a lost text. Checked: in a browser with two people and
with `cf test`, in house-rules.

With `<cf-message-input value={rule.text}>`, the field takes the new value while
somebody types. Ada's words were gone when Ben changed the rule. The check for
`was` in the handler could not help, because the page had the new words by then.
What helped: copy the words into a `PerSession` field when the person opens the
form, show that copy, and say on the page that the row has changed since.

### For FINDINGS.md: a row in an event is refused, and a list of drafts is not shown

Kind: defect or missing explanation. Severity: costs time. Checked: in a browser.
`cf test` passed for both. The cause was not found.

- quiz-night: `oncf-input={(e) => write(s)({ question, value: e.value })}` was
  refused with "This action is not allowed by the space's policy." The handler
  stored the question in a `PerSession` field, and the page had
  `question = s.current ?? s.questions.at(0)`. The same event was accepted with
  the row `one` from `s.questions.filter((one) => one === question).map(…)`.
- 38 and 39, with the drafts in a list, `drafts: PerSession<Default<Draft[], []>>`:
  the top of the page in 39 showed one draft, and at the same time a button
  farther down, inside two conditions, had `s.drafts.length === 0`. It stayed
  disabled, also after the page of the moment was closed and opened. In 38, "15"
  was stored as "1". A small pattern with the same kind of list worked. Both
  examples now have one draft in single fields.

### For REFUSALS.md, "Accepted by the compiler, and wrong in the browser"

```text
| A text that is not sent yet is stored with another row | One field serves the row that is chosen, and stays when somebody chooses another row or removes this one. Give each row a field of its own: `s.rows.filter((one) => one === row).map((one) => <field/>)`. `[row.id].map(…)` does not help. Example 10. | `keep-in-touch.md` |
| A stored draft is saved with another row, or is gone after "Next" | The `PerSession` draft does not know its row. Store the row beside it, and use the draft only for that row (38, 39). If somebody else can change the row that the page shows, also give each row a field of its own that sends its row: `s.rows.filter((one) => one === row).map((one) => <field/>)`. Otherwise the next key stores the whole text with the new row. Practice pattern [quiz-night](practice/quiz-night/main.tsx). A test shows only the first part. | `keep-in-touch.md` |
| What somebody types is replaced while they type | `value` is the stored text, and another person has changed it. Copy the text into a `PerSession` field when the form opens. Practice pattern [house-rules](practice/house-rules/main.tsx). | `keep-in-touch.md` |
```

### What was repaired, and what was left

Repaired: 10, 38, 39, choir, family-tree, house-rules, quiz-night and
school-timetable. In choir, the note field went away when the leader let the song
rest. Now it stays until the singer closes it.

A line that is not sent yet is dropped, and not stored anywhere, when the person
leaves the day, room, friend or meter that it is for: 27, 40, keep-in-touch,
meter-readings and project-rooms. In 27 and project-rooms this also happens when
somebody else takes the page out. The last row of the table above would keep it,
but it loads every page of a binder at once.

Left as they are, because the choice is a setting of a new thing and the text may
move with it: 07, 26, 28, 31, 33, 34, home-inventory and phrase-book. Tried and
right: 08, 09, seating-plan and tasting-notes, which refuses with a message and
keeps the text.
