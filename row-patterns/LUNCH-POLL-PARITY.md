# Lunch Poll original test audit

The compiled fixture uses authenticated local actors. The original uses resolved
profile cells, a host claim, and the poll's local calendar.

| Original suite                                                                              | Checked overlap                                                                                                                                                                                                                          | Outstanding original contract                                                                                                                                                                                                                                                                                                |
| ------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [main](../patterns/apps/lunch-poll/main.test.tsx)                                           | HTTP oracle checks first join, pre-join and outsider refusal, immutable repeat join, same-name actor separation, cast, yellow/red recast, and identical-color withdrawal. Compiled visits preserve the selected place’s recorded totals. | Profile-cell identity and name-only claim denial, host acquisition and retention, empty-board actions, physical deletion of every other voter’s stored mark during option removal, separate clear-my-vote and reset verbs, vote swatches and their accessibility labels, legacy images, full visit snapshots and backdating. |
| [multi-user](../patterns/apps/lunch-poll/multi-user.test.tsx)                               | HTTP and browser check an unjoined viewer, each actor's own mark, and both votes in the shared tally.                                                                                                                                    | First member becomes host, host-only add, publication of the new option, host transfer and the deposed-host state.                                                                                                                                                                                                           |
| [participant identity card](../patterns/apps/lunch-poll/participant-identity-card.test.tsx) | HTTP checks immutable repeat registration and two same-name sessions.                                                                                                                                                                    | Live profile links, missing/renamed/late-resolved/late-document profiles, setup and identity cards and host transfer.                                                                                                                                                                                                        |
| [poll option card](../patterns/apps/lunch-poll/poll-option-card.test.tsx)                   | Chromium exercises real option controls, visible rank, selected mark, a dedicated clear control and the visit button.                                                                                                                    | Missing/zero rank placeholders, exact original control payloads, keep-art behavior and exact original confirmation markup.                                                                                                                                                                                                   |
| [host controls](../patterns/apps/lunch-poll/host-controls.test.tsx)                         | Host-only option management and visit record/removal, unknown visit refusal, and frozen counts.                                                                                                                                          | Backdating, whole-log clear, and confirm/cancel for reset.                                                                                                                                                                                                                                                                   |
| [day rollover](../patterns/apps/lunch-poll/day-rollover.test.tsx)                           | Native/Wasm and the period rehearsal cover dated marks and rollover.                                                                                                                                                                     | The original clock wish and its profile-scoped vote cells.                                                                                                                                                                                                                                                                   |
| [lunch stats](../patterns/apps/lunch-poll/lunch-stats.test.tsx)                             | Frozen visit totals keep the selected option’s yellow and exclude another option’s red.                                                                                                                                                  | Cumulative per-place rankings and attributed full-board snapshots.                                                                                                                                                                                                                                                           |
| [generated art](../patterns/apps/lunch-poll/generated-art.test.tsx)                         | None.                                                                                                                                                                                                                                    | Empty/gated fallbacks, generated URL size/title, fetch lifecycle, stored images, overlays, and URL safety.                                                                                                                                                                                                                   |
| [art sync](../patterns/apps/lunch-poll/art-sync.test.tsx)                                   | None.                                                                                                                                                                                                                                    | Add an option, generate an overlay, keep it on the option and render the stored art again.                                                                                                                                                                                                                                   |
| [read cost](../patterns/apps/lunch-poll/read-cost.test.tsx)                                 | None at a matched scale.                                                                                                                                                                                                                 | Preseeded population, legacy full-card rendering and totals after edit, and the populated read budget.                                                                                                                                                                                                                       |
| [voter index](../patterns/apps/lunch-poll/voter-index.test.ts)                              | None.                                                                                                                                                                                                                                    | Profile equality across aliases, collisions, unkeyable referents, lazy indexing and comparison limits.                                                                                                                                                                                                                       |
| [browser vote](../patterns/integration/lunch-poll-vote.test.ts)                             | Chromium and HTTP corroborate two actors' same-option marks and a second option's independent tally.                                                                                                                                     | Profile setup and exact original control labels.                                                                                                                                                                                                                                                                             |
| [keyed votes](../patterns/integration/lunch-poll-keyed-votes.test.ts)                       | The native batch test compares 100 queued votes to serial execution, and HTTP/SSE check visible convergence and own marks.                                                                                                               | Computable legacy profile-cell addresses and optimistic-write revert counts. SQLite admission uses a different conflict protocol.                                                                                                                                                                                            |
| [diagnostics](../patterns/integration/lunch-poll-diagnose.test.ts)                          | None.                                                                                                                                                                                                                                    | Legacy production presets, invalid-case rejection, profile-link and scope names, and source/handler/sink provenance.                                                                                                                                                                                                         |
| [read-scale fixtures](../patterns/integration/fixtures/lunch-poll-read-scale/)              | None at a matched scale.                                                                                                                                                                                                                 | Read-capture calibration, clock-tick invalidation, preseeded profiles and the 296/1,184-vote snapshots.                                                                                                                                                                                                                      |

