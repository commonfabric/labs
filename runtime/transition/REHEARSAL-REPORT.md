# Offline Topics rehearsal and restore drill

**M12.1 remains open.** On December 14, 2026, the three available SQLite
checkpoints yielded **zero eligible spaces with their original membership**. The
separate data runs below used generated members. They verified the bundled
Topics projections, including reply parents, with zero differences. Link records
and mentions have no destination in that pattern.

**M12.2 passed the local restore exercise only.** All six signed spaces opened
after restore and again after restart. A separate indexed search fixture also
passed. Deployment, monitoring and operator work counters remain unverified.

**M12.3–M12.6 remain held for owner authorization.** No production server was
contacted, no cutover opened and no packages were removed. The
[M12 gate](../../docs/plans/compiled-row-runtime/m12-cutover.md) still needs
fresh copies of every deployment space, deciding Home records, the final carry
list and rewrites, per-member browser comparisons, real-data target measurements
and owner acceptance. These runs used signed protocol sessions on loopback.

## Inputs and ordinary eligibility

Both worktrees were at `993ef5bf13eb6880b8235194a201441335940caf`. The source
archive was read only. All SQLite opens used private copies under
`/tmp/w78c-rehearsal-7XkVFZaR` (W). The runner's source reader uses
`mode=ro&immutable=1`. Each direct CLI report had equal before and after
digests. The September gzip expanded to 6,799,196,160 bytes.

| Checkpoint     | CLI seconds | Topics / replies selected | Missing map | Session | History | Reason for skipping space |
| -------------- | ----------: | ------------------------: | ----------: | ------: | ------: | ------------------------- |
| Estuary, Sep 9 |      18.444 |                 220 / 289 |     124,081 |  35,004 | 523,876 | missing-member-list       |
| Rapids, Nov 19 |       8.967 |                     0 / 0 |     307,939 | 155,318 |  20,771 | no-carried-owner          |
| Nov 28         |      28.297 |            3,774 / 11,643 |     659,037 | 184,249 | 362,167 | no-carried-owner          |

Each run had a separate inventory keyed by the SQLite filename, using its DID
and the default catalog. Both November copies name the same space. Five member
entries in each lacked verified bindings. The CLI excluded the result views
(220, 0 and 3,774 respectively). None of these three runs created a board or
compared a viewer. The September threads contain 234 link references and 43
mention references. The Rapids seed summary lists 3,281 topics and 1,645
mentions and is ancillary to its checkpoint.

`topics-board-20261209T0944Z/` contains only a 36-byte sync log.
`topics-board-snapshot.json` is a separate 36,383,564-byte export captured at
09:00 UTC on December 9. The CLI rejected it directly with
`file is not a database` (exit 1, 0.258 s).

| Input                      | SHA-256                                                            |
| -------------------------- | ------------------------------------------------------------------ |
| September SQLite, expanded | `7e56b9498e264eccf7a6393dfd1783de6a6e508bd9bfae453a755fe5d7eaca08` |
| Rapids SQLite              | `1081d29e683c61f37b3eef7fddcaede4c66a0dd6d2444a1ec64e58d459cf0a20` |
| November 28 SQLite         | `1f2ee4efd1e36f771b8b8d0243b626b15d34dcab6f92bc71e4785e6784d6187c` |
| December JSON              | `0a15000fdc9926f8547a98ea1037cdf7b1ffae83e75e0b1df16789db5421de70` |

## Data under test membership

The full [rehearsal](rehearsal.ts) scanned 9,157,214,208 bytes on November 28's
copy, covering 862,477 current scoped heads, 676,844 distinct IDs and 1,224,644
revisions. Its outer and inner digests matched. It completed in 274.89 s wall
time (274.265 s internally), with the same counts and comparisons as the
November 28 CLI row below. Strict mode had no missing kinds. The runner removed
its deployment. A separate synthetic call to `rehearse` with one topic and one
linked reply took 1.840 s including Deno startup. Both carried, with 8 matches
per role, 2 hidden rows and no differences.

