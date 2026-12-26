# An author learns what a second person sees before that person does

The compiler refuses only what could work for nobody. `cf test` looks at the
page as a second person and says what that person cannot see or do. Each message
names the change that helps. A row that is declared private stays private, also
if the author forgets to label the text on its way there. This carries out
statements 2, 3 and 11 of the guide and its row "Engine and compiler".

**Decided by the owner:**

- In a list or field whose readers name `CurrentPrincipal`, a row belongs to
  whoever added it. A single field that everybody shares belongs to whoever
  wrote it last.
- Such a place accepts anything that this person stores, and the value keeps its
  own limits too. The same press may also change something shared, such as a
  counter, unless something private decided the press.
- A field that declares its readers hides the value that somebody stored. It
  does not hide whether there is one, also if the readers are named, as in
  `UserRole<"baker">`.
- A pattern that might show somebody a value which they may not read compiles.
  The compiler refuses a write only if every path is refused for every person.
  It reports what it can see without a refusal, and `cf test` finds the rest.
  Neither fails.
- Without a declaration, the place of a list says "Not shown to you" (plan 1).
  One word on the collection leaves rows out, and every message asks the author
  to add it.
- Home is private by convention, so rows that a Home stored before change 1 need
  no new label.

## Today

Paths are relative to `runtime/core/`. `admit`
(`exec/src/runtime/machine/state.rs:1036`), `scan`
(`exec/src/eval/query.rs:2121`) and delivery check every label at run time,
whatever the compiler and the verifier found. So their label errors are not
needed for safety, with two exceptions.

| What is refused | Where | Needed for safety | What happens to it |
| --- | --- | --- | --- |
| A write or request that is refused on every path; a notice if only on some | `compiler/src/flow.rs:607`, `explanation/diagnostics.rs:62` and `:193` | no | Both stay, new text (2) |
| A private value in a component that "takes public data only"; "`cf-input` would stay blank, because …" | `flow.rs:357`; `lower/view.rs:1514`, `lower/mod.rs:160` | no | Goes with plan 3 |
| `listWithSkip` on a collection without permission | `lower/view/list.rs:1874` | no, `scan` checks it | Goes (3) |
| A listing whose rows a function could count | `verify/src/plan/sections.rs:714` | **yes**: at run time nothing knows that a count is partial | Stays |
| "handle refusal before reading a wished collection" | `lower/function.rs:1076`, `query.rs:180`, `iteration.rs`, `view.rs`, `view/list.rs:1937` | no | Goes (2) |
| Two calls of `fetch` that the lock cannot tell apart; an address that follows too many constants | `lower/sites.rs` | no, but the lock needs a name for each call | Stays: the text says how to name them |
| "incompatible collection policy or shape", "unsupported event policy" and about 15 more | `lower/schema.rs:372`, `lower/function.rs:759` | no, but a plan cannot express them | New text (2) |
| A static flow or derived label that does not fit | `verify/src/plan/flows.rs:29`, `derivations.rs:148` | a claim of integrity: **yes**; the rest: no | Stays for plans from elsewhere; for a compiled pattern it is a fault of the compiler and says so (2) |

**A private list does not make its rows private.** `CurrentPrincipal` in a
declaration means the person who reads (`membership_bound`,
`exec/src/cfc/mod.rs`), so everybody satisfies it. `create_row` stores only the
labels that the values bring, and typed text brings none. If only the list is
declared `Confidential<Review[], Own>`, and not the event's fields, every member
reads every review. These patterns rely on such a declaration in a collection of
the space: Home, with 13 lists in `patterns/system/home/model.ts:112-152` and 2
in `home/inbox.ts:57-58`; `memberships` in
`patterns/system/fabrichat/directory.tsx:36`; and `reviews` in
`patterns/examples/bakery-reviews/main.tsx:45`, safe because its event has the
labels too. `home/main.tsx:139-155` gives out two of Home's lists, as
`agentNotices` and `agentRuns`, without asking who reads.

Only the owner can read a Home today, also through their devices and agents.
`SpaceInstance::check` (`exec/src/space_instance/verbs.rs:269`) lets nobody else
read or write, a Home has no invitations (`invitations.rs:77`), and a sender
reads only the answers to their own events. So Home leaks nothing now. Plan 10
removes this test, and change 1 has to land before it does. By convention a Home
gets no second reader. An owner who invites one all the same is told that this
person can read everything already there, and that includes older rows of these
lists.

