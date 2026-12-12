# Native pattern compiler

The compiler uses `commonfabric_core_ir::bundle` for the PLAN-92 manifest,
source hash, and CFSB version 2 encoding. The source identity covers the entry,
source files, and optional canonical lock. A hash of the transport frame is a
different value. The compiler subprocess uses separate request and response
frames.

## Survey coverage

Run `cargo test --offline -p commonfabric-core-compiler --test survey` from
`runtime/core`. The tests read the survey files from
`base/pattern-language/survey`. Topics has two entry points. Each run checks
both files and lowers the selected entry's reachable modules.

All six workloads parse and resolve. The following table lists the first
blocking diagnostic for each entry with a fresh lock. Both compiler hosts must
return the same encoded result at typing and compilation. A rejection produces
no executable, plan hash, updated lock, or flow report.

| Workload    | Source            | Stage    | First blocker                                                                         |
| ----------- | ----------------- | -------- | ------------------------------------------------------------------------------------- |
| Lunch Poll  | `main.tsx:92:35`  | Lowering | PLAN-61 for the nested read `profile.principal` after the optional guard              |
| Topics      | `main.ts:104:3`   | Lowering | PLAN-61 for the switch on `signature.kind` in `authorOf`                              |
| Topics UI   | `ui.tsx:124:5`    | Lowering | PLAN-61 for the mutable local `number` in the filing loop                             |
| Home        | `main.tsx:261:77` | Typing   | The two return records lack a shared literal discriminant under LANG-100 and LANG-103 |
| FabriChat   | `main.tsx:65:5`   | Typing   | LANG-101 excludes the union operand in the intersection defining `Message`            |
| Mixed List  | `main.tsx:196:36` | Typing   | The `satisfies` annotation uses `object` for `[UI]`, outside LANG-100                 |
| Mixed Board | `main.tsx:399:32` | Typing   | The `satisfies` annotation uses `object` for `[UI]`, outside LANG-100                 |

The tests also supply the four checked-in locks in check mode. Lunch Poll and
Topics report PLAN-11 before function emission. The compiler's view, template,
and derived site declarations still differ from the fixtures. Home and FabriChat
stop during typing. A separate regression in `tests/lowering.rs` updates a
subset of the Lunch Poll declarations and replays the resulting lock in check
mode. That test checks preservation of matching IDs and retirement of removed
declarations.

## Remaining work

Resolve the four language mismatches against the survey sources or the language
specification before accepting those types. Each entry can expose further
diagnostics once its first blocker is resolved.

The lowering tests exercise individual verified plans, including sorted and
sliced collection projections, filtered counts, boolean reductions, scoped
state, writer policies, conditional JSX children, and event bindings. The native
test in `tests/execution` executes a guarded render and a write with policy
admission. Full survey execution still needs nested reference reads and joins,
mutable loops and tagged dispatch, grouped queries, child plans and slots, keyed
lists, and the remaining policy operations including attestation and redaction.
Conditional template arms currently accept projected fields and literals so an
inactive arm cannot run a fallible computation.
