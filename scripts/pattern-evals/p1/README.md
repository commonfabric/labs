# Pipeline 1 · spec generation

Run from `scripts/pattern-evals/p1` with Python 3.10+ and the sibling `judge/`
and `crr/` directories. Python dependencies are standard library only.

Store results outside Labs in a new directory or an empty private one (0700).
Noise and fault validation require the same complete situation pool, including
unselected briefs. Fault validation requires the same cases, generation and
judge settings, seed and repeat count in both arms.

## Offline controls

```sh
python3 -m unittest discover -s ../judge -v
python3 -m unittest discover -s . -v
runs=$(mktemp -d)
python3 run_p1.py --all --backend mock --jobs 4 --out "$runs/base"
python3 run_p1.py --all --backend mock --jobs 4 --seed 43 --out "$runs/repeat"
python3 run_p1.py --all --backend mock --jobs 4 --planted-fault --out "$runs/fault"
python3 compare_p1.py --arm-a "$runs/base" --arm-b "$runs/fault" \
  --label-a baseline --label-b hollow --validate-fault --out "$runs/fault.json"
python3 compare_p1.py --arm-a "$runs/base" --arm-b "$runs/repeat" \
  --label-a baseline --label-b repeat --validate-noise --out "$runs/noise.json"
```

The deterministic mock uses entry length and vocabulary overlap to exercise the
pipeline. Its scores establish wiring only. For live calibration, repeat these
commands with fresh directories and `--backend codex` on each run. Check the
fault and noise reports before interpreting recipe differences.

## Live run

```sh
python3 run_p1.py --ids garden-birds,care-handover --prompt prompt.md \
  --model gpt-6.3-astra --reasoning medium --eval-model gpt-6.3-astra \
  --eval-reasoning medium --repeats 2 --seed 42 --jobs 2 --out "$runs/live"
```

Codex is the default. A configured CLI with CRR permission profiles is required.
Allow three model calls per attempt and two per compared pair. Live calls may
incur charges. The [shared runner](../crr/runner_process.py) reports a command
that exceeds 30 minutes as an infrastructure failure. A failed attempt cancels
queued work and prevents sealing. Add `--web-search` for generator-only search.
Use `--situations DIR` to override the local pool. At least four distinct
situations are needed even with a single selected ID. The seed controls lineup
sampling and order.

Only id, title and brief enter the generator workspace. The runner checks every
lineup candidate and the shared prompt before dispatch, then checks each staged
brief again. It rejects private keys and normalized prose from agent, knows,
brings, goals, secrecy rules, changes and great, allowing exact public values
and short phrases from the request, participant names and roles, data names,
audiences and rows. Live runs probe the Codex sandbox before starting workers.
Live comparisons probe both arms before taste judging. Each model gets a fresh
temporary directory. Judges have read-only access. All judge packets are checked
for arm labels, model names and local paths.

Stage 1 runs the shared linter and requires a distinct matching visibility rule
per data item. Different audiences for the same data each need a distinct
condition describing a state or event, such as before and after consent. Only a
declared agent needs an invoking verb. Stage 2 checks the request, access
including each forbidden view, every goal, first-minute value and agent/design
fit. A separate judge matches a redacted candidate to four shuffled requests.
Only the rubric judge gets private evaluation evidence. Both taste orders use
the public brief and two anonymous specs. A pass requires clean lint, every
verdict passing and a holistic spec_score of at least 3. Scores range from 1
(unusable) through 2 (needs work), 3 (shareable) and 4 (memorable). These are
design judgments. Runtime secrecy and functionality need build tests.

Use a fresh or empty output directory. Each run saves the effective prompt,
private `<id>/situation.json`, `<id>/<repeat>/{spec,report}.json`, summaries in
Markdown and JSON, and `sealed-scores.json` with `sealed-scores.sha256`. Keep
the run private. Timings sum worker seconds by phase. Completed runs exit zero
even with failing specs. Infrastructure or response errors abort without sealing
a partial batch. Checksums detect edits relative to the sidecar and provide no
signature.

Comparison verifies seals and matched spec and situation digests. Both arms must
use the same backend, evaluation model and reasoning effort. Validating live
runs requires live taste votes. Choose arm labels absent from the evidence.
Comparison pairs by ID and repeat number, reports unmatched counts and B minus A
deltas, and retains both raw taste orders. Only agreement on the same candidate
wins. Both validation modes require different sealed run UUIDs. Fault validation
identifies the planted arm from sealed settings and exits nonzero unless both
aggregate metrics are strictly lower and it has zero wins. Noise validation
requires the same recipe and judge settings. It reports absolute spreads, paired
disagreements and average absolute score gap.

## Tier 3 export

```sh
python3 export_to_crr.py --spec "$runs/base/garden-birds/1/spec.json" \
  --situation "$runs/base/garden-birds/situation.json" --out "$runs/tier3/garden-birds.json"
```

Export requires clean Stage 1 checks. Recognized CRR goal roles take precedence
over brief roles. If no owner is specified, the first unassigned participant
defaults to owner. Other unmapped people default to writer. Review these
defaults for sensitive cases. The export includes private evaluation data. It
records the brief's data names in `evaluation.publicDataNames` so CRR can allow
exact matches in visibility while checking for held-out prose. The CRR loader
and CLI support Tier 3. Select the exported items with
`python3 ../crr/run_crr.py --curriculum "$runs/tier3" --tier 3`.
