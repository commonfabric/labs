# Each rule about labels is written once, and each check runs once

The CFC specification says what a label means, and the runtime's specification
cites it. One check decides which rows reach a browser. This plan collects what
plans 1 to 14 ask of both. "3.4" means change 4 of plan 3.

**Assumes** (likelihood medium; the owner is asked): marked code that carries
out a ruling of the owner may land while the pull request in
`commonfabric/specs` that states the ruling is open. "Ruled" means a message of
the owner that names the outcome. Step 4 of [the
procedure](../../development/cfc-spec-correspondence.md) does not allow this
today: code that admits more waits for the merge. Until the owner has answered,
change 1 leaves step 4 as it is, and no change in the column "Carried out by"
merges. _Otherwise:_ see [If code waits for the
merge](#if-code-waits-for-the-merge). While a question about labels has no
answer, code adds no new refusal, and people keep doing what they can do; the
procedure on this branch says so already. Otherwise that sentence of the
procedure changes back, and a change that adds a refusal waits for the owner's
yes or lands at once, as the owner decides.

## Today

**Markers.** 36 of the 40 permitted `SPEC-PENDING` markers are in use, 25 for
specs#126. Three name merged pull requests: `loop/src/calls.rs:743`,
`loop/src/session.rs:1992` and `cf-harness/src/service.rs:1292` in `harness/`.
Paths are in `runtime/core/`.

**Rule 7** (`08-labels-and-policy.md`, "Rulings needed") puts each relaxation
behind a setting that is off, lists five such settings, and holds back a
deployment while a marker has no ruling. `decisions.md:73` says the same.

**A page is evaluated three times.** `bindings.rs` in
`server/src/directory/application/` computes it. `views::check` or
`check_window` evaluates the scene of the delivered values (line 1343).
`Release::rows` (`exec/src/client/release.rs:461`), called by `first_views` and
`check_views`, builds a new `World` from all delivered rows, checks each field
for the viewer and for the display, and evaluates the scene again, twice if
there are support rows. It does so for each recipient and each change. A refusal
in it withholds the whole page without a reason (`bindings.rs:1589`, `:1661`).

**Rows for prediction are chosen by three rules.**

| Where | Rule |
| --- | --- |
| `directory/application/mod.rs:1662`; then `bindings.rs:1445` | The stored classes, for the viewer, not for the display. Then each value has to equal a shown value |
| `prediction_rows` (`exec_core/demand.rs:260`) | The stored classes, for viewer and display, and equal values |
| `local_rows` on a branch (`bindings.rs:175`); `reader_rows` (`exec_core/seed.rs:206`); `Demand::support` (`demand.rs:778`) | Partition and owner. No label |

For the third row, `Release::rows` is the only check of labels. It asks more
than the stored classes: it adds the bound of the relation (`row_membership`),
and the declared label and required integrity of each field (`project_field`).

## Target

### Changes to the CFC specification, in order

L and A to E are new. "Wait too" names changes that need one of the changes to
their left. The first six serve the changes that give people the most. The
others are written when their plan starts.

| | Pull request | What it has to say | Carried out by | Wait too |
| --- | --- | --- | --- | --- |
| 1 | L, small | Following a link is the person's act (text in plan 14) | 14.1 for private bookmarks, 14.3 | 14.4 |
| 2 | specs#161, one option to choose | Only the person concerned may read the answer that they may not read a value | 1.5 for `isRefused` | |
| 3 | specs#157, as it is | A release removes a clause only if it covers every alternative | 3.2 | |
| 4 | specs#158, amended | A press on a declared control publishes what the control showed, without an endorsement. The audience of a field without readers is the members of its space, and one of them may lift `Space(X)` (texts in plan 3) | 3.2, 3.4 | 3.5, 3.6, 3.7, 7.2, 7.3, 7.4, 7.6, 8.4, 9.5 |
| 5 | A | A field without readers has the label of its space, which no write changes. A value keeps its label. What decided a write has to fit (text in plan 2). A declaration that names the acting person is bound at the write | 2.5, 13.1 | 13.1b, 13.3, and 3.5 to 3.7 and 8.4 again |
| 6 | specs#166, amended | One statement for every service, not only models. Typed text has the readers of its field | 6.2a, 6.5, 6.6 | 6.2b, 8.7 |
| 7 | E | A refused list withholds its place and not the page (§8.17.2) | 1.6 | 13.3, 13.5 |
| 8 | specs#50, one sentence | The runtime names no second author for an unchanged value | 4.2 for `attest`, 4.3 | 4.4, 4.5 |
| 9 | B | Members change by a press that showed person, role and space. An event may come from a person without a role if the code declares it | 10.2, 10.5 | 8.3, 9.11, 10.3, 10.4, 11.10 |
| 10 | specs#169, amended | A declared control gives a command, also for acts outside the space | 8.5, 8.6, 8.8 | |
| 11 | D | The label of a saved revision, and the evidence that a restored value keeps | 11.8, 11.11 | 11.9, 11.10 |
| 12 | C | A signed statement that a server carries is evidence of the acting person. How long a membership answer holds. Opening an embedded address tells its server | 9.6 | 2.3b, 9.7, 9.8, 9.9, 12.6 |

specs#158 blocks the most, so it gets only the additions that 3.4 needs.
specs#157 is based on `codex/cfc-chain-proofs`, not on `main`; its author says
whether it can move. The code conforms to specs#165 already. specs#168 uses the
gate of A and follows it. L comes first because 14.1 has to land before 2.2.

With the assumption, each pull request has one marker, at the function of the
kernel that decides. After change 1 there is room for seven, and for 25 more
when specs#126 has merged.

### If code waits for the merge

Plans 1 to 14 have 99 changes, without those marked "later". Then 48 wait: 18 in
the column "Carried out by", 28 that need one of them, and 2.4 and 13.7. Parts
of 1.5, 4.2, 6.1, 11.6 and 14.1 wait too. 2.4 waits for A because somebody who
joins Family later would read a copy that was made before. Today the copy lists
the readers of that day.

These 51 go ahead in either case: 1.1 to 1.5; 2.1, 2.2, 2.3a, 2.5a; 3.1, 3.3;
4.1, 4.2; 5.1 to 5.9; 6.1, 6.7; 7.1, 7.5; 8.1, 8.2; 9.1 to 9.4, 9.10; 10.1; 11.1
to 11.7; 12.1 to 12.5; 13.2, 13.6; 14.1, 14.2. Five conditions:

- 2.2 may not close what works today. The part of 14.1 that keeps typed links
  open lands first; it admits nothing new. An agent still adds to a shared list,
  by the rule of labs#11075.
- 6.1 sends a request only from a space that everybody may read, until specs#166
  has merged. Otherwise text of a private space reaches the operator's model
  before the specification says so.
- 11.6 goes ahead without its second part, which needs 7.3.
- 9.2 to 9.4 go ahead without signed acts, which need 10.2.
- 11.4 lets `skip` leave out a row that lacks a certificate. §8.17.2 speaks only
  of readers. If it does not cover this, E says it, and 11.4 waits as a 49th.

Of the changes that give people the most, 1.5, 5.1 and 6.1 go ahead. 3.4 waits
for specs#157 and specs#158, and 2.5 with 3.5 also for A.

### Checks

| Check | Afterwards |
| --- | --- |
| Rows for prediction | One function, `Release::admits`, wherever they are chosen |
| Labels of the page | `views::check`. With change 5 of plan 1 it withholds one value and not the page, so `Frame::releasing` goes |
| `Release::rows`, first loop: partition, expiry, scope, evidence in the header, and `used` for `check_table` | Stays and always runs |
| `may_hold`: what an event left in the tab | Stays. Nothing else checks these values |
| The rest of `Release::rows` | Under `CF_CHECK_LOADS`, if change 6 is done. It asserts that every row sent passes `Release::admits`, and that the scene evaluates from the rows sent |

## Changes

1. **Text that is out of date.** Remove the three markers, and in rule 7 and
   `decisions.md:73` the settings and the condition on a deployment. Each row of
   the table of settings goes with its code (plans 3, 10, 11). Move the answered
   rows out of "Rulings needed"; 16 stay. Step 4 of the procedure changes only
   after the owner has agreed. +60 −150. With 11.1. Depends on nothing.
2. **Specs pull requests** as ordered above, each with prose, pseudocode, Lean
   and paper. Depends on nothing.
3. **Requirements that contradict the guide.** This change edits text only:
   EFFECT-17 and LABEL-55 (no fixed delay; none is built), XSPACE-6 ("the label
   of the row", not "the grant check"), and, once the owner has answered,
   DATA-57 (the owner of a space removes a statement if the pattern declares
   it). Remove the repeats LANG-24, EFFECT-2, XSPACE-42 and VIEW-28. The other
   texts change in the pull request that changes the code:

   | With | Requirement | New text |
   | --- | --- | --- |
   | 1.3 | LABEL-74 | A check that lacks an input ends with a fault, not with the reason `label` |
   | 3.4 | LABEL-98 | A press on a declared control can release a wished value |
   | 6.2a | EFFECT-46, LIFE-89 | The label of the request and the recipient decide, not a ceiling, also in `cf test` |
   | 6.5 | TOOL-8, TOOL-44 | A setting does not lower a label. The kernel decides from evidence |
   | 8.1 | LABEL-54 | An agent's session gets changes when a person's does |
   | 8.3 | FOLLOW-4 | The signature of the release decides, not the kind of session |
   | 8.7 | AGENT-33, AH-CFC-9 | No mode in which labels do not decide. Only an act outside the space needs a command |
   | 9.5 | EFFECT-58 | The receipt also holds in another space, which gets the bytes |
   | 10.4 | CLIENT-73, CLIENT-126 | A declared control in the pattern suffices, without a surface of the shell |
   | 11.6 | LABEL-103 | The template belongs to the handler's plan. No deployment policy admits it |

   REPLICA-38 stays until specs#143 says whether a device may keep rows; nothing
   is built. +40 −90. Depends on 1.
4. **Postponed: citations.** 60 of the 116 requirements of module 08 say what a
   label means. Each names its section, and the pull request lists them. One
   without a section goes into a table "No section yet" at the end, with the
   pull request that will say it, or "none". No specs pull request is opened for
   a requirement alone, and no code waits for this.
5. **One function chooses the rows for prediction.** Move the loop at
   `release.rs:531` into `Release::admits(world, key) -> bool`: existence joined
   with `row_membership`, each field through `project_field`, for the viewer and
   the display. Evidence in the header gives false. `Release::rows` calls it,
   and so does every place that chooses rows, which sends a row only if the
   answer is true: `local_rows`; the filter at `mod.rs:1662` and
   `prediction_rows`, whose tests of classes it replaces; `reader_rows` and
   `Demand::support`, until 5.7 removes them. The comparison of values at
   `bindings.rs:1445` stays as a second condition off a branch. It does not
   check labels: alone, it would let Ben's bytes depend on Ada's value. Answers
   are kept for each pair of label classes. _Tests_ call the function that
   chooses the rows and compare what it returns: a row with one field private to
   Ada, on a branch and on a page. In one pair of states the private field
   equals a shown field of the row, in the other it differs. Ben's bytes are the
   same, and Ben's page opens. An agent with a read grant gets the rows it gets
   today. _A person notices:_ on a branch, a page with such a row opens; a press
   that needs the row waits for the server, as elsewhere today. +220 −120.
   Depends on nothing. Worth doing whatever change 6 measures.
6. **The repeated check becomes a test, if the measurement says so.** First
   measure, with a local build that returns after the first loop of
   `Release::rows`: the processor time of the server for each delivered page and
   for each event, with and without the rest, for 1,000 rows and 20 recipients
   (`workloads/src/bin/load_test`; processor time from the operating system).
   Proposed limit: go on if the rest costs a fifth of the time of an event, or 4
   ms for one recipient, a quarter of a frame. Otherwise only give the refusal a
   reason. If it is done, everything after the first loop runs only under
   `CF_CHECK_LOADS`, where a refusal panics, as in `exec_core/window.rs:195`.
   `testgen/tests/paired.rs` covers handlers only: add delivery, where two
   states that differ in what the viewer may not read give equal bytes. One lane
   of continuous integration runs the server's tests with `CF_CHECK_LOADS`. The
   test at `exec/tests/execution.rs:4087` asks `admits`; the one at line 4160
   stays. Delete `Verified::read` and `Verified::event`, which only
   `server/tests/delegations.rs` calls. _A person notices:_ typing in a long
   list is faster. +350 −250. Depends on 5 and 1.5.
7. **Review.** Add `docs/specs/compiled-row-runtime/**`,
   `base/pattern-language/**` and `runtime/fuse/**` to
   `.claude/rules/runtime-layers.md`. Add to `skills/cf-review/SKILL.md`: "A new
   refusal names its section of CFC, or the resource and the number that it
   protects. Without either it is Blocking. A changed rule has a test with two
   people: one for whom the act works, and one who may not see the value."
   Depends on nothing.

## Stored data and running clients

Stored data and messages stay. A client handles a missing row already.

## Risks

After change 6, the server no longer catches a mistake in choosing rows.

## Specification

This plan is the list. When a specs pull request merges, its row and markers go.
