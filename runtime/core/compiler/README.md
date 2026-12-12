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

Lunch Poll (`main.tsx`), Topics (`main.ts`), and Topics UI (`ui.tsx`) produce
verified executables. The tests compare the canonical bytes, plan hash, lock,
and D18 flow report from both compiler hosts. They decode the executable and its
debug frame, run `verify_plan`, and replay the generated Rust lock in check
mode. The checked-in Lunch Poll and Topics fixtures have different derived site
declarations. Check mode rejects them with PLAN-11. Migrating those declarations
requires explicit decisions about identity and retirement.

Run `compiler/tests/execution/run.sh` from `runtime/core` to execute the plans
in the native evaluator. The tests supply an authenticated in-memory snapshot,
apply admitted changes, and read back projections. Lunch Poll exercises profile
integrity, host authorization, public write ceilings, vote authorship, tallies,
and vote removal. Topics exercises tagged actions, comment counts, and text
search. Topics UI files a batch, selects a topic, posts a reply, and filters the
displayed topics.

The Topics `setSearch` handler changes a private query and a public mode
atomically. The prior query label affects admission of the mode write, so the
native test checks that the executor refuses this batch. It checks the search
projection separately with a saved query and mode. The UI entry changes these
inputs in separate handlers.

## Entries blocked during type checking

Both compiler hosts return the same diagnostic for each entry. Rejections
produce no executable, plan hash, updated lock, or flow report.

| Workload    | Source            | Stage  | First blocker                                                                         |
| ----------- | ----------------- | ------ | ------------------------------------------------------------------------------------- |
| Home        | `main.tsx:261:77` | Typing | The two return records lack a shared literal discriminant under LANG-100 and LANG-103 |
| FabriChat   | `main.tsx:65:5`   | Typing | LANG-101 excludes the union operand in the intersection defining `Message`            |
| Mixed List  | `main.tsx:196:36` | Typing | The `satisfies` annotation uses `object` for `[UI]`, outside LANG-100                 |
| Mixed Board | `main.tsx:399:32` | Typing | The `satisfies` annotation uses `object` for `[UI]`, outside LANG-100                 |

Home and FabriChat also stop during typing when supplied with their fixture
locks. Resolve these type mismatches against the language specification before
evaluating lowering coverage for these entries.
