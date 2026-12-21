---
status: historical
created: 2026-12-20
archived: 2026-12-20
reason: "Fixed-source browser replay, native checks and creation controls after the compiled row cutover."
---

# From a spec to a working pattern

On the same 92 compiled programs the combined build opened 15 more programs
and verified 17 more interactions. No previously verified render or interaction
was lost. The native checks held steady. The separate generation experiment
gave less evidence of improvement. More submissions compiled, but fewer met
all independent acceptance criteria.

## Replay the original programs

Astra, Sol and Terra each attempted 31 specs. One submission did not compile.
For each of the other 92 we kept the source, spec, recorded interaction and
independent tests fixed. We created fresh instances and opened the shell in
Chrome as the owner. A render required both desktop and mobile. An interaction
required a new visible outcome for the recorded steps. There was no new model
generation or visual judging during replay.

| Build | Rendered | Action verified | Failed | Unverified | Infrastructure |
| --- | ---: | ---: | ---: | ---: | ---: |
| Main at `de30587f5c` | 75 | 52 | 12 | 28 | 0 |
| Six changes at `72a1de8e95` | 86 | 60 | 13 | 19 | 0 |
| With handler, presence and array changes | 90 | 69 | 6 | 17 | 0 |
| Combined with `d079f84513` and the optional draft fix | 90 | 69 | 5 | 17 | 1 |

The last four columns partition the 92 attempts. A render can pass while an
action fails. An absent or ambiguous probe cannot earn interaction credit.
The last run used the updated browser driver. A cursor board reached the
browser runner limit waiting for an outcome in a guest. That observation
became an infrastructure result. It accounts for the change from six to
five failures. It does not count as a repair.

The independent native suites ran with seed 42. The raw result was 64 of 92.
Terra's rhythm pad suite lacked its required pair of secrecy assertions.
Excluding it left 63 passing suites out of 91. All 1,051 individual outcomes
matched the earlier run, including 920 passes.

## Separate generation from replay

We issued four tasks to each builder on two toolchains. These covered a
bookshop, shopping for meals, a recipe assistant and a lending desk.
Each of the 24 assignments got one submission, with local tools available in
the turn, the same examples and high reasoning. We ran independent tests on
compiled outputs. There was no repair turn, evolution step or visual judge.

| Check out of 12 assignments | Baseline | Six changes |
| --- | ---: | ---: |
| Native compilation | 10 | 12 |
| All builder checks | 8 | 8 |
| Same files rechecked with corrected JSX types | 8 | 11 |
| Independent tests passed | 9 | 10 |
| Independent acceptance including coverage | 5 | 2 |
| Rendered at both widths | 8 | 11 |
| Interaction verified | 4 | 7 |

The JSX row is a retrospective check. A program can pass its independent
assertions and still lack evidence for a goal, confidentiality or host
behavior. One submission per cell is too little to rank builders or isolate
the effect of a diagnostic. Keep all assigned tasks in the denominator
when comparing new generations.

## Locate the changes that mattered