**`cf test`** can act as several people, but 56 of 140 test files use one. At
the end `check_styles` (`workloads/src/pattern_test/controls.rs:628`) renders
only instances that compute a style. Topics, FabriChat and Lunch Poll never show
"Not shown to you" to a second writer. But a reader sees "File Topic", "Send"
and "Join poll", and a press is refused. That gap is a role.

## Target

An ordinary pattern needs only these declarations:

| The author wants | The author writes | Another member sees |
| --- | --- | --- |
| Everybody shares it | nothing | everything |
| Each person has their own | `PerUser<T>` | their own |
| One list, rows for some | `AllowListingSkip<Confidential<Row[], Readers>>` | the rows for them |
| A field for some | `Confidential<T, Readers>` | "Not shown to you" in its place |

- `CurrentPrincipal` is the current user: at a write whoever writes, and at a
  read whoever reads. So what a person stores in a place whose readers name
  `CurrentPrincipal` belongs to that person. A declaration on a collection is
  about its rows, so the write that counts is the one that adds the row.
- The declarations also say who reads what somebody writes into the row later. A
  field without a declaration has the readers of the row. Example: Ana adds a
  review for herself and the baker, the baker writes a reply into it, and both
  can read the reply. A field can limit its readers further, also to somebody
  else than the writer: with `UserRole<"customer">` the baker writes what only
  the customer reads. This names a person who is an input of the instance. A
  field cannot name a person who is in another field of the row, such as its
  `author`.
- In a field that declares its readers, only a value that somebody stored has
  that limit. A default comes from the source of the pattern, so whoever may
  know the row may read it, and may know whether there is a value. So what
  decides that one appears has to be something that all of them may read. An
  author who wants to hide that too keeps the values as rows of a list that
  leaves rows out.
- A declaration of readers on a collection says that its rows may be hidden, and
  adding a row is never refused because of it. Without one, plan 2 refuses a row
  whose adding depends on something that some reader may not read.
- `s.items.length` and `reduce` need every row. Whoever may not read one sees
  "Not shown to you" there.

## Changes

1. **A stored value has the readers of its place, bound to who stored it**, if
   the declaration of its readers (`Confidential`) has an atom of
   `ContextValue::Principal`. `MaxConfidentiality` is no such declaration. It
   only limits what may be written, and lies in `write_ceiling`, while the
   readers lie in `existence`, `declared_floor` and `floor`. So the owner of a
   Home still reads the offers that others send. `create_row` joins the resolved
   policy of the collection into the row's existence, and that of the collection
   and the field into each field. `write_field` joins that of the field, and for
   the collection the clause that is stored with the row. Both take a policy
   from `world.policies`, not from `world.existence`, where the server also
   joins labels of rows that this person may not know
   (`application/mod.rs:1913`). The same goes into
   `reference/src/plan_exec/machine/state.rs` and the initial rows
   (`server/src/exec_core/seed.rs`, `workloads/src/pattern_test/setup.rs`).
   - _The person_ is `Machine::principal()`, whose session it is: Ada for their
     own event, for an agent of Ada and for the answer to Ada's request, and
     whoever installs for initial rows. A write without a person is refused, as
     `readers` (`exec/src/cfc/mod.rs:585`) already does.
   - _A row that is there already_ keeps its readers. So `write_field` reads the
     clause of the collection in the existence label of the stored row, and does
     not bind the policy of the collection again to whoever writes. A read of
     the row adds no clause for whoever reads it. Otherwise the reply that the
     baker writes into Ada's review gets a label for the baker alone, as it does
     today, although the declaration names Ada and the baker.
   - _A clause that also names a role_ is stored with the members that the role
     has at the write, as labeled events are today. A known limit: a new baker
     does not read reviews from before, and a former baker still does. Other
     declarations are joined at each read and follow the role. _Later:_ an atom
     for the role in that instance, looked up when somebody reads, like
     `Space(S)` of plan 2 (statement 4 of the guide).
   - _Patterns:_ `NewReview` of the bakery loses its labels. The outputs of Home
     and `directory.tsx` ask who reads before they read (`viewer ===
     state.owner`), so a visitor gets an empty list.

   _Tests:_ `a_listing_leaves_out_the_rows_a_member_may_not_see`
   (`workloads/tests/pattern_test.rs`) without labels in `Added`: Ada reads two
   reviews, Ben his own; again after change 5 of plan 2, which takes the
   existence label before the fields. `server/tests/gesture_delivery.rs`: the
   baker reads all; an agent of Ada adds one that Ben does not see; the baker
   writes a reply into Ada's review, and both read it.
   `home/home.test.tsx`: a visitor gets no `agentRuns`, and the owner reads an
   offer that a stranger sent. _Person:_ a private review is private. +190 −40.
   Depends on nothing.

