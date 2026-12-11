# Original-pattern parity for the local row workloads

The four workloads run from compiled sources. The examples below identify the
local counterpart to an original user action. Detailed audits link each action
to the original pattern tests and list the missing cases. Automated tests use
disposable stores. A separate local board holds the December 9 public capture.

## Paired behavior

| Workload                           | What works on the compiled runtime                                                                                                                                                                                                        | What remains different                                                                                                                                                |
| ---------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Lunch Poll](LUNCH-POLL-PARITY.md) | Join, cast, recast or clear a mark in the current round. The host can manage options and reset the round. Dated rounds and host-recorded visits follow the configured poll timezone.                                                      | Verified profiles, original host succession, and backdating and complete vote snapshots remain open.                                                                  |
| [FabriChat](FABRICHAT-PARITY.md)   | Open a room, admit a local member, send text or files, reply in a thread, edit your message, react and revoke a member. A member can select files before sending a message or reply.                                                      | Profile-backed membership offers, direct-message resolution, external file references and full original styling remain open.                                          |
| [Home](HOME-PARITY.md)             | Create and switch local profiles. Create, select, rename and favorite personal rooms, or favorite General. Admitted shared rooms can be selected, favorited and reopened by stable address. Revocation removes the room and its favorite. | The original host provisions managed spaces, profile identities, grants, a shared catalog and inboxes.                                                                |
| [Topics](TOPICS-PARITY.md)         | File and search topics, follow a numbered link and return to the current board. Read captured discussion, post, edit or retract your own local comments, and add or retract your own links. The board ranks by activity.                  | Archived comments retain their source attribution and are read-only. Source profile resolution, protected references and exact behavior on tied activity remain open. |

The [browser counterpart](../runtime/row-client/test/smoke.cjs) exercises the
controls named above. Starter screens render authored HTML. The independently
installed Checklist also uses the registered cf-input. Production CFC remains a
separate gate. The narrower local observer role blocks all writes for its
session, but a role cannot reproduce resource-specific grants.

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
