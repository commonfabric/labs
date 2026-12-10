# Original-pattern parity for the local row workloads

The comparisons here use synthetic identities and fresh local stores. The source
compiler emits the existing hosted plan for each workload. That check preserves
local wire and storage compatibility. The comparison with the original patterns
is a separate claim.

## Paired behavior

| Workload                                           | Original behavior and authority                                                                                                                                                                                                                     | Checked local counterpart                                                                                                                                                                                                                                                                                                                                                    | Missing or different                                                                                                                                                                                                                                       |
| -------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Lunch Poll](../patterns/apps/lunch-poll/main.tsx) | The viewer joins through a live, verified profile. Membership gates voting. A profile can cast one mark per option each day, recast a different mark, or withdraw by repeating the same color. A person with read access can watch the shared rank. | The join form and three color controls update marks and shared ranking in the browser. The [generated acceptance](../runtime/core/server/tests/lunch_poll_generated.py) checks ten synthetic voters, observed marks, rank, restart, and replay. The [observer acceptance](../runtime/core/server/tests/observer_session.py) checks public tally delivery and refused writes. | Actor IDs stand in for profile links and one fixed day. Host succession, administrative reset, option editing, badges, generated art, visits, and daily rollover are not represented.                                                                      |
| [FabriChat](../patterns/system/fabrichat/room.tsx) | Authorization comes from the room's grant and the resolved acting profile. Readers can view admitted messages. Writers compose and reply to a root in the room. A root can have a thread, while a reply cannot root another thread.                 | The browser opens General or an actor-scoped personal room, sends, opens a thread, and replies. [Native checks](../runtime/core/workloads/meaning.ts) refuse an unknown root and nesting a thread under a reply. [HTTP and SSE checks](../runtime/core/server/tests/view_subscription.py) enforce personal-room scoping.                                                     | General is a public fixture and personal rooms have one owner. Shared-room membership, direct offers, live profiles, quotes, windows, attachments, edits, tombstones, reactions, retitles, provider rows, and production grant changes have no equivalent. |
| [Home](../patterns/system/home/home.tsx)           | Home is provisioned for its owner. Profile lifecycle, managed spaces, catalogs, favorites, and inboxes have distinct trusted operations.                                                                                                            | The local profile form, personal room list, and activation link exercise actor-scoped values and route to a separate stored chat. The [HTTP acceptance](../runtime/core/server/tests/http_acceptance.py) checks other actors cannot see the profile or open the room, selection persists, and distinct rooms stay independent.                                               | Editing name and bio does not implement profile creation, pinning, selection, retirement, restoration, inbox adoption, shared catalogs, favorite tags, invitations, or host deletion.                                                                      |
| [Topics](../patterns/apps/topics/main.tsx)         | The board files a topic and allocates its permanent number atomically. The card window orders by activity and has an original SQL tie-break. Topic content and references respect profile authority and protected link reads.                       | The browser files a numbered topic and can add a public reference. [HTTP acceptance](../runtime/core/server/tests/http_acceptance.py) checks concurrent numbering and author-only reference writes. [Native meaning checks](../runtime/core/workloads/meaning.ts) check the latest-50 filing window and invalid target refusals.                                             | Filing order is the only activity order. Canonical profiles, comments, retract/restore, prose references, private backlinks, inaccessible link placeholders, and legacy topic migration have no equivalent.                                                |

The [browser counterpart](../runtime/row-client/test/smoke.cjs) exercises the
controls named above. Its native template adapter does not implement the
original custom components or production CFC. The narrower local observer role
blocks all writes for its session, but a role cannot reproduce resource-specific
grants.

## Original test inventory

The case audits cover [Lunch Poll](LUNCH-POLL-PARITY.md),
[FabriChat](FABRICHAT-PARITY.md), [Home](HOME-PARITY.md), and
[Topics](TOPICS-PARITY.md). The [lifecycle audit](LIFECYCLE-PARITY.md) records
what predecessor selection and atomic migration verify.

Run `deno run --allow-read row-patterns/parity-inventory.ts` from the repository
root to list the original unit and named browser-test files. The report marks
the files with a concrete partial counterpart. Every remaining file has no
cross-runtime counterpart in this local trial. A partial counterpart checks only
the named overlap and does not stand for all cases in the source file. The
report includes current files rather than freezing an old list of test names.
Browser integration files without the workload in their filename and downstream
consumers remain outside that discovery scope.

The original tests still run in the legacy runtime. A trial must exercise each
omitted authority or UI contract before it can claim the rewrite is equivalent.

Run the [paired acceptance command](check-parity.sh) to type-check the four
originals, run their selected tests under the legacy runtime, and verify the
compiled cases with plain JavaScript, native and WebAssembly evaluation, the
public HTTP API, and subscriptions. Pass `--browser` after the Playwright setup
in the [browser README](../runtime/row-client/README.md) to also run the
compiled controls in Chromium. The command uses disposable stores.