2. **One text for each refusal.** A new `compiler/src/advice.rs` takes the
   place, the source of the value and the kernel's answer, and returns the
   sentence and the fix. `flow.rs`, `explanation/diagnostics.rs` and change 5
   use it. A rejection by the verifier says "The compiler produced a plan that
   it cannot check" and where. When change 6 of plan 1 has landed, the check for
   a wished collection goes, since an unhandled refusal then shows in its place.
   _Tests:_ `compiler/tests/advice.rs` compiles a pattern for each row and its
   fixed version. _Person:_ an agent repairs a pattern in one attempt. +380
   −210. The first text waits for `ReleasedByAction` (plan 3, change 4).

   | Cause | Text |
   | --- | --- |
   | Private text into a shared field | "`text` comes from `draft`, which only its writer can read. Everybody reads `log`. If this button should publish it, declare `ReleasedByAction` on the event. Otherwise declare who may read `log`." |
   | A row that others may not know | "Everybody who reads `tasks` would learn that this row exists. Declare its readers on `tasks`, with `AllowListingSkip`, or use `PerUser`." |
   | A total over rows that some may not read | "This total needs every row of `reviews`. A person who may not read one of them sees 'Not shown to you' here." |
   | A declaration without a form in a plan | "`Confidential` has no effect on `x` here. Write it on the field of the row type." |
   | A shared field whose readers name `CurrentPrincipal`, without `PerUser`. A notice | "`note` holds one value for everybody, and only the person who wrote it last can read it. Use `PerUser` for a value of each person, or a list with these readers and `AllowListingSkip`." |
   | Something private decides whether a field has a value (change 10). A notice, since the write works where there is a value already | "Whether `note` has a value depends on `secret`, which only the baker may read. Everybody who sees the item would learn that. Write a value in both cases." |

3. **One word leaves rows out.** A list on a page over a collection with
   `AllowListingSkip` omits what its viewer may not read, with the operations
   that `listWithSkip` allows today (`lower/view/list.rs:2626`). A collection
   whose readers name `CurrentPrincipal`, without the permission, gives a notice
   in `lower/schema.rs`: "Whoever may not read a row of `reviews` sees 'Not
   shown to you' instead of the list. Add `AllowListingSkip` to leave such rows
   out." _Tests:_ `workloads/tests/pattern_test.rs`: the five ways to write a
   list. _Person:_ a second customer sees their reviews. +120 −160. After change
   1 and change 6 of plan 1.
4. _Later, after a ruling on CFC §8.17.1:_ a total over the rows that each
   person can read, for this person only. Until then such a total is not shown.
5. **`cf test` looks as a second person.** `check_styles` becomes `look_around`.
   After the last step it renders every instance for each person of the test,
   and for a writer and a reader more if the test names one person. A refused
   style stays an error (`controls.rs:643`). `Report` gets two kinds of `notes`:

   ```text
   Ben sees "Not shown to you" at main.tsx:96, the total of `reviews`.
     It needs every row, and Ben may not read Ada's review.
   Rita, a reader, sees controls without effect: File Topic, Post Comment.
     They need the role writer. Hide them with myRole().
   ```

   The role comes from `needed_role` (plan 5). A place that a step has read as
   this person is left out. `look_around` runs only in a store that the test
   created, and only as people whose sessions the test created, also after
   change 11 of plan 5. _Tests:_ `workloads/tests/pattern_test.rs`: one note of
   each kind, none on a copy of a real space. _Person:_ the author finds the gap
   first. +240 −30. After 2 and changes 5 and 6 of plan 1.
