---
status: historical
created: 2026-12-20
archived: 2026-12-20
reason: "Executed plan and measurements for the opt-in checked-body and plan reports."
superseded-by: runtime/core/compiler/README.md
---

# Shared analysis of checked pattern bodies

Give a pattern author an explanation of the paths that reach a write and of
the observations that can still affect admission when the handler finishes.
Keep the language checker, the compiler's CFC analysis and the plan verifier
independently accountable for their results.

This plan implements [the language rules](../../specs/compiled-row-runtime/02-pattern-language.md)
(LANG-23–29 and LANG-105–106) and
[the compiler contract](../../specs/compiled-row-runtime/03-compiler-and-plan.md)
(PLAN-4–7, PLAN-40, PLAN-44–50, PLAN-67–70, PLAN-76–87 and PLAN-94–95).
[Core execution](../../specs/compiled-row-runtime/04-core-execution.md) and
[labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md)
govern verification and admission. The work is independent of TypeScript
checking, changes to assignability and deployment.

## First delivery

Build an opt-in Rust source analysis beside the compiler. Its input is a
compile request. Its output is a report for each resolved handler or a
specific reason why the analysis cannot model that handler. Keep the
ordinary check and emit paths, D18 severity, serialized compiler response,
lock, executable, debug data and plan hash stable. Treat explanations as
diagnostics. No consumer can use them to grant authority.

### 1. Resolve the program once

- [x] Share validation, linking, type facts and guest checks with the
      compiler. Stop before lowering, lock allocation or engine execution.
      A type error still rejects the bundle. A supported sibling can have a
      report even when another checked body cannot be lowered.
- [x] Share lexical symbols and constant field paths with type narrowing.
      Keep imported target identity separate from the use site. Keep source
      byte ranges, handler identity and the chain of call sites through
      specialization. Carry actual arguments in evaluation order.
- [x] Build ordered operations for scalar observations, local bindings,
      direct state writes, tests, normal returns and faults. Start with
      immutable aliases, event and state fields, conditional expressions
      and single-return helpers. Represent control independently of labels.
      Let the type checker retain its own refinements and write kills.
- [x] Keep source work on the parser stack within the request's budget.
      Charge before allocation and expansion. Limit depth, paths and
      witness copies. Report D16 on hard exhaustion. A precision limit
      leaves an explicit residual and discards incomplete verdicts.

### 2. Explain scalar writes

- [x] Reuse the declared policy conversion for the fixed scalar subset,
      preserving clause alternatives, the read floor and the write ceiling.
      Keep unknown bindings, variable labels, integrity, authority and
      contextual policies live. Only the kernel compares declared pairs.
- [x] At each write describe value, selected destination and control,
      including prior observations. Keep separate alternatives across
      joins. Record why a path is impossible only where a stable fact
      proves it. A mutation can invalidate a fact without erasing an
      observation. Substitute each helper's actual inputs independently.
- [x] Record normal and faulting completions. Link a staged write to the
      completions it can reach. Preserve later observations and other
      staged writes separately from the write's local value and control.
      A return can commit prior writes. A fault has no successful batch.
      Retain live admission even on an allowed declared pair.
- [x] Distinguish all refused, all allowed, mixed, unresolved and unreachable
      sites. Refusal on one path plus unknown on another remains unresolved.
      Test the guarded confidential read, exiting arm, repeated guard,
      aliases, per-call inputs, unsupported sibling, live event, late read,
      fault, path limit and hard exhaustion.
- [x] Compare the report against the native pattern corpus. Join by entry,
      source location and field, retaining every emitted occurrence. Check
      mismatches, path witnesses, work, deterministic replay and parity of
      executable bytes, lock and diagnostics. Run compiler, lowering,
      verifier and kernel tests and the CFC correspondence check. Exercise
      admission in the real evaluator using labeled synthetic inputs.