The [generated harness](../runtime/core/server/tests/lunch_poll_generated.py)
computes its expectations independently in disposable stores. It restarts the
server, retries an already committed request, and checks that a second option
vote leaves the first in place. The
[browser smoke](../runtime/row-client/test/smoke.cjs) and
[batch suite](../runtime/core/server/src/store/lunch_batch_tests.rs) cover their
respective entry points.

## Imported option card

The playable poll composes an imported
[option card](playable/lunch-poll-option-card.child.tsx) for every ranked
option, following the
[original option card](../patterns/apps/lunch-poll/poll-option-card.tsx). Both
take the parent view and forward parent-owned voting and host actions. The
compiled card binds Like, Neutral, Rule out, Clear my vote, We went here and
confirmed option removal using the current option key. The parent still owns day
and round validation, issuer-specific marks and host authority. The card keeps
the existing rendered layout, rank and accessible labels. Generated art,
profile-linked swatches and the original legacy component's unranked placeholder
remain separate contracts.

The executable plan is unchanged by the extracted card and its button activation
declarations. A previously cut-over V7 store can advance its presentation and
source lock to revision 12 through the stopped command:

```sh
commonfabric-row-server --upgrade-workload DATABASE lunch_poll
```

Use the new package and a stopped database. A V7 store without a recorded
cutover already uses the package's matching executable and its current display
on open. Earlier executable versions retain their normal predecessor chain. The
[rehearsal](../runtime/core/server/tests/lunch_card.py) runs the upgrade from a
persisted inline V7 through the retained revision 11 card, then revision 12. It
keeps rows and exact receipts, and exercises forwarded child actions with two
independent Chromium sessions. The authored confirmation buttons for option
removal, visit removal, host claim, and vote reset require trusted browser
activation. Server authorization continues to check the host role.

## Ballot layout and ordering

The compact Lunch screen follows the original white question and calendar
header, amber join panel, green winner card, numbered single-column ballot and
blue host controls. It shows actual local participant names and the current
tally total. On small screens the workspace links, status and source link use
less vertical space. The ranked overview is an explicit disclosure to keep the
ballot actionable on a phone. The original keeps this overview open. History
follows the ballot and appears only when it has entries. Visit dates display the
stored day as a civil date.

The compiled template uses the existing ranked and insertion-order projections.
`rankedRows` verifies that both are keyed array projections. It preserves the
original ranked position and uses the durable option key to render each card in
the insertion order. A missing or mismatched order leaves all ranked rows in
their existing rank order. It never rekeys a card from a title or a list index.
Revoting changes the winner and rank without moving the ballot controls.

The stopped display-only upgrade advances V7 through the retained revision 12 to
revision 13. The executable digest and stable field identities are unchanged.
The browser rehearsal covers host controls, three labeled vote colors at 320 px,
keyboard recasting, exact own-vote clearing, observer and zero-option rendering,
and rank movement with stable ballot nodes.

The original profile-backed join, profile links and named vote swatches use
authority and data the compiled projection does not carry. Names here are roster
snapshots. Cuisine thumbnails are generated and only an explicit host keep
action makes them shared. This layout has no stored image or approved
image-generation binding. It renders each option without an image.

## Host option removal

