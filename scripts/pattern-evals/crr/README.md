# Pipeline 2 · compiled-row evaluation

Run from this directory with Python 3.10+ and the sibling `../judge` scripts.
The default checkout contains this script. Override it with `--labs DIR`. The
default curriculum is its `docs/plans/pattern-creation-eval/curriculum`. Pass
`--curriculum DIR` for a different tree or `--curriculum FILE` for one item.

## Run

Validate and stage public inputs, then print the command plan without starting
subprocesses. The plan assumes successful prior gates, the requested main files
and the expected evolution branches. Actual source lists are discovered after
generation. Paths under temporary directories expire.

```sh
python3 run_crr.py --dry-run --max-builder-iters 3
python3 run_crr.py --dry-run --tier 2 --id t2-inventory-evolution
python3 run_crr.py --dry-run \
  --curriculum diverse-specs --tier 3 --examples minimal
```

Run the local gates on a copy of an existing pattern. This example measures
toolchain health. It does not score the counter against the greenhouse goals.

```sh
python3 run_crr.py --id t1-greenhouse-tally \
  --existing-pattern ../../../patterns/examples/counter \
  --out "$(mktemp -d)"
python3 -m unittest discover -s . -v
```

The offline checks need Node.js, Deno with the checkout's dependencies cached
(including npm TypeScript 6.0.3 in DENO_DIR or its platform default), and the
two executables in `runtime/core/target/debug`. Set `CF_BIN` and `COMPILER_BIN`
to override them. A missing tool triggers a locked Cargo build with a temporary
target directory, which may need dependency downloads. A standalone `bin/cf` can
be used. The checkout's self-building shim writes inside Labs, so the runner
bypasses it. Before Deno runs, the TypeScript parser checks submitted TS/TSX
files and reachable modules. Only relative files inside the pattern,
`@commonfabric/pattern-language` and its `/test` entry are allowed. Computed
dynamic imports fail this gate. The temporary workspace mirrors every Labs
member with absolute symlinks and preserves relative lock keys, root aliases and
compiler options. Both JSX sources point to the pattern language. Deno uses a
private lock copy, `--frozen=true`, `--cached-only`, no local node_modules and
`DENO_NO_REMOTE=1`. The OS also blocks network access via macOS sandbox-exec or
Linux unshare with a network namespace. A machine that cannot provide this
isolation fails the check as infrastructure.

Run Codex with a fresh output directory. This makes model calls.

```sh
python3 run_crr.py --backend codex --model gpt-6.3-astra --reasoning high \
  --eval-model gpt-6.3-astra --eval-reasoning high --max-builder-iters 3 \
  --tier 2 --seed 42 --repeats 1 --out "$(mktemp -d)" --keep-workspaces
```

- Full builds enable independent evaluation and evolution by default.
  `--no-run-evolution` omits changes. `--skip-evaluator` disables both.
- `--examples full` (default) stages the curated examples available in the
  checkout. `minimal` requires both counter and guest-counter. `none` keeps the
  three guides and omits the examples directory. The selection applies to
  builder, evaluator and evolution workspaces and appears in the run reports and
  summary.
- `--jobs N` runs up to N attempts concurrently. Use a positive integer (default
  1). Each spec and repeat gets its own workspace. For example,
  `--jobs 3 --repeats 2` lets up to three attempts run at once, including
  repeats of the same spec. Summaries follow spec ID and repeat order. Dry runs
  always print the plan sequentially.
- `--max-builder-iters N` includes the initial build and defaults to 1. Use a
  positive integer. Repairs stop when typecheck, compilation and the builder's
  own tests all pass, the limit is reached, or infrastructure fails. Dry runs
  show the first-shot success path.
- `--prompt FILE` replaces the initial `prompt.md` only. For a prompt comparison
  repeat the same command with `--prompt prompt_baseline.md` and a fresh output
  directory. Both variants use `repair_prompt.md` on subsequent turns.
- `--eval-model` and `--eval-reasoning` independently default to `--model` and
  `--reasoning`. Set both to keep the evaluator fixed across builder variants.
- Existing patterns require a single item. They run offline by default. They
  bypass generation and repair. `--with-evaluator` enables the independent pass
  and applicable changes. `--run-evolution` also enables the evaluator for
  preservation checks.
- `--skip-spec-check` bypasses judge validation only. Holdout checks always run.
- Each repeat starts fresh with the same seed. Without `--out`, the runner
  prints a new results directory. Exit 0 means all selected checks passed. Exit
  1 indicates failures. Invalid CLI arguments exit 2.

## Isolation and verification

Each agent runs in a separate ephemeral Codex session. Use a signed-in CLI
supporting named filesystem permissions and `codex sandbox`. Concurrent sessions
can briefly lose access during an OAuth refresh. If `codex exec` fails with
`Not logged in` on stderr, the runner retries the same command up to twice,
waiting two seconds each time. The phase records `auth_retries` when retried and
includes the waits in its timing.

The default `--builder-sandbox workspace-write` uses a custom profile with
minimal system reads, read access to the binaries and write access to the active
workspace. The read-only option is for diagnostics. Only allowlisted environment
variables reach Codex. The probe reads the spec, verifies workspace writes in
writable mode and requires permission denials for the runner, selected
curriculum file, sibling workspaces and results directory. It uses the exec
configuration flags supported by the installed sandbox command. A failed probe
stops that attempt. The builder receives only the public spec with id and title,
plus allowlisted docs and examples. These include the presence pattern and tests
in `docs/examples/examples/presence-status/` when the checkout has that example.
Examples never enter gate discovery.

