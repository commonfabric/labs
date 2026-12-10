# Qualify a compiled row runtime reference machine

[M0.6](../plans/compiled-row-runtime/m0-controls-and-floors.md#m06-the-reference-machine)
qualifies one server and its storage path for the durable targets in
[Targets and measurement](../specs/compiled-row-runtime/01-targets-and-measurement.md#reference-hardware).
The owner names the reference machine after qualification. A candidate needs a
sync that reaches stable media and completes in about one millisecond.

Record the machine model, CPU, memory, OS and kernel build, filesystem and mount
options, SQLite library version, storage topology, and exact physical device
model and firmware. Identify any cache between the filesystem and physical
device, including the controller, hypervisor, or storage service. For a machine
with multiple devices, identify the device that backs the scratch volume used in
the test.

## Probe the candidate volume

From the repository root, pass an existing scratch directory on the candidate
filesystem. The command uses the same SQLite binding as the memory package and
creates a private probe database. It warms the WAL and times a transaction that
inserts one row and commits, then checks every marker with a second connection.
It emits the raw samples and requested SQLite configuration for the results
script to record. Time spent opening the database, warming it, and checking the
result is outside the sample.

```sh
deno run -A runtime/memory/scripts/compiled-row-sync-probe.ts probe /path/to/scratch 300
```

The probe uses WAL with `synchronous=FULL` and automatic checkpoints disabled.
SQLite requests a WAL sync on each commit in this mode. The probe also enables
`fullfsync` on macOS to request `fcntl(F_FULLFSYNC)` from SQLite's VFS. The
current memory engine's ordinary store uses `synchronous=NORMAL`. Its optional
durable commit path sets `synchronous=FULL` for the transaction, with the
connection's existing `fullfsync` setting. Record the actual configuration and
successful sync of each timed path. For a matched comparison, both arms must use
the same sync.
[SQLite PRAGMA documentation](https://www.sqlite.org/pragma.html#pragma_synchronous)

A successful commit and immediate readback leave stable media unverified. To
qualify the call under T-TGT-5, keep one of the following evidence records with
the measurement.

- **Device-level check.** Trace the successful OS sync call on the probe WAL
  descriptor and correlate it with the device write and flush or
  force-unit-access operations and their completions, before the commit
  acknowledges. Record the evidence that those completions imply stable media
  for the exact device firmware and cache configuration, such as documented
  power-loss protection for the active write cache. Preserve raw traces, tools,
  versions, timestamps, and the volume-to-device mapping.
- **Power-loss check.** On a dedicated candidate and scratch volume, use a
  separate supervisor to record the armed probe's acknowledgement, then remove
  device power at that boundary before a checkpoint, process shutdown, or
  orderly shutdown can complete. Record how the supervisor establishes the cut
  timing and loss of power to the device and its volatile caches. After power
  returns, verify the exact acknowledged marker and database integrity. Repeat
  with fresh markers and record every attempt and outcome, including any
  acknowledged marker that is missing or corrupt.

## Run the power-loss marker check

Run the armed probe with stdin held open by the supervisor. The probe creates a
new private directory, prints the database path and a unique marker after its
commit returns, and leaves the connection and WAL open while waiting on stdin.
Closing stdin ends the probe normally and leaves its scratch database for an
ordinary functional readback.

```sh
deno run -A runtime/memory/scripts/compiled-row-sync-probe.ts arm /path/to/scratch
deno run -A runtime/memory/scripts/compiled-row-sync-probe.ts verify /path/to/recovery/probe.sqlite MARKER_FROM_ACK
```

After a power cut, preserve the recovered database and any adjacent `-wal` file
together before another process opens them. Verify copies of those files in a
private, writable recovery directory, using the original filenames. Omit the
volatile `-shm` file. SQLite can reconstruct its WAL index there even though the
verifier opens the database read-only. The database and WAL in the original
evidence remain untouched.
[SQLite read-only WAL recovery](https://sqlite.org/wal.html#readonly)

A missing marker, marker mismatch, or integrity error fails verification.
Associate the verifier's output with the supervisor's acknowledgement and
power-loss record. An error opening a recovery copy is an incomplete check. The
probe and verifier do not control or detect power loss.

## Candidate status

The Mac17,11 Apple M5 Max candidate uses an internal APPLE SSD AP2048Z through
Apple Fabric on APFS. Stable-media status is unverified. Before it can provide a
durable figure, this storage path needs a successful T-TGT-5 check correlated to
the VFS path the workload actually exercises. The owner has yet to select the
reference machine.
