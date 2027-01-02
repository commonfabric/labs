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