Each repair reuses the builder workspace. A read-only `feedback.md` contains
only the previous local typecheck and import errors, compiler diagnostics and
submitted test diagnostics or failed steps. The runner scans the entire
workspace for holdouts again before each repair. Feedback stays out of pattern
copies. Independent evaluation runs only after the builder loop finishes.

Evolution receives only the current request's from and text alongside the public
workspace, current source and lock. The runner scans the staged sources for
holdouts before adding that request. Pattern copies include guest documents,
scripts and binary assets. Symlinks are rejected, and agent inputs, tool
configs, evaluator outputs and locks are excluded. The runner supplies the lock
separately during evolution.

The runner typechecks every submitted TS/TSX file, compiles main.tsx with
`--init-lock root.lock`, and runs the submitted native tests. Native compilation
success permits independent testing even when another gate failed. A separate
evaluator writes eval.test.tsx and eval_notes.json. Only its test is copied onto
fresh pattern sources for execution. Each test must apply the imported pattern
and return a step array with an assertion. Every goal needs a test. Every
secrecy obligation requires distinct `secrecy_<i>_a` and `secrecy_<i>_b` cases.
Goal, secrecy and keeps indices start at zero. Review the saved assertions for
semantic adequacy, including whether only the secret differs.

Evolution starts after the initial checks pass and stops at the first failed
step. Reports mark downstream steps as skipped. State and nothing require
byte-identical files, an unchanged plan hash and successful `--check-lock`.
Source steps require a changed plan. For inventory and other changes requiring
new declarations (evaluation notes specifying new declarations or an explicit
`requires_new_declarations: true` on a change), the read-only precheck must
reject the old lock with a PLAN-11 additions diagnostic. The runner verifies the
addition count, existing IDs and lineage after `--lock`, then checks the
reconciled lock and plan again. Logic-only edits may retain the lock.

Reports mark evolution as `"evolution_mode": "replay_only"`. Independent tests
replay requests on fresh instances using the latest source. Step N (starting at
one) requires `change_<N>_...` and `keeps_<N>_<i>_...` tests. State steps must
perform an action and observe its result in both. Review the chosen actions and
payloads against the requests. Passing these checks establishes replay and lock
compatibility only. **Live instance migration and preservation of stored state
remain unverified.** Browser rendering, guest audio and deployed behavior also
require separate verification.

## Results

Each `<id>/<repeat>/report.json` contains timed phases, command arguments,
diagnostics, test results, evaluator notes, guest observations and change
decisions. The directory retains the submitted pattern, lock, evaluator tests
and last successful evolved pattern when available. `--keep-workspaces` also
retains intermediate directories under `work/`. Treat results as private because
tests and reports may reveal held-out criteria.

`builder_iterations` records gate outcomes, unique compiler rules and builder
time per turn. Earlier phase names start with `iter1_`, `iter2_`, etc. The final
phases retain their original names. Only final builder gate failures count
toward the verdict alongside infrastructure and subsequent checks. Each
`work/pattern_iter_N` starts fresh. `work/pattern` points to the latest
snapshot. The saved pattern includes the final lock if compilation succeeded.

`summary.json` and `summary.md` aggregate tier and spec pass rates, elapsed
phase totals, exact rule counts and expected versus observed guest usage.
Surface mismatches are review flags. Histograms include diagnostic occurrences,
including expected rejections during prechecks. Each failure bucket counts an
attempt at most once, and a single attempt can occupy several buckets. Summaries
record the prompt path, iteration limit and mean builder turns per run.
First-shot and final counts require all three local gates to pass, independent
of evaluator outcomes. Repaired runs failed initially and passed all three
later. Existing patterns have zero builder turns. For each compiler rule,
`diagnostic_recovery.hit` counts runs that encountered it before the final turn,
once per run. `recovered` counts those where the final compiler result no longer
reports that rule. Other rules can still fail.

| Bucket                      | Meaning                                                                                                        |
| --------------------------- | -------------------------------------------------------------------------------------------------------------- |
| infra                       | Tool, sandbox, model process, timeout, crash or malformed native report                                        |
| typecheck                   | Disallowed imports or authoring type errors                                                                    |
| compiler                    | Missing entry or rejected native compilation                                                                   |
| builder_test                | Missing, uncompilable or failing submitted tests                                                               |
| goal_fail                   | Failed independent goal assertion                                                                              |
| secrecy_fail                | Failed independent secrecy assertion                                                                           |
| evolution_fail              | Wrong action, incompatible edits, failed preservation or regression                                            |
| eval_compile_error          | Evaluator compilation failure, missing or structurally invalid tests, or malformed notes                       |
| eval_setup_error            | Native test setup failed before assertions                                                                     |
| unverified_host_behavior    | Native checks passed with declared host behavior outside native test coverage                                  |
| unverified_native_assertion | Valid evaluator suite declares a native assertion impossible in `cf test`. Can coexist with assertion failures |

Both kinds of unverified behavior exclude the run from passes.
