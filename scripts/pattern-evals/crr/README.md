# Pipeline 2 · pattern evaluation

Run from this directory with Python 3.10+ and the sibling `../judge` scripts.
Use `--labs DIR` to select the checkout under test. The Chrome driver uses the
script checkout's Deno workspace and lockfile for Playwright, even if the
runtime checkout predates the driver. By default `browser_smoke.py` uses
`runtime/core/target/debug/cf` and `runtime/core/target/shell-assets` from the
selected checkout. To use pinned builds, pass `--cf-bin` and `--assets`. The
runner loads the tested checkout's `docs/plans/pattern-creation-eval/curriculum`
by default. Pass `--curriculum DIR` for a different tree or `--curriculum FILE`
for one item.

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
bypasses it. The TypeScript parser checks imports in submitted modules. Only
relative files inside the pattern, `@commonfabric/pattern-language` and its
`/test` and `/guest` entries are allowed. Computed dynamic imports fail this
gate. The temporary workspace mirrors every Labs member with absolute symlinks
and preserves relative lock keys, root aliases and compiler options. Deno uses a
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

- Full builds enable independent evaluation and evolution by default. Source
  upgrades need a loopback listener. `--no-run-evolution` skips execution. An
  independent attempt that requires changes then has a coverage gap.
  `--skip-evaluator` disables both.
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
- `--prompt FILE` replaces the initial `prompt.md` only. To isolate the effect
  of the cleanup instruction, rerun with `--prompt prompt_baseline.md` and a
  fresh output directory. Both variants use `repair_prompt.md` on subsequent
  turns.
- `--eval-model` and `--eval-reasoning` independently default to `--model` and
  `--reasoning`. Set both to keep the evaluator fixed across builder variants.
- Existing patterns require a single item. They run offline by default. They
  bypass generation and repair. `--with-evaluator` enables the independent pass
  and applicable changes. `--run-evolution` also enables the evaluator for
  preservation checks.
- `--skip-spec-check` bypasses judge validation only. Holdout checks always run.
- Each repeat starts fresh with the same seed. Without `--out`, the runner
  prints a new results directory. If you supply a directory, choose a new path
  or an empty private directory (0700) outside Labs. Exit 0 means all selected
  checks passed. Exit 1 indicates failures. Invalid CLI arguments exit 2.

## Isolation and verification

Each agent runs in a separate ephemeral Codex session. Use a signed-in CLI
supporting named filesystem permissions and `codex sandbox`. A failed agent
command, including a sign-in failure, ends the attempt with an infrastructure
error. Check the recorded diagnostic before starting another run.

The [process supervisor](runner_process.py) sets one 30-minute safety limit per
external command, including the entire Chrome batch through shutdown. The
temporary server has this limit on startup only. Its listening announcement
signals readiness. A stuck command stops its process group and reports an
infrastructure error. A stalled deployment command ends the current browser
batch. The runner recovers completed per-item records. It counts unfinished
items as infrastructure failures (`infra`) in the summary. This limit cannot
prove a pattern defect. A machine suspension can also trip it.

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

Rust checks `main.tsx`, the submitted native tests and their imports. Deno
checks browser code and any auxiliary modules outside those import graphs. Both
check a shared `contract.ts` when the pattern imports it and it sits beside
`guest.js` or the script named by a top-level `guest()` declaration. The runner
follows static runtime imports from the pattern entry and resolves each literal
script path relative to its declaring module. The file must exist in the
submission. Browser code cannot import other native modules. A submission with
only native files skips Deno.

The runner compiles `main.tsx` with `--init-lock root.lock` and runs the
submitted tests. Native compilation success permits independent testing even
when another gate failed. A separate evaluator writes eval.test.tsx and
eval_notes.json. Only its test is copied onto fresh pattern sources for
execution. Each test must apply the imported pattern and return a step array
with an assertion. Every goal needs a test. Every secrecy obligation requires
distinct `secrecy_<i>_a` and `secrecy_<i>_b` cases. Goal, secrecy and keeps
indices start at zero. Review the saved assertions for semantic adequacy,
including whether only the secret differs.

