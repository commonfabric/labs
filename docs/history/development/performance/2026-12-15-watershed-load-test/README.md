---
status: historical
created: 2026-12-15
archived: 2026-12-15
reason: "Capacity measurements of a pinned compiled-row server on one GCP c4-highcpu-32."
---

# Watershed compiled-row capacity

## How many users can one c4-highcpu-32 hold?

**For small edits across ten-person Shared Note spaces, budget around 120
edits/s across the host.** Signed sessions alone were cheap by comparison. All
20,000 connected in the largest completely successful idle run. A single hot
room had a much lower write ceiling because each edit updated every subscriber
in one serialized turn.

At one edit every five seconds, **600 users passed in both windows**. At 700 the
minute passed but the ten-second trial missed both latency targets. At 750 both
trials missed. The one-minute run returned 146.82 receipts/s against 150/s
offered, with 1,210 ms receipt and 1,313 ms peer p95. At the lighter
one-edit-per-30-seconds pace, 3,750 users just cleared 100 ms at 97.9/89.0 ms.
Use the lower 3,500-user point (48.5/44.4 ms) where latency margin matters.

| Workload                               | Both p95s <100 ms | Both p95s <250 ms | Throughput held             | Observed degradation                              |
| -------------------------------------- | ----------------- | ----------------- | --------------------------- | ------------------------------------------------- |
| Shared Note, 1 edit/user/30 s          | 3,750 users       | 3,750             | 4,000                       | 4,000 reached 265/258 ms                          |
| Shared Note, 1 edit/user/5 s           | 700               | 700               | 700                         | 700 varied by run, 750 exceeded 1 s over a minute |
| Shared Note, 1 edit/user/s             | 130               | 130               | 130                         | 150 reached 632/942 ms                            |
| Authored room, 1 post/user/5 s         | 500               | 500               | 500                         | 1,000 reached 1,098/1,311 ms                      |
| Authored room, 1 post/user/s           | 150               | 150               | 150                         | 200 reached 3,255/3,034 ms                        |
| One Shared Note, 10 subscribers        | 30/s              | 30/s              | 30/s                        | 60/s delivered 10.6/s                             |
| One Shared Note, 30 subscribers        | 10/s              | 10/s              | 10/s                        | 66/62 ms at the only rate tested                  |
| One Shared Note, 50 subscribers        | None confirmed    | 6/s               | 6/s                         | 10/s reached 2,536/3,480 ms in 30 s               |
| One Shared Note, 100 subscribers       | None confirmed    | None confirmed    | 3/s                         | 2/s and 3/s both reached 261/241 ms               |
| One Shared Note, 250 / 500 subscribers | None seen         | None seen         | 2/s and 1/s in short probes | Receipt p95s were 368 and 683 ms                  |

Sharded rows have ten subscribers per space. Single-room rates are edits per
second for the entire room. Latency pairs give the receipt first, then the peer
result. The 250- and 500-subscriber probes are exploratory. The authored room
exercises a ten-message CFC projection. It does not predict the capacity of a
full FabriChat deployment.

**Reading the limits.** Each latency column requires both durable receipt and
peer delivery p95 below its threshold. A qualifying run has at least 300
commits, all requested sessions and edits, every expected peer delta, no
reported errors and at least 98% of the target receipts inside the offer window.
The 2% allowance accounts for edits sent near the boundary. The throughput
column drops the p95 requirement to show where the queue starts reducing the
delivered rate. Results are the largest tested passes in any qualifying run,
with the next higher point where available. They are bounds for these windows,
without reserve for production traffic.

The [raw measurements](results.jsonl) contain one object per run. Server
revision, batch name and storage medium were added during collation. Runs are
grouped by batch. A run number is its one-based line number. The generator
evolved during measurement. Earlier records omit the later forced-stop and
departed-thread flags. The final driver adds the authored room and handles
partial rounds of writers. The server executable stayed fixed. Only complete
records from the matrix are included.

## What became saturated

### Many spaces

