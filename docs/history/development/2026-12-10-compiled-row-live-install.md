---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record of first-time installation of a fifth compiled pattern in a running server and of an offline populated-space upgrade."
---

# Installing a fifth authored pattern after startup

The four demo workloads were compiled at Cargo build time. This made them usable
before we had an installation service and preserved their original plan
digests. It also hid an architectural gap. SERVER-5 describes installing a plan
once and addressing it afterward. SERVER-6 requires a host independent of
pattern identifiers. We moved a first-time independent install ahead of more
work polishing the four demos.

A private Unix socket accepted a compiler artifact. Filesystem access to its
operator directory authorized installation. The browser's public HTTP listener
had no installation route. The operator tool compiled a TypeScript module and
its field lock, then sent the plan, its source and its display metadata. The
existing evaluator verified the executable plan. The store wrote the artifact,
initial rows and required indexes together. Three concurrent installs of the
same artifact yielded one new installation. A conflicting or unverifiable
artifact was refused.

Checklist was authored in a separate sample directory. After startup the test
compiled its source and installed it. The running server's catalog grew from
four to five. The generic browser loaded the new view and verb controls from the
descriptor. A writer added and checked an item. A separate reader saw both
updates and retained the result after a reload. Restarting the host retained
the pattern, data and plan digest.

We then upgraded the interactive host once to add the operator listener. Before
and after that upgrade it held four sessions, four workload partitions,
26 rows and 16 receipts. The live Checklist installation itself kept the server
PID and executable constant. Its plan SHA-256 was
`a22b1b0b4df3095d53468cfcbf66cb26bde21f3c43346c5ff8ed6d26310a33fd`.
We left interaction data in the disposable test store so the user's new
checklist could start empty.

The four built-ins still have specialized host and rendering code. The fifth
exercised first-time runtime installation, verification, persistence and
generated scalar forms. General compiled JSX templates and removal of the
built-in special cases are further work. The plan entry for checked input
types in the IR is also open. In this version the compiler's display metadata
supplies the form's scalar type hints and the verified instructions enforce
execution.

## Upgrading a populated space

A separate operator operation changed a compatible plan on a stopped
space with exclusive writer ownership. It refused incompatible or unverified
changes and retained retired field values under their issuer. A forced
mid-transaction failure preserved the old rows, lock and digest. A second run
succeeded. The new plan survived reopening the store. An upgrade of 100,000
rows across two scopes took 1.602 seconds in one local debug run. Twelve real
votes committed on a peer space during the change, the slowest in 4.183 ms.
The upgraded space itself was offline. These measurements do not establish
the online migration target.

An Ubuntu check exposed another implementation difference. Its SQLite build
needed the application's registered FTS tokenizer to check an indexed
database's integrity. We reproduced the failure on SQLite 3.46.0. The backup
tool now uses the matching native server binary to open the image read-only,
register the tokenizer and run the physical integrity and foreign-key checks.
