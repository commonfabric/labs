---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Local matched storage comparison for the compiled row fork before Gate A."
---

# Indexed rows and identifier-only documents on four compiled workloads

This local trial isolates storage under the four authored compiled plans.
Each arm received the same event IDs, arguments, actors, and authorization
roles. The indexed arm stores relation and key as indexed columns. The document
arm stores one encoded document per entity with an identifier-only index.
Both use SQLite WAL, synchronous FULL, fullfsync enabled and automatic WAL
checkpoints disabled. Each accepted timed event fired one SQLite commit hook.
A read-only actor's write returned `refused` in both arms, and readers could
see no writer profile in Home. The test checked each timed result against a
separate full recomputation and checked final stored state in both databases.

The fixture replayed the plans' own handlers. Lunch Poll seeds ten joined
voters and ten menu options and alternates two marks on one option. FabriChat
seeds 30 or 120 messages and appends; the measured room projection grows with
those appends. Home seeds 100 other residents and measures repeated edits of
one profile. Topics seeds 100, 1,000 or 10,000 filings and then files additional
topics while the board stays at 50. This trial exercised the public board
without private backlinks. The first read after verifying the seed had only
one sample. Each remaining endpoint had five warmups and 300 timed pairs.
The writer/author and first-reader labels name distinct actors evaluated in
one process. Indexed and document operations alternate in ABBA order.

