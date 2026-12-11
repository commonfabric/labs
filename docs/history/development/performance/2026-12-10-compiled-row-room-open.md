---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record paired cold room measurements, room directory parity, stable application identities, and scheduling evidence."
---

# Opening a parked FabriChat room

Chromium took several network round trips to discover JavaScript before the
composer accepted input. On a fresh named-room navigation, the entry script
had to arrive before its static dependencies, then the address parser. After
the authorized first response, the installed renderer loaded and only then
requested the presentation adapter. The fix let the browser discover the
static dependencies with the shell. The address parser was requested only on
a named route. The startup catalog identified which renderer code to fetch
in parallel with the authorized first response. The descriptor still decided
which renderer ran. Private data and room attachments were never prefetched.

The comparison used two standalone packages built from the same source tree
except for those loading changes. Each sample reopened a parked SQLite space,
used a fresh Chromium profile with an existing writer cookie, opened the
connection through the 50 ms M0 socket relay, and entered text in the named
room. The draft stayed unsent. The test checked the viewer and latest message.
Both packages ran on the same local Apple M5 Max. For each row count, four
blocks of ten navigations ran in baseline, changed, changed, baseline order.
The median uses the midpoint of the two middle samples and p95 uses nearest
rank. All times below are milliseconds from navigation.

| Room messages | Package | Composer enabled and focused, median / p95 | First trusted input, median / p95 |
| ---: | --- | ---: | ---: |
| 30 | Baseline | 495.1 / 696.1 | 502.1 / 703.2 |
| 30 | Parallel module loading | 263.7 / 282.5 | 269.8 / 289.7 |
| 120 | Baseline | 469.0 / 547.5 | 475.6 / 553.8 |
| 120 | Parallel module loading | 245.3 / 421.9 | 252.1 / 428.8 |

In the first 30-message changed sample the parser, static dependencies, CSS
and entry script all started at 59 ms. Both renderer modules started at 130
ms and the first API read at 131 ms. It finished at 246 ms. The target
median is 250 ms and p95 is 500 ms. Both changed medians for trusted input
exceeded the target. The trials omitted original author badges, embedded
pattern messages, full CFC and reference hardware. They did not qualify the
production cold-open gate.

## Other decisions in this build

FabriChat's Files disclosure read a room-scoped metadata directory on demand.
It included attachments from closed reply threads and checked membership
again on download. Removing a member cleared the visible directory even when
an earlier response arrived late. The display-only upgrade moved the FabriChat
lock from revision 6 to 7. Standalone file entries, renames and removals from
the original file store remained open.

Two readers of an installed public view shared one prepared result. A writer
used a separate result. When one class lost its last subscriber it parked
without dropping the other class. Unrelated writes preserved both input
positions. A relevant change during parking forced recomputation on return.
Private views still required a fresh authorized read. Demand from rules and
downstream views remained open.

The field lock gained a permanent identity for each keyed child application.
An explicit adoption used the identity bytes already attached to the
installed child's handles and sparse state. A later explicit rename preserved
that state, the old token and the durable receipts through reopen. Compiler
and host both rejected ambiguous or inconsistent mappings. The tested rename
covered the child module and its declaration.

With four shared writer slots, the hot space already had at most one waiter
in the queue. The problem was how long it could keep its turn. A sequence of
prefetched requests could include several SQLite transactions for different
workloads. Returning the slot after each transaction let a queued neighbor
run before the hot space's next transaction. A deterministic test observed
this ordering even when a client had discarded its reply. The final 93-space
mixed-workload run measured quiet p95 at 91.64 ms idle and 119.85 ms busy.
The largest neighbor ratio was 1.88×. Repetitions on the previous and changed
executables overlapped. Only the ordering bound was established.