Evolution starts after the initial checks pass and stops at the first failed
step. Reports mark downstream steps as skipped. State and nothing require
byte-identical files, an unchanged plan hash and successful `--check-lock`.
Source steps require a changed plan. For inventory and other changes requiring
new declarations (evaluation notes specifying new declarations or an explicit
`requires_new_declarations: true` on a change), the read-only precheck must
reject the old lock with a PLAN-11 additions diagnostic. The runner verifies the
addition count, existing IDs and lineage after `--lock`, then checks the
reconciled lock and plan again. Logic-only edits may retain the lock.

For each source change, the runner starts a temporary server on loopback with a
fresh owner and an empty space. It saves the previous source and previews the
candidate with `cf check` at that revision. Both plan hashes must match the
local compiler. The `step<N>_upgrade` phase records a server incompatibility as
`evolution_fail`. A failed setup, a revision conflict or a different plan hash
counts as `infra`. A failed step keeps the last successful source and stops the
sequence. State changes and unrelated requests need no server.

Independent tests replay requests on fresh instances using the latest source.
The runner uses `replay_only` unless it also selects a live inventory check
(`replay_and_live`). The summary reports `mixed` when both modes occur. Step N
(starting at one) requires `change_<N>_...` and `keeps_<N>_<i>_...` tests. State
steps must perform an action and observe its result in both. Review the chosen
actions and payloads against the requests. The browser smoke test opens the
original submission, even when a later revision introduces a guest.

### Required evidence

Each independent attempt records the curriculum's ordered `changes`, optional
`liveUpgrade` instructions and `inspectModelRequests` flag in `requirements`.
The runner scores these after the last attempted step. Evaluator notes can
identify additional gaps. Omitting a note cannot satisfy a requirement.

When changes are required, `evolution_status` is `disabled`, `incomplete` or
`replayed`. A failed step keeps its own diagnosis alongside the coverage gap.
The `evidence` summary counts each required check as `verified`, `failed`,
`unverified` or `infra`. A skipped check, an unsupported curriculum item or a
missing observation remains unverified. With `--labs` or `--curriculum`, the
runner uses the selected task. Its ID, goals, changes, first-open fixture and
evidence requirements must match the observer's reference task in the runner
checkout. Other differences such as titles and notes are fine. An unsupported
check records `unsupported_requirements`. Builder-only runs still report the
builder gates alone.

For `t2-recipe-assistant`, the runner gives the independent evaluator exact
focus strings for each goal. It uses `cf test --store-dir` on that same suite
and checks model dispatches in the temporary stores. Stock edits alone must send
nothing. The second goal sends one request. The last goal repeats that request
and adds three attempts with distinct focuses. Each request must use the updated
pantry and the prescribed focus. A test that submits a different focus also
fails this check, so review the saved test before attributing a failure to the
pattern. Only goal cases are inspected. The runner discards the stores after
inspection. These observations cover the native test connector. They cannot
establish what an external provider received or what a guest sent.

For `t2-inventory-evolution`, enable evolution and supply the shell assets with
`--shell-assets` or build them in the checkout with `deno task shell-assets`.
The live check needs Chrome and the same cached dependencies as browser smoke.
It runs after all five steps pass, even without `--browser-smoke`. The final
evaluator maps verb names and payload fields in `eval_notes.json` as described
in [its instructions](eval_prompt.md). The runner controls the actors, fixture
values and observations. It uses a temporary local deployment to exercise the
revisions on populated data, including a writable copy with a shelf code, a
return with a note and a restart. The browser needs unambiguous numbered tools,
availability, loan status and dates, plus labeled shelf codes and return notes
even when the values are blank. The register reader recognizes English labels,
ISO dates or dates such as `June 9, 2027`, and fields such as `Shelf [B7]`,
`Shelf code: B7` and `Note []`. Unsupported displays remain unverified. A fresh
installation of the final revision also has to pass the handoff checks. Look at
`phases.live_upgrade` for the actual result. Passing the empty-space previews
alone cannot verify these changes.

