---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from writing `wish-list`

Birthday wishes. The guests agree who gives what, and the person who wishes must not learn
that something is taken. `FINDINGS.md` already has what an owner can do with `cf bind` and
with a new version. These points are new.

### A handler that looks into a role list before it pushes shuts out later members

Kind: surprise, documentation. Severity: blocks a design. Checked: run in `cf test`, and on a
server with the whole pattern.

```text
team: Principal[];
notes: Confidential<Default<{ text: string }[], []>, readonly [UserRole<"team">]>;

enter: s.team = [...s.team, issuer];
blind: s.notes.push({ text: "a" });
looks: if (s.notes.length < 9) s.notes.push({ text: "a" });
```

Ada enters, sends one event, and then Ben enters.

| Ada sent | Ben opens the page | Ada sends it again |
| --- | --- | --- |
| `blind` | sees one note | works |
| `looks` | `projection refused: Refused` | `refused policy (Reason { class: Policy, detail: None })` |

The condition depends on a private value, so the new row gets the readers of that moment,
and Ben is not one of them. After that the list cannot be read by him or extended by Ada.
The usual checks "is it taken already?" and "is the list full?" both do this. 36 has the
same cause for a removal. `compiled.md` has one sentence about readers of that moment, and
it speaks of people who leave.

What helps: push without reading, let the last row of each person count, and let the page
say that two people took the same thing. The price is that nothing limits the number of
rows, and that two people can both take one thing.

### `position` tells a writer that something private has changed

Kind: surprise. Severity: small leak. Checked: run on a server, several times.

Each answer of `cf read` has the `position` of the space. It grows by one with each event,
also with one that only adds a row to a list that the reader may not read. Somebody who
reads a public list twice, and finds it unchanged with a higher `position`, knows that
somebody did something. It does not say what: taking a promise back counts too. Their
browser received no frame for it, and `cf follow` printed nothing.

### `cf undo` lets a writer leave a role that excludes them from another

Kind: surprise. Severity: blocks a promise. Checked: run once, on a server.

"It is my birthday" stored the person as the one who wishes, and a handler refused to make
that person a guest. They undid their own event with `cf undo`, became a guest and read the
promises. The undo has no effect if a later event changed the same record, so a test by
hand can miss it. A rule "whoever is A cannot become B" does not hold if that same person
can undo becoming A. In the pattern, a guest now has to let in each further guest.

### With `cf undo --sender`, an owner empties a role that a guest has filled

Kind: surprise. Severity: blocks a promise against an owner. Checked: run once, on a server.

The first guest becomes one without being asked, if `givers` is empty. An owner undid that
event of the first guest with `cf undo SPACE EVENT --sender GUEST`. The promises stayed.
The owner then pressed "I give a present", was the first guest, and read them. No binding
and no new version was needed. On a branch the same undo was refused (`not-found`). A
writer who tried it with `--sender` got `role`.

### `WriteAuthorizedBy` on the list of a role does not stop `cf bind`

Kind: documentation. Severity: costs time. Checked: run once, on a server.

With `givers: WriteAuthorizedBy<Principal[], typeof setGivers>`, an owner could still replace
`givers` with `cf bind` and then read the promises. The type limits handlers only.
To find the input for `cf bind`, take the ID under `exports.active` in the lock, with a name
such as `input:entry#default.givers`. The ID of the same name under `fields` is refused
with `invalid`, which does not say why.

### A test cannot state that somebody may not read

Kind: missing feature. Severity: a label can go without a failing test. Checked: run.

| Step for a person who may not read the list | Answer of `cf test` |
| --- | --- |
| `lacks(…)` on a page that shows the list | `projection refused: Refused`, and the step fails |
| `sends(…)` to a handler that reads the list | `Undisclosed`, and `refused(…)` has no such class |

All tests of the page passed after I removed the label, since the page also has a condition.
What helps: a second pattern for the tests with the same state, whose handler copies the
private rows into a public field. A reader of the list sends it and gets
`refused("policy")`. Without the label that step fails. `peek.fixture.tsx` is this pattern.

### A principal in an output cannot be compared in `sees`

Kind: missing feature. Severity: small. Checked: run.

`mia.sees(list.givers, (g) => g[0] === ben)` gives `unsupported or ill-typed pure test
expression`. I compared the length of the list.

### Not explained: the line for guests in the browser of the person who wishes

Kind: unknown. Severity: unknown. Seen once.

With 120 wishes, and while another person sent promises, I opened the page as Ada and then
as Ben, who wishes. The text read from Ben's browser had the line "Cleo and Ada can see who
gives what. Ben cannot.", which the page shows only to guests. I had searched the text for
a few words only, so I do not know whether promises were in it. Nothing that I found later
explains it. I opened Ben's page about 100 more times, 60 of them in this same order while
promises arrived, and repeated the whole sequence on three new pages. It did not come back.
The server refused `promises` to Ben each time that I asked.

Later on the same day, two more agents looked for it. About 15,200 openings with a program
and about 1,500 in Chrome, some of them under heavy load, gave no answer with a guest's
text, and the 21,200 frames of Ben's browsers did not have it. Nine of the openings repeated
the exact state: both pages open before, the profile made private and public again, and 480
promises arriving. So a fault that needs this state is not excluded.
