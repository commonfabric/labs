---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the boundary between editable public topic links and imported evidence, the limits of browser activation, and the cross-space migration measurement."
---

# Public topic links, trusted controls and migration fairness

The Topics snapshot already contained links with no local author to authorize
a retraction. The compiled pattern keeps those records intact and appends
new links as statements attributed to a local session. The original four link
kinds are available. Another writer can add a link to the same topic and
cannot retract the first writer’s link. The view reads up to 51 records from
a keyed index to show the newest 50 and report whether more exist. The query
took 317 SQLite virtual-machine steps before and after adding 64 links to a
different topic.

The first browser activation implementation chose controls by the workload
and verb names. That broke the authoring contract under a rename. The
candidate instead carries the author's activation requirement in the verified
button template. Chromium exercised pointer and keyboard activation and
rejected a synthetic click on marked controls. A browser check alone gives
the server no evidence about which text, recipient or operation the user saw.
Reviewing the original FabriChat exposed a second gap. Its reviewed action
bindings and its message-body authorship display each need an equivalent
in the compiled client and server.

The migration case in T-SERVER-2 requires a measurement in every other open
space. The first trial sampled the initial part of the migration. The second
spaced its samples across the run. Four HTTP clients sent durable Lunch Poll
votes in 92 warmed spaces while a 93rd migrated 500,000 Integer rows.
Each neighbor had 24 measured votes during migration and 12 control votes
on each side. The first round spanned rows 0 to 2,880 and the last spanned
479,604 to 483,471. The largest per-neighbor p95 ratio was 1.51×, from
64.90 to 98.23 ms. The migration completed in 7,876 turns with zero dirty
rows to recheck. The largest measured pre-commit interval was 4.24 ms and
cutover took 11.02 ms. The host had 20 OS threads before warming the spaces,
24 after warming and 25 after the run. This local debug run leaves the
full-fuel event case and reference-machine qualification open.
