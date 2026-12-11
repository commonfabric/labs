# Compiled row runtime floors

Run the portable M0 floors from the repository root with Chromium installed for
the [row client browser smoke](../../row-client/README.md). The Deno socket
floor uses the repository's browser launcher. Keep the output directory outside
the checkout.

```sh
bash runtime/core/floors/run-local.sh /path/to/output 300
```

The command writes raw JSON lines and one diagnostic table. It measures
hand-written work with disposable SQLite files and fresh browser processes. The
browser floors check DOM identity or content at their measured endpoints and use
forced layout as an observable browser boundary. The proxy floor opens actual
WebSockets through the same M0 TCP relay as the controls. Its two server
processes and browser use only disposable loopback endpoints.

The native process checks WAL, FULL synchronous durability and the fullfsync
setting for the SQLite write floors. These checks report requested settings.
Device qualification and OS page residency remain separate. File-open samples
include thread startup and have uncontrolled OS-cache residency. The text
fixtures use a registered class-qualified tokenizer for generated ASCII text
plus an FTS5 auxiliary function to count occurrences. Rust scores the results
using the platform's binary64 logarithm. The nearest fixture uses exact
distances with eight partial sums. The indexed floor pins sqlite-vec 0.1.9,
statically linked only into the native floor binary. Its conservative candidate
bound applies to the generated integer-component fixture and every sample checks
the result against the fixture's exact top 20. The ordinary SQLite vector table
is measured separately.

Run the coverage checker without the diagnostic flag to validate evidence
intended for the gate.

```sh
python3 runtime/core/floors/report.py /path/to/output
```

The checker reads the specification targets and raw floor samples, and rejects
missing mappings, missing qualified controls, and incomplete counts. A future
qualified current-runtime control is supplied as an entry in
`control-evidence.json`, keyed by its exact specification target. It records
`mainRevision`, `scope`, `endpoint`, `machine`, `rawEvidence`,
`validatedSamples`, `qualifies`, and the counters listed in the checker. A
server operation without a counterpart records `noCounterpart` and its `reason`.
Search targets already have that ruling in the specification. The
[server control inventory](../../memory/bench/compiled-row-controls/README.md)
and
[reference machine procedure](../../../docs/development/compiled-row-reference-hardware.md)
describe the outstanding production and hardware evidence.

## Provisional nearest-search choice

The compiled fork uses the ordinary class-keyed table and exact scan for native
nearest windows. The local comparison runs the ordinary and indexed fixtures in
separate processes and checks that each result equals the same exact reference.
It includes 10 and 1,000 readable classes and an equally large denied
population. sqlite-vec stays optional in this diagnostic crate. The recorded
comparison should be repeated on the reference hardware before making this a
production storage selection.
[Upstream Rust extension registration](https://github.com/asg017/sqlite-vec/blob/main/site/using/rust.md)

The on-disk nearest target uses F23 for the selected ordinary table. The report
also prints the sqlite-vec alternative, the 1,000-class trials, F10 column
loading and the three-browser summed work. Missing or unqualified companion
observations keep the reference gate open.
