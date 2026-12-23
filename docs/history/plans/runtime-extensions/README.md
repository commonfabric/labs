---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Research on extending the compiled row runtime; the live plan is docs/plans/language-and-runtime-features.md."
---

# Extending the compiled row runtime to importers, claims and intentions

This is the research of 2026-12-22 on one question: what does the compiled row
runtime need so that three systems of CFS can run on it? CFS is a separate,
private repository: a server that brings together mail, messages, documents and
agents. The systems are the intention engine (which works out what a person
wants and prepares it), the importers, and the people reconciler (which decides
which records are the same person). Ten studies read the code, the
specifications and public sources, and the pages here draw options and
suggestions from them.

The pages were written before the decisions of that day and were not changed to
match them. Where they differ, [Decisions](decisions.md) and the plan apply. The
work that followed is in the [plan for language and runtime
features](../../../plans/language-and-runtime-features.md), which is kept
current. This record is not.

## How to read this record

| Page | What it covers |
| --- | --- |
| [Research plan](research-plan.md) | The hypotheses, the ten studies and the phases |
| [Broad reactivity](broad-reactivity.md) | Noticing changes cheaply and running expensive work later, by priority |
| [Importers](importers.md) | What the 29 connectors need, where sockets are held, OAuth registrations |
| [Modules and crypto](wasm-and-crypto.md) | Connectors as third-party code, WebAssembly, native crypto |
| [Claims and people](claims-and-people.md) | A common claim format, contradictions, grouping records into persons |
| [Intention engine](intention-engine.md) | What the runtime can replace, and what stays judgment |
| [Code as tool calls](code-as-tool-calls.md) | A model writes a small pattern in place of a chain of calls |
| [Search](search.md) | Search across patterns, and matching new rows against standing queries |
| [Decisions](decisions.md) | The questions for the owner, the options, and what was decided |
| [Work list](work-list.md) | The first order of the steps |

The ten studies, with sources for the figures used in the pages:

| Report | Subject |
| --- | --- |
| [01](reports/01-engine-and-server.md) | Engine and server |
| [02](reports/02-language-views-rules.md) | Language, views and rules |
| [03](reports/03-harness-tools-cfc.md) | Agent harness, tools and CFC |
| [04](reports/04-wants-engine.md) | Intention engine, also called the wants engine |
| [05](reports/05-people-and-claims.md) | People reconciler and claims |
| [06](reports/06-importer-operations.md) | How importers run |
| [07](reports/07-connector-code.md) | Connector code and libraries |
| [08](reports/08-search.md) | Search |
| [09](reports/09-prior-art-hosting.md) | Public sources on hosting, WebAssembly and crypto |
| [10](reports/10-prior-art-reactivity.md) | Public sources on reactivity, claims and code as tool calls |

Figures about usage come from one production instance of CFS and are rounded.
Some details about private systems and about individual use are left out.
Example code marked `NEW` uses syntax that did not exist. Unless a page says
otherwise, the examples were not compiled.

## Summary: seven additions would let all three systems run on the runtime

The intention engine, the importers and the people reconciler mostly need the
same few things. About half of the connector code and much of the intention
engine's surrounding code repeat what the runtime already does. The judgment in
them stays, and so do the messenger protocols.

```mermaid
flowchart LR
  H["Connector host: sockets, tokens, webhooks, HTTPS"]
  subgraph space["A space on the server"]
    R["Rows: data and results"] --> V["Views: list what is owed"]
    V --> Q["Work queue: time, budget"]
    Q --> U["Runs: code, model, agent"]
    U -- calls --> T["Tools: programs, search"]
    T -- results --> R
  end
  H -- events --> R
  R -- requests --> H
```

A connector host outside the server exchanges events and requests with a space.
Inside the space, rows feed views, views feed a work queue, and the queue starts
runs. Runs are code, model calls or agents that use programs and search. Results
return to rows.

The connector host, the work queue and the tools are new. Everything inside the
space is checked by the engine and carries labels. Views list what is owed, and
the queue decides what is worth running, and when. Today each system builds this
separation by hand.

### The additions