Estimate 4–7 engineer-days for stage 1 and 5–8 for stage 2. These estimates
include integration and review. Keep the report opt-in until the coverage,
resource and owner decisions below have been reviewed.

## Extensions

3. **Effects and aliases** (8–15 engineer-days). Add captures, nested
   records, mutable locals, arrays, unknown projections and writes through
   references. Share roots, projection overlap, escape and mutation facts
   with lowering. Cache symbolic summaries by declaration, type arguments
   and capture layout. Substitute actual aliases and incoming control at
   each invocation. Include reads, changed places, faults, effects and
   outgoing control even when a result is ignored. Cover loop bounds,
   short circuits, break, continue and implicit faults. Compare every
   summary to the independently lowered effects before retiring a walk.
4. **Collections and linked plans** (8–15 engineer-days). Separate payload,
   membership, absence, order, count and slot identity. Model selection
   inputs to references and destinations, point reads, scans, joins,
   windows, effects and outputs. Check both local and bound policies across
   plans. Map origins to all corresponding function, block, instruction and
   query targets. Test equal payloads under different selections and grant
   changes. Require parity on existing links, execution and debug locations.
5. **Measure verified precision** (3–5 engineer-days). Independently count
   multi-argument pure functions that consume a proper subset of formals.
   On disposable plan copies test narrower result claims against the
   verifier with the original imports. Record rejection, dynamic fallback
   and retained bounds independently. Measure actual result and work-label
   reuse before proposing any optimization. No trial changes installation
   or verification rules.

## Decisions before broader use

- Settle PLAN-80 severity for mixed and incomplete paths, completion
  diagnostics and PLAN-64 notice counts. Decide how to expose checked
  sibling results on a rejected module under PLAN-85. Never emit a partial
  plan. Keep the reporting phase distinct from stage 5 translation.
- Decide whether imprecise joins retain a conservative union and separate
  definite facts or defer a whole body. Preserve the PLAN-94 hard limit.
  Resolve recursion and summary contracts under PLAN-44 before expanding
  the language. Keep CORE-30 independent of compiler traversal.
- Treat this diagnostic work as host arrangement under the
  [correspondence procedure](../../development/cfc-spec-correspondence.md).
  Follow the [pinned specification](../../../tasks/spec-snapshot.json),
  especially §§8.2, 8.9, 8.12, 8.17 and 18.7. A claim that omits a consumed
  observation, changes a decision or requires new trust needs separate
  review under that procedure. Resolve semantic gaps in the specification
  with proofs before implementation. Keep the verifier independent, keep
  all live checks and preserve the kernel as the decision maker.

## Implementation and measurements

The [compiler](../../../runtime/core/compiler/README.md) exposes two opt-in
Rust reports. The source report shares lexical identities, constant field
paths and checked call targets with the type checker. It shares allocation
edges, mutation propagation and policy clause construction with lowering.
Extending just the checker's environment would have lost control observations
when a type refinement expired. Replacing both consumers with a new typed
language representation would have made ordinary checking depend on
executable coverage. Instead, structured operations describe the supported
checked bodies. The type checker keeps its own transfer rules. The source
analysis instantiates the operations with actual aliases and control. It
caches helper operations by lexical definition and checker instantiation.
The capture layout follows the definition's resolved symbols.

The emitted report locates the independent lowering evidence by plan,
function, block, instruction and query. It preserves occurrences even when
source ranges coincide. It distinguishes exact IDs, possible name matches
and declarations supplied by another plan. Both walks remain in place.
The reports cannot establish that a source summary and a verified bound are
interchangeable.

### Corpus

The base was Labs `7f59df8e43908705c21382874e40182de90cd6fc`. Entries used
the import-root selection in
[`check-row-patterns.ts`](../../../tasks/check-row-patterns.ts) and their
existing locks where present. Counts include linked plan occurrences under
each entry. Native debug builds used the workspace toolchain and default
limits. Repeating the analysis gave identical reports. Comparing the
serialized type-check and compile responses with the base gave identical
bytes across the corpus, 45 focused inputs and four execution controls. This
comparison included diagnostics, locks, plans, hashes and debug frames.