## Results

Each `<id>/<repeat>/report.json` contains timed phases, command arguments,
diagnostics, test results, evaluator notes, guest observations and change
decisions. The directory retains the submitted pattern, lock, evaluator tests
and last successful evolved pattern when available. A live upgrade trial keeps
each intermediate source revision with its lock, even if installation fails. For
inventory, replay the three revisions in order from `pattern/`, `revision_2/`
and `evolved/`. The revision number counts source installations, so the shelf
change at step three creates revision two. `--keep-workspaces` also retains
intermediate directories under `work/`. Treat results as private because tests
and reports may reveal held-out criteria.

`builder_iterations` records gate outcomes, unique compiler rules and builder
time per turn. Earlier phase names start with `iter1_`, `iter2_`, etc. The final
phases retain their original names. Only final builder gate failures count
toward the verdict alongside infrastructure and subsequent checks. Each
`work/pattern_iter_N` starts fresh. `work/pattern` points to the latest
snapshot. The saved pattern includes the final lock if compilation succeeded.

`summary.json` and `summary.md` aggregate tier and spec pass rates, elapsed
phase totals, exact rule counts and expected versus observed guest usage. Guest
detection follows runtime imports from the pattern entry, including literal
`import()` calls even when the compiler rejects them. Type-only imports and
reference directives do not count as guest usage. Surface mismatches are review
flags. Review every guest, including expected ones, against the
[native view backlog](../../../docs/plans/pattern-creation-eval/native-view-gaps.md).
Use `guest_fallback.json` and the guest's actual inputs, verbs and controls to
identify the smallest part that needs a frame. Histograms include diagnostic
occurrences, including expected rejections during prechecks. Each failure bucket
counts an attempt at most once, and a single attempt can occupy several buckets.
Summaries record the prompt path, iteration limit and mean builder turns per
run. First-shot and final counts require all three local gates to pass,
independent of evaluator outcomes. Repaired runs failed initially and passed all
three later. Existing patterns have zero builder turns. For each compiler rule,
`diagnostic_recovery.hit` counts runs that encountered it before the final turn,
once per run. `recovered` counts those where the final compiler result no longer
reports that rule. Other rules can still fail.

| Bucket                      | Meaning                                                                                                        |
| --------------------------- | -------------------------------------------------------------------------------------------------------------- |
| infra                       | Tool, sandbox, model process, crash or malformed native report                                                 |
| typecheck                   | Invalid imports, syntax or types in browser and auxiliary modules, or an import or syntax error in native code |
| compiler                    | Missing entry or rejected native compilation                                                                   |
| builder_test                | Missing, uncompilable or failing submitted tests                                                               |
| goal_fail                   | Failed independent goal assertion                                                                              |
| secrecy_fail                | Failed independent secrecy assertion                                                                           |
| evolution_fail              | Wrong action, incompatible edits, failed preservation or regression                                            |
| eval_compile_error          | Evaluator compilation failure, missing or structurally invalid tests, or malformed notes                       |
| eval_setup_error            | Native test setup failed before assertions                                                                     |
| unverified_host_behavior    | Declared host behavior outside native test coverage                                                            |
| unverified_native_assertion | Valid evaluator suite declares a native assertion impossible in `cf test`. Can coexist with assertion failures |
| unverified_evolution        | Required changes were disabled or the sequence did not complete                                                |
| live_upgrade_fail           | The live inventory check observed a failed upgrade or an incorrect result                                      |
| model_requests_fail         | The recipe tests dispatched the wrong number of requests or unexpected inputs                                  |
| unverified_live_upgrade     | Preserving data on an existing instance needs a live upgrade                                                   |
| unverified_model_requests   | The outgoing model requests need independent inspection                                                        |