The three retained CLI targets used [corpus](src/load-probe.ts) in a private
harness with fresh owner and reader bindings in disposable Homes. Only their
generated test keys were retained for reopening. No archived person received a
role. The CLI prompted on a terminal for each board, its two temporary roles and
the directory readers. It revoked the temporary roles and left each board. The
transition principal retained directory ownership.

- Rapids used the explicit result identity
  `k2tXcy58WDpajUQt2Y2oY60Ksh6ptMu4dRb5rJMotrA` with schema
  `fid1:7nQS62niQR82GCsiwyiACOEWWIxSR0HcZcL8MUxqmkE`, kind `topic-view`, state
  `view`. This inventory override identified 3,281 views, leaving 292,022
  unmapped heads. November 28 used the built-in catalog.
- The JSON harness required all 4,222 topics to say `public`, wrote temporary
  revision records through the Fabric codec, aliased topic `author` to
  `createdBy`, and linked each argument to its ordered replies by array index.
  It used a fixture result identity and schema, with a generated ACL. A separate
  pass compared all 17,383 staged records with the JSON by ID, title where
  applicable, body, author name and reply removal state. This checks exported
  data only. The export cannot prove checkpoint provenance, CFC labels or ACLs.

| CLI input    | Prepare s |  CLI s | Topics carried / selected | Replies carried / selected | Retracted | Missing author name | Links omitted | Mentions omitted |
| ------------ | --------: | -----: | ------------------------: | -------------------------: | --------: | ------------------: | ------------: | ---------------: |
| Rapids       |    17.925 | 177.74 |             3,281 / 3,281 |              9,349 / 9,355 |         4 |                   2 |         3,144 |            1,645 |
| Nov 28       |    42.421 | 194.97 |             3,774 / 3,774 |            11,636 / 11,643 |         5 |                   2 |         3,497 |            1,829 |
| Dec 9 export |     2.779 | 236.02 |             4,222 / 4,222 |            13,156 / 13,161 |         5 |                   0 |         3,861 |            2,075 |

Times include terminal review where applicable. Runs overlapped. The snapshots
overlap in content, so counts across dates measure work, not unique discussions.
Link and mention counts are list entries, including 21 removed December links.
The carry map projects topic title, body and author name, and reply body, author
name and newly minted parent reference. It leaves out structured links,
mentions, old addresses and IDs, author principals, activity and edit metadata,
timestamps and source history. Text in bodies stays text. All carried rows used
space access, with zero explicit labels, unmapped labels or refused writes. The
scratch scans also skipped one result per topic and 4, 4 and 3 unmapped support
documents respectively.

| Input  | Topics / replies committed per instance                     | Owner matches | Reader matches | Outsider hidden | Differences / unchecked |
| ------ | ----------------------------------------------------------- | ------------: | -------------: | --------------: | ----------------------: |
| Rapids | 1,335 / 4,070 · 1,559 / 4,092 · 387 / 1,187                 |        50,520 |         50,520 |          12,630 |                   0 / 0 |
| Nov 28 | 1,311 / 4,084 · 1,231 / 4,096 · 1,232 / 3,456               |        61,640 |         61,640 |          15,410 |                   0 / 0 |
| Dec 9  | 1,511 / 3,831 · 1,034 / 4,093 · 1,263 / 4,094 · 414 / 1,138 |        69,512 |         69,512 |          17,378 |                   0 / 0 |

Each role compared three mapped fields and the authenticated transition issuer
per carried row, including long-body reconstruction. The 4,096-row view limit
applies independently to each collection. Complete discussions stayed together.

## Backup and restore

`cf-row --help` lists no backup or verify command. With each server stopped, the
private harness used SQLite's backup API for the catalog and every space,
including committed WAL state. It copied the remaining deployment tree,
including registrations, restore journals, server seed, policy, public directory
and plans. It verified SHA-256 manifests in empty restore directories before
changing paths or generations. The original trees stayed stopped.

