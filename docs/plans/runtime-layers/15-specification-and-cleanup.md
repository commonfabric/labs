# Each rule about labels is written once, and each check runs once

The CFC specification says what a label means, and the runtime's specification
cites it. One check decides which rows reach a browser. This plan collects what
plans 1 to 14 ask of both. "3.4" means change 4 of plan 3.

**Decided by the owner:** marked code that carries out a ruling of the owner may
land while the pull request in `commonfabric/specs` that states the ruling is
open. "Ruled" means a message of the owner that names the outcome. While a
question about labels has no answer, code adds no new refusal, and people keep
doing what they can do. Step 4 of [the
procedure](../../development/cfc-spec-correspondence.md) says both.

## Today

**Markers.** 35 of the 60 permitted `SPEC-PENDING` markers are in use, 25 for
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

**One function chooses the rows for prediction**, `Admission::admits`
(`exec/src/client/release.rs`). A row goes to the browser only if the viewer and
the display may read its existence and each of its fields, with the label that
the plan declares, and also if the row lacks the field. Each kind of page first
chooses which rows it needs. On the page of a space's root, those are the rows
whose values the page shows. On a branch, they are the rows of the page's own
inputs and those that they refer to, without the ones that lead to a withheld
row.

Three places send rows that the page itself needs. `reader_rows` sends the
single rows that the inputs of the page are bound to, and `Demand::support` the
rows that a sent row refers to. Both choose by partition and owner. The browser
cannot decode the page without these rows, so leaving one out closes the page
too, and `Release::rows` stays the only check of their labels until the server
sends no rows for them. It checks the fields that a row has. So on these two
paths a page opens while a row lacks its private field, and is refused once the
row has one: its reader learns that there is a value, and not which one. Change 7
of plan 5 ends that. `editor_rows` sends only the fields that a control shows.

## Target

### Changes to the CFC specification, in order

A to G are new, and A is written. The first six serve the changes that give
people the most. B and F come next, because 10.2 and 8.9 land early. The others
are written when their plan starts.

| | Pull request | What it has to say | Carried out by |
| --- | --- | --- | --- |
| 1 | specs#172, open | Following a link is the person's act | LABEL-109 for typed links, 14.3 |
| 2 | specs#161, one option to choose | Only the person concerned may read the answer that they may not read a value | 1.5 for `isRefused` |
| 3 | specs#157, as it is | A release removes a clause only if it covers every alternative | 3.2 |
| 4 | specs#158, as it is | A press on a declared control publishes what the control showed, without an endorsement. The audience of a field without readers is the members of its space, and a member of X may lift `Space(X)` | 3.2, 3.4 |
| 5 | A: specs#173, open | A field without readers has the label of its space, which no write changes. A value keeps its label. What decided a write has to fit. A declaration that names the acting person is bound at the write. Still to add: a space fits another one if everybody who reads the second reads the first (plan 2) | 2.5, 2.5b, 13.1 |
| 6 | specs#166, amended | One statement for every service, not only models. Typed text has the readers of its field | 6.2a, 6.5, 6.6 |
| 7 | E | A refused list withholds its place and not the page (§8.17.2) | 1.6 |
| 8 | specs#50, one sentence | The runtime names no second author for an unchanged value | 4.2 for `attest`, 4.3 |
| 9 | B | Members change by a press that showed person, role and space, or by what F accepts. An event may come from a person without a role if the code declares it | 10.2, 10.5 |
| 10 | F | An agent's statement is evidence that its person asked for an act. It can release what the agent read, for now, with a reason, although §3.8.4 asks for more. It also releases that the agent acted, for this one act, and is accepted with an act that is not an event. It is weaker than a command, and the person's policy says for which acts it is enough (text in plan 8; §3.8.4, §4.9.6, §18.3.6) | 8.9 |
| 11 | specs#169, amended | A declared control gives a command, also for acts outside the space | 8.5, 8.6, 8.8 |
| 12 | D | The label of a saved revision, the clause that names it on what it writes, and the evidence that a restored value keeps | 11.8, 11.11 |
| 13 | C | A signed statement that a server carries is evidence of the acting person. How long a membership answer holds. Opening an embedded address tells its server | 9.6 |
| 14 | G | A space answers only people who have a role in it. An entry in its member list can name a group. The fact that admitted a write is part of what decided it, and joining releases it ([plan 16](16-groups.md)) | 16.1, 16.3 to 16.9 |

