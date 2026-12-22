---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Acceptance run for the proposed Topic 4786 changes on a disposable local server. Its account of the pullRequests export is wrong; tracker-provider-layouts.md corrects it."
---

# Tracker composition acceptance

The tracker read the Topics board and GitHub store from separate spaces on
one local server. The board and store compiled from unchanged source. The
tracker used the keyed `pullRequests` export without copying those rows into
a table or asking the store to materialize an array. A companion pattern
called `detail`, `byRepo` and `forPr` through typed instance references.

This run covered the [plan](../plans/live-instance-composition.md) for
[Topic 4786](http://top/4786). It used synthetic data, two test identities
and a local combination of the proposed changes. It did not update a
Watershed deployment.

## Sources and changes

The
[acceptance workloads](../plans/live-instance-composition.md#acceptance-workloads)
pin the three inputs. The runtime started at
[44f1fd54](https://github.com/commonfabric/labs/commit/44f1fd54e7e10bc7909d8e5de5d98cf3e91344d2).
The combination included these commits in the Labs repository.

| Change | Pull request | Revision |
| --- | --- | --- |
| Optional fields on child verbs | [10798](https://github.com/commonfabric/labs/pull/10798) | `6c4cadf304` |
| Reference guards and stored references | [10799](https://github.com/commonfabric/labs/pull/10799) | `8f1dcc1c18` |
| Repeated child applications | [10800](https://github.com/commonfabric/labs/pull/10800) | `b17b462d3e` |
| Typed instance bindings | [10801](https://github.com/commonfabric/labs/pull/10801) | `4990e2f13e` |
| Parameterized provider queries | [10802](https://github.com/commonfabric/labs/pull/10802) | `1b634b4de9` |
| Keyed and single-array projections | [10803](https://github.com/commonfabric/labs/pull/10803) | `2d689d37a7` |
| Compiler work and shared helpers | [10804](https://github.com/commonfabric/labs/pull/10804) | `c9b7b0efb7` |
| Named CLI values | [10805](https://github.com/commonfabric/labs/pull/10805) | `22da6b96e8` |
| First read of an unopened provider | [10807](https://github.com/commonfabric/labs/pull/10807) | `9332a1c417` |

The two-identity server run used `db9d1c0477` for the compiler work.
After the list parameter adjustment in `c9b7b0efb7`, both tracker variants
passed the native suite again.

The scratch copy of the tracker at `7f03e9ab` had three changes.

1. Use `pullRequests` in place of `pullRequestItems` in the store interface,
   consumer, test and fixture. Keep the return type an array.
2. Use `note?: string` in the status verb and handler. Omit the note on
   quick advance and update the stored note only when one arrives.
3. In a second version, move the calls to `mergePullRequests`,
   `buildTopicRollups` and `sortDecisions` into local constants just before
   the return. Export the three names. Test both versions.

The Topics inputs were `ui.tsx`, `board.ts` and `audit.ts` at `44f1fd54`.
The store used `cf-github-store/main.ts`, `connector-rows.ts` and
`small-store.ts` at CFS revision `346aff08`. The last two files were
siblings of the store directory. Recompiling the providers supplied field
names and result shapes for the new bindings.

## Run the same checks

From a checkout containing the changes, the following commands exercise
the permanent regressions. The server tests create their own spaces.

```sh
deno task check-row-patterns
bin/cf test --seed 4786 patterns/
deno task integration shell row-shell-browser
cd runtime/core
cargo test --locked -p commonfabric-core-compiler
cargo test --locked -p commonfabric-core-workloads --test pattern_test
cargo test --locked -p commonfabric-core-server --test space_admin_wire
cargo test --locked -p commonfabric-core-exec --lib eval::member::
cargo test --locked -p commonfabric-core-cf --test directory named_batches
cd ../..
```

The additional tracker tests ran in a scratch directory with the three
source trees under a common root. The native runner used
`bin/cf test --root "$root" --seed 4786 "$file"` for each entry. The 14
entries ran 23 tests, including the tracker suite with each helper layout,
both real providers together, a query for a nested review, optional lists,
a table reference, a setter and two providers with different array layouts.

For the live run, start `bin/cf dev` with an empty directory and a test key.
Use `cf create` three times. Save each source with `cf save --first` in its
own space, with the store's parent directory as its import root. Instantiate
the board and store first. The shell variables below hold their instance
addresses, the tracker space, its saved lineage and the path to the JSON
result of saving the tracker.

```sh
bindings=$(jq -cn --arg b "$board" --arg g "$store" \
  '{topicsBoard:$b,githubStore:$g}')
early=$(bin/cf instantiate "$space" "$lineage" --bindings "$bindings" |
  jq -r .instance)
late=$(bin/cf instantiate "$space" "$lineage" | jq -r .instance)
bin/cf read "$early/topicsLive" --named
bin/cf read "$late/topicsLive" --named
for input in topicsBoard githubStore; do
  slot=$(jq -r --arg key "input:entry#M1Tracker.$input" \
    '.lock|fromjson|.exports.active[$key]' "$saved")
  value=$(printf '%s' "$bindings" | jq -c --arg key "$input" '.[$key]')
  bin/cf bind "$space" "$late" "$slot" "$value"
done
```

The final argument of `cf bind` is JSON. Keep the quotes on a JSON string.
For the companion, declare a board with `activity` and `detail`, a store
with `pullRequests`, `byRepo` and `forPr`, and two ordinary inputs, `issue`
and `repo`. Bind them to the same addresses, 1 and `acme/app`. Compare
`store.byRepo({repo}).at(0)?.title` with
`store.pullRequests.filter(r => r.repo === repo).slice(0, 1).at(0)?.title`.
Read the first thread title and reply count from
`board.detail({number: issue, start: 0})`. Follow the first title in
`board.activity.slice(0, 1)` with `cf follow --named`.

## Observations

- **Cold start.** Before opening either provider, the early tracker saw
  `topicsLive = true` at revision 0. The activity window and the store were
  empty. The late tracker initially saw `topicsLive = false`. Before the
  first-read fix, even the early tracker could show false until a direct
  board read. The wire suite also checked the first read by a second viewer.
- **Board activity.** Add topic 1 to each tracker. File Lunch and Break
  with `board.file`, then comment on Lunch using its row address from
  `activity`. The followed title went from empty to Lunch, Break and Lunch.
  Both trackers showed one comment on Lunch. The board reached revision 3
  while the tracker's snapshot revision stayed at 0. Changing the detail
  argument from 1 to 2 changed the title to Break and the reply count from
  one to zero.
- **Store queries.** Publish the two-row batch from the store test with
  named fields. Both the array expression and `byRepo` returned Older open
  PR for `acme/app`, then Merged PR after changing the input to `acme/lib`.
  Publishing a new digest with the second title changed to Updated PR
  changed both results. The native `forPr` test read the nested reviewer.
- **Two viewers.** Add 100 unrelated rows to the batch. Compare the ordered
  triples of repository, number and title from the store and both trackers.
  All three agreed on 102 rows for the owner and zero for the reader. The
  reader still saw Lunch. After granting the second identity ownership of
  the disposable store space, that identity published one row titled Second
  owner only. Its direct and composed reads returned just that row. The
  first identity still saw 102 rows and Updated PR.
- **Revocation.** Revoke the second identity's read access to the board
  space while following the companion's newest title. The stream ended with
  a `not-found` refusal. A fresh read also failed. The optional tracker
  showed `topicsLive = false` and the first identity kept access.
  Restoring access brought Lunch back.
- **Replacement and restart.** Trying to bind the store as a board returned
  `invalid` and the late tracker retained revision 3. Binding another board
  gave revision 0, then 1 after filing New board. A separate handler stored
  the board in an initially absent `PerSpace<InstanceRef<Board>>` field and
  followed both the original and replacement revisions. After restarting
  the server the early tracker read 3, the late tracker and setter read 1,
  the private counts remained 102 and 1, and the revocation still held
  before the new grant.
- **UI and compiler.** Chrome dispatched the child verb with and without a
  note. Two clicks on the fourth tab left the first tab at zero and the
  fourth at two. The compiler accepted a 275-step chain with 120 independent
  outputs and rejected expanding the chain into all 120 under the default
  work limit. The base compiler already distinguished a shallow module
  over the marker limit from an expression over the nesting limit.

## Cost of a two-row result

The executor test `the_provider_seeks_only_the_callers_matching_rows`
compared a simple equality query and a filtered prefix over the same
synthetic rows. One row was outside the caller's selection. The test checked
the same row identities, order and existence information. These measurements
describe this fixture on macOS. The full GitHub store has additional logic.

| Source rows | Cold index entries visited | Warm indexed rows read | Rows scanned without an index | Rows transferred | Estimated transfer allocation |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 99 | 2 | 99 | 2 | 2,954 bytes |
| 10,000 | 9,999 | 2 | 9,999 | 2 | 2,954 bytes |

A warm miss still read one row for the membership label. The filtered
prefix bounded what crossed the binding, while source work grew with the
input. The indexed query paid for the initial build. The byte figure came
from `transfer_size` for the selected window. Both spaces ran in one process,
so this measures estimated allocation. There was no inter-server network
transfer to measure.

## Boundaries

- The local run covered spaces on one server. Separate authorities and
  previously compiled providers without the new shape metadata were outside
  the run. A stored row reference and a projected record have different
  types. Use a record projection for a consumer asking for record fields.
- Direct literal prefix windows and simple string equalities can reduce
  transfer. Other expressions can still scan or materialize a full result.
  The indexed example does not establish a constant cost for arbitrary
  queries or for every update.
- Static child instances had independent session state. A separate experiment
  that tried to update both parent and child state from one handler still
  failed. A parent space value was missing on replay in one variant and a
  parent session edit did not appear in the other. The tracker checks
  exercised independent children and forwarded verbs. Dynamic child selection
  was outside those checks.