| Addition | Serves | What exists today |
| --- | --- | --- |
| **[Scheduled wake](broad-reactivity.md#a-scheduled-wake-is-needed-by-all-of-them)** | All three | Plan format, table of due times and the waking thread. Missing: the syntax, writing a due time, and running the rule after the wake. |
| **[Rules over changed rows, and a work queue with a budget](broad-reactivity.md)** | Intention engine, claims | A change index and saved positions inside the engine. Nothing for authors. |
| **[Views that are kept current](broad-reactivity.md#how-far-the-runtime-gets-today)** and not computed again in full | Intention engine, claims | Specified. The compiler never uses it, so a join is refused at a few thousand rows. |
| **[Connector host](importers.md)** for sockets, tokens, webhooks and HTTPS, with a store for secrets and nothing written for one service | Importers | An outbox and an HTTP connector with credentials fixed at startup |
| **[Import basics in the language](importers.md)**: tolerant JSON, dates, bytes, blobs, and a dependable lookup by outside id | Importers, claims | Blob references, and a lookup that is fast only when spelled one way |
| **[Search across patterns](search.md)**, and matching new rows against standing questions | Intention engine, claims | Tested library code that the server does not use. No reverse matching. |
| **[Programs as tool calls](code-as-tool-calls.md)**, with results the model holds but cannot read | Intention engine | The compiler, the verifier and labels per value. Missing: one server call that runs a program once and keeps nothing. Today a program must first be installed in a space as a pattern. |

Two smaller ones serve a single case: an operator that [groups connected
records](claims-and-people.md), and [WebAssembly modules](wasm-and-crypto.md)
for the messengers.

### What the research changed

- **New messages are not the main cost.** Two thirds of the intention engine's
  model cost goes to re-checking cards it already has. Reacting less to new mail
  would save little.
- **Only 4 of 29 connectors hold a socket on the server.** For the other
  server-side connectors the missing part is sign-in, schedules and HTTPS.
- **The people data is small, but not small enough for today's views.** The
  largest group has about 120 records, and a few dozen records a day change in a
  way that matters. Yet a view that joins about 27,000 claims with each other
  would be refused, because it is computed in full.
- **Connectors as third-party code make modules necessary, but only for four.**
  The other 25 should work as a pattern and a declaration. A messenger module
  must also be trusted with the account it serves, because the host cannot read
  what it sends.
- **Models should write TypeScript, not a new language.** In one study a top
  model solved 58% of tasks in an unfamiliar language and 88% in Python.

### Order of work

The CFS transition and the current intention engine work finish first. Meanwhile
the language and runtime are improved from the bottom up, beginning with what is
specified and not finished. The [Work list](work-list.md) has the order and the
reasons. The large pieces then follow:

| Step | Work | Depends on |
| --- | --- | --- |
| 1 | [Finish and add the small features](work-list.md) | Nothing |
| 2 | Connector host with declarations, sign-in and webhooks. Linear and Readwise move first. | JSON, bytes, headers and fast lookups from step 1 |
| 2 | Records and claims in one instance, used by today's Python engine through verbs | A load test, and the end of the transition |
| 3 | Batches of changed rows, then the work queue | Scheduled wake, visible rule failures, incremental views |
| 3 | Programs as tool calls | A ruling on two limits per session, before a program may write |
| 4 | Claims pipeline replaces the people reconciler, one question at a time | Claims in one instance, the work queue, grouping, and a decision on [what a reference to a person names](claims-and-people.md) |
| 4 | Messengers as modules | Connector host, secret store and a successful [trial](wasm-and-crypto.md) |
| 5 | The Python loop of the intention engine is replaced, one trigger at a time | Work queue, run labels on writes, and a working replay |

Rows with the same number can run in parallel.

### What could invalidate this

- **Write speed.** Loading mail with bodies runs at 149 rows a second against a
  target of 400. If that does not improve, mail stays outside.
- **Whether one space can hold the engine's data.** The ledger alone has about
  260,000 rows. No test at that size was found.
- **One instance.** The usage figures come from one production instance and one
  week. Other instances may differ.
- **Nothing here was built.** Except for the small program on the tool-call
  page, the example code was not compiled.

[Decisions](decisions.md) lists the open questions with a suggestion for each,
and what the owner decided.