Most changes follow specs#158, so it states only what 3.2 and 3.4 need.
specs#157 is based on `codex/cfc-chain-proofs`, not on `main`; its author says
whether it can move. The code conforms to specs#165 already. specs#168 uses the
gate of A and follows it.

Each pull request has one marker, at the function of the kernel that decides.
Change 1 frees three, and the merge of specs#126 frees 25. A change of what CFC
decides that carries out no ruling still waits for one. The repair of a leak
that CFC already forbids needs neither a ruling nor a marker.

### Checks

| Check | Afterwards |
| --- | --- |
| Rows for prediction | One function, `Admission::admits`, wherever they are chosen |
| Labels of the page | `views::check`. With change 5 of plan 1 it withholds one value and not the page, so `Frame::releasing` goes |
| `Release::rows`, first loop: partition, expiry, scope, evidence in the header, and `used` for `check_table` | Stays and always runs |
| `may_hold`: what an event left in the tab | Stays. Nothing else checks these values |
| The rest of `Release::rows` | Under `CF_CHECK_LOADS`, if change 6 is done. It asserts that every row sent for prediction passes `Admission::admits`, and that the scene evaluates from the rows sent |

## Changes

1. **Text that is out of date.** Remove the three markers, and in rule 7 and
   `decisions.md:73` the settings and the condition on a deployment. Each row of
   the table of settings goes with its code (plans 3, 10, 11). Move the answered
   rows out of "Rulings needed"; 16 stay.  +60 −150. With 11.1. Depends on
   nothing.
2. **Specs pull requests** as ordered above, each with prose, pseudocode, Lean
   and paper. Depends on nothing.
3. **Requirements that contradict the guide.** This change edits text only:
   EFFECT-17 and LABEL-55 (no fixed delay; none is built), XSPACE-6 ("the role
   of the viewer in the space, and the label of the row", not "the grant
   check"), and DATA-57 (the owner of a space removes a statement if the pattern
   declares it). Remove the repeats LANG-24, EFFECT-2, XSPACE-42 and VIEW-28.
   The other texts change in the pull request that changes the code:

   | With | Requirement | New text |
   | --- | --- | --- |
   | 1.3 | LABEL-74 | A check that lacks an input ends with a fault, not with the reason `label` |
   | 3.4 | LABEL-98 | A press on a declared control can release a wished value |
   | 5.12 | T-EFFECT-20 | A reader can upload a file, and the commit that stores the reference decides |
   | 6.2a | EFFECT-46, LIFE-89 | The label of the request and the recipient decide, not a ceiling, also in `cf test` |
   | 6.5 | TOOL-8, TOOL-44 | A setting does not lower a label. The kernel decides from evidence |
   | 8.1 | LABEL-54 | An agent's session gets changes when a person's does |
   | 8.3 | FOLLOW-4 | The signature of the release decides, not the kind of session |
   | 8.7 | AGENT-33, AH-CFC-9 | No mode in which labels do not decide. Only an act outside the space needs a command |
   | 8.7 | AGENT-30, 39, 49 and 55, AH-TOOL-4, T-AGENT-4, 7 and 19 | As plan 8 says under Specification |
   | 8.11 | TOOL-17 and 18 | Each outcome of a call has a label, also a refusal |
   | 8.12 | TOOL-20, TOOL-48 to 50 | An agent lists what its person sees. A skill belongs to the person |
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
5. This change has landed. "Today" describes the result.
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
   list is faster. +350 −250. Depends on 1.5.
7. **Review.** Add `docs/specs/compiled-row-runtime/**`,
   `base/pattern-language/**` and `runtime/fuse/**` to
   `.claude/rules/runtime-layers.md`. Add to `skills/cf-review/SKILL.md`: "A new
   refusal names its section of CFC, or the resource and the number that it
   protects. Without either it is Blocking. A changed rule has a test with two
   people: one for whom the act works, and one who may not see the value."
   Depends on nothing.

8. **Remove the second engine for rules.** `Engine` in
   `exec/src/rules/scheduler.rs` runs rules on its own terms, and a search finds
   only `runtime/core/tests/across_spaces/native.rs` as its user. Check that,
   move what the test covers to `live_multi_space.rs`, and delete it with
   `trigger.rs`. Two documents name `trigger.rs` and change with it: the entry
   "Events" of the conformance statement, which then describes the engine of the
   server, and the first table of [plan 4](04-passing-on.md). Depends on
   nothing.

## Stored data and running clients

Stored data and messages stay. A client handles a missing row already.

## Risks

After change 6, the server no longer catches a mistake in choosing rows.

## Specification

This plan is the list. When a specs pull request merges, its row and markers go.
