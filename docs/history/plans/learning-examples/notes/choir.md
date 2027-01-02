---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from writing the practice pattern choir

### A handler that reads a private `PerSession` field is refused with `invalid`

Kind: gap, also in the documentation. Severity: loses what a person typed. Checked: run
in Chrome with real keys and presses on a server of commit 831a237e45, 5 tries for each
line, and in a copy of the source with print statements.

The smallest pattern that shows it:

```tsx
type Me = readonly [
  { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal },
];
interface State {
  note: PerUser<Confidential<Default<string, "">, Me>>;
  draft: PerSession<Confidential<Default<string, "">, Me>>;
}
const type = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.draft = detail.value;
});
const save = handler<void, State>((_, s) => {
  s.note = s.draft;
});
export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <div>
      <cf-input aria-label="Draft" value={s.draft} oncf-input={type(s)} />
      <button type="button" onClick={save(s)}>Save</button>
      <p>{s.note}</p>
    </div>
  ),
}));
```

The page says "This action does not accept what the page sent.", and nothing is stored. The
server logs `reason=invalid`. `cf test` passes.

One change at a time, from this pattern:

| Change | Stored |
| --- | --- |
| none | 0 of 5 |
| `oncf-change`, a native `onInput`, or `cf-textarea` | 0 of 5 each |
| `cf-button` in place of `button` | 0 of 5 |
| nothing typed before the press | refused, 5 of 5 |
| no `Default` (`… \| undefined`) | 0 of 5 |
| the handler also empties the draft | 0 of 5 |
| a second event empties the draft (`onSubmit` of a form) | 0 of 5, and the draft is gone |
| `note` in `PerSpace` | 0 of 5 |
| the reader is `UserRole<"who">` | 0 of 5 |
| `draft` is `PerUser` | 5 of 5 |
| `draft` has no readers of its own | 5 of 5 |
| the press sends the text: `onClick={() => save(s)({ text: s.draft })}` | 5 of 5 |
| `cf call <instance>/save` | no refusal, 5 of 5. It stores the default, because a call has no tab |

With a private list `notes` in place of the field `note`:

| The handler | Stored |
| --- | --- |
| `s.notes.push({ text: s.draft })`, also with a role as the reader | 5 of 5 |
| finds a note and changes it or adds one | 5 of 5 |
| gets `{ song }`, a row of a public list, and reads `song.number` before `s.draft` | 0 of 5 |
| the same, and `s.draft` is public | 5 of 5 |
| the same, and reads `s.draft` before `song.number` | 5 of 5 |
| gets `{ number: song.number }` | 5 of 5 |

`choir` had the third form. With a `PerSession` draft it lost 5 of 5 notes. With the line
that reads the draft moved above `const number = song.number`, it lost 0 of 5.

**Cause.** The server does not have the values of a tab, so an event brings those that its
handler reads (CLIENT-53). To find them, the browser runs the handler before it sends the
event. The text goes along if that run reads the field. In two cases the run does not get
there:

1. The handler writes a stored field that is no list, such as `note`. The page was not told
   where this field is stored, and the browser does not run the handler
   (`core/exec/src/client/mod.rs:2574-2577`). The print showed that the missing input was
   the one that writes `note`.
2. The handler reads a stored row that the browser does not hold, such as `song`. The run
   ends there with `MissingRow` (`core/exec/src/client/mod.rs:2857-2862`).

The browser then adds the fields of the tab that the plan lists for the handler, but only
those that everybody may read, because the message has no labels
(`core/exec/src/client/mod.rs:2909-2927`, `public_session_input` in
`core/exec/src/eval/mod.rs:1042`). A private draft is left out without a message. The server
runs the handler, sees that it read a field of the tab that the event does not have, and
refuses it (`knew_reads`, `core/exec/src/client/tab_lists.rs:662`, called in
`core/server/src/directory/application/event.rs:4653-4657`).

`cf test` passes because it has no browser. It runs the handler on its own copy of the tab
(`core/workloads/src/pattern_test/execution.rs:1797`), sends no values of the tab (`:1683`),
and does not call `knew_reads`.

Not explained: in the copy of the source, the page held the row `song` when it also had a
button that adds songs and that the browser may run in advance. In Chrome, such a button
made no difference (0 of 5).

**How to get around it.** Declare the draft as `PerUser`, as `choir` and
`message-in-a-bottle` do. It then belongs to the person, and two tabs share it. Or send the
text with the press, as `patterns/examples/bakery-reviews` and
`patterns/showcase/oven-2-is-lying` do. Entry 1 of the security section of FINDINGS.md says
what that can give away. Reading the draft first helps in the second case only, and nothing
in the code would show why the order matters. No example in `learn/` has a private
`PerSession` field. `compiled.md` recommends one in "`PerUser` and `PerSession` alone do not
limit the readers of a value" and does not name this limit.

**Known fixes.** None found. #11260, open, sends the fields of the tab also after a list
that the browser lacks. Its description says that a value with readers of its own stays in
the tab as before, and that the press is then refused as before.

**Repair.** The rule is not consistent: the same private draft is sent if the browser's run
reaches it. The browser already has a test for a value that it may send, `draft_fits`
(`core/exec/src/client/mod.rs:323`): the declaration of the field gives the value its
readers again on the server. The same test could decide here. This changes which private
values leave the tab, so it needs a decision under CLIENT-53. Until then, the browser could
refuse the press itself and name the field.