The first shared limit was the eight directory workers. In this build,
[session dispatch](../../../../../runtime/core/server/src/session/socket.rs#L354)
acquires the space turn and sends the work to
[`HttpState::lookup`](../../../../../runtime/core/server/src/http.rs#L1115).
Eight threads drain a channel with eight slots. Waiting senders incur additional
delay. Socket I/O runs elsewhere.

- In the 10-second runs with ten users per space, increasing the offer from 120
  to 140 to 150 edits/s raised commit p95 from 44 to 275 to 859 ms. In-window
  throughput went from 119.6 to 138.9 to 137.3/s. At 150/s the peer p95 was
  already 1,166 ms. The generator's send timing stayed within 2 ms at p95 for
  these rows.
- Over a minute the same 120 and 140/s offers delivered 119.95 and 139.93
  receipts/s, with commit p95 of 37 and 44 ms. At 140/s the later run used 3.68
  worker cores and had 3,594 futex samples out of 9,528, well below the pressure
  in the 10-second run. This explains why a single number for the maximum safe
  write rate would be misleading. These are independent runs on fresh data. They
  do not isolate why the service cost changed. At 150/s for a minute, worker CPU
  rose to 5.78 cores with only 468 of 9,736 samples in futex waits. At 160/s,
  171 receipts were outstanding after the drain and p95 exceeded five seconds.
  The driver used under 5% of one CPU during each of those minute-long write
  phases.
- In runs 38–40 the workers went from 2.84 to 5.69 to 5.79 CPU cores. Futex
  waits dropped from 800/1,592 samples to 72/1,600 and 62/1,720. Futex samples
  can also reflect lock contention. At 140/s there were 205 journal commit waits
  and 78 folio waits. The worker pool was busy doing CPU work and waiting on
  storage while most of the machine's 32 logical CPUs remained available. These
  samples identify where work queued. They do not measure queue length or
  individual sync calls.
- The store uses
  [WAL](../../../../../runtime/core/store/src/binding/mod.rs#L596) and
  [FULL synchronization](../../../../../runtime/core/store/src/binding/connection.rs#L152).
  At 200/s for ten seconds, Hyperdisk delivered 137.0 receipts/s with 4,218 ms
  p95 (run 49). With the same shape on tmpfs, journal and folio waits
  disappeared, worker CPU rose from 5.70 to 7.03 cores, and throughput was
  128.3/s with 45 writes still open (run 43). The queue persisted without the
  block device. This single control cannot rank the two storage backends or
  attribute the knee solely to SQLite sync latency. The RAM run has no
  power-loss durability and is excluded from capacity.
- Above saturation the receipt rate can fall sharply. For example, at 500
  offered edits/s only 50.8/s returned within five seconds. Counting all late
  receipts against the five-second window would inflate throughput. Missed
  deadlines do not establish lost writes.

### One hot space

The server takes a
[per-space lock](../../../../../runtime/core/server/src/directory/create.rs#L854).
Within the turn,
[publication](../../../../../runtime/core/server/src/directory/routing.rs#L1509)
walks subscribers, checks each demand, releases its projection and encodes a
batch. Even a tiny title change has work proportional to the number of readers.
An author's receipt can be queued partway through the walk.

The low-rate probes for 10, 50, 100, 250 and 500 subscribers had median commit
times of 29, 88, 156, 356 and 677 ms. The last three imply roughly 1.3–1.4
additional ms per subscriber over that range. These short probes show the trend
only. At 50 subscribers and four edits/s, the initial 20 samples suggested a 95
ms p95. The 300-edit repeat measured 113 ms, so the table excludes the initial
pass. At 100 subscribers, both 300-edit runs (two and three edits/s) took about
261 ms at p95. Reducing the offer alone did not meet the target. With 100
subscribers at five edits/s for a minute, the whole server averaged 95% of one
CPU, 9,079 of 10,336 directory samples were futex waits, and peer p95 exceeded
13 seconds with 33 open writes. With 50 subscribers at ten edits/s, commit p95
rose from 702 ms over ten seconds to 2,536 ms over thirty. A single space ran
out of time to publish before the shared pool ran out of workers.

### Idle occupancy and mass wake

- At 100 active Counter spaces, going from 500 to 10,000 subscribers added about
  176 KiB of RSS per socket. With 5,000 subscribers, increasing the space count
  from 100 to 500 added about 1,145 KiB and 11 FDs per space. The FD snapshots
  fit 14 fixed descriptors plus one per socket and 11 per space for the idle
  runs. The default SSH limit would have been too low even for 100 separate
  spaces.
- All 20,000 subscribers connected and answered a ping. At 28,500 attempts there
  were 271 setup failures. The first was Linux error 99, cannot assign requested
  address. The generator had 28,232 ephemeral ports for one source address and
  destination. The 28,229 successful connections used 31,378 server FDs and 5.09
  GiB RSS, with 1.91 ms ping p95. Testing a higher ceiling needs additional
  source addresses or load hosts.
- At 200, 500 and 1,000 simultaneous cold spaces the subscription batches took
  1.15, 2.85 and 5.69 seconds, about 175 spaces/s. At 1,000, the separate login
  burst had 1.06 s p95 and the first window had 5.44 s p95. In the 20,000-user
  ramp with bursts capped at 256 the signed login rate was 4,398/s. Some bursts
  showed a roughly one-second tail. Without a packet trace the cause of those
  tails is unresolved. Auth CPU stayed below machine capacity. Login timings
  include transport and cryptography on both sides.

## Failures and interpretation

All but run 57 sent every scheduled event. That run issued 9,998 of 10,000
writes. The last two slots fell within one millisecond of the end of the offer
window and the driver stopped sending at the deadline. The driver counted zero
write refusals and zero detected socket disconnects. Its disconnect counter
recognizes closes, EOF and reset or closed errors. The first reported error in
each affected write run was the five-second drain deadline. A pending event has
no observed outcome. Orphans may be peer deliveries for writers whose receipts
did not arrive in time. The driver cannot pair those observations reliably, so
the distributions exclude them. Do not infer reliability or tail bounds from the
overloaded rows.

Two collection failures during development warranted repeats. At 2,000 users
offering one edit/s each, an isolated child took longer than 30 seconds to stop
after overload. The wrapper terminated that child and now preserves the record
when it has to kill a child. Run 57 reproduced the shutdown timeout with 9,436
open events. Repeat this with `note:2000:200:10000:5:256`. In a separate pass an
observed thread exited before the final CPU snapshot. The sampler now flags such
exits and keeps the last CPU count as a lower bound. A worker count above eight
means the name filter also saw a transient thread. Treat those samples as
approximate.

## Machine, endpoint and source

Measurements on December 15, 2026 used GCP project `commontools-core`, zone
`us-west1-a`, instance `watershed` (`c4-highcpu-32`). The host reported Ubuntu
24.04.5 LTS, Linux `7.0.0-1021-gcp` on x86-64, Intel Xeon Platinum 8581C at 2.30
GHz, one socket, 16 cores with two hardware threads each, 32 vCPUs, 62 GiB RAM
and no swap. Initially 61 GiB was available. The root volume had 93 GiB free.
GCP reported Hyperdisk Balanced at 3,600 IOPS and 290 MiB/s for each disk.
Temporary stores lived on the 100 GB boot disk under `/tmp`, separate from the
300 GB live volume at `/srv/cf-row`. The one explicitly labeled memory control
used `/dev/shm`.

- IAP SSH started with a 1,024 soft and 1,048,576 hard open-file limit. The
  measurement shell used `ulimit -n 131072` for both processes. `fs.file-max`
  was 9223372036854775807. The IPv4 ephemeral port range was 32768–60999,
  `tcp_tw_reuse` was 2, and both `net.core.somaxconn` and
  `net.ipv4.tcp_max_syn_backlog` were 4096. No host tunables changed.
- Initial live service `cf-row.service` ran as `cf-row`, PID 37848, soft and
  hard FD limits 1048576. Its command was
  `/opt/cf-row/current/cf-row serve /srv/cf-row/deployment`. The release symlink
  identified `72827778d99252b5c6ad5c4b30a6e31295175e76-810cedadf3a2`. The
  service was idle at inspection. No benchmark traffic went to the public
  endpoint. TLS, Tailscale, geographic latency and browser rendering are outside
  these figures.
- The measured binary was a fresh Linux release build of
  `commonfabric-row-server` at `079e95454cbb2a252b401412a3bfbd254b487558`, the
  local and origin `compiled-row/v2` tip at the initial check. Rust 1.93.0 and
  the native C tools were installed in the temporary work directory. The
  instance initially had Git and Python 3, with no Rust, C compiler or Deno on
  PATH. Server and generator shared CPUs. Runs were serialized. Short fixture
  smoke checks and generator builds during development could add background
  load. There was no CPU pinning or page-cache eviction.

## What a sample includes

The
[Rust driver](../../../../../runtime/core/workloads/src/bin/load_test/main.rs)
uses the native protocol codec and a separate WebSocket and ML-DSA-65 principal
for each actor. Setup creates signed spaces and assigns the other members writer
access offline, following the server test fixture. The owner saves the compiled
source and creates the root over the protocol. A separate setup listener uses
in-process compilation and closes the stores. Each measurement starts a new
release process with an ephemeral loopback listener and its own data directory.
Application state starts at its defaults. No preloaded message history or
long-lived store is represented.

- Counter increments the value in `patterns/examples/counter/main.tsx`. Idle
  users subscribe to its value. Shared Note uses
  `patterns/apps/shared-note/main.tsx`, calls `setTitle` with distinct strings
  and subscribes to `title`. This measures a small edit, excluding rich text and
  comments.
- The
  [room source](../../../../../runtime/core/workloads/src/bin/load_test/fixture.rs)
  compiles an authored message stream with `WriteAuthorizedBy` on the collection
  and `AuthoredByCurrentUser` on the body. Each post uses the issuer and time
  from the handler context and retains ten messages. Everyone subscribes to the
  latest messages. This is a workload fixture. A FabriChat rename attempt
  returned an evidence refusal, and exploratory Lunch Poll and Topics
  subscriptions returned `NotFound` for some actors. Those trials supplied no
  capacity figures. The room results describe this bounded conversation only.
- The handshake starts just before opening the socket and ends after
  verification of the signed welcome. Throughput includes local key derivation
  and request scheduling. The driver then subscribes every successful socket and
  waits for its nonempty first window. The burst argument bounds concurrent
  requests in each setup phase. A matching WebSocket pong on every socket checks
  responsiveness after subscription. Idle measurements end there. They establish
  simultaneous occupancy, without a long soak, lease renewal or reconnection
  test.
- Writers start after every pong. A fixed open-loop schedule spreads events
  uniformly over the window, cycling through actors. Actor index modulo space
  count chooses the room. In rows with fewer events than users, only the first
  scheduled actors write. All users subscribe. No reply delays the next
  scheduled write. The driver records lateness separately.
- Latency starts at the client send boundary. A commit requires the matching
  client event ID and a committed receipt. The writer's accompanying delta gives
  its ordinal in the shared output stream. Every socket subscribes before writes
  begin. Each accepted edit produces a single nonempty delta in publication
  order for every subscriber. The join uses space and ordinal because projection
  positions can repeat. Peer latency runs to receipt of the corresponding binary
  frame, excluding the author. It may precede the author's receipt. This assumes
  an isolated space with no concurrent external edits. The driver decodes deltas
  and checks counts, without comparing every rendered field.
- `frames_s` counts received application frames including writers. `peer_s`
  counts matched peer deliveries. Both and `commits_s` use the original offer
  window, excluding up to five seconds allowed for late deliveries. Open events
  may still commit after the cutoff. Successful rows require a complete peer
  count. A deadline on a reading socket counts as an error even when that socket
  has no unacknowledged write.
- The [Linux wrapper](../../../../../runtime/core/workloads/load.py) samples
  process counters at phase boundaries. CPU is wall-time normalized from 100 Hz
  process ticks. One fully occupied vCPU is 100%, all 32 are 3,200%. Short
  bursts are sensitive to tick rounding. RSS is resident process memory, peak is
  Linux VmHWM, and open FDs are snapshots. Database and WAL growth includes
  startup of active spaces and initial reads. A checkpoint can move bytes
  between files. File length is independent of how many bytes the disk actually
  wrote.

These are short capacity probes on this host. The
[measurement specification](../../../../specs/compiled-row-runtime/01-targets-and-measurement.md)
requires at least 300 samples for p95 and 30 for a median. Smaller samples are
exploratory order statistics only. Percentiles use nearest rank. Peers of a
single commit share work, so their samples are correlated. The sweeps were not
randomized repeated comparisons, and no physical sync counts, post-seed row
census or screen timings were taken. These socket endpoints and this GCP disk do
not establish a reference-hardware performance gate.

The Linux binary SHA-256 values at the end of the sweep were
`672e93bd39ad176f136df275b021b5501105d827c1746c9e4c1e3f12850487d1` for the
server and `95485877216791711f5e73f93cbdddd15d49224aca9746cc61e5c42e3f1bde2b`
for the final load client. The final driver sources, manifest, lockfile and
Python wrapper on the instance matched the local files by SHA-256.

### Teardown and verification

The 72 raw lines matched by SHA-256 before adding the three provenance fields. A
separate replay check completed 13 posts by eight users in three rooms and 100
Shared Note edits by 100 users in ten spaces. Both completed with all expected
deliveries. A final `ps` and `df` check at 20:25:46 UTC found no load clients or
isolated servers. The 2.1 GiB temporary source, tools and store tree was
removed. No temporary `row-load-*` directories remained in `/tmp` or `/dev/shm`.
Root had 93 GiB available, the service volume had 280 GiB available and shared
memory was empty. The initial release symlink was unchanged. Systemd reported
`active`, PID 37848 and zero restarts.

## Connected subscribers and cold spaces

Each row starts with a fresh Counter process. The last three rows extend the
100-space burst to 200, 500 and 1,000 separate spaces. CPU is percent of one
vCPU during login and subscription respectively. RSS is MiB with all successful
subscriptions still open.

| Tried | Ready | Spaces | Burst | Logins/s | Login p95 ms | First p95 ms | Ping p95 ms | RSS    | FDs   | Auth CPU | Read CPU |
| ----- | ----- | ------ | ----- | -------- | ------------ | ------------ | ----------- | ------ | ----- | -------- | -------- |
| 100   | 100   | 100    | 100   | 3549     | 25.406       | 607.137      | 0.392       | 176.1  | 1214  | 602      | 647      |
| 500   | 500   | 100    | 256   | 5107     | 63.357       | 612.964      | 1.546       | 247.5  | 1614  | 806      | 688      |
| 1000  | 1000  | 100    | 256   | 887      | 52.932       | 605.594      | 1.708       | 332.5  | 2114  | 137      | 695      |
| 2500  | 2500  | 100    | 256   | 1864     | 52.293       | 586.513      | 1.915       | 589.3  | 3614  | 291      | 719      |
| 5000  | 5000  | 100    | 256   | 4338     | 38.016       | 305.338      | 1.893       | 1019.7 | 6114  | 691      | 757      |
| 5000  | 5000  | 500    | 256   | 3047     | 51.492       | 1448.289     | 1.9         | 1467.0 | 10514 | 490      | 710      |
| 10000 | 10000 | 100    | 256   | 4165     | 45.123       | 31.808       | 1.718       | 1879.2 | 11114 | 681      | 793      |
| 20000 | 20000 | 200    | 256   | 4398     | 67.368       | 31.787       | 1.657       | 3708.3 | 22214 | 690      | 805      |
| 28500 | 28229 | 285    | 256   | 3764     | 98.823       | 30.115       | 1.914       | 5216.6 | 31378 | 590      | 800      |
| 200   | 200   | 200    | 200   | 3971     | 46.68        | 1117.352     | 0.925       | 307.2  | 2414  | 615      | 648      |
| 500   | 500   | 500    | 500   | 458      | 1043.206     | 2726.018     | 2.04        | 695.7  | 6014  | 72       | 676      |
| 1000  | 1000  | 1000   | 1000  | 892      | 1060.764     | 5435.651     | 5.487       | 1347.9 | 12014 | 143      | 674      |

Durations below list p50 / p95 / p99 / max. All cold-burst logins finish before
the subscription burst starts. The first response includes authorization, wake,
projection and transport. These are fresh server processes with the host page
cache left intact.

| Spaces | Login ms                         | First ms                          | First batch s | Peak MiB | FDs   |
| ------ | -------------------------------- | --------------------------------- | ------------- | -------- | ----- |
| 100    | 23.5 / 25.4 / 26.4 / 27.0        | 342.7 / 607.1 / 615.3 / 616.4     | 0.617         | 176.1    | 1214  |
| 200    | 31.6 / 46.7 / 48.1 / 48.2        | 599.7 / 1117.4 / 1149.2 / 1151.3  | 1.152         | 307.2    | 2414  |
| 500    | 60.3 / 1043.2 / 1044.6 / 1056.3  | 1464.5 / 2726.0 / 2842.8 / 2849.7 | 2.851         | 695.7    | 6014  |
| 1000   | 100.0 / 1060.8 / 1064.1 / 1075.5 | 2911.3 / 5435.7 / 5658.9 / 5692.3 | 5.694         | 1347.9   | 12014 |

## Write and peer delivery curves

Run numbers identify lines in the JSONL file. Times list p50 / p95 / p99 / max
in ms. Rates count frames or committed receipts inside the offer window. Peer/s
excludes the author. Lag is send lateness in ms. Sample counts and latencies
include the drain. Open counts unanswered events at cutoff. Errors count
affected sessions, and orphans count deltas without a matching observed commit.
A row with open events or errors has censored tails.

### Shared Note, one edit per user every 30 seconds

| Run · users/spaces | Sent/goal | s  | Goal/s | ACK/s  | Frames/s | Peer/s | Lag p95 | ACK/peer n | ACK ms                       | Peer ms                      | Open | Errors | Orphans |
| ------------------ | --------- | -- | ------ | ------ | -------- | ------ | ------- | ---------- | ---------------------------- | ---------------------------- | ---- | ------ | ------- |
| 30 · note 100/10   | 100/100   | 30 | 3.33   | 3.33   | 33.3     | 30.0   | 1.325   | 100/900    | 36.7 / 41.6 / 44.2 / 44.3    | 31.0 / 38.3 / 41.6 / 44.2    | 0    | 0      | 0       |
| 31 · note 250/25   | 250/250   | 30 | 8.33   | 8.33   | 83.3     | 75.0   | 1.731   | 250/2250   | 33.6 / 37.2 / 39.7 / 41.3    | 27.9 / 34.6 / 36.6 / 41.3    | 0    | 0      | 0       |
| 32 · note 500/50   | 500/500   | 30 | 16.67  | 16.67  | 166.7    | 150.0  | 1.091   | 500/4500   | 32.2 / 36.3 / 38.3 / 44.9    | 26.6 / 33.5 / 36.3 / 44.9    | 0    | 0      | 0       |
| 33 · note 1000/100 | 1000/1000 | 30 | 33.33  | 33.30  | 333.2    | 299.9  | 1.285   | 1000/9000  | 31.5 / 35.5 / 38.1 / 55.2    | 25.6 / 32.6 / 35.7 / 55.2    | 0    | 0      | 0       |
| 34 · note 2000/200 | 2000/2000 | 30 | 66.67  | 66.60  | 666.2    | 599.6  | 1.441   | 2000/18000 | 31.9 / 40.5 / 43.4 / 51.9    | 26.3 / 35.1 / 40.3 / 51.9    | 0    | 0      | 0       |
| 44 · note 3500/350 | 3500/3500 | 30 | 116.67 | 116.50 | 1165.4   | 1048.9 | 1.643   | 3500/31500 | 38.2 / 48.5 / 53.5 / 64.5    | 32.6 / 44.4 / 49.2 / 64.5    | 0    | 0      | 0       |
| 63 · note 3750/375 | 3750/3750 | 30 | 125.00 | 124.83 | 1248.5   | 1123.7 | 1.717   | 3750/33750 | 41.7 / 97.9 / 114.6 / 133.2  | 34.8 / 89.0 / 108.2 / 131.3  | 0    | 0      | 0       |
| 35 · note 4000/400 | 4000/4000 | 30 | 133.33 | 132.30 | 1323.3   | 1191.0 | 1.683   | 4000/36000 | 47.3 / 265.5 / 278.1 / 290.1 | 42.2 / 258.5 / 271.8 / 290.1 | 0    | 0      | 0       |

### Shared Note, one edit per user every 5 seconds

| Run · users/spaces | Sent/goal | s  | Goal/s | ACK/s  | Frames/s | Peer/s | Lag p95 | ACK/peer n | ACK ms                              | Peer ms                             | Open | Errors | Orphans |
| ------------------ | --------- | -- | ------ | ------ | -------- | ------ | ------- | ---------- | ----------------------------------- | ----------------------------------- | ---- | ------ | ------- |
| 1 · note 100/10    | 100/100   | 5  | 20.00  | 20.00  | 200.0    | 180.0  | 1.866   | 100/900    | 30.8 / 33.5 / 35.6 / 36.2           | 25.1 / 31.8 / 36.2 / 39.2           | 0    | 0      | 0       |
| 2 · note 250/25    | 250/250   | 5  | 50.00  | 49.80  | 498.0    | 448.2  | 1.489   | 250/2250   | 30.9 / 33.7 / 35.8 / 38.7           | 24.7 / 31.5 / 34.0 / 40.7           | 0    | 0      | 0       |
| 3 · note 500/50    | 500/500   | 5  | 100.00 | 99.40  | 995.0    | 895.6  | 1.716   | 500/4500   | 32.1 / 38.5 / 41.3 / 42.8           | 26.6 / 34.9 / 38.5 / 42.7           | 0    | 0      | 0       |
| 38 · note 600/60   | 1200/1200 | 10 | 120.00 | 119.60 | 1197.1   | 1077.5 | 1.499   | 1200/10800 | 33.1 / 44.5 / 47.7 / 53.4           | 26.8 / 38.2 / 44.7 / 53.4           | 0    | 0      | 0       |
| 66 · note 600/60   | 7200/7200 | 60 | 120.00 | 119.95 | 1199.6   | 1079.7 | 1.694   | 7200/64800 | 29.9 / 37.4 / 45.6 / 174.5          | 24.2 / 33.6 / 42.1 / 174.5          | 0    | 0      | 0       |
| 61 · note 650/65   | 1950/1950 | 15 | 130.00 | 129.73 | 1297.9   | 1168.2 | 1.641   | 1950/17550 | 35.8 / 44.4 / 49.4 / 56.6           | 28.8 / 39.3 / 44.7 / 56.7           | 0    | 0      | 0       |
| 39 · note 700/70   | 1400/1400 | 10 | 140.00 | 138.90 | 1389.5   | 1250.6 | 1.66    | 1400/12600 | 186.4 / 274.6 / 287.8 / 299.3       | 179.4 / 267.1 / 281.8 / 299.2       | 0    | 0      | 0       |
| 67 · note 700/70   | 8400/8400 | 60 | 140.00 | 139.93 | 1399.4   | 1259.5 | 1.627   | 8400/75600 | 35.4 / 43.7 / 99.3 / 128.5          | 28.9 / 39.1 / 92.5 / 128.5          | 0    | 0      | 0       |
| 40 · note 750/75   | 1500/1500 | 10 | 150.00 | 137.30 | 1366.0   | 1228.7 | 1.725   | 1500/13500 | 625.7 / 858.9 / 885.0 / 901.3       | 627.6 / 1166.2 / 1343.0 / 1400.6    | 0    | 0      | 0       |
| 71 · note 750/75   | 9000/9000 | 60 | 150.00 | 146.82 | 1464.7   | 1317.8 | 1.699   | 9000/81000 | 600.4 / 1210.0 / 1296.3 / 1378.0    | 600.7 / 1313.3 / 2148.1 / 2378.1    | 0    | 0      | 0       |
| 72 · note 800/80   | 9600/9600 | 60 | 160.00 | 140.13 | 1356.3   | 1216.2 | 1.656   | 9429/83561 | 3165.4 / 5494.3 / 10519.5 / 10668.6 | 4097.8 / 9114.3 / 12900.9 / 15083.3 | 171  | 800    | 735     |
| 4 · note 1000/100  | 1000/1000 | 5  | 200.00 | 138.00 | 1316.4   | 1178.4 | 1.715   | 1000/9000  | 1165.3 / 2220.8 / 2285.7 / 2315.9   | 1259.5 / 2562.1 / 3172.2 / 3815.3   | 0    | 0      | 0       |
| 49 · note 1000/100 | 2000/2000 | 10 | 200.00 | 137.00 | 1229.9   | 1092.9 | 1.925   | 2000/18000 | 2427.4 / 4217.6 / 4361.0 / 4409.1   | 2927.7 / 5800.0 / 6744.3 / 7408.7   | 0    | 0      | 0       |
| 5 · note 2000/200  | 2000/2000 | 5  | 400.00 | 132.20 | 1017.4   | 885.2  | 1.515   | 1351/9579  | 3422.6 / 6302.4 / 6575.1 / 6631.8   | 3993.9 / 7170.6 / 8177.6 / 8632.0   | 649  | 2000   | 7       |

### Shared Note, one edit per user per second

| Run · users/spaces | Sent/goal  | s  | Goal/s  | ACK/s  | Frames/s | Peer/s | Lag p95 | ACK/peer n | ACK ms                            | Peer ms                           | Open | Errors | Orphans |
| ------------------ | ---------- | -- | ------- | ------ | -------- | ------ | ------- | ---------- | --------------------------------- | --------------------------------- | ---- | ------ | ------- |
| 6 · note 100/10    | 500/500    | 5  | 100.00  | 99.40  | 996.2    | 896.8  | 1.306   | 500/4500   | 28.9 / 33.4 / 40.1 / 44.4         | 23.0 / 30.3 / 35.6 / 44.5         | 0    | 0      | 0       |
| 41 · note 120/12   | 1200/1200  | 10 | 120.00  | 119.70 | 1197.7   | 1078.0 | 1.647   | 1200/10800 | 28.9 / 35.4 / 38.4 / 44.5         | 23.3 / 31.6 / 35.5 / 44.5         | 0    | 0      | 0       |
| 62 · note 130/13   | 1950/1950  | 15 | 130.00  | 129.73 | 1297.9   | 1168.2 | 1.676   | 1950/17550 | 34.3 / 38.4 / 46.8 / 70.3         | 27.0 / 35.8 / 42.7 / 70.3         | 0    | 0      | 0       |
| 42 · note 150/15   | 1500/1500  | 10 | 150.00  | 140.90 | 1386.8   | 1245.9 | 1.462   | 1500/13500 | 388.4 / 632.4 / 664.5 / 688.4     | 435.6 / 942.0 / 1087.2 / 1256.3   | 0    | 0      | 0       |
| 7 · note 250/25    | 1250/1250  | 5  | 250.00  | 79.80  | 763.2    | 683.4  | 1.685   | 1250/11250 | 3211.7 / 5904.5 / 6227.6 / 6291.6 | 3434.9 / 5634.3 / 6267.0 / 6922.5 | 0    | 0      | 0       |
| 8 · note 500/50    | 2500/2500  | 5  | 500.00  | 50.80  | 457.0    | 370.2  | 1.543   | 445/2884   | 2001.0 / 8712.5 / 9066.4 / 9185.6 | 3106.5 / 8464.7 / 9264.2 / 9614.1 | 2055 | 500    | 996     |
| 9 · note 1000/100  | 5000/5000  | 5  | 1000.00 | 64.80  | 377.8    | 278.4  | 1.216   | 442/2337   | 2070.1 / 9103.4 / 9533.0 / 9617.9 | 3737.0 / 8663.0 / 9508.6 / 9890.7 | 4558 | 1000   | 1005    |
| 57 · note 2000/200 | 9998/10000 | 5  | 2000.00 | 81.20  | 272.4    | 170.8  | 1.777   | 562/1660   | 2869.6 / 8137.7 / 9020.8 / 9326.2 | 4695.1 / 9390.4 / 9790.1 / 9938.8 | 9436 | 2000   | 711     |

### Shared Note, one hot room

| Run · users/spaces | Sent/goal | s   | Goal/s | ACK/s | Frames/s | Peer/s | Lag p95 | ACK/peer n | ACK ms                               | Peer ms                              | Open | Errors | Orphans |
| ------------------ | --------- | --- | ------ | ----- | -------- | ------ | ------- | ---------- | ------------------------------------ | ------------------------------------ | ---- | ------ | ------- |
| 10 · note 10/1     | 100/100   | 5   | 20.00  | 20.00 | 200.0    | 180.0  | 1.394   | 100/900    | 28.8 / 31.7 / 33.9 / 36.2            | 22.9 / 29.3 / 33.9 / 39.6            | 0    | 0      | 0       |
| 58 · note 10/1     | 300/300   | 15  | 20.00  | 20.00 | 200.0    | 180.0  | 1.735   | 300/2700   | 28.7 / 31.4 / 32.6 / 37.8            | 22.6 / 29.1 / 31.4 / 39.8            | 0    | 0      | 0       |
| 51 · note 10/1     | 300/300   | 10  | 30.00  | 30.00 | 299.9    | 269.9  | 1.843   | 300/2700   | 28.8 / 31.5 / 71.7 / 85.3            | 23.6 / 36.5 / 39.8 / 78.1            | 0    | 0      | 0       |
| 11 · note 10/1     | 300/300   | 5   | 60.00  | 10.60 | 107.6    | 97.0   | 1.61    | 300/2700   | 4749.6 / 6617.0 / 6948.8 / 7216.7    | 4746.0 / 6666.4 / 6988.8 / 7234.2    | 0    | 0      | 0       |
| 68 · note 30/1     | 300/300   | 30  | 10.00  | 10.00 | 300.0    | 290.0  | 1.342   | 300/8700   | 63.5 / 66.2 / 67.6 / 69.3            | 40.7 / 62.1 / 64.7 / 69.3            | 0    | 0      | 0       |
| 12 · note 50/1     | 20/20     | 5   | 4.00   | 4.00  | 200.0    | 196.0  | 1.415   | 20/980     | 88.4 / 94.8 / 96.6 / 96.6            | 56.0 / 87.1 / 92.3 / 96.6            | 0    | 0      | 0       |
| 69 · note 50/1     | 300/300   | 75  | 4.00   | 4.00  | 200.0    | 196.0  | 1.524   | 300/14700  | 110.1 / 113.3 / 114.6 / 116.9        | 65.3 / 106.2 / 110.7 / 116.9         | 0    | 0      | 0       |
| 59 · note 50/1     | 300/300   | 50  | 6.00   | 6.00  | 300.0    | 294.0  | 1.655   | 300/14700  | 110.1 / 113.3 / 115.3 / 117.8        | 65.2 / 106.2 / 110.8 / 117.8         | 0    | 0      | 0       |
| 45 · note 50/1     | 300/300   | 30  | 10.00  | 9.20  | 451.5    | 442.3  | 1.839   | 300/14700  | 1274.2 / 2536.4 / 2643.4 / 2693.4    | 1302.5 / 3480.2 / 4364.0 / 5042.8    | 0    | 0      | 0       |
| 50 · note 50/1     | 100/100   | 10  | 10.00  | 9.30  | 468.0    | 458.7  | 1.784   | 100/4900   | 257.7 / 702.2 / 731.1 / 733.6        | 187.5 / 670.0 / 932.6 / 1333.3       | 0    | 0      | 0       |
| 13 · note 50/1     | 100/100   | 5   | 20.00  | 10.40 | 409.2    | 398.8  | 1.73    | 98/4709    | 2309.7 / 4896.3 / 5137.0 / 5137.0    | 3479.2 / 6085.3 / 6846.2 / 7396.9    | 2    | 50     | 18      |
| 14 · note 100/1    | 10/10     | 5   | 2.00   | 2.00  | 200.0    | 198.0  | 1.752   | 10/990     | 155.8 / 160.1 / 160.1 / 160.1        | 90.0 / 149.7 / 156.3 / 160.1         | 0    | 0      | 0       |
| 70 · note 100/1    | 300/300   | 150 | 2.00   | 2.00  | 200.0    | 198.0  | 1.572   | 300/29700  | 255.1 / 261.1 / 262.2 / 265.2        | 129.1 / 241.1 / 254.7 / 265.1        | 0    | 0      | 0       |
| 60 · note 100/1    | 300/300   | 100 | 3.00   | 3.00  | 300.0    | 297.0  | 1.886   | 300/29700  | 255.9 / 260.8 / 262.7 / 264.1        | 128.0 / 241.5 / 255.2 / 264.1        | 0    | 0      | 0       |
| 46 · note 100/1    | 300/300   | 60  | 5.00   | 4.12  | 395.5    | 391.4  | 1.807   | 267/25377  | 3854.6 / 10956.4 / 11608.9 / 11727.4 | 3619.6 / 13369.2 / 17396.9 / 20486.2 | 33   | 100    | 27      |
| 15 · note 100/1    | 50/50     | 5   | 10.00  | 6.00  | 587.8    | 581.8  | 1.607   | 50/4950    | 1603.7 / 3609.7 / 3855.8 / 3855.8    | 1656.3 / 3688.7 / 4626.9 / 5715.3    | 0    | 0      | 0       |
| 16 · note 250/1    | 10/10     | 5   | 2.00   | 2.00  | 500.0    | 498.0  | 2.019   | 10/2490    | 355.7 / 367.8 / 367.8 / 367.8        | 191.3 / 340.4 / 358.5 / 367.8        | 0    | 0      | 0       |
| 17 · note 250/1    | 25/25     | 5   | 5.00   | 2.60  | 688.4    | 685.8  | 1.894   | 25/6225    | 2249.0 / 4309.7 / 4514.7 / 4514.7    | 2104.1 / 4217.7 / 4498.0 / 6714.6    | 0    | 0      | 0       |
| 18 · note 500/1    | 5/5       | 5   | 1.00   | 1.00  | 500.0    | 499.0  | 1.995   | 5/2495     | 676.8 / 682.8 / 682.8 / 682.8        | 352.3 / 644.2 / 670.2 / 682.8        | 0    | 0      | 0       |
| 19 · note 500/1    | 25/25     | 5   | 5.00   | 1.40  | 719.6    | 718.2  | 1.898   | 14/6894    | 3572.1 / 7190.1 / 7190.1 / 7190.1    | 3488.4 / 6724.3 / 7119.3 / 8990.2    | 11   | 500    | 127     |

### Authored room and Counter

| Run · users/spaces  | Sent/goal | s  | Goal/s | ACK/s  | Frames/s | Peer/s | Lag p95 | ACK/peer n | ACK ms                           | Peer ms                           | Open | Errors | Orphans |
| ------------------- | --------- | -- | ------ | ------ | -------- | ------ | ------- | ---------- | -------------------------------- | --------------------------------- | ---- | ------ | ------- |
| 47 · counter 100/10 | 400/400   | 4  | 100.00 | 99.75  | 997.5    | 897.8  | 1.282   | 400/3600   | 18.1 / 23.8 / 27.6 / 31.3        | 16.1 / 22.0 / 27.1 / 40.0         | 0    | 0      | 0       |
| 48 · room 100/10    | 400/400   | 4  | 100.00 | 99.50  | 997.0    | 897.5  | 1.406   | 400/3600   | 19.8 / 24.2 / 27.6 / 28.4        | 17.4 / 22.2 / 26.3 / 40.7         | 0    | 0      | 0       |
| 52 · room 100/10    | 300/300   | 15 | 20.00  | 20.00  | 200.0    | 180.0  | 1.097   | 300/2700   | 19.7 / 23.0 / 24.4 / 25.5        | 17.3 / 21.4 / 23.2 / 40.7         | 0    | 0      | 0       |
| 53 · room 500/50    | 1000/1000 | 10 | 100.00 | 99.90  | 999.0    | 899.1  | 1.534   | 1000/9000  | 20.1 / 25.9 / 28.6 / 30.9        | 17.7 / 24.1 / 27.4 / 39.8         | 0    | 0      | 0       |
| 54 · room 1000/100  | 2000/2000 | 10 | 200.00 | 179.60 | 1784.0   | 1604.4 | 1.388   | 2000/18000 | 735.2 / 1098.3 / 1125.6 / 1137.2 | 758.3 / 1310.7 / 1548.7 / 2129.5  | 0    | 0      | 0       |
| 55 · room 100/1     | 30/30     | 10 | 3.00   | 3.00   | 300.0    | 297.0  | 1.581   | 30/2970    | 89.4 / 110.5 / 111.0 / 111.0     | 52.2 / 90.8 / 102.2 / 111.0       | 0    | 0      | 0       |
| 56 · room 500/1     | 10/10     | 10 | 1.00   | 1.00   | 500.0    | 499.0  | 1.212   | 10/4990    | 266.8 / 349.2 / 349.2 / 349.2    | 146.8 / 290.2 / 329.0 / 349.2     | 0    | 0      | 0       |
| 64 · room 150/15    | 1500/1500 | 10 | 150.00 | 149.70 | 1497.7   | 1348.0 | 1.58    | 1500/13500 | 21.5 / 27.5 / 40.4 / 65.0        | 18.7 / 25.2 / 38.1 / 65.0         | 0    | 0      | 0       |
| 65 · room 200/20    | 2000/2000 | 10 | 200.00 | 148.10 | 1449.6   | 1301.5 | 1.812   | 2000/18000 | 736.7 / 3255.2 / 3324.6 / 4341.4 | 1041.0 / 3033.7 / 3782.9 / 5041.2 | 0    | 0      | 0       |

### RAM-backed diagnostic only

| Run · users/spaces | Sent/goal | s  | Goal/s | ACK/s  | Frames/s | Peer/s | Lag p95 | ACK/peer n | ACK ms                            | Peer ms                           | Open | Errors | Orphans |
| ------------------ | --------- | -- | ------ | ------ | -------- | ------ | ------- | ---------- | --------------------------------- | --------------------------------- | ---- | ------ | ------- |
| 43 · note 1000/100 | 2000/2000 | 10 | 200.00 | 128.30 | 1112.2   | 983.9  | 1.57    | 1955/17282 | 2859.4 / 5000.9 / 5203.1 / 5247.5 | 3643.0 / 6831.8 / 7851.1 / 8744.5 | 45   | 430    | 20      |

## Process and storage measurements

CPU percentages cover the active phase through drain, or subscription for idle
rows. RSS, peak RSS, database, WAL and combined growth since startup are MiB.
SQLite sizes are logical file lengths recorded before shutdown. The final phase
snapshot supplies the FD count.

| Run · users/spaces     | CPU % | Client % | RSS    | Peak   | FDs   | DB     | WAL   | Growth |
| ---------------------- | ----- | -------- | ------ | ------ | ----- | ------ | ----- | ------ |
| 1 · note 100/10        | 43.5  | 0.6      | 93.4   | 93.4   | 241   | 6.32   | 0.68  | 0.72   |
| 2 · note 250/25        | 110.1 | 1.4      | 152.0  | 152.0  | 589   | 15.75  | 1.73  | 1.83   |
| 3 · note 500/50        | 235.6 | 3.0      | 246.7  | 246.7  | 1164  | 31.48  | 3.44  | 3.63   |
| 4 · note 1000/100      | 579.8 | 4.4      | 434.5  | 434.5  | 2314  | 62.93  | 6.92  | 7.29   |
| 5 · note 2000/200      | 574.1 | 4.5      | 809.4  | 809.4  | 4616  | 124.27 | 83.0  | 82.15  |
| 6 · note 100/10        | 221.8 | 2.6      | 94.4   | 94.4   | 244   | 6.79   | 3.73  | 4.24   |
| 7 · note 250/25        | 590.6 | 2.7      | 154.1  | 154.1  | 589   | 16.93  | 9.33  | 10.6   |
| 8 · note 500/50        | 591.2 | 2.1      | 250.7  | 250.7  | 1169  | 32.26  | 19.32 | 20.29  |
| 9 · note 1000/100      | 584.9 | 2.9      | 438.1  | 438.1  | 2317  | 62.93  | 24.71 | 25.09  |
| 10 · note 10/1         | 42.2  | 0.6      | 52.6   | 52.6   | 36    | 0.77   | 0.15  | 0.26   |
| 11 · note 10/1         | 73.2  | 0.2      | 53.7   | 53.7   | 37    | 1.01   | 0.06  | 0.41   |
| 12 · note 50/1         | 32.4  | 0.6      | 67.2   | 67.2   | 75    | 0.7    | 0.2   | 0.23   |
| 13 · note 50/1         | 91.9  | 0.7      | 68.3   | 68.3   | 77    | 0.82   | 0.09  | 0.25   |
| 14 · note 100/1        | 31.1  | 0.4      | 77.3   | 77.3   | 122   | 0.69   | 0.07  | 0.07   |
| 15 · note 100/1        | 95.6  | 0.9      | 78.5   | 78.5   | 126   | 0.78   | 0.32  | 0.41   |
| 16 · note 250/1        | 72.3  | 1.2      | 110.3  | 110.3  | 276   | 0.73   | 0.07  | 0.07   |
| 17 · note 250/1        | 99.2  | 1.5      | 109.2  | 109.2  | 277   | 0.76   | 0.54  | 0.58   |
| 18 · note 500/1        | 72.7  | 1.3      | 150.8  | 150.8  | 526   | 0.78   | 0.31  | 0.3    |
| 19 · note 500/1        | 100.8 | 1.8      | 157.5  | 157.5  | 527   | 0.79   | 0.37  | 0.38   |
| 20 · counter 100/100   | 646.8 | 1.6      | 176.1  | 176.1  | 1214  | 40.27  | 0.81  | 0.4    |
| 21 · counter 500/100   | 688.3 | 9.5      | 247.5  | 247.5  | 1614  | 40.27  | 0.81  | 0.4    |
| 22 · counter 1000/100  | 695.3 | 21.0     | 332.5  | 332.5  | 2114  | 40.27  | 0.81  | 0.4    |
| 23 · counter 2500/100  | 718.6 | 34.9     | 589.3  | 589.3  | 3614  | 40.27  | 0.82  | 0.41   |
| 24 · counter 5000/100  | 757.2 | 51.3     | 1019.7 | 1019.7 | 6114  | 41.05  | 0.81  | 0.4    |
| 25 · counter 10000/100 | 793.1 | 69.6     | 1879.2 | 1879.2 | 11114 | 43.4   | 0.82  | 0.41   |
| 26 · counter 5000/500  | 710.0 | 20.7     | 1467.0 | 1467.0 | 10514 | 201.27 | 3.93  | 1.75   |
| 27 · counter 200/200   | 648.4 | 2.6      | 307.2  | 307.2  | 2414  | 80.52  | 1.74  | 0.9    |
| 28 · counter 500/500   | 676.5 | 2.1      | 695.7  | 695.7  | 6014  | 201.27 | 3.95  | 1.77   |
| 29 · counter 1000/1000 | 674.0 | 3.0      | 1347.9 | 1347.9 | 12014 | 402.49 | 3.93  | 0.0    |
| 30 · note 100/10       | 7.7   | 0.2      | 93.8   | 93.8   | 243   | 6.32   | 0.72  | 0.75   |
| 31 · note 250/25       | 18.8  | 0.4      | 153.1  | 153.1  | 587   | 15.75  | 1.69  | 1.79   |
| 32 · note 500/50       | 37.2  | 0.6      | 245.1  | 245.1  | 1164  | 31.48  | 3.58  | 3.77   |
| 33 · note 1000/100     | 74.3  | 1.1      | 436.5  | 436.5  | 2314  | 62.93  | 6.96  | 7.33   |
| 34 · note 2000/200     | 153.5 | 2.1      | 809.2  | 809.2  | 4614  | 125.84 | 14.09 | 14.81  |
| 35 · note 4000/400     | 441.9 | 4.4      | 1562.6 | 1562.6 | 9214  | 251.64 | 28.28 | 29.67  |
| 36 · counter 20000/200 | 804.7 | 72.4     | 3708.3 | 3708.3 | 22214 | 86.77  | 1.76  | 0.92   |
| 37 · counter 28500/285 | 800.1 | 72.1     | 5216.6 | 5216.6 | 31378 | 123.64 | 2.68  | 1.45   |
| 38 · note 600/60       | 289.4 | 3.7      | 283.4  | 283.4  | 1394  | 38.71  | 32.09 | 33.25  |
| 39 · note 700/70       | 576.4 | 4.7      | 321.8  | 321.8  | 1624  | 45.16  | 37.29 | 38.65  |
| 40 · note 750/75       | 586.2 | 4.4      | 340.9  | 340.9  | 1739  | 48.38  | 39.97 | 41.42  |
| 41 · note 120/12       | 266.2 | 2.8      | 101.9  | 101.9  | 290   | 8.89   | 1.72  | 3.08   |
| 42 · note 150/15       | 600.7 | 3.0      | 115.4  | 115.4  | 359   | 11.11  | 2.28  | 3.98   |
| 43 · note 1000/100     | 708.5 | 3.7      | 435.4  | 435.4  | 2320  | 63.88  | 51.7  | 53.02  |
| 44 · note 3500/350     | 305.8 | 3.9      | 1371.8 | 1371.8 | 8064  | 220.19 | 24.82 | 26.04  |
| 45 · note 50/1         | 91.2  | 0.6      | 66.2   | 66.2   | 77    | 1.07   | 0.05  | 0.45   |
| 46 · note 100/1        | 94.6  | 0.6      | 83.0   | 83.0   | 127   | 1.07   | 0.42  | 0.81   |
| 47 · counter 100/10    | 106.1 | 2.0      | 82.7   | 82.7   | 244   | 4.51   | 2.16  | 2.57   |
| 48 · room 100/10       | 121.5 | 2.2      | 88.8   | 88.8   | 244   | 4.64   | 3.04  | 3.55   |
| 49 · note 1000/100     | 576.6 | 3.8      | 436.1  | 436.1  | 2314  | 64.49  | 53.38 | 55.32  |
| 50 · note 50/1         | 89.0  | 0.8      | 66.8   | 66.8   | 77    | 0.82   | 0.14  | 0.3    |
| 51 · note 10/1         | 62.8  | 0.6      | 52.7   | 52.7   | 37    | 1.0    | 0.45  | 0.79   |
| 52 · room 100/10       | 23.2  | 0.5      | 88.5   | 88.5   | 243   | 4.52   | 2.27  | 2.66   |
| 53 · room 500/50       | 121.6 | 3.3      | 224.3  | 224.3  | 1164  | 21.52  | 8.84  | 9.82   |
| 54 · room 1000/100     | 525.2 | 5.8      | 394.2  | 394.2  | 2314  | 43.01  | 17.71 | 19.65  |
| 55 · room 100/1        | 24.5  | 0.7      | 90.9   | 90.9   | 126   | 0.55   | 0.59  | 0.66   |
| 56 · room 500/1        | 31.1  | 1.5      | 205.4  | 205.4  | 527   | 0.57   | 0.14  | 0.15   |
| 57 · note 2000/200     | 564.6 | 6.3      | 812.5  | 812.5  | 4619  | 124.27 | 81.5  | 80.66  |
| 58 · note 10/1         | 42.0  | 0.4      | 52.5   | 52.5   | 36    | 1.0    | 0.47  | 0.81   |
| 59 · note 50/1         | 59.0  | 0.6      | 66.0   | 66.0   | 77    | 1.06   | 0.44  | 0.83   |
| 60 · note 100/1        | 69.9  | 0.6      | 81.5   | 81.5   | 127   | 1.13   | 0.53  | 0.98   |
| 61 · note 650/65       | 341.9 | 4.1      | 303.3  | 303.3  | 1509  | 41.93  | 30.41 | 31.67  |
| 62 · note 130/13       | 321.2 | 3.3      | 106.3  | 106.3  | 313   | 10.38  | 1.44  | 3.66   |
| 63 · note 3750/375     | 356.5 | 4.0      | 1466.9 | 1466.9 | 8639  | 235.91 | 26.51 | 27.8   |
| 64 · room 150/15       | 196.4 | 3.5      | 107.0  | 107.0  | 359   | 8.75   | 3.67  | 6.23   |
| 65 · room 200/20       | 544.6 | 3.4      | 131.3  | 131.3  | 474   | 11.65  | 5.07  | 8.48   |
| 66 · note 600/60       | 279.9 | 3.5      | 292.4  | 292.4  | 1394  | 45.97  | 9.08  | 17.5   |
| 67 · note 700/70       | 375.0 | 4.3      | 332.3  | 333.2  | 1624  | 53.63  | 10.6  | 20.43  |
| 68 · note 30/1         | 55.9  | 0.7      | 60.4   | 60.4   | 57    | 1.04   | 0.12  | 0.5    |
| 69 · note 50/1         | 39.6  | 0.4      | 65.6   | 65.6   | 77    | 1.06   | 0.13  | 0.53   |
| 70 · note 100/1        | 46.5  | 0.3      | 81.6   | 81.6   | 127   | 1.14   | 0.55  | 1.0    |
| 71 · note 750/75       | 586.2 | 4.4      | 352.4  | 353.6  | 1739  | 57.45  | 11.66 | 22.18  |
| 72 · note 800/80       | 588.5 | 3.3      | 374.0  | 374.9  | 1854  | 61.28  | 9.38  | 20.61  |

### Directory worker samples

Every 50 ms the observer reads each directory thread’s Linux wait channel. A
zero usually indicates a running or runnable thread. The table shows selected
channels. A dash means that the sampler did not track thread exits in that
batch. CPU is the sum of worker CPU seconds divided by elapsed wall seconds.

| Run · users/spaces  | Workers | Exited | CPU cores | Samples | Zero | Futex | Journal commit | Folio |
| ------------------- | ------- | ------ | --------- | ------- | ---- | ----- | -------------- | ----- |
| 38 · note 600/60    | 8       | –      | 2.84      | 1592    | 567  | 800   | 149            | 69    |
| 39 · note 700/70    | 8       | –      | 5.69      | 1600    | 1209 | 72    | 205            | 78    |
| 40 · note 750/75    | 8       | –      | 5.79      | 1720    | 1312 | 62    | 206            | 103   |
| 41 · note 120/12    | 8       | –      | 2.61      | 1592    | 535  | 886   | 118            | 46    |
| 42 · note 150/15    | 8       | –      | 5.96      | 1688    | 1341 | 76    | 162            | 83    |
| 43 · note 1000/100  | 8       | –      | 7.03      | 2384    | 2250 | 133   | 0              | 0     |
| 44 · note 3500/350  | 8       | –      | 3.0       | 4784    | 1830 | 2061  | 510            | 233   |
| 45 · note 50/1      | 8       | –      | 0.9       | 5192    | 584  | 4545  | 41             | 22    |
| 46 · note 100/1     | 8       | –      | 0.93      | 10336   | 1198 | 9079  | 41             | 18    |
| 47 · counter 100/10 | 8       | –      | 1.03      | 632     | 82   | 484   | 45             | 17    |
| 48 · room 100/10    | 8       | –      | 1.18      | 632     | 101  | 470   | 40             | 18    |
| 49 · note 1000/100  | 8       | 0      | 5.7       | 2280    | 1724 | 86    | 289            | 112   |
| 50 · note 50/1      | 8       | 0      | 0.87      | 1688    | 185  | 1477  | 16             | 10    |
| 51 · note 10/1      | 8       | 0      | 0.61      | 1584    | 132  | 1408  | 23             | 21    |
| 52 · room 100/10    | 8       | 0      | 0.22      | 2376    | 58   | 2271  | 34             | 12    |
| 53 · room 500/50    | 8       | 0      | 1.17      | 1584    | 236  | 1166  | 122            | 53    |
| 54 · room 1000/100  | 9       | 1      | 5.17      | 1760    | 1240 | 55    | 276            | 136   |
| 55 · room 100/1     | 8       | 0      | 0.23      | 1552    | 48   | 1499  | 3              | 2     |
| 56 · room 500/1     | 8       | 0      | 0.28      | 1480    | 55   | 1424  | 0              | 1     |
| 57 · note 2000/200  | 8       | 0      | 5.61      | 1584    | 1177 | 59    | 206            | 107   |
| 58 · note 10/1      | 8       | 0      | 0.41      | 2376    | 127  | 2197  | 33             | 19    |
| 59 · note 50/1      | 8       | 0      | 0.58      | 7928    | 585  | 7282  | 48             | 12    |
| 60 · note 100/1     | 8       | 0      | 0.69      | 15864   | 1370 | 14438 | 39             | 17    |
| 61 · note 650/65    | 8       | 0      | 3.35      | 2384    | 1038 | 1002  | 223            | 106   |
| 62 · note 130/13    | 8       | 0      | 3.16      | 2384    | 979  | 1079  | 221            | 88    |
| 63 · note 3750/375  | 8       | 0      | 3.5       | 4768    | 2153 | 1621  | 539            | 279   |
| 64 · room 150/15    | 8       | 0      | 1.92      | 1584    | 382  | 924   | 165            | 86    |
| 65 · room 200/20    | 8       | 0      | 5.39      | 1800    | 1208 | 78    | 313            | 138   |
| 66 · note 600/60    | 8       | 0      | 2.74      | 9528    | 3318 | 5105  | 734            | 332   |
| 67 · note 700/70    | 8       | 0      | 3.68      | 9528    | 4524 | 3594  | 876            | 449   |
| 68 · note 30/1      | 8       | 0      | 0.55      | 4752    | 337  | 4374  | 25             | 16    |
| 69 · note 50/1      | 8       | 0      | 0.39      | 11880   | 578  | 11232 | 57             | 13    |
| 70 · note 100/1     | 8       | 0      | 0.46      | 23768   | 1363 | 22343 | 42             | 20    |
| 71 · note 750/75    | 8       | 0      | 5.78      | 9736    | 7468 | 468   | 1103           | 504   |
| 72 · note 800/80    | 9       | 1      | 5.83      | 10320   | 8003 | 461   | 1124           | 545   |

## Reproduce the run

Use a Linux checkout of the commit containing this report, with Rust 1.93.0, a C
compiler and linker, Python 3 and readable process counters in `/proc`. Allow
room for the release build and set a per-process FD limit above the largest
case. The measurements used this SSH route.

```sh
gcloud compute ssh watershed --zone=us-west1-a --project=commontools-core --tunnel-through-iap
```

Start in the checkout root on the test host. The wrapper selects a new loopback
port and removes the child process and temporary deployment after each case.
Each argument specifies pattern, users, spaces, number of edits, offer duration
in seconds and maximum concurrent requests per setup phase. Zero edits selects
the idle test.

```sh
cd runtime/core
ulimit -n 131072
cargo build --locked --release --bin commonfabric-row-server --bin load_test
python3 workloads/load.py --sample-workers counter:1000:1000:0:1:1000 \
  note:600:60:1200:10:256 room:500:50:1000:10:256 > sample.jsonl
python3 workloads/load.py --table sample.jsonl
```

For the full sweep, stay in `runtime/core`. The archived JSONL doubles as the
input matrix. The memory control needs a writable `/dev/shm`. Use the same
backing volume for all other runs. Run one case at a time.

```sh
ulimit -n 131072
python3 workloads/load.py --replay ../../docs/history/development/performance/2026-12-15-watershed-load-test/results.jsonl > replay.jsonl
python3 workloads/load.py --table replay.jsonl
```

### Running the client separately

For a dedicated deployment, seed a new private directory on its host. The
resulting server configuration uses absolute paths. Keep the deployment in
place. The client needs only `fixture.json`, which contains the key material for
**all** test principals. Keep it private and discard it after use. Use fresh
spaces for each run. Only use this against the matching test deployment.

```sh
bin="${CARGO_TARGET_DIR:-target}/release"
"$bin/load_test" seed ./case-data note 600 60
"$bin/commonfabric-row-server" ./case-data/server.json
```

In a second shell, supply the printed loopback port in `PORT` or substitute the
full `wss://` URL of a proxy for that listener. The standalone command emits
client metrics only. Stop the server and remove that disposable directory after
the run.

```sh
bin="${CARGO_TARGET_DIR:-target}/release"
"$bin/load_test" run ./case-data/fixture.json "ws://127.0.0.1:${PORT}/ws" 1200 10 256
```