6. Landed: `places` in `server/tests/support/places.rs` runs the same steps
   within one instance, between two instances in one space, between two spaces,
   and between two servers. Its documentation says how to write a test, with an
   agent, a stopped server and a place that does not work yet.
7. **The documents.** `docs/common/patterns/compiled.md` gets the four
   declarations and loses the advice to label values where they enter.
   `pattern-tests.md`, `skills/pattern-dev`, `skills/pattern-schema` and
   `pattern-critique-guide.md` point to the notes of `cf test`. `docs/why.md:42`
   says "does not get the data out", not "does not compile". +90 −120. After 1
   and 3: until 1 is deployed, a pattern without those labels shows every member
   every row.
8. **The compiler says what it can see.** `cf check` gives the first kind of
   note of change 5 without a test, where the declarations alone decide. The
   explanation of the compiler (`explanation.rs`) follows writes today. It also
   follows what each place of a view reads: a field or a collection whose
   declared readers are fewer than the readers of the instance, in a place
   without a branch for `isRefused` and, for a list, without `AllowListingSkip`.
   It says who may see less, and names the word to add: "Whoever did not write
   `price` sees 'Not shown to you' at main.tsx:96." For a control whose handler
   writes shared rows it says that a reader sees it without effect, unless the
   place depends on `myRole()`. `cf test` leaves out what `cf check` has said.
   _Tests:_ `compiler/tests/advice.rs`: one note for each cause, none for a
   pattern without declared readers, none where a value comes from another
   instance, because the compiler does not know its label. _Person:_ the author
   sees most gaps while writing. +350. After 2 and changes 5 and 6 of plan 1.

