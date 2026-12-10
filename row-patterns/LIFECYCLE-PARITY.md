# Local plan lifecycle verification

## M11.1 Retention and recovery

The local store retains the event receipt, prior row values, and plan version
boundary after a cutover. The release catalog may retain an exact predecessor
artifact under its digest. A restarted host selects that predecessor for an
existing database with that installed digest. An active cutover takes
precedence, and a mixed or unknown digest is refused for workloads that carry
predecessors. This keeps existing stores readable while a fresh database uses
the latest compiled source.

The restart, fork/undo, and prior-value tests concern the compiled row journal.
They do not establish retention of legacy Common Fabric Cells, owned site state
for an arbitrary replacement, or conversion of old profile grants, invites or
labels. A rollback across an incompatible completed cutover requires rehearsal
of the saved copy and source policy.

## M11.2 Atomic upgrade

The [Lunch Poll rehearsal](../runtime/core/server/tests/lunch_poll_upgrade.py)
runs the predecessor through the normal HTTP server, reopens it using the new
binary, and applies the packaged v3 candidate to a disposable copy. The
transaction upgrades every scope of the target workload, leaves active rows
unchanged for the additive event, and preserves historical receipts. The
predecessor remains available for decoding metadata after cutover.

The [native cutover suite](../runtime/core/server/src/store/upgrade_tests.rs)
rewrites 100,000 rows across two scopes, preserves issuer attribution with
retired values, and publishes neither rows, history nor plan after an injected
failure. A separately owned peer database can vote while the target writer holds
the upgrade transaction. That overlap is not an online migration of the target
store. The target requires exclusive writer ownership.

The operator accepts a typed default, a stable field rename and retirement for
its verified subset. A narrow additive verb may only delete a single actor-owned
row in an unlabeled database. The verifier refuses a replacement of an existing
event body, relation authority, template layout affecting row shape, or a change
that would renumber a stable declaration. General labeled migration, arbitrary
site replacement and simultaneous old/new writes in the same target store remain
outside this path.
