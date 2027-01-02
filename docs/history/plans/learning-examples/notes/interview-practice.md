---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from writing the practice pattern interview-practice

### A page with constants can keep the answers of a model with one request

Kind: documentation. Severity: costs time. Checked: run, in `cf test` and on a
server with a stand-in for the model.

`p7.md` describes that a constant above the `return` stops `generateText` in a
`map` over rows. This was seen again, with `time({ hours: 1 })`, `myRole()`, a
filtered list and a list of texts. A bound handler and `const talk = s.open` are
accepted. Six of the nine runs that did not compile had this cause.

A page that asks about one row at a time needs no `map`. This form compiles with
any constants below it:

```text
interface State {
  rounds: Default<Round[], []>;
  asked?: Round;
  attempt: Default<number, 0>;
}

const reply = generateText({ prompt: s.asked?.sent, key: s.attempt });
const stored = once(
  take,
  reply.result !== undefined
    ? { attempt: s.attempt, reply: reply.result }
    : undefined,
  s.attempt,
);
```

`take` writes the reply into `s.asked`. The reply was also stored when the page
was closed one second after the press and the model took four seconds (one try).
A second question gives up the first one, and the page has to say so.

### The handler that stores a long text can empty a `PerUser` draft

Kind: documentation. Severity: loses what a person typed. Checked: run in Chrome
with real keys, 8 entries for each line.

Finding 1 advises to empty a `PerSession` field in a second handler. An answer
that takes minutes to write should survive a reload, so the draft is `PerUser`.

| Who empties the `PerUser` draft | Pause before the next entry | Stored whole | Not whole |
| --- | --- | --- | --- |
| a second handler, on `onSubmit` | 60 ms | 2 | 6 not stored at all |
| a second handler, on `onSubmit` | 700 ms | 8 | 0 |
| a second handler, page slowed six times | 1,000 ms | 8 | 0 |
| the handler that stores the text | 60 ms | 4 | 4 stored joined to the one before |
| the handler that stores the text | 700 ms | 8 | 0 |
| the handler that stores the text, page slowed six times | 1,000 ms | 8 | 0 |

The handler refuses an answer if the question on the page has changed. The second
handler does not learn of that and empties the field all the same, which is the
likely reason for the six lost entries. It was not traced. With one handler, a
refusal keeps the text, because nothing of the event is stored.

### The same forms at the speed of a person

Kind: documentation. Severity: loses what a person typed. Checked by a second
tester: run in Chrome with real keys, 80 to 150 ms between keys, 100 to 250 ms
before the press, 0.3 to 1 s before the next entry, 20 entries for each run. The
computer had 18 cores and was busy, and the load changed between the runs.

| Form | Stored whole, load about 30 | Stored whole, load 40 to 80 |
| --- | --- | --- |
| `PerUser` draft, the handler that stores empties it | 19, 16, 20, 18 | 6, 8, 9 |
| the same, with a draft in each row | not run | 6, 19, 20 |
| `PerUser` draft, a second handler empties it | 18, 19, 5, 20 | 15, 2 |
| `PerSession` draft, a second handler empties it | 16, 19, 20, 20 | 20, 20 |

Most of the other entries were joined to the one before.

- With one handler, no entry was missing: each was in a row or still in the
  field. The person sees the old text in the field while typing.
- With a second handler, single entries were in no row and no longer in the
  field: one of the 80 in the last line at a load of 30, and 9 of 20 with 80 ms
  between keys and 0.3 s between entries. In one run with the `PerUser` draft
  the last entry was gone, and the page said "The question has changed. Read it
  again." So the second handler empties the field after a refusal too.
- The `PerSession` field is empty after a reload, and the `PerUser` one is not.

The `PerSession` form joins the fewest entries. This pattern keeps the first
form all the same, because an answer takes minutes to write, and the next one
begins only after a new question was read.

### A draft belongs in the row that it is about

Kind: documentation. Severity: puts a text in the wrong place. Checked: run, in
`cf test` and in Chrome.

With one `PerUser` draft for the page, an answer that was begun in one practice
was in the field of the next one, and a press stored it there. The same happens
when another person opens a practice meanwhile. A `PerUser` field in the row
type works: each person has a draft for each row.

```text
export interface Talk {
  question: string;
  draft: PerUser<Default<string, "">>;
}
```

### A draft also needs the question that it answers

Kind: surprise. Severity: wrong data. Checked: in Chrome with real keys, before
and after the repair.

- After "Answer that one", the half-written answer to the present question was
  in the field of the other one, and a press stored it there.
- While Ada typed without a pause, Ben answered the question, or opened another
  practice. Her field kept its text, and her next key stored all of it for the
  new question. This happened also with the question stored beside the draft, as
  in 38 and 39, because the field stays.
- A press on another practice 90, 250 or 600 ms after the last key did no harm.

What helped: the row stores the question of the draft. While a draft waits for
another question, the card shows no field, but "Go back to it" and "Throw it
away". And `s.talks.filter((one) => one === talk).map(…)` around the field gives
each practice a field of its own. Somebody who is typing at that moment loses
the next letters, and finds the rest with "Go back to it".

With this form, 20 of 20 entries were stored whole with 1 to 3 s before the next
entry, and 19 of 20 with 0.3 to 1 s at a load of 75. There the next entry began
before the page had the new question: its first two letters were joined to the
one before, and the others were lost, because the field was gone.