For
[SERVER-46 through SERVER-49](../../docs/specs/compiled-row-runtime/11-server-host.md#configuration-deployment-and-backup)
the harness advanced generation 0 to 1 offline in each restored registration and
matching SQLite `meta` entry, following the store's
[restore test](../core/store/tests/sequencer.rs). It rebased the absolute
`data_dir` and `static_dir` in each restored `open.json`. This was a manual test
operation on disposable copies. The native host opened with the matching
journals. No post-backup writes, stale journals, external effects or stale
client sessions were simulated.

| Target | Backup bytes | Backup s | Restore s | Original live s | Restored live s | Restart live s | Carry event IDs | Board / directory outcomes |
| ------ | -----------: | -------: | --------: | --------------: | --------------: | -------------: | --------------: | -------------------------: |
| Rapids |  107,880,590 |    0.414 |     0.092 |          26.633 |          43.346 |         37.631 |           1,331 |                 1,342 / 10 |
| Nov 28 |  126,390,392 |    0.374 |     0.122 |          35.688 |          51.594 |         45.389 |           1,548 |                 1,559 / 10 |
| Dec 9  |  144,179,335 |    0.367 |     0.138 |          38.582 |          50.730 |         39.898 |           1,716 |                 1,731 / 12 |

Backup and restore times exclude the separate database comparisons. Live times
include startup, signed queries, all pages of owner comparisons and shutdown.
Each restored start matched the original board and directory space IDs, genesis
digests, reserved space instances, application instance IDs, lineage and plan
hashes, role assignments, directory addresses and projected rows. The CLI
reported generation 1. The transition creates ordinary application instances
without designating an application root. The separate search fixture below has a
designated root.

SQLite integrity and foreign-key checks passed. The checks compared the
registration, journal authority records, members, plans, instances, batch log
and event rows, including receipt bytes. All 4,595 distinct migration event IDs
had stored outcomes. The six databases held 4,664 outcomes including setup,
membership, directory and probe operations. The registered spaces matched the
data and journal trees. The catalog's active writer set can shrink when a writer
parks. Creator counts, schedules, follows and revocations matched.

**Search scope.** The bundled Topics pattern declares no text index. A
supplemental non-root instance in the December deployment returned the same
`alpha result` through its `hits` output at all three checks. Its UI query
returned `not-found`. To exercise a persisted index, a separate signed
deployment used the root `LIST` fixture from
[the server search test](../core/server/tests/verify23_contracts.rs). Its
521,727-byte backup took 0.008 s and restore took 0.008 s. Across two restored
starts the application root matched, one ready index retained its one member,
and the engine UI subscription returned the hit. Ordinary and FTS shadow tables
passed individual integrity checks. Search table digests and all three events
matched. The CLI returned the same committed outcome and the same hit with the
new read generation. This establishes fixture coverage only. Product Topics
search remains unverified.

## Command record

Deno 2.9.8 ran from the repository root unless noted. Both the direct test
(36.941 s) and shuffled package test (48.195 s) passed 2 suites, 19 steps, 0
failures. The signed server configuration in `src/native.ts` worked for creation
and reopening. The root config is required when running the rehearsal script in
this checkout.

The following records the run with private paths expressed as variables. The
temporary harness, keys, copies, raw reports and build wrappers are disposable.
W contained a private `bin` ahead of Cargo. Its wrappers restricted the build
requests to the supplied release binaries and copied an existing inspector
decoder into the test directory for the decoder link step. No Rust build ran. An
initial wrapper covering only the server and compiler stopped in decoder setup
before the successful runs. The binaries were identified by digest, without
independent build attestations.

| Prebuilt executable             | SHA-256                                                            |
| ------------------------------- | ------------------------------------------------------------------ |
| release/commonfabric-row-server | `c378d662dd6d8c7266c97c54532fdfe54b3d6636731cf7eb13686893c85dbaaf` |
| release/commonfabric-compiler   | `f0e3a71e1d3e79f7b0fa52ddd00685521eb11c598f33de43accd6b84a392563b` |
| debug/cf-row                    | `39cb0b87a5522583d0f8aaa1bb560b577d99c54f002b5eed7782cf9a43f54912` |
| Test-only inspector decoder     | `ad51e1bca131199612fa34d60a5ea519e44af0c4ed10189285da33a2e934df2b` |

```sh
umask 077
export CARGO_TARGET_DIR=/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target
export TMPDIR="$W" PATH="$W/bin:$CARGO_TARGET_DIR/debug:$PATH"
(cd runtime/transition && deno task)
deno test -A --frozen runtime/transition/test/
(cd runtime/transition && deno task test)
cf-row --help
cf-row serve --help

CF_ROW_LISTEN=127.0.0.1:8310 deno run -A --frozen --config deno.jsonc \
  runtime/transition/rehearsal.ts --snapshot "$W"/input/*20261128*/*.sqlite \
  --target-dir "$W/scratch" --full --require-actual-carry --json > "$W/full.json"
```

For direct eligibility, `n` was `rapids`, `estuary` and `nov` in turn. For the
direct JSON check the source was `$W/input/topics-board-snapshot.json` with
`$W/json-direct.json` as its inventory and `$W/json-direct` as target.

```sh
deno run -A --frozen --config deno.jsonc runtime/transition/cli.ts \
  --source "$W/raw/$n" --config "$W/$n.json" --target "$W/raw-$n" \
  --identity "$W/transition.seed" --carry topics,comments --rehearsal --json \
  > "$W/raw-$n.json"
```

For the data checks the private preparation script staged the test Homes and
board described above. The pairs of `n` and `port` were `dec 8311`,
`rapids 8313` and `nov 8315`.

```sh
deno run -A --frozen --config deno.jsonc "$W/prepare.ts" "$n"
CF_ROW_LISTEN=127.0.0.1:$port deno run -A --frozen --config deno.jsonc \
  runtime/transition/cli.ts --source "$W/$n-copies" \
  --config "$W/$n-inventory.json" --target "$W/$n-target" \
  --identity "$W/transition.seed" --carry topics,comments --rehearsal --json \
  > "$W/$n-report.json"
```

The private drill harness ran `python3 "$W/drill.py" phase name` with phases
`backup`, `restore` and `check`. Its server wrapper used the following commands
for each target and restore. Restored ports were 8312 for December, 8315 for
November and 8312 then 8313 for Rapids. The wrapper waited for the listener and
sent SIGTERM to its child PID in a finalizer, then waited for exit.

```sh
CF_ROW_SIGNING_SEED_FILE="$dir/server.seed" cf-row serve \
  --config "$dir/open.json" --compile-mode in-process --listen "127.0.0.1:$port"
# In the client process, command was members or instances.
cf-row --server "ws://127.0.0.1:$port" --deployment "$server" --key "$key" \
  "$command" "cf://127.0.0.1:$port/$did"
deno run -A --frozen --config deno.jsonc "$W/live.ts" "$n" "$dir" "$port" live
```

The live checker used [readView](src/target.ts) for the filtered directory and
[compareViews](src/verify.ts) against a fresh inspector read for every Topics
instance. The independent search deployment used the following CLI operations
with the test transition key and a private client journal.

```sh
cf-row init "$W/search-target" --listen 127.0.0.1:8314 --creator-key "$W/transition.seed"
cf-row serve "$dir" --compile-mode in-process --listen 127.0.0.1:8314
# In the client process, CF_ROW_SERVER was ws://127.0.0.1:8314.
cf-row create --root "$lineage"
cf-row save "$space" "$W/probe/list.tsx" --first --lock "$W/probe/list.lock"
cf-row instantiate "$space" "$lineage" --root
cf-row call "$app/add" '{}'
cf-row outcome "$event"
cf-row read "$app/hits"
deno run -A --frozen --config deno.jsonc "$W/ui.ts"
```

The final archive comparison matched all nine file hashes and the recursive
path, inode, size, mode, modification time and change time inventory. No SQLite
sidecars appeared. All rehearsal listeners stopped.