The host can confirm removing an active option. The compiled handler deletes
that option from the writer-owned relation and does not access the issuer-owned
vote relation during the event. The source restricts every published vote
projection to existing option keys. Current marks, rank, and tallies therefore
lose the option while other options keep their votes. Recasts against a removed
key fail admission. Replaying an old cast receipt cannot put the option or its
mark back into the view. Added options take newly allocated durable IDs.

The original [handler](../patterns/apps/lunch-poll/main.tsx) has storage
authority to erase other participants' vote entities and removes them in the
same turn. The local compiled plan preserves those issuer statements. The
[stopped upgrade rehearsal](../runtime/core/server/tests/lunch_poll_remove.py)
checks the stored issuer rows, the authorized and refused events, exact
receipts, and two viewers across a restart. It upgrades without rewriting rows.
The browser confirms a removal through the host disclosure and checks that a
non-host does not see the control. The option ID becomes unavailable to votes
and is never assigned to a new option. The host is a local actor, while the
original authorizes a resolved profile in its space.

## Visit history

The host's **We went here** control records an active option by stable ID. The
authored handler checks the current host claim and reads the admitted poll day
and round in the same turn. It stores the option title and three per-place vote
totals at that instant. A vote for another option cannot contribute to those
totals. Later voting, resets, edits and removal of the source option leave the
saved title and counts intact. Other participants see the same **Recently
eaten** list and cannot record or remove a visit. The host opens a confirmation
before removing a visit.

The list shows the last eight recordings with dates in the poll's configured
timezone. Storage holds up to 200 visits. At capacity the host can remove an
entry before adding another. The original instead evicts the oldest visit,
accepts typed or backdated visits, can clear the whole log, stores every
attributed vote snapshot, and totals the top five places across visits. Those
behaviors and profile-linked authorship are still open. The compiled list
preserves the selected place's aggregate, without preserving individual voter
references.

The
[stopped upgrade and browser acceptance](../runtime/core/server/tests/lunch_visits.py)
keeps existing V6 ballots and receipts, checks denied and unknown options, tests
two independent browser identities and timezones, and observes the saved counts
and removal live. The upgrade adds an empty visits relation.

## Reset and day rollover

The original clears all vote entities on a host reset and derives its local
calendar day from a shared clock wish. A later day hides old marks, and a
same-color click on a stale mark counts as a new cast. The compiled host reset
advances the round in the same transaction that authorizes the host. Casts and
withdrawals operate on issuer-owned keys that include the option, the voting
day, and the round. The visible poll includes only the current day and round. A
concurrent reset and cast follow native commit order.

Each compiled poll uses midnight in its declared IANA timezone and defaults to
UTC. The stopped operator can declare its timezone before the first observation
or V5 ballot carry. The recovery journal retains the selection, including after
a backup restore. A live calendar cannot be retimed. The server uses bundled
IANA data and prevents a backwards clock correction from reopening a previous
voting day. It records the chosen day on first admission and supplies the same
date to its native view and Wasm prediction. An open subscription receives the
new view within the minute clock check.

The stopped V5 upgrade carries active-option undated marks into round zero on
the poll's configured migration day. It keeps the source rows and issuer
identities, with original cast dates unknown. Separate provenance records the
compatibility day and whether a live cast superseded that mark. Removed options
are excluded. Carried votes expire at the next voting day or on reset.

The [period rehearsal](../runtime/core/server/tests/lunch_poll_period.py) checks
Pacific configured before the V5 carry, an independent Tokyo poll, first-day
carry, reset and recast across two actors, a racing reset and cast, and replay
after backup restore. The JavaScript/native/Wasm fixture advances an otherwise
unchanged poll across injected days. Native clock tests exercise both Pacific
daylight-saving transitions and a backwards clock correction.

The dated header, host marker, top choice and option cards mirror the original
layout. The compiled option cards remain sorted by rank. Original insertion
order, cuisine artwork, participant swatches and full visit parity remain
separate contracts.

The legacy run passed 116 pattern assertions. The helper suite is a standard
Deno unit test and passed ten checks when run through Deno instead of the
pattern compiler. The original diagnose and keyed-vote runner passed 19 checks.
These results describe the legacy side of the comparison.