The result generator ran on an Apple Mac17,11 with
18 logical CPUs, Darwin 27.2.0 arm64. One-minute load average was
17.38 before and 10.32 after.
The tracked base was `376dbdea7fe3f2d5c5a7d1e4e6c29d6f9dbf8bf3` with the benchmark and fork changes
in the working tree. Runner source SHA-256 was
`d7bc4fd855e663c57079f78ecc1cf2e75c621f4b5634f33fe90b4291adfc7eef`. The
[workload README](../../../../runtime/core/workloads/README.md#matched-offline-storage-comparison)
holds the command. The reporter produced the table below from the paired
raw JSONL and wrote build, hardware and load metadata alongside it.

| Workload | Seed rows | Endpoint | Samples per arm | Indexed median / p95 ms | Document median / p95 ms | Indexed / document SQLite fullscan steps (median) |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| fabrichat | 30 | authorAfterWrite | 300 | 0.550 / 1.074 | 0.660 / 1.268 | 0.0 / 184.5 |
| fabrichat | 30 | eventCommit | 300 | 3.870 / 6.960 | 3.918 / 6.872 | 0.0 / 183.5 |
| fabrichat | 30 | firstReadAfterSeedVerification | 1 | — / — | — / — | 0 / 29 |
| fabrichat | 30 | firstReader | 300 | 0.541 / 1.057 | 0.622 / 1.161 | 0.0 / 184.5 |
| fabrichat | 30 | repeatedReader | 300 | 0.539 / 1.002 | 0.608 / 1.204 | 0.0 / 184.5 |
| fabrichat | 120 | authorAfterWrite | 300 | 0.896 / 1.589 | 1.052 / 1.708 | 0.0 / 274.5 |
| fabrichat | 120 | eventCommit | 300 | 3.845 / 5.654 | 4.013 / 5.163 | 0.0 / 273.5 |
| fabrichat | 120 | firstReadAfterSeedVerification | 1 | — / — | — / — | 0 / 119 |
| fabrichat | 120 | firstReader | 300 | 0.880 / 1.476 | 0.990 / 1.599 | 0.0 / 274.5 |
| fabrichat | 120 | repeatedReader | 300 | 0.861 / 1.522 | 1.001 / 1.772 | 0.0 / 274.5 |
| home | 100 | authorAfterWrite | 300 | 0.188 / 0.311 | 0.328 / 0.664 | 0.0 / 404.0 |
| home | 100 | eventCommit | 300 | 3.916 / 6.253 | 3.911 / 5.810 | 0.0 / 0.0 |
| home | 100 | firstReadAfterSeedVerification | 1 | — / — | — / — | 0 / 400 |
| home | 100 | firstReader | 300 | 0.153 / 0.296 | 0.283 / 0.493 | 0.0 / 404.0 |
| home | 100 | repeatedReader | 300 | 0.147 / 0.264 | 0.278 / 0.520 | 0.0 / 404.0 |
| lunch_poll | 10 | authorAfterWrite | 300 | 0.102 / 0.184 | 0.129 / 0.216 | 0.0 / 60.0 |
| lunch_poll | 10 | eventCommit | 300 | 3.897 / 6.375 | 3.911 / 6.029 | 0.0 / 0.0 |
| lunch_poll | 10 | firstReadAfterSeedVerification | 1 | — / — | — / — | 0 / 57 |
| lunch_poll | 10 | firstReader | 300 | 0.069 / 0.118 | 0.089 / 0.155 | 0.0 / 60.0 |
| lunch_poll | 10 | repeatedReader | 300 | 0.065 / 0.134 | 0.084 / 0.153 | 0.0 / 60.0 |
| topics | 100 | authorAfterWrite | 300 | 0.196 / 0.258 | 0.526 / 0.864 | 0.0 / 766.5 |
| topics | 100 | eventCommit | 300 | 3.943 / 5.846 | 3.915 / 5.698 | 0.0 / 0.0 |
| topics | 100 | firstReadAfterSeedVerification | 1 | — / — | — / — | 0 / 300 |
| topics | 100 | firstReader | 300 | 0.155 / 0.262 | 0.486 / 0.723 | 0.0 / 766.5 |
| topics | 100 | repeatedReader | 300 | 0.152 / 0.221 | 0.472 / 0.736 | 0.0 / 766.5 |
| topics | 1000 | authorAfterWrite | 300 | 0.228 / 0.288 | 1.604 / 2.091 | 0.0 / 3466.5 |
| topics | 1000 | eventCommit | 300 | 3.829 / 5.469 | 3.803 / 5.518 | 0.0 / 0.0 |
| topics | 1000 | firstReadAfterSeedVerification | 1 | — / — | — / — | 0 / 3000 |
| topics | 1000 | firstReader | 300 | 0.173 / 0.243 | 1.525 / 1.897 | 0.0 / 3466.5 |
| topics | 1000 | repeatedReader | 300 | 0.168 / 0.251 | 1.498 / 2.029 | 0.0 / 3466.5 |
| topics | 10000 | authorAfterWrite | 300 | 0.227 / 0.336 | 8.979 / 11.031 | 0.0 / 30466.5 |
| topics | 10000 | eventCommit | 300 | 5.237 / 33.952 | 4.602 / 32.119 | 0.0 / 0.0 |
| topics | 10000 | firstReadAfterSeedVerification | 1 | — / — | — / — | 0 / 30000 |
| topics | 10000 | firstReader | 300 | 0.138 / 0.220 | 8.855 / 10.848 | 0.0 / 30466.5 |
| topics | 10000 | repeatedReader | 300 | 0.133 / 0.224 | 8.911 / 10.985 | 0.0 / 30466.5 |

At 10,000 Topics seed rows, both arms decoded 51 rows into the host for the
first observer, including the 50 topics. SQLite reported zero fullscan steps
for the indexed arm and roughly 30,000 for the document arm. The indexed
ordering window avoided scanning old topics. Inserting the indexed rows cost
more than the document insertion at this size, and the median and p95 of
both arms exceeded the 1.5 ms and 4 ms numerical durable-event thresholds.
The indexed first observer's 10,000-topic median exceeded the maintained
window's 0.1 ms threshold. This runner evaluates a fresh projection on each
request, which is a different endpoint from reading a maintained window.

## 50,000-topic pressure run

A follow-up replayed 50,000 filing handlers in one unmeasured setup
transaction per arm, verified both stored snapshots and ran 30 matched pairs
per endpoint. Timed writes still used an individual WAL FULL transaction.
No p95 is reported for this run.

| Workload | Seed rows | Endpoint | Samples per arm | Indexed median / p95 ms | Document median / p95 ms | Indexed / document SQLite fullscan steps (median) |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| topics | 50000 | authorAfterWrite | 30 | 0.311 / — | 46.892 / — | 0.0 / 150061.5 |
| topics | 50000 | eventCommit | 30 | 3.849 / — | 3.876 / — | 0.0 / 0.0 |
| topics | 50000 | firstReadAfterSeedVerification | 1 | — / — | — / — | 0 / 150000 |
| topics | 50000 | firstReader | 30 | 0.188 / — | 46.859 / — | 0.0 / 150061.5 |
| topics | 50000 | repeatedReader | 30 | 0.185 / — | 46.533 / — | 0.0 / 150061.5 |

## Gate coverage

The comparison measures event-to-SQLite commit return, author view after
write, another actor's first view and repeated view. The direct row evaluator
enforces the same fixture ACLs in both arms. Host admission and event journal,
production CFC, private backlink visibility, a concurrent burst, browser
gesture and network delivery, fresh Home onboarding, production parking,
legacy-runtime controls, SQLite VFS sync trace and stable-media qualification
are outside this run. Earlier
[browser controls](../2026-12-10-compiled-row-browser-controls.md) exercised
the original runtime under their separately stated limitations. The document
arrangement here is a synthetic storage comparison with the same compiled
executor. These measurements leave the full TGT-41 comparison and Gate A
open.