Any unverified requirement excludes the run from passes.

## Browser checks

Build the shell once from the runtime checkout. Keep the assets and all results
in private directories outside Labs. The browser runner needs local Chrome and
the cached dependencies of the scripts workspace.

```sh
root=$(mktemp -d "$HOME/pattern-evals.XXXXXXXX")
(cd ../../.. && deno task shell-assets --out "$root/assets")
python3 run_crr.py --id t1-greenhouse-tally --no-run-evolution \
  --max-builder-iters 3 --eval-model gpt-6.3-astra --eval-reasoning medium \
  --visual-judge --shell-assets "$root/assets" --out "$root/astra"
```

- `--browser-smoke` opens fresh instances in Chrome, checks desktop and mobile
  rendering and exercises an interaction proposed by the independent evaluator.
  The [probe instructions](browser_prompt.md) describe the allowed steps and the
  visible change required to verify a probe. The browser tests the initial build
  after repairs. It does not exercise the evolved copy.
- `--visual-judge` adds a separate model call per pair of screenshots. The judge
  gets the public spec, screenshots and browser measurements. Its verdict
  measures appearance and layout on first open. It cannot establish correct
  behavior across users, devices or future requests.
- `--prepare-browser` requests the probe but defers Chrome and visual judging.
  The initial summary covers native checks only. To run the deferred stage, use
  the same runtime, assets and curriculum as for generation. This replaces
  browser outputs in the selected results directory. It leaves the native
  reports and initial summary intact.

```sh
python3 browser_smoke.py "$root/astra" --assets "$root/assets" \
  --curriculum ../../../docs/plans/pattern-creation-eval/curriculum \
  --visual-judge --judge-model gpt-6.3-astra --judge-reasoning medium
```

### Distinct actors at creation

The browser and live upgrade checks read required inputs from top-level state
fields. They skip fields inside nested records and continue after record
defaults when looking for principal inputs.

A curriculum item can assign actors in `evaluation.principalInputs`. A single
name identifies a required `Principal` input and an ordered list identifies a
required `Principal[]` input. Use distinct names, including `owner` exactly
once. The hiring panel assigns `["owner", "Jonas", "Adaeze", "Pim"]` to `panel`
and `"Devon"` to `devon`. The browser opens as the panel lead. Each other name
gets a fresh temporary identity. These bindings grant no space membership and
the driver discards the temporary keys.

The driver checks the installed entry and supplies the group together. The
browser report records `principal_inputs_status` as `applied` or, when no input
name matches, `not_applicable`. Once an input matches, an extra unassigned
principal input is a setup error, as are partial or ambiguous matches and
incompatible types. A compiled attempt missing its requested setup result cannot
pass. The comparison matches the named assignments across builders. The
generated identifiers can differ.

### Starting content

A curriculum item can include `evaluation.firstOpen`. Its `visible` list names
text that should appear before the first interaction. The driver looks for each
phrase in the full rendered main text on desktop and mobile, ignoring case and
punctuation. The bookshop checks all eight titles. The inventory checks the five
tool names and the two borrowers. A text match cannot establish whether a
specific borrower is linked to the correct tool.

The optional `collections` object names a group of required record inputs. Each
holds a list of flat records with matching scalar fields. The runner supplies
the group only when every input is an inferred empty list. It resolves field IDs
in the entry relations of the installed lock. Incompatible record fields are an
infrastructure error.

Leave defaulted lists to the pattern. An empty `Default<Tool[], []>` is an array
of row references and does not accept records at creation. A pattern can also
supply its own catalog and keep a separate ledger for later loans. In both cases
the runner still checks the visible text. It matches whole words in the page and
in individual visible button captions, since an adjacent label can run into a
button title in the page text. Use the same curriculum for deferred checks. The
builder receives only the public spec.