9. **An export may have fewer readers than its space.** The compiler refuses an
   output that is computed from a field for two named people ("destination
   readers public"). It accepts the same with `CurrentPrincipal`, because then
   the kernel cannot decide early. An output is no write. It carries its label,
   and the check happens when somebody reads it. So compare an output only with
   the readers that its own type declares (`Sink` with `write: false` in
   `compiler/src/lower/view.rs`), and let the verifier accept that plan.
   _Tests:_ `compiler/tests/lowering.rs`: both declarations compile, and an
   output whose type declares fewer people is refused as today. In a pattern
   test Ana and Ben read the value and Carl does not. _Person:_ a pattern can
   offer a value to two people. +40 −20. Depends on nothing. Until change 5 of
   plan 1, Carl loses the whole page, as with `CurrentPrincipal` today.
10. **A missing value has no limit of its own.** Today `project_field`
    (`exec/src/cfc/mod.rs`) and `read_stored_field`
    (`exec/src/runtime/machine/state.rs`) give a missing value the declared
    label of its field, and `create_row` and `seed.rs` store the default like a
    value that somebody wrote. So whoever is not the baker is refused "No note
    yet". The same is in `client/release.rs` and in
    `reference/src/plan_exec/machine/`.
    - _Reading:_ a missing value has the label of the row's existence, joined
      with what decided that it was cleared. The declared label joins only a
      value that is there. A field that declares its readers and gets no value
      in `push` or at the installation stays without one, and a read gives the
      default with the label of a missing value.
    - _Writing:_ if a write gives such a field its first value, the others see
      that the default is gone. So what decided the write has to fit the label
      of the missing value, and not only the declared readers. Example: a
      handler of the baker writes a note only if a private text of the baker
      says "x". That is refused where there is no note yet.
    - _Clearing:_ what decided it has to fit the declared readers, as for every
      write to the field. Example: a note is for the customer and the baker. If
      a private text of the baker could clear it, the customer would learn
      something about that text when the note disappears. The reason need not
      fit the label of the missing value. The missing value gets the label of
      the reason, so whoever could not read the note sees "Not shown to you"
      before and after. Clearing a field that has no value changes nothing, and
      its label stays too. Otherwise "No note yet" would turn into "Not shown to
      you".
    - _Not part of this change:_ a field whose readers name `CurrentPrincipal`.
      Change 5 of plan 2 compares what decided a write there with the old value,
      or with the missing one. That covers an old value that more people could
      read, too. A `PerUser` or `PerSession` field needs no check, since nobody
      else can see whether it has a value.
    - _What requires the refusal:_ rule 1 of CFC §8.12.5, which specs#173 adds:
      what decided a write has to fit the declared label of every path that the
      write changes. Whether there is a value is the `shape` of the path
      (§4.6.3). That rule 1 compares with `shape` where a value appears is not
      in specs#173 yet, and is asked for there. Until it merges, a
      `SPEC-PENDING` marker names it.
    - _What the author can do:_ write a value in both cases, as in
      `item.note = secret === "x" ? "Too dry" : ""`. Today the condition decides
      the whole event there too. So this change needs the conditional expression
      under "Later" in plan 2. `cf check` and saving give the notice of change 2
      with the field and the private value that decides. The refusal of the
      press names both too, to whoever may read that value.
    - _Installed patterns:_ a pattern that does this keeps running, and that one
      press is refused once the server has this change. No pattern in
      `patterns/` has a stored field with named readers that can be without a
      value. Before building this, count again, also in the patterns that are
      installed on the team's servers, and tell the owner if there is one.
    - _Tests:_ a pattern test (`workloads/tests/pattern_test.rs`) with
      `UserRole<"baker">` and with `CurrentPrincipal`, for `?` and for a
      default, in a single field and in a row. Somebody else reads the fallback,
      then "Not shown to you" once there is a value, and the fallback again
      after it was cleared for a reason that everybody may know. The write of
      the example is refused, and its second form is stored. A private draft
      that the baker stores as the first note is stored. For a private reason,
      the baker can clear a note for the baker alone, and not one for the
      customer and the baker. A missing note that is cleared for a private
      reason still reads "No note yet" to Ben. _Person:_ Ben sees "No
      note yet" where there is no note. Depends on 1, on change 5 of plan 1 and
      on change 5 of plan 2. Without the first of these two, one hidden note
      refuses the whole page. Without the second, a private draft also counts as
      what decided the write, and could not become the first note. The notice
      waits for 2. Fields stored before with their default keep it, and others
      see "Not shown to you" there.

11. **A handler goes through a list row by row, without the rows that its
    person may not read.** Today a handler that goes through a collection with
    `AllowListingSkip` is refused if one row is private to somebody else
    (`relation_existence` in `exec/src/runtime/machine/state.rs`), and says "not
    found". So "Mark all as read" works until another member adds a private row.
    Only two forms leave rows out: `for (const row of list)` and `filter` before
    it, where the loop writes or removes the row that it is at. Everything that
    needs the whole list stays strict and is refused with `label`: `length`,
    `reduce`, `find`, an index, a sorted order, and a loop that writes anything
    else than its own row. So no partial total is stored, and no write elsewhere
    depends on a row that was left out. Without `AllowListingSkip`, LABEL-85
    keeps the refusal. Decide in the specification first whether CFC §8.17.2
    covers a handler. _Tests:_ `exec/tests/execution/row_labels.rs` and the four
    places: Ana marks all rows, and Ben's private row stays as it is; a count of
    the rows in a handler is refused; two worlds that differ in Ben's row give
    Ana equal bytes. _Person:_ a button for the whole list works. +250 −30.
    After change 3.

## Stored data and running clients

Rows stored before change 1 keep their labels, since nothing tells who typed
them. An update writes no declaration into stored rows. Declarations that do not
name the acting person are joined at each read. The plan format and the wire
stay.

## Cost

Change 1 joins one interned label for each written row or field. With change 5,
`cf test patterns/` may take 10% longer.

## Risks

- Nobody reads notes that every pattern gives. Check all before change 5 lands.
- A field that names `CurrentPrincipal` belongs to whoever edited it last.

## Specification

LABEL-40: the declaration on the collection is also the request to leave rows
out. LABEL-44 is withdrawn; nothing implements it. LABEL-91 stays. New, also in
CFC: a declaration that names `CurrentPrincipal` is bound at the write. For
change 10, CFC §4.6.3 takes the label of a path also for whether there is a
value (`shape` defaults to `label`). The declaration of a field's readers has to
be its `value` label only, and rule 1 of specs#173 has to compare what decided a
write with `shape` if the write gives the path its first value.
