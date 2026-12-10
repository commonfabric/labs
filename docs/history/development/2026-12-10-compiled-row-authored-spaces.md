---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Implementation record for the four authored workloads, named spaces, read-only sessions and authenticated peer reads."
---

# Four authored workloads across independently stored spaces

## Compiling the programs people can open

Cargo ran the TypeScript compiler at build time over Lunch Poll, FabriChat,
Topics and Home and embedded the output in the server. The compact JSON SHA-256
digest for each executable matched the plan already installed in the interactive
server. This let the host reopen the current database with the new programs.
The rehearsal and the actual update each preserved the counts of four local
sessions, three workload partitions, 25 rows and 15 receipts.

We kept the previous plan digest as a compatibility test independent of the
compiler. Equal bytes buy compatibility with saved events and rooms. They say
little about correspondence to the original application. We exercised the
source as JavaScript and the emitted plans in native Rust and Wasm. The cases
included cast, recast, remove, nested reply refusal, and refusal to activate
another person's room. Chromium exercised all four workloads both at the root
and under a named space. The parity inventory found 169 original test files.
A selected set of original tests passed separately. A test that ran only on the
original still needs an executable counterpart on the rewrite.

The language survey and the runnable source have different coverage. The source
still used prototype operations for row keys, guards and local relations.
Changing the personal profile and activation slots to ordinary per-user
writable values produced the same Home plan. We preserved those source changes
while leaving the broader language and permanent field locks on the checklist.

## Local authority and host contention

The playable default is a writer. A visitor can explicitly open a read-only
session. The server persisted that decision, checked it before a mutation, and
retained it on restart. The browser hid the mutation controls and avoided local
prediction for that role. We retained anonymous local demo identities so the
user could still cast a vote. Identity enrollment on a deployment is a separate
requirement.

We used one locked directory with an operator manifest and an independent
SQLite database and restore journal per space. Each space serialized its own
admissions. A shared limit of four workers kept a busy database from occupying
all available commit workers. A test opened 100 spaces, held a write lock on
one, and committed on the other 99 before releasing it. After idle parking,
the operating system showed no open database descriptors and all individual
writer locks were available. Removing the current restore journal made a wake
fail. Replacing it allowed the old session and receipt to work again. These
checks measured isolation, descriptor lifetime and progress. They did not
establish the proposed per-space percentile targets or memory limit.

## A read across a server boundary

The first binding served a bounded public projection. A receiver selected
fields using stable integers and types. The source grant pinned the current
plan digest, permitted fields, recipient and binding. We required an
independent grant file on the source and read it again for each request so
restoring an old workload database could not also restore a withdrawn export.
A rename with an explicit former name kept the binding usable. Changed types
failed at installation. Empty data, unavailable source, and denial had distinct
outcomes.

Four independent server processes connected over three persistent, delayed
mutual-TLS links on loopback. We used the public key in the peer certificate to
derive its DID. The viewer signed the source, destination, originating session,
export, generation and expiry. Each source checked the proof and its current
grant. We held a request in transit, revoked access and released the request.
The source refused it. Reusing a proof with a different session also failed.
The repeat transferred 9,579 encrypted bytes across all three links, including
handshakes. This was a transport observation for the fixture.

We limited this experiment to explicit public exports. Protected exports,
remote pushdown, protected mirrors and the effect of outstanding leases on a
revocation still require separate evidence. A deployed grant service and
production trust configuration require a deployment decision.

## Choosing a vector implementation

Both alternatives took the same authorized class list. With 1,000 allowed
classes the local ordinary-table exact search measured about 71 ms median and
87 ms p95. The sqlite-vec run measured about 936 ms median and 1,205 ms p95.
We chose ordinary-table exact search for this fork's implementation and kept
both floor measurements. The order of these initial samples was not
alternated. The maintained window, score equivalence, alternating-order repeat
and measurements on the reference machine need their own records.