- [Demand views](https://github.com/commonfabric/labs/pull/10698) and
  [array bindings](https://github.com/commonfabric/labs/pull/10707) let a
  directory view combine list data and model output. Seeing a request state
  alone cannot establish that a provider returned useful content.
- [Local edits](https://github.com/commonfabric/labs/pull/10700) and
  [handler inputs](https://github.com/commonfabric/labs/pull/10706) removed
  unnecessary dependencies. The handler change restored seven of eleven
  previously refused actions in a targeted comparison.
- [Presence views](https://github.com/commonfabric/labs/pull/10708) and
  [routing](https://github.com/commonfabric/labs/pull/10709) separated
  transient messages from stored columns. Together the presence and array
  changes restored four renders, two with verified actions.
- [Collection defaults](https://github.com/commonfabric/labs/pull/10703),
  [event types](https://github.com/commonfabric/labs/pull/10705) and
  [D16 diagnostics](https://github.com/commonfabric/labs/pull/10702) cover
  creation, type checking and feedback. The combined score includes changes
  on main and in the harness. It cannot assign each gain to one PR.
- The [evaluation harness](https://github.com/commonfabric/labs/pull/10699)
  separated native, render, interaction and visual evidence. Server readiness
  came from its listening event. The driver waited for shell and frame
  signals. A stopped runner counted as infrastructure. It never proved a
  missing outcome or triggered another submission.

## Check the starting records

We took six bookshops and six inventories from the two generation conditions.
The [first-open check](https://github.com/commonfabric/labs/pull/10712)
looked for all eight book titles or all five tools and both borrowers before
the first action, using the full native main text on both widths.

All 12 rendered and showed the requested text with matching creation inputs.
Withholding those records kept all 12 renders green. Two inventories lost
every tool and borrower on both widths. The check detected both. Seven
interactions passed with records and six without. Text alone cannot verify
the borrower associated with a particular tool.

A control exposed an error in how we supplied records. One register kept its
own catalog and used a separate empty ledger for later transactions. Sending
just the opening loans failed at creation. We repeated the experiment with
the same record type and audience, changing only the input declaration.

| Loan declaration | Omitted | Empty list | Two records |
| --- | --- | --- | --- |
| Required list | Accepted | Accepted | Accepted |
| Empty default | Accepted | Accepted | Invalid |

The compiler gave the empty default an array of row references. The
directory could not bind plain records there. We kept the two required lists
together as one fixture, used the field IDs from the installed entry
relations and left the pattern's own defaults intact. A saved result without
requested evidence cannot pass. A rejected build skips this check.

## Trace one submitted edit

In four separate controls we inspected signed browser events with the
repository's decoder. We kept the server fixed and varied the client.
The [optional input fix](https://github.com/commonfabric/labs/pull/10713)
removed an extra presence wrapper where the declared field expects text.
It retained both labels and left the pending browser state alone.

| Control | Session bytes before | After | Outcome |
| --- | ---: | ---: | --- |
| Direct optional reminder | 147 | 146 | Invalid became a visible post |
| Direct reminder with a default | 146 | 146 | Passed both |
| Original guarded reminder | 46 | 46 | Sent undefined and was refused |
| Confidential inventory selection | 0 | 0 | No field reached the server |

The direct controls did not count toward the 92 programs. Removing only the
read of the previous inventory selection let the choice succeed. Changing
the selection type alone did not. The client fallback sent only public
values. The server required every observed session input. The narrow encoding
fix could not supply a missing field. A follow-up needs to preserve the
confidentiality of the selection and the evidence behind the action.

## Separate membership from handler inputs

We repeated the studio booking and lunch poll as the same owner. The named
collaborators had no space membership, then reader access, then their intended
roles. The same two actions failed under all three conditions. We changed
the programs only in separate diagnostic copies.

In the studio, narrowing the day editor's declared state to the day let
that edit through. The end hour then failed. Narrowing both editors produced
the expected Tuesday lock from 08:00 to 11:00. Adding a single unused,
required principal reproduced the first failure before any gesture reached
the server. Other controls added a defaulted boolean, a private note list,
the shared slot list, a private draft or another session field. All five
passed. The larger declarations reached the module limit. We removed the
same presentation attributes in each arm and checked that the broad state
still failed.

The compiler retained required state. The browser could not establish
whether an omitted binding was initialized. A local editor should declare
only what it uses. A general repair must preserve the refusal for a genuinely
missing input and keep local edits in the tab.

The poll's selection committed. The next action sent 88 bytes of session
input and failed validation for the favorite. We kept the voter guard and
passed the displayed selection directly to a handler that validated it.
An optional favorite still failed before dispatch. With a required favorite,
the vote committed and the owner closed voting. The screen showed one vote
for Kite Courtyard, zero vetoes and the button to reopen voting. A required
argument changes the event contract. This result did not change the original
score.

## Count the uses of guests

Of 23 programs using guests, 21 mounted a frame on both widths. The
remaining two were the recipe and cursor board. Fifteen programs used Web
Audio, eight used canvas, four contained inline SVG and three captured
pointers. The groups overlap. None depended solely on a packaged SVG.

A separate native control used static SVG inside a button, changed the
button position and faded nested elements. Chrome showed repeatable movement
and glow on desktop and mobile. That makes the two night skies candidates
for a native implementation. We did not port either complete program.
A relative image path compiled but returned HTTP 404 in the shell. A
packaged image alone cannot play timed notes, capture a drag or run a
continuous radar sweep.

## Decisions for the next measurements

1. Use a positive edit, an unauthorized edit and an edit from a second tab
   to distinguish a missing value, an undefined value and a refusal. Keep the
   [one-tab model proposal](https://github.com/commonfabric/labs/pull/10701)
   separate. It describes local computation and fresh confirmation. It does
   not authorize sending drafts to a hosted provider.
2. Exercise the bulletin with paired trusted actions and inspect what each
   button discloses. Observe the result from an independent viewer. Test
   the two care handover peers separately.
3. Check a conditional guest when the action that needs it runs. The recipe
   assistant opened natively and mounted its timer only while a request was
   pending. The first-open assertion expected the frame too early. The other
   missing frame, a cursor board, also reported a policy refusal. Keep both
   scores until a revised protocol has a matched baseline.
4. Keep native controls around the smallest necessary guest. Static SVG in
   JSX already works. The compiled language lacks a packaged native image
   reference through `dataFile()`. A moving drawing, a drag preview and a
   synchronized audio clock need distinct acceptance tests.
5. Repeat the matched generation experiment after fixing confirmed failures.
   Hold the prompts, examples, judge, seed, repair allowance and starting
   records constant. Count behavior and privacy gaps even when every test
   that an evaluator supplied passed.
