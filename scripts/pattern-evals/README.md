# Pattern creation evaluations

The [evaluation plan](../../docs/plans/pattern-creation-eval/README.md) defines
two experiments. Keep the spec fixed when comparing builders.

- [Generate specs](p1/README.md) from the 30 situations. The exporter pairs each
  public spec with the evaluation held back from its builder.
- [Build and evaluate patterns](crr/README.md) from the 18 curriculum specs,
  [eight additional exercises](crr/diverse-specs/README.md), or
  [five more Tier 3 specs](crr/diverse-specs-v2/tier3/). The runner uses
  `judge/` for shared validation and scoring helpers.

Run these commands from the repository root to check the inputs without model
calls. Each dry run stages a public workspace and checks for held-out material.

```sh
cd scripts/pattern-evals/crr
python3 -B run_crr.py --dry-run
python3 -B run_crr.py --dry-run --curriculum diverse-specs
python3 -B run_crr.py --dry-run --curriculum diverse-specs-v2
```

For the offline tests, install the tools in the [builder guide](crr/README.md)
and build the two Rust binaries once. From the repository root run

```sh
(cd runtime/core && cargo build --locked --bin cf --bin commonfabric-compiler)
python3 -B -m unittest discover -s scripts/pattern-evals/p1
python3 -B -m unittest discover -s scripts/pattern-evals/crr
```

Keep generated workspaces, results, galleries, keys and private holdouts outside
the checkout. The
[language findings](../../docs/history/scripts/pattern-evals/crr/LANGUAGE-IMPROVEMENTS.md)
record observations from the pre-merge runs.