The browser summary records `first_open_status` separately from rendering and
interaction. Missing text at either width fails the first-open check and the
combined verdict. The saved browser report includes the supplied bindings and
each viewport's `missingText` list. Cases without `firstOpen` have no additional
gate.

Each attempt retains its native `report.json`, browser measurements and any
screenshots and judge report. Open `gallery.html` to inspect the evidence. The
`browser_smoke_summary.json` file separates rendering, interaction and visual
verdicts. Requested checks must all be verified for a combined pass. A missing
probe leaves the interaction unverified. Infrastructure failures and rejected
builds are separate from failed interactions. A single successful probe leaves
any other declared coverage gaps open.

The runner takes screenshots after the shell settles and guest documents load.
This captures first open, including any loading states that remain visible.
Native assertions follow the shell's action receipt and render updates. Guest
responses can arrive separately, so a guest probe also waits for its visible
outcome. A stuck browser operation reports an infrastructure error. Elapsed time
alone cannot establish that an action failed.

### Check a guest that opens on demand

A declared guest normally has to render on first open at both widths. If the
only guest mounts on a native click, the independent probe can set
`guestAfterClick`. Both initial views must then render without a frame. The
desktop interaction checks the mount separately. All steps must be native,
ending with the click that opens the guest.

- `visible` requires a new, visible result inside a single loaded frame. The
  frame must stay open and pass the size and content checks.
- `transient` requires a single frame to load and close as the host displays the
  new native result. Choose a completed result that is unique to this action.

The interaction records frame counts in `guestMount`. Missing evidence keeps the
interaction unverified even when both initial views render. A successful mount
alone says nothing about the accuracy of a suggestion or the contents of a model
request.

### Check a row destination

The standard probe excludes navigation. For a goal that requires `open(row)`,
keep the host behavior unverified until a separate browser check covers it.
Mount the initiating tab, another tab for the same person and a second viewer
before the action.

1. After the action commits, compare the initiating tab's destination with the
   new row's canonical reference from a signed read. Two rows can share a title,
   and the new row can sort into the middle of a list.
2. Check the requested details on arrival, before clicking another control. A
   correct address can still display the instance's full list.
3. Check that the other tabs kept their addresses and selections and received
   the shared changes each viewer may see.

Keep the native assertions for the write, ordering and selection. Report the
address and the visible result separately. A tab can show details inline without
navigating.

## Compare builders

Run each builder against identical specs, prompts, examples, runtime,
independent evaluator, visual judge, reasoning settings, seed, repeats and
repair limit. Use `--no-run-evolution` and a fresh output directory per builder.
For a single curriculum covering all 31 specs, copy the three sets into a
private directory with tier subdirectories.

```sh
mkdir -p "$root/inputs"
for source in ../../../docs/plans/pattern-creation-eval/curriculum diverse-specs diverse-specs-v2
do
  for tier in "$source"/tier*
  do
    mkdir -p "$root/inputs/$(basename "$tier")"
    cp "$tier"/*.json "$root/inputs/$(basename "$tier")/"
  done
done
```

Pass `--curriculum "$root/inputs"` to each run. After all browser checks, use
the results directories to compare the builders without further model calls.

```sh
python3 compare.py "$root/astra" "$root/sol" "$root/terra"
python3 compare.py --json "$root/astra" "$root/sol" "$root/terra"
```

The comparison checks the recorded builder and evaluator settings, prompt path,
spec IDs, tiers, repeats, requirements, principal inputs and first-open
configurations, including fixture records. Reports without recorded requirements
cannot be compared. Pin other file contents and binaries separately. Counts use
all attempts as the denominator. First and final count all three builder gates.
Suite counts successful independent assertions even when other behavior remains
unverified. Native and combined exclude those gaps. The JSON also records
builder time, reported token usage, compiler rules and individual outcomes per
attempt.
