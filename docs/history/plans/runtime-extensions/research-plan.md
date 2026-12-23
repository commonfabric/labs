---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Executed research plan; its phase 1 produced the reports in this folder."
---

# Research plan

Find the few additions to the compiled row runtime that let the importers, the
people reconciler and the intention engine run on it, and settle which additions
they are before anything is built.

## What the reading so far suggests

These are hypotheses. The research is set up to confirm or refute each one.

| Hypothesis | Why it seems likely | What would refute it |
| --- | --- | --- |
| **H1.** The three cases share one missing piece: a way to notice cheaply that work is due, and to do the expensive part later, in priority order, within a budget. | Rules fire when rows are written. A budget can hold a firing (VIEW-69), but nothing chooses which held firing is worth running first. | The over-triggering found in the current code has other causes, such as inputs that change without changing in meaning. |
| **H2.** A sleeping importer needs no process. The host can hold the socket, and each frame can be an event. | A handler already commits its writes and its outgoing requests together. Encrypted messengers need the same property for their session keys. | Protocols that must answer within milliseconds, or whose libraries cannot be split into steps. |
| **H3.** Most importer code is storage, scheduling and state that the platform would supply. | CFS already copies importer output into rows, so the same data and cursors are kept twice. | A code inventory showing that protocol and decoding dominate. |
| **H4.** A WebAssembly module can be a pure function called from a handler, with crypto supplied by native code. | A pure function needs no authority, and its output label is the join of its input labels. | Engine size or startup cost that is out of proportion to the few libraries that need it. |
| **H5.** A model's tool call can be a small pattern that the engine compiles, verifies and runs with the run's authority. | Plans already declare their effects, carry labels per value and run under a fuel limit. | Compile time, or models that write the dialect badly. |
| **H6.** Part of the intention engine's surrounding code repeats checks CFC makes, and part is judgment that no label system gives. | Read receipts, holds and release checks resemble labels and ceilings. Stances and relevance do not. | A mechanism-by-mechanism comparison. |

## Phase 1: survey

Ten parallel studies, each producing a report that cites files, clauses or
sources.

| Study | Question it answers | Feeds |
| --- | --- | --- |
| Engine and server | What exists for timers, inbound events, connectors, idle instances and foreign code, and what is only specified? | H1, H2, H4 |
| Language, views and rules | Which broad pipelines can be written today, and where do they exceed a bound? | H1, H5 |
| Harness, tools and CFC | How do verbs and views become tools, and what would code as a tool call need? | H5, H6 |
| Intention engine | What are its stages, state, model calls and surrounding checks? | H1, H6 |
| People and claims | What does the reconciler compute, how did it fail in the past, and what should a common claim format hold? | H1 |
| Importer operations | What triggers each importer, what does it hold open, and what does it cost while idle? | H2, H3 |
| Importer code | How do the lines divide between protocol and platform work? Which libraries could become WebAssembly? | H3, H4 |
| Search | What do the product's searches need that the runtime's search lacks? | H1, H5 |
| Prior art: hosting | Memory per sleeping socket, WebAssembly engines, crypto speed, bridges at scale | H2, H4 |
| Prior art: reactivity, claims, code | Incremental views, truth maintenance, entity resolution, code as tool calls with opaque values | H1, H5 |

## Phase 2: options and the owner's decisions

One page per area. Each has two to four options with example code in the pattern
language, advantages, limits, and what each adds to the trusted computing base.
Invented syntax is marked `NEW` in the code. The owner and the researchers
discuss these pages and choose which options go to a prototype.

## Phase 3: prototypes that can fail

Each prototype tests the riskiest claim of a chosen option, with a number fixed
in advance that decides the result. The list is a proposal until phase 2 is
discussed.

| Prototype | Test |
| --- | --- |
| Idle density | 10,000 installed instances with a schedule and no viewers in one server: memory, wake latency, restart time |
| Held connection | One importer with a held socket, killed at every step, with no lost or repeated message |
| Work by priority | Replay a recorded week of arrivals through the new scheduling form: model calls, delay, and items missed against the current engine |
| Claims replay | Load an existing people store and compare the clusters and chosen values, then measure one added claim |
| Program as a tool call | The same 30 tasks as single tool calls and as programs: success, tokens, and which values the model saw |
| Module speed | One real protocol library in WebAssembly with native crypto: time per message, memory, startup |

## Phase 4: specification and migration

The chosen additions become clauses in the runtime's modules (effects, rules,
server host, language, harness) and, where a label decision changes, a change to
the CFC specification first. Then each case gets a migration order that keeps
the product working at every step.

## Limits of this first round

- No new feature is built. Limits and timings of the existing runtime come from
  `cf test` with binaries built near main, because the machine had too little
  free disk for another Rust build. A running server was not measured.
- Sizes from a running instance are counts and file sizes only. No content was
  read.
- The code was read at labs `c0eef4fdc2` and the CFS `row-runtime` branch at
  `3171f5f593`, both of 2026-12-22. Both change daily.