| Observation | Count |
| --- | ---: |
| Entries and plan occurrences | 116 and 190 |
| Allowed and runtime compiler verdicts | 699 and 1,410 |
| Dynamic destination claims | 1,124 of 1,124 |
| Handlers with a source report | 425 of 623 |
| Write occurrences in those reports | 615 |
| Source read occurrences in emitted traces | 14,623 |
| Occurrences with declarations supplied outside the local plan | 45 |
| Instructions and query nodes | 70,701 and 1,874 |
| Application sites and actual bindings | 47 and 66 |
| Views and effects | 995 and 8 |
| Declared dynamic, verifier fallback and retained claims | 12,977, 3,208 and 150 |

The largest additional source cost was 1,389,792 work units for an entry.
The largest separate plan analysis used 1,485,863 units. The default
budget was 4,194,304 units. Of 198 residuals, 75 stopped at a method, 35 at
the alternative limit and 28 at a collection predicate. The other 60
included unsupported calls and expressions and iteration bounds.

Matching by entry, file, line, UTF-16 column and destination field found
606 distinct emitted write occurrences. Of these, 499 required live inputs
in both reports and 47 had allowed declared pairs in both. The source pass
left another 60 runtime-dependent where the compiler reported an allowed
pair. These included selected references and writes following event reads,
such as the constant reply reset in
[Notes](../../../patterns/system/notes/note.tsx). None went from a runtime
compiler verdict to source allowance. Repeated visits to the same site
gave 631 source-to-emission pairs. The 36 source write occurrences with no
emitted match were in handlers imported by the Home inbox fixture that its
selected root did not expose.

### Controls and decisions

All 45 focused inputs passed type checking. Compilation produced 11 plans,
three PLAN-61 errors and 31 D18 errors. At the first D18 location per input
the source report found 11 wholly refused, 11 mixed, four wholly allowed and
two runtime-dependent writes. The other three locations were queries. These
inputs deliberately exercised variations of a guard. They do not estimate
prevalence in the corpus. In the guarded early-return example, the write had
two reaching paths. Moving the return so the confidential arm always exited
left only the path that skipped the read. The ordinary diagnostic remained
D18 in both cases. PLAN-80 calls for a notice on a mixed site. The report
makes this distinction visible without changing severity. PLAN-85 motivates
the independent source pass. Residuals and whole-bundle rejection still
limit coverage.

The [execution controls](../../../runtime/core/exec/tests/execution/handler_admission.rs)
varied live labels across twelve runs. The public path committed. A later
confidential read could cause refusal even after an allowed constant write
and even if the handler then returned. The tests also reversed the order
of an event-dependent write and a constant write.

The [demand experiment](../../../runtime/core/compiler/examples/flow_demand.rs)
measured entry-slot use with `VerifiedPlan::reads_parameter`. Of 2,487
functions, 691 were multi-argument pure functions. Of those, 335 had
nonempty effect summaries and 356 had all-parameter joins. Seven used a
proper subset of parameters. Removing unused terms on disposable copies
gave seven dynamic fallbacks, zero rejections and zero retained bounds.
The other 349 joins also fell back. An empty join failed verification on
all 356. A synthetic constant result retained the empty join. A synthetic
return of the second parameter fell back with the reduced join and failed
with an empty one.

The [executor counters](../../../runtime/core/exec/tests/execution/static_derivations.rs)
showed result and work clearance reuse for three of three rows with an
exact public bound. A stricter bound resolved on all three but allowed
reuse on none. This experiment gave no reason to optimize the verifier or
remove live checks. The correspondence classification was host arrangement
under CFC commit `239fc8392f887bf5a6385edc5f1944c20c4d8fbc`. Decisions on
compiler notices, rejected modules and further precision remain separate.
