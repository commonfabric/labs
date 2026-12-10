---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Decisions and observations from running four interactive workloads on the implementation fork of Labs pull request 10481."
---

# Four playable workloads on the compiled row engine

The user asked to cast a vote on the new engine, to try the other three
workloads, and to proceed independently of reference hardware. The
[previous run](2026-12-10-compiled-row-browser-controls.md) exercised the
established runtime. We opened a separate loopback service and SQLite database
for this trial. Three Sol agents worked on the Rust evaluator, workload meaning,
and browser host. The integrating agent implemented the SQLite and HTTP host.

## Decisions and gaps

| Decision | What forced it and what remains open |
| --- | --- |
| Use a functional acceptance gate for this trial. | The plan sequences M3 after the reference measurements and the M1 and M2 gates. Waiting for hardware would provide no evidence about whether a person can cast a vote. The trial exercised small inputs. M0, Gate A, cold-open targets, and loaded commit latency still need their specified measurements. |
| Lower hand-authored plans to reusable Rust operations. | M3 allows a hand-written voting plan. We extended that choice to all four workloads and verified workload meaning independently. An early version parsed operations on every request. The server now verifies and lowers each plan at startup, and the Lunch Poll worker installs it once per Wasm instance. Module 03's canonical compiler representation, SSA slots, full type verification, and the authoring-language compiler remain open. |
| Give fixture bootstrap its own authority. | Opening every workload initially failed because the host tried to initialize rows as the visitor. Initialization now runs as an internal owner inside the transaction that creates the space. The browser receives a local writer identity. Production identity, grant transitions, and the general CFC correspondence proof remain open. |
| Preserve one mark per actor and option. | A vote count alone could hide two errors, duplicate ballots and the wrong ranking. The key uses the authenticated actor and option. Red counts sort ascending, green counts descending, then seed order breaks ties. Repeating a color removes it. Deliberately reversing the red sort made the meaning check fail. Verified profiles, day rollover, host changes, and reset remain open. |
| Predict only from rows the browser can read. | Lunch Poll's synthetic rows are public within this fixture. The server enables prediction only for an opted-in plan with unrestricted row reads throughout. A held request let the browser test observe the Wasm result before the server could reply. The host returns projected views for the other workloads. General partial replication and paired-worlds proofs remain open. |
| Commit rows and the dispatch receipt together. | Retrying a vote after a lost response could toggle the vote off. SQLite stores the accepted or refused result under space, actor, and event ID. A repeated payload receives the stored receipt. Conflicting reuse fails. The browser's Retry sends the original ID. Restart on the same port reuses the persisted local identity. Tests cover a process restart. Power-cut persistence, batching and the sequencer load targets need separate evidence. |
| Give Home-created rooms separately addressed conversations. | A room name alone could open a shared chat or let another actor guess the route. Home stores a per-actor directory. The host evaluates that actor's directory before opening its Chat partition. General stays shared. The test opened two private rooms and tried another actor's URL. Production room provisioning, invitations, and cross-space grants remain open. |
| Derive chat IDs from the actor and dispatch ID. | Caller-supplied keys let unrelated writers choose the same message key. An actor-qualified key survives retries, and a reply must target an existing root in the same room. The workload covers send and reply. Full thread windowing, edits, reactions and files remain open. |
| Make Topics numbering and the filing atomic. | A separate allocation call could duplicate numbers under concurrent filings or leave a gap after a failed write. The plan mutates counter and row in one turn. Reference creation checks source authorship and both endpoints. The fixture exercises public backlinks. Private backlinks, replies and activity ordering need other fixtures. |
| Publish a change notice after commit. | The browser rereads the current view after an event or a stream reconnect. The host filters personal activity before broadcasting it to subscribers so private changes cannot overflow someone else's queue. The store reloads the partition and recomputes the view. Incremental maintenance, retained deltas, bounded fan-out and large stores need further work. |
| Keep cookies and test data separate from the interactive instance. | Browsers share cookies across ports on a host. A cookie name derived from the listening port lets independent trial servers coexist. Restart tests reuse the port. A dedicated database preserves the user's actions independently of test runs. |

## What ran

- The native and browser builds ran the same five Rust evaluator cases. Native
  and WebAssembly ABI checks compared encoded replies and verified that a failed
  installation clears the previously prepared plan. The release module measured
  117,440 gzip bytes under the provisional 250,000-byte limit.
- Three independent browser contexts observed Salad rise to first and Noodles
  regain first after a recast. A held vote request exposed the worker prediction
  in the DOM. After a deliberately lost response, retrying the committed vote
  retained a single mark.
- The browsers sent a General message, replied, created a personal room from
  Home, and opened its chat. A second actor could use General and could neither
  read nor write the first actor's personal room. Two filings and an authored
  reference appeared to an independent Topics observer.
- The HTTP test stopped and reopened a child process against the same SQLite
  file and port. It recovered a ballot and its receipt, Home settings and
  directory, room messages, topics, and their reference. Concurrent filings got
  distinct numbers. The interactive database started with ten lunch options
  and zero ballots.
- The [meaning checker](../../../runtime/core/workloads/check-native.ts),
  [HTTP restart test](../../../runtime/core/server/tests/http_acceptance.py)
  and [browser smoke test](../../../runtime/row-client/test/smoke.cjs) capture
  these expectations. The [workload notes](../../../runtime/core/workloads/README.md)
  identify the fixture substitutions against the original pattern sources.
